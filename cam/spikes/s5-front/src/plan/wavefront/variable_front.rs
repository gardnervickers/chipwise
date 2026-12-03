//! Advance the live cleared bank along streamlines of the solved field.

use crate::{
    eval::{engagement_degrees, forward_engagement},
    section::{EdgeKind, PassFamily, Point, Polylines, segments},
};

use super::super::{
    Block, MAX_VERTICES, Planner,
    contour::{self, Contour},
    field::intersection_parameters,
    geometry::{add, distance, dot, left, lerp, scale, segment_distance, sub, unit},
    material::Material,
};
use super::{
    arrival, compare_contours, contour_edges,
    frame::Frame,
    passes::{self, Candidate, Ending},
    poisson::{Component, Grid},
    remaining_after_pass,
};

const END_ADVANCE: f64 = 0.20;
const START_ADVANCE: f64 = 0.25;
const MAX_SLOPE: f64 = 0.36;
const SEARCH_STEPS: usize = 12;
const SEARCH_REFINEMENTS: usize = 6;
const CERTIFICATE_RETRIES: usize = 64;
const UNIFORM_ADVANCE: f64 = 0.04;

pub(super) fn enabled() -> bool {
    std::env::var_os("S5_VARIABLE_FRONT").is_some()
}

pub(super) struct Domain<'walls, 'legal> {
    pub(super) legal: &'legal dyn Fn(Point, Point) -> bool,
    pub(super) walls: &'walls Polylines,
    pub(super) band: f64,
    /// Outward bank tangents at ends on an open stock face.
    pub(super) runouts: [Option<Point>; 2],
}

#[derive(Clone, Copy)]
struct WallPoint {
    ring: usize,
    edge: usize,
}

#[derive(Clone, Copy)]
struct Station {
    at: Point,
    d: f64,
    wall: Option<WallPoint>,
}

struct Stream {
    stations: Vec<Station>,
    cap: f64,
}

pub(super) struct Front {
    pub(super) contour: Contour,
    pub(super) advances: Vec<f64>,
    owners: Vec<usize>,
    tangent_ends: [bool; 2],
}

pub(super) struct Profile<'a> {
    bank: &'a Contour,
    streams: Vec<Stream>,
    step: f64,
    walls: &'a Polylines,
    runouts: [Option<Point>; 2],
}

impl Profile<'_> {
    pub(super) fn fronts(
        &self,
        stock: &Material,
        legal: impl Fn(Point, Point) -> bool,
    ) -> Vec<Front> {
        runs(self, stock, legal)
    }

    fn uniform(&self, stock: &Material) -> bool {
        let spacing = self.spacing();
        let n = self.streams.len();
        let buffer = (stock.radius / spacing).ceil() as usize;
        let start = if self.runouts[0].is_some() { buffer } else { 0 };
        let end = if self.runouts[1].is_some() {
            n.saturating_sub(buffer)
        } else {
            n
        };
        let Some(core) = self.streams.get(start..end) else {
            return false;
        };
        let [low, high] = core
            .iter()
            .map(|stream| stream.cap)
            .fold([f64::INFINITY, 0.0_f64], |[low, high], d| {
                [low.min(d), high.max(d)]
            });
        if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
            eprintln!(
                "variable advance range {low:.3}..{high:.3}, {} stations, runouts {:?}",
                core.len(),
                self.runouts
            );
        }
        core.len() >= 3
            && high >= START_ADVANCE * self.step
            && high - low <= (UNIFORM_ADVANCE * high).max(2.0 * stock.pitch)
    }

    fn spacing(&self) -> f64 {
        contour_edges(self.bank)
            .map(|(a, b)| distance(a, b))
            .sum::<f64>()
            / self
                .streams
                .len()
                .saturating_sub(usize::from(!self.bank.closed))
                .max(1) as f64
    }

    fn bound_open_advances(&mut self, radius: f64) {
        let n = self.streams.len();
        let interior = (radius / self.spacing())
            .ceil()
            .min(n.saturating_sub(1) as f64) as usize;
        for (end, runout) in self.runouts.into_iter().enumerate() {
            if runout.is_none() || interior == 0 {
                continue;
            }
            if end == 0 {
                let cap = self.streams[interior].cap;
                for stream in &mut self.streams[..interior] {
                    stream.cap = stream.cap.min(cap);
                }
            } else {
                let inner = n - 1 - interior;
                let cap = self.streams[inner].cap;
                for stream in &mut self.streams[inner + 1..] {
                    stream.cap = stream.cap.min(cap);
                }
            }
        }
    }
}

/// The input bank is sampled in climb order, at uniform arc-length stations.
/// Proposals read the same live stock at every station. The chronological
/// chord certificate owns the final decision and does not change here.
pub(super) fn propose<'a>(
    bank: &'a Contour,
    gradient: impl Fn(Point) -> Point,
    aim: f64,
    step: f64,
    stock: &Material,
    domain: Domain<'a, '_>,
) -> Profile<'a> {
    let angles = crate::eval::engagement_angles();
    let limited = |at, tangent| {
        let sides = forward_engagement(
            |p| stock.occupied(p),
            at,
            tangent,
            &angles,
            stock.radius,
            stock.pitch,
        );
        sides[1] != 0 || engagement_degrees(sides) > aim
    };
    let streams = bank
        .points
        .iter()
        .enumerate()
        .map(|(i, &at)| {
            let tangent = bank_tangent(bank, i, step);
            let normal = scale(left(tangent), -1.0);
            let mut stations = vec![Station {
                at,
                d: 0.0,
                wall: None,
            }];
            let mut cap = 0.0;
            if normal == [0.0; 2] || !(domain.legal)(at, at) {
                return Stream { stations, cap };
            }
            let increment = step / 4.0;
            for _ in 0..SEARCH_STEPS {
                let from = stations[stations.len() - 1];
                // The zero Dirichlet boundary fixes its own normal. Blend
                // into the interpolated stencil over the first march step.
                let guide = unit(gradient(add(from.at, scale(normal, increment * 0.5))));
                let direction = if dot(normal, guide) > 0.0 {
                    unit(lerp(normal, guide, (from.d / step).min(1.0)))
                } else {
                    normal
                };
                let to = add(from.at, scale(direction, increment));
                let (mut end, terminal) = clamp(from, to, &domain);
                let tangent = end.wall.map_or_else(
                    || left(direction),
                    |wall| {
                        let ring = &domain.walls[wall.ring];
                        let heading =
                            unit(sub(ring[(wall.edge + 1) % ring.len()], ring[wall.edge]));
                        scale(heading, dot(heading, tangent).signum())
                    },
                );
                if end.d <= from.d {
                    break;
                }
                if limited(end.at, tangent) {
                    let mut low = 0.0;
                    let mut high = 1.0;
                    for _ in 0..SEARCH_REFINEMENTS {
                        let mid = (low + high) * 0.5;
                        if limited(lerp(from.at, end.at, mid), left(direction)) {
                            high = mid;
                        } else {
                            low = mid;
                        }
                    }
                    end = interpolate(from, end, low);
                    cap = end.d;
                    stations.push(end);
                    break;
                }
                cap = end.d;
                stations.push(end);
                if terminal {
                    break;
                }
            }
            Stream { stations, cap }
        })
        .collect();
    let mut profile = Profile {
        bank,
        streams,
        step,
        walls: domain.walls,
        runouts: domain.runouts,
    };
    // The probe arc encounters air before the cutter reaches the open face.
    // Carry the measured interior advance through that zone.
    profile.bound_open_advances(stock.radius);
    profile
}

fn interpolate(a: Station, b: Station, t: f64) -> Station {
    Station {
        at: lerp(a.at, b.at, t),
        d: a.d + (b.d - a.d) * t,
        wall: if t >= 1.0 { b.wall } else { None },
    }
}

fn clamp(from: Station, to: Point, domain: &Domain<'_, '_>) -> (Station, bool) {
    let legal = domain.legal;
    let length = distance(from.at, to);
    let unrestricted = legal(from.at, to);
    let mut low = 0.0;
    if unrestricted {
        low = 1.0;
    } else {
        let mut high = 1.0;
        for _ in 0..SEARCH_REFINEMENTS {
            let middle = (low + high) * 0.5;
            if legal(from.at, lerp(from.at, to, middle)) {
                low = middle;
            } else {
                high = middle;
            }
        }
    }
    let limit = domain.band / length + 1.0 / (1 << SEARCH_REFINEMENTS) as f64;
    let extended = lerp(from.at, to, 1.0 + domain.band / length);
    let wall = domain
        .walls
        .iter()
        .enumerate()
        .flat_map(|(ring, points)| {
            segments(std::slice::from_ref(points))
                .enumerate()
                .filter_map(move |(edge, (a, b))| {
                    let [t, _] = intersection_parameters(from.at, extended, a, b)?;
                    let at = lerp(from.at, extended, t);
                    let d = t * (length + domain.band);
                    ((d / length - low).abs() <= limit && legal(from.at, at)).then_some(Station {
                        at,
                        d: from.d + d,
                        wall: Some(WallPoint { ring, edge }),
                    })
                })
        })
        .min_by(|a, b| a.d.total_cmp(&b.d));
    if let Some(hit) = wall {
        return (hit, true);
    }
    (
        Station {
            at: lerp(from.at, to, low),
            d: from.d + low * length,
            wall: None,
        },
        !unrestricted,
    )
}

fn bank_tangent(bank: &Contour, i: usize, step: f64) -> Point {
    let points = &bank.points;
    let n = points.len();
    let neighbour = |forward: bool| {
        let mut j = i;
        let mut travelled = 0.0;
        for _ in 1..n {
            let next = if forward {
                (j + 1) % n
            } else {
                (j + n - 1) % n
            };
            if !bank.closed && j.abs_diff(next) != 1 {
                break;
            }
            let span = distance(points[j], points[next]);
            if travelled + span >= step {
                return lerp(points[j], points[next], (step - travelled) / span);
            }
            travelled += span;
            j = next;
        }
        points[j]
    };
    unit(sub(neighbour(true), neighbour(false)))
}

fn at_advance(stream: &Stream, d: f64) -> Station {
    let i = stream.stations.partition_point(|station| station.d < d);
    if i == 0 || i == stream.stations.len() {
        return stream.stations[i.saturating_sub(1)];
    }
    let [a, b] = [stream.stations[i - 1], stream.stations[i]];
    interpolate(a, b, (d - a.d) / (b.d - a.d))
}

/// Limit both directions along the same sampled arc. The pass may lose
/// advance during filtering, including at either roll, but cannot gain it.
fn smooth(caps: &[f64], spacing: f64, closed: bool) -> Vec<f64> {
    let n = caps.len();
    let mut advance = caps.to_vec();
    for direction in [1, n - 1] {
        // An extra sweep propagates the slope limit across a closed seam.
        for offset in 0..n * (1 + usize::from(closed)) {
            let i = (offset * direction) % n;
            let j = (i + direction) % n;
            if closed || i.abs_diff(j) == 1 {
                advance[j] = advance[j].min(advance[i] + spacing * MAX_SLOPE);
            }
        }
    }
    (0..n)
        .map(|i| {
            if !closed && (i == 0 || i + 1 == n) {
                return advance[i];
            }
            let before = advance[(i + n - 1) % n];
            let after = advance[(i + 1) % n];
            advance[i].min((before + 2.0 * advance[i] + after) * 0.25)
        })
        .collect()
}

fn roll_limit(distance: f64, radius: f64) -> f64 {
    if distance < radius {
        radius - (radius * radius - distance * distance).sqrt()
    } else {
        f64::INFINITY
    }
}

fn runs(
    profile: &Profile<'_>,
    stock: &Material,
    legal: impl Fn(Point, Point) -> bool,
) -> Vec<Front> {
    let Profile {
        bank,
        streams,
        step,
        walls,
        runouts,
    } = profile;
    let step = *step;
    let n = streams.len();
    if n < 3 {
        return Vec::new();
    }
    let spacing = profile.spacing();
    let caps: Vec<_> = streams.iter().map(|stream| stream.cap).collect();
    let quiet = |i| caps[i] < END_ADVANCE * step;
    let mut intervals = Vec::new();
    if bank.closed && !(0..n).any(quiet) {
        intervals.push(((0..n).collect::<Vec<_>>(), true));
    } else {
        let start = if bank.closed {
            (0..n).find(|&i| quiet(i)).unwrap_or(0)
        } else {
            0
        };
        let mut before = start;
        let mut active = Vec::new();
        for j in 0..n + usize::from(bank.closed) {
            let i = (start + j) % n;
            let end = quiet(i) || j + 1 == n + usize::from(bank.closed);
            if end {
                if !active.is_empty() {
                    active.insert(0, before);
                    active.push(i);
                    intervals.push((std::mem::take(&mut active), false));
                }
                before = i;
            } else if j != 0 {
                active.push(i);
            }
        }
    }

    intervals
        .into_iter()
        .filter_map(|(sites, closed)| {
            if !sites.iter().any(|&i| caps[i] >= START_ADVANCE * step) {
                return None;
            }
            let mut end_runouts = if closed || bank.closed {
                [None; 2]
            } else {
                [
                    (sites[0] == 0 && !quiet(0)).then_some(runouts[0]).flatten(),
                    (sites[sites.len() - 1] == n - 1 && !quiet(n - 1))
                        .then_some(runouts[1])
                        .flatten(),
                ]
            };
            let levels: Vec<_> = sites.iter().map(|&i| caps[i]).collect();
            for _ in 0..=end_runouts.len() {
                let mut advances = smooth(&levels, spacing, closed);
                if !closed {
                    let last = advances.len() - 1;
                    for (j, advance) in advances.iter_mut().enumerate() {
                        for (end, count) in [j, last - j].into_iter().enumerate() {
                            if end_runouts[end].is_none() {
                                *advance =
                                    advance.min(roll_limit(count as f64 * spacing, stock.radius));
                            }
                        }
                    }
                }
                let stations: Vec<_> = sites
                    .iter()
                    .zip(&advances)
                    .map(|(&i, &d)| at_advance(&streams[i], d))
                    .collect();
                let mut contour = Contour {
                    points: vec![stations[0].at],
                    closed,
                };
                let mut owners = vec![sites[0]];
                let edges = stations.len() - usize::from(!closed);
                for j in 0..edges {
                    let k = (j + 1) % stations.len();
                    let [a, b] = [stations[j], stations[k]];
                    let corners = wall_corners(walls, a, b, spacing);
                    owners.extend(std::iter::repeat_n(sites[k], corners.len()));
                    contour.points.extend(corners);
                    if k != 0 {
                        contour.points.push(b.at);
                        owners.push(sites[k]);
                    }
                }
                let start = end_runouts[0].and_then(|tangent| {
                    tangent_end(contour.points.iter().copied(), tangent, stock, &legal)
                });
                let end = end_runouts[1].and_then(|tangent| {
                    tangent_end(contour.points.iter().rev().copied(), tangent, stock, &legal)
                });
                // An open face at the bank can become a forced end at full advance.
                // Preserve any tangent continuation that still reaches clearance.
                let mut forced = false;
                for (runout, missing) in
                    end_runouts.iter_mut().zip([start.is_none(), end.is_none()])
                {
                    if missing && runout.take().is_some() {
                        forced = true;
                    }
                }
                if forced {
                    continue;
                }
                let start_trim = start.as_ref().map_or(0, |(trim, _)| *trim);
                let end_trim = end.as_ref().map_or(0, |(trim, _)| *trim);
                if start_trim + end_trim + 1 >= contour.points.len() {
                    return None;
                }
                if let Some((trim, extension)) = end {
                    let stop = contour.points.len() - trim;
                    contour.points.truncate(stop);
                    owners.truncate(stop);
                    owners.extend(std::iter::repeat_n(*owners.last()?, extension.len()));
                    contour.points.extend(extension);
                }
                if let Some((trim, mut extension)) = start {
                    extension.reverse();
                    owners.splice(..trim, std::iter::repeat_n(owners[trim], extension.len()));
                    contour.points.splice(..trim, extension);
                }
                return Some(Front {
                    contour,
                    advances,
                    owners,
                    tangent_ends: end_runouts.map(|tangent| tangent.is_some()),
                });
            }
            None
        })
        .collect()
}

fn tangent_end(
    mut points: impl Iterator<Item = Point>,
    outward: Point,
    stock: &Material,
    legal: impl Fn(Point, Point) -> bool,
) -> Option<(usize, Vec<Point>)> {
    let at = points.next()?;
    if let Some(extension) = extend_into_clearance(at, outward, stock, &legal) {
        return Some((0, extension));
    }
    let mut walked = 0.0;
    let mut previous = at;
    let mut points = points.peekable();
    let mut trim = 0;
    while let Some(point) = points.next() {
        walked += distance(previous, point);
        if walked > stock.radius {
            break;
        }
        trim += 1;
        let Some(&next) = points.peek() else { break };
        let tangent = unit(sub(point, next));
        if dot(tangent, outward) > 0.0
            && let Some(extension) = extend_into_clearance(point, tangent, stock, &legal)
        {
            return Some((trim, extension));
        }
        previous = point;
    }
    None
}

// Translate the terminal streamline along the outward tangent, holding its
// advance constant until the cutter reaches the adjoining air or cleared swath.
fn extend_into_clearance(
    at: Point,
    tangent: Point,
    stock: &Material,
    legal: impl Fn(Point, Point) -> bool,
) -> Option<Vec<Point>> {
    let mut extension = Vec::new();
    let mut start = at;
    let interval = stock.pitch * 0.5;
    let margin = stock.radius + stock.pitch;
    for i in 0..=(3.0 * stock.radius / interval).ceil() as usize {
        let end = add(at, scale(tangent, i as f64 * interval));
        if !legal(start, end) {
            return None;
        }
        if i > 0 {
            extension.push(end);
        }
        if stock.clear_capsule(end, end, margin) {
            return Some(extension);
        }
        start = end;
    }
    None
}

fn wall_corners(walls: &Polylines, a: Station, b: Station, spacing: f64) -> Vec<Point> {
    let (Some(from), Some(to)) = (a.wall, b.wall) else {
        return Vec::new();
    };
    if from.ring != to.ring || from.edge == to.edge {
        return Vec::new();
    }
    let ring = &walls[from.ring];
    let n = ring.len();
    [1, n - 1]
        .into_iter()
        .filter_map(|direction| {
            let mut edge = from.edge;
            let mut last = a.at;
            let mut length = 0.0;
            let mut corners = Vec::new();
            while edge != to.edge {
                let at = ring[(edge + usize::from(direction == 1)) % n];
                length += distance(last, at);
                if length > 2.0 * spacing {
                    return None;
                }
                corners.push(at);
                last = at;
                edge = (edge + direction) % n;
            }
            length += distance(last, b.at);
            (length <= 2.0 * spacing).then_some((length, corners))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or_else(Vec::new, |(_, corners)| corners)
}

fn cleared_bank(
    planner: &Planner<'_>,
    grid: &Grid,
    component: &Component,
) -> Vec<(Contour, [Option<Point>; 2])> {
    let mut banks = Vec::new();
    let section = &planner.level.section;
    for coarse in contour::trace(&planner.field, planner.radius) {
        // Distance to material increases into cleared space; marching squares
        // puts material on the right, which is already the climb direction.
        for mut bank in passes::clip(
            planner,
            &coarse,
            &section.centre_domain_polylines,
            0.0,
            |a, b| planner.field.legal(a, b),
        ) {
            if !contour_edges(&bank).any(|(a, b)| {
                component
                    .points
                    .iter()
                    .any(|&p| segment_distance(p, a, b) <= 2.0 * grid.pitch())
            }) {
                continue;
            }
            let pose = planner.wavefront_pose().unwrap_or(grid.frame.centre);
            if bank.closed
                && let Some(seam) = bank
                    .points
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| {
                        distance(**a, pose)
                            .total_cmp(&distance(**b, pose))
                            .then_with(|| grid.frame.key(**a).cmp(&grid.frame.key(**b)))
                    })
                    .map(|(i, _)| i)
            {
                bank.points.rotate_left(seam);
            }
            let runouts = if bank.closed {
                [None; 2]
            } else {
                let start = open_end(planner, &mut bank.points);
                bank.points.reverse();
                let end = open_end(planner, &mut bank.points);
                bank.points.reverse();
                [start, end]
            };
            let Some(mut bank) = bank.resample(planner.step / 3.0, MAX_VERTICES) else {
                continue;
            };
            bank.smooth(2);
            fit_clearance(&mut bank, planner.step, &planner.material, |a, b| {
                planner.legal(a, b)
            });
            banks.push((bank, runouts));
        }
    }
    banks.sort_by(|(a, _), (b, _)| {
        compare_contours(a, b, planner.wavefront_pose(), planner.radius, grid.frame)
    });
    banks
}

fn open_end(planner: &Planner<'_>, points: &mut Vec<Point>) -> Option<Point> {
    let end = *points.first()?;
    let mut walked = 0.0;
    for i in 1..points.len() {
        let [a, b] = [points[i - 1], points[i]];
        walked += distance(a, b);
        if walked > 2.0 * planner.radius {
            break;
        }
        let outward_tangent = unit(sub(a, b));
        let hit = planner
            .level
            .section
            .edges
            .iter()
            .filter(|edge| matches!(edge.kind, EdgeKind::Open))
            .flat_map(|edge| edge.points.windows(2))
            .filter_map(|edge| {
                let [c, d] = [edge[0], edge[1]];
                let axis = unit(sub(d, c));
                let side = left(axis);
                let middle = lerp(c, d, 0.5);
                let sample = scale(side, planner.material.pitch);
                let outward = match (
                    planner.field.inside_stock(add(middle, sample)),
                    planner.field.inside_stock(sub(middle, sample)),
                ) {
                    (false, true) => side,
                    (true, false) => scale(side, -1.0),
                    _ => return None,
                };
                if dot(outward_tangent, outward) <= 0.5 || dot(sub(end, c), outward) <= 0.0 {
                    return None;
                }
                let extension = scale(axis, planner.radius);
                let [t, _] = intersection_parameters(a, b, sub(c, extension), add(d, extension))?;
                Some(t)
            })
            .min_by(f64::total_cmp);
        if let Some(t) = hit {
            points.drain(..i);
            if t < 1.0 {
                points.insert(0, lerp(a, b, t));
            }
            return Some(outward_tangent);
        }
    }
    None
}

fn fit_clearance(
    bank: &mut Contour,
    step: f64,
    stock: &Material,
    legal: impl Fn(Point, Point) -> bool,
) {
    let points = bank
        .points
        .iter()
        .enumerate()
        .map(|(i, &at)| {
            let outward = left(bank_tangent(bank, i, step));
            let at_offset = |d| add(at, scale(outward, d));
            let clear = |p| stock.clear_capsule(p, p, stock.radius + stock.pitch);
            let mut low = -4.0 * stock.pitch;
            let mut high = -low;
            if !clear(at_offset(high)) {
                return at;
            }
            for _ in 0..SEARCH_REFINEMENTS {
                let middle = (low + high) * 0.5;
                if clear(at_offset(middle)) {
                    high = middle;
                } else {
                    low = middle;
                }
            }
            let corrected = at_offset(high);
            if legal(at, corrected) { corrected } else { at }
        })
        .collect();
    bank.points = points;
}

pub(super) fn next(
    planner: &mut Planner<'_>,
    grid: &Grid,
    component: &Component,
    remaining: usize,
) -> Option<Result<(Candidate, PassFamily), Block>> {
    let mut failure = Block {
        at: component.seed,
        reason: "no live variable front at the cleared boundary",
    };
    let gradient = grid.streamline(component);
    let section = &planner.level.section;
    for (bank, runouts) in cleared_bank(planner, grid, component) {
        let along: Vec<_> = std::iter::once(0.0)
            .chain(bank.points.windows(2).scan(0.0, |arc, chord| {
                *arc += distance(chord[0], chord[1]);
                Some(*arc)
            }))
            .collect();
        let perimeter = if bank.closed {
            contour_edges(&bank).map(|(a, b)| distance(a, b)).sum()
        } else {
            f64::INFINITY
        };
        let mut profile = propose(
            &bank,
            &gradient,
            planner.aim,
            planner.step,
            &planner.material,
            Domain {
                legal: &|a, b| planner.legal(a, b),
                walls: &section.wall_offset_polylines,
                band: crate::tolerance::band(section, planner.radius),
                runouts,
            },
        );
        if profile.uniform(&planner.material) {
            if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                eprintln!("uniform variable advance uses scalar geometry");
            }
            return None;
        }
        for _ in 0..CERTIFICATE_RETRIES {
            let mut fronts = profile.fronts(&planner.material, |a, b| planner.legal(a, b));
            fronts.sort_by(|a, b| {
                compare_contours(
                    &a.contour,
                    &b.contour,
                    planner.wavefront_pose(),
                    planner.radius,
                    grid.frame,
                )
            });
            let mut retry = false;
            for front in fronts {
                let result = certify(planner, &front, grid.frame, remaining, false);
                match result {
                    Ok(candidate) => {
                        let family = if front.contour.closed {
                            PassFamily::OffsetRing
                        } else {
                            PassFamily::OneWayOffset
                        };
                        return Some(Ok((candidate, family)));
                    }
                    Err(block) => {
                        failure = block;
                        let Some((j, _)) =
                            front
                                .contour
                                .points
                                .iter()
                                .enumerate()
                                .min_by(|(_, a), (_, b)| {
                                    distance(**a, block.at)
                                        .total_cmp(&distance(**b, block.at))
                                        .then_with(|| grid.frame.key(**a).cmp(&grid.frame.key(**b)))
                                })
                        else {
                            continue;
                        };
                        let owner = front.owners[j];
                        let minimum = END_ADVANCE * planner.step;
                        if profile.streams[owner].cap - 0.20 * planner.step < minimum
                            && block.reason == "engagement above normal ceiling"
                            && let Ok(candidate) =
                                certify(planner, &front, grid.frame, remaining, true)
                        {
                            let family = if front.contour.closed {
                                PassFamily::OffsetRing
                            } else {
                                PassFamily::OneWayOffset
                            };
                            return Some(Ok((candidate, family)));
                        }
                        if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
                            eprintln!(
                                "variable front retry at {:?}: {} (cap {:.3})",
                                block.at, block.reason, profile.streams[owner].cap
                            );
                        }
                        for (stream, &arc) in profile.streams.iter_mut().zip(&along) {
                            let span = (arc - along[owner]).abs();
                            let span = span.min(perimeter - span);
                            let shoulder = ((span - planner.step) / planner.radius).clamp(0.0, 1.0);
                            let weight = 1.0 - shoulder * shoulder * (3.0 - 2.0 * shoulder);
                            let reduced = (stream.cap - weight * 0.20 * planner.step).max(0.0);
                            retry |= reduced < stream.cap;
                            stream.cap = reduced;
                        }
                    }
                }
            }
            if !retry {
                break;
            }
        }
    }
    Some(Err(failure))
}

fn certify(
    planner: &mut Planner<'_>,
    front: &Front,
    frame: Frame,
    remaining: usize,
    finishing: bool,
) -> Result<Candidate, Block> {
    let mut candidate = if front.contour.closed {
        passes::prepare(planner, &front.contour, finishing, false, frame)?
    } else {
        let at = front.contour.points[0];
        if !planner.material.clear_capsule(at, at, planner.radius)
            || !arrival::clear_link(planner, at, at)
        {
            return Err(Block {
                at,
                reason: "variable-front bank does not offer a cleared arrival",
            });
        }
        let mut trial = passes::certify(planner, front.contour.points.clone(), finishing)?;
        passes::certify_open_travel(planner, &mut trial);
        arrival::certify_wall_travel(planner, &mut trial);
        Candidate {
            trial,
            endings: Some(front.tangent_ends.map(|tangent| {
                if tangent {
                    Ending::Tangent
                } else {
                    Ending::Cleared
                }
            })),
        }
    };
    if finishing && !planner.finish_budget(&candidate.trial) {
        return Err(Block {
            at: candidate.trial.chain[0],
            reason: "variable front exceeds its finishing length allowance",
        });
    }
    arrival::check(planner, &mut candidate.trial)?;
    if remaining_after_pass(remaining, &candidate.trial.material).is_none() {
        return Err(Block {
            at: candidate.trial.chain[0],
            reason: "variable front removes less than the minimum live stock area",
        });
    }
    if std::env::var_os("S5_TRACE_SOLVED_FIELD").is_some() {
        eprintln!(
            "variable front: {} bank stations, {} chords, {:.3} mm advance",
            front.advances.len(),
            candidate.trial.chain.len() - 1,
            front.advances.iter().copied().fold(0.0, f64::max)
        );
    }
    Ok(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_open_advance_is_unchanged() {
        let measured = vec![1.0; 21];
        assert_eq!(smooth(&measured, 1.0 / 3.0, false), measured);
    }

    #[test]
    fn forced_roll_releases_its_cap_at_one_radius() {
        let radius = 6.0;
        assert_eq!(roll_limit(0.0, radius), 0.0);
        assert!(roll_limit(0.01, radius) < 0.00001);
        assert!(roll_limit(radius, radius).is_infinite());
    }
}
