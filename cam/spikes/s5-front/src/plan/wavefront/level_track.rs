//! March a single predicted level through a frozen Poisson field. The field
//! proposes geometry. Each accepted chord advances the live stock certificate.

use serde::Serialize;

use crate::{
    eval::{engagement_degrees, forward_engagement},
    section::{EdgeKind, MoveKind, PassFamily, Point, segments},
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
const LEVEL_CORRECTIONS: usize = 2;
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
    blended_starts: usize,
    tangent_exits: usize,
    retraces: usize,
    lifts: usize,
    buried_starts: usize,
    bite_handoffs: usize,
    pass_log: Vec<PassLog>,
}

#[derive(Serialize)]
struct PassLog {
    level: f64,
    corrections: usize,
    predicted_peak_degrees: f64,
    local_drops: Vec<LevelDrop>,
    end: &'static str,
}

#[derive(Serialize)]
struct LevelDrop {
    chord: usize,
    from: f64,
    to: f64,
    refusal: Refusal,
}

#[derive(Default)]
pub(super) struct Tracker {
    seam: Option<Seam>,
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
        for correction in 0..=LEVEL_CORRECTIONS {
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
                || correction == LEVEL_CORRECTIONS
                || measured == 0.0
            {
                return (target, correction, measured);
            }
            let radial = |degrees: f64| 1.0 - degrees.to_radians().cos();
            target = (target * (radial(planner.aim) / radial(measured)).clamp(0.25, 4.0))
                .clamp(initial * 0.125, peak * 0.98);
        }
        (target, LEVEL_CORRECTIONS, measured)
    }
}

struct Start {
    point: Point,
    tangent: Point,
    access: Access,
    blend: bool,
    continuation: bool,
    incidence: f64,
    run_in_peak: f64,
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
        });
    }

    let stock = Polygon::new(&planner.level.section.stock_polylines);
    let open_edges: Vec<_> = planner
        .level
        .section
        .edges
        .iter()
        .filter(|edge| matches!(edge.kind, EdgeKind::Open))
        .flat_map(|edge| edge.points.windows(2).map(|pair| (pair[0], pair[1])))
        .collect();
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
            });
        }
    }
    offers.into_iter().min_by(|a, b| {
        let over = |start: &Start| (start.run_in_peak - 1.10 * planner.aim).max(0.0);
        over(a)
            .total_cmp(&over(b))
            .then_with(|| a.blend.cmp(&b.blend))
            .then_with(|| b.incidence.total_cmp(&a.incidence))
            .then_with(|| {
                let reference = incoming.unwrap_or(grid.frame.centre);
                distance(reference, a.point).total_cmp(&distance(reference, b.point))
            })
            .then_with(|| grid.frame.key(a.point).cmp(&grid.frame.key(b.point)))
    })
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
        let (target, corrections, predicted_peak_degrees) =
            field.prediction(planner, &faces, initial, peak);
        let mut log = PassLog {
            level: target,
            corrections,
            predicted_peak_degrees,
            local_drops: Vec::new(),
            end: "no exterior start",
        };
        let Some(start) = start(planner, search, grid, &field, &faces, target, continuation) else {
            counts.buried_starts += 1;
            counts.bite_handoffs += 1;
            counts.pass_log.push(log);
            return Err(Refusal::Station);
        };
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
        let mut unloaded = 0.0;
        let mut first_chord = planner.path.len();
        let mut tangent_only = !start.blend;
        let mut on_level = false;
        // A lap can traverse unloaded geometry. Bound that traversal by
        // arclength (and the entire trace by the field size).
        let limit = 8 * component.points.len().max(1);
        let mut reason = Refusal::Geometry;
        for _ in 0..limit {
            let mut accepted = None;
            for division in 0..=CHORD_DIVISIONS {
                let length = chord / f64::from(1_u32 << division);
                let predicted = add(at, scale(tangent, length));
                let nominal = (local + slope * length).min(target);
                let lowered = (local - slope * length).min(target);
                let levels = [nominal, local.min(target), lowered];
                let mut load_refused = None;
                for (attempt, level) in levels.into_iter().enumerate() {
                    if attempt > 0 && load_refused.is_none() {
                        break;
                    }
                    if attempt > 0 && level >= nominal {
                        continue;
                    }
                    let projected = (!tangent_only || attempt > 0)
                        .then(|| field.project(predicted, level))
                        .flatten();
                    let mut next = match projected {
                        Some(point) => point,
                        None if !on_level && attempt == 0 => predicted,
                        None => continue,
                    };
                    if distance(at, next) > 1.5 * length
                        || dot(sub(next, at), tangent) < 0.5 * length
                    {
                        continue;
                    }
                    if !Search::legal(planner, at, next) {
                        let Some((slid, _)) = Search::slide(planner, at, next, tangent, length)
                        else {
                            continue;
                        };
                        if sample(slid).is_none_or(|(value, gradient)| {
                            let tolerance = field.tolerance * distance(gradient, [0.0; 2]);
                            value > target + tolerance
                                || (on_level && (value - local).abs() > slope * length + tolerance)
                        }) {
                            continue;
                        }
                        next = slid;
                    }
                    if let Some(mark) = seam {
                        let mark: Seam = mark;
                        if travel > 2.0 * planner.radius
                            && distance(at, mark.point) <= 2.0 * chord
                            && dot(sub(at, mark.point), mark.tangent) < 0.0
                            && dot(sub(next, mark.point), mark.tangent) >= 0.0
                            && dot(tangent, mark.tangent) > 0.5
                        {
                            closed = true;
                            break;
                        }
                    }
                    let removing = stepper::removes(&planner.material, at, next);
                    let clear = !removing && search.clear_move(planner, at, next);
                    let finish = if clear {
                        false
                    } else {
                        counts.certificates += 1;
                        match search.check(planner, at, next, false) {
                            Ok(finish) => finish,
                            Err(error) => {
                                reason = error;
                                if matches!(error, Refusal::Load | Refusal::ScheduledLoad) {
                                    load_refused = Some(error);
                                    continue;
                                }
                                break;
                            }
                        }
                    };
                    if let Some(refusal) = load_refused {
                        log.local_drops.push(LevelDrop {
                            chord: chain.len(),
                            from: nominal,
                            to: level,
                            refusal,
                        });
                    }
                    accepted = Some((next, level, projected.is_some(), removing, clear, finish));
                    break;
                }
                if accepted.is_some() || closed {
                    break;
                }
            }
            if closed {
                break;
            }
            let Some((next, level, tracking, removing, clear, finish)) = accepted else {
                break;
            };
            if let Some(route) = access.take() {
                search.emit_access(planner, route, start.point);
                first_chord = planner.path.len();
            }
            if clear {
                planner.emit(next, planner.level.depth, MoveKind::Link);
            } else {
                Search::emit_cut(planner, at, next, finish);
                counts.emitted_chords += 1;
            }
            chain.push(next);
            let length = distance(at, next);
            travel += length;
            removed |= removing;
            unloaded = if removing { 0.0 } else { unloaded + length };
            let heading = unit(sub(next, at));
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
                tangent = field.tangent(at).unwrap_or(heading);
                if seam.is_none() && (local - target).abs() <= EPS {
                    seam = Some(Seam { point: at, tangent });
                }
            } else {
                tangent = heading;
            }
            if unloaded > 2.0 * planner.radius {
                reason = Refusal::NoRemoval;
                break;
            }
        }
        planner.field.update();
        if closed {
            self.seam = Some(Seam { point: at, tangent });
            planner.spiral_revolutions += 1;
            counts.laps += 1;
            log.end = "lap";
        } else {
            log.end = reason.description();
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
        planner.tag_passes_from(first_chord, family);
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
