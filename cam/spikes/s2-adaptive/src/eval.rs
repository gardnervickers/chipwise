//! Independent, length-weighted replay for the spike. This module never calls
//! either planner's stock or angle estimator.
mod fine_grid;
use self::fine_grid::Grid;
use crate::motion_time::{Segment, estimated_time, motion_time};
use crate::problem::{ChartProblem, CutPhase, EntryKind, Kind, Metric, Path, Point};
use serde::Serialize;
use std::collections::VecDeque;
use std::f64::consts::PI;

const ANGULAR_BINS: usize = 720;
const FULL_SLOT_DEG: f64 = 179.0;
const CLEARANCE_TOL_MM: f64 = 0.000002;

#[derive(Default, Debug, Clone, Serialize)]
pub struct Metrics {
    pub cut_mm: f64,
    pub link_mm: f64,
    pub lift_mm: f64,
    pub entry_mm: f64,
    pub helix_entries: usize,
    pub plunge_entries: usize,
    pub outside_entries: usize,
    pub ramp_entries: usize,
    pub entry_time_s: f64,
    pub entry_removed_mm2: f64,
    pub lifts: usize,
    pub stay_down_links: usize,
    pub point_count: usize,
    pub engagement_max_deg: Option<f64>,
    pub engagement_p95_deg: Option<f64>,
    pub engagement_mae_deg: Option<f64>,
    pub over_target_fraction: Option<f64>,
    pub longest_full_slot_mm: f64,
    pub air_cut_fraction: Option<f64>,
    pub initial_mm2: f64,
    pub replay_cell_mm2: f64,
    pub reachable_initial_mm2: f64,
    pub leftover_mm2: f64,
    pub reachable_leftover_mm2: f64,
    pub unreachable_leftover_mm2: f64,
    pub remnants: usize,
    pub reachable_remnants: usize,
    pub unreachable_remnants: usize,
    pub outside_allowed_mm: f64,
    pub max_outside_allowed_mm: f64,
    pub entry_outside_allowed_mm: f64,
    pub max_entry_outside_allowed_mm: f64,
    pub link_outside_allowed_mm: f64,
    pub max_link_outside_allowed_mm: f64,
    pub base_envelope_outside_mm: Option<f64>,
    pub max_base_envelope_excursion_mm: Option<f64>,
    pub link_engaged_mm: f64,
    pub link_removed_mm2: f64,
    pub min_cut_radius_mm: Option<f64>,
    pub tangent_over_5: usize,
    pub tangent_over_30: usize,
    pub curvature_variation_per_mm: f64,
    pub radius_violation: RadiusViolation,
    pub main: CutStats,
    pub recovery: CutStats,
    pub estimated_time_s: f64,
}

#[derive(Default, Debug, Clone, Serialize)]
pub struct CutStats {
    pub cut_mm: f64,
    pub engagement_max_deg: Option<f64>,
    pub engagement_p95_deg: Option<f64>,
    pub engagement_mae_deg: Option<f64>,
    pub over_target_fraction: Option<f64>,
    pub air_cut_fraction: Option<f64>,
}

#[derive(Default, Debug, Clone, Serialize)]
pub struct RadiusViolation {
    pub total_mm: f64,
    pub steering_mm: f64,
    pub pass_joins_mm: f64,
    pub recovery_mm: f64,
}

struct AngleTally {
    bins: [f64; ANGULAR_BINS + 1],
    length: f64,
    error: f64,
    high: f64,
}

impl Default for AngleTally {
    fn default() -> Self {
        Self {
            bins: [0.0; ANGULAR_BINS + 1],
            length: 0.0,
            error: 0.0,
            high: 0.0,
        }
    }
}

impl AngleTally {
    fn observe(&mut self, angle: f64, target: f64, length: f64) {
        let bin = (angle * ANGULAR_BINS as f64 / 180.0).round() as usize;
        self.bins[bin] += length;
        self.length += length;
        self.error += length * (angle - target).abs();
        if angle > 1.1 * target {
            self.high += length;
        }
    }

    fn add(&mut self, other: &Self) {
        for (bin, addend) in self.bins.iter_mut().zip(other.bins.iter()) {
            *bin += addend;
        }
        self.length += other.length;
        self.error += other.error;
        self.high += other.high;
    }

    fn finish(&self) -> CutStats {
        if self.length == 0.0 {
            return CutStats::default();
        }
        let angle = |bin| bin as f64 * 180.0 / ANGULAR_BINS as f64;
        let mut cumulative = 0.0;
        CutStats {
            cut_mm: self.length,
            engagement_max_deg: self.bins.iter().rposition(|&w| w > 0.0).map(angle),
            engagement_p95_deg: self.bins.iter().enumerate().find_map(|(bin, weight)| {
                cumulative += weight;
                (cumulative >= self.length * 0.95).then(|| angle(bin))
            }),
            engagement_mae_deg: Some(self.error / self.length),
            over_target_fraction: Some(self.high / self.length),
            air_cut_fraction: Some(self.bins[0] / self.length),
        }
    }
}

#[derive(Default)]
struct CutTallies {
    combined: AngleTally,
    main: AngleTally,
    recovery: AngleTally,
}

impl CutTallies {
    fn observe(&mut self, phase: CutPhase, angle: f64, target: f64, length: f64) {
        self.combined.observe(angle, target, length);
        match phase {
            CutPhase::Main => self.main.observe(angle, target, length),
            CutPhase::Recovery => self.recovery.observe(angle, target, length),
        }
    }

    fn add(&mut self, other: &Self) {
        self.combined.add(&other.combined);
        self.main.add(&other.main);
        self.recovery.add(&other.recovery);
    }

    fn finish(&self, metrics: &mut Metrics) {
        let combined = self.combined.finish();
        metrics.engagement_max_deg = combined.engagement_max_deg;
        metrics.engagement_p95_deg = combined.engagement_p95_deg;
        metrics.engagement_mae_deg = combined.engagement_mae_deg;
        metrics.over_target_fraction = combined.over_target_fraction;
        metrics.air_cut_fraction = combined.air_cut_fraction;
        metrics.main = self.main.finish();
        metrics.recovery = self.recovery.finish();
    }
}

pub struct Evaluation {
    pub metrics: Metrics,
    /// Per emitted move, length-weighted angular contact on the leading half.
    pub engagement: Vec<Option<f64>>,
    /// True if a link sweep removed any material at the replay resolution.
    pub link_removed_by_move: Vec<bool>,
    cut_tallies: CutTallies,
}

fn mix(a: Point, delta: Point, t: f64) -> Point {
    [a[0] + t * delta[0], a[1] + t * delta[1]]
}

fn angular_directions() -> Vec<(f64, f64)> {
    directions_with_bins(ANGULAR_BINS)
}

fn directions_with_bins(bins: usize) -> Vec<(f64, f64)> {
    (0..bins)
        .map(|i| {
            let angle = PI * ((i as f64 + 0.5) / bins as f64 - 0.5);
            angle.sin_cos()
        })
        .collect()
}

/// The leading half is taken in the physical local metric, with angle uniform in
/// that metric. A straight side cut against a half-plane occupies one interval
/// at the end of the semicircle. A full slot occupies the entire semicircle.
fn immersed_angle(
    q: Point,
    heading: Point,
    radius: f64,
    scale: Point,
    local_angles: &[(f64, f64)],
    occupied: impl Fn(Point) -> bool,
) -> f64 {
    let [x, y] = [heading[0] * scale[0], heading[1] * scale[1]];
    let length = x.hypot(y);
    let [cos, sin] = [x / length, y / length];
    let [rx, ry] = [radius / scale[0], radius / scale[1]];
    let contact = local_angles
        .iter()
        .filter(|&&(s, c)| {
            occupied([
                q[0] + rx * (cos * c - sin * s),
                q[1] + ry * (sin * c + cos * s),
            ])
        })
        .count();
    180.0 * contact as f64 / local_angles.len() as f64
}

/// Resolve the freshly swept cutter boundary at full geometry precision.
/// Otherwise, points on the sides of a straight advancing footprint alias
/// into cells labelled cleared by the last pose. Older material is queried
/// on the independent fine grid.
struct RecentSweeps {
    pending: VecDeque<Sweep>,
    length: f64,
    radius: f64,
    scale: Point,
}

struct Sweep {
    endpoints: [Point; 2],
    physical_start: Point,
    physical_delta: Point,
    length: f64,
}

impl RecentSweeps {
    fn new(radius: f64, scale: Point) -> Self {
        Self {
            pending: VecDeque::new(),
            length: 0.0,
            radius,
            scale,
        }
    }

    fn covers(&self, q: Point) -> bool {
        let p = [q[0] * self.scale[0], q[1] * self.scale[1]];
        self.pending.iter().rev().any(|sweep| {
            let [x, y] = [
                p[0] - sweep.physical_start[0],
                p[1] - sweep.physical_start[1],
            ];
            let [dx, dy] = sweep.physical_delta;
            let t = ((x * dx + y * dy) / (sweep.length * sweep.length)).clamp(0.0, 1.0);
            let [u, v] = [x - t * dx, y - t * dy];
            u * u + v * v <= self.radius * self.radius
        })
    }

    fn add(&mut self, grid: &mut Grid, a: Point, b: Point) {
        let physical_delta = [(b[0] - a[0]) * self.scale[0], (b[1] - a[1]) * self.scale[1]];
        let length = physical_delta[0].hypot(physical_delta[1]);
        if length == 0.0 {
            return;
        }
        self.pending.push_back(Sweep {
            endpoints: [a, b],
            physical_start: [a[0] * self.scale[0], a[1] * self.scale[1]],
            physical_delta,
            length,
        });
        self.length += length;
        while self
            .pending
            .front()
            .is_some_and(|old| self.length - old.length >= self.radius / 4.0)
        {
            self.commit_one(grid);
        }
    }

    fn commit_one(&mut self, grid: &mut Grid) {
        if let Some(old) = self.pending.pop_front() {
            self.length -= old.length;
            grid.sweep(
                old.endpoints[0],
                old.endpoints[1],
                self.radius,
                self.scale,
                false,
            );
        }
    }

    fn commit_all(&mut self, grid: &mut Grid) {
        while !self.pending.is_empty() {
            self.commit_one(grid);
        }
        self.length = 0.0;
    }
}

#[derive(Default)]
struct CurvatureTracker {
    previous_cut: Option<(Point, f64, CutPhase)>,
    previous_curvature: Option<f64>,
}

impl CurvatureTracker {
    fn break_cut(&mut self) {
        self.previous_cut = None;
        self.previous_curvature = None;
    }

    fn observe(
        &mut self,
        problem: &ChartProblem,
        metrics: &mut Metrics,
        segment: Segment,
        vertex: Point,
        phase: CutPhase,
        starts_run: bool,
    ) {
        let Some((incoming, prior_length, prior_phase)) =
            self.previous_cut
                .replace((segment.direction, segment.length, phase))
        else {
            return;
        };
        let [sx, sy] = problem.scale(vertex);
        let [ax, ay] = [incoming[0] * sx, incoming[1] * sy];
        let [bx, by] = [segment.direction[0] * sx, segment.direction[1] * sy];
        let turn = (ax * by - ay * bx).atan2(ax * bx + ay * by);
        let abs_turn = turn.abs();
        metrics.tangent_over_5 += usize::from(abs_turn.to_degrees() > 5.0);
        metrics.tangent_over_30 += usize::from(abs_turn.to_degrees() > 30.0);

        // Keep the integrated-turn variation diagnostic finite at reversals.
        let curvature = turn / (0.5 * (ax.hypot(ay) + bx.hypot(by)));
        if let Some(prior) = self.previous_curvature.replace(curvature) {
            metrics.curvature_variation_per_mm += (curvature - prior).abs();
        }

        // Circumcircle (Menger) radius is exact for unequal chords of an arc.
        // An exact reversal is a cusp, even if the chords have unequal length.
        let radius = if abs_turn <= 1e-9 {
            return;
        } else if PI - abs_turn <= 1e-9 {
            0.0
        } else {
            (ax + bx).hypot(ay + by) / (2.0 * abs_turn.sin())
        };
        set_min(&mut metrics.min_cut_radius_mm, radius);
        if radius + 1e-6 < problem.min_cut_radius {
            // Half of each incident chart chord belongs to this vertex. Thus
            // adjacent violations cannot charge the same length twice.
            let length = (segment.length + prior_length) * 0.5;
            let violation = &mut metrics.radius_violation;
            violation.total_mm += length;
            if phase == CutPhase::Recovery || prior_phase == CutPhase::Recovery {
                violation.recovery_mm += length;
            } else if starts_run {
                violation.pass_joins_mm += length;
            } else {
                violation.steering_mm += length;
            }
        }
    }
}

const ENTRY_MM_S: f64 = 600.0 / 60.0;
const PLUNGE_MM_S: f64 = 300.0 / 60.0;
const RAMP_ANGLE_DEG: f64 = 3.0;

#[derive(Default)]
struct EntryRun {
    label: Option<EntryKind>,
    chart_length: f64,
}

impl EntryRun {
    fn finish(self, depth: f64, metrics: &mut Metrics) {
        let kind = self.label.unwrap_or(if self.chart_length > 1e-10 {
            EntryKind::Ramp
        } else {
            EntryKind::Plunge
        });
        let entry_time = match kind {
            EntryKind::Helix | EntryKind::Ramp => {
                let min_planar = depth / RAMP_ANGLE_DEG.to_radians().tan();
                motion_time(
                    self.chart_length.max(min_planar).hypot(depth),
                    0.0,
                    0.0,
                    ENTRY_MM_S,
                )
            }
            EntryKind::Outside | EntryKind::Plunge => {
                motion_time(depth, 0.0, 0.0, PLUNGE_MM_S)
                    + motion_time(self.chart_length, 0.0, 0.0, ENTRY_MM_S)
            }
        };
        match kind {
            EntryKind::Helix => metrics.helix_entries += 1,
            EntryKind::Plunge => metrics.plunge_entries += 1,
            EntryKind::Outside => metrics.outside_entries += 1,
            EntryKind::Ramp => metrics.ramp_entries += 1,
        }
        metrics.entry_time_s += entry_time;
    }
}

fn set_min(value: &mut Option<f64>, candidate: f64) {
    *value = Some(value.map_or(candidate, |old| old.min(candidate)));
}

fn measure_outside(
    problem: &ChartProblem,
    a: Point,
    b: Point,
    delta: Point,
    length: f64,
    base_envelope: bool,
) -> (f64, f64) {
    let margin = |q| {
        let clearance = if base_envelope {
            problem
                .region
                .signed_distance(problem.domain, q, [1.0, 1.0])
        } else {
            problem.clearance(q)
        };
        clearance - problem.tool_radius
    };
    let end_margin = margin(a).min(margin(b));
    let mut max_distance = (-end_margin).max(0.0);
    let mut outside_length = 0.0;
    let [sx, sy] = if base_envelope {
        [1.0, 1.0]
    } else {
        problem.scale(a)
    };
    if (base_envelope || !matches!(problem.metric, Some(Metric::Local(_))))
        && end_margin > 0.5 * (delta[0] * sx).hypot(delta[1] * sy)
    {
        return (0.0, 0.0);
    }
    let intervals = (length / (problem.tool_radius / 128.0)).ceil().max(1.0) as usize;
    let ds = length / intervals as f64;
    for i in 0..intervals {
        let distance = -margin(mix(a, delta, (i as f64 + 0.5) / intervals as f64));
        if distance > CLEARANCE_TOL_MM {
            outside_length += ds;
            max_distance = max_distance.max(distance);
        }
    }
    (
        outside_length,
        if max_distance > CLEARANCE_TOL_MM {
            max_distance
        } else {
            0.0
        },
    )
}

const CALIBRATION_BINS: usize = 90;

/// Bounded-search oracle. The final selected path always receives a full
/// `evaluate` replay. The search coalesces short same-direction cut chords
/// inside R/8, quantizes engagement in 2° bins and pools physical stock
/// replays across levels, omitting all unrelated geometry and time checks.
pub fn calibration_p95<'a>(
    levels: impl IntoIterator<Item = (&'a ChartProblem, &'a Path)>,
    shell: bool,
    fine: bool,
) -> Option<f64> {
    let bins = if fine { ANGULAR_BINS } else { CALIBRATION_BINS };
    let directions = directions_with_bins(bins);
    let mut histogram = [0.0; ANGULAR_BINS + 1];
    let mut total = 0.0;
    for (problem, path) in levels {
        let Some(mut start) = path.start else {
            continue;
        };
        let radius = problem.tool_radius;
        let scale = if shell { problem.shell_scale } else { [1., 1.] };
        let mut grid = if fine {
            Grid::new(problem)
        } else {
            Grid::at_resolution(problem, 48.0)
        };
        let mut recent = RecentSweeps::new(radius, scale);
        let mut pending: Option<(Point, Point, f64)> = None;
        let max_step = radius / if fine { 16.0 } else { 8.0 };
        let mut measure = |q, delta, weight, grid: &Grid, recent: &RecentSweeps| {
            let angle = immersed_angle(q, delta, radius, scale, &directions, |p| {
                grid.occupied(p) && !recent.covers(p)
            });
            let bin = (angle * bins as f64 / 180.0).round() as usize;
            histogram[bin] += weight;
            total += weight;
        };
        let mut sample =
            |a: Point, b: Point, weight: f64, grid: &mut Grid, recent: &mut RecentSweeps| {
                let delta = [b[0] - a[0], b[1] - a[1]];
                measure(mix(a, delta, 0.5), delta, weight, grid, recent);
                recent.add(grid, a, b);
            };
        if fine {
            for m in &path.moves {
                let delta = [m.to[0] - start[0], m.to[1] - start[1]];
                let length = delta[0].hypot(delta[1]);
                let pieces = (length / max_step).ceil().max(1.0) as usize;
                if m.kind != Kind::Cut {
                    recent.commit_all(&mut grid);
                }
                if m.kind == Kind::Cut && length > 1e-10 {
                    let weight = length / pieces as f64;
                    let mut a = start;
                    for piece in 0..pieces {
                        let q = mix(start, delta, (piece as f64 + 0.5) / pieces as f64);
                        let b = mix(start, delta, (piece as f64 + 1.0) / pieces as f64);
                        measure(q, delta, weight, &grid, &recent);
                        recent.add(&mut grid, a, b);
                        a = b;
                    }
                } else if m.kind == Kind::Link {
                    let mut a = start;
                    for piece in 0..pieces {
                        let b = mix(start, delta, (piece as f64 + 1.0) / pieces as f64);
                        grid.sweep(a, b, radius, scale, false);
                        a = b;
                    }
                } else if m.kind == Kind::Entry {
                    grid.sweep(start, m.to, radius, scale, false);
                }
                start = m.to;
            }
            continue;
        }
        for m in &path.moves {
            if m.kind != Kind::Cut {
                if let Some((a, b, length)) = pending.take() {
                    sample(a, b, length, &mut grid, &mut recent);
                }
                recent.commit_all(&mut grid);
                if m.kind != Kind::Lift {
                    grid.sweep(start, m.to, radius, scale, false);
                }
                start = m.to;
                continue;
            }
            let delta = [m.to[0] - start[0], m.to[1] - start[1]];
            let length = delta[0].hypot(delta[1]);
            if length < 1e-10 {
                start = m.to;
                continue;
            }
            let pieces = (length / max_step).ceil() as usize;
            let weight = length / pieces as f64;
            let mut a = start;
            for piece in 1..=pieces {
                let b = mix(start, delta, piece as f64 / pieces as f64);
                if let Some((begin, end, accumulated)) = pending.take() {
                    let prior = [end[0] - begin[0], end[1] - begin[1]];
                    let dot = prior[0] * delta[0] + prior[1] * delta[1];
                    let cross = prior[0] * delta[1] - prior[1] * delta[0];
                    if accumulated + weight <= max_step && dot > 0.0 && cross.abs() <= 0.14 * dot {
                        pending = Some((begin, b, accumulated + weight));
                        a = b;
                        continue;
                    }
                    sample(begin, end, accumulated, &mut grid, &mut recent);
                }
                pending = Some((a, b, weight));
                a = b;
            }
            start = m.to;
        }
        if let Some((a, b, length)) = pending {
            sample(a, b, length, &mut grid, &mut recent);
        }
    }
    if total == 0.0 {
        return None;
    }
    let mut cumulative = 0.0;
    histogram.iter().enumerate().find_map(|(bin, length)| {
        cumulative += length;
        (cumulative >= total * 0.95).then_some(bin as f64 * 180.0 / bins as f64)
    })
}

pub fn evaluate(problem: &ChartProblem, path: &Path, shell: bool) -> Evaluation {
    let scale = if shell {
        problem.shell_scale
    } else {
        [1.0, 1.0]
    };
    let radius = problem.tool_radius;
    let mut grid = Grid::new(problem);
    let reachable = grid.reachable(problem, scale);
    let mut recent = RecentSweeps::new(radius, scale);
    let mut metrics = Metrics {
        initial_mm2: grid.occupied_cells() as f64 * grid.cell_area(),
        replay_cell_mm2: grid.cell_area(),
        reachable_initial_mm2: grid.intersect_count(&reachable) as f64 * grid.cell_area(),
        base_envelope_outside_mm: problem.metric.map(|_| 0.0),
        max_base_envelope_excursion_mm: problem.metric.map(|_| 0.0),
        ..Metrics::default()
    };
    let mut engagement = Vec::with_capacity(path.moves.len());
    let mut link_removed_by_move = vec![false; path.moves.len()];
    let mut cut_tallies = CutTallies::default();
    let mut segments = Vec::new();
    let mut curvature = CurvatureTracker::default();
    let directions = angular_directions();
    let mut slot_length: f64 = 0.0;
    let mut point = path.start;
    let mut previous_kind = None;
    let mut entry_events = path.entries.iter().peekable();
    let mut cut_runs = path.cut_runs.iter().peekable();
    let mut phase = CutPhase::Main;
    let mut starts_run = false;
    let mut entry_run: Option<EntryRun> = None;
    metrics.point_count = path.moves.len() + usize::from(path.start.is_some());
    for (index, m) in path.moves.iter().enumerate() {
        let Some(a) = point.replace(m.to) else {
            engagement.push(None);
            continue;
        };
        let delta = if m.kind == Kind::Lift {
            problem.domain.delta(a, m.to)
        } else {
            [m.to[0] - a[0], m.to[1] - a[1]]
        };
        let length = delta[0].hypot(delta[1]);
        if let Some(run) = cut_runs.next_if(|run| run.first_move == index) {
            phase = run.phase;
            starts_run = true;
        }
        let entry_label = entry_events
            .next_if(|event| event.first_move == index)
            .map(|event| event.kind);
        if m.kind != Kind::Entry || entry_label.is_some() {
            if let Some(entered) = entry_run.take() {
                entered.finish(problem.stepdown_mm, &mut metrics);
            }
        }
        if previous_kind != Some(m.kind) {
            metrics.lifts += usize::from(m.kind == Kind::Lift);
            metrics.stay_down_links += usize::from(m.kind == Kind::Link);
        }
        previous_kind = Some(m.kind);
        // A zero-distance Lift still retracts and re-enters at the same chart
        // point. Keep it as a physical and geometric break between cut runs.
        if length > 1e-10 || m.kind != Kind::Cut {
            let segment = Segment {
                kind: m.kind,
                length: if m.kind == Kind::Entry { 0.0 } else { length },
                direction: delta,
            };
            if m.kind == Kind::Cut {
                curvature.observe(problem, &mut metrics, segment, a, phase, starts_run);
                starts_run = false;
            } else {
                curvature.break_cut();
            }
            segments.push(segment);
        }
        if m.kind != Kind::Cut {
            slot_length = 0.0;
            recent.commit_all(&mut grid);
        }
        if m.kind != Kind::Lift {
            let (outside, distance) = measure_outside(problem, a, m.to, delta, length, false);
            match m.kind {
                Kind::Cut => {
                    metrics.outside_allowed_mm += outside;
                    metrics.max_outside_allowed_mm = metrics.max_outside_allowed_mm.max(distance);
                    if let (Some(total), Some(max)) = (
                        &mut metrics.base_envelope_outside_mm,
                        &mut metrics.max_base_envelope_excursion_mm,
                    ) {
                        let (outside, distance) =
                            measure_outside(problem, a, m.to, delta, length, true);
                        *total += outside;
                        *max = max.max(distance);
                    }
                }
                Kind::Entry => {
                    metrics.entry_outside_allowed_mm += outside;
                    metrics.max_entry_outside_allowed_mm =
                        metrics.max_entry_outside_allowed_mm.max(distance);
                }
                Kind::Link => {
                    metrics.link_outside_allowed_mm += outside;
                    metrics.max_link_outside_allowed_mm =
                        metrics.max_link_outside_allowed_mm.max(distance);
                }
                Kind::Lift => {}
            }
        }
        let divisions = (length / (radius / 16.0)).ceil().max(1.0) as usize;
        let local_len = length / divisions as f64;
        if m.kind == Kind::Cut && length > 1e-10 {
            metrics.cut_mm += length;
            let mut sum = 0.0;
            let mut begin = a;
            for i in 0..divisions {
                let q = mix(a, delta, (i as f64 + 0.5) / divisions as f64);
                let end = mix(a, delta, (i as f64 + 1.0) / divisions as f64);
                let angle = immersed_angle(q, delta, radius, scale, &directions, |p| {
                    grid.occupied(p) && !recent.covers(p)
                });
                recent.add(&mut grid, begin, end);
                begin = end;
                sum += angle;
                if angle >= FULL_SLOT_DEG {
                    slot_length += local_len;
                    metrics.longest_full_slot_mm = metrics.longest_full_slot_mm.max(slot_length);
                } else {
                    slot_length = 0.0;
                }
                cut_tallies.observe(phase, angle, problem.target_deg, local_len);
            }
            engagement.push(Some(sum / divisions as f64));
        } else {
            match m.kind {
                Kind::Entry => {
                    entry_run
                        .get_or_insert(EntryRun {
                            label: entry_label,
                            ..EntryRun::default()
                        })
                        .chart_length += length;
                    metrics.entry_mm += length;
                    metrics.entry_removed_mm2 +=
                        grid.sweep(a, m.to, radius, scale, true) as f64 * grid.cell_area();
                }
                Kind::Link => {
                    metrics.link_mm += length;
                    let mut begin = a;
                    for i in 0..divisions {
                        let end = mix(a, delta, (i as f64 + 1.0) / divisions as f64);
                        let removed = grid.sweep(begin, end, radius, scale, true);
                        if removed > 0 {
                            link_removed_by_move[index] = true;
                            metrics.link_engaged_mm += local_len;
                            metrics.link_removed_mm2 += removed as f64 * grid.cell_area();
                        }
                        begin = end;
                    }
                }
                Kind::Lift => metrics.lift_mm += length,
                Kind::Cut => {}
            }
            engagement.push(None);
        }
    }
    recent.commit_all(&mut grid);
    if let Some(entered) = entry_run {
        entered.finish(problem.stepdown_mm, &mut metrics);
    }
    let (leftover, remnants) = grid.residual();
    metrics.leftover_mm2 = leftover as f64 * grid.cell_area();
    metrics.remnants = remnants;
    let [reachable_left, unreachable_left] = grid.split(&reachable);
    let (reachable_area, reachable_remnants) = reachable_left.residual();
    let (unreachable_area, unreachable_remnants) = unreachable_left.residual();
    metrics.reachable_leftover_mm2 = reachable_area as f64 * grid.cell_area();
    metrics.unreachable_leftover_mm2 = unreachable_area as f64 * grid.cell_area();
    metrics.reachable_remnants = reachable_remnants;
    metrics.unreachable_remnants = unreachable_remnants;
    metrics.estimated_time_s = estimated_time(&segments, metrics.lifts) + metrics.entry_time_s;
    cut_tallies.finish(&mut metrics);
    Evaluation {
        metrics,
        engagement,
        link_removed_by_move,
        cut_tallies,
    }
}

/// Sum over independent depth levels or combine stock-disjoint regions. Angular
/// statistics combine the underlying histograms, weighted by cut distance.
pub fn combine(results: &[Evaluation]) -> Metrics {
    let mut total = Metrics::default();
    let mut cut_tallies = CutTallies::default();
    for result in results {
        let m = &result.metrics;
        total.cut_mm += m.cut_mm;
        total.link_mm += m.link_mm;
        total.lift_mm += m.lift_mm;
        total.entry_mm += m.entry_mm;
        total.helix_entries += m.helix_entries;
        total.plunge_entries += m.plunge_entries;
        total.outside_entries += m.outside_entries;
        total.ramp_entries += m.ramp_entries;
        total.entry_time_s += m.entry_time_s;
        total.entry_removed_mm2 += m.entry_removed_mm2;
        total.lifts += m.lifts;
        total.stay_down_links += m.stay_down_links;
        total.point_count += m.point_count;
        total.initial_mm2 += m.initial_mm2;
        total.replay_cell_mm2 = total.replay_cell_mm2.max(m.replay_cell_mm2);
        total.reachable_initial_mm2 += m.reachable_initial_mm2;
        total.leftover_mm2 += m.leftover_mm2;
        total.reachable_leftover_mm2 += m.reachable_leftover_mm2;
        total.unreachable_leftover_mm2 += m.unreachable_leftover_mm2;
        total.remnants += m.remnants;
        total.reachable_remnants += m.reachable_remnants;
        total.unreachable_remnants += m.unreachable_remnants;
        total.outside_allowed_mm += m.outside_allowed_mm;
        total.max_outside_allowed_mm = total.max_outside_allowed_mm.max(m.max_outside_allowed_mm);
        total.entry_outside_allowed_mm += m.entry_outside_allowed_mm;
        total.max_entry_outside_allowed_mm = total
            .max_entry_outside_allowed_mm
            .max(m.max_entry_outside_allowed_mm);
        total.link_outside_allowed_mm += m.link_outside_allowed_mm;
        total.max_link_outside_allowed_mm = total
            .max_link_outside_allowed_mm
            .max(m.max_link_outside_allowed_mm);
        if let Some(length) = m.base_envelope_outside_mm {
            *total.base_envelope_outside_mm.get_or_insert(0.0) += length;
        }
        if let Some(distance) = m.max_base_envelope_excursion_mm {
            let max = total.max_base_envelope_excursion_mm.get_or_insert(0.0);
            *max = max.max(distance);
        }
        total.link_engaged_mm += m.link_engaged_mm;
        total.link_removed_mm2 += m.link_removed_mm2;
        total.longest_full_slot_mm = total.longest_full_slot_mm.max(m.longest_full_slot_mm);
        if let Some(radius) = m.min_cut_radius_mm {
            set_min(&mut total.min_cut_radius_mm, radius);
        }
        total.tangent_over_5 += m.tangent_over_5;
        total.tangent_over_30 += m.tangent_over_30;
        total.curvature_variation_per_mm += m.curvature_variation_per_mm;
        total.radius_violation.total_mm += m.radius_violation.total_mm;
        total.radius_violation.steering_mm += m.radius_violation.steering_mm;
        total.radius_violation.pass_joins_mm += m.radius_violation.pass_joins_mm;
        total.radius_violation.recovery_mm += m.radius_violation.recovery_mm;
        cut_tallies.add(&result.cut_tallies);
        total.estimated_time_s += m.estimated_time_s;
    }
    cut_tallies.finish(&mut total);
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::{CutRun, CuttingSense, Domain, EntryEvent, Move, Polygon, Region};

    fn rectangle(x: [f64; 2], y: [f64; 2]) -> Region {
        Region {
            polygons: vec![Polygon {
                outer: vec![[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]],
                holes: vec![],
            }],
            bands: vec![],
        }
    }

    fn fixture(domain: Domain, region: Region, initial_material: Region) -> ChartProblem {
        ChartProblem {
            name: "oracle fixture".into(),
            level: 0.0,
            stepdown_mm: 4.0,
            domain,
            region,
            initial_material,
            tool_radius: 4.0,
            target_deg: 60.0,
            cutting_sense: CuttingSense::Climb,
            min_cut_radius: 0.3,
            metric: None,
            open_entry: None,
            entry_anchor: None,
            chart_origin: 0.0,
            shell_scale: [1.0, 1.2],
        }
    }

    #[test]
    fn engagement_agrees_with_straight_half_plane() {
        let radius = 4.0;
        let phi = angular_directions();
        for target in [0.0_f64, 15.0, 45.0, 60.0, 70.0, 90.0, 125.0, 170.0, 180.0] {
            let stepover = radius * (1.0 - target.to_radians().cos());
            let wall = radius - stepover;
            let measured = immersed_angle([0.0, 0.0], [1.0, 0.0], radius, [1.0, 1.0], &phi, |p| {
                p[1] >= wall
            });
            let analytic = (1.0 - stepover / radius).acos().to_degrees();
            assert!(
                (measured - analytic).abs() < 0.26,
                "{measured} vs {analytic}"
            );
        }
    }

    #[test]
    fn engagement_full_slot_is_one_hundred_eighty_degrees() {
        let measured = immersed_angle(
            [0.0, 0.0],
            [0.0, 1.0],
            4.0,
            [1.0, 1.2],
            &angular_directions(),
            |p| p[1] >= 0.0,
        );
        assert_eq!(measured, 180.0);
    }

    #[test]
    fn raster_replay_agrees_with_half_plane_and_full_slot() {
        let path = Path {
            start: Some([-10.0, 0.0]),
            moves: vec![Move {
                to: [10.0, 0.0],
                kind: Kind::Cut,
            }],
            ..Path::default()
        };
        for target in [45.0_f64, 60.0, 70.0, 90.0, 180.0] {
            let wall = 4.0 * target.to_radians().cos();
            let problem = fixture(
                Domain::Plane,
                rectangle([-20.0, 20.0], [-8.0, 8.0]),
                rectangle([-20.0, 20.0], [wall, 8.0]),
            );
            let replay = evaluate(&problem, &path, false);
            let angle = replay.engagement[0].unwrap();
            assert!((angle - target).abs() <= 1.25, "{angle} vs {target}");
            assert_eq!(replay.metrics.outside_allowed_mm, 0.0);
            let fine_p95 = calibration_p95([(&problem, &path)], false, true);
            assert_eq!(fine_p95, replay.metrics.engagement_p95_deg);
        }
    }

    #[test]
    fn metric_replay_matches_stretched_two_lane_analytic_result() {
        let path = Path {
            start: Some([-16.0, -1.5]),
            moves: vec![
                Move {
                    to: [16.0, -1.5],
                    kind: Kind::Entry,
                },
                Move {
                    to: [-10.0, 0.5],
                    kind: Kind::Lift,
                },
                Move {
                    to: [10.0, 0.5],
                    kind: Kind::Cut,
                },
            ],
            ..Path::default()
        };
        let problem = fixture(
            Domain::Plane,
            rectangle([-24.0, 24.0], [-8.0, 8.0]),
            rectangle([-24.0, 24.0], [-1.5, 8.0]),
        );
        for (shell, sy) in [(false, 1.0), (true, 1.2)] {
            let measured = evaluate(&problem, &path, shell).engagement[2].unwrap();
            let expected = (1.0_f64 - 2.0 * sy / 4.0).acos().to_degrees();
            assert!(
                (measured - expected).abs() <= 1.25,
                "{measured} vs {expected}"
            );
        }
    }

    #[test]
    fn residual_components_connect_across_the_period() {
        let region = rectangle([-4.0, 4.0], [-1.0, 1.0]);
        let problem = fixture(Domain::Periodic { period: 14.0 }, region.clone(), region);
        let replay = evaluate(&problem, &Path::default(), false);
        assert_eq!(replay.metrics.remnants, 1);
        assert_eq!(replay.metrics.leftover_mm2, 16.0);
        assert_eq!(replay.metrics.reachable_leftover_mm2, 0.0);
        assert_eq!(replay.metrics.unreachable_leftover_mm2, 16.0);
        assert_eq!(replay.metrics.unreachable_remnants, 1);
    }

    #[test]
    fn entry_counts_keep_zero_length_plunges_and_charge_axial_depth() {
        let region = rectangle([-8.0, 16.0], [-8.0, 8.0]);
        let problem = fixture(Domain::Plane, region.clone(), region);
        let path = Path {
            start: Some([0.0, 0.0]),
            moves: vec![
                Move {
                    to: [0.0, 0.0],
                    kind: Kind::Entry,
                },
                Move {
                    to: [6.0, 0.0],
                    kind: Kind::Lift,
                },
                Move {
                    to: [7.0, 0.0],
                    kind: Kind::Entry,
                },
            ],
            entries: vec![
                EntryEvent {
                    first_move: 0,
                    kind: EntryKind::Plunge,
                },
                EntryEvent {
                    first_move: 2,
                    kind: EntryKind::Helix,
                },
            ],
            ..Path::default()
        };
        let result = evaluate(&problem, &path, false);
        assert_eq!(result.metrics.plunge_entries, 1);
        assert_eq!(result.metrics.helix_entries, 1);
        assert!(result.metrics.entry_time_s > 8.4);
        assert!(result.metrics.entry_removed_mm2 > 90.0);
        assert_eq!(result.metrics.cut_mm, 0.0);
    }

    #[test]
    fn anisotropic_periodic_reachability_agrees_with_exhaustive_centres() {
        let region = rectangle([-4.0, 4.0], [-2.0, 2.0]);
        let mut problem = fixture(Domain::Periodic { period: 7.0 }, region.clone(), region);
        problem.tool_radius = 1.25;
        problem.metric = Some(Metric::Constant([1.0, 1.10]));
        let scale = [1.0, 1.23];
        Grid::assert_reachable_matches_brute_force(&problem, scale);
    }

    #[test]
    fn cut_phases_split_engagement_and_attribute_radius_failures() {
        let region = rectangle([-8., 8.], [-8., 8.]);
        let mut problem = fixture(Domain::Plane, region.clone(), region);
        problem.min_cut_radius = 1.5;
        let path = Path {
            start: Some([0., 0.]),
            moves: [[1., 0.], [1., 1.], [0., 1.]]
                .into_iter()
                .map(|to| Move {
                    to,
                    kind: Kind::Cut,
                })
                .collect(),
            cut_runs: vec![
                CutRun {
                    first_move: 0,
                    phase: CutPhase::Main,
                },
                CutRun {
                    first_move: 1,
                    phase: CutPhase::Main,
                },
                CutRun {
                    first_move: 2,
                    phase: CutPhase::Recovery,
                },
            ],
            ..Path::default()
        };
        let result = evaluate(&problem, &path, false);
        assert_eq!(result.metrics.cut_mm, 3.);
        assert_eq!(result.metrics.main.cut_mm, 2.);
        assert_eq!(result.metrics.recovery.cut_mm, 1.);
        assert_eq!(result.metrics.radius_violation.pass_joins_mm, 1.);
        assert_eq!(result.metrics.radius_violation.recovery_mm, 1.);
        assert_eq!(result.metrics.radius_violation.steering_mm, 0.);
        assert_eq!(result.metrics.radius_violation.total_mm, 2.);
        let combined = combine(&[result]);
        assert_eq!(combined.main.cut_mm, 2.);
        assert_eq!(combined.recovery.cut_mm, 1.);
        assert!(combined.engagement_p95_deg.is_some());
        assert!(combined.main.engagement_p95_deg.is_some());
        assert!(combined.recovery.engagement_p95_deg.is_some());
    }

    #[test]
    fn unequal_chords_on_the_same_arc_satisfy_the_cut_radius() {
        let region = rectangle([-8., 8.], [-8., 8.]);
        let mut problem = fixture(Domain::Plane, region.clone(), region);
        problem.min_cut_radius = 2.;
        let arc_point = |angle: f64| [2. * angle.cos(), 2. * angle.sin()];
        let path = Path {
            start: Some(arc_point(0.)),
            moves: [0.4, 1.1]
                .into_iter()
                .map(|angle| Move {
                    to: arc_point(angle),
                    kind: Kind::Cut,
                })
                .collect(),
            ..Path::default()
        };
        let result = evaluate(&problem, &path, false);
        assert!((result.metrics.min_cut_radius_mm.unwrap() - 2.).abs() < 1e-12);
        assert_eq!(result.metrics.radius_violation.total_mm, 0.);
    }

    #[test]
    fn time_model_blends_same_feed_links_and_stops_for_lifts() {
        let cut = Segment {
            kind: Kind::Cut,
            length: 10.0,
            direction: [10.0, 0.0],
        };
        let link = Segment {
            kind: Kind::Link,
            ..cut
        };
        let lift = Segment {
            kind: Kind::Lift,
            length: 0.0,
            direction: [0.0, 0.0],
        };
        assert_eq!(
            estimated_time(&[cut, link], 0),
            estimated_time(&[cut, cut], 0)
        );
        assert!(estimated_time(&[cut, lift, cut], 1) > estimated_time(&[cut, link], 0));
    }
}
