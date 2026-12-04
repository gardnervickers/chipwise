//! Certify the usable prefix of a directed wall run into a dead end.

use super::inventory::mark;
use crate::section::{PassFamily, Point};

use super::super::{
    Block, EPS, Join, Planner, Shape, Trial,
    contour::Contour,
    field::Polygon,
    geometry::{CutChords, add, distance, left, lerp, scale, sub, unit},
    material::Material,
    motion::{CutRejection, CutReplay},
};
use super::{arrival, closed, passes, remaining_after_pass, wall};

/// The wall supplies a directed chain. A committed bank supplies free
/// headings. Both feed each new chord through this section certificate.
pub(super) fn certify_floor_chord(
    section: &mut CutReplay,
    a: Point,
    b: Point,
    finishing: bool,
) -> Result<f64, CutRejection> {
    section.sweep_peak(a, b, true, finishing)
}

pub(in crate::plan) fn continue_from_border(planner: &mut Planner<'_>, first: usize) {
    super::bites::at_commit(planner, first);
}

/// Recover a narrow stock rim from the cleared exterior bank after the
/// regular front stops. Start near the wall on the next unloaded side.
pub(super) fn finish_exterior_rim(planner: &mut Planner<'_>, frame: super::frame::Frame) -> bool {
    mark("wedge.rim");
    let section = &planner.level.section;
    let stock = Polygon::new(&section.stock_polylines);
    if !arrival::has_schedule(planner)
        || section
            .wall_offset_polylines
            .iter()
            .flatten()
            .any(|&p| stock.contains(p))
    {
        return false;
    }
    let mut remaining = planner.material.residue_cells().count();
    let before = remaining;
    mark("wedge.rim_eligible");
    let mut walls = wall::contours(planner);
    let current = planner.current();
    walls.sort_by(|a, b| super::compare_contours(a, b, current, planner.radius, frame));
    for wall in walls {
        mark("wedge.rim_whole");
        if let Some((after, trial, _)) = rim_span(planner, &wall.points, remaining) {
            mark("wedge.rim_whole_committed");
            planner.commit_as(trial, PassFamily::WallOffset);
            remaining = after;
        }
        // Work from short overlapping spans so a blocked approach does not
        // hide the already cleared start of the next wall piece.
        let mut i = 0;
        while i + 1 < wall.points.len() {
            mark("wedge.rim_piece");
            let mut end = rim_span_end(&wall.points, i, planner.radius);
            if let Some((mut after, mut trial, offset)) =
                rim_span(planner, &wall.points[i..=end], remaining)
            {
                if let Some(offset) = offset {
                    while end + 1 < wall.points.len() {
                        let next = rim_span_end(&wall.points, end, planner.radius);
                        let last = rim_span_end(&wall.points, next, planner.radius);
                        let joined = [last, next].into_iter().find_map(|through| {
                            join_rim_span(
                                planner,
                                &trial,
                                &wall.points[end + 1..=through],
                                offset,
                                after,
                            )
                            .map(|(residue, joined)| (through, residue, joined))
                        });
                        let Some((through, residue, joined)) = joined else {
                            break;
                        };
                        end = through;
                        after = residue;
                        trial = joined;
                    }
                }
                mark("wedge.rim_piece_committed");
                planner.commit_as(trial, PassFamily::WallOffset);
                remaining = after;
            }
            i = end;
        }
    }
    remaining < before
}

fn rim_span_end(points: &[Point], start: usize, radius: f64) -> usize {
    let mut end = start;
    let mut length = 0.0;
    for chord in points[start..].windows(2) {
        length += distance(chord[0], chord[1]);
        end += 1;
        if length >= 2.0 * radius {
            break;
        }
    }
    end
}

fn join_rim_span(
    planner: &mut Planner<'_>,
    original: &Trial,
    next: &[Point],
    offset: Point,
    remaining: usize,
) -> Option<(usize, Trial)> {
    mark("wedge.rim_join");
    let mut chain = original.chain.clone();
    chain.extend(next.iter().map(|&p| add(p, offset)));
    let count = chain.len();
    let prefix = original.chain.len() - 1;
    let joined = certify_chain(
        planner,
        chain,
        original.wall_contour_start.unwrap_or(0),
        false,
    )
    .ok()?;
    if joined.chain.len() != count
        || !joined.chain.starts_with(&original.chain)
        || !joined.clear_chords.starts_with(&original.clear_chords)
        || planner
            .contour_air(&joined)
            .iter()
            .any(|&(_, end, down)| !down && end >= prefix)
    {
        return None;
    }
    let prior = closed::prior_bodies(planner, PassFamily::WallOffset);
    if !rim_clear_of_prior(planner, &prior, &joined) {
        return None;
    }
    let after = remaining_after_pass(remaining, &joined.material)?;
    mark("wedge.rim_join_accepted");
    Some((after, joined))
}

fn rim_clear_of_prior(planner: &Planner<'_>, prior: &CutChords, trial: &Trial) -> bool {
    trial
        .chain
        .windows(2)
        .zip(&trial.clear_chords)
        .all(|(chord, clear)| *clear || !super::crossings::crosses_prior(planner, prior, chord))
}

fn rim_span(
    planner: &mut Planner<'_>,
    span: &[Point],
    remaining: usize,
) -> Option<(usize, Trial, Option<Point>)> {
    if span.windows(2).all(|chord| {
        planner
            .material
            .clear_capsule(chord[0], chord[1], planner.radius)
    }) {
        return None;
    }
    let mut best = None;
    let prior = closed::prior_bodies(planner, PassFamily::WallOffset);
    let (&first, &last) = span.first().zip(span.last())?;
    let contour = Contour {
        points: span.to_vec(),
        closed: false,
    };
    mark("wedge.rim_exact");
    if let Ok(run) = wall::recover_span(planner, &contour, remaining, 0.0) {
        let mut trial = run.cut.trial;
        if let Some(after) = remaining_after_pass(remaining, &trial.material)
            && rim_clear_of_prior(planner, &prior, &trial)
            && (run.scheduled || arrival::check_wall(planner, &mut trial).is_ok())
        {
            mark("wedge.rim_exact_ranked");
            best = Some((after, trial, None));
        }
    }
    if distance(first, last) > 3.0 * planner.radius {
        return best;
    }
    for run in inset_runs(planner, span) {
        let outcome = certify_with_leads(planner, &run, false, GapReport::Ignore);
        if let Some(trial) = outcome.trial
            && let Some(after) = remaining_after_pass(remaining, &trial.material)
            && best.as_ref().is_none_or(|(old, _, _)| after < *old)
            && rim_clear_of_prior(planner, &prior, &trial)
        {
            // Only a cut that reached its own span's end can continue on
            // that same inset. A partial cut keeps the old one-span retry.
            let offset = trial
                .chain
                .last()
                .zip(run.last())
                .zip(span.last())
                .filter(|&((&to, &end), _)| {
                    distance(to, end) <= crate::tolerance::chart_roundoff(planner.radius)
                })
                .map(|((_, &end), &wall)| sub(end, wall));
            mark("wedge.rim_inset_ranked");
            best = Some((after, trial, offset));
        }
    }
    best
}

/// Preserve a complete wall recovery. A refused strip can instead advance
/// from the swept side on an inset of the same directed wall.
pub(super) fn recover_wall(
    planner: &mut Planner<'_>,
    span: &Contour,
    remaining: usize,
    minimum_body: f64,
) -> Result<wall::Run, Block> {
    mark("wedge.split_recovery");
    let failure = match wall::recover_span(planner, span, remaining, minimum_body) {
        Ok(candidate) => {
            mark("wedge.split_exact_accepted");
            return Ok(candidate);
        }
        Err(failure) => failure,
    };
    if minimum_body > 0.0 {
        return Err(failure);
    }
    let enclosed = span.points.windows(2).any(|chord| {
        let inward = left(unit(sub(chord[1], chord[0])));
        let bank = add(lerp(chord[0], chord[1], 0.5), scale(inward, planner.step));
        planner.field.legal(bank, bank) && planner.field.enclosed_at(bank)
    });
    let Some((&first, &last)) = span.points.first().zip(span.points.last()) else {
        return Err(failure);
    };
    if enclosed || distance(first, last) > 3.0 * planner.radius {
        return Err(failure);
    }
    let trace = crate::spike_flag("S5_TRACE_SOLVED_FIELD").is_some();
    if trace {
        eprintln!(
            "wedge recovery {first:?} to {last:?}, {} stations: {}",
            span.points.len(),
            failure.reason
        );
    }
    let prior = closed::prior_bodies(planner, crate::section::PassFamily::WallOffset);
    let mut best = None;
    let current = planner.current();
    let mut left_at_allowance = None;
    for run in inset_runs(planner, &span.points) {
        mark("wedge.split_inset");
        let report = if trace {
            GapReport::All
        } else if left_at_allowance.is_none() {
            GapReport::Allowance
        } else {
            GapReport::Ignore
        };
        let outcome = certify_with_leads(planner, &run, true, report);
        if trace {
            eprintln!(
                "wedge trial {:?} to {:?}: peak {:?}, leftover {:?}",
                run.first(),
                run.last(),
                outcome.trial.as_ref().map(|t| t.peak),
                outcome
                    .leftover
                    .as_ref()
                    .map(|g| (g.location, g.area_mm2, g.reason))
            );
        }
        if let Some(gap) = outcome
            .leftover
            .filter(|gap| gap.reason == ENGAGEMENT_AT_ALLOWANCE)
        {
            left_at_allowance.get_or_insert(gap);
        }
        if let Some(trial) = outcome.trial {
            rank_wall(planner, &prior, &mut best, remaining, true, trial);
        }
        // Starting at the last wall station avoids a separate transfer
        // through the loaded side of the wedge.
        if let Some(current) = current {
            for (i, &p) in run.iter().take(run.len().saturating_sub(1)).enumerate() {
                if distance(current, p) > 0.5 * planner.step {
                    continue;
                }
                let chain = std::iter::once(current)
                    .chain(
                        run[i..]
                            .iter()
                            .copied()
                            .filter(|&p| distance(current, p) > EPS),
                    )
                    .collect();
                if let Ok(candidate) = certify_chain(planner, chain, 0, true) {
                    rank_wall(planner, &prior, &mut best, remaining, false, candidate);
                }
            }
        }
    }
    if let Some((_, trial)) = best {
        mark("wedge.split_inset_accepted");
        let (ending, exit) = exit(planner, &trial);
        return Ok(wall::Run {
            cut: passes::Candidate {
                trial,
                endings: Some([passes::Ending::Cleared, ending]),
            },
            exit,
            scheduled: true,
        });
    }
    if let Some(gap) = left_at_allowance {
        mark("wedge.split_allowance_gap");
        let stop = Block {
            at: gap.location,
            reason: gap.reason,
        };
        planner.stops.push(stop);
        return Err(stop);
    }
    Err(failure)
}

pub(super) fn scheduled_wall(
    planner: &mut Planner<'_>,
    mut candidate: wall::Run,
    remaining: usize,
    minimum_body: f64,
) -> Result<wall::Run, Block> {
    mark("wedge.scheduled_wall");
    if candidate.scheduled || !arrival::wall_retry(planner) {
        mark("wedge.scheduled_wall_already_certified");
        return Ok(candidate);
    }
    let trial = &mut candidate.cut.trial;
    mark("wedge.scheduled_wall_check");
    let failure = match arrival::check_wall(planner, trial) {
        Ok(()) => {
            mark("wedge.scheduled_wall_accepted");
            return Ok(candidate);
        }
        Err(failure) => failure,
    };
    planner.stops.push(failure);
    let start_of_wall = trial.wall_contour_start.unwrap_or(0);
    let stopped = trial
        .chain
        .iter()
        .position(|&p| p == failure.at)
        .unwrap_or(0);
    let mut segments = Vec::new();
    if stopped > start_of_wall + 1 {
        segments.push(&trial.chain[..stopped]);
    }
    let tail = &trial.chain[stopped.saturating_sub(1).max(start_of_wall)..];
    if tail.len() >= 2 {
        segments.push(tail);
    }
    for run in segments {
        mark("wedge.scheduled_piece");
        let contour = Contour {
            points: run.to_vec(),
            closed: false,
        };
        if let Ok(mut retry) = wall::recover_span(planner, &contour, remaining, minimum_body)
            && arrival::check_wall(planner, &mut retry.cut.trial).is_ok()
        {
            mark("wedge.scheduled_piece_exact");
            retry.scheduled = true;
            return Ok(retry);
        }
        if minimum_body > 0.0 {
            continue;
        }
        let outcome = certify_with_leads(planner, run, true, GapReport::Ignore);
        if let Some(retry) = outcome.trial
            && remaining_after_pass(remaining, &retry.material).is_some()
        {
            mark("wedge.scheduled_piece_inset");
            let (ending, exit) = exit(planner, &retry);
            return Ok(wall::Run {
                cut: passes::Candidate {
                    trial: retry,
                    endings: Some([passes::Ending::Cleared, ending]),
                },
                exit,
                scheduled: true,
            });
        }
    }
    Err(failure)
}

fn rank_wall(
    planner: &Planner<'_>,
    prior: &CutChords,
    best: &mut Option<((bool, usize), Trial)>,
    remaining: usize,
    new_arrival: bool,
    trial: Trial,
) {
    // A new arrival cannot beat a continuation, regardless of residue.
    if new_arrival && best.as_ref().is_some_and(|((arrival, _), _)| !arrival) {
        return;
    }
    if let Some(after) = remaining_after_pass(remaining, &trial.material) {
        let rank = (new_arrival, after);
        if best.as_ref().is_none_or(|(current, _)| rank < *current)
            && trial
                .chain
                .windows(2)
                .all(|pair| !super::crossings::crosses_prior(planner, prior, pair))
        {
            *best = Some((rank, trial));
        }
    }
}

pub(super) const ENGAGEMENT_AT_ALLOWANCE: &str = "engagement at allowance";

/// Probe across the lobe behind an acute tip. The bow puts the entry and
/// run-out farther into the swept bank than the nose of the cut.
pub(super) fn cross_fronts(planner: &Planner<'_>, tip: Point, inward: Point) -> Vec<Vec<Point>> {
    let mut runs = Vec::new();
    let forward = scale(left(inward), -1.0);
    let domain = &planner.level.section.centre_domain_polylines;
    let count = (2.0 * planner.radius / planner.spacing).ceil().max(2.0) as usize;
    for depth in [0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0] {
        let nose = add(tip, scale(inward, depth * planner.step));
        if !planner.legal(nose, nose) || planner.material.clear_capsule(nose, nose, planner.radius)
        {
            continue;
        }
        for tilt in [0.0, -0.5, 0.5] {
            let tangent = unit(add(forward, scale(inward, tilt)));
            for bow in [1.0, 2.0] {
                let run = Contour {
                    points: (0..=count)
                        .map(|i| {
                            let t = 2.0 * i as f64 / count as f64 - 1.0;
                            add(
                                nose,
                                add(
                                    scale(tangent, t * planner.radius),
                                    scale(inward, bow * planner.step * t * t),
                                ),
                            )
                        })
                        .collect(),
                    closed: false,
                };
                runs.extend(
                    passes::clip(planner, &run, domain, 0.0, |a, b| planner.legal(a, b))
                        .into_iter()
                        .map(|span| span.points),
                );
            }
        }
    }
    runs
}

/// Advance a small fraction of a step from the actual swept lobe. The taper
/// leaves the preceding approach where it already has a climb heading.
pub(super) fn bank_fronts(planner: &Planner<'_>, tip: Point) -> Vec<Vec<Point>> {
    let mut banks = Vec::new();
    for pass in &planner.pass_tags {
        let Some(body) = planner
            .path
            .get(pass.first_chord.saturating_sub(1)..=pass.last_chord)
        else {
            continue;
        };
        let Some((nose, reach)) = body
            .iter()
            .enumerate()
            .map(|(i, p)| (i, distance(p.xy(), tip)))
            .filter(|&(_, reach)| reach <= 2.0 * planner.radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
        else {
            continue;
        };
        if nose == 0 {
            continue;
        }
        let end = body[nose + 1..]
            .iter()
            .position(|p| distance(p.xy(), body[nose].xy()) > 0.5 * planner.radius)
            .map_or(body.len() - 1, |i| nose + 1 + i);
        let first = body[..nose]
            .iter()
            .rposition(|p| distance(p.xy(), body[nose].xy()) > 1.5 * planner.radius)
            .unwrap_or(0);
        let bank = &body[first..=end];
        if bank.len() >= 3 {
            banks.push((reach, bank));
        }
    }
    banks.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut runs = Vec::new();
    for (_, bank) in banks.into_iter().take(closed::START_LIMIT) {
        for fraction in [0.0625, 0.125, 0.25, 0.375, 0.5, 0.75, 1.0] {
            for start in [0.0, -0.5] {
                let mut travel: f64 = 0.0;
                let mut run = Vec::with_capacity(bank.len());
                for (i, at) in bank.iter().enumerate() {
                    let p = at.xy();
                    let before = bank[i.saturating_sub(1)].xy();
                    let after = bank.get(i + 1).map_or(p, |p| p.xy());
                    travel += distance(before, p);
                    let blend = (travel / planner.radius).min(1.0);
                    let right = scale(left(unit(sub(after, before))), -1.0);
                    let advance = start + (fraction - start) * blend;
                    run.push(add(p, scale(right, planner.step * advance)));
                }
                runs.push(run);
            }
        }
    }
    runs
}

fn inset_runs(planner: &Planner<'_>, run: &[Point]) -> Vec<Vec<Point>> {
    let mut runs = vec![run.to_vec()];
    let Some((&first, &last)) = run.first().zip(run.last()) else {
        return runs;
    };
    let normal = left(unit(sub(last, first)));
    for fraction in [1.0, 0.75, 0.5, 0.25, 0.125] {
        mark("wedge.inset_offset");
        let inset = scale(normal, fraction * planner.step);
        runs.push(run.iter().map(|&point| add(point, inset)).collect());
    }
    runs
}

pub(super) struct Outcome {
    pub(super) trial: Option<Trial>,
    pub(super) leftover: Option<Leftover>,
}

pub(super) struct Leftover {
    pub(super) location: Point,
    pub(super) area_mm2: f64,
    pub(super) reason: &'static str,
}

#[derive(Clone, Copy)]
pub(super) enum GapReport {
    Ignore,
    All,
    WithTrial,
    Allowance,
}

impl GapReport {
    fn wants(self, has_trial: bool, reason: &'static str) -> bool {
        match self {
            Self::Ignore => false,
            Self::All => true,
            Self::WithTrial => has_trial,
            Self::Allowance => reason == ENGAGEMENT_AT_ALLOWANCE,
        }
    }
}

/// Stations and their initial swept-start test for a directed wall run.
/// Reuse this only while the planner's committed stock and field are unchanged.
/// Certifying one candidate changes its trial stock, so normal and allowance
/// trials can share these stations before either one is committed.
pub(super) struct PreparedRun {
    points: Vec<Point>,
    start: Option<usize>,
}

impl PreparedRun {
    pub(super) fn new(planner: &Planner<'_>, run: &[Point]) -> Self {
        let Some(&first) = run.first().filter(|_| run.len() >= 2) else {
            return Self {
                points: Vec::new(),
                start: None,
            };
        };
        let clearance = passes::travel_radius(planner);
        let pitch = planner.material.pitch;
        let points: Vec<_> = std::iter::once(first)
            .chain(run.windows(2).flat_map(|chord| {
                let [a, b] = [chord[0], chord[1]];
                let count = (distance(a, b) / (2.0 * pitch)).ceil().max(1.0) as usize;
                (1..=count).map(move |i| lerp(a, b, i as f64 / count as f64))
            }))
            .collect();
        let clear = |p| planner.legal(p, p) && planner.material.clear_capsule(p, p, clearance);
        let loaded = |a, b| !planner.material.clear_capsule(a, b, planner.radius);
        let start = points
            .windows(2)
            .rposition(|chord| loaded(chord[0], chord[1]))
            .and_then(|last_loaded| points[..=last_loaded].iter().rposition(|&p| clear(p)));
        Self { points, start }
    }

    pub(super) fn certify(
        &self,
        planner: &mut Planner<'_>,
        finishing: bool,
        report: GapReport,
    ) -> Outcome {
        certify_run(planner, self, finishing, false, report)
    }
}

fn certify_with_leads(
    planner: &mut Planner<'_>,
    run: &[Point],
    finishing: bool,
    report: GapReport,
) -> Outcome {
    let prepared = PreparedRun::new(planner, run);
    certify_run(planner, &prepared, finishing, true, report)
}

fn certify_run(
    planner: &mut Planner<'_>,
    prepared: &PreparedRun,
    finishing: bool,
    search_leads: bool,
    report: GapReport,
) -> Outcome {
    mark(if finishing {
        "wedge.run_allowance"
    } else {
        "wedge.run_normal"
    });
    let points = &prepared.points;
    let Some(&first) = points.first() else {
        return Outcome {
            trial: None,
            leftover: None,
        };
    };
    let start = prepared.start;
    let failure = Block {
        at: first,
        reason: "wedge wall run has no cleared start on its climb side",
    };
    if start.is_none() {
        mark("wedge.run_no_swept_start");
    }
    let mut checked = start.map_or(Err(failure), |i| {
        certify_chain(planner, points[i..].to_vec(), 0, finishing)
    });
    if search_leads && checked.is_err() {
        let stride = points.len().div_ceil(closed::START_LIMIT).max(1);
        for i in (0..points.len() - 1).step_by(stride) {
            let tangent = unit(sub(points[i], points[i + 1]));
            let approaches: Vec<_> =
                closed::leads(planner, &planner.material, points[i], tangent, -1.0).collect();
            for (mut lead, _) in approaches {
                lead.reverse();
                let count = lead.len().saturating_sub(1);
                lead.extend_from_slice(&points[i + 1..]);
                mark("wedge.run_lead");
                match certify_chain(planner, lead, count, finishing) {
                    Ok(candidate) => {
                        checked = Ok(candidate);
                        break;
                    }
                    Err(block) if block.reason == "engagement above finishing ceiling" => {
                        checked = Err(block);
                    }
                    Err(_) => {}
                }
            }
            if checked.is_ok() {
                break;
            }
        }
    }
    let (trial, reason) = match checked {
        Ok(trial) => {
            mark("wedge.run_accepted");
            let reason = trial
                .blocked
                .map_or("stock remains beside the certified wedge run", |block| {
                    stop_reason(block, finishing)
                });
            (Some(trial), reason)
        }
        Err(block) => (None, stop_reason(block, finishing)),
    };
    let leftover = if report.wants(trial.is_some(), reason) {
        let material = trial
            .as_ref()
            .map_or(&planner.material, |trial| &trial.material);
        measure(material, points, reason)
    } else {
        None
    };
    Outcome { trial, leftover }
}

/// Find clear stations bordering the fine stock bank even when the field
/// contour and wall tangents stop short of the tip.
pub(super) fn shaving_runs(planner: &Planner<'_>, tip: Point, inward: Point) -> Vec<Vec<Point>> {
    let subdivisions = 8;
    let pitch = planner.radius / f64::from(subdivisions);
    let cross = left(inward);
    let clearance = passes::travel_radius(planner);
    let mut bank = Vec::new();
    for along in 0..=2 * subdivisions {
        for across in -subdivisions..=subdivisions {
            let at = add(
                tip,
                add(
                    scale(inward, along as f64 * pitch),
                    scale(cross, across as f64 * pitch),
                ),
            );
            if !planner.legal(at, at) || !planner.material.clear_capsule(at, at, clearance) {
                continue;
            }
            if let Some(stock) = planner
                .material
                .residue_near(at, planner.radius + pitch)
                .min_by(|&a, &b| closed::distance_order(at, a, b))
            {
                bank.push((distance(at, tip), at, unit(sub(stock, at))));
            }
        }
    }
    bank.sort_by(|a, b| a.0.total_cmp(&b.0));
    let count = (planner.radius / (2.0 * planner.material.pitch)).ceil() as usize;
    bank.into_iter()
        .take(closed::START_LIMIT)
        .flat_map(|(_, start, outward)| {
            let tangent = left(outward);
            [0.125, 0.25, 0.5, 0.75, 1.0]
                .into_iter()
                .map(move |advance| {
                    (0..=count)
                        .map(|i| {
                            let t = i as f64 / count as f64;
                            add(
                                start,
                                add(
                                    scale(tangent, t * planner.radius),
                                    scale(outward, t * advance * planner.step),
                                ),
                            )
                        })
                        .collect()
                })
        })
        .collect()
}

fn certify_chain(
    planner: &mut Planner<'_>,
    chain: Vec<Point>,
    lead: usize,
    finishing: bool,
) -> Result<Trial, Block> {
    mark("wedge.chain");
    if chain.len() < 2 {
        return Err(Block {
            at: chain.first().copied().unwrap_or(planner.field.origin),
            reason: "wedge has no usable chord",
        });
    }
    let check = |planner: &mut Planner<'_>, chain: Vec<Point>, finishing| {
        if planner.path.last().is_some_and(|p| {
            Some(p.xy()) == chain.first().copied()
                && (p.z_chart_depth - planner.level.depth).abs() <= EPS
        }) {
            let history = std::mem::take(&mut planner.cut_chords);
            let checked = planner.try_chain(chain, Join::Continue, finishing, Shape::Front);
            planner.cut_chords = history;
            checked
        } else {
            closed::certify_span(planner, chain, finishing, true)
        }
    };
    let mut trial = check(planner, chain.clone(), finishing)?;
    let over_normal_lead = trial.chain.windows(2).enumerate().find(|(i, chord)| {
        *i < lead
            && trial
                .finish
                .iter()
                .any(|span| *chord == [span.from, span.to])
    });
    if let Some((_, chord)) = over_normal_lead {
        return Err(Block {
            at: chord[1],
            reason: "wedge lead exceeds the normal engagement ceiling",
        });
    }
    if !planner.finish_budget(&trial) {
        mark("wedge.chain_budget_retry");
        let from = trial.finish.first().map(|stretch| stretch.from);
        trial = check(planner, chain, false)?;
        if let Some(at) = from {
            trial.blocked = Some(Block {
                at,
                reason: "wedge exhausted its finishing length allowance",
            });
        }
    }
    trial.front = true;
    trial.wall_contour_start = Some(lead);
    trial.wall_front_lead = (lead > 0).then_some(lead);
    closed::certify_travel(planner, &mut trial, true);
    arrival::check_wall(planner, &mut trial)?;
    mark("wedge.chain_accepted");
    Ok(trial)
}

fn stop_reason(block: Block, finishing: bool) -> &'static str {
    if finishing && block.reason == "engagement above finishing ceiling" {
        ENGAGEMENT_AT_ALLOWANCE
    } else {
        block.reason
    }
}

fn exit(planner: &Planner<'_>, trial: &Trial) -> (passes::Ending, Vec<Point>) {
    let [.., previous, at] = trial.chain.as_slice() else {
        return (passes::Ending::Lift, Vec::new());
    };
    let clearance = passes::travel_radius(planner);
    let clear = |a, b| planner.legal(a, b) && trial.material.clear_capsule(a, b, clearance);
    let tangent = unit(sub(*at, *previous));
    for (route, kind) in closed::leads(planner, &trial.material, *at, tangent, 1.0) {
        if route.windows(2).all(|pair| clear(pair[0], pair[1])) {
            return (kind, route.into_iter().skip(1).collect());
        }
    }
    if trial.chain.windows(2).all(|pair| clear(pair[1], pair[0])) {
        return (
            passes::Ending::Retrace,
            trial.chain.iter().rev().skip(1).copied().collect(),
        );
    }
    (passes::Ending::Lift, Vec::new())
}

fn measure(material: &Material, points: &[Point], reason: &'static str) -> Option<Leftover> {
    let end = *points.last()?;
    let radius = material.radius;
    let square = radius * radius;
    let first = points
        .iter()
        .rposition(|&p| !closed::within(p, end, 2.0 * radius))
        .unwrap_or(0);
    let capsules: Vec<_> = points[first..]
        .windows(2)
        .map(|p| closed::Capsule::new(p[0], p[1], radius))
        .collect();
    if capsules.is_empty() {
        return None;
    }
    let reach = capsules
        .iter()
        .flat_map(|cap| cap.bounds)
        .map(|p| (p[0] - end[0]).abs().max((p[1] - end[1]).abs()))
        .fold(0.0_f64, f64::max);
    // Keep a full raster station of padding for inverse lattice rounding.
    // The query has the original centre and can only shrink.
    let roundoff = 16.0 * f64::EPSILON * end[0].abs().max(end[1].abs()).max(reach);
    let query = (reach + material.pitch + roundoff).min(3.0 * radius);
    let mut row = None;
    let mut active = Vec::with_capacity(capsules.len());
    let (count, sum) = material
        .residue_near(end, query)
        .filter(|&point| {
            if row != Some(point[1]) {
                row = Some(point[1]);
                active.clear();
                active.extend(capsules.iter().filter(|cap| {
                    let [lo, hi] = cap.bounds;
                    lo[1] <= point[1] && point[1] <= hi[1]
                }));
            }
            active.iter().any(|cap| cap.contains(point, radius, square))
        })
        .fold((0, [0.0; 2]), |(count, sum), point| {
            (count + 1, add(sum, point))
        });
    (count > 0).then(|| Leftover {
        location: scale(sum, 1.0 / count as f64),
        area_mm2: count as f64 * material.pitch.powi(2),
        reason,
    })
}

/// A terminal run may retreat on its own swath if the inflated capsule
/// still clears live stock. Otherwise its withdrawal is axial at the end.
pub(super) fn withdraw(planner: &mut Planner<'_>, run: &[Point]) {
    let clearance = passes::travel_radius(planner);
    if planner.current() == run.last().copied() {
        for chord in run.windows(2).rev() {
            let [to, from] = [chord[0], chord[1]];
            if !planner.field.clear_link(from, to, clearance)
                || !planner.material.clear_capsule(from, to, clearance)
                || !arrival::clear_link(planner, from, to)
            {
                break;
            }
            planner.emit(to, planner.level.depth, crate::section::MoveKind::Link);
        }
    }
    if let Some(at) = planner.current() {
        planner.emit(at, planner.safe_z, crate::section::MoveKind::Retract);
    }
}
