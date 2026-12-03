//! March a single predicted level through a frozen Poisson field. The field
//! proposes geometry. Each accepted chord advances the live stock certificate.

use std::collections::HashSet;

use serde::Serialize;

use crate::{
    eval::{engagement_degrees, forward_engagement},
    section::{EdgeKind, MoveKind, PassFamily, PassTag, Point, segments},
};

use super::{
    Planner,
    poisson::{Component, Grid},
    stepper::{self, Access, Refusal, Search},
};
use crate::plan::{
    EPS,
    field::Polygon,
    geometry::{add, distance, dot, left, lerp, scale, segment_distance, sub, unit},
};

const LEVEL_CHANGE_PER_RADIUS: f64 = 0.25;
const PROJECTION_ITERATIONS: usize = 8;
const FACE_CORRECTIONS: usize = 1;
const CHORD_DIVISIONS: usize = 3;

pub(super) fn enabled() -> bool {
    std::env::var_os("S5_LEVEL_TRACK").is_some_and(|value| value == "1")
}

#[derive(Default, Serialize)]
pub(super) struct Counts {
    passes: usize,
    laps: usize,
    spiral_continuations: usize,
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
}

impl Counts {
    pub(super) fn needs_open_floor(&self) -> bool {
        self.passes == 0 && self.bite_handoffs > 0
    }
}

#[derive(Serialize)]
struct PassLog {
    level: f64,
    corrections: usize,
    predicted_peak_degrees: f64,
    preview_level: f64,
    widest_certified_gap_radius: Option<f64>,
    local_drops: Vec<LevelDrop>,
    leftovers: Vec<Leftover>,
    end: &'static str,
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
    trace: Option<(Cause, HashSet<[u64; 2]>)>,
}

impl SkippedStretch {
    fn finish(self, to: Point, pitch: f64, radius: f64, ended: bool) -> Option<Leftover> {
        (distance(self.from, to) > pitch).then(|| Leftover {
            from: self.from,
            to,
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
    finishing: bool,
}

#[derive(Default)]
pub(super) struct Tracker {
    seam: Option<Seam>,
    leftovers: Vec<Leftover>,
}

#[derive(Clone, Copy)]
struct Seam {
    point: Point,
    tangent: Point,
}

type Sample = Option<(f64, Point)>;

struct Level<'a, F> {
    sample: &'a F,
    pitch: f64,
    tolerance: f64,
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

    fn prediction(
        &self,
        planner: &Planner<'_>,
        faces: &[(Point, Point)],
        initial: f64,
        peak: f64,
    ) -> (f64, usize, f64) {
        let r = planner.radius;
        let pitch = planner.material.pitch;
        let mut target = initial;
        let mut measured = 0.0;
        for correction in 0..=FACE_CORRECTIONS {
            // Probe cutter contact at the projected clear-face stations.
            // This estimates the widest loaded gap without tracing or
            // certifying a candidate pass.
            measured = faces
                .iter()
                .filter_map(|&(bank, _)| {
                    let point = self.project(bank, target)?;
                    let tangent = self.tangent(point)?;
                    if !Search::legal(planner, point, point) {
                        return None;
                    }
                    let previous = sub(point, scale(tangent, pitch));
                    Some(engagement_degrees(forward_engagement(
                        |q| distance(q, previous) > r && planner.material.occupied(q),
                        point,
                        tangent,
                        &planner.angles,
                        r,
                        pitch,
                    )))
                })
                .fold(0.0, f64::max);
            if (measured - planner.aim).abs() <= 0.04 * planner.aim
                || correction == FACE_CORRECTIONS
                || measured == 0.0
            {
                return (target, correction, measured);
            }
            target = (target
                * (radial_fraction(planner.aim) / radial_fraction(measured)).clamp(0.25, 4.0))
            .clamp(initial * 0.125, peak * 0.98);
        }
        (target, FACE_CORRECTIONS, measured)
    }

    // Measure the widest effective radial gap across the first certified
    // body. A successful preview mutates only the scratch stock. The pass
    // must still certify its arrival and every chord against the live stock.
    fn measure_trace(
        &self,
        planner: &Planner<'_>,
        search: &Search,
        start: &Start,
        target: f64,
        limit: usize,
    ) -> Option<f64> {
        let mut trial = search.clone();
        let mut at = start.lane;
        let initial_heading = self.tangent(at)?;
        let mut travel = 0.0;
        let mut peak: f64 = 0.0;
        let length = (self.pitch * 0.5).min(planner.radius / 8.0);
        for _ in 0..limit {
            let tangent = self.tangent(at)?;
            let Some(next) = self.project(add(at, scale(tangent, length)), target) else {
                break;
            };
            if distance(at, next) > 1.5 * length || dot(sub(next, at), tangent) < 0.5 * length {
                break;
            }
            if !Search::legal(planner, at, next) {
                break;
            }
            peak = peak.max(
                trial
                    .check_peak(planner, at, next, 1.10 * planner.aim)
                    .ok()?,
            );
            travel += distance(at, next);
            if travel > 2.0 * planner.radius
                && distance(next, start.lane) <= 2.0 * length
                && dot(sub(at, start.lane), initial_heading) < 0.0
                && dot(sub(next, start.lane), initial_heading) >= 0.0
                && dot(initial_heading, tangent) > 0.5
            {
                break;
            }
            at = next;
        }
        (travel > planner.radius && peak > 0.0).then(|| radial_fraction(peak))
    }
}

fn radial_fraction(degrees: f64) -> f64 {
    1.0 - degrees.to_radians().cos()
}

struct Start {
    point: Point,
    tangent: Point,
    access: Access,
    blend: bool,
    continuation: bool,
    incidence: f64,
    run_in_peak: f64,
    lane: Point,
    lead: Vec<Point>,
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
    let finishing = if clear {
        false
    } else {
        counts.certificates += 1;
        search.check(planner, at, next, false)?
    };
    Ok(Chord {
        end: next,
        level,
        tracking,
        removing,
        clear,
        finishing,
    })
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
) -> Option<Start> {
    if let Some(seam) = continuation
        && let Some(lane) = field.project(seam.point, target)
        && let Some(tangent) = field.tangent(lane)
        && dot(tangent, seam.tangent) > 0.5
        && distance(lane, seam.point) <= 2.0 * planner.step
        && let Some(access) = search.access(planner, seam.point, None)
    {
        return Some(Start {
            point: seam.point,
            tangent: seam.tangent,
            access,
            blend: true,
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
            if open_air(planner, &stock, &open_edges, point)
                && search.clear_move(planner, point, point)
                && let Some(access) = search.access(planner, point, Some(point))
            {
                offers.push(Start {
                    point,
                    tangent,
                    access,
                    blend: false,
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
        if open_air(planner, &stock, &open_edges, air)
            && search.clear_move(planner, air, air)
            && let Some(access) = search.access(planner, air, Some(air))
        {
            offers.push(Start {
                point: air,
                tangent,
                access,
                blend: true,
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
        over(a)
            .total_cmp(&over(b))
            .then_with(|| a.blend.cmp(&b.blend))
            .then_with(|| incidence_key(b).cmp(&incidence_key(a)))
            .then_with(|| distance_key(a).cmp(&distance_key(b)))
            .then_with(|| grid.frame.key(a.point).cmp(&grid.frame.key(b.point)))
    });
    if !search.has_scheduled_stock() {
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
    pub(super) fn wall_strip(planner: &Planner<'_>, component: &Component, grid: &Grid) -> bool {
        let width = planner.step + grid.pitch();
        let walls = segments(&planner.level.section.wall_offset_polylines);
        component.points.iter().all(|&point| {
            walls
                .clone()
                .any(|(a, b)| segment_distance(point, a, b) <= width)
        })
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
        let mut stations = Vec::new();
        self.leftovers.retain(|stretch| {
            let reach = planner.radius + planner.step;
            if let Some(&point) = component
                .points
                .iter()
                .find(|&&point| segment_distance(point, stretch.from, stretch.to) <= reach)
            {
                stations.push(point);
                false
            } else {
                true
            }
        });
        counts.leftover_handoffs += stations.len();
        search.pass_near(planner, grid, component, &stations, bite_counts)
    }

    pub(super) fn pass(
        &mut self,
        planner: &mut Planner<'_>,
        search: &mut Search,
        grid: &Grid,
        component: &Component,
        counts: &mut Counts,
    ) -> Result<Vec<Point>, Refusal> {
        search.sync(planner);
        let sample = grid.level_field(component);
        let field = Level {
            sample: &sample,
            pitch: grid.pitch(),
            tolerance: super::retessellate::toolpath_tolerance(planner) * 0.25,
        };
        let (initial, peak) = grid.levels(component, Search::aim_advance(planner));
        let faces = grid.cleared_faces(component);
        let continuation = self
            .seam
            .take()
            .filter(|seam| planner.current() == Some(seam.point));
        if !initial.is_finite() || initial <= EPS || peak <= EPS || faces.is_empty() {
            counts.bite_handoffs += 1;
            return Err(Refusal::Field);
        }
        let (mut target, corrections, predicted_peak_degrees) =
            field.prediction(planner, &faces, initial, peak);
        let mut log = PassLog {
            level: target,
            corrections,
            predicted_peak_degrees,
            preview_level: target,
            widest_certified_gap_radius: None,
            local_drops: Vec::new(),
            leftovers: Vec::new(),
            end: "no exterior start",
        };
        let Some(mut chosen) = start(planner, search, grid, &field, &faces, target, continuation)
        else {
            counts.buried_starts += 1;
            counts.bite_handoffs += 1;
            counts.pass_log.push(log);
            return Err(Refusal::Station);
        };
        let limit = 8 * component.points.len().max(1);
        if let Some(gap) = field.measure_trace(planner, search, &chosen, target, limit) {
            log.widest_certified_gap_radius = Some(gap);
            let desired = Search::aim_advance(planner) / planner.radius;
            let corrected =
                (target * (desired / gap).clamp(0.5, 2.0)).clamp(initial * 0.125, peak * 0.98);
            if (corrected - target).abs() > 0.01 * target
                && let Some(adjusted) = start(
                    planner,
                    search,
                    grid,
                    &field,
                    &faces,
                    corrected,
                    continuation,
                )
            {
                target = corrected;
                chosen = adjusted;
                log.level = target;
                log.corrections += 1;
            }
        }
        let start = chosen;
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
        let mut tangent_only = !start.blend;
        let mut on_level = false;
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
                Search::emit_cut(planner, at, chord.end, chord.finishing);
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
        for _ in 0..limit {
            let mut accepted = None;
            let mut drop_cause = None;
            for division in 0..=CHORD_DIVISIONS {
                let length = chord / f64::from(1_u32 << division);
                let predicted = add(at, scale(tangent, length));
                let nominal = (local + slope * length).min(target);
                let projected = (!tangent_only)
                    .then(|| field.project(predicted, nominal))
                    .flatten();
                let next = projected.or_else(|| (!on_level).then_some(predicted));
                if let Some(next) = next {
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
                            if trace_causes && chord.level < nominal - EPS {
                                let cause = Cause::at_chord(removed, Some(Refusal::Geometry));
                                drop_cause = Some(cause);
                                log.local_drops.push(LevelDrop {
                                    chord: chain.len(),
                                    from: nominal,
                                    to: chord.level,
                                    refusal: Refusal::Geometry,
                                    trace: Some(CauseTrace {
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
            let Some(chord_step) = accepted else {
                at_open_edge = open_air(planner, &stock, &open_edges, at);
                break;
            };
            let Chord {
                end: next,
                level,
                tracking,
                removing,
                clear,
                finishing,
            } = chord_step;
            if on_level && (level < target - EPS || (!removing && removed)) {
                let skipped = leftover.get_or_insert_with(|| SkippedStretch {
                    from: at,
                    trace: trace_causes.then(|| {
                        (
                            drop_cause.unwrap_or_else(|| Cause::at_chord(removed, None)),
                            HashSet::new(),
                        )
                    }),
                });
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
                Search::emit_cut(planner, at, next, finishing);
                counts.emitted_chords += 1;
            }
            chain.push(next);
            travel += distance(at, next);
            removed |= removing;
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
                tangent = field
                    .tangent(at)
                    .filter(|&aim| dot(aim, heading) > 0.25)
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
            log.end = if at_open_edge {
                "open stock edge"
            } else {
                reason.description()
            };
            let (exited, departure_removed) = if access.is_none() {
                self.tangent_exit(planner, search, &mut chain, tangent, counts)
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
                let Ok(finish) = search.check(planner, previous, next, false) else {
                    planner.field.update();
                    return (false, removed);
                };
                removed |= stepper::removes(&planner.material, previous, next);
                Search::emit_cut(planner, previous, next, finish);
                counts.emitted_chords += 1;
            }
            chain.push(next);
            previous = next;
        }
        planner.field.update();
        (search.clear_move(planner, previous, previous), removed)
    }
}
