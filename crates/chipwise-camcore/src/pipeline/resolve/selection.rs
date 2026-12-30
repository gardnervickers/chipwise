//! Sample predicates and chart-containment checks on resolved motion.

use chipwise_contact::{AdaptiveOptions, PoseCurve};
use chipwise_geom::{Aabb3, FaceId, Point3, tolerance::ToleranceStage};
use chipwise_toolpath::{MoveTag, PoseSample};

use crate::{
    chart::StandardChart,
    select::{Target, obstacles::AvoidHit},
};

use super::{
    FixedAxisCurve, PassInfo, PassResolver, PlanError, PlanErrorKind, ResolveCtx, SplitReason,
    Stage, WorkGuide, guide_parameters, level_key, pose, slerp,
};
use crate::pipeline::stats;

mod limits;
mod refine;

pub(super) const CONTACT_SPACING_MM: f64 = 0.25;
const MAX_CHORD_DEPTH: u8 = 24;
type CheckOnlySamples = (Vec<PoseSample>, Vec<f64>, Vec<usize>);

/// A plane chart has one nominal normal everywhere. Every possible run,
/// including one on a rim or an edge shared with another face, requires
/// an eligible one-sided drive normal. If none exists, the slope band is
/// empty before we try to lift a witness through an unrelated fold.
/// Keep the ordinary trace whenever a candidate or uncertainty remains.
pub(super) fn slope_excludes_drive(
    job: &super::OpInput<'_>,
    env: &super::PlanEnv<'_>,
) -> Result<bool, PlanError> {
    let selection = job.selection();
    let Some(range) = selection.slope else {
        return Ok(false);
    };
    let (Some(domain), Some(chart @ StandardChart::Plane(_))) =
        (job.pattern.contact_domain(), job.chart.standard())
    else {
        return Ok(false);
    };
    let Some(axis) = limits::at(chart, Point3::ZERO).1 else {
        return Ok(false);
    };
    let mut seen = false;
    let mut check = |face| {
        env.cancellation.check(&job.op, Stage::Pattern)?;
        if !domain.is_bound(face) {
            return Ok::<_, PlanError>(false);
        }
        for id in env
            .part
            .face_triangle_ranges(face)
            .iter()
            .cloned()
            .flatten()
        {
            if id % 256 == 0 {
                env.cancellation.check(&job.op, Stage::Pattern)?;
            }
            let Some(normal) = env.part.triangle_normal(id) else {
                return Ok(false);
            };
            seen = true;
            let slope = normal.angle_to(&axis);
            if !slope.is_finite() || in_range(slope, range) {
                return Ok(false);
            }
        }
        Ok(true)
    };
    match &selection.target {
        Target::Faces(ids) => {
            for &id in ids {
                if !check(id)? {
                    return Ok(false);
                }
            }
        }
        Target::WholePart => {
            for face in env.part.faces() {
                if !check(face.id)? {
                    return Ok(false);
                }
            }
        }
    }
    Ok(seen)
}

/// A sample outside the selection. `measured` when the contact, slope,
/// height or chart position that excludes it was found and lies outside its
/// limit, not when it could not be found.
#[derive(Clone, Copy)]
pub(super) struct Excluded {
    pub reason: SplitReason,
    pub measured: bool,
}

impl PassResolver<'_, '_, '_> {
    pub(super) fn contact_selection(&self) -> bool {
        let selection = self.context.job.selection();
        matches!(selection.target, Target::Faces(_))
            || selection.slope.is_some()
            || selection.height.is_some()
    }

    /// The trace that cut a chord at a slope limit can stop on the first
    /// violation. To prove an empty band, cover every run independently,
    /// including intervals behind that first violation. Never join them.
    pub(super) fn outside_slope_band(&self, located: &super::Located) -> Result<bool, PlanError> {
        use crate::select::Track;
        if self.crossover.is_some() {
            return Ok(false);
        }
        let ResolveCtx { job, env, .. } = self.context;
        let (Some(range), Some(model), Some(domain)) = (
            job.selection().slope,
            job.chart.standard(),
            job.pattern.contact_domain(),
        ) else {
            return Ok(false);
        };
        if !located
            .splits
            .iter()
            .all(|reason| *reason == Some(SplitReason::SlopeLimit))
        {
            return Ok(false);
        }
        let mut track = Track::default();
        for pair in located.samples.windows(2) {
            env.cancellation.check(&job.op, Stage::Contact)?;
            let [Some(a), Some(b)] = [pair[0].contact, pair[1].contact] else {
                return Ok(false);
            };
            let mut outside = true;
            let complete = track.trace(
                domain,
                env.part_bvh,
                [a, b],
                env.tolerance.share(ToleranceStage::Contact),
                |_, normal, ends, error, _| {
                    outside &= limits::Run::new(model, ends, normal).misses_slope(range, error);
                    Ok(())
                },
            );
            if complete.is_err() || !outside {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn trace_contacts(
        &self,
        work: &super::WorkPass,
        locator: Option<&chipwise_contact::Locator<'_>>,
        located: &mut super::Located,
    ) -> Result<(), PlanError> {
        use crate::select::{Track, TrackBreak};
        let ResolveCtx { job, env, .. } = self.context;
        let Some(domain) = job.pattern.contact_domain() else {
            return Ok(());
        };
        if !self.contact_selection() && self.avoids.is_none() {
            return Ok(());
        }
        let selection = job.selection();
        let model = job.chart.standard();
        let constrained = selection.slope.is_some() || selection.height.is_some();
        if constrained
            && model.is_none()
            && let Some(pair) = located
                .samples
                .windows(2)
                .find(|pair| pair.iter().all(|p| p.contact.is_some()))
        {
            return Err(PlanError::new(
                &job.op,
                Stage::Contact,
                Some(pair[0].tip),
                PlanErrorKind::ToleranceNotAchievable,
                "This chart supplies no continuous height or outward-normal bound for a contact track. Use an analytic plane or cylinder chart.",
            ));
        }
        let mut track = Track::default();
        let mut eligible =
            |face, normal, ends, error, tri| self.eligible_run(face, normal, ends, error, tri);
        // A new station is legal only where every pose is the same translation
        // of the contact. Variable-axis guides instead request extra stations
        // during locate, where support and orientation can be recertified.
        let can_clip = job.policy.is_constant()
            && located.access.is_none()
            && located.certified_chords.is_empty()
            && located.policy_normals.is_empty();
        // Ordinary tagged guide misses are already rejected by per-pose
        // selection. Explicit surface cuts have no such source tags and
        // cannot fall back to tip-only membership without a witness.
        let require_witness = located.explicit
            && (matches!(selection.target, Target::Faces(_)) || selection.slope.is_some());
        let mut inserts = Vec::new();
        let mut trace = |track: &mut Track, left: &PoseSample, right: &PoseSample| {
            let (Some(a), Some(b)) = (left.contact, right.contact) else {
                return (require_witness && right.kind.is_cutting())
                    .then_some(SplitReason::Trim(TrackBreak::Unresolved));
            };
            track
                .trace(
                    domain,
                    env.part_bvh,
                    [a, b],
                    env.tolerance.share(ToleranceStage::Contact),
                    &mut eligible,
                )
                .err()
                .map(|reason| match reason {
                    TrackBreak::Slope => SplitReason::SlopeLimit,
                    TrackBreak::Height => SplitReason::HeightLimit,
                    TrackBreak::Outside => SplitReason::OffTarget,
                    TrackBreak::Protected => SplitReason::Avoid,
                    other => SplitReason::Trim(other),
                })
        };
        for (i, (pair, split)) in located
            .samples
            .windows(2)
            .zip(&mut located.splits)
            .enumerate()
        {
            env.cancellation.check(&job.op, Stage::Contact)?;
            let (a, b) = (&pair[0], &pair[1]);
            if split.is_some() {
                // The linker may consider adjacent adaptive contact events.
                // A domain break revokes that permission, even where adaptive
                // contact already split the same pair of samples.
                if matches!(
                    split,
                    Some(SplitReason::ContactTransition { .. } | SplitReason::ContactUnresolved)
                ) && let Some(reason) = trace(&mut track, a, b)
                {
                    *split = Some(reason);
                }
                continue;
            }
            *split = trace(&mut track, a, b);
            // A short certified tool chord can still have a non-linear
            // witness track. Bisect that track on its original guide before
            // declining it. Both lifts need independent coverage and the new
            // witness must still apply to the original programmed chord.
            // This neither moves the cutter nor changes its certificate.
            if can_clip
                && a.axis == b.axis
                && *split == Some(SplitReason::Trim(TrackBreak::Unresolved))
                && let Some(s) = located.guide_parameters.as_ref()
                && let Some((point, cast)) = super::policy_point(
                    work,
                    job,
                    Some(s[i].midpoint(s[i + 1])),
                    a,
                    Some(a.axis),
                    None,
                )?
                && matches!(cast, super::GuideCast::ToolAxis)
                && let Some((mid, _)) = self.try_relocate(a, &point, a.axis, locator, cast)?
                && mid.contact.is_some()
                && mid.tip.distance(a.tip.lerp(b.tip, 0.5))
                    <= env.tolerance.share(ToleranceStage::Contact)
                && trace(&mut track, a, &mid).is_none()
                && trace(&mut track, &mid, b).is_none()
            {
                *split = None;
            }
            if !can_clip
                || !matches!(
                    split,
                    Some(
                        SplitReason::OffTarget
                            | SplitReason::HeightLimit
                            | SplitReason::SlopeLimit
                            | SplitReason::Trim(TrackBreak::Gap)
                    )
                )
            {
                continue;
            }
            let crossings = match (model, a.contact, b.contact) {
                (Some(model), Some(left), Some(right)) if constrained => {
                    limits::Run::new(model, [left.point, right.point], left.normal)
                        .crossings(selection)
                }
                _ => Vec::new(),
            };
            let events = track.trim_events([a, b], &selection.target, &crossings);
            if events.is_empty() {
                continue;
            }
            let mut previous = a.clone();
            for (t, face) in events {
                let mut next = b.clone();
                next.tip = a.tip.lerp(b.tip, t);
                next.tag.source = vec![face.0];
                next.contact.as_mut().unwrap().point =
                    a.contact.unwrap().point.lerp(b.contact.unwrap().point, t);
                let parameter = located
                    .guide_parameters
                    .as_ref()
                    .map(|s| s[i] + t * (s[i + 1] - s[i]));
                inserts.push((
                    i,
                    parameter,
                    trace(&mut track, &previous, &next),
                    next.clone(),
                ));
                previous = next;
            }
            *split = trace(&mut track, &previous, b);
        }
        for (i, s, split, pose) in inserts.into_iter().rev() {
            if let Some(s) = s {
                located.guide_parameters.as_mut().unwrap().insert(i + 1, s)
            }
            located.samples.insert(i + 1, pose);
            located.splits.insert(i, split);
        }
        Ok(())
    }

    pub(super) fn selection_min_length(&self) -> f64 {
        if self.contact_selection() {
            crate::select::minimum_contact_length(&self.context.env.tolerance)
        } else {
            0.0
        }
    }

    pub(super) fn selection_reason(
        &self,
        sample: &PoseSample,
        depth: f64,
        tip_only: bool,
        explicit: bool,
    ) -> Option<SplitReason> {
        self.excluded(sample, depth, tip_only, explicit)
            .map(|excluded| excluded.reason)
    }

    /// Why `sample` is outside the selection, if it is, and whether the
    /// value that excludes it was measured rather than missing.
    pub(super) fn excluded(
        &self,
        sample: &PoseSample,
        depth: f64,
        tip_only: bool,
        explicit: bool,
    ) -> Option<Excluded> {
        stats::record(|work| work.selection_pose_checks += 1);
        let job = self.context.job;
        let selection = job.selection();
        let out = |reason, measured| Some(Excluded { reason, measured });
        if let Target::Faces(faces) = &selection.target
            && !(tip_only && sample.contact.is_none())
        {
            let on = sample.contact.and_then(|contact| {
                if explicit {
                    self.touches_face(contact.point, faces)
                } else {
                    match sample.tag.source.as_slice() {
                        [face] if faces.contains(&FaceId(*face)) => Some(true),
                        // The locator returns one triangle. At a trim edge
                        // the same witness belongs to both incident faces.
                        // Keep the actual source for avoid and provenance,
                        // and do not inflate the face by a machining tolerance.
                        [_] => {
                            let bounds = self.context.env.part.bounds();
                            let scale = bounds
                                .min
                                .abs()
                                .max(bounds.max.abs())
                                .max_element()
                                .max(1.0);
                            let roundoff = (128.0 * f64::EPSILON * scale)
                                .min(self.context.env.tolerance.share(ToleranceStage::Contact));
                            self.intersects_faces(contact.point, faces, roundoff)
                        }
                        _ => None,
                    }
                }
            });
            if on != Some(true) {
                return out(SplitReason::OffTarget, on.is_some());
            }
        }
        if let Some(range) = selection.slope {
            let slope = sample.contact.and_then(|contact| {
                if job.pattern.contact_domain().is_some()
                    && let Some(chart) = job.chart.standard()
                {
                    return limits::at(chart, contact.point)
                        .1
                        .map(|n| contact.normal.angle_to(&n));
                }
                job.chart
                    .to_chart(contact.point)
                    .and_then(|point| job.chart.nominal_axis(point, 0.0))
                    .ok()
                    .map(|normal| contact.normal.angle_to(&normal))
                    .filter(|angle| angle.is_finite())
            });
            let extended = || {
                let band = self.crossover?;
                let point = sample.contact?.point;
                let roundoff = 128. * f64::EPSILON * point.abs().max_element().max(1.);
                let hit = self.context.env.part_bvh.closest_point(point, roundoff)?;
                Some(band.covers(hit.triangle, [point; 2]))
            };
            if !slope.is_some_and(|angle| {
                in_range(angle, range)
                    || (angle > range.1
                        && angle <= std::f64::consts::FRAC_PI_2
                        && extended() == Some(true))
            }) {
                return out(SplitReason::SlopeLimit, slope.is_some());
            }
        }
        if let Some(range) = selection.height {
            let point = if tip_only {
                Some(sample.tip)
            } else {
                sample.contact.map(|contact| contact.point)
            };
            let z = point
                .and_then(|point| self.chart_depth(point))
                .filter(|z| z.is_finite());
            if !z.is_some_and(|z| in_range(z, range)) {
                return out(SplitReason::HeightLimit, z.is_some());
            }
        }
        let region = &self.regions[&level_key(depth)];
        if region.is_active(tip_only) {
            let Ok(point) = job.chart.to_chart(sample.tip) else {
                return out(SplitReason::OutsideContainment, false);
            };
            if !region.contains(job.chart, point, self.chart_band(depth), tip_only) {
                return out(SplitReason::OutsideContainment, true);
            }
            match region.footprint_state(
                job.chart,
                self.cutter_bands,
                point,
                pose(sample),
                depth,
                0.0,
            ) {
                Some((margin, _)) if margin >= -self.part_band(depth) => {}
                state => return out(SplitReason::OutsideContainment, state.is_some()),
            }
        }
        None
    }

    /// Whether a contact lies on one of `faces`, or `None` where no face of
    /// the part could be found at it. A contact on an edge touches every
    /// face that meets there, so a cutter flank finishing a selected wall up
    /// to its rim stays on target.
    fn touches_face(&self, point: Point3, faces: &[FaceId]) -> Option<bool> {
        let env = self.context.env;
        let reach = if self.context.job.pattern.contact_domain().is_some() {
            128. * f64::EPSILON
                * env
                    .part
                    .bounds()
                    .min
                    .abs()
                    .max(env.part.bounds().max.abs())
                    .max_element()
                    .max(1.)
        } else {
            env.tolerance.share(ToleranceStage::Contact)
        };
        let bvh = env.part_bvh;
        let nearest = bvh.closest_point(point, reach)?;
        if faces.contains(&nearest.face) {
            return Some(true);
        }
        self.intersects_faces(point, faces, reach)
    }

    fn intersects_faces(&self, point: Point3, faces: &[FaceId], reach: f64) -> Option<bool> {
        let bvh = self.context.env.part_bvh;
        let mut near = Vec::new();
        let bounds = Aabb3::from_points([point]).expanded(reach);
        bvh.triangles_in_aabb(&bounds, &mut near).ok()?;
        Some(near.into_iter().any(|triangle| {
            bvh.closest_point_on_triangle(point, triangle)
                .is_some_and(|hit| hit.distance <= reach && faces.contains(&hit.face))
        }))
    }

    /// Whether selection clipping needs additional samples at this depth.
    /// Retained flats have no recoverable partial pass. The original
    /// analytic curves are checked against them in full.
    pub(super) fn selects_at(&self, depth: f64) -> bool {
        let job = self.context.job;
        self.regions
            .get(&level_key(depth))
            .is_some_and(|region| region.is_active(true))
            || job.selection().height.is_some()
            || job.selection().avoid.iter().any(|zone| {
                !matches!(
                    zone.geometry,
                    crate::select::AvoidGeometry::RetainedFlat { .. }
                )
            })
    }

    /// Whether check-only stations between a pass's vertices are there only
    /// to find where a trim starts and ends, not for any selection.
    pub(super) fn densifies_to_trim(&self, depth: f64) -> bool {
        crate::pipeline::collision::trims(self.context.job) && !self.selects_at(depth)
    }

    pub(super) fn check_only_samples(
        &self,
        guide: &WorkGuide,
        info: PassInfo,
    ) -> Result<CheckOnlySamples, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let parameters = guide_parameters(guide, job)?;
        let points = guide.path.points();
        let sample = |tip, axis| PoseSample {
            tip,
            axis,
            kind: info.kind,
            feed: job.feeds.for_kind(info.kind),
            tag: MoveTag {
                pass: Some(info.id),
                ..MoveTag::default()
            },
            contact: None,
        };
        let selecting = self.selects_at(info.depth);
        // A trimmed pass keeps each stretch that clears, so a chord that
        // cannot be certified whole is sampled finely enough to find them.
        if !self.densifies_to_trim(info.depth) && !selecting {
            return Ok((
                points
                    .iter()
                    .zip(&guide.axes)
                    .map(|(&tip, &axis)| sample(tip, axis))
                    .collect(),
                parameters,
                Vec::new(),
            ));
        }
        let mut samples = vec![sample(points[0], guide.axes[0])];
        let mut distances = vec![parameters[0]];
        let mut certified_chords = Vec::new();
        for (i, pair) in parameters.windows(2).enumerate() {
            let [from, to] = [pair[0], pair[1]];
            let mut segments = AdaptiveOptions::initial_intervals(to - from, CONTACT_SPACING_MM);
            if guide.certify_sparse && segments >= 4.0 && guide.axes[i] == guide.axes[i + 1] {
                env.cancellation.check(&job.op, Stage::Chart)?;
                let tips = [points[i], points[i + 1]];
                let curve = guide
                    .field
                    .curve_at(from - guide.original_start, to - guide.original_start, tips)
                    .unwrap_or(chipwise_geom::Curve3::Line {
                        from: tips[0],
                        to: tips[1],
                    });
                let motion = FixedAxisCurve::new(curve, guide.axes[i]);
                // Keep the dense trim stations whenever the entire motion
                // is inconclusive. Record the sweep on the original adjacent
                // pair. The resolver still checks selection and any new
                // chord created by a split or changed pose.
                if (!selecting || self.selection_chord(&motion, info.depth, true).is_none())
                    && self
                        .motion_gouge_bound(&motion, Stage::Clearance, env.tolerance.total())
                        .is_ok_and(|bound| bound.is_some())
                {
                    segments = 1.0;
                    certified_chords.push(samples.len());
                }
            }
            let cannot_sample = || {
                PlanError::new(
                    &job.op,
                    Stage::Chart,
                    Some(points[i]),
                    PlanErrorKind::ToleranceNotAchievable,
                    "The selected pass exceeds the supported sampling resolution.",
                )
            };
            if !segments.is_finite() || segments >= usize::MAX as f64 {
                return Err(cannot_sample());
            }
            let segments = segments as usize;
            samples.try_reserve(segments).map_err(|_| cannot_sample())?;
            distances
                .try_reserve(segments)
                .map_err(|_| cannot_sample())?;
            for j in 1..segments {
                env.cancellation.check(&job.op, Stage::Chart)?;
                let fraction = j as f64 / segments as f64;
                let s = (to - from).mul_add(fraction, from);
                let tip = guide.field.at(job, s - guide.original_start)?.0.guide;
                let axis =
                    slerp(guide.axes[i], guide.axes[i + 1], fraction).ok_or_else(cannot_sample)?;
                samples.push(sample(tip, axis));
                distances.push(s);
            }
            samples.push(sample(points[i + 1], guide.axes[i + 1]));
            distances.push(to);
        }
        if self.densifies_to_trim(info.depth)
            && job.collision_response == super::CollisionResponse::Trim
            && samples.len() > certified_chords.len() + 1
        {
            return self.refine_trim(guide, samples, distances, &certified_chords);
        }
        Ok((samples, distances, certified_chords))
    }

    /// Bracket a change in clearance on the original guide, before the
    /// normal pose and sweep checks. Add both sides of each transition so
    /// the ledger and the retained piece agree to within the tolerance.
    fn refine_trim(
        &self,
        guide: &WorkGuide,
        samples: Vec<PoseSample>,
        distances: Vec<f64>,
        certified: &[usize],
    ) -> Result<CheckOnlySamples, PlanError> {
        let ResolveCtx { job, env, .. } = self.context;
        let tolerance = env.tolerance.total() * 0.5;
        let clear = |sample: &PoseSample| -> Result<bool, PlanError> {
            env.cancellation.check(&job.op, Stage::Clearance)?;
            Ok(self.machine_pose(sample).is_none()
                && self.pose_clear(&self.pose_report(sample, Stage::Clearance)?))
        };
        let mut refined = Vec::with_capacity(samples.len());
        let mut parameters: Vec<f64> = Vec::with_capacity(samples.len());
        let mut certificates = Vec::new();
        let mut previous_clear = None;
        for (i, (sample, distance)) in samples.into_iter().zip(distances).enumerate() {
            if certified.binary_search(&i).is_ok() {
                certificates.push(refined.len());
                previous_clear = None;
            } else if let Some(previous) = refined.last() {
                let previous: &PoseSample = previous;
                let from = *parameters.last().expect("one parameter per pose");
                if previous.axis == sample.axis && distance - from > tolerance {
                    let start_clear = match previous_clear {
                        Some(value) => value,
                        None => clear(previous)?,
                    };
                    let end_clear = clear(&sample)?;
                    previous_clear = Some(end_clear);
                    if start_clear != end_clear {
                        let (mut lo, mut hi) = (from, distance);
                        while hi - lo > tolerance {
                            let mid = lo.midpoint(hi);
                            if mid == lo || mid == hi {
                                break;
                            }
                            let mut probe = sample.clone();
                            probe.tip = guide.field.at(job, mid - guide.original_start)?.0.guide;
                            if clear(&probe)? == start_clear {
                                lo = mid;
                            } else {
                                hi = mid;
                            }
                        }
                        for s in [lo, hi] {
                            if s > from && s < distance {
                                let mut pose = sample.clone();
                                pose.tip = guide.field.at(job, s - guide.original_start)?.0.guide;
                                refined.push(pose);
                                parameters.push(s);
                            }
                        }
                    }
                } else {
                    previous_clear = None;
                }
            }
            refined.push(sample);
            parameters.push(distance);
        }
        Ok((refined, parameters, certificates))
    }

    pub(super) fn selection_chord(
        &self,
        motion: &dyn PoseCurve,
        depth: f64,
        tip_only: bool,
    ) -> Option<SplitReason> {
        let job = self.context.job;
        let region = &self.regions[&level_key(depth)];
        let height = job.selection().height.filter(|_| tip_only);
        let has_area = region.is_active(tip_only);
        if !has_area && height.is_none() {
            return None;
        }
        stats::record(|work| work.selection_chord_checks += 1);
        let band = self.chart_band(depth);
        let model = job.chart.standard();
        let footprint_band = self.part_band(depth);
        let height_band = self
            .context
            .env
            .tolerance
            .share(ToleranceStage::Tessellation);
        let mut pending = vec![(0.0_f64, 1.0_f64, 0)];
        while let Some((from, to, level)) = pending.pop() {
            let mid = from.midpoint(to);
            let pose = motion.pose(mid);
            let tip = pose.tip;
            let travel = motion
                .displacement_bound(from, mid)
                .max(motion.displacement_bound(mid, to));
            let (clearance, footprint_certified) = if has_area {
                let Ok(point) = job.chart.to_chart(tip) else {
                    return Some(SplitReason::OutsideContainment);
                };
                let Some((margin, footprint_travel)) = region.footprint_state(
                    job.chart,
                    self.cutter_bands,
                    point,
                    pose,
                    depth,
                    travel,
                ) else {
                    return Some(SplitReason::OutsideContainment);
                };
                if margin < -footprint_band {
                    return Some(SplitReason::OutsideContainment);
                }
                (
                    region.signed_clearance(job.chart, point, tip_only),
                    margin + footprint_band >= footprint_travel,
                )
            } else {
                (f64::INFINITY, true)
            };
            if clearance < -band {
                return Some(SplitReason::OutsideContainment);
            }
            let (height_certified, radial) = if let Some(range) = height {
                let Some(z) = self.chart_depth(tip).filter(|z| in_range(*z, range)) else {
                    return Some(SplitReason::HeightLimit);
                };
                (
                    (z - range.0).min(range.1 - z) + height_band >= travel,
                    Some(z),
                )
            } else {
                (true, None)
            };
            let chart_travel = match model {
                Some(StandardChart::Cylinder { radius, .. }) if has_area => {
                    let z = radial
                        .or_else(|| self.chart_depth(tip))
                        .unwrap_or(f64::NEG_INFINITY);
                    let min_radius = radius + z - travel;
                    if min_radius > 0.0 {
                        travel * (radius / min_radius).max(1.0)
                    } else {
                        f64::INFINITY
                    }
                }
                None if has_area => region
                    .level_stretches
                    .map_or(travel, |[min, _]| travel / min),
                _ => travel,
            };
            let chart_certified =
                !has_area || (clearance + band >= chart_travel && footprint_certified);
            if chart_certified && height_certified {
                continue;
            }
            if level >= MAX_CHORD_DEPTH || self.context.env.cancellation.is_cancelled() {
                return Some(if chart_certified {
                    SplitReason::HeightLimit
                } else {
                    SplitReason::OutsideContainment
                });
            }
            pending.push((mid, to, level + 1));
            pending.push((from, mid, level + 1));
        }
        None
    }

    pub(super) fn selects_tip_motion(&self, depth: f64, tip_only: bool) -> bool {
        self.regions[&level_key(depth)].is_active(tip_only)
            || (tip_only && self.context.job.selection().height.is_some())
    }

    fn part_band(&self, depth: f64) -> f64 {
        let share = self
            .context
            .env
            .tolerance
            .share(ToleranceStage::Tessellation);
        (share - self.regions[&level_key(depth)].deviation_mm).max(1.0e-9)
    }

    fn chart_band(&self, depth: f64) -> f64 {
        let part = self.part_band(depth);
        match self.context.job.chart.standard() {
            Some(StandardChart::Cylinder { radius, .. }) if radius + depth > 0.0 => {
                let band = part * (radius / (radius + depth)).max(1.0);
                if band.is_finite() { band } else { part }
            }
            None => self.regions[&level_key(depth)]
                .level_stretches
                .map_or(part, |[_, max]| part / max),
            _ => part,
        }
    }

    fn chart_depth(&self, point: Point3) -> Option<f64> {
        let chart = self.context.job.chart;
        if let Some(model) = chart.standard() {
            return Some(limits::at(model, point).0);
        }
        let coordinates = chart.to_chart(point).ok()?;
        let zero = chart.lift(coordinates, 0.0).ok()?;
        Some((point - zero.point).dot(zero.normal.get()))
    }

    pub(super) fn avoid_sweep(
        &self,
        motion: &dyn PoseCurve,
        stage: Stage,
    ) -> Result<Option<AvoidHit<'_>>, PlanError> {
        let context = &self.context;
        self.avoids
            .map_or(Ok(None), |avoids| {
                avoids.sweep_hit(context.env.assembly, motion, context.sweep)
            })
            .map_err(|error| {
                PlanError::contact(&context.job.op, stage, Some(motion.pose(1.0).tip), error)
            })
    }
}

fn in_range(value: f64, (min, max): (f64, f64)) -> bool {
    let roundoff = |bound: f64| 32.0 * f64::EPSILON * value.abs().max(bound.abs()).max(1.0);
    value.is_finite() && value >= min - roundoff(min) && value <= max + roundoff(max)
}

#[cfg(test)]
mod tests {
    use super::in_range;

    #[test]
    fn a_missing_height_endpoint_does_not_dilute_the_other_limit() {
        assert!(!in_range(-3.0, (-2.0, f64::MAX)));
        assert!(!in_range(3.0, (-f64::MAX, 2.0)));
        assert!(in_range(-2.0, (-2.0, f64::MAX)));
        assert!(in_range(2.0, (-f64::MAX, 2.0)));
    }
}
