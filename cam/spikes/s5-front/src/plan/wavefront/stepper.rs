//! Offline open-region experiment. A solved field provides a tangent at the
//! tool, and only a selected chord reaches the chronological certificates.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::{
    clearance::ClearedColumns,
    eval::{EngagementAngles, engagement_angles, engagement_degrees, forward_engagement},
    section::{Level, MoveKind, PassFamily, PathPoint, Point, segments},
};

use super::{
    Planner,
    chart::Chart,
    poisson::{Component, Grid},
};
use crate::plan::{
    EPS, Finish, LINK_MARGIN, MAX_PASSES, MAX_VERTICES,
    geometry::{add, distance, dot, left, lerp, scale, segment_distance, sub, unit},
    material::Material,
};

const MAX_STATIONS: usize = 256;

pub(super) fn enabled() -> bool {
    std::env::var_os("S5_STEPPER").is_some_and(|value| value == "1")
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Refusal {
    Field,
    Station,
    Geometry,
    Direction,
    Load,
    ScheduledDirection,
    ScheduledLoad,
    NoRemoval,
    PassLimit,
    ChordLimit,
}

impl Refusal {
    pub(super) fn description(self) -> &'static str {
        match self {
            Self::Field => "stepper has no converged field adjoining cleared space",
            Self::Station => "stepper found no reachable station with a certified removing step",
            Self::Geometry => "stepper chord leaves the centre domain or protected clearance",
            Self::Direction => "stepper section certificate found left-side load",
            Self::Load => "stepper section load exceeds the chord allowance",
            Self::ScheduledDirection => "stepper scheduled certificate found left-side load",
            Self::ScheduledLoad => "stepper scheduled load exceeds the chord allowance",
            Self::NoRemoval => "stepper chord removes no sampled stock",
            Self::PassLimit => "stepper reached its pass limit",
            Self::ChordLimit => "stepper reached its chord limit",
        }
    }
}

#[derive(Default, Serialize)]
pub(super) struct Counts {
    passes: usize,
    clear_faces: usize,
    approaches: usize,
    inaccessible: usize,
    stations: usize,
    evaluations: usize,
    certificates: usize,
    emitted_chords: usize,
    slide_chords: usize,
    allowance_chords: usize,
    halves: usize,
    terminal_targets: usize,
    tangent_exits: usize,
    station_refusals: BTreeMap<Refusal, usize>,
    pass_ends: BTreeMap<Refusal, usize>,
    retired: BTreeMap<Refusal, usize>,
}

impl Counts {
    pub(super) fn retire(&mut self, reason: Refusal) {
        *self.retired.entry(reason).or_default() += 1;
    }
}

pub(in crate::plan) struct Search {
    chart: Chart,
    world_section: Material,
    committed: Option<ClearedColumns>,
    angles: EngagementAngles,
    consumed: usize,
    previous: Vec<Point>,
}

#[derive(Clone, Copy)]
struct Cursor {
    point: Point,
    heading: Option<Point>,
    advance: f64,
}

#[derive(Clone, Copy)]
struct Offer {
    point: Point,
    heading: Point,
    slide: bool,
}

struct Step {
    cursor: Cursor,
    slide: bool,
    finishing: bool,
}

enum Access {
    Current,
    Retrace(usize),
    Clear(Point),
    Outside(Point),
}

struct Target {
    advance: f64,
    terminal: bool,
    half: bool,
}

impl Target {
    fn lookahead(remaining: f64, aim: f64, radius: f64) -> Self {
        let terminal = remaining <= 1.25 * aim;
        let half = !terminal && (remaining < 2.0 * aim || remaining - aim < radius / 4.0);
        let advance = if terminal {
            remaining
        } else if half {
            (remaining * 0.5).min(aim)
        } else {
            aim
        };
        Self {
            advance,
            terminal,
            half,
        }
    }
}

fn turn(from: Point, toward: Point, limit: f64) -> Point {
    let angle = dot(left(from), toward).atan2(dot(from, toward));
    let (sine, cosine) = angle.clamp(-limit, limit).sin_cos();
    add(scale(from, cosine), scale(left(from), sine))
}

fn max_turn(chord: f64, radius: f64) -> f64 {
    2.0 * (2.0 * chord / radius).min(1.0).asin()
}

fn right(heading: Point) -> Point {
    scale(left(heading), -1.0)
}

fn project(p: Point, a: Point, b: Point) -> Point {
    let edge = sub(b, a);
    lerp(
        a,
        b,
        (dot(sub(p, a), edge) / dot(edge, edge)).clamp(0.0, 1.0),
    )
}

fn pose(p: Point, depth: f64, kind: MoveKind) -> PathPoint {
    PathPoint {
        x: p[0],
        y: p[1],
        z_chart_depth: depth,
        kind,
    }
}

fn samples(a: Point, b: Point, pitch: f64) -> impl Iterator<Item = Point> {
    let count = (distance(a, b) / pitch).ceil().max(1.0) as usize;
    (1..=count).map(move |index| lerp(a, b, index as f64 / count as f64))
}

impl Search {
    pub(super) fn new(
        level: &Level,
        chart: Chart,
        stock: Option<&ClearedColumns>,
    ) -> Result<Self, String> {
        Ok(Self {
            chart,
            world_section: Material::new(level, false)?,
            committed: stock.cloned(),
            angles: engagement_angles(),
            consumed: 1,
            previous: Vec::new(),
        })
    }

    fn sync(&mut self, planner: &Planner<'_>) {
        for i in self.consumed..planner.path.len() {
            let [a, b] = [planner.path[i - 1], planner.path[i]].map(|p| self.chart.world_pose(p));
            if b.kind.is_cut_pass() || b.kind.is_entry() {
                if let Some(stock) = &mut self.committed {
                    stock.stamp(a, b);
                }
                let depth = self
                    .chart
                    .world_pose(pose([0.0; 2], planner.level.depth, MoveKind::Cut))
                    .z_chart_depth;
                if b.z_chart_depth <= depth + EPS {
                    let start = if a.z_chart_depth > depth + EPS {
                        lerp(
                            a.xy(),
                            b.xy(),
                            ((a.z_chart_depth - depth) / (a.z_chart_depth - b.z_chart_depth))
                                .clamp(0.0, 1.0),
                        )
                    } else {
                        a.xy()
                    };
                    self.world_section.stamp(start);
                    for point in samples(start, b.xy(), self.world_section.pitch) {
                        self.world_section.stamp(point);
                    }
                }
            }
        }
        self.consumed = self.consumed.max(planner.path.len());
    }

    fn depth(&self, planner: &Planner<'_>) -> f64 {
        self.chart
            .world_pose(pose([0.0; 2], planner.level.depth, MoveKind::Cut))
            .z_chart_depth
    }

    fn legal(planner: &Planner<'_>, a: Point, b: Point) -> bool {
        if planner.field.legal(a, b) && planner.field.clears_protected(a, b, planner.radius) {
            return true;
        }
        let band = crate::tolerance::band(&planner.level.section, planner.radius);
        planner
            .field
            .legal_wall(a, b, planner.radius, band, planner.field.legal(a, b))
    }

    // Adapted from the bite probe: find the contact of the trial chord, then
    // spend its unused length along a legal tangent. Certify the connector too.
    fn slide(
        planner: &Planner<'_>,
        a: Point,
        b: Point,
        heading: Point,
        length: f64,
    ) -> Option<(Point, Point)> {
        let band = crate::tolerance::band(&planner.level.section, planner.radius);
        let roundoff = crate::tolerance::chart_roundoff(planner.radius);
        let mut interval = [0.0, 1.0];
        for _ in 0..24 {
            let mid = (interval[0] + interval[1]) * 0.5;
            if Self::legal(planner, a, lerp(a, b, mid)) {
                interval[0] = mid;
            } else {
                interval[1] = mid;
            }
        }
        let contact = lerp(a, b, interval[0]);
        let min_chord = planner.radius / 512.0;
        segments(&planner.level.section.centre_domain_polylines)
            .filter(|&(c, d)| distance(c, d) > roundoff)
            .filter_map(|(c, d)| {
                let p = project(contact, c, d);
                if distance(contact, p) > band + roundoff {
                    return None;
                }
                let edge = if dot(sub(d, c), heading) >= 0.0 { d } else { c };
                let toward = unit(sub(edge, p));
                let remaining = (length - distance(a, p)).max(min_chord);
                let endpoint = add(p, scale(toward, remaining.min(distance(p, edge))));
                let chord = distance(a, endpoint);
                if chord < min_chord || chord > length + band || !Self::legal(planner, a, endpoint)
                {
                    return None;
                }
                let actual = unit(sub(endpoint, a));
                let turn = max_turn(chord, planner.radius).cos();
                (dot(actual, heading) >= turn - EPS && dot(actual, toward) >= turn - EPS)
                    .then_some((endpoint, toward))
            })
            .max_by(|(a_end, a_heading), (b_end, b_heading)| {
                dot(*a_heading, heading)
                    .total_cmp(&dot(*b_heading, heading))
                    .then_with(|| distance(a, *a_end).total_cmp(&distance(a, *b_end)))
            })
    }

    fn check(
        &mut self,
        planner: &Planner<'_>,
        a: Point,
        b: Point,
        allow_finish: bool,
    ) -> Result<bool, Refusal> {
        if !Self::legal(planner, a, b) {
            return Err(Refusal::Geometry);
        }
        let [a, b] = [a, b].map(|p| self.chart.world(p));
        let depth = self.depth(planner);
        let r = self.world_section.radius;
        let pitch = self.world_section.pitch;
        let heading = unit(sub(b, a));
        let normal = 1.10 * planner.aim;
        let limit = if allow_finish {
            1.25 * planner.aim
        } else {
            normal
        };
        let mut peak: f64 = 0.0;
        if let Some(stock) = &self.committed {
            let mut prior = a;
            for point in samples(a, b, pitch) {
                let sides = forward_engagement(
                    |q| distance(q, prior) >= r - 0.0001 && !stock.point_clear(q, depth + 0.0001),
                    point,
                    heading,
                    &self.angles,
                    r,
                    pitch,
                );
                if sides[1] > 0 {
                    return Err(Refusal::ScheduledDirection);
                }
                let angle = engagement_degrees(sides);
                if angle > limit {
                    return Err(Refusal::ScheduledLoad);
                }
                peak = peak.max(angle);
                prior = point;
            }
        }
        self.world_section
            .try_sweep(a, samples(a, b, pitch), |material, point| {
                let sides = forward_engagement(
                    |q| material.occupied(q),
                    point,
                    heading,
                    &self.angles,
                    r,
                    pitch,
                );
                if sides[1] > 0 {
                    return Err(Refusal::Direction);
                }
                peak = peak.max(engagement_degrees(sides));
                if peak > limit {
                    return Err(Refusal::Load);
                }
                Ok(())
            })?;
        if let Some(stock) = &mut self.committed {
            stock.stamp(pose(a, depth, MoveKind::Cut), pose(b, depth, MoveKind::Cut));
        }
        Ok(peak > normal)
    }

    fn aim_advance(planner: &Planner<'_>) -> f64 {
        planner.radius * (1.0 - planner.level.max_engagement_rad.cos())
    }

    fn depth_ahead(planner: &Planner<'_>, cursor: Point, heading: Point, aim: f64) -> f64 {
        let r = planner.radius;
        let pitch = planner.material.pitch;
        let normal = right(heading);
        // The angular contact station lies ahead of the disc centre by this
        // amount on a straight bank. Read the unswept bank on that normal.
        let ahead = (2.0 * r * aim - aim * aim).max(0.0).sqrt();
        let base = add(cursor, scale(heading, ahead));
        let point = |offset| add(base, scale(normal, offset));
        let range = r + 3.0 * aim;
        let count = (range / pitch).ceil() as usize;
        let mut far_centre: f64 = 0.0;
        let mut started = false;
        let mut stock = None;
        let mut far_stock = 0.0;
        for i in 0..=count {
            let depth = i as f64 * pitch;
            let at = point(depth);
            if planner.field.legal(at, at) {
                started = true;
                far_centre = depth;
            } else if started {
                started = false;
            }
            if planner.material.occupied(at) {
                stock.get_or_insert(depth);
                far_stock = depth;
            } else if stock.is_some() && depth - far_stock >= 2.0 * pitch {
                break;
            }
            if !started && far_centre > 0.0 && depth > far_centre + r {
                break;
            }
        }
        stock.map_or(2.0 * aim, |near| {
            let far = if far_centre > 0.0 {
                far_stock.min(far_centre + r)
            } else {
                far_stock
            };
            (far + pitch - near).max(pitch)
        })
    }

    fn step(
        &mut self,
        planner: &Planner<'_>,
        gradient: &impl Fn(Point) -> Point,
        cursor: Cursor,
        first_heading: Option<Point>,
        counts: &mut Counts,
    ) -> Result<Step, Refusal> {
        let radius = planner.radius;
        let length = radius / 8.0;
        let turn_bound = max_turn(length, radius);
        let prior = {
            let slope = gradient(add(
                cursor.point,
                scale(cursor.heading.unwrap_or_default(), length),
            ));
            if dot(slope, slope) > EPS * EPS {
                unit(left(slope))
            } else {
                first_heading.or(cursor.heading).ok_or(Refusal::Field)?
            }
        };
        let prior = first_heading.unwrap_or(prior);
        let normal_advance = Self::aim_advance(planner);
        let measure = Self::depth_ahead(planner, cursor.point, prior, normal_advance);
        let target = Target::lookahead(measure, normal_advance, radius);
        // Keep the advance continuous as the contact ray enters a taper.
        let blend = (-length / (2.0 * radius)).exp();
        let advance = if cursor.heading.is_some() {
            blend * cursor.advance + (1.0 - blend) * target.advance
        } else {
            target.advance
        };
        let aim = (1.0 - advance / radius)
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees();
        let finishing =
            target.terminal && planner.finish_mm + length <= 0.01 * (planner.cut_mm + length);
        let limit = planner.aim * if finishing { 1.25 } else { 1.10 };
        let origin = cursor.heading.unwrap_or(prior);
        let initial = turn(origin, prior, turn_bound * 0.5);
        let mut best: Option<(Offer, f64)> = None;
        let mut direction = initial;
        let mut examined = Vec::new();
        for _ in 0..3 {
            let point = add(cursor.point, scale(direction, length));
            let offer = if Self::legal(planner, cursor.point, point) {
                Some((point, direction, false))
            } else {
                Self::slide(planner, cursor.point, point, origin, length)
                    .map(|(point, heading)| (point, heading, true))
            };
            let Some((point, heading, slide)) = offer else {
                direction = turn(
                    origin,
                    add(direction, scale(left(direction), 0.35)),
                    turn_bound,
                );
                continue;
            };
            if examined.iter().any(|&old| distance(old, point) <= EPS) {
                break;
            }
            examined.push(point);
            let actual = unit(sub(point, cursor.point));
            // Probe the measured chord end against the start disc. The full
            // section and scheduled-stock checks run only on the chosen chord.
            let sides = forward_engagement(
                |q| distance(q, cursor.point) >= radius - 0.0001 && planner.material.occupied(q),
                point,
                actual,
                &self.angles,
                radius,
                planner.material.pitch,
            );
            counts.evaluations += 1;
            let load = engagement_degrees([sides[0], 0]);
            let error = aim - load;
            let score = 4.0 * engagement_degrees([0, sides[1]])
                + (load - limit).max(0.0) * 4.0
                + error.abs();
            if best.is_none_or(|(_, old)| score < old) {
                best = Some((
                    Offer {
                        point,
                        heading,
                        slide,
                    },
                    score,
                ));
            }
            let correction = if sides[1] > 0 {
                0.25
            } else {
                -error.to_radians() * 0.8
            };
            let (sine, cosine) = correction.clamp(-turn_bound, turn_bound).sin_cos();
            direction = turn(
                origin,
                add(scale(actual, cosine), scale(left(actual), sine)),
                turn_bound,
            );
        }
        let (offer, _) = best.ok_or(Refusal::Geometry)?;
        if !removes(&planner.material, cursor.point, offer.point) {
            return Err(Refusal::NoRemoval);
        }
        counts.certificates += 1;
        let allowance = self.check(planner, cursor.point, offer.point, finishing)?;
        counts.halves += usize::from(target.half);
        counts.terminal_targets += usize::from(target.terminal);
        Ok(Step {
            cursor: Cursor {
                point: offer.point,
                heading: Some(offer.heading),
                advance,
            },
            slide: offer.slide,
            finishing: allowance,
        })
    }

    fn clear_move(&self, planner: &Planner<'_>, from: Point, to: Point) -> bool {
        if !Self::legal(planner, from, to) {
            return false;
        }
        let r = planner.radius + LINK_MARGIN;
        if !planner.material.clear_capsule(from, to, r) {
            return false;
        }
        let [a, b] = [from, to].map(|p| self.chart.world(p));
        self.world_section
            .clear_capsule(a, b, self.world_section.radius)
            && self
                .committed
                .as_ref()
                .is_none_or(|stock| stock.clear_link(a, b, self.depth(planner)))
    }

    fn access(&self, planner: &Planner<'_>, to: Point, outside: Option<Point>) -> Option<Access> {
        let current = planner
            .path
            .last()
            .filter(|p| (p.z_chart_depth - planner.level.depth).abs() <= EPS)
            .map(|p| p.xy());
        if let Some(from) = current {
            if distance(from, to) <= EPS {
                return Some(Access::Current);
            }
            if self.clear_move(planner, from, to) {
                return Some(Access::Clear(to));
            }
        }
        let air = outside?;
        let into_station = distance(air, to) <= EPS
            || (Self::legal(planner, air, to)
                && planner.material.clear_capsule(air, to, planner.radius)
                && self.world_section.clear_capsule(
                    self.chart.world(air),
                    self.chart.world(to),
                    self.world_section.radius,
                )
                && self.committed.as_ref().is_none_or(|stock| {
                    stock.clear_fed_strip(
                        self.chart.world(air),
                        self.chart.world(to),
                        self.depth(planner),
                    )
                }));
        if into_station
            && self
                .committed
                .as_ref()
                .is_none_or(|stock| stock.clear_arrival(self.chart.world(air), self.depth(planner)))
        {
            return Some(Access::Outside(air));
        }
        None
    }

    fn emit_access(&self, planner: &mut Planner<'_>, access: Access, to: Point) {
        let depth = planner.level.depth;
        match access {
            Access::Current => {}
            Access::Retrace(index) => {
                for &point in self.previous[index..self.previous.len() - 1].iter().rev() {
                    planner.emit(point, depth, MoveKind::Link);
                }
            }
            Access::Clear(point) => planner.emit(point, depth, MoveKind::Link),
            Access::Outside(air) => {
                planner.travel_above(air, depth);
                if distance(air, to) > EPS {
                    planner.emit(to, depth, MoveKind::Link);
                }
            }
        }
    }

    fn station(
        &self,
        planner: &Planner<'_>,
        contact: Point,
        normal: Point,
    ) -> Option<(Point, Point, Point)> {
        let r = planner.radius;
        let heading = left(normal);
        let aim = Self::aim_advance(planner);
        let measure = Self::depth_ahead(planner, contact, heading, aim);
        let advance = Target::lookahead(measure, aim, r).advance;
        let on_lane = add(contact, scale(normal, advance));
        let chord = r / 8.0;
        let clear = |p| planner.material.clear_capsule(p, p, r);
        if !Self::legal(planner, on_lane, on_lane) {
            return None;
        }
        if clear(on_lane) {
            return Some((on_lane, on_lane, heading));
        }
        let mut prior = on_lane;
        let mut found = None;
        for i in 1..=24 {
            let point = sub(on_lane, scale(heading, i as f64 * r / 4.0));
            if !Self::legal(planner, prior, point) {
                break;
            }
            if clear(point) {
                found = Some(point);
                break;
            }
            prior = point;
        }
        let mut air = found?;
        let mut entry = air;
        for _ in 0..12 {
            let mid = lerp(prior, entry, 0.5);
            if clear(mid) {
                entry = mid;
            } else {
                prior = mid;
            }
        }
        let padded_air = sub(entry, scale(heading, chord));
        if self.clear_move(planner, padded_air, air)
            && self.clear_move(planner, padded_air, padded_air)
        {
            air = padded_air;
        }
        Some((entry, air, heading))
    }

    pub(super) fn pass(
        &mut self,
        planner: &mut Planner<'_>,
        grid: &Grid,
        component: &Component,
        counts: &mut Counts,
    ) -> Result<Vec<Point>, Refusal> {
        if counts.passes == MAX_PASSES {
            return Err(Refusal::PassLimit);
        }
        self.sync(planner);
        let gradient = grid.streamline(component);
        let radius = planner.radius;
        let aim = Self::aim_advance(planner);
        let incoming = planner.wavefront_pose().unwrap_or(component.seed);
        let mut stations = Vec::new();
        let (points, neighbors) = grid.centre_graph();
        for &i in component.indices() {
            for j in neighbors[i].into_iter().flatten() {
                let [active, clear] = [points[i], points[j]];
                if !planner.material.clear_capsule(clear, clear, radius) {
                    continue;
                }
                let normal = unit(gradient(active));
                if dot(normal, sub(active, clear)) <= EPS {
                    continue;
                }
                stations.push((active, clear, normal));
            }
        }
        counts.clear_faces += stations.len();
        stations.sort_by(|(a, _, _), (b, _, _)| {
            distance(incoming, *a)
                .total_cmp(&distance(incoming, *b))
                .then_with(|| distance(component.seed, *a).total_cmp(&distance(component.seed, *b)))
        });
        let mut access = Vec::new();
        for (active, clear, normal) in stations.into_iter().take(MAX_STATIONS) {
            let (mut a, mut b) = (clear, active);
            for _ in 0..10 {
                let mid = lerp(a, b, 0.5);
                if planner.material.clear_capsule(mid, mid, radius) {
                    a = mid;
                } else {
                    b = mid;
                }
            }
            if let Some((start, air, heading)) = self.station(planner, a, normal) {
                counts.approaches += 1;
                let offsets = [0.0, radius / 32.0, radius / 16.0];
                let Some((start, approach)) = offsets.into_iter().find_map(|offset| {
                    let point = sub(start, scale(heading, offset));
                    let landing = if offset == 0.0 { air } else { point };
                    self.access(planner, point, Some(landing))
                        .map(|route| (point, route))
                }) else {
                    counts.inaccessible += 1;
                    continue;
                };
                if access
                    .iter()
                    .any(|(_, old, _, old_heading): &(f64, Point, Access, Point)| {
                        distance(*old, start) <= radius / 64.0 && dot(*old_heading, heading) > 0.999
                    })
                {
                    continue;
                }
                let score = match approach {
                    Access::Outside(landing) => {
                        distance(incoming, landing) + distance(landing, start)
                    }
                    _ => distance(incoming, start),
                };
                access.push((score, start, approach, heading));
            }
        }
        let mut retrace = 0.0;
        if planner.path.last().is_some_and(|pose| {
            (pose.z_chart_depth - planner.level.depth).abs() <= EPS
                && self.previous.last().copied() == Some(pose.xy())
        }) {
            for (index, pair) in self.previous.windows(2).enumerate().rev() {
                retrace += distance(pair[0], pair[1]);
                let slope = gradient(pair[0]);
                if dot(slope, slope) > EPS * EPS {
                    access.push((retrace, pair[0], Access::Retrace(index), unit(left(slope))));
                }
            }
        }
        let slope = gradient(incoming);
        if dot(slope, slope) > EPS * EPS
            && let Some(route) = self.access(planner, incoming, None)
        {
            access.push((0.0, incoming, route, unit(left(slope))));
        }
        access.sort_by(|a, b| {
            a.0.total_cmp(&b.0).then_with(|| {
                distance(component.seed, a.1).total_cmp(&distance(component.seed, b.1))
            })
        });
        let mut first = None;
        for (_, start, access, heading) in access.into_iter().take(MAX_STATIONS) {
            counts.stations += 1;
            let cursor = Cursor {
                point: start,
                heading: None,
                advance: aim,
            };
            match self.step(planner, &gradient, cursor, Some(heading), counts) {
                Ok(step) => {
                    first = Some((start, access, step));
                    break;
                }
                Err(reason) => *counts.station_refusals.entry(reason).or_default() += 1,
            }
        }
        let Some((start, access, first)) = first else {
            return Err(Refusal::Station);
        };
        self.emit_access(planner, access, start);
        let first_chord = planner.path.len();
        let mut chain = vec![start];
        let mut step = first;
        let stop = loop {
            let a = *chain.last().unwrap_or(&start);
            let b = step.cursor.point;
            planner.material.stamp(a);
            for point in samples(a, b, planner.material.pitch) {
                planner.material.stamp(point);
            }
            planner.field.stamp(a, b, radius);
            planner.cut_chords.insert(a, b, planner.step);
            let length = distance(a, b);
            planner.cut_mm += length;
            if step.finishing {
                planner.finish_mm += length;
                planner.finish_stretches.push(Finish {
                    from: a,
                    to: b,
                    length_mm: length,
                });
            }
            planner.emit(b, planner.level.depth, MoveKind::Cut);
            chain.push(b);
            counts.emitted_chords += 1;
            counts.slide_chords += usize::from(step.slide);
            counts.allowance_chords += usize::from(step.finishing);
            if chain.len() == MAX_VERTICES {
                break Refusal::ChordLimit;
            }
            step = match self.step(planner, &gradient, step.cursor, None, counts) {
                Ok(step) => step,
                Err(reason) => break reason,
            };
        };
        planner.field.update();
        planner.tag_passes_from(first_chord, PassFamily::OneWayOffset);
        if stop == Refusal::NoRemoval {
            let at = step.cursor.point;
            let to = add(
                at,
                scale(step.cursor.heading.unwrap_or_default(), radius / 8.0),
            );
            if self.clear_move(planner, at, to) {
                planner.emit(to, planner.level.depth, MoveKind::Link);
                chain.push(to);
                counts.tangent_exits += 1;
            }
        }
        self.consumed = planner.path.len();
        self.previous.clone_from(&chain);
        counts.passes += 1;
        *counts.pass_ends.entry(stop).or_default() += 1;
        Ok(chain)
    }
}

fn removes(material: &Material, a: Point, b: Point) -> bool {
    let r = material.radius;
    let low = std::array::from_fn(|i| a[i].min(b[i]) - r);
    let high = std::array::from_fn(|i| a[i].max(b[i]) + r);
    material
        .residue_in_box(low, high)
        .any(|p| distance(a, p) > r && segment_distance(p, a, b) <= r)
}

#[cfg(test)]
mod tests {
    use super::Target;

    #[test]
    fn lookahead_switches_from_aim_to_equal_passes_then_terminal() {
        let radius = 6.0;
        let aim = 1.8;
        let target = Target::lookahead(3.7, aim, radius);
        assert_eq!(target.advance, aim);
        assert!(!target.terminal && !target.half);

        let target = Target::lookahead(3.2, aim, radius);
        assert_eq!(target.advance, 1.6);
        assert!(!target.terminal && target.half);

        let target = Target::lookahead(2.25, aim, radius);
        assert_eq!(target.advance, 2.25);
        assert!(target.terminal && !target.half);
    }
}
