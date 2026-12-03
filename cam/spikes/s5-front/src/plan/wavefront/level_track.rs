//! March a single bracketed level through a frozen field. The field
//! proposes geometry. Each accepted chord advances the live stock certificate.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::{
    eval::{engagement_degrees, forward_engagement},
    section::{EdgeKind, MoveKind, PassFamily, PassTag, Point, segments},
};

use super::{
    Planner,
    poisson::{Component, Grid},
    stepper::{self, Access, BRIDGE_RADII, BridgeCounts, BridgeReceipt, Refusal, Search},
};
use crate::plan::{
    EPS,
    field::Polygon,
    geometry::{add, distance, dot, left, lerp, scale, segment_distance, sub, unit},
    wall_distance::field::WallDistance,
};

const LEVEL_CHANGE_PER_RADIUS: f64 = 0.25;
const PROJECTION_ITERATIONS: usize = 8;
const LEVEL_BISECTIONS: usize = 6;
const CHORD_DIVISIONS: usize = 3;

pub(super) fn enabled() -> bool {
    std::env::var_os("S5_LEVEL_TRACK").is_some_and(|value| value == "1")
}

pub(super) fn bridges_enabled() -> bool {
    !std::env::var_os("S5_LEVEL_BRIDGES").is_some_and(|value| value == "0")
}

pub(super) fn trace_geometry() -> bool {
    std::env::var_os("S5_TRACE_LEVEL_GEOMETRY").is_some_and(|value| value == "1")
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Family {
    #[default]
    Poisson,
    Wall,
}

#[derive(Clone, Copy)]
enum Selection {
    Pure(Family),
    Rate,
}

#[derive(Serialize)]
struct FamilyDecision {
    seed: Point,
    sites: usize,
    family: Option<Family>,
    poisson: RateOffer,
    wall: RateOffer,
    pass_log_index: Option<usize>,
    outcome: &'static str,
}

#[derive(Serialize)]
struct RateOffer {
    status: &'static str,
    sampled_area: f64,
    cut_seconds: f64,
    access_seconds: f64,
    area_per_second: f64,
    load_samples: usize,
}

impl RateOffer {
    fn unavailable(status: &'static str) -> Self {
        Self {
            status,
            sampled_area: 0.0,
            cut_seconds: 0.0,
            access_seconds: 0.0,
            area_per_second: 0.0,
            load_samples: 0,
        }
    }
}

#[derive(Default, Serialize)]
pub(super) struct Counts {
    pub(super) field_attempts: std::collections::BTreeMap<Family, usize>,
    passes: usize,
    laps: usize,
    spiral_continuations: usize,
    boundary_chords: usize,
    air_bridges: BridgeCounts,
    cheap_load_samples: usize,
    certificates: usize,
    emitted_chords: usize,
    tangent_starts: usize,
    extended_starts: usize,
    blended_starts: usize,
    tangent_exits: usize,
    retraces: usize,
    lifts: usize,
    buried_starts: usize,
    bite_handoffs: usize,
    leftover_stretches: usize,
    leftover_handoffs: usize,
    pass_log: Vec<PassLog>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    family_decisions: Vec<FamilyDecision>,
}

impl Counts {
    pub(super) fn needs_open_floor(&self) -> bool {
        self.passes == 0 && self.bite_handoffs > 0
    }

    pub(super) fn map_trace(&mut self, map: impl Fn(Point) -> Point) {
        for decision in &mut self.family_decisions {
            decision.seed = map(decision.seed);
        }
        for log in &mut self.pass_log {
            if let Some(trace) = &mut log.geometry {
                trace.seed = map(trace.seed);
                trace.start = trace.start.map(&map);
                trace.end = log.end_point.map(&map);
            }
        }
    }

    pub(super) fn finish_decision(&mut self, outcome: &'static str) {
        if let Some(decision) = self.family_decisions.last_mut() {
            if decision.pass_log_index == Some(self.pass_log.len()) {
                decision.pass_log_index = None;
            }
            decision.outcome = outcome;
        }
    }
}

#[derive(Serialize)]
struct PassLog {
    scalar_family: Family,
    level: f64,
    bracket_floor: f64,
    sampled_peak_degrees: f64,
    lookahead: Lookahead,
    load: LoadLength,
    local_drops: Vec<LevelDrop>,
    leftovers: Vec<Leftover>,
    end: &'static str,
    removed: bool,
    end_point: Option<Point>,
    #[serde(skip_serializing_if = "Option::is_none")]
    geometry: Option<PassGeometry>,
}

#[derive(Serialize)]
struct PassGeometry {
    seed: Point,
    start: Option<Point>,
    end: Option<Point>,
}

#[derive(Default, Serialize)]
struct LoadLength {
    cut_length: f64,
    under_half_aim_length: f64,
    nominal_sampled_cut_length: f64,
    nominal_over_ceiling_length: f64,
}

impl LoadLength {
    fn record(&mut self, length: f64, actual: f64, nominal: Option<f64>, aim: f64) {
        self.cut_length += length;
        if actual < aim * 0.5 {
            self.under_half_aim_length += length;
        }
        if let Some(peak) = nominal {
            self.nominal_sampled_cut_length += length;
            if peak > 1.10 * aim {
                self.nominal_over_ceiling_length += length;
            }
        }
    }
}

#[derive(Serialize)]
struct LevelDrop {
    chord: usize,
    from: f64,
    to: f64,
    refusal: Refusal,
    #[serde(skip_serializing_if = "Option::is_none")]
    trace: Option<CauseTrace>,
}

#[derive(Clone, Copy, Serialize)]
struct Leftover {
    from: Point,
    to: Point,
    boundary_slide: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    trace: Option<CauseTrace>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Cause {
    LevelTooDeep,
    LevelTooShallow,
    PassEnd,
    Start,
    ConvergingGap,
}

impl Cause {
    fn at_chord(removed: bool, refusal: Option<Refusal>) -> Self {
        if !removed {
            return Self::Start;
        }
        match refusal {
            Some(Refusal::Load | Refusal::ScheduledLoad) => Self::LevelTooDeep,
            Some(Refusal::Direction | Refusal::ScheduledDirection | Refusal::Geometry) => {
                Self::ConvergingGap
            }
            _ => Self::LevelTooShallow,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
struct CauseTrace {
    cause: Cause,
    area_radius2: f64,
}

struct SkippedStretch {
    from: Point,
    boundary_slide: bool,
    trace: Option<(Cause, HashSet<[u64; 2]>)>,
}

impl SkippedStretch {
    fn finish(self, to: Point, pitch: f64, radius: f64, ended: bool) -> Option<Leftover> {
        (self.boundary_slide || distance(self.from, to) > pitch).then(|| Leftover {
            from: self.from,
            to,
            boundary_slide: self.boundary_slide,
            trace: self.trace.map(|(cause, cells)| CauseTrace {
                cause: if ended && matches!(cause, Cause::LevelTooShallow) {
                    Cause::PassEnd
                } else {
                    cause
                },
                area_radius2: cells.len() as f64 * (pitch / radius).powi(2),
            }),
        })
    }
}

#[derive(Clone, Copy)]
struct Chord {
    end: Point,
    level: f64,
    tracking: bool,
    removing: bool,
    clear: bool,
    peak: f64,
    boundary_heading: Option<Point>,
}

pub(super) struct Tracker {
    selection: Selection,
    walls: Option<WallDistance>,
    bridges: bool,
    seam: Option<Seam>,
    leftovers: Vec<Leftover>,
}

#[derive(Clone, Copy)]
struct Seam {
    point: Point,
    tangent: Point,
}

type Sample = Option<(f64, Point)>;
type ProbeEdge = [(Point, f64); 2];

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Lookahead {
    Aim,
    Finish,
    Split,
    Veto,
}

struct CandidateLevel {
    level: f64,
    stations: Vec<(Point, Point)>,
    peak: f64,
    lookahead: Lookahead,
}

pub(super) struct PreparedLevel {
    values: Vec<f64>,
    peak: f64,
    floor: f64,
    choice: CandidateLevel,
}

fn level_sample<'a>(
    grid: &'a Grid,
    values: &'a [f64],
    wall: Option<&'a WallDistance>,
    peak: f64,
    radius: f64,
) -> impl Fn(Point) -> Sample + 'a {
    let interpolated = grid.level_field(values);
    move |point| {
        if let Some(wall) = wall {
            let (nearest, gap) = wall.nearest(point);
            Some((
                peak - gap / radius,
                scale(unit(sub(nearest, point)), radius.recip()),
            ))
        } else {
            interpolated(point)
        }
    }
}

struct Level<'a, F> {
    sample: &'a F,
    pitch: f64,
    tolerance: f64,
    wall_offset: bool,
}

impl<F: Fn(Point) -> Sample> Level<'_, F> {
    fn project(&self, mut point: Point, target: f64) -> Option<Point> {
        let start = point;
        for _ in 0..PROJECTION_ITERATIONS {
            let (value, gradient) = (self.sample)(point)?;
            let derivative = distance(gradient, [0.0; 2]);
            if derivative <= EPS {
                return None;
            }
            let offset = (target - value) / derivative;
            if offset.abs() <= self.tolerance {
                return Some(point);
            }
            point = add(
                point,
                scale(unit(gradient), offset.clamp(-self.pitch, self.pitch)),
            );
            if distance(start, point) > 2.0 * self.pitch {
                return None;
            }
        }
        None
    }

    fn tangent(&self, point: Point) -> Option<Point> {
        let (_, gradient) = (self.sample)(point)?;
        (distance(gradient, [0.0; 2]) > EPS).then(|| unit(left(gradient)))
    }

    fn in_band(&self, a: Point, b: Point, target: f64) -> bool {
        (0..=4).all(|i| {
            (self.sample)(lerp(a, b, f64::from(i) / 4.0)).is_some_and(|(value, gradient)| {
                let margin = self.tolerance * distance(gradient, [0.0; 2]);
                value >= -margin && value <= target + margin
            })
        })
    }

    fn meets_boundary(&self, planner: &Planner<'_>, target: f64) -> bool {
        // An open level crosses a boundary ring. Sampling the ring avoids
        // tracing the level or choosing a seam from the tessellation order.
        planner
            .level
            .section
            .centre_domain_polylines
            .iter()
            .any(|ring| {
                let mut above = false;
                let mut below = false;
                for (a, b) in ring
                    .iter()
                    .copied()
                    .zip(ring.iter().copied().cycle().skip(1))
                {
                    let steps = (distance(a, b) / self.pitch).ceil().max(1.0) as usize;
                    for i in 0..steps {
                        if let Some((value, _)) = (self.sample)(lerp(a, b, i as f64 / steps as f64))
                        {
                            above |= value >= target;
                            below |= value < target;
                        }
                    }
                    if above && below {
                        return true;
                    }
                }
                false
            })
    }

    fn probe_level(
        &self,
        planner: &Planner<'_>,
        search: &Search,
        edges: &[ProbeEdge],
        level: f64,
        counts: &mut Counts,
    ) -> Option<CandidateLevel> {
        let stations: Vec<_> = edges
            .iter()
            .filter_map(|&[(a, u), (b, v)]| {
                if (u < level) == (v < level) {
                    return None;
                }
                let point = lerp(a, b, (level - u) / (v - u));
                let point = if self.wall_offset {
                    self.project(point, level)?
                } else {
                    point
                };
                if !Search::legal(planner, point, point) {
                    return None;
                }
                self.tangent(point).map(|tangent| (point, tangent))
            })
            .collect();
        if stations.is_empty() {
            return None;
        }
        counts.cheap_load_samples += stations.len();
        let peak = stations
            .iter()
            .map(|&(point, tangent)| search.estimate_load(planner, point, tangent))
            .fold(0.0, f64::max);
        Some(CandidateLevel {
            level,
            stations,
            peak,
            lookahead: Lookahead::Aim,
        })
    }

    fn bracket_level(
        &self,
        planner: &Planner<'_>,
        search: &Search,
        edges: &[ProbeEdge],
        bounds: [f64; 2],
        counts: &mut Counts,
    ) -> Option<CandidateLevel> {
        let [mut low, mut high] = bounds;
        let mut best = (low > EPS)
            .then(|| self.probe_level(planner, search, edges, low, counts))
            .flatten();
        for _ in 0..LEVEL_BISECTIONS {
            let level = (low + high) * 0.5;
            let Some(candidate) = self.probe_level(planner, search, edges, level, counts) else {
                high = level;
                continue;
            };
            if candidate.peak <= planner.aim {
                low = level;
            } else {
                high = level;
            }
            let error = |probe: &CandidateLevel| (probe.peak - planner.aim).abs();
            if best.as_ref().is_none_or(|prior| {
                error(&candidate) < error(prior)
                    || (error(&candidate) == error(prior) && candidate.level < prior.level)
            }) {
                best = Some(candidate);
            }
        }
        let candidate = best?;
        Some(self.lookahead(planner, search, edges, bounds, candidate, counts))
    }

    fn lookahead(
        &self,
        planner: &Planner<'_>,
        search: &Search,
        edges: &[ProbeEdge],
        [floor, peak]: [f64; 2],
        candidate: CandidateLevel,
        counts: &mut Counts,
    ) -> CandidateLevel {
        let r = planner.radius;
        let pitch = planner.material.pitch;
        let sliver = (r / 4.0).max(1.25 * planner.step);
        let steps = (sliver / pitch).ceil() as usize;
        let mut widest = None;
        for &(point, tangent) in &candidate.stations {
            let normal = scale(left(tangent), -1.0);
            let remaining = (0..steps)
                .take_while(|&i| {
                    let advance = (i as f64 + 0.5) * pitch;
                    planner
                        .material
                        .occupied(add(point, scale(normal, r + advance)))
                        && Search::legal(planner, point, add(point, scale(normal, advance)))
                })
                .count();
            if remaining == steps {
                return candidate;
            }
            if remaining > 0 && widest.is_none_or(|(width, _, _)| remaining > width) {
                widest = Some((remaining, point, normal));
            }
        }
        let Some((cells, point, normal)) = widest else {
            return candidate;
        };
        let terminal = add(point, scale(normal, cells as f64 * pitch));
        if let Some((level, _)) = (self.sample)(terminal)
            && level > candidate.level
            && let Some(mut finish) =
                self.probe_level(planner, search, edges, level.min(peak), counts)
            && finish.level > candidate.level
            && finish.peak <= 1.10 * planner.aim
        {
            finish.lookahead = Lookahead::Finish;
            return finish;
        }
        let bank = self
            .project(point, 0.0)
            .unwrap_or_else(|| sub(point, scale(normal, Search::aim_advance(planner))));
        if let Some((level, _)) = (self.sample)(lerp(bank, terminal, 0.5))
            && level > EPS
            && level >= floor
            && let Some(mut half) =
                self.probe_level(planner, search, edges, level.min(peak), counts)
            && half.peak <= 1.10 * planner.aim
        {
            half.lookahead = Lookahead::Split;
            return half;
        }
        CandidateLevel {
            lookahead: Lookahead::Veto,
            ..candidate
        }
    }
}

struct Start {
    point: Point,
    tangent: Point,
    access: Access,
    blend: bool,
    on_level: bool,
    continuation: bool,
    incidence: f64,
    run_in_peak: f64,
    lane: Point,
    lead: Vec<Point>,
}

fn start_extreme(grid: &Grid, start: &Start, pitch: f64) -> (i64, i64) {
    // Use the undirected principal axis. Preserving climb after reflection
    // reverses the traversal, so the sign of an axis is not a start priority.
    let axis = grid.frame.primary();
    let offset = sub(start.lane, grid.frame.centre);
    let bucket = |length: f64| (length.abs() / pitch).round() as i64;
    (bucket(dot(offset, axis)), bucket(dot(offset, left(axis))))
}

fn open_air(
    planner: &Planner<'_>,
    stock: &Polygon,
    open_edges: &[(Point, Point)],
    at: Point,
) -> bool {
    if stock.contains(at) {
        return false;
    }
    let nearest = segments(&planner.level.section.stock_polylines)
        .map(|(a, b)| segment_distance(at, a, b))
        .fold(f64::INFINITY, f64::min);
    let band = crate::tolerance::band(&planner.level.section, planner.radius);
    nearest >= planner.radius
        && open_edges
            .iter()
            .any(|&(a, b)| segment_distance(at, a, b) <= nearest + band)
}

fn open_stock_edges(planner: &Planner<'_>) -> Vec<(Point, Point)> {
    planner
        .level
        .section
        .edges
        .iter()
        .filter(|edge| matches!(edge.kind, EdgeKind::Open))
        .flat_map(|edge| edge.points.windows(2).map(|pair| (pair[0], pair[1])))
        .collect()
}

fn lerp_level(a: f64, b: f64, fraction: f64) -> f64 {
    a + (b - a) * fraction
}

// Count stock in the nominal swept footprint that the accepted chord misses.
// This is an attribution at the time of the decision, before later cuts.
fn missed_cells<F: Fn(Point) -> Sample>(
    planner: &Planner<'_>,
    field: &Level<'_, F>,
    at: Point,
    next: Point,
    target: f64,
) -> impl Iterator<Item = [u64; 2]> {
    let nominal = field
        .project(at, target)
        .zip(field.project(next, target))
        .filter(|&(a, b)| Search::legal(planner, a, b));
    let r = planner.radius;
    nominal.into_iter().flat_map(move |(a, b)| {
        let low = std::array::from_fn(|i| a[i].min(b[i]) - r);
        let high = std::array::from_fn(|i| a[i].max(b[i]) + r);
        planner
            .material
            .residue_in_box(low, high)
            .filter(move |&p| segment_distance(p, a, b) <= r && segment_distance(p, at, next) > r)
            .map(|p| p.map(f64::to_bits))
    })
}

#[allow(clippy::too_many_arguments)]
fn certify_chord<F: Fn(Point) -> Sample>(
    planner: &Planner<'_>,
    search: &mut Search,
    field: &Level<'_, F>,
    at: Point,
    mut next: Point,
    tangent: Point,
    length: f64,
    mut level: f64,
    tracking: bool,
    counts: &mut Counts,
) -> Result<Chord, Refusal> {
    if distance(at, next) > 1.5 * length || dot(sub(next, at), tangent) < 0.5 * length {
        return Err(Refusal::Geometry);
    }
    if !Search::legal(planner, at, next) {
        let Some((slid, _)) = Search::slide(planner, at, next, tangent, length) else {
            return Err(Refusal::Geometry);
        };
        if tracking {
            let (value, gradient) = (field.sample)(slid).ok_or(Refusal::Geometry)?;
            let tolerance = field.tolerance * distance(gradient, [0.0; 2]);
            if value > level + tolerance {
                return Err(Refusal::Geometry);
            }
            level = value.min(level);
        }
        next = slid;
    }
    let removing = stepper::removes(&planner.material, at, next);
    let clear = !removing && search.clear_floor_chord(planner, at, next);
    let peak = if clear {
        0.0
    } else {
        counts.certificates += 1;
        search.check_peak(planner, at, next, 1.10 * planner.aim)?
    };
    Ok(Chord {
        end: next,
        level,
        tracking,
        removing,
        clear,
        peak,
        boundary_heading: None,
    })
}

// Projection follows the field, which can point out of the domain at an
// open edge or into a protected corner. Follow the incident domain edges
// first, then look for a forward connector back into the band.
#[allow(clippy::too_many_arguments)]
fn boundary_step<F: Fn(Point) -> Sample>(
    planner: &Planner<'_>,
    search: &mut Search,
    field: &Level<'_, F>,
    at: Point,
    heading: Point,
    length: f64,
    target: f64,
    counts: &mut Counts,
) -> Result<Chord, Refusal> {
    let minimum = planner.radius / 512.0;
    let mut try_point = |next: Point, direction: Point| {
        let advance = sub(next, at);
        let span = distance(next, at);
        if span < minimum
            || span > length + field.tolerance
            || distance(direction, [0.0; 2]) <= EPS
            || dot(unit(advance), heading) <= 0.0
            || !field.in_band(at, next, target)
            || !Search::legal(planner, at, next)
        {
            return Err(Refusal::Geometry);
        }
        let (level, _) = (field.sample)(next).ok_or(Refusal::Geometry)?;
        let mut chord = certify_chord(
            planner,
            search,
            field,
            at,
            next,
            unit(advance),
            span,
            level.clamp(0.0, target),
            true,
            counts,
        )?;
        chord.boundary_heading = Some(direction);
        Ok(chord)
    };
    let mut edges: Vec<_> = segments(&planner.level.section.centre_domain_polylines)
        .filter_map(|(a, b)| {
            let edge = unit(sub(b, a));
            let projection = add(
                a,
                scale(edge, dot(sub(at, a), edge).clamp(0.0, distance(a, b))),
            );
            (distance(at, projection) <= length).then_some((a, b, projection, edge))
        })
        .collect();
    edges.sort_by(|a, b| {
        distance(at, a.2)
            .total_cmp(&distance(at, b.2))
            .then_with(|| dot(b.3, heading).abs().total_cmp(&dot(a.3, heading).abs()))
    });
    let mut refusal = Refusal::Geometry;
    for (a, b, projection, edge) in edges {
        let (forward, backward) = if dot(edge, heading) >= 0.0 {
            (b, a)
        } else {
            (a, b)
        };
        for end in [forward, backward] {
            let along = unit(sub(end, projection));
            let available = distance(end, projection);
            for fraction in [1.0, 0.5, 0.25, 0.125] {
                let next = add(projection, scale(along, (length * fraction).min(available)));
                match try_point(next, along) {
                    Ok(chord) => return Ok(chord),
                    Err(error) if !matches!(error, Refusal::Geometry) => refusal = error,
                    Err(_) => {}
                }
            }
        }
    }
    for division in 0..=CHORD_DIVISIONS + 1 {
        let span = length / f64::from(1_u32 << division);
        for angle in [0.0_f64, 22.5, -22.5, 45.0, -45.0] {
            let (sin, cos) = angle.to_radians().sin_cos();
            let direction = add(scale(heading, cos), scale(left(heading), sin));
            match try_point(add(at, scale(direction, span)), direction) {
                Ok(chord) => return Ok(chord),
                Err(error) if !matches!(error, Refusal::Geometry) => refusal = error,
                Err(_) => {}
            }
        }
    }
    Err(refusal)
}

struct AirBridge {
    points: Vec<Point>,
    restart: Chord,
    receipt: BridgeReceipt,
}

#[allow(clippy::too_many_arguments)]
fn bridge_restart<F: Fn(Point) -> Sample>(
    planner: &Planner<'_>,
    search: &mut Search,
    field: &Level<'_, F>,
    at: Point,
    incoming: Point,
    points: &[Point],
    end: Point,
    heading: Point,
    length: f64,
    target: f64,
    counts: &mut Counts,
) -> Option<AirBridge> {
    let next = field.project(add(end, scale(heading, length)), target)?;
    if !Search::legal(planner, end, next) || !stepper::removes(&planner.material, end, next) {
        return None;
    }
    // A single fed chord is the shortest possible connector. Retain the
    // contour route when the shortcut crosses the domain or stock.
    let direct = [end];
    let direct_heading = unit(sub(end, at));
    let direct_offer = dot(direct_heading, heading) > 0.5 && dot(direct_heading, incoming) > 0.5;
    let direct_route = direct_offer
        .then(|| search.price_bridge(planner, at, &direct, end).ok())
        .flatten()
        .map(|receipt| (direct.to_vec(), receipt));
    let (route, receipt) = direct_route.or_else(|| {
        match search.price_bridge(planner, at, points, end) {
            Ok(receipt) => return Some((points.to_vec(), receipt)),
            Err(reason) => counts.air_bridges.refuse(reason),
        }
        if !direct_offer || points.len() != 1 {
            return None;
        }
        let clear_side = left(direct_heading);
        let middle = lerp(at, end, 0.5);
        [length, 2.0 * length, 4.0 * length]
            .into_iter()
            .find_map(|offset| {
                let via = add(middle, scale(clear_side, offset));
                if dot(unit(sub(via, at)), incoming) <= 0.5
                    || dot(unit(sub(end, via)), heading) <= 0.5
                {
                    return None;
                }
                let route = vec![via, end];
                search
                    .price_bridge(planner, at, &route, end)
                    .ok()
                    .map(|receipt| (route, receipt))
            })
    })?;
    let restart = match certify_chord(
        planner, search, field, end, next, heading, length, target, true, counts,
    ) {
        Ok(chord) => chord,
        Err(reason) => {
            counts.air_bridges.refuse(reason.description());
            return None;
        }
    };
    Some(AirBridge {
        points: route,
        restart,
        receipt,
    })
}

#[allow(clippy::too_many_arguments)]
fn air_bridge<F: Fn(Point) -> Sample>(
    planner: &Planner<'_>,
    search: &mut Search,
    field: &Level<'_, F>,
    at: Point,
    heading: Point,
    length: f64,
    choice: &CandidateLevel,
    counts: &mut Counts,
) -> Option<AirBridge> {
    let target = choice.level;
    let cap = BRIDGE_RADII * planner.radius;
    let mut points = Vec::new();
    let mut end = at;
    let mut tangent = heading;
    let mut travel = 0.0;
    for _ in 0..(2.0 * cap / length).ceil() as usize {
        let Some(next) = field.project(add(end, scale(tangent, length)), target) else {
            break;
        };
        let delta = sub(next, end);
        if dot(delta, tangent) < 0.5 * length || distance(end, next) > 1.5 * length {
            break;
        }
        if !search.clear_floor_chord(planner, end, next) {
            if !points.is_empty()
                && let Some(bridge) = bridge_restart(
                    planner, search, field, at, heading, &points, end, tangent, length, target,
                    counts,
                )
            {
                return Some(bridge);
            }
            break;
        }
        travel += distance(end, next);
        if travel > cap {
            counts.air_bridges.refuse("length cap");
            break;
        }
        points.push(next);
        end = next;
        tangent = field
            .tangent(end)
            .filter(|&direction| dot(direction, tangent) > 0.25)
            .unwrap_or(tangent);
    }

    let mut offers: Vec<_> = choice
        .stations
        .iter()
        .copied()
        .filter(|&(point, tangent)| {
            let toward = unit(sub(point, at));
            distance(at, point) <= cap + planner.radius
                && dot(heading, toward) > 0.5
                && dot(tangent, toward) > 0.5
        })
        .collect();
    offers.sort_by(|a, b| distance(at, a.0).total_cmp(&distance(at, b.0)));
    for (station, tangent) in offers.into_iter().take(16) {
        for i in 0..=8 {
            let Some(end) = field.project(
                sub(station, scale(tangent, f64::from(i) * length / 2.0)),
                target,
            ) else {
                continue;
            };
            let distance = distance(at, end);
            let direct = unit(sub(end, at));
            if distance < length / 2.0 || dot(direct, heading) <= 0.5 || dot(direct, tangent) <= 0.5
            {
                continue;
            }
            if let Some(bridge) = bridge_restart(
                planner,
                search,
                field,
                at,
                heading,
                &[end],
                end,
                tangent,
                length,
                target,
                counts,
            ) {
                return Some(bridge);
            }
        }
    }
    counts
        .air_bridges
        .refuse("no forward removing continuation");
    None
}

fn edge_incidence(planner: &Planner<'_>, point: Point, tangent: Point, tolerance: f64) -> f64 {
    let edges = segments(&planner.level.section.stock_polylines);
    let nearest = edges
        .clone()
        .map(|(a, b)| segment_distance(point, a, b))
        .fold(f64::INFINITY, f64::min);
    edges
        .filter(|&(a, b)| segment_distance(point, a, b) <= nearest + tolerance)
        .map(|(a, b)| dot(tangent, unit(left(sub(b, a)))).abs())
        .fold(0.0, f64::max)
}

fn run_in_peak(planner: &Planner<'_>, air: Point, lane: Point, tangent: Point) -> f64 {
    let pitch = planner.material.pitch;
    let radius = planner.radius;
    let steps = (distance(air, lane) / (radius / 8.0)).ceil().max(1.0) as usize;
    (1..=steps)
        .map(|i| {
            let point = add(air, scale(sub(lane, air), i as f64 / steps as f64));
            let prior = sub(point, scale(tangent, pitch));
            let sides = forward_engagement(
                |q| distance(q, prior) > radius && planner.material.occupied(q),
                point,
                tangent,
                &planner.angles,
                radius,
                pitch,
            );
            if sides[1] == 0 {
                engagement_degrees(sides)
            } else {
                f64::INFINITY
            }
        })
        .fold(0.0, f64::max)
}

fn start<F: Fn(Point) -> Sample>(
    planner: &Planner<'_>,
    search: &Search,
    grid: &Grid,
    field: &Level<'_, F>,
    faces: &[(Point, Point)],
    target: f64,
    continuation: Option<Seam>,
    preview: bool,
) -> Option<Start> {
    let access = |to, outside| {
        if preview {
            search.sampled_access(planner, to, outside)
        } else {
            search.access(planner, to, outside)
        }
    };
    let clear = |point| {
        if preview {
            search.sampled_clear(planner, point, point)
        } else {
            search.clear_move(planner, point, point)
        }
    };
    if let Some(seam) = continuation
        && let Some(lane) = field.project(seam.point, target)
        && let Some(tangent) = field.tangent(lane)
        && dot(tangent, seam.tangent) > 0.5
        && distance(lane, seam.point) <= 2.0 * planner.step
        && let Some(access) = access(seam.point, None)
    {
        return Some(Start {
            point: seam.point,
            tangent: seam.tangent,
            access,
            blend: true,
            on_level: false,
            continuation: true,
            incidence: 0.0,
            run_in_peak: 0.0,
            lane,
            lead: Vec::new(),
        });
    }

    let stock = Polygon::new(&planner.level.section.stock_polylines);
    let open_edges = open_stock_edges(planner);
    let radius = planner.radius;
    let spacing = radius / 4.0;
    let incoming = planner.wavefront_pose();
    if field.wall_offset
        && let Some(start) = wall_arc_start(planner, grid, field, faces, target, clear, access)
    {
        return Some(start);
    }
    let open = field.meets_boundary(planner, target);
    let mut offers = Vec::new();
    for &(bank, active) in faces {
        let Some(lane) = field.project(bank, target) else {
            continue;
        };
        let Some(tangent) = field.tangent(lane) else {
            continue;
        };
        let mut prior = lane;
        for i in 1..=12 {
            let point = sub(lane, scale(tangent, i as f64 * spacing));
            if !Search::legal(planner, point, prior) {
                break;
            }
            if (field.wall_offset || open_air(planner, &stock, &open_edges, point))
                && clear(point)
                && let Some(access) = access(point, Some(point))
            {
                offers.push(Start {
                    point,
                    tangent,
                    access,
                    blend: false,
                    on_level: false,
                    continuation: false,
                    incidence: if open {
                        edge_incidence(planner, point, tangent, grid.frame.tolerance())
                    } else {
                        0.0
                    },
                    run_in_peak: if open {
                        run_in_peak(planner, point, lane, tangent)
                    } else {
                        0.0
                    },
                    lane,
                    lead: Vec::new(),
                });
                break;
            }
            prior = point;
        }
        // A peripheral lap runs parallel to the open edge and has no
        // tangent intersection with exterior air. Enter from that same
        // open bank and blend in with the lap's tangent.
        let air = sub(bank, scale(unit(sub(active, bank)), spacing));
        if (field.wall_offset || open_air(planner, &stock, &open_edges, air))
            && clear(air)
            && let Some(access) = access(air, Some(air))
        {
            offers.push(Start {
                point: air,
                tangent,
                access,
                blend: true,
                on_level: false,
                continuation: false,
                incidence: 0.0,
                run_in_peak: planner.aim,
                lane,
                lead: Vec::new(),
            });
        }
    }
    offers.sort_by(|a, b| {
        let over = |start: &Start| (start.run_in_peak - 1.10 * planner.aim).max(0.0);
        let pitch = planner.material.pitch;
        let incidence_key = |start: &Start| (start.incidence * radius / pitch).round() as i64;
        let reference = incoming.unwrap_or(grid.frame.centre);
        let distance_key =
            |start: &Start| (distance(reference, start.point) / pitch).round() as i64;
        let lead_key = |start: &Start| (distance(start.point, start.lane) / pitch).round() as i64;
        over(a)
            .total_cmp(&over(b))
            .then_with(|| a.blend.cmp(&b.blend))
            .then_with(|| incidence_key(b).cmp(&incidence_key(a)))
            .then_with(|| distance_key(a).cmp(&distance_key(b)))
            .then_with(|| start_extreme(grid, b, pitch).cmp(&start_extreme(grid, a, pitch)))
            .then_with(|| lead_key(a).cmp(&lead_key(b)))
            .then_with(|| grid.frame.key(a.point).cmp(&grid.frame.key(b.point)))
    });
    if preview || !search.has_scheduled_stock() {
        return offers.into_iter().next();
    }
    for offer in offers.iter_mut().take(12) {
        if offer.blend {
            continue;
        }
        if let Some(lead) = exterior_lead(planner, search, &stock, &open_edges, offer) {
            return Some(lead);
        }
    }
    offers.into_iter().next()
}

fn wall_arc_start<F: Fn(Point) -> Sample>(
    planner: &Planner<'_>,
    grid: &Grid,
    field: &Level<'_, F>,
    faces: &[(Point, Point)],
    target: f64,
    clear: impl Fn(Point) -> bool,
    access: impl Fn(Point, Option<Point>) -> Option<Access>,
) -> Option<Start> {
    let step = (grid.pitch() * 0.5).min(planner.radius / 8.0);
    let reference = planner.wavefront_pose().unwrap_or(grid.frame.centre);
    faces
        .iter()
        .filter_map(|&(bank, _)| {
            let lane = field.project(bank, target)?;
            // A cleared-face crossing samples the live entrance to this
            // offset. The tangent run-in must start on the clear side of
            // that entrance, or it can split one arc into two tagged passes.
            if distance(bank, lane) > grid.pitch() {
                return None;
            }
            let tangent = field.tangent(lane)?;
            (-2..=2).find_map(|i| {
                let point =
                    field.project(add(lane, scale(tangent, f64::from(i) * step)), target)?;
                let tangent = field.tangent(point)?;
                let ahead = field.project(add(point, scale(tangent, 2.0 * step)), target)?;
                if !clear(point)
                    || !Search::legal(planner, point, ahead)
                    || !stepper::removes(&planner.material, point, ahead)
                {
                    return None;
                }
                Some(Start {
                    point,
                    tangent,
                    access: access(point, Some(point))?,
                    blend: false,
                    on_level: true,
                    continuation: false,
                    incidence: 0.0,
                    run_in_peak: 0.0,
                    lane: point,
                    lead: Vec::new(),
                })
            })
        })
        .min_by(|a, b| {
            let pitch = planner.material.pitch;
            let tolerance = 4.0 * field.tolerance;
            let travel_bin =
                |start: &Start| (distance(reference, start.point) / tolerance).round() as i64;
            travel_bin(a)
                .cmp(&travel_bin(b))
                .then_with(|| start_extreme(grid, b, pitch).cmp(&start_extreme(grid, a, pitch)))
                .then_with(|| grid.frame.key(a.point).cmp(&grid.frame.key(b.point)))
        })
}

// A straight extension only adds air. Move the earlier tangent into the
// cleared side too, so the longer run-in changes engagement at first contact.
fn exterior_lead(
    planner: &Planner<'_>,
    search: &Search,
    stock: &Polygon,
    open_edges: &[(Point, Point)],
    start: &Start,
) -> Option<Start> {
    let chord = planner.radius / 8.0;
    let span = distance(start.point, start.lane);
    let limit = 1.10 * planner.aim;
    let normal = left(start.tangent);
    for (length, offset) in [
        (span, 0.0),
        (span + planner.radius, planner.step),
        (span + 2.0 * planner.radius, planner.step),
        (span + 3.0 * planner.radius, 2.0 * planner.step),
    ] {
        let n = (length / chord).ceil().max(1.0) as usize;
        let at = |t: f64| {
            let ease = (1.0 - t).powi(2) * (1.0 + 2.0 * t);
            add(
                sub(start.lane, scale(start.tangent, (1.0 - t) * length)),
                scale(normal, ease * offset),
            )
        };
        let point = at(0.0);
        if !open_air(planner, stock, open_edges, point) || !search.clear_move(planner, point, point)
        {
            continue;
        }
        let Some(access) = search.access(planner, point, Some(point)) else {
            continue;
        };
        let mut previous = point;
        let mut lead = Vec::with_capacity(n);
        for i in 1..=n {
            let next = at(i as f64 / n as f64);
            if !Search::legal(planner, previous, next)
                || search
                    .scheduled_peak(planner, previous, next, limit)
                    .is_err()
            {
                break;
            }
            lead.push(next);
            previous = next;
        }
        if lead.len() == n {
            return Some(Start {
                point,
                tangent: start.tangent,
                access,
                blend: false,
                on_level: false,
                continuation: false,
                incidence: start.incidence,
                run_in_peak: start.run_in_peak,
                lane: start.lane,
                lead: if offset > 0.0 { lead } else { Vec::new() },
            });
        }
    }
    None
}

impl Tracker {
    pub(super) fn new(planner: &Planner<'_>, grid: &mut Grid) -> Self {
        let selection = if enabled() {
            match std::env::var("S5_LEVEL_FAMILY").as_deref() {
                Ok("wall") => Selection::Pure(Family::Wall),
                Ok("auto" | "rate") => Selection::Rate,
                _ => Selection::Pure(Family::Poisson),
            }
        } else {
            Selection::Pure(Family::Poisson)
        };
        let walls = (!matches!(selection, Selection::Pure(Family::Poisson)))
            .then(|| WallDistance::new(segments(&planner.level.section.wall_offset_polylines)))
            .flatten();
        if let Some(walls) = &walls {
            grid.set_walls(planner, walls);
        }
        Self {
            selection,
            walls,
            bridges: bridges_enabled(),
            seam: None,
            leftovers: Vec::new(),
        }
    }

    pub(super) fn chooses_by_rate(&self) -> bool {
        matches!(self.selection, Selection::Rate)
    }

    pub(super) fn family(&self, grid: &Grid, component: &Component) -> Family {
        if matches!(self.selection, Selection::Pure(Family::Wall))
            && grid.wall_contacts(component).next().is_some()
        {
            Family::Wall
        } else {
            Family::Poisson
        }
    }

    pub(super) fn choose_rate(
        &self,
        planner: &Planner<'_>,
        search: &mut Search,
        grid: &Grid,
        component: &Component,
        poisson_solved: bool,
        counts: &mut Counts,
    ) -> Option<(Family, PreparedLevel)> {
        search.sync(planner);
        let faces = if component.touches_clear {
            grid.cleared_faces(component)
        } else {
            Vec::new()
        };
        let mut offer = |family, available: bool| {
            if !available {
                return (None, RateOffer::unavailable("no field"));
            }
            let samples_before = counts.cheap_load_samples;
            let level =
                self.prepare_level(planner, search, grid, component, &faces, family, counts);
            let mut rate = match &level {
                None => RateOffer::unavailable("no bracketed level"),
                Some(level) if matches!(level.choice.lookahead, Lookahead::Veto) => {
                    RateOffer::unavailable("sliver veto")
                }
                Some(level) => self.preview(
                    planner, search, grid, component, &faces, family, level, counts,
                ),
            };
            rate.load_samples = counts.cheap_load_samples - samples_before;
            (level.filter(|_| rate.area_per_second > 0.0), rate)
        };
        let (poisson_level, poisson) = offer(Family::Poisson, poisson_solved);
        let (wall_level, wall) = offer(
            Family::Wall,
            component.touches_clear
                && self.walls.is_some()
                && grid.wall_contacts(component).next().is_some(),
        );
        let chosen = if wall.area_per_second >= poisson.area_per_second && wall_level.is_some() {
            wall_level.map(|level| (Family::Wall, level))
        } else {
            poisson_level.map(|level| (Family::Poisson, level))
        };
        counts.family_decisions.push(FamilyDecision {
            seed: component.seed,
            sites: component.points.len(),
            family: chosen.as_ref().map(|(family, _)| *family),
            poisson,
            wall,
            pass_log_index: chosen.as_ref().map(|_| counts.pass_log.len()),
            outcome: "unresolved",
        });
        chosen
    }

    fn prepare_level(
        &self,
        planner: &Planner<'_>,
        search: &Search,
        grid: &Grid,
        component: &Component,
        faces: &[(Point, Point)],
        family: Family,
        counts: &mut Counts,
    ) -> Option<PreparedLevel> {
        let aim = Search::aim_advance(planner);
        let radius = planner.radius;
        let wall = self.walls.as_ref().filter(|_| family == Family::Wall);
        let (values, initial, peak) = if let Some(wall) = wall {
            let (values, peak) = grid.wall_levels(component, wall, faces, radius);
            (values, aim / radius, peak)
        } else {
            let (initial, peak) = grid.levels(component, aim);
            (grid.trace_values(component), initial, peak)
        };
        if !peak.is_finite() || peak <= EPS || faces.is_empty() {
            return None;
        }
        let sample = level_sample(grid, &values, wall, peak, radius);
        let field = Level {
            sample: &sample,
            pitch: grid.pitch(),
            tolerance: super::retessellate::toolpath_tolerance(planner) * 0.25,
            wall_offset: wall.is_some(),
        };
        let edges = grid.probe_edges(component, &values, radius / 2.0);
        // Start above the newly admitted exterior approach on an open-floor retry.
        let floor = if planner.front_mode.open_floor_retry && counts.passes == 0 {
            initial.clamp(0.0, peak)
        } else {
            0.0
        };
        let choice = field.bracket_level(planner, search, &edges, [floor, peak], counts)?;
        drop(sample);
        Some(PreparedLevel {
            values,
            peak,
            floor,
            choice,
        })
    }

    fn preview(
        &self,
        planner: &Planner<'_>,
        search: &Search,
        grid: &Grid,
        component: &Component,
        faces: &[(Point, Point)],
        family: Family,
        level: &PreparedLevel,
        counts: &mut Counts,
    ) -> RateOffer {
        let radius = planner.radius;
        let target = level.choice.level;
        let wall = self.walls.as_ref().filter(|_| family == Family::Wall);
        let sample = level_sample(grid, &level.values, wall, level.peak, radius);
        let field = Level {
            sample: &sample,
            pitch: grid.pitch(),
            tolerance: super::retessellate::toolpath_tolerance(planner) * 0.25,
            wall_offset: wall.is_some(),
        };
        let continuation = self
            .seam
            .filter(|seam| planner.current() == Some(seam.point));
        let Some(start) = start(
            planner,
            search,
            grid,
            &field,
            faces,
            target,
            continuation,
            true,
        ) else {
            return RateOffer::unavailable("no sampled start");
        };
        let chord = (grid.pitch() * 0.5).min(radius / 8.0);
        let stride = (radius / 2.0).min(grid.pitch());
        let mut rate = RateOffer::unavailable("no sampled removal");
        rate.access_seconds = search.estimated_access_seconds(planner, &start.access, start.point)
            + search.estimated_cut_seconds(planner, start.point, start.lane, chord);
        let mut at = start.lane;
        let mut heading = field.tangent(at).unwrap_or(start.tangent);
        let mut visited = HashSet::new();
        let mut removed = false;
        let mut travel = 0.0;
        for _ in 0..8 * component.points.len().max(1) {
            // March one connected offer. Stop on a repeated station/heading,
            // so a loop or a stalled projection cannot multiply estimated area.
            let site = [
                at[0] / (stride / 2.0),
                at[1] / (stride / 2.0),
                heading[0] * 4.0,
                heading[1] * 4.0,
            ]
            .map(|value| value.round() as i64);
            if !visited.insert(site) {
                break;
            }
            let mut next_sample = None;
            for length in [stride, stride * 0.5] {
                let predicted = add(at, scale(heading, length));
                let Some(next) = field.project(predicted, target) else {
                    continue;
                };
                let span = distance(at, next);
                let direction = unit(sub(next, at));
                if span < length * 0.5
                    || span > length * 1.5
                    || dot(direction, heading) <= 0.5
                    || !Search::legal(planner, at, next)
                {
                    continue;
                }
                counts.cheap_load_samples += 1;
                let (section, peak) = search.sample_load(planner, lerp(at, next, 0.5), direction);
                next_sample = Some((next, span, direction, section, peak));
                break;
            }
            let Some((next, span, direction, section, peak)) = next_sample else {
                break;
            };
            rate.cut_seconds += search.estimated_cut_seconds(planner, at, next, chord);
            // The angular probe gives effective radial engagement at this station.
            // Scheduled load limits the predicted removal when the pass has to lower.
            let width = |degrees: f64| radius * (1.0 - degrees.min(180.0).to_radians().cos());
            let advance = width(section).min(width(planner.aim));
            let retained = if peak > planner.aim {
                width(planner.aim) / width(peak)
            } else {
                1.0
            };
            rate.sampled_area += span * advance * retained;
            if wall.is_some() && removed && section <= 0.0 {
                break;
            }
            removed |= advance > 0.0;
            travel += span;
            if travel > 2.0 * radius
                && distance(next, start.lane) <= stride
                && dot(sub(start.lane, at), start.tangent) > 0.0
                && dot(sub(next, start.lane), start.tangent) >= 0.0
            {
                break;
            }
            at = next;
            heading = field
                .tangent(at)
                .filter(|&aim| dot(aim, direction) > 0.25)
                .unwrap_or(direction);
        }
        if rate.sampled_area > 0.0 && rate.cut_seconds > 0.0 {
            rate.status = "priced";
            rate.area_per_second = rate.sampled_area / (rate.cut_seconds + rate.access_seconds);
        }
        rate
    }

    pub(super) fn wall_strip(planner: &Planner<'_>, component: &Component, grid: &Grid) -> bool {
        let width = planner.step + grid.pitch();
        let walls = segments(&planner.level.section.wall_offset_polylines);
        component.points.iter().all(|&point| {
            walls
                .clone()
                .any(|(a, b)| segment_distance(point, a, b) <= width)
        })
    }

    pub(super) fn finishes_walls(&self) -> bool {
        self.walls.is_some()
    }

    pub(super) fn bites(
        &mut self,
        planner: &mut Planner<'_>,
        search: &mut Search,
        grid: &Grid,
        component: &Component,
        counts: &mut Counts,
        bite_counts: &mut stepper::Counts,
    ) -> Result<Vec<Point>, Refusal> {
        let from = planner.wavefront_pose().unwrap_or(component.seed);
        let reach = planner.radius + planner.step;
        let compare = |a: Point, b: Point| {
            distance(from, a)
                .total_cmp(&distance(from, b))
                .then_with(|| grid.frame.key(a).cmp(&grid.frame.key(b)))
        };
        let mut nearest: Vec<_> = self.leftovers.iter().enumerate().collect();
        nearest.sort_by(|(_, a), (_, b)| {
            segment_distance(from, a.from, a.to)
                .total_cmp(&segment_distance(from, b.from, b.to))
                .then_with(|| grid.frame.key(a.from).cmp(&grid.frame.key(b.from)))
        });
        let next = nearest.into_iter().find_map(|(index, stretch)| {
            component
                .points
                .iter()
                .copied()
                .filter(|&point| segment_distance(point, stretch.from, stretch.to) <= reach)
                .min_by(|&a, &b| compare(a, b))
                .map(|point| (index, point))
        });
        let Some((index, station)) = next else {
            return search.pass_near(planner, grid, component, &[], bite_counts, usize::MAX);
        };
        counts.leftover_handoffs += 1;
        match search.pass_near(
            planner,
            grid,
            component,
            &[station],
            bite_counts,
            usize::MAX,
        ) {
            Ok(sweep) => {
                self.leftovers.remove(index);
                Ok(sweep)
            }
            Err(_) => search.pass_near(planner, grid, component, &[], bite_counts, usize::MAX),
        }
    }

    pub(super) fn pass(
        &mut self,
        planner: &mut Planner<'_>,
        search: &mut Search,
        grid: &Grid,
        component: &Component,
        family: Family,
        counts: &mut Counts,
        prepared: Option<PreparedLevel>,
    ) -> Result<Vec<Point>, Refusal> {
        search.sync(planner);
        let faces = grid.cleared_faces(component);
        let continuation = self
            .seam
            .take()
            .filter(|seam| planner.current() == Some(seam.point));
        let Some(PreparedLevel {
            values,
            peak,
            floor,
            choice,
        }) = prepared.or_else(|| {
            self.prepare_level(planner, search, grid, component, &faces, family, counts)
        })
        else {
            counts.bite_handoffs += 1;
            return Err(Refusal::Field);
        };
        let wall = self.walls.as_ref().filter(|_| family == Family::Wall);
        let sample = level_sample(grid, &values, wall, peak, planner.radius);
        let field = Level {
            sample: &sample,
            pitch: grid.pitch(),
            tolerance: super::retessellate::toolpath_tolerance(planner) * 0.25,
            wall_offset: wall.is_some(),
        };
        let target = choice.level;
        let mut log = PassLog {
            scalar_family: family,
            level: target,
            bracket_floor: floor,
            sampled_peak_degrees: choice.peak,
            lookahead: choice.lookahead,
            load: LoadLength::default(),
            local_drops: Vec::new(),
            leftovers: Vec::new(),
            end: "no exterior start",
            removed: false,
            end_point: None,
            geometry: trace_geometry().then_some(PassGeometry {
                seed: component.seed,
                start: None,
                end: None,
            }),
        };
        let Some(start) = start(
            planner,
            search,
            grid,
            &field,
            &faces,
            target,
            continuation,
            false,
        ) else {
            counts.buried_starts += 1;
            counts.bite_handoffs += 1;
            counts.pass_log.push(log);
            return Err(Refusal::Station);
        };
        if let Some(trace) = &mut log.geometry {
            trace.start = Some(start.point);
        }
        let limit = 8 * component.points.len().max(1);
        let mut access = Some(start.access);
        let mut chain = vec![start.point];
        let mut at = start.point;
        let mut tangent = start.tangent;
        let mut travel = 0.0;
        let mut local = sample(at).map_or(0.0, |(value, _)| value);
        if !start.blend {
            local = target;
        }
        let chord = (grid.pitch() * 0.5).min(planner.radius / 8.0);
        let slope = LEVEL_CHANGE_PER_RADIUS * target / planner.radius;
        let mut seam = None;
        let mut closed = false;
        let mut removed = false;
        let mut first_chord = planner.path.len();
        let mut tangent_only = !start.blend && !start.on_level;
        let mut on_level = start.on_level;
        let extended = !start.lead.is_empty();
        counts.extended_starts += usize::from(extended);
        let mut incomplete_lead = false;
        for next in start.lead {
            let length = distance(at, next);
            let heading = unit(sub(next, at));
            let result = certify_chord(
                planner, search, &field, at, next, heading, length, target, false, counts,
            );
            let Ok(chord) = result else {
                incomplete_lead = true;
                break;
            };
            if let Some(route) = access.take() {
                search.emit_access(planner, route, start.point);
                first_chord = planner.path.len();
            }
            if chord.clear {
                planner.emit(chord.end, planner.level.depth, MoveKind::Link);
            } else {
                log.load.record(
                    distance(at, chord.end),
                    chord.peak,
                    Some(chord.peak),
                    planner.aim,
                );
                Search::emit_cut(planner, at, chord.end, false);
                counts.emitted_chords += 1;
            }
            removed |= chord.removing;
            travel += distance(at, chord.end);
            at = chord.end;
            chain.push(at);
        }
        if extended && !incomplete_lead {
            tangent_only = false;
            on_level = true;
        }
        let mut leftover = None;
        let trace_causes = std::env::var_os("S5_TRACE_LEVEL_CAUSES").is_some_and(|v| v == "1");
        let stock = Polygon::new(&planner.level.section.stock_polylines);
        let open_edges = open_stock_edges(planner);
        let mut reason = Refusal::Geometry;
        let mut at_open_edge = false;
        let mut exhausted = true;
        let mut clear_loop = false;
        let mut cleared_bank = false;
        let mut clear_visits = HashMap::new();
        let mut following_boundary = false;
        let mut bridge_tried = false;
        for _ in 0..limit {
            let mut accepted = None;
            let mut drop_cause = None;
            let mut nominal_load = None;
            for division in 0..=CHORD_DIVISIONS {
                let length = chord / f64::from(1_u32 << division);
                let predicted = add(at, scale(tangent, length));
                let ramped = (local + slope * length).min(target);
                let nominal = if following_boundary
                    && field.project(predicted, target).is_some_and(|next| {
                        distance(at, next) <= 1.5 * length
                            && dot(sub(next, at), tangent) >= 0.5 * length
                            && field.in_band(at, next, target)
                            && Search::legal(planner, at, next)
                    }) {
                    target
                } else {
                    ramped
                };
                let projected = (!tangent_only)
                    .then(|| field.project(predicted, nominal))
                    .flatten();
                let next = projected.or_else(|| (!on_level).then_some(predicted));
                reason = Refusal::Geometry;
                if let Some(next) = next {
                    if nominal_load.is_none()
                        && distance(at, next) <= 1.5 * length
                        && dot(sub(next, at), tangent) >= 0.5 * length
                        && Search::legal(planner, at, next)
                    {
                        // One read-only probe on the primary offer, using the
                        // section and scheduled stock before any trial stamps.
                        nominal_load = Some(search.estimate_load(
                            planner,
                            lerp(at, next, 0.5),
                            unit(sub(next, at)),
                        ));
                    }
                    match certify_chord(
                        planner,
                        search,
                        &field,
                        at,
                        next,
                        tangent,
                        length,
                        nominal,
                        projected.is_some(),
                        counts,
                    ) {
                        Ok(chord) => {
                            if chord.level < nominal - EPS {
                                let cause = Cause::at_chord(removed, Some(Refusal::Geometry));
                                drop_cause = Some(cause);
                                log.local_drops.push(LevelDrop {
                                    chord: chain.len(),
                                    from: nominal,
                                    to: chord.level,
                                    refusal: Refusal::Geometry,
                                    trace: trace_causes.then(|| CauseTrace {
                                        cause,
                                        area_radius2: missed_cells(
                                            planner, &field, at, chord.end, nominal,
                                        )
                                        .count()
                                            as f64
                                            * (planner.material.pitch / planner.radius).powi(2),
                                    }),
                                });
                            }
                            accepted = Some(chord);
                            break;
                        }
                        Err(error) => reason = error,
                    }
                }
                if tangent_only {
                    continue;
                }

                // Keep forward progress while looking down the bank. Zero
                // is the cleared face in the field. The actual clear-chord
                // proof below also covers interpolation error at that face.
                let floor = nominal.min(0.0);
                let near = (local - slope * length).clamp(floor, nominal);
                let levels = [
                    near,
                    lerp_level(near, floor, 0.25),
                    lerp_level(near, floor, 0.5),
                    lerp_level(near, floor, 0.75),
                    floor,
                ];
                let refusal = reason;
                for level in levels {
                    if level >= nominal - EPS {
                        continue;
                    }
                    let Some(next) = field.project(predicted, level) else {
                        continue;
                    };
                    match certify_chord(
                        planner, search, &field, at, next, tangent, length, level, true, counts,
                    ) {
                        Ok(chord) => {
                            accepted = Some(chord);
                            break;
                        }
                        Err(error) => reason = error,
                    }
                }
                // In a shallow gradient the zero projection can be farther
                // than one chord. Retreat along its direction in smaller
                // increments until reaching a certified lane or clear strip.
                if accepted.is_none() {
                    for lateral in [-0.125, -0.25, -0.5, -0.75, -1.0, 0.125, 0.25] {
                        let next = add(predicted, scale(left(tangent), -lateral * length));
                        let Some((level, gradient)) = sample(next) else {
                            continue;
                        };
                        let tolerance = field.tolerance * distance(gradient, [0.0; 2]);
                        if level > nominal + tolerance {
                            continue;
                        }
                        match certify_chord(
                            planner,
                            search,
                            &field,
                            at,
                            next,
                            tangent,
                            length,
                            level.min(nominal),
                            true,
                            counts,
                        ) {
                            Ok(chord) => {
                                accepted = Some(chord);
                                break;
                            }
                            Err(error) => reason = error,
                        }
                    }
                }
                if let Some(chord) = accepted {
                    if chord.level < nominal - EPS {
                        let trace = trace_causes.then(|| {
                            let cause = Cause::at_chord(removed, Some(refusal));
                            drop_cause = Some(cause);
                            CauseTrace {
                                cause,
                                area_radius2: missed_cells(planner, &field, at, chord.end, nominal)
                                    .count() as f64
                                    * (planner.material.pitch / planner.radius).powi(2),
                            }
                        });
                        log.local_drops.push(LevelDrop {
                            chord: chain.len(),
                            from: nominal,
                            to: chord.level,
                            refusal,
                            trace,
                        });
                    }
                    break;
                }
            }
            if accepted.is_none() {
                at_open_edge = open_air(planner, &stock, &open_edges, at);
            }
            if accepted.is_none() && on_level && !at_open_edge {
                match boundary_step(planner, search, &field, at, tangent, chord, target, counts) {
                    Ok(chord) => {
                        accepted = Some(chord);
                        drop_cause = Some(Cause::ConvergingGap);
                    }
                    Err(error) => reason = error,
                }
            }
            if self.bridges
                && on_level
                && removed
                && (accepted.is_none()
                    || (!bridge_tried && accepted.is_some_and(|chord| chord.clear)))
            {
                bridge_tried = true;
                if let Some(bridge) =
                    air_bridge(planner, search, &field, at, tangent, chord, &choice, counts)
                {
                    for next in bridge.points {
                        planner.emit(next, planner.level.depth, MoveKind::Link);
                        travel += distance(at, next);
                        chain.push(next);
                        at = next;
                    }
                    counts.air_bridges.take(bridge.receipt);
                    nominal_load = Some(bridge.restart.peak);
                    accepted = Some(bridge.restart);
                    tangent = field.tangent(at).unwrap_or(tangent);
                    drop_cause = None;
                }
            }
            let Some(chord_step) = accepted else {
                exhausted = false;
                break;
            };
            let Chord {
                end: next,
                level,
                tracking,
                removing,
                clear,
                peak,
                boundary_heading,
            } = chord_step;
            following_boundary = boundary_heading.is_some();
            counts.boundary_chords += usize::from(boundary_heading.is_some());
            if on_level
                && (boundary_heading.is_some() || level < target - EPS || (!removing && removed))
            {
                let skipped = leftover.get_or_insert_with(|| SkippedStretch {
                    from: at,
                    boundary_slide: false,
                    trace: trace_causes.then(|| {
                        (
                            drop_cause.unwrap_or_else(|| Cause::at_chord(removed, None)),
                            HashSet::new(),
                        )
                    }),
                });
                skipped.boundary_slide |= following_boundary;
                if let Some((_, cells)) = &mut skipped.trace {
                    cells.extend(missed_cells(planner, &field, at, next, target));
                }
            } else if let Some(skipped) = leftover.take() {
                log.leftovers.extend(skipped.finish(
                    at,
                    planner.material.pitch,
                    planner.radius,
                    false,
                ));
            }
            if let Some(route) = access.take() {
                search.emit_access(planner, route, start.point);
                first_chord = planner.path.len();
            }
            if clear {
                planner.emit(next, planner.level.depth, MoveKind::Link);
            } else {
                log.load
                    .record(distance(at, next), peak, nominal_load, planner.aim);
                Search::emit_cut(planner, at, next, false);
                counts.emitted_chords += 1;
            }
            chain.push(next);
            travel += distance(at, next);
            removed |= removing;
            if removing {
                bridge_tried = false;
            }
            let heading = unit(sub(next, at));
            if let Some(mark) = seam {
                let mark: Seam = mark;
                let offset = sub(mark.point, at);
                if travel > 2.0 * planner.radius
                    && distance(at, mark.point) <= planner.step + 2.0 * chord
                    && dot(offset, mark.tangent) > 0.0
                    && dot(sub(next, mark.point), mark.tangent) >= 0.0
                    && dot(tangent, mark.tangent) > 0.5
                {
                    closed = true;
                }
            }
            at = next;
            local = level;
            if tangent_only
                && field.project(at, target).is_some_and(|lane| {
                    distance(at, lane) <= chord
                        && field
                            .tangent(lane)
                            .is_some_and(|aim| dot(aim, tangent) > 0.8)
                })
            {
                tangent_only = false;
            }
            if tracking {
                tangent_only = false;
                on_level = true;
                tangent = boundary_heading
                    .or_else(|| field.tangent(at).filter(|&aim| dot(aim, heading) > 0.25))
                    .unwrap_or(heading);
                if seam.is_none() && removed && (local - target).abs() <= EPS {
                    seam = Some(Seam { point: at, tangent });
                }
            } else {
                tangent = heading;
            }
            if closed {
                break;
            }
            // Stock clips a wall offset into arcs. A certified clear chord
            // marks the other bank once the existing bridge search has had
            // the opportunity to join a later arc on this offset.
            if field.wall_offset && on_level && removed && clear && (level - target).abs() <= EPS {
                cleared_bank = true;
                exhausted = false;
                break;
            }
            if removing || (!clear && search.has_scheduled_stock()) {
                clear_visits.clear();
            } else if on_level {
                // Ignore adjacent short chords in the same bin. A return
                // with the same heading after a clear loop has traversed
                // this stock without finding a removing continuation.
                let resolution = chord / 16.0;
                let point_key = at.map(|x| (x / resolution).round() as i64);
                let heading_key = tangent.map(|x| (8.0 * x).round() as i64);
                let first = clear_visits
                    .entry((point_key, heading_key))
                    .or_insert(travel);
                if travel - *first >= planner.radius / 2.0 {
                    clear_loop = true;
                    exhausted = false;
                    break;
                }
            }
        }
        if let Some(skipped) = leftover {
            log.leftovers
                .extend(skipped.finish(at, planner.material.pitch, planner.radius, true));
        }
        counts.leftover_stretches += log.leftovers.len();
        self.leftovers.extend_from_slice(&log.leftovers);
        planner.field.update();
        if closed {
            self.seam = Some(Seam { point: at, tangent });
            planner.spiral_revolutions += 1;
            counts.laps += 1;
            log.end = "lap";
        } else {
            log.end = if exhausted {
                "march budget"
            } else if clear_loop {
                "clear contour loop"
            } else if cleared_bank {
                "cleared bank"
            } else if at_open_edge {
                "open stock edge"
            } else if on_level && matches!(reason, Refusal::Geometry) {
                "no forward chord in band"
            } else {
                reason.description()
            };
            let (exited, departure_removed) = if access.is_none() {
                self.tangent_exit(planner, search, &mut chain, tangent, counts, &mut log.load)
            } else {
                (false, false)
            };
            removed |= departure_removed;
            if exited {
                counts.tangent_exits += 1;
            } else if access.is_none() && search.exact_retrace(planner, &chain) {
                counts.retraces += 1;
            } else if access.is_none()
                && let Some(point) = planner.current()
            {
                planner.emit(point, planner.safe_z, MoveKind::Retract);
                counts.lifts += 1;
            }
        }
        let family = if closed {
            PassFamily::OffsetRing
        } else {
            PassFamily::OneWayOffset
        };
        if let Some(first) =
            (first_chord..planner.path.len()).find(|&i| planner.path[i].kind.is_cut_pass())
        {
            let last = (first..planner.path.len())
                .rfind(|&i| planner.path[i].kind.is_cut_pass())
                .unwrap_or(first);
            planner.pass_tags.push(PassTag {
                first_chord: first,
                last_chord: last,
                family,
            });
        }
        counts.passes += usize::from(removed);
        counts.tangent_starts += usize::from(access.is_none() && !start.blend);
        counts.blended_starts +=
            usize::from(access.is_none() && start.blend && !start.continuation);
        counts.spiral_continuations += usize::from(access.is_none() && start.continuation);
        search.remember(planner, &chain);
        log.removed = removed;
        log.end_point = Some(at);
        counts.pass_log.push(log);
        if removed {
            Ok(chain)
        } else {
            counts.bite_handoffs += 1;
            Err(reason)
        }
    }

    fn tangent_exit(
        &self,
        planner: &mut Planner<'_>,
        search: &mut Search,
        chain: &mut Vec<Point>,
        tangent: Point,
        counts: &mut Counts,
        load: &mut LoadLength,
    ) -> (bool, bool) {
        let Some(&at) = chain.last() else {
            return (false, false);
        };
        let to = add(at, scale(tangent, planner.radius / 8.0));
        if search.clear_move(planner, at, to) {
            planner.emit(to, planner.level.depth, MoveKind::Link);
            chain.push(to);
            return (true, false);
        }
        let Some(route) = super::passes::tangent_exit(planner, at, tangent) else {
            return (false, false);
        };
        let mut previous = at;
        let mut removed = false;
        for next in route.into_iter().skip(1) {
            if search.clear_move(planner, previous, next) {
                planner.emit(next, planner.level.depth, MoveKind::Link);
            } else {
                counts.certificates += 1;
                let Ok(peak) = search.check_peak(planner, previous, next, 1.10 * planner.aim)
                else {
                    planner.field.update();
                    return (false, removed);
                };
                removed |= stepper::removes(&planner.material, previous, next);
                load.record(distance(previous, next), peak, Some(peak), planner.aim);
                Search::emit_cut(planner, previous, next, false);
                counts.emitted_chords += 1;
            }
            chain.push(next);
            previous = next;
        }
        planner.field.update();
        (search.clear_move(planner, previous, previous), removed)
    }
}
