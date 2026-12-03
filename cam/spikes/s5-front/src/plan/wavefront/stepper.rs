//! Offline open-region experiment. A solved field provides a tangent at the
//! tool, and only a selected chord reaches the chronological certificates.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::{
    clearance::ClearedColumns,
    eval::{
        EngagementAngles, engagement_angles, engagement_degrees, exact_stop_block_seconds,
        forward_engagement,
    },
    section::{Level, MoveKind, PassFamily, PathPoint, Point, segments},
};

use super::{
    Planner,
    chart::Chart,
    poisson::{Component, Grid},
};
use crate::plan::{
    EPS, Finish, LINK_MARGIN,
    geometry::{add, distance, dot, left, lerp, scale, segment_distance, sub, unit},
    material::Material,
};

const MAX_STATIONS: usize = 256;
const FIELD_DEFLECTION: f64 = 15.0_f64.to_radians();
const AIM_ERROR_FRACTION: f64 = 0.05;
const FALLBACK_BRACKET: f64 = std::f64::consts::FRAC_PI_4;
const FALLBACK_TRIES: usize = 30;
pub(super) use super::TRACKED_BRIDGE_RADII as BRIDGE_RADII;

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
    Target,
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
            Self::Target => "stepper did not bracket a climb chord at target load",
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
    edge_attempts: usize,
    constructed_chords: usize,
    fallback_chords: usize,
    certificates: usize,
    emitted_chords: usize,
    slide_chords: usize,
    allowance_chords: usize,
    halves: usize,
    terminal_targets: usize,
    terminal_slide_chords: usize,
    terminal_pass_ends: usize,
    half_pass_ends: usize,
    tangent_exits: usize,
    leftover_bridges: BridgeCounts,
    station_refusals: BTreeMap<Refusal, usize>,
    pass_ends: BTreeMap<Refusal, usize>,
    retired: BTreeMap<Refusal, usize>,
}

#[derive(Default, Serialize)]
pub(super) struct BridgeCounts {
    taken: Vec<BridgeReceipt>,
    refused: BTreeMap<&'static str, usize>,
}

impl BridgeCounts {
    pub(super) fn refuse(&mut self, reason: &'static str) {
        *self.refused.entry(reason).or_default() += 1;
    }

    pub(super) fn take(&mut self, bridge: BridgeReceipt) {
        self.taken.push(bridge);
    }
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct BridgeReceipt {
    length_radius: f64,
    fed_seconds: f64,
    lift_seconds: f64,
}

impl Counts {
    pub(super) fn all_approaches_inaccessible(&self) -> bool {
        self.approaches > 0 && self.approaches == self.inaccessible && self.passes == 0
    }

    pub(super) fn retire(&mut self, reason: Refusal) {
        *self.retired.entry(reason).or_default() += 1;
    }
}

#[derive(Clone)]
pub(in crate::plan) struct Search {
    chart: Chart,
    section: Material,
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
    turns: [f64; 3],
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
    terminal_target: bool,
    half_target: bool,
}

pub(super) enum Access {
    Current,
    Retrace(usize),
    Clear(Point),
    Bridge(Point, BridgeReceipt),
    Outside(Point),
}

struct Target {
    advance: f64,
    terminal: bool,
    half: bool,
}

struct Bank {
    near: f64,
    width: f64,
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
    rotate(from, signed_turn(from, toward).clamp(-limit, limit))
}

fn signed_turn(from: Point, toward: Point) -> f64 {
    dot(left(from), toward).atan2(dot(from, toward))
}

fn rotate(from: Point, angle: f64) -> Point {
    let (sine, cosine) = angle.sin_cos();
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
            section: Material::new(level, true)?,
            committed: stock.cloned(),
            angles: engagement_angles(),
            consumed: 1,
            previous: Vec::new(),
        })
    }

    pub(super) fn sync(&mut self, planner: &Planner<'_>) {
        for i in self.consumed..planner.path.len() {
            let [a, b] = [planner.path[i - 1], planner.path[i]];
            if b.kind.is_cut_pass() || b.kind.is_entry() {
                if let Some(stock) = &mut self.committed {
                    stock.stamp(self.chart.world_pose(a), self.chart.world_pose(b));
                }
                let depth = planner.level.depth;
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
                    self.section.stamp(start);
                    for point in samples(start, b.xy(), self.section.pitch) {
                        self.section.stamp(point);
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

    pub(super) fn legal(planner: &Planner<'_>, a: Point, b: Point) -> bool {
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
    pub(super) fn slide(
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

    pub(super) fn check(
        &mut self,
        planner: &Planner<'_>,
        a: Point,
        b: Point,
        allow_finish: bool,
    ) -> Result<bool, Refusal> {
        let normal = 1.10 * planner.aim;
        let limit = if allow_finish {
            1.25 * planner.aim
        } else {
            normal
        };
        self.check_peak(planner, a, b, limit)
            .map(|peak| peak > normal)
    }

    pub(super) fn check_peak(
        &mut self,
        planner: &Planner<'_>,
        a: Point,
        b: Point,
        limit: f64,
    ) -> Result<f64, Refusal> {
        if !Self::legal(planner, a, b) {
            return Err(Refusal::Geometry);
        }
        let depth = self.depth(planner);
        let r = self.section.radius;
        let pitch = self.section.pitch;
        let heading = unit(sub(b, a));
        let mut peak = self.scheduled_peak(planner, a, b, limit)?;
        let [world_a, world_b] = [a, b].map(|p| self.chart.world(p));
        self.section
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
            stock.stamp(
                pose(world_a, depth, MoveKind::Cut),
                pose(world_b, depth, MoveKind::Cut),
            );
        }
        Ok(peak)
    }

    pub(super) fn has_scheduled_stock(&self) -> bool {
        self.committed.is_some()
    }

    /// One angular probe with a virtual lead-in one probe pitch back.
    /// This estimates load at a station without certifying or stamping a move.
    pub(super) fn estimate_load(&self, planner: &Planner<'_>, point: Point, tangent: Point) -> f64 {
        self.sample_load(planner, point, tangent).1
    }

    pub(super) fn sample_load(
        &self,
        planner: &Planner<'_>,
        point: Point,
        tangent: Point,
    ) -> (f64, f64) {
        let r = self.section.radius;
        let pitch = self.section.pitch;
        let prior = sub(point, scale(tangent, pitch));
        let section_load = engagement_degrees(forward_engagement(
            |q| distance(q, prior) > r && self.section.occupied(q),
            point,
            tangent,
            &self.angles,
            r,
            pitch,
        ));
        let Some(stock) = &self.committed else {
            return (section_load, section_load);
        };
        let units = self.chart.local_length(1.0);
        let world_point = self.chart.world(point);
        let world_prior = self.chart.world(prior);
        let world_tangent = unit(sub(world_point, world_prior));
        let world_r = r / units;
        let depth = self.depth(planner);
        let scheduled_load = engagement_degrees(forward_engagement(
            |q| {
                distance(q, world_prior) >= world_r - 0.0001
                    && !stock.point_clear(q, depth + 0.0001)
            },
            world_point,
            world_tangent,
            &self.angles,
            world_r,
            pitch / units,
        ));
        (section_load, section_load.max(scheduled_load))
    }

    pub(super) fn scheduled_peak(
        &self,
        planner: &Planner<'_>,
        a: Point,
        b: Point,
        limit: f64,
    ) -> Result<f64, Refusal> {
        let depth = self.depth(planner);
        let r = self.section.radius;
        let pitch = self.section.pitch;
        let mut peak: f64 = 0.0;
        let [world_a, world_b] = [a, b].map(|p| self.chart.world(p));
        if let Some(stock) = &self.committed {
            let world_heading = unit(sub(world_b, world_a));
            let world_r = r / self.chart.local_length(1.0);
            let world_pitch = pitch / self.chart.local_length(1.0);
            let mut prior = world_a;
            for point in samples(world_a, world_b, world_pitch) {
                let sides = forward_engagement(
                    |q| {
                        distance(q, prior) >= world_r - 0.0001
                            && !stock.point_clear(q, depth + 0.0001)
                    },
                    point,
                    world_heading,
                    &self.angles,
                    world_r,
                    world_pitch,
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
        Ok(peak)
    }

    pub(super) fn aim_advance(planner: &Planner<'_>) -> f64 {
        planner.radius * (1.0 - planner.level.max_engagement_rad.cos())
    }

    fn bank(planner: &Planner<'_>, base: Point, normal: Point, aim: f64) -> Option<Bank> {
        let r = planner.radius;
        let pitch = planner.material.pitch;
        let point = |offset| add(base, scale(normal, offset));
        let range = r + 3.0 * aim;
        let count = (range / pitch).ceil() as usize;
        let mut far_centre = None;
        let mut stock = None;
        let mut far_stock = 0.0;
        for i in 0..=count {
            let depth = i as f64 * pitch;
            let at = point(depth);
            if planner.field.legal(at, at) {
                far_centre = Some(depth);
            } else if far_centre.is_some_and(|far| depth > far + r) {
                break;
            }
            if planner.material.occupied(at) {
                stock.get_or_insert(depth);
                far_stock = depth;
            } else if stock.is_some() && depth - far_stock >= 2.0 * pitch {
                break;
            }
        }
        stock.map(|near| {
            let far = far_centre.map_or(far_stock, |centre| far_stock.min(centre + r));
            Bank {
                near: (near - pitch * 0.5).max(0.0),
                width: (far + pitch - near).max(pitch),
            }
        })
    }

    fn depth_ahead(planner: &Planner<'_>, cursor: Point, heading: Point, aim: f64) -> f64 {
        let ahead = (2.0 * planner.radius * aim - aim * aim).max(0.0).sqrt();
        let base = add(cursor, scale(heading, ahead));
        Self::bank(planner, base, right(heading), aim).map_or(2.0 * aim, |bank| bank.width)
    }

    fn construct(
        planner: &Planner<'_>,
        at: Point,
        tangent: Point,
        length: f64,
        aim: f64,
        constrain: &impl Fn(Point) -> Option<Point>,
    ) -> Option<Offer> {
        let radius = planner.radius;
        let predicted = add(at, scale(tangent, length));
        let station = add(predicted, scale(tangent, radius * aim.sin()));
        let normal = right(tangent);
        let bank = Self::bank(planner, station, normal, Self::aim_advance(planner))?;
        let contact = add(station, scale(normal, bank.near));
        let radial = sub(contact, at);
        let radial_length = distance(contact, at);
        let across = radius * aim.cos();
        if radial_length <= radius || !(0.0..=radius).contains(&across) {
            return None;
        }
        // C - P lies across the chord by R cos(aim) and forward by
        // the chord length plus R sin(aim). Solve for both at once.
        let heading = rotate(unit(radial), (across / radial_length).asin());
        let bounded = constrain(heading)?;
        if dot(bounded, heading) < 1.0 - EPS {
            return None;
        }
        let chord = (radial_length * radial_length - across * across).sqrt() - radius * aim.sin();
        if !(length * 0.5..=(radius / 4.0)).contains(&chord) {
            return None;
        }
        let point = add(at, scale(heading, chord));
        if !Self::legal(planner, at, point) {
            return None;
        }
        Some(Offer {
            point,
            heading,
            slide: false,
        })
    }

    fn fallback(
        &self,
        planner: &Planner<'_>,
        cursor: Cursor,
        origin: Point,
        prior: Point,
        length: f64,
        aim: f64,
        limit: f64,
        counts: &mut Counts,
    ) -> Result<Offer, Refusal> {
        let radius = planner.radius;
        let turn_bound = max_turn(length, radius).min(FALLBACK_BRACKET);
        let field_turn = signed_turn(origin, prior);
        let low = (-turn_bound).max(field_turn - FIELD_DEFLECTION);
        let high = turn_bound.min(field_turn + FIELD_DEFLECTION);
        if low > high {
            return Err(Refusal::Geometry);
        }
        let predict = (cursor.turns.iter().sum::<f64>() / 3.0).clamp(low, high);
        let mut over: Option<(f64, f64)> = None;
        let mut under: Option<(f64, f64)> = None;
        let mut last_point = None;
        let mut saw_removal = false;
        let mut nearest: Option<(Offer, f64)> = None;
        for index in 0..FALLBACK_TRIES {
            let angle = match index {
                0 => predict,
                1 if predict != low => low,
                1 | 2 if predict != high => high,
                _ => {
                    let (Some((a, ea)), Some((b, eb))) = (over, under) else {
                        break;
                    };
                    let span = b - a;
                    if span <= EPS {
                        break;
                    }
                    a + span * (ea / (ea - eb)).clamp(0.1, 0.9)
                }
            };
            let direction = rotate(origin, angle);
            let point = add(cursor.point, scale(direction, length));
            let (point, heading, slide) = if Self::legal(planner, cursor.point, point) {
                (point, direction, false)
            } else if let Some((point, heading)) =
                Self::slide(planner, cursor.point, point, origin, length)
            {
                (point, heading, true)
            } else {
                continue;
            };
            if last_point == Some(point) {
                continue;
            }
            last_point = Some(point);
            let actual = unit(sub(point, cursor.point));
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
            let error = load - aim;
            let removing = removes(&planner.material, cursor.point, point);
            saw_removal |= removing;
            if sides[1] == 0 && load <= limit && removing {
                let offer = Offer {
                    point,
                    heading,
                    slide,
                };
                if error.abs() <= AIM_ERROR_FRACTION * aim {
                    return Ok(offer);
                }
                if nearest.is_none_or(|(_, previous)| error.abs() < previous) {
                    nearest = Some((offer, error.abs()));
                }
            }
            if error > 0.0 {
                if over.is_none_or(|(old, _)| angle > old) {
                    over = Some((angle, error));
                }
            } else if under.is_none_or(|(old, _)| angle < old) {
                under = Some((angle, error));
            }
        }
        nearest.map(|(offer, _)| offer).ok_or(if saw_removal {
            Refusal::Target
        } else {
            Refusal::NoRemoval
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
        let mean_turn = (cursor.turns.iter().sum::<f64>() / 3.0).abs();
        let length = radius / 64.0 * mean_turn.recip().clamp(1.0, 8.0);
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
        let constrain = |heading| {
            let toward_field = turn(prior, heading, FIELD_DEFLECTION);
            let actual = turn(origin, toward_field, turn_bound);
            (dot(actual, prior) >= FIELD_DEFLECTION.cos() - EPS).then_some(actual)
        };
        let initial = constrain(prior).ok_or(Refusal::Geometry)?;
        counts.edge_attempts += 1;
        let constructed = Self::construct(
            planner,
            cursor.point,
            initial,
            length,
            aim.to_radians(),
            &constrain,
        )
        .filter(|offer| removes(&planner.material, cursor.point, offer.point));
        let offer = match constructed {
            Some(offer) => offer,
            None => self.fallback(planner, cursor, origin, prior, length, aim, limit, counts)?,
        };
        let offered_length = distance(cursor.point, offer.point);
        let finishing = finishing
            && planner.finish_mm + offered_length <= 0.01 * (planner.cut_mm + offered_length);
        counts.certificates += 1;
        let allowance = self.check(planner, cursor.point, offer.point, finishing)?;
        counts.constructed_chords += usize::from(constructed.is_some());
        counts.fallback_chords += usize::from(constructed.is_none());
        counts.halves += usize::from(target.half);
        counts.terminal_targets += usize::from(target.terminal);
        counts.terminal_slide_chords += usize::from(target.terminal && offer.slide);
        Ok(Step {
            cursor: Cursor {
                point: offer.point,
                heading: Some(offer.heading),
                advance,
                turns: [
                    cursor.turns[1],
                    cursor.turns[2],
                    signed_turn(origin, offer.heading),
                ],
            },
            slide: offer.slide,
            finishing: allowance,
            terminal_target: target.terminal,
            half_target: target.half,
        })
    }

    pub(super) fn clear_move(&self, planner: &Planner<'_>, from: Point, to: Point) -> bool {
        if !Self::legal(planner, from, to) {
            return false;
        }
        let r = planner.radius + LINK_MARGIN;
        if !planner.material.clear_capsule(from, to, r) {
            return false;
        }
        self.section.clear_capsule(from, to, self.section.radius)
            && self.committed.as_ref().is_none_or(|stock| {
                stock.clear_link(
                    self.chart.world(from),
                    self.chart.world(to),
                    self.depth(planner),
                )
            })
    }

    pub(super) fn clear_floor_chord(&self, planner: &Planner<'_>, a: Point, b: Point) -> bool {
        if self.clear_move(planner, a, b) {
            return true;
        }
        if !Self::legal(planner, a, b)
            || !planner.material.clear_capsule(a, b, planner.radius)
            || !self.section.clear_capsule(a, b, self.section.radius)
        {
            return false;
        }
        self.committed.as_ref().is_none_or(|stock| {
            let [a, b] = [a, b].map(|p| self.chart.world(p));
            let depth = self.depth(planner);
            stock.retraces_cut(a, b, depth) || stock.clear_fed_strip(a, b, depth)
        })
    }

    pub(super) fn price_bridge(
        &self,
        planner: &Planner<'_>,
        from: Point,
        points: &[Point],
        landing: Point,
    ) -> Result<BridgeReceipt, &'static str> {
        let depth = planner.level.depth;
        let local = |p, z| pose(p, z, MoveKind::Link);
        let contact = |p, z| {
            let point = local(p, z);
            // The fixed intrinsic model keeps unscheduled similarity twins
            // on the same route. Scheduled cuts use their actual post feeds.
            match &self.committed {
                Some(_) => self.chart.world_pose(point),
                None => point,
            }
        };
        let [cut, entry] = self.committed.as_ref().map_or([3000.0, 714.0], |stock| {
            [stock.model.cut_feed_mm_min, stock.model.entry_feed_mm_min]
        });
        let mut start = from;
        let mut length = 0.0;
        let mut fed_seconds = 0.0;
        for &end in points {
            length += distance(start, end);
            if length > BRIDGE_RADII * planner.radius {
                return Err("length cap");
            }
            if !Self::legal(planner, start, end) {
                return Err("domain clearance");
            }
            if !self.clear_floor_chord(planner, start, end) {
                return Err("stock clearance");
            }
            fed_seconds +=
                exact_stop_block_seconds(contact(start, depth), contact(end, depth), cut);
            start = end;
        }
        let [up, across] = [from, landing].map(|p| contact(p, planner.safe_z));
        let landed = contact(landing, depth);
        let lift_seconds = exact_stop_block_seconds(contact(from, depth), up, f64::INFINITY)
            + exact_stop_block_seconds(up, across, f64::INFINITY)
            + exact_stop_block_seconds(across, landed, entry)
            + exact_stop_block_seconds(landed, contact(start, depth), cut);
        if fed_seconds >= lift_seconds {
            return Err("lift faster");
        }
        Ok(BridgeReceipt {
            length_radius: length / planner.radius,
            fed_seconds,
            lift_seconds,
        })
    }

    /// Sparse occupancy samples for ranking an access offer. Execution
    /// independently checks the complete floor strip and axial arrival.
    pub(super) fn sampled_clear(&self, planner: &Planner<'_>, a: Point, b: Point) -> bool {
        let depth = self.depth(planner);
        let clear = |q| {
            !self.section.occupied(q)
                && self
                    .committed
                    .as_ref()
                    .is_none_or(|stock| stock.point_clear(self.chart.world(q), depth + 0.0001))
        };
        let r = self.section.radius;
        let diagonal = std::f64::consts::FRAC_1_SQRT_2;
        let probes = [
            [0.0, 0.0],
            [1.0, 0.0],
            [0.0, 1.0],
            [-1.0, 0.0],
            [0.0, -1.0],
            [diagonal, diagonal],
            [-diagonal, diagonal],
            [-diagonal, -diagonal],
            [diagonal, -diagonal],
        ];
        Self::legal(planner, a, b)
            && std::iter::once(a)
                .chain(samples(a, b, r / 2.0))
                .all(|p| probes.iter().all(|&probe| clear(add(p, scale(probe, r)))))
    }

    pub(super) fn sampled_access(
        &self,
        planner: &Planner<'_>,
        to: Point,
        outside: Option<Point>,
    ) -> Option<Access> {
        if let Some(from) = planner
            .path
            .last()
            .filter(|p| (p.z_chart_depth - planner.level.depth).abs() <= EPS)
        {
            if distance(from.xy(), to) <= EPS {
                return Some(Access::Current);
            }
            if self.sampled_clear(planner, from.xy(), to) {
                return Some(Access::Clear(to));
            }
        }
        outside
            .filter(|&air| self.sampled_clear(planner, air, to))
            .map(Access::Outside)
    }

    fn estimated_seconds(&self, a: PathPoint, b: PathPoint) -> f64 {
        if let Some(stock) = &self.committed {
            return crate::eval::posted_block_seconds(
                self.chart.world_pose(a),
                self.chart.world_pose(b),
                stock.model,
            );
        }
        let feed = match b.kind {
            MoveKind::Rapid | MoveKind::Retract => f64::INFINITY,
            MoveKind::Plunge => 714.0,
            _ => 3000.0,
        };
        exact_stop_block_seconds(a, b, feed)
    }

    pub(super) fn estimated_cut_seconds(
        &self,
        planner: &Planner<'_>,
        a: Point,
        b: Point,
        chord: f64,
    ) -> f64 {
        let n = (distance(a, b) / chord).ceil().max(1.0);
        let depth = planner.level.depth;
        n * self.estimated_seconds(
            pose(a, depth, MoveKind::Cut),
            pose(lerp(a, b, n.recip()), depth, MoveKind::Cut),
        )
    }

    pub(super) fn estimated_access_seconds(
        &self,
        planner: &Planner<'_>,
        access: &Access,
        to: Point,
    ) -> f64 {
        let Some(&from) = planner.path.last() else {
            return 0.0;
        };
        let depth = planner.level.depth;
        match *access {
            Access::Current => 0.0,
            Access::Clear(p) | Access::Bridge(p, _) => {
                self.estimated_seconds(from, pose(p, depth, MoveKind::Link))
            }
            Access::Outside(air) => {
                let transit = planner.safe_z.max(from.z_chart_depth);
                let up = pose(from.xy(), transit, MoveKind::Retract);
                let across = pose(air, transit, MoveKind::Rapid);
                let land = pose(air, depth, MoveKind::Plunge);
                self.estimated_seconds(from, up)
                    + self.estimated_seconds(up, across)
                    + self.estimated_seconds(across, land)
                    + self.estimated_seconds(land, pose(to, depth, MoveKind::Link))
            }
            Access::Retrace(index) => {
                let targets = self
                    .previous
                    .get(index..self.previous.len().saturating_sub(1))
                    .unwrap_or_default()
                    .iter()
                    .rev();
                let mut a = from;
                targets
                    .map(|&p| {
                        let b = pose(p, depth, MoveKind::Link);
                        let seconds = self.estimated_seconds(a, b);
                        a = b;
                        seconds
                    })
                    .sum()
            }
        }
    }

    pub(super) fn access(
        &self,
        planner: &Planner<'_>,
        to: Point,
        outside: Option<Point>,
    ) -> Option<Access> {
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
        self.outside_access(planner, to, outside?)
    }

    fn outside_access(&self, planner: &Planner<'_>, to: Point, air: Point) -> Option<Access> {
        let into_station = distance(air, to) <= EPS
            || (Self::legal(planner, air, to)
                && planner.material.clear_capsule(air, to, planner.radius)
                && self.section.clear_capsule(air, to, self.section.radius)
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

    pub(super) fn emit_access(&self, planner: &mut Planner<'_>, access: Access, to: Point) {
        let depth = planner.level.depth;
        match access {
            Access::Current => {}
            Access::Retrace(index) => {
                for &point in self.previous[index..self.previous.len() - 1].iter().rev() {
                    planner.emit(point, depth, MoveKind::Link);
                }
            }
            Access::Clear(point) | Access::Bridge(point, _) => {
                planner.emit(point, depth, MoveKind::Link);
            }
            Access::Outside(air) => {
                planner.travel_above(air, depth);
                if distance(air, to) > EPS {
                    planner.emit(to, depth, MoveKind::Link);
                }
            }
        }
    }

    pub(super) fn emit_cut(planner: &mut Planner<'_>, a: Point, b: Point, finishing: bool) {
        let radius = planner.radius;
        planner.material.stamp(a);
        for point in samples(a, b, planner.material.pitch) {
            planner.material.stamp(point);
        }
        planner.field.stamp(a, b, radius);
        planner.cut_chords.insert(a, b, planner.step);
        let length = distance(a, b);
        planner.cut_mm += length;
        if finishing {
            planner.finish_mm += length;
            planner.finish_stretches.push(Finish {
                from: a,
                to: b,
                length_mm: length,
            });
        }
        planner.emit(b, planner.level.depth, MoveKind::Cut);
    }

    pub(super) fn remember(&mut self, planner: &Planner<'_>, chain: &[Point]) {
        self.consumed = planner.path.len();
        self.previous.clear();
        self.previous.extend_from_slice(chain);
    }

    pub(super) fn exact_retrace(&self, planner: &mut Planner<'_>, chain: &[Point]) -> bool {
        let depth = self.depth(planner);
        let mut reversed = chain.windows(2).rev();
        for pair in &mut reversed {
            if self.clear_move(planner, pair[1], pair[1]) {
                return true;
            }
            if !self.clear_move(planner, pair[1], pair[0])
                && self.committed.as_ref().is_some_and(|stock| {
                    !stock.retraces_cut(self.chart.world(pair[1]), self.chart.world(pair[0]), depth)
                })
            {
                return false;
            }
            planner.emit(pair[0], planner.level.depth, MoveKind::Link);
        }
        planner
            .current()
            .is_some_and(|at| self.clear_move(planner, at, at))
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
        self.pass_near(planner, grid, component, &[], counts, MAX_STATIONS)
    }

    pub(super) fn pass_near(
        &mut self,
        planner: &mut Planner<'_>,
        grid: &Grid,
        component: &Component,
        leftovers: &[Point],
        counts: &mut Counts,
        station_limit: usize,
    ) -> Result<Vec<Point>, Refusal> {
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
        let distance_to_leftover = |point: Point| {
            leftovers
                .iter()
                .map(|&q| distance(point, q))
                .fold(f64::INFINITY, f64::min)
        };
        stations.sort_by(|(a, _, _), (b, _, _)| {
            distance_to_leftover(*a)
                .total_cmp(&distance_to_leftover(*b))
                .then_with(|| distance(incoming, *a).total_cmp(&distance(incoming, *b)))
                .then_with(|| distance(component.seed, *a).total_cmp(&distance(component.seed, *b)))
        });
        let mut access = Vec::new();
        for (active, clear, normal) in stations.into_iter().take(station_limit) {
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
                    if super::level_track::bridges_enabled()
                        && !leftovers.is_empty()
                        && let Some(from) = planner.path.last().filter(|pose| {
                            (pose.z_chart_depth - planner.level.depth).abs() <= EPS
                                && distance(pose.xy(), point) > EPS
                        })
                    {
                        match self.price_bridge(planner, from.xy(), &[point], landing) {
                            Ok(bridge) => return Some((point, Access::Bridge(point, bridge))),
                            Err(reason) => counts.leftover_bridges.refuse(reason),
                        }
                        return self
                            .outside_access(planner, point, landing)
                            .map(|route| (point, route));
                    }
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
            distance_to_leftover(a.1)
                .total_cmp(&distance_to_leftover(b.1))
                .then_with(|| a.0.total_cmp(&b.0))
                .then_with(|| {
                    distance(component.seed, a.1).total_cmp(&distance(component.seed, b.1))
                })
        });
        let mut first = None;
        for (_, start, access, heading) in access.into_iter().take(station_limit) {
            counts.stations += 1;
            let cursor = Cursor {
                point: start,
                heading: None,
                advance: aim,
                turns: [0.0; 3],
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
        if let Access::Bridge(_, receipt) = access {
            counts.leftover_bridges.take(receipt);
        }
        self.emit_access(planner, access, start);
        let first_chord = planner.path.len();
        let mut chain = vec![start];
        let mut step = first;
        let stop = loop {
            let a = *chain.last().unwrap_or(&start);
            let b = step.cursor.point;
            Self::emit_cut(planner, a, b, step.finishing);
            chain.push(b);
            counts.emitted_chords += 1;
            counts.slide_chords += usize::from(step.slide);
            counts.allowance_chords += usize::from(step.finishing);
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
        self.remember(planner, &chain);
        counts.passes += 1;
        counts.terminal_pass_ends += usize::from(step.terminal_target);
        counts.half_pass_ends += usize::from(step.half_target);
        *counts.pass_ends.entry(stop).or_default() += 1;
        Ok(chain)
    }
}

pub(super) fn removes(material: &Material, a: Point, b: Point) -> bool {
    let r = material.radius;
    let low = std::array::from_fn(|i| a[i].min(b[i]) - r);
    let high = std::array::from_fn(|i| a[i].max(b[i]) + r);
    let chord = sub(b, a);
    let length = distance(a, b);
    let intervals = (length / material.pitch).ceil().max(1.0);
    // Each accepted chord must consume a distinct residue cell in the
    // actual sampled sweep. The finite, subtract-only stock then bounds
    // the number of chords and passes without a separate pass budget.
    material.residue_in_box(low, high).any(|p| {
        if distance(a, p) <= r || segment_distance(p, a, b) > r {
            return false;
        }
        let t = (dot(sub(p, a), chord) / dot(chord, chord)).clamp(0.0, 1.0);
        let sample = (t * intervals).round() / intervals;
        distance(lerp(a, b, sample), p) <= r
    })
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
