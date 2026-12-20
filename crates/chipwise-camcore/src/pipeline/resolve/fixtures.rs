//! Clip fixed-axis planar passes against the setup's fixture scene.

use std::collections::BTreeSet;

use chipwise_contact::{
    ClearanceChecker, ClearanceScene, ObstacleKind, PoseCurve, SweepOptions, SweepStatus,
    swept_clearance_status,
};
use chipwise_geom::{Curve3, Point3, Unit3, tolerance::ToleranceStage};
use chipwise_toolpath::PoseSample;

use super::{
    FixedAxisCurve, Located, PlanError, ResolveCtx, ResolvedPass, SplitReason, Stage, WorkGeometry,
    WorkPass, chart_curve, stats,
};

#[derive(Default)]
pub(super) struct TrimFixtures<'a>(Vec<Fixture<'a>>);

struct Fixture<'a> {
    name: &'a str,
    scene: ClearanceScene<'a>,
    lipschitz: bool,
}

#[derive(Default)]
pub(super) struct TrimResult {
    pub(super) before: Option<SplitReason>,
    pub(super) after: Option<SplitReason>,
    pub(super) leftovers: BTreeSet<String>,
}

/// Clearance in mm kept from a fixture along a pass that it clips, at most a
/// quarter of the cutter radius. Facing and roughing plan to a closer keep-out
/// clearance, so a clipped finishing pass meets the stock they leave.
const TRIM_RELIEF_MM: f64 = 0.5;

type Interval = [f64; 2];
type ClippedChord = (usize, Curve3, Vec<Interval>);

impl<'a> TrimFixtures<'a> {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn new(context: ResolveCtx<'a, '_, '_>) -> Result<Self, PlanError> {
        let mut fixtures = Vec::new();
        for body in context
            .env
            .scene
            .obstacles()
            .filter(|body| body.kind == ObstacleKind::Fixture)
        {
            let mut scene = ClearanceScene::with_backend(context.env.scene.backend());
            scene
                .add_source(
                    body.name,
                    body.kind,
                    body.source,
                    body.required_clearance,
                    0.0,
                )
                .map_err(|error| {
                    PlanError::contact(&context.job.op, Stage::Clearance, None, error)
                })?;
            fixtures.push(Fixture {
                name: body.name,
                scene,
                lipschitz: body.source.signed_distance_is_lipschitz(),
            });
        }
        Ok(Self(fixtures))
    }

    pub(super) fn clip(
        &self,
        context: ResolveCtx<'_, '_, '_>,
        work: &WorkPass,
        located: &mut Located,
    ) -> Result<TrimResult, PlanError> {
        let mut result = TrimResult::default();
        let chords = located
            .samples
            .windows(2)
            .enumerate()
            .filter(|(i, _)| located.splits[*i].is_none())
            .map(|(i, pair)| (i, chord(work, located, i, pair), pair[0].axis));
        let clipped = self.clip_chords(context, chords, &mut result.leftovers)?;
        if !clipped.is_empty() {
            rebuild(located, clipped, &mut result);
        }
        Ok(result)
    }

    pub(super) fn clip_resolved(
        &self,
        context: ResolveCtx<'_, '_, '_>,
        pass: ResolvedPass,
        leftovers: &mut BTreeSet<String>,
        mut keep: impl FnMut(ResolvedPass, bool),
    ) -> Result<(), PlanError> {
        let chords = || {
            pass.samples.windows(2).enumerate().map(|(i, pair)| {
                let curve = pass.curves.get(i).copied().unwrap_or(Curve3::Line {
                    from: pair[0].tip,
                    to: pair[1].tip,
                });
                (i, curve, pair[0].axis)
            })
        };
        let clipped = self.clip_chords(context, chords(), leftovers)?;
        if clipped.is_empty() {
            keep(pass, true);
            return Ok(());
        }
        let mut keep = |fragment| keep(fragment, false);
        let mut clipped = clipped.into_iter().peekable();
        let fixture_split = Some(SplitReason::FixtureAvoid);
        let mut fragment = empty_fragment(&pass, pass.split_before);
        for (index, curve, _) in chords() {
            let clipped = clipped.next_if(|(chord, _, _)| *chord == index);
            let intervals = clipped
                .as_ref()
                .map_or(&[[0.0, 1.0]][..], |(_, _, intervals)| intervals.as_slice());
            for &interval @ [start, end] in intervals {
                if start > 0.0 {
                    finish_fragment(&pass, &mut fragment, fixture_split, &mut keep);
                }
                let curve = subcurve(curve, interval);
                if fragment.samples.is_empty() {
                    push_resolved_sample(&mut fragment, &pass, index, start, curve.start());
                }
                if !pass.curves.is_empty() {
                    fragment.curves.push(curve);
                }
                push_resolved_sample(&mut fragment, &pass, index, end, curve.end());
            }
            if intervals.last().is_none_or(|interval| interval[1] < 1.0) {
                finish_fragment(&pass, &mut fragment, fixture_split, &mut keep);
            }
        }
        finish_fragment(&pass, &mut fragment, pass.split_after, &mut keep);
        Ok(())
    }

    fn clip_chords(
        &self,
        context: ResolveCtx<'_, '_, '_>,
        chords: impl Iterator<Item = (usize, Curve3, Unit3)>,
        leftovers: &mut BTreeSet<String>,
    ) -> Result<Vec<ClippedChord>, PlanError> {
        let options = SweepOptions {
            // Reserve post rounding on new boundaries. Untouched motions
            // retain their original clearance test and coordinates.
            required_margin: context.env.tolerance.share(ToleranceStage::Post),
            ..context.sweep
        };
        let checks = self
            .0
            .iter()
            .map(|fixture| {
                ClearanceChecker::new(&fixture.scene, context.env.assembly, context.sweep).map_err(
                    |error| PlanError::contact(&context.job.op, Stage::Clearance, None, error),
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        let chords: Vec<_> = chords
            .filter(|(_, curve, _)| curve.length() > 0.0)
            .collect();
        let mut kept = vec![vec![[0.0, 1.0]]; chords.len()];
        for (fixture, checker) in self.0.iter().zip(&checks) {
            let mut blocked = false;
            for (&(_, curve, axis), intervals) in chords.iter().zip(&mut kept) {
                context
                    .env
                    .cancellation
                    .check(&context.job.op, Stage::Clearance)?;
                let clip = ClipChord {
                    context,
                    fixture,
                    curve,
                    axis,
                };
                let mut clear = Vec::new();
                for interval in intervals.iter().copied() {
                    let motion = clip.motion(interval);
                    // Motion that only touches the fixture has no witness
                    // short of its margin and none clear of it, so a sweep
                    // at the bare margin refines an exact distance at every
                    // pose. The reserved margin decides it at once.
                    if checker.sweep_bounds_clear(&motion, 0.0)
                        || clip.sweep(&motion, options)? == SweepStatus::Clear
                    {
                        clear.push(interval);
                    } else {
                        clip.subdivide(interval, options, 0, &mut clear)?;
                    }
                }
                blocked |= clear != *intervals;
                *intervals = clear;
            }
            if !blocked {
                continue;
            }
            leftovers.insert(fixture.name.to_owned());
            // A pass that grazes the fixture it was clipped by would keep
            // slivers and ends with no room to enter or withdraw. Once a
            // fixture blocks a pass, keep only motion with relief from it.
            let relief = SweepOptions {
                required_margin: options.required_margin + relief_mm(context),
                ..options
            };
            for (&(_, curve, axis), intervals) in chords.iter().zip(&mut kept) {
                context
                    .env
                    .cancellation
                    .check(&context.job.op, Stage::Clearance)?;
                let clip = ClipChord {
                    context,
                    fixture,
                    curve,
                    axis,
                };
                let mut clear = Vec::new();
                for interval in intervals.iter().copied() {
                    clip.subdivide(interval, relief, 0, &mut clear)?;
                }
                *intervals = clear;
            }
        }
        Ok(chords
            .into_iter()
            .zip(kept)
            .filter(|(_, intervals)| intervals.as_slice() != [[0.0, 1.0]])
            .map(|((index, curve, _), intervals)| (index, curve, intervals))
            .collect())
    }
}

/// Clearance in mm that a clipped pass keeps from the fixture that clipped it.
pub(super) fn relief_mm(context: ResolveCtx<'_, '_, '_>) -> f64 {
    TRIM_RELIEF_MM.min(context.env.assembly.cutter().profile().max_radius() / 4.0)
}

/// A fixture can open a closed contour on the far side of the seam. Its
/// tail and head are then a single cut in that order. Only rotate geometry
/// the pattern marked cyclic. Never draw a connector across a clipped gap.
pub(super) fn join_cycle(pieces: &mut Vec<ResolvedPass>) {
    let [first, .., last] = pieces.as_slice() else {
        return;
    };
    let Some(seam) = first.info.loop_seam else {
        return;
    };
    if first.split_before.is_some()
        || last.split_after.is_some()
        || first.split_after != Some(SplitReason::FixtureAvoid)
        || last.split_before != Some(SplitReason::FixtureAvoid)
        || first.info != last.info
        || first.info.prepared_entry
        || first.info.wear.is_some()
        || first.info.closed_cavity_depth_mm.is_some()
        || first.info.entry_runway.is_some()
        || first.info.finish_link.is_some()
        || first.curves.is_empty() != last.curves.is_empty()
        || first.axis_decisions.is_empty() != last.axis_decisions.is_empty()
        || first.guide_parameters.is_some() != last.guide_parameters.is_some()
        || first.off_contact.is_empty() != last.off_contact.is_empty()
    {
        return;
    }
    let Some(start) = first.samples.iter().position(|sample| sample.tip == seam) else {
        return;
    };
    let Some(end) = last.samples.last() else {
        return;
    };
    if start + 1 >= first.samples.len()
        || end.tip != seam
        || end.axis != first.samples[start].axis
        || end.contact != first.samples[start].contact
    {
        return;
    }

    let mut joined = pieces.pop().unwrap();
    let head = &mut pieces[0];
    // The destination of each chord carries its feed, kind and source.
    // Guide parameters still refer to their original, unrotated stations.
    joined.samples.extend(head.samples.drain(start + 1..));
    joined
        .curves
        .extend(head.curves.iter().skip(start).copied());
    if let (Some(dst), Some(src)) = (&mut joined.guide_parameters, &head.guide_parameters) {
        dst.extend_from_slice(&src[start + 1..]);
    }
    joined
        .axis_decisions
        .extend(head.axis_decisions.iter().skip(start + 1).copied());
    joined
        .off_contact
        .extend(head.off_contact.iter().skip(start + 1).copied());
    joined.split_after = head.split_after;
    joined.info.loop_seam = None;
    *head = joined;
}

#[test]
fn a_clipped_cycle_keeps_its_chords_and_never_bridges_a_gap() {
    use crate::pattern::PassInfo;
    use chipwise_toolpath::{Feed, MoveKind, MoveTag};

    // A circle in the YZ plane. The fixture interrupts the far half.
    let seam = Point3::Y;
    let sample = |tip, station| PoseSample {
        tip,
        axis: Unit3::X,
        kind: MoveKind::Cut,
        feed: Feed::PerMinute(station),
        contact: None,
        tag: MoveTag::default(),
    };
    let arc = |from, to| Curve3::Arc {
        from,
        to,
        center: Point3::ZERO,
        normal: Unit3::X,
    };
    let split = Some(SplitReason::FixtureAvoid);
    let fragment = |a, b, s: f64, before, after| ResolvedPass {
        info: PassInfo {
            loop_seam: Some(seam),
            ..PassInfo::cut(3, 0.)
        },
        samples: vec![sample(a, s), sample(b, s + 1.)],
        curves: vec![arc(a, b)],
        guide_parameters: Some(vec![s, s + 1.]),
        axis_decisions: Vec::new(),
        off_contact: vec![None; 2],
        split_before: before,
        split_after: after,
    };
    let head = fragment(seam, Point3::Z, 1., None, split);
    let tail = fragment(-Point3::Z, seam, 5., split, None);
    let pair = vec![head, tail];
    let mut joined = pair.clone();
    join_cycle(&mut joined);
    assert_eq!(joined.len(), 1);
    let pass = &joined[0];
    assert_eq!(pass.curves, [arc(-Point3::Z, seam), arc(seam, Point3::Z)]);
    assert_eq!(
        pass.samples,
        [
            sample(-Point3::Z, 5.),
            sample(seam, 6.),
            sample(Point3::Z, 2.)
        ]
    );
    assert_eq!(pass.guide_parameters.as_deref().unwrap(), [5., 6., 2.]);
    assert_eq!(pass.off_contact.len(), 3);
    assert_eq!((pass.split_before, pass.split_after), (split, split));
    for mut rejected in [
        {
            let mut p = pair.clone();
            p[1].samples[1].tip.z = 1e-12;
            p
        },
        {
            let mut p = pair.clone();
            p[0].samples[0].axis = Unit3::Y;
            p
        },
        {
            let mut p = pair.clone();
            p[1].split_after = split;
            p
        },
        {
            let mut p = pair.clone();
            for piece in &mut p {
                piece.info.loop_seam = None;
            }
            p
        },
    ] {
        let original = rejected.clone();
        join_cycle(&mut rejected);
        assert_eq!(rejected, original);
    }
}

fn empty_fragment(pass: &ResolvedPass, before: Option<SplitReason>) -> ResolvedPass {
    let mut info = pass.info;
    if before == Some(SplitReason::FixtureAvoid) {
        info.prepared_entry = false;
    }
    ResolvedPass {
        info,
        samples: Vec::new(),
        curves: Vec::new(),
        guide_parameters: pass.guide_parameters.as_ref().map(|_| Vec::new()),
        axis_decisions: Vec::new(),
        off_contact: Vec::new(),
        split_before: before,
        split_after: None,
    }
}

fn finish_fragment(
    original: &ResolvedPass,
    fragment: &mut ResolvedPass,
    after: Option<SplitReason>,
    keep: &mut impl FnMut(ResolvedPass),
) {
    let mut finished = std::mem::replace(fragment, empty_fragment(original, after));
    if finished.samples.len() >= 2 {
        finished.split_after = after;
        keep(finished);
    }
}

fn push_resolved_sample(
    fragment: &mut ResolvedPass,
    source: &ResolvedPass,
    chord: usize,
    fraction: f64,
    tip: Point3,
) {
    let i = chord + usize::from(fraction != 0.0);
    let mut sample = source.samples[i].clone();
    if fraction > 0.0 && fraction < 1.0 {
        sample.tip = tip;
        sample.contact = None;
        sample.tag.source.clear();
    }
    fragment.samples.push(sample);
    if let (Some(parameters), Some(original)) =
        (&mut fragment.guide_parameters, &source.guide_parameters)
    {
        parameters.push(if fraction > 0.0 && fraction < 1.0 {
            (original[chord + 1] - original[chord]).mul_add(fraction, original[chord])
        } else {
            original[i]
        });
    }
    if let Some(decision) = source.axis_decisions.get(i) {
        fragment.axis_decisions.push(*decision);
    }
    if let Some(lift) = source.off_contact.get(i) {
        fragment.off_contact.push(*lift);
    }
}

struct ClipChord<'a, 'job, 'env> {
    context: ResolveCtx<'a, 'job, 'env>,
    fixture: &'a Fixture<'a>,
    curve: Curve3,
    axis: Unit3,
}

impl ClipChord<'_, '_, '_> {
    fn motion(&self, interval: Interval) -> FixedAxisCurve {
        FixedAxisCurve::new(subcurve(self.curve, interval), self.axis)
    }

    fn sweep(
        &self,
        motion: &FixedAxisCurve,
        options: SweepOptions,
    ) -> Result<SweepStatus<chipwise_contact::ClearanceReport>, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let report = swept_clearance_status(&self.fixture.scene, env.assembly, motion, options)
            .map_err(|error| {
                PlanError::contact(&job.op, Stage::Clearance, Some(motion.pose(0.0).tip), error)
            })?;
        stats::sweep_evaluations(report.evaluations);
        Ok(report.status)
    }

    fn subdivide(
        &self,
        interval: Interval,
        options: SweepOptions,
        depth: u8,
        clear: &mut Vec<Interval>,
    ) -> Result<(), PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        env.cancellation.check(&job.op, Stage::Clearance)?;
        let motion = self.motion(interval);
        match self.sweep(&motion, options)? {
            SweepStatus::Clear => {
                if let Some(prior) = clear.last_mut().filter(|prior| prior[1] == interval[0]) {
                    prior[1] = interval[1];
                } else {
                    clear.push(interval);
                }
                return Ok(());
            }
            // A witnessed deficient margin can improve by at most the travel
            // of that tool point when the obstacle has signed distance.
            SweepStatus::Violation { s, report }
                if self.fixture.lipschitz
                    && report.min_margin
                        + motion
                            .displacement_bound(0.0, s)
                            .max(motion.displacement_bound(s, 1.0))
                        + 1e-9
                        < options.required_margin =>
            {
                return Ok(());
            }
            _ => {}
        }
        let [start, end] = interval;
        if depth < 16 && motion.displacement_bound(0.0, 1.0) > options.tolerance {
            let middle = start.midpoint(end);
            self.subdivide([start, middle], options, depth + 1, clear)?;
            self.subdivide([middle, end], options, depth + 1, clear)?;
        }
        Ok(())
    }
}

fn chord(work: &WorkPass, located: &Located, index: usize, pair: &[PoseSample]) -> Curve3 {
    let [from, to] = [&pair[0], &pair[1]];
    if let WorkGeometry::Guide(guide) = &work.geometry
        && guide.projection == super::Projection::CheckOnly
        && let Some(parameters) = &located.guide_parameters
        && let Some(curve) = chart_curve(guide, parameters[index], parameters[index + 1], from, to)
    {
        return curve;
    }
    Curve3::Line {
        from: from.tip,
        to: to.tip,
    }
}

fn subcurve(curve: Curve3, interval: Interval) -> Curve3 {
    if interval == [0.0, 1.0] {
        return curve;
    }
    let length = curve.length();
    let [from, to] = interval.map(|t| curve.point_at(t * length));
    match curve {
        Curve3::Line { .. } => Curve3::Line { from, to },
        Curve3::Arc { center, normal, .. } => Curve3::Arc {
            from,
            to,
            center,
            normal,
        },
        Curve3::Helix { center, normal, .. } => Curve3::Helix {
            from,
            to,
            center: center + normal.get() * (from - center).dot(normal.get()),
            normal,
            turns: 0,
        },
    }
}

fn rebuild(located: &mut Located, clipped_chords: Vec<ClippedChord>, result: &mut TrimResult) {
    let mut output = Located {
        samples: Vec::new(),
        policy_normals: Vec::new(),
        guide_parameters: located.guide_parameters.as_ref().map(|_| Vec::new()),
        certified_chords: Vec::new(),
        splits: Vec::new(),
        tolerance: located.tolerance,
        explicit: located.explicit,
        access: None,
    };
    let mut clipped = clipped_chords.into_iter().peekable();
    let mut pending = None;
    for index in 0..located.splits.len() {
        if let Some(reason) = located.splits[index] {
            if pending.is_none() {
                pending = Some(reason);
            }
            continue;
        }
        let clipped = clipped.next_if(|(chord, _, _)| *chord == index);
        let curve = clipped.as_ref().map(|(_, curve, _)| curve);
        let intervals = clipped
            .as_ref()
            .map_or(&[[0.0, 1.0]][..], |(_, _, intervals)| intervals.as_slice());
        for &[start, end] in intervals {
            if start != 0.0 {
                pending = Some(SplitReason::FixtureAvoid);
            }
            if output.samples.is_empty() {
                result.before = pending.take();
                push_sample(&mut output, located, index, start, curve);
            } else if let Some(reason) = pending.take() {
                output.splits.push(Some(reason));
                push_sample(&mut output, located, index, start, curve);
            }
            output.splits.push(None);
            push_sample(&mut output, located, index, end, curve);
        }
        if intervals.last().is_none_or(|interval| interval[1] != 1.0) {
            pending = Some(SplitReason::FixtureAvoid);
        }
    }
    result.after = pending;
    *located = output;
}

fn push_sample(
    output: &mut Located,
    original: &Located,
    index: usize,
    fraction: f64,
    curve: Option<&Curve3>,
) {
    let endpoint = match fraction {
        0.0 => Some(index),
        1.0 => Some(index + 1),
        _ => None,
    };
    let mut sample = original.samples[endpoint.unwrap_or(index + 1)].clone();
    if let Some(curve) = curve.filter(|_| endpoint.is_none()) {
        sample.tip = curve.point_at(curve.length() * fraction);
        sample.contact = None;
        sample.tag.source.clear();
    }
    output.samples.push(sample);
    if let (Some(target), Some(source)) = (&mut output.guide_parameters, &original.guide_parameters)
    {
        target.push(endpoint.map_or_else(
            || (source[index + 1] - source[index]).mul_add(fraction, source[index]),
            |i| source[i],
        ));
    }
    if !original.policy_normals.is_empty() {
        output
            .policy_normals
            .push(endpoint.and_then(|i| original.policy_normals[i]));
    }
}
