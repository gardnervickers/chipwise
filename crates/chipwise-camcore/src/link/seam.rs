//! Alternative starts on a freely startable loop. A seam can divide one
//! primitive and cyclically permutes the cuts. It never joins endpoints,
//! reverses a cut or changes the order of two passes.

use std::collections::BTreeSet;

use chipwise_geom::{Curve3, Point3};
use chipwise_toolpath::{CompensationSide, MoveKind, ValidateOptions};

use crate::pipeline::{CutAudit, PlanError, ResolvedPass, audit_cuts, resolved_curve};

use super::{
    check::{ANGULAR_EPS, CURVE_EPS, Checks},
    conformance::{self, Verdict},
    entry::split,
    order::{PieceOrder, endpoint},
};

/// Keep both ends of every pattern-approved connection, even if its
/// neighbour is later left out. Pieces of a split share a pass id.
pub(super) fn mark_loops(passes: &[ResolvedPass], schedule: &mut [PieceOrder]) {
    let mut fixed = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for pass in passes {
        if let Some(link) = pass.info.finish_link {
            fixed.insert(link.from);
            fixed.insert(pass.info.id);
        }
        if !seen.insert(pass.info.id) {
            fixed.insert(pass.info.id);
        }
    }
    for item in schedule {
        let pass = &passes[item.index];
        item.start = if !fixed.contains(&pass.info.id) && independent_loop(pass) {
            super::order::Start::Free
        } else {
            super::order::Start::Fixed
        };
    }
}

fn independent_loop(pass: &ResolvedPass) -> bool {
    let samples = &pass.samples;
    let first = &samples[0];
    let axis = first.axis.get();
    let aligned = |count| count == 0 || count == samples.len();
    !pass.info.prepared_entry
        && pass.info.wear.is_none()
        && pass.info.closed_cavity_depth_mm.is_none()
        && pass.split_before.is_none()
        && pass.split_after.is_none()
        && samples.last().unwrap().tip == first.tip
        && aligned(pass.axis_decisions.len())
        && aligned(pass.off_contact.len())
        && pass.off_contact.iter().all(Option::is_none)
        && pass
            .guide_parameters
            .as_ref()
            .is_none_or(|p| p.len() == samples.len())
        && samples.iter().all(|sample| {
            sample.axis == first.axis
                && sample.kind == MoveKind::Cut
                && sample.tag.compensation == CompensationSide::Off
                && sample.tag.wear.is_none()
                && !sample.tag.chip_clearance
                && (sample.tip - first.tip).dot(axis).abs() <= CURVE_EPS
        })
        && pass.curves.iter().all(|curve| match curve {
            Curve3::Line { .. } => true,
            Curve3::Arc { normal, .. } => normal.get().dot(axis).abs() >= 1.0 - ANGULAR_EPS,
            Curve3::Helix { .. } => false,
        })
}

/// The caller also checks `movable_start` for dependencies on other pieces.
/// Keep the existing seam on a tie. Only rotate once, after the search.
pub(super) fn preferred(
    pass: &ResolvedPass,
    start: Option<Point3>,
    end: Option<Point3>,
) -> Option<ResolvedPass> {
    let station = preferred_station(pass, start, end)?;
    rotate(pass, station.index, station.distance)
}

/// Score a free loop during ordering without copying the loop per proposal.
pub(super) fn preferred_gap(pass: &ResolvedPass, point: Point3, incoming: bool) -> Option<f64> {
    preferred_station(
        pass,
        incoming.then_some(point),
        (!incoming).then_some(point),
    )
    .map(|s| s.gap)
}

struct Station {
    index: usize,
    distance: f64,
    gap: f64,
}

fn preferred_station(
    pass: &ResolvedPass,
    start: Option<Point3>,
    end: Option<Point3>,
) -> Option<Station> {
    let target = start.or(end)?;
    let continuity = ValidateOptions::default().continuity;
    if pass.samples.len() < 2 || !independent_loop(pass) || pass.info.finish_link.is_some() {
        return None;
    }
    let cost = |a: Point3, b: Point3| {
        start.map_or(0., |p| a.distance(p)) + end.map_or(0., |p| b.distance(p))
    };
    let mut best = None;
    let mut gap = cost(endpoint(pass, true), endpoint(pass, false));
    for (index, pair) in pass.samples.windows(2).enumerate() {
        let curve = resolved_curve(pass, index, pair);
        let mut offer = |distance, point| {
            let score = cost(point, point);
            if score < gap {
                best = Some(Station {
                    index,
                    distance,
                    gap: score,
                });
                gap = score;
            }
        };
        if index > 0
            && smooth_join(
                resolved_curve(pass, index - 1, &pass.samples[index - 1..=index]),
                curve,
            )
        {
            offer(0., pair[0].contact.map_or(pair[0].tip, |c| c.point));
        }
        if pass.axis_decisions.get(index) != pass.axis_decisions.get(index + 1) {
            continue;
        }
        let length = curve.length();
        let mut interior = |s: f64| {
            if s > continuity && length - s > continuity {
                // As in rotate(), an interior split has no contact witness.
                offer(s, curve.point_at(s));
            }
        };
        // If the projection falls beyond a sharp corner, keep a legal
        // interior station as in alternatives().
        interior(length * 0.5);
        let s = projection(curve, target);
        interior(s);
        if let Some((a, b)) = start.zip(end) {
            let t = projection(curve, b);
            interior(t);
            // A single loop serves both picks. On a line, unfold their
            // perpendicular offsets onto opposite sides. The straight
            // segment between them crosses at the minimum summed distance.
            if let Curve3::Line { from, to } = curve {
                let along = (to - from) / length;
                let h = (a - from - along * s).length();
                let k = (b - from - along * t).length();
                if h + k > 0. {
                    interior(s + (t - s) * (h / (h + k)));
                }
                continue;
            }
            // On an arc, also refine locally in four equal subarcs, keeping
            // both individual radial projections as candidates.
            let count = 4;
            let score = |s| {
                let p = curve.point_at(s);
                a.distance(p) + b.distance(p)
            };
            for i in 0..count {
                let mut lo = length * i as f64 / count as f64;
                let mut hi = length * (i + 1) as f64 / count as f64;
                for _ in 0..56 {
                    if hi - lo <= CURVE_EPS {
                        break;
                    }
                    let third = (hi - lo) / 3.;
                    if score(lo + third) <= score(hi - third) {
                        hi -= third;
                    } else {
                        lo += third;
                    }
                }
                interior((lo + hi) * 0.5);
            }
        }
    }
    best
}

/// Directed distance along the supporting line or circle. An arc may be
/// inclined or sweep past pi. Its normal determines the positive sense.
fn projection(curve: Curve3, p: Point3) -> f64 {
    match curve {
        Curve3::Line { from, to } => (p - from).dot(to - from) / curve.length(),
        Curve3::Arc {
            from,
            center,
            normal,
            ..
        } => {
            let axis = normal.get();
            let radius = from - center;
            let radial = radius - axis * radius.dot(axis);
            let v = p - center;
            let angle = chipwise_trig::atan2(axis.dot(radial.cross(v)), radial.dot(v));
            angle.rem_euclid(std::f64::consts::TAU) * radial.length()
        }
        Curve3::Helix { .. } => unreachable!("independent loops exclude helices"),
    }
}

/// When a route fails, try the existing cutting stations before
/// dividing another primitive. They include exact joins that need no
/// new contact point. A sharp join still owes open entry and exit and
/// every requested lead. Spread a bounded sample across dense contours.
pub(super) fn recovery_stations(
    pass: &ResolvedPass,
    limit: usize,
) -> impl Iterator<Item = ResolvedPass> + '_ {
    let segments = pass.samples.len() - 1;
    let divisions = segments.min(limit + 1);
    (1..divisions)
        .filter_map(move |k| rotate(pass, k * segments / divisions, 0.))
        .chain(alternatives(pass))
}

/// Try nearby stations first, measured along the whole loop. This keeps
/// successive offsets consistent even if a different edge is slightly longer.
/// Keep the longest primitive's midpoint as a final option. Don't put a
/// new start at a corner or make a tiny stub.
pub(super) fn alternatives(pass: &ResolvedPass) -> impl Iterator<Item = ResolvedPass> + '_ {
    let mut length = 0.0;
    let mut longest = 0.0;
    let mut middle = 0.0;
    let ends: Vec<_> = pass
        .samples
        .windows(2)
        .enumerate()
        .map(|(i, pair)| {
            let len = resolved_curve(pass, i, pair).length();
            if len > longest {
                longest = len;
                middle = length + len / 2.0;
            }
            length += len;
            length
        })
        .collect();
    let stations = [0.125, 0.875, 0.25, 0.75, 0.375, 0.625, 0.5];
    let continuity = ValidateOptions::default().continuity;
    let mut tried = Vec::new();
    stations
        .into_iter()
        .map(move |f| f * length)
        .chain(std::iter::once(middle))
        .filter_map(move |s| {
            let curve = |i: usize| resolved_curve(pass, i, &pass.samples[i..i + 2]);
            let i = ends.partition_point(|&end| end <= s + continuity);
            let from = if i == 0 { 0.0 } else { ends[i - 1] };
            let to = *ends.get(i)?;
            let at = if s - from > continuity {
                s
            } else if i > 0 && smooth_join(curve(i - 1), curve(i)) {
                // A circle represented by quadrants offers exactly the
                // same joins as a single arc. Keep the existing sample.
                from
            } else {
                (from + to) / 2.0
            };
            if tried
                .iter()
                .any(|&other: &f64| (at - other).abs() <= CURVE_EPS)
            {
                return None;
            }
            tried.push(at);
            rotate(pass, i, at - from)
        })
}

fn smooth_join(before: Curve3, after: Curve3) -> bool {
    before.length() > CURVE_EPS
        && after.length() > CURVE_EPS
        && before
            .tangent_at(before.length())
            .get()
            .dot(after.tangent_at(0.).get())
            >= 1. - ANGULAR_EPS
}

/// Pose records follow the original vertices; feed, kind and provenance
/// belong to the arriving edge. The new end inherits the divided edge's
/// intent, but no contact witness at an unsampled interior point.
fn rotate(pass: &ResolvedPass, i: usize, distance: f64) -> Option<ResolvedPass> {
    let mut rotated = pass.clone();
    if i != 0 || distance != 0.0 {
        // A new visit to the same point is a different start station.
        rotated.info.entry_runway = None;
    }
    if !rotated.curves.is_empty() {
        rotated.curves.rotate_left(i);
    }
    // Samples 1..=n carry the n incoming moves. Duplicate the final
    // sample at the front so every move keeps its original destination.
    fn cycle<T: Clone>(values: &mut [T], i: usize) {
        if let Some((start, moves)) = values.split_first_mut() {
            moves.rotate_left(i);
            *start = moves.last().unwrap().clone();
        }
    }
    cycle(&mut rotated.samples, i);
    cycle(&mut rotated.axis_decisions, i);
    if let Some(params) = &mut rotated.guide_parameters {
        cycle(params, i);
    }
    if distance == 0.0 {
        return Some(rotated);
    }

    let curve = resolved_curve(pass, i, &pass.samples[i..i + 2]);
    let (head, tail) = split(curve, distance)?;
    // Geometric subdivision can resolve distances too short to emit as
    // individual moves. Check both actual lengths after rounding before
    // exposing either half as a candidate. Keep the source cut intact.
    let continuity = ValidateOptions::default().continuity;
    if head.length() <= continuity || tail.length() <= continuity {
        return None;
    }
    if conformance::subdivision(curve, &[head, tail]) != Verdict::Conforms {
        return None;
    }
    let mut seam = pass.samples[i + 1].clone();
    seam.tip = head.end();
    seam.contact = None;
    rotated.samples[0] = seam.clone();
    rotated.samples.push(seam);
    if let (Some(params), Some(source)) = (&mut rotated.guide_parameters, &pass.guide_parameters) {
        let s = source[i] + (source[i + 1] - source[i]) * (distance / curve.length());
        params[0] = s;
        params.push(s);
    }
    if !rotated.axis_decisions.is_empty() {
        let decision = pass.axis_decisions[i + 1];
        if decision != pass.axis_decisions[i] {
            return None;
        }
        rotated.axis_decisions[0] = decision;
        rotated.axis_decisions.push(decision);
    }
    if !rotated.off_contact.is_empty() {
        rotated.off_contact.push(None);
    }
    if !rotated.curves.is_empty() {
        rotated.curves[0] = tail;
        rotated.curves.push(head);
    }
    Some(rotated)
}

/// Only the two new subcurves differ from the scheduled, audited moves.
/// They get their own scene and finish checks before this start can win.
pub(super) fn audit(checks: &Checks<'_, '_, '_>, pass: &ResolvedPass) -> Result<(), PlanError> {
    let n = pass.samples.len();
    let first = pass.slice(0..2);
    let last = pass.slice(n - 2..n);
    audit_cuts(
        &[(&first, false), (&last, false)],
        checks.job,
        checks.env,
        CutAudit::ALL,
    )?;
    if let Some(finish) = checks.finish_stock {
        finish.pass(&first)?;
        finish.pass(&last)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        link::order::reverse_piece,
        pattern::{EntryRunway, PassInfo},
    };
    use chipwise_geom::Unit3;
    use chipwise_toolpath::{Feed, PoseSample};

    #[test]
    fn only_the_original_directed_start_keeps_its_runway() {
        let seam = Point3::new(3.0, -2.0, 9.0);
        let mut info = PassInfo::cut(7, 0.0);
        info.entry_runway = Some(EntryRunway {
            join: seam,
            inside: seam + Point3::Z,
        });
        let pass = ResolvedPass {
            info,
            // Visit the original tip twice before completing the path.
            samples: [seam, seam + Point3::Y, seam, seam + Point3::Z, seam]
                .map(|tip| PoseSample {
                    tip,
                    axis: Unit3::X,
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(100.0),
                    tag: Default::default(),
                    contact: None,
                })
                .into(),
            curves: Vec::new(),
            guide_parameters: None,
            axis_decisions: Vec::new(),
            off_contact: Vec::new(),
            split_before: None,
            split_after: None,
        };
        let same = rotate(&pass, 0, 0.0).unwrap();
        let moved = rotate(&pass, 2, 0.0).unwrap();
        assert_eq!(same.info.entry_runway, info.entry_runway);
        assert_eq!(moved.samples[0].tip, seam);
        assert_eq!(moved.info.entry_runway, None);

        let reversed = reverse_piece(&pass);
        assert_eq!(reversed.samples[0].tip, seam);
        assert_eq!(reversed.info.entry_runway, None);
        let restored_geometry = reverse_piece(&reversed);
        assert_eq!(restored_geometry.samples, pass.samples);
        assert_eq!(restored_geometry.info.entry_runway, None);
    }
}
