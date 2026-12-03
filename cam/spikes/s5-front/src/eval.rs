//! Independent replay of a planar roughing level, shared by both planners.

pub(crate) mod coupon_reach;
mod frame;
mod grid;
mod leads;
mod motion;
pub(crate) mod orderliness;
pub(super) mod residue;
#[cfg(test)]
mod run14c;
pub(super) mod slivers;
#[cfg(test)]
mod tests;
mod travel_stock;
mod verify;
pub(super) mod wall_skin;

use std::collections::VecDeque;

use serde::Serialize;

use crate::section::{
    LeadTag, Level, MoveKind, PassTag, PathException, PathPoint, Point, bounds, segments,
};
pub(crate) use frame::Frame;
pub(crate) use grid::capsule_x_span;
use grid::{Lattice, Mask};
pub(crate) use leads::cut_chords_cross;
use motion::{EPS, Motion, cutting, lerp, rapid, timed};
pub(crate) use motion::{
    exact_stop_block_seconds, posted_block_seconds, posted_model, posted_rapid_seconds,
    with_posted_model,
};
pub(crate) use travel_stock::SectionTravelStock;
pub(crate) use verify::{FinishStretch, RapidChecks, TravelDomain, Verification};

const ANGLE_STEP: f64 = 0.5;
const ANGLE_BINS: usize = 360;
pub(crate) type EngagementAngles = [Point; ANGLE_BINS];
// A fractional inset for the evaluator's two forward arcs. The planner
// supplies its own inset to the shared angular gauge.
const ARC_INSET_FRACTION: f64 = 1.0 / 64.0;
const PROTECTED_RESIDUE_FRACTION: f64 = 1.0 / 120.0;
const REVERSAL_DOT: f64 = -0.848_048_096_156_426; // cos(148 degrees)

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub(crate) struct Metrics {
    pub cut_mm: f64,
    pub lateral_cut_mm: f64,
    pub entry_mm: f64,
    pub entry_max_deg: f64,
    pub low_load_cut_mm: f64,
    pub low_load_cut_fraction: f64,
    pub wall_contour_mm: f64,
    pub link_mm: f64,
    pub rapid_mm: f64,
    pub pass_count: usize,
    pub short_passes: usize,
    pub short_runs_project: usize,
    pub short_run_s: f64,
    pub in_cut_reversals: usize,
    pub station_returns: usize,
    pub station_return_s: f64,
    pub crossing_leads: usize,
    pub cut_crossings: usize,
    pub clear_transit_cut_crossings: usize,
    pub engaged_cut_mm: f64,
    pub counter_flow_fraction: f64,
    pub straddled_mm: f64,
    pub engagement_p50_deg: f64,
    pub engagement_p95_deg: f64,
    pub engagement_max_deg: f64,
    pub aim_deg: f64,
    pub engagement_mae_deg: f64,
    pub over_110_aim_fraction: f64,
    pub over_125_aim_fraction: f64,
    pub under_half_aim_fraction: f64,
    pub under_load_s: f64,
    pub tight_radius_mm: f64,
    pub tight_turns: usize,
    pub entry_spirals: usize,
    pub lifts: usize,
    pub retract_groups: usize,
    pub gouge_mm: f64,
    pub gouge_samples: usize,
    pub reachable_residue_mm2: f64,
    pub enclosed_reachable_residue_mm2: f64,
    pub total_residue_mm2: f64,
    pub est_cycle_s: f64,
    pub est_entry_s: f64,
    pub cut_s: f64,
    pub link_s: f64,
    pub rapid_s: f64,
    pub air_cut_fraction: f64,
}

#[derive(Serialize)]
pub(super) struct EvaluationGap {
    level: usize,
    region: &'static str,
    reason: String,
    area_mm2: Option<f64>,
}

impl EvaluationGap {
    pub(super) fn new(level: &Level, reason: String) -> Self {
        let area = level
            .section
            .removable_polylines
            .iter()
            .map(|ring| {
                let Some(&origin) = ring.first() else {
                    return 0.0;
                };
                ring.windows(2)
                    .map(|edge| {
                        let a = [edge[0][0] - origin[0], edge[0][1] - origin[1]];
                        let b = [edge[1][0] - origin[0], edge[1][1] - origin[1]];
                        (a[0] * b[1] - a[1] * b[0]) * 0.5
                    })
                    .sum::<f64>()
            })
            .sum::<f64>()
            .abs();
        Self {
            level: level.level,
            region: "whole section",
            reason,
            area_mm2: area.is_finite().then_some(area),
        }
    }
}

#[derive(Default)]
pub(crate) struct Evaluation {
    pub metrics: Metrics,
    pub orderliness: orderliness::Details,
    pub sliver_gate: Option<slivers::Report>,
    pub wall_skin: Option<wall_skin::Report>,
    pub strokes: Vec<Stroke>,
    pub passes: Vec<PassStart>,
    pub reversals: Vec<Point>,
    pub station_return_points: Vec<Point>,
    pub lead_crossings: Vec<Point>,
    pub reachable_residue_spans: Vec<[Point; 4]>,
    load: Load,
}

#[derive(Clone, Copy)]
pub(crate) struct ResidueGates {
    pub stock_to_leave_mm: Option<f64>,
}

pub(crate) struct Stroke {
    pub from: Point,
    pub to: Point,
    pub kind: MoveKind,
    pub engagement_deg: Option<f64>,
    chord_index: usize,
}

pub(crate) struct PassStart {
    pub at: Point,
    pub heading: Point,
}

struct Load {
    // Length by engagement bin, with zero (air) in its own bin.
    bins: [f64; ANGLE_BINS + 1],
    abs_error: f64,
    left_mm: f64,
    over_110_mm: f64,
    over_125_mm: f64,
    under_half_mm: f64,
}

impl Default for Load {
    fn default() -> Self {
        Self {
            bins: [0.0; ANGLE_BINS + 1],
            abs_error: 0.0,
            left_mm: 0.0,
            over_110_mm: 0.0,
            over_125_mm: 0.0,
            under_half_mm: 0.0,
        }
    }
}

impl Load {
    fn observe(&mut self, right: usize, left: usize, length: f64, aim: f64) -> f64 {
        let bins = right + left;
        let angle = engagement_degrees([right, left]);
        self.bins[bins] += length;
        if bins > 0 {
            self.abs_error += (angle - aim).abs() * length;
        }
        self.left_mm += if left > right { length } else { 0.0 };
        self.over_110_mm += if angle > 1.10 * aim { length } else { 0.0 };
        self.over_125_mm += if angle > 1.25 * aim { length } else { 0.0 };
        self.under_half_mm += if angle < 0.5 * aim { length } else { 0.0 };
        angle
    }

    fn merge(&mut self, source: &Self) {
        for (target, source) in self.bins.iter_mut().zip(source.bins) {
            *target += source;
        }
        self.abs_error += source.abs_error;
        self.left_mm += source.left_mm;
        self.over_110_mm += source.over_110_mm;
        self.over_125_mm += source.over_125_mm;
        self.under_half_mm += source.under_half_mm;
    }

    fn finish(&self, metrics: &mut Metrics) {
        let roughing_cut = metrics.lateral_cut_mm - metrics.wall_contour_mm;
        if roughing_cut > 0.0 {
            metrics.low_load_cut_fraction = metrics.low_load_cut_mm / roughing_cut;
        }
        let engaged: f64 = self.bins[1..].iter().sum();
        metrics.engaged_cut_mm = engaged;
        if engaged > 0.0 {
            let quantile = |fraction: f64| {
                let mut accumulated = 0.0;
                for (index, weight) in self.bins.iter().enumerate().skip(1) {
                    accumulated += weight;
                    if accumulated >= engaged * fraction {
                        return index as f64 * ANGLE_STEP;
                    }
                }
                0.0
            };
            metrics.engagement_p50_deg = quantile(0.50);
            metrics.engagement_p95_deg = quantile(0.95);
            metrics.engagement_max_deg =
                self.bins.iter().rposition(|&w| w > 0.0).unwrap_or(0) as f64 * ANGLE_STEP;
            metrics.engagement_mae_deg = self.abs_error / engaged;
            metrics.counter_flow_fraction = self.left_mm / engaged;
        }
        let all = self.bins[0] + engaged;
        if all > 0.0 {
            metrics.over_110_aim_fraction = self.over_110_mm / all;
            metrics.over_125_aim_fraction = self.over_125_mm / all;
            metrics.under_half_aim_fraction = self.under_half_mm / all;
            metrics.air_cut_fraction = self.bins[0] / all;
        }
    }
}

#[derive(Default)]
struct CuttingRun {
    length: f64,
    time: f64,
    removed: usize,
}

impl CuttingRun {
    fn finish(&mut self, metrics: &mut Metrics, radius: f64, cell_area: f64, stepdown: f64) {
        let volume = self.removed as f64 * cell_area * stepdown;
        if self.length > EPS && self.length < 2.0 * radius && volume < 0.12 * radius.powi(3) {
            metrics.short_runs_project += 1;
            metrics.short_run_s += self.time;
        }
        *self = Self::default();
    }
}

/// Keep recent discs analytic for angular probes. Rounding these fresh
/// boundaries to cell centres would bias the engagement down during slow
/// advancement and can create apparent engagement on a retrace. The residue
/// oracle still stamps every disc immediately in its own mask.
struct RecentSweeps {
    committed: Mask,
    radius: f64,
    travelled: f64,
    pending: VecDeque<(f64, Point)>,
}

impl RecentSweeps {
    fn new(original: &Mask, radius: f64) -> Self {
        Self {
            committed: original.clone(),
            radius,
            travelled: 0.0,
            pending: VecDeque::new(),
        }
    }

    fn stamp(&mut self, point: Point) {
        if let Some(&(_, last)) = self.pending.back() {
            let distance = (point[0] - last[0]).hypot(point[1] - last[1]);
            if distance <= EPS {
                return;
            }
            self.travelled += distance;
        }
        self.pending.push_back((self.travelled, point));
        while self
            .pending
            .front()
            .is_some_and(|(s, _)| self.travelled - s > self.radius / 4.0)
        {
            let (_, point) = self.pending.pop_front().unwrap();
            self.committed.stamp(point, self.radius);
        }
    }

    fn occupied(&self, p: Point) -> bool {
        let radius_squared = self.radius * self.radius;
        self.committed.occupied(p)
            && !self.pending.iter().rev().any(|(_, at)| {
                let dx = p[0] - at[0];
                let dy = p[1] - at[1];
                dx * dx + dy * dy <= radius_squared
            })
    }
}

#[derive(Clone, Copy, Default)]
struct ChordTurns {
    left: usize,
    right: usize,
    jump: usize,
}

struct Reversals {
    diameter: f64,
    cutting_s: f64,
    intervening_link: f64,
    sample_history: VecDeque<(f64, Point, ChordTurns)>,
    last_heading: Option<(Point, f64)>,
    turns: ChordTurns,
}

impl Reversals {
    fn new(diameter: f64) -> Self {
        Self {
            diameter,
            cutting_s: 0.0,
            intervening_link: 0.0,
            sample_history: VecDeque::new(),
            last_heading: None,
            turns: ChordTurns::default(),
        }
    }

    fn break_run(&mut self) {
        self.sample_history.clear();
        self.cutting_s = 0.0;
        self.intervening_link = 0.0;
        self.last_heading = None;
        self.turns = ChordTurns::default();
    }

    fn link(&mut self, length: f64) {
        self.intervening_link += length;
        if self.intervening_link + EPS >= self.diameter {
            self.break_run();
        }
    }

    fn start_chord(&mut self, heading: Point, length: f64) {
        self.intervening_link = 0.0;
        if let Some((previous, previous_length)) = self.last_heading.replace((heading, length)) {
            let cross = previous[0] * heading[1] - previous[1] * heading[0];
            let turn = cross.atan2(dot(previous, heading)).to_degrees();
            // Rounding the two endpoints of either chord can rotate its
            // unit vector. A sign within that error cannot establish a turn.
            let uncertainty = 4.0 * frame::QUANTUM * (length.recip() + previous_length.recip());
            self.turns.left += usize::from(cross > uncertainty);
            self.turns.right += usize::from(cross < -uncertainty);
            self.turns.jump += usize::from(turn.abs() > orderliness::HEADING_BREAK_DEG);
        }
    }

    fn cut(&mut self, heading: Point, length: f64) -> bool {
        self.cutting_s += length;
        while self
            .sample_history
            .front()
            .is_some_and(|(s, _, _)| self.cutting_s - s > self.diameter + EPS)
        {
            self.sample_history.pop_front();
        }
        let reversing = self.sample_history.iter().any(|(_, d, then)| {
            let changed_sense = self.turns.left > then.left && self.turns.right > then.right;
            let cusp = self.turns.jump > then.jump;
            (changed_sense || cusp) && dot(*d, heading) < REVERSAL_DOT
        });
        if reversing {
            // Rebase on the new heading. Consecutive samples on this
            // heading describe the same turn, while another nearby turn
            // can still qualify relative to this one.
            self.sample_history.clear();
        }
        self.sample_history
            .push_back((self.cutting_s, heading, self.turns));
        reversing
    }
}

struct Curvature {
    spacing: f64,
    length: f64,
    next_sample: f64,
    last: [Point; 2],
    samples: usize,
    turn: Option<TightTurn>,
}

#[derive(Clone, Copy, PartialEq)]
enum TightTurn {
    Cutting,
    EntrySpiral,
}

impl Curvature {
    fn new(spacing: f64) -> Self {
        Self {
            spacing,
            length: 0.0,
            next_sample: 0.0,
            last: [[0.0; 2]; 2],
            samples: 0,
            turn: None,
        }
    }

    fn sample_chord(
        &mut self,
        a: Point,
        b: Point,
        length: f64,
        radius: f64,
        metrics: &mut Metrics,
        entry_footprint: &mut Option<Mask>,
    ) {
        while self.next_sample <= self.length + length + EPS {
            let t = ((self.next_sample - self.length) / length).clamp(0.0, 1.0);
            let c = lerp(a, b, t);
            let inside_entry = entry_footprint
                .as_ref()
                .is_some_and(|mask| mask.occupied(c));
            if !inside_entry {
                *entry_footprint = None;
            }
            if self.samples >= 2 {
                let [a, b] = self.last;
                let ab = [b[0] - a[0], b[1] - a[1]];
                let bc = [c[0] - b[0], c[1] - b[1]];
                let cross = ab[0] * bc[1] - ab[1] * bc[0];
                let dot = dot(ab, bc);
                let angle = cross.abs().atan2(dot).to_degrees();
                let [ac_x, ac_y] = [c[0] - a[0], c[1] - a[1]];
                let local_radius = if cross.abs() > EPS {
                    ab[0].hypot(ab[1]) * bc[0].hypot(bc[1]) * ac_x.hypot(ac_y) / (2.0 * cross.abs())
                } else if dot < 0.0 {
                    // A collinear cusp has an instantaneous reversal.
                    0.0
                } else {
                    f64::INFINITY
                };
                if local_radius < radius / 2.0 {
                    metrics.tight_radius_mm += self.spacing;
                }
                let tight = (local_radius < radius && angle >= 8.0).then_some(if inside_entry {
                    TightTurn::EntrySpiral
                } else {
                    TightTurn::Cutting
                });
                if tight != self.turn {
                    match tight {
                        Some(TightTurn::EntrySpiral) => metrics.entry_spirals += 1,
                        Some(TightTurn::Cutting) => metrics.tight_turns += 1,
                        None => {}
                    }
                }
                self.turn = tight;
            }
            self.last = [self.last[1], c];
            self.samples += 1;
            self.next_sample += self.spacing;
        }
        self.length += length;
    }

    fn break_run(&mut self) {
        if self.samples > 0 {
            *self = Self::new(self.spacing);
        }
    }
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn overlaps_protected(edges: &[(Point, Point)], point: Point, radius: f64) -> bool {
    // Raster cell centres can fall on the wrong side of a tangent cutter.
    // Test the sampled pose against the dumped polylines directly.
    let radius_sq = (radius - EPS).max(0.0).powi(2);
    let [x, y] = point;
    let mut winding = 0;
    for &(a, b) in edges {
        let edge = [b[0] - a[0], b[1] - a[1]];
        let offset = [x - a[0], y - a[1]];
        if x > a[0].min(b[0]) - radius
            && x < a[0].max(b[0]) + radius
            && y > a[1].min(b[1]) - radius
            && y < a[1].max(b[1]) + radius
        {
            let t = (dot(offset, edge) / dot(edge, edge)).clamp(0.0, 1.0);
            let delta = [offset[0] - edge[0] * t, offset[1] - edge[1] * t];
            if dot(delta, delta) < radius_sq {
                return true;
            }
        }
        if (a[1] > y) != (b[1] > y) && a[0] + offset[1] * edge[0] / edge[1] > x {
            winding += if b[1] > a[1] { 1 } else { -1 };
        }
    }
    winding != 0
}

/// The same physical gauge can probe either replay stock or planner stock.
pub(crate) fn engagement_angles() -> EngagementAngles {
    std::array::from_fn(|i| {
        let angle = (-90.0 + (i as f64 + 0.5) * ANGLE_STEP).to_radians();
        let (sine, cosine) = angle.sin_cos();
        [cosine, sine]
    })
}

pub(crate) fn engagement_degrees(sides: [usize; 2]) -> f64 {
    (sides[0] + sides[1]) as f64 * ANGLE_STEP
}

pub(crate) fn forward_engagement(
    occupied: impl Fn(Point) -> bool,
    p: Point,
    heading: Point,
    angles: &EngagementAngles,
    radius: f64,
    pitch: f64,
) -> [usize; 2] {
    let mut sides = [0, 0];
    let outer = radius;
    let inner = radius - pitch;
    for (bin, &[cosine, sine]) in angles.iter().enumerate() {
        let x = heading[0] * cosine - heading[1] * sine;
        let y = heading[1] * cosine + heading[0] * sine;
        if occupied([p[0] + x * outer, p[1] + y * outer])
            || occupied([p[0] + x * inner, p[1] + y * inner])
        {
            // Negative angular offsets are right of travel in chart x/y.
            sides[usize::from(bin >= ANGLE_BINS / 2)] += 1;
        }
    }
    sides
}

/// Refine transitions on the forward probe arc when the reporting bins
/// straddle a ceiling. Use the same stock predicate and radii as replay.
pub(crate) fn refined_engagement_deg(
    occupied: impl Fn(Point) -> bool,
    p: Point,
    heading: Point,
    radius: f64,
    pitch: f64,
) -> f64 {
    let hit = |degrees: f64| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let x = heading[0] * cos - heading[1] * sin;
        let y = heading[1] * cos + heading[0] * sin;
        [radius, radius - pitch]
            .into_iter()
            .any(|r| occupied([p[0] + x * r, p[1] + y * r]))
    };
    let mut measure = 0.0;
    let mut a = -90.0;
    let mut left = hit(a);
    for i in 0..ANGLE_BINS {
        let b = -90.0 + (i as f64 + 0.5) * ANGLE_STEP;
        let right = hit(b);
        measure += engagement_interval(a, b, left, right, &hit);
        a = b;
        left = right;
    }
    measure + engagement_interval(a, 90.0, left, hit(90.0), &hit)
}

pub(crate) fn near_engagement_limit(binned: f64, limit: f64) -> bool {
    (binned - limit).abs() <= ANGLE_STEP
}

fn engagement_interval(a: f64, b: f64, left: bool, right: bool, hit: &impl Fn(f64) -> bool) -> f64 {
    if left == right {
        return if left { b - a } else { 0.0 };
    }
    let (mut lo, mut hi) = (a, b);
    for _ in 0..6 {
        let middle = (lo + hi) * 0.5;
        if hit(middle) == left {
            lo = middle;
        } else {
            hi = middle;
        }
    }
    let boundary = (lo + hi) * 0.5;
    if left { boundary - a } else { b - boundary }
}

fn count_station_returns(motions: &[Motion], level: &Level, result: &mut Evaluation) {
    let depth = level.depth;
    let mut first = 0;
    while first < motions.len() {
        if !motions[first].is_level_link(depth) {
            first += 1;
            continue;
        }
        let mut next = first + 1;
        while motions.get(next).is_some_and(|m| m.is_level_link(depth)) {
            next += 1;
        }
        let arrival = &motions[next - 1];
        if let Some(departure) = motions.get(next)
            && departure.kind.is_cut_pass()
            && departure.planar > EPS
            && departure
                .active_interval(depth)
                .is_some_and(|(start, _)| start <= EPS)
            && dot(arrival.heading(), departure.heading()) < REVERSAL_DOT
        {
            result.station_return_points.push(arrival.to);
            result.metrics.station_return_s += motions[first..next]
                .iter()
                .map(|m| m.duration(0.0, 1.0))
                .sum::<f64>();
            let mut remaining = 2.0 * level.tool_radius;
            for motion in &motions[next..] {
                let Some((start, end)) = motion.active_interval(depth) else {
                    break;
                };
                if !motion.kind.is_cut_pass() || motion.planar <= EPS || start > EPS {
                    break;
                }
                let fraction = end.min(remaining / motion.planar);
                result.metrics.station_return_s += motion.duration(0.0, fraction);
                remaining -= fraction * motion.planar;
                if remaining <= EPS || end < 1.0 - EPS {
                    break;
                }
            }
        }
        first = next;
    }
    result.metrics.station_returns = result.station_return_points.len();
}

fn finish_pass(metrics: &mut Metrics, pass_length: &mut f64, diameter: f64) {
    if *pass_length > EPS && *pass_length < diameter {
        metrics.short_passes += 1;
    }
    *pass_length = 0.0;
}

fn unscored_stroke(result: &mut Evaluation, motion: &Motion, start: f64, end: f64, kind: MoveKind) {
    if end > start + EPS && (motion.planar > EPS || rapid(kind)) {
        result.strokes.push(Stroke {
            from: motion.point(start),
            to: motion.point(end),
            engagement_deg: None,
            chord_index: motion.chord_index,
            kind,
        });
    }
}

pub(crate) fn evaluate(level: &Level, path: &[PathPoint]) -> Result<Evaluation, String> {
    evaluate_with_residue_gates(level, path, None)
}

pub(crate) fn evaluate_with_residue_gates(
    level: &Level,
    path: &[PathPoint],
    gates: Option<ResidueGates>,
) -> Result<Evaluation, String> {
    let frame = Frame::new(level, path)?;
    let (level, path) = frame.inputs(level, path)?;
    let mut evaluation = replay(&level, &path, None, &[], &[], &[], frame, gates)?;
    evaluation.map_output(frame);
    Ok(evaluation)
}

pub(crate) fn path_seconds(path: &[PathPoint]) -> f64 {
    if let Some(seconds) = motion::posted_seconds(path) {
        return seconds;
    }
    timed(path)
        .iter()
        .map(|motion| motion.duration(0.0, 1.0))
        .sum()
}

#[cfg(test)]
pub(crate) fn evaluate_after(
    level: &Level,
    path: &[PathPoint],
    finish: &[FinishStretch],
    finish_mm: f64,
) -> Result<(Evaluation, Verification), String> {
    evaluate_tagged_after(level, path, finish, finish_mm, &[], &[], &[])
}

pub(crate) fn evaluate_tagged_after(
    level: &Level,
    path: &[PathPoint],
    finish: &[FinishStretch],
    finish_mm: f64,
    tags: &[PassTag],
    lead_tags: &[LeadTag],
    exceptions: &[PathException],
) -> Result<(Evaluation, Verification), String> {
    evaluate_tagged_after_with_residue_gates(
        level, path, finish, finish_mm, tags, lead_tags, exceptions, None,
    )
}

pub(crate) fn evaluate_tagged_after_with_residue_gates(
    level: &Level,
    path: &[PathPoint],
    finish: &[FinishStretch],
    finish_mm: f64,
    tags: &[PassTag],
    lead_tags: &[LeadTag],
    exceptions: &[PathException],
    gates: Option<ResidueGates>,
) -> Result<(Evaluation, Verification), String> {
    let frame = Frame::new(level, path)?;
    let cleaned_walls = crate::plan::cleaned_wall_offsets(level);
    let (level, path) = frame.inputs(level, path)?;
    let finish: Vec<_> = finish
        .iter()
        .map(|stretch| FinishStretch {
            from: frame.local(stretch.from),
            to: frame.local(stretch.to),
            length_mm: stretch.length_mm / frame.mm_per_unit,
        })
        .collect();
    let mut verifier =
        verify::Verifier::new(&level.section, &finish, level.depth, level.tool_radius);
    if let Some(walls) = &cleaned_walls {
        // Recognize the same sub-band collapse while replaying the original
        // protected stock, centre domain and path.
        verifier.add_wall_edges(
            crate::section::segments(walls).map(|(a, b)| (frame.local(a), frame.local(b))),
        );
    }
    let mut evaluation = replay(
        &level,
        &path,
        Some(&mut verifier),
        tags,
        lead_tags,
        exceptions,
        frame,
        gates,
    )?;
    let mut checks = verifier.finish(
        finish_mm / frame.mm_per_unit,
        evaluation.metrics.lateral_cut_mm,
        level.tool_radius,
    );
    evaluation.map_output(frame);
    checks.map_output(frame);
    Ok((evaluation, checks))
}

fn replay(
    level: &Level,
    path: &[PathPoint],
    mut verifier: Option<&mut verify::Verifier<'_>>,
    tags: &[PassTag],
    lead_tags: &[LeadTag],
    exceptions: &[PathException],
    frame: Frame,
    gates: Option<ResidueGates>,
) -> Result<Evaluation, String> {
    let spike = verifier.is_some();
    let radius = level.tool_radius;
    let aim = level.max_engagement_rad.to_degrees();
    let pitch = radius / grid::CELLS_PER_RADIUS;
    let inset = radius * ARC_INSET_FRACTION;
    let cell_area = pitch * pitch;
    let section = &level.section;
    let (low, high) = bounds(&section.stock_polylines)
        .or_else(|| bounds(&section.protected_polylines))
        .unwrap_or(([0.0; 2], [0.0; 2]));
    let lattice = Lattice::new(low, high, radius)?;
    let stock = Mask::region(lattice, &section.stock_polylines);
    let protected = Mask::region(lattice, &section.protected_polylines);
    let mut material = Mask::region(lattice, &section.removable_polylines);
    material.intersect(&stock);
    material.subtract(&protected);
    let initial_material = gates.map(|_| material.clone());
    let mut recent = RecentSweeps::new(&material, radius);
    let retained_buffer = Mask::dilated(
        lattice,
        &section.protected_polylines,
        radius * PROTECTED_RESIDUE_FRACTION,
    );
    let protected_edges: Vec<_> = segments(&section.protected_polylines).collect();
    let angles = engagement_angles();
    let motions = motion::timed_in_units(path, frame.mm_per_unit.recip());
    let (crossing_leads, lead_crossings) = leads::crossings(&motions, level.depth);
    let reachable = gates.map(|_| Mask::dilated(lattice, &section.centre_domain_polylines, radius));
    let mut sliver_gate = if let Some(reachable) = &reachable {
        Some(slivers::Gate::new(
            &material,
            reachable,
            &retained_buffer,
            orderliness::sliver_checkpoints(level, &motions, tags, spike)?,
            radius,
            level.max_engagement_rad,
            frame.mm_per_unit,
        ))
    } else {
        None
    };

    let mut result = Evaluation {
        metrics: Metrics {
            aim_deg: aim,
            crossing_leads,
            ..Metrics::default()
        },
        strokes: Vec::new(),
        orderliness: orderliness::Details::default(),
        sliver_gate: None,
        wall_skin: None,
        passes: Vec::new(),
        reversals: Vec::new(),
        station_return_points: Vec::new(),
        lead_crossings,
        reachable_residue_spans: Vec::new(),
        load: Load::default(),
    };
    let mut reversal = Reversals::new(2.0 * radius);
    let mut curvature = Curvature::new(radius / 4.0);
    let mut entry_footprint = None;
    let mut in_ramp = false;
    let mut run = CuttingRun::default();
    let mut pass_length = 0.0;
    let mut seen_cut = false;
    let mut lift_groups = 0;
    let mut in_lift = false;
    let mut loaded_chords = Vec::new();
    let mut clear_transits = Vec::new();
    let mut fed = vec![None; motions.len()];

    count_station_returns(&motions, level, &mut result);
    for (motion_index, motion) in motions.iter().enumerate() {
        if let Some(gate) = &mut sliver_gate {
            gate.begin_chord(motion.chord_index, &material);
        }
        let interval = motion.active_interval(level.depth);
        let (start, end) = interval.unwrap_or((0.0, 0.0));
        let duration = motion.duration(0.0, 1.0);
        let lateral = motion.planar * (end - start);
        let fed_at_level = lateral > EPS && (cutting(motion.kind) || motion.kind == MoveKind::Link);
        let mut low_mm = 0.0;
        let mut radial_width = 0.0;
        let is_cut = cutting(motion.kind)
            && (motion.kind != MoveKind::Lead || verifier.is_none())
            && lateral > EPS;
        let is_pass = is_cut && motion.kind.is_cut_pass();
        let planar_transit = matches!(
            motion.kind,
            MoveKind::Lead | MoveKind::Link | MoveKind::Rapid
        ) && motion.is_planar_at(level.depth);
        let finishing = if let Some(verifier) = verifier.as_deref_mut()
            && let Some((start, end)) = interval
        {
            verifier.chord(motion, start, end, &material, radius)
        } else {
            false
        };
        if planar_transit && !leads::transit_has_stock(&material, motion, radius)? {
            clear_transits.push(motion);
        }
        let is_lift = motion.lifts(level.depth)
            && !(spike && motion.kind == MoveKind::Rapid && motion.is_planar_at(level.depth))
            || (spike
                && in_lift
                && motion.kind == MoveKind::Link
                && interval.is_none_or(|(start, end)| start > EPS || end < 1.0 - EPS));
        if is_lift && !is_cut && !in_lift {
            lift_groups += 1;
        }
        in_lift = is_lift && !is_cut;

        if !is_pass || start > EPS {
            finish_pass(&mut result.metrics, &mut pass_length, 2.0 * radius);
        }
        if !is_cut || start > EPS {
            run.finish(&mut result.metrics, radius, cell_area, level.stepdown());
            curvature.break_run();
            if motion.is_level_link(level.depth)
                || (spike && motion.kind == MoveKind::Rapid && motion.is_planar_at(level.depth))
                || (verifier.is_some()
                    && motion.kind == MoveKind::Lead
                    && motion.is_planar_at(level.depth))
            {
                reversal.link(motion.planar);
            } else {
                reversal.break_run();
            }
        }

        let cutting_length = if is_cut { lateral } else { 0.0 };
        let entry = motion.kind.is_entry();
        if motion.kind == MoveKind::Ramp {
            if !in_ramp {
                entry_footprint = None;
            }
            if let Some((start, end)) = interval {
                entry_footprint
                    .get_or_insert_with(|| Mask::empty(lattice))
                    .add_capsule(motion.point(start), motion.point(end), radius);
            }
        } else if !is_cut || start > EPS {
            entry_footprint = None;
        }
        in_ramp = motion.kind == MoveKind::Ramp;
        if entry {
            // Entry distance includes the descent. The angle can only be
            // measured where the projected entry cuts the dumped plane.
            result.metrics.entry_mm += motion.length();
            result.metrics.est_entry_s += duration;
            reversal.break_run();
            curvature.break_run();
        } else {
            result.metrics.lateral_cut_mm += cutting_length;
        }
        let cutting_time = if is_cut {
            motion.duration(start, end)
        } else if motion.kind == MoveKind::Plunge {
            duration
        } else {
            0.0
        };
        if rapid(motion.kind) {
            result.metrics.rapid_mm += motion.length();
            result.metrics.rapid_s += duration;
        } else {
            result.metrics.cut_mm += cutting_length;
            if motion.kind == MoveKind::WallContour {
                result.metrics.wall_contour_mm += cutting_length;
            }
            result.metrics.cut_s += cutting_time;
            result.metrics.link_mm += motion.planar - cutting_length;
            result.metrics.link_s += (duration - cutting_time).max(0.0);
        }

        if is_cut {
            if seen_cut {
                result.metrics.lifts += lift_groups;
            }
            seen_cut = true;
            lift_groups = 0;
            let a = motion.point(start);
            let b = motion.point(end);
            let heading = motion.heading();
            if is_pass && pass_length == 0.0 {
                result.passes.push(PassStart { at: a, heading });
            }
            if is_pass {
                pass_length += lateral;
                if let Some(gate) = &mut sliver_gate {
                    gate.cut(lateral, cutting_time);
                }
            }
            let gap_kind = if is_lift {
                MoveKind::Retract
            } else if entry {
                motion.kind
            } else {
                MoveKind::Link
            };
            unscored_stroke(&mut result, motion, 0.0, start, gap_kind);
            let first_stroke = result.strokes.len();
            let samples = sample_count(lateral, pitch)?;
            let weight = lateral / samples as f64;
            let mut previous_t = start;
            let mut previous = a;
            let mut loaded_chord = false;
            run.length += lateral;
            run.time += cutting_time;
            run.removed += material.stamp(a, radius);
            recent.stamp(a);
            if !entry {
                reversal.start_chord(heading, lateral);
                curvature.sample_chord(
                    a,
                    b,
                    lateral,
                    radius,
                    &mut result.metrics,
                    &mut entry_footprint,
                );
            }
            for i in 1..=samples {
                let t = start + (end - start) * (i as f64 / samples as f64);
                let point = motion.point(t);
                let mut sides = forward_engagement(
                    |p| recent.occupied(p),
                    point,
                    heading,
                    &angles,
                    radius,
                    inset,
                );
                let loaded = leads::has_loaded_arc(sides);
                if frame.reflected {
                    sides.swap(0, 1);
                }
                let [right, left] = sides;
                let angle = if entry {
                    let angle = engagement_degrees([right, left]);
                    result.metrics.entry_max_deg = result.metrics.entry_max_deg.max(angle);
                    angle
                } else {
                    let angle = result.load.observe(right, left, weight, aim);
                    loaded_chord |= loaded;
                    radial_width += radius * (1.0 - angle.to_radians().cos());
                    if let Some(verifier) = verifier.as_deref_mut() {
                        let measured = if near_engagement_limit(angle, 1.10 * aim)
                            || near_engagement_limit(angle, 1.25 * aim)
                        {
                            refined_engagement_deg(
                                |p| recent.occupied(p),
                                point,
                                heading,
                                radius,
                                inset,
                            )
                        } else {
                            angle
                        };
                        verifier.load(point, left, measured, aim, weight, finishing);
                    }
                    if left > 0 && right > 0 && left.abs_diff(right) <= 4 {
                        result.metrics.straddled_mm += weight;
                    }
                    if angle < 0.5 * aim {
                        result.metrics.under_load_s += motion.duration(previous_t, t);
                    }
                    if motion.kind != MoveKind::WallContour && angle < 0.25 * aim {
                        result.metrics.low_load_cut_mm += weight;
                    }
                    if reversal.cut(heading, weight) {
                        result.reversals.push(point);
                    }
                    angle
                };
                if angle < 5.0 {
                    low_mm += motion.length() * (t - previous_t);
                }
                run.removed += material.stamp(point, radius);
                recent.stamp(point);
                if overlaps_protected(&protected_edges, point, radius) {
                    result.metrics.gouge_mm += motion.length() * (t - previous_t);
                    result.metrics.gouge_samples += 1;
                }
                // Preserve each heading change, coalescing equal load
                // colors within a single straight chord.
                if result.strokes.len() > first_stroke
                    && let Some(last) = result.strokes.last_mut()
                    && last.engagement_deg == Some(angle)
                {
                    last.to = point;
                } else {
                    result.strokes.push(Stroke {
                        from: previous,
                        to: point,
                        kind: motion.kind,
                        engagement_deg: Some(angle),
                        chord_index: motion.chord_index,
                    });
                }
                previous = point;
                previous_t = t;
            }
            if is_pass && loaded_chord && motion.is_planar_at(level.depth) {
                loaded_chords.push(motion);
            }
            radial_width /= samples as f64;
            unscored_stroke(&mut result, motion, end, 1.0, gap_kind);
            if end < 1.0 - EPS {
                run.finish(&mut result.metrics, radius, cell_area, level.stepdown());
                curvature.break_run();
                reversal.break_run();
                finish_pass(&mut result.metrics, &mut pass_length, 2.0 * radius);
                if is_lift {
                    lift_groups += 1;
                    in_lift = true;
                }
            }
        } else {
            if fed_at_level {
                let a = motion.point(start);
                let b = motion.point(end);
                let length = motion.length() * (end - start);
                if !material.intersects_capsule(a, b, radius) {
                    low_mm = length;
                } else {
                    let samples = sample_count(lateral, pitch)?;
                    for i in 1..=samples {
                        let t = start + (end - start) * i as f64 / samples as f64;
                        let sides = forward_engagement(
                            |p| recent.occupied(p),
                            motion.point(t),
                            motion.heading(),
                            &angles,
                            radius,
                            inset,
                        );
                        if engagement_degrees(sides) < 5.0 {
                            low_mm += length / samples as f64;
                        }
                    }
                }
            }
            if let Some((start, end)) = interval {
                if motion.kind == MoveKind::Plunge
                    || (cutting(motion.kind)
                        && (motion.kind != MoveKind::Lead || verifier.is_none()))
                {
                    // A purely axial entry stamps a footprint without
                    // inventing a lateral heading or engagement sample.
                    let point = motion.point(end);
                    material.stamp(point, radius);
                    recent.stamp(point);
                }
                let length = motion.length() * (end - start);
                let samples = sample_count(length, pitch)?;
                for i in 1..=samples {
                    let t = start + (end - start) * (i as f64 / samples as f64);
                    if overlaps_protected(&protected_edges, motion.point(t), radius) {
                        result.metrics.gouge_mm += length / samples as f64;
                        result.metrics.gouge_samples += 1;
                    }
                }
            }
            let kind = if rapid(motion.kind) || motion.kind == MoveKind::Lead || entry {
                motion.kind
            } else if is_lift {
                MoveKind::Retract
            } else {
                MoveKind::Link
            };
            unscored_stroke(&mut result, motion, 0.0, 1.0, kind);
        }
        if fed_at_level {
            fed[motion_index] = Some(orderliness::FedChord {
                start,
                end,
                low_mm,
                radial_width,
            });
        }
        if let Some(gate) = &mut sliver_gate {
            gate.end_chord(motion.chord_index, &material);
        }
    }

    run.finish(&mut result.metrics, radius, cell_area, level.stepdown());
    finish_pass(&mut result.metrics, &mut pass_length, 2.0 * radius);
    result.metrics.pass_count = result.passes.len();
    result.metrics.in_cut_reversals = result.reversals.len();
    result.orderliness = orderliness::measure(
        level,
        &motions,
        &fed,
        tags,
        lead_tags,
        exceptions,
        &mut loaded_chords,
        spike,
    )?;
    result.metrics.cut_crossings = result.orderliness.cut_crossings;
    result.metrics.clear_transit_cut_crossings =
        leads::clear_transit_cut_crossings(&motions, &clear_transits, level.depth);
    result.metrics.retract_groups = result.metrics.lifts;
    result.metrics.est_cycle_s =
        result.metrics.cut_s + result.metrics.link_s + result.metrics.rapid_s;
    result.sliver_gate = sliver_gate.map(|gate| gate.finish(&material));
    let reachable = reachable
        .unwrap_or_else(|| Mask::dilated(lattice, &section.centre_domain_polylines, radius));
    result.wall_skin = gates
        .zip(initial_material.as_ref())
        .map(|(settings, initial)| {
            wall_skin::measure(
                level,
                initial,
                &material,
                &reachable,
                frame.mm_per_unit,
                settings.stock_to_leave_mm,
            )
        });
    if section.local_refinement {
        material.intersect(&reachable);
    }
    result.metrics.total_residue_mm2 = material.count() as f64 * cell_area;
    material.subtract(&retained_buffer);
    material.intersect(&reachable);
    result.metrics.reachable_residue_mm2 = material.count() as f64 * cell_area;
    result.reachable_residue_spans = material
        .horizontal_spans()
        .into_iter()
        .map(|[[left, bottom], [right, top]]| {
            [[left, top], [right, top], [right, bottom], [left, bottom]]
        })
        .collect();
    let holes: Vec<_> = section
        .protected_polylines
        .iter()
        .filter(|ring| {
            ring.iter()
                .zip(ring.iter().cycle().skip(1))
                .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
                .sum::<f64>()
                < 0.0
        })
        .cloned()
        .collect();
    if !holes.is_empty() {
        let mut enclosed = Mask::region(lattice, &holes);
        enclosed.intersect(&material);
        result.metrics.enclosed_reachable_residue_mm2 = enclosed.count() as f64 * cell_area;
    }
    result.load.finish(&mut result.metrics);
    Ok(result)
}

fn sample_count(length: f64, pitch: f64) -> Result<usize, String> {
    let samples = (length / pitch).ceil();
    if !(samples <= 1_000_000.0) {
        return Err("unsupported evaluator chord sampling budget".into());
    }
    Ok((samples as usize).max(1))
}

impl Evaluation {
    fn map_output(&mut self, frame: Frame) {
        let scale = frame.mm_per_unit;
        let m = &mut self.metrics;
        for length in [
            &mut m.cut_mm,
            &mut m.lateral_cut_mm,
            &mut m.entry_mm,
            &mut m.low_load_cut_mm,
            &mut m.wall_contour_mm,
            &mut m.link_mm,
            &mut m.rapid_mm,
            &mut m.engaged_cut_mm,
            &mut m.straddled_mm,
            &mut m.tight_radius_mm,
            &mut m.gouge_mm,
        ] {
            *length *= scale;
        }
        for area in [
            &mut m.reachable_residue_mm2,
            &mut m.enclosed_reachable_residue_mm2,
            &mut m.total_residue_mm2,
        ] {
            *area *= scale * scale;
        }
        // Aggregates weight measurements by physical length.
        self.load
            .bins
            .iter_mut()
            .for_each(|length| *length *= scale);
        self.load.abs_error *= scale;
        self.load.left_mm *= scale;
        self.load.over_110_mm *= scale;
        self.load.over_125_mm *= scale;
        self.load.under_half_mm *= scale;
        for stroke in &mut self.strokes {
            stroke.from = frame.world(stroke.from);
            stroke.to = frame.world(stroke.to);
        }
        for pass in &mut self.passes {
            pass.at = frame.world(pass.at);
            pass.heading = frame.vector(pass.heading);
        }
        for point in self
            .reversals
            .iter_mut()
            .chain(&mut self.station_return_points)
            .chain(&mut self.lead_crossings)
            .chain(self.reachable_residue_spans.iter_mut().flatten())
        {
            *point = frame.world(*point);
        }
        self.orderliness.map_output(frame);
    }
}

pub(crate) fn totals(evaluations: &[Evaluation]) -> Metrics {
    let mut metrics = Metrics::default();
    let mut weighted_aim = 0.0;
    let mut load = Load::default();
    for evaluation in evaluations {
        let m = evaluation.metrics;
        metrics.cut_mm += m.cut_mm;
        metrics.lateral_cut_mm += m.lateral_cut_mm;
        metrics.entry_mm += m.entry_mm;
        metrics.entry_max_deg = metrics.entry_max_deg.max(m.entry_max_deg);
        metrics.low_load_cut_mm += m.low_load_cut_mm;
        metrics.wall_contour_mm += m.wall_contour_mm;
        metrics.link_mm += m.link_mm;
        metrics.rapid_mm += m.rapid_mm;
        metrics.pass_count += m.pass_count;
        metrics.short_passes += m.short_passes;
        metrics.short_runs_project += m.short_runs_project;
        metrics.short_run_s += m.short_run_s;
        metrics.in_cut_reversals += m.in_cut_reversals;
        metrics.station_returns += m.station_returns;
        metrics.station_return_s += m.station_return_s;
        metrics.crossing_leads += m.crossing_leads;
        metrics.cut_crossings += m.cut_crossings;
        metrics.clear_transit_cut_crossings += m.clear_transit_cut_crossings;
        metrics.straddled_mm += m.straddled_mm;
        metrics.under_load_s += m.under_load_s;
        metrics.tight_radius_mm += m.tight_radius_mm;
        metrics.tight_turns += m.tight_turns;
        metrics.entry_spirals += m.entry_spirals;
        metrics.lifts += m.lifts;
        metrics.retract_groups += m.retract_groups;
        metrics.gouge_mm += m.gouge_mm;
        metrics.gouge_samples += m.gouge_samples;
        metrics.reachable_residue_mm2 += m.reachable_residue_mm2;
        metrics.enclosed_reachable_residue_mm2 += m.enclosed_reachable_residue_mm2;
        metrics.total_residue_mm2 += m.total_residue_mm2;
        metrics.est_cycle_s += m.est_cycle_s;
        metrics.est_entry_s += m.est_entry_s;
        metrics.cut_s += m.cut_s;
        metrics.link_s += m.link_s;
        metrics.rapid_s += m.rapid_s;
        weighted_aim += m.aim_deg * m.lateral_cut_mm;
        load.merge(&evaluation.load);
    }
    if metrics.lateral_cut_mm > 0.0 {
        metrics.aim_deg = weighted_aim / metrics.lateral_cut_mm;
    } else if !evaluations.is_empty() {
        metrics.aim_deg =
            evaluations.iter().map(|e| e.metrics.aim_deg).sum::<f64>() / evaluations.len() as f64;
    }
    load.finish(&mut metrics);
    metrics
}
