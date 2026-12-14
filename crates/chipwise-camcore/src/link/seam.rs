//! Alternative starts on a freely startable loop. A seam can divide one
//! primitive and cyclically permutes the cuts. It never joins endpoints,
//! reverses a cut or changes the order of two passes.

use std::collections::BTreeSet;

use chipwise_geom::Curve3;
use chipwise_toolpath::{CompensationSide, MoveKind};

use crate::pipeline::{CutAudit, PlanError, ResolvedPass, audit_cuts, resolved_curve};

use super::{
    check::{ANGULAR_EPS, CURVE_EPS, Checks},
    entry::split,
    order::PieceOrder,
};

/// Keep both ends of every pattern-approved connection, even if its
/// neighbour is later left out. Pieces of a split share a pass id.
pub(super) fn mark_loops(passes: &[ResolvedPass], schedule: &mut [PieceOrder]) {
    let mut fixed = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for pass in passes {
        if let Some(from) = pass.info.finish_link_from {
            fixed.insert(from);
            fixed.insert(pass.info.id);
        }
        if !seen.insert(pass.info.id) {
            fixed.insert(pass.info.id);
        }
    }
    for item in schedule {
        let pass = &passes[item.index];
        item.movable_start = !fixed.contains(&pass.info.id) && independent_loop(pass);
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
    let mut tried = Vec::new();
    stations
        .into_iter()
        .map(move |f| f * length)
        .chain(std::iter::once(middle))
        .filter_map(move |s| {
            let curve = |i: usize| resolved_curve(pass, i, &pass.samples[i..i + 2]);
            let i = ends.partition_point(|&end| end <= s + CURVE_EPS);
            let from = if i == 0 { 0.0 } else { ends[i - 1] };
            let to = *ends.get(i)?;
            let at = if s - from > CURVE_EPS {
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
