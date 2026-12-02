//! An uninterrupted wrap for rectangular blanks with an exterior wall.
//! Different faces can reach the wall at different turns of the spiral.
use std::f64::consts::{FRAC_PI_2, TAU};

use crate::section::{EdgeKind, Point, bounds, segments};

use super::{
    Block, EPS, Join, LINK_MARGIN, MAX_PASSES, MAX_VERTICES, Planner, Shape, Stage, Trial,
    contour::{Contour, signed_curvature},
    geometry::{add, distance, intersection, left, lerp, scale, sub, unit},
    motion::roll,
};

#[derive(Clone, Copy)]
struct Envelope {
    left: f64,
    right: f64,
    bottom: f64,
    top: f64,
}

impl Envelope {
    fn new(lo: Point, hi: Point, pad: f64) -> Self {
        Self {
            left: lo[0] - pad,
            right: hi[0] + pad,
            bottom: lo[1] - pad,
            top: hi[1] + pad,
        }
    }

    fn towards(self, end: Self, step: f64) -> Self {
        Self {
            left: (self.left + step).min(end.left),
            right: (self.right - step).max(end.right),
            bottom: (self.bottom + step).min(end.bottom),
            top: (self.top - step).max(end.top),
        }
    }

    fn corners(self, r: f64) -> [Point; 4] {
        [
            [self.right - r, self.top - r],
            [self.right - r, self.bottom + r],
            [self.left + r, self.bottom + r],
            [self.left + r, self.top - r],
        ]
    }

    fn contains(self, p: Point, r: f64) -> bool {
        let x = p[0].clamp(self.left + r, self.right - r);
        let y = p[1].clamp(self.bottom + r, self.top - r);
        distance(p, [x, y]) <= r
    }

    fn remaining(self, end: Self) -> f64 {
        (end.left - self.left)
            .max(self.right - end.right)
            .max(end.bottom - self.bottom)
            .max(self.top - end.top)
    }
}

impl Planner<'_> {
    pub(super) fn clear_ring(&mut self) -> bool {
        let Some((mut outer, wall, radius, seam)) = self.exterior_envelopes() else {
            return false;
        };
        let start = [seam, outer.top];
        let Some(mut join) = self.join(start) else {
            return false;
        };
        let mut revolutions = 0;
        let mut blocked = None;
        for _ in 0..MAX_PASSES {
            if outer.remaining(wall) <= EPS {
                break;
            }
            let mut take = None;
            for fraction in [1.0, 0.72, 0.48, 0.25, 0.12] {
                let inner = outer.towards(wall, self.step * fraction);
                let timer = self.profile.measure(Stage::Tracing);
                let Some(points) = revolution(outer, inner, radius, seam, self.spacing) else {
                    break;
                };
                drop(timer);
                match self.try_chain(points, join, false, Shape::Spiral) {
                    Ok(trial) if trial.blocked.is_none() => {
                        take = Some((trial, inner));
                        break;
                    }
                    Ok(trial) => blocked = trial.blocked,
                    Err(reason) => blocked = Some(reason),
                }
            }
            let Some((mut trial, inner)) = take else {
                break;
            };
            trial.spiral = true;
            self.commit(trial);
            outer = inner;
            join = Join::Continue;
            revolutions += 1;
        }
        if revolutions == 0 {
            return false;
        }
        if outer.remaining(wall) > EPS {
            self.report_ring_stop(blocked);
        } else {
            if let Some(smoothing) = self.finish_exterior(seam, outer, radius) {
                self.finish_notch(seam, smoothing);
            }
        }
        true
    }

    fn exterior_envelopes(&self) -> Option<(Envelope, Envelope, f64, f64)> {
        if !self.path.is_empty() {
            return None;
        }
        let section = &self.level.section;
        let [blank] = section.stock_polylines.as_slice() else {
            return None;
        };
        let [wall] = section.wall_offset_polylines.as_slice() else {
            return None;
        };
        let (lo, hi) = bounds(&section.stock_polylines)?;
        let rectangular = blank
            .iter()
            .all(|p| (0..2).all(|i| (p[i] - lo[i]).abs() < EPS || (p[i] - hi[i]).abs() < EPS));
        let all_sides_open = segments(&section.stock_polylines).all(|(a, b)| {
            section.edges.iter().any(|edge| {
                if !matches!(edge.kind, EdgeKind::Open) {
                    return false;
                }
                let from = *edge.points.first().unwrap();
                let to = *edge.points.last().unwrap();
                const SECTION_TOLERANCE: f64 = 0.01;
                (distance(a, from) <= SECTION_TOLERANCE && distance(b, to) <= SECTION_TOLERANCE)
                    || (distance(a, to) <= SECTION_TOLERANCE
                        && distance(b, from) <= SECTION_TOLERANCE)
            })
        });
        if !rectangular || !all_sides_open {
            return None;
        }
        let (wall_lo, wall_hi) = bounds(&section.wall_offset_polylines)?;
        let radius = self.radius * 1.025;
        let inner = Envelope::new(wall_lo, wall_hi, self.field.pitch * 0.14);
        if inner.right - inner.left <= 2.0 * radius
            || inner.top - inner.bottom <= 2.0 * radius
            || !wall.iter().all(|&p| inner.contains(p, radius))
        {
            return None;
        }
        let (stock_lo, stock_hi) = bounds(&section.removable_polylines)?;
        let stock = Envelope::new(
            stock_lo,
            stock_hi,
            radius + LINK_MARGIN + self.field.pitch * 0.5,
        );
        let outer = Envelope {
            left: stock.left.min(inner.left),
            right: stock.right.max(inner.right),
            bottom: stock.bottom.min(inner.bottom),
            top: stock.top.max(inner.top),
        };
        Some((outer, inner, radius, (wall_lo[0] + wall_hi[0]) * 0.5))
    }

    fn finish_exterior(&mut self, seam: f64, envelope: Envelope, radius: f64) -> Option<usize> {
        let mut routes = [0, 2, 4, 6].into_iter().filter_map(|smoothing| {
            self.wall_route(seam, smoothing, true)
                .map(|route| (smoothing, route))
        });
        let (mut smoothing, mut contour) = routes.next()?;
        let current = self.current().unwrap();
        for (smooth, candidate) in std::iter::once((smoothing, contour.clone())).chain(routes) {
            let mut direct = candidate.points.clone();
            let shift = sub(current, direct[0]);
            let steps = (self.radius * 2.0 / (self.spacing * 0.5)).ceil() as usize;
            if direct.len() <= steps {
                continue;
            }
            direct.extend_from_within(..=steps);
            for (i, point) in direct.iter_mut().take(steps).enumerate() {
                let t = i as f64 / steps as f64;
                *point = add(*point, scale(shift, 1.0 - t * t * (3.0 - 2.0 * t)));
            }
            if let Ok(trial) = self.try_chain(direct, Join::Continue, false, Shape::Spiral)
                && trial.blocked.is_none()
            {
                self.commit(trial);
                return Some(smooth);
            }
            contour = candidate;
            smoothing = smooth;
        }

        let interior = [seam, (envelope.top + envelope.bottom) * 0.5];
        let outer: Vec<_> = contour
            .points
            .iter()
            .map(|&wall| {
                let direction = unit(sub(wall, interior));
                let mut low = 0.0;
                let mut high = self.radius * 3.0;
                for _ in 0..24 {
                    let distance = (low + high) * 0.5;
                    if envelope.contains(add(wall, scale(direction, distance)), radius) {
                        low = distance;
                    } else {
                        high = distance;
                    }
                }
                add(wall, scale(direction, low))
            })
            .collect();
        let mut from = 0.0_f64;
        let mut last_failure = None;
        while from < 1.0 {
            let mut take = None;
            for fraction in [1.0, 0.5, 0.25, 0.125] {
                let to = (from + fraction).min(1.0);
                let mut points = wall_transition(&contour, &outer, from, to);
                points[0] = self.current().unwrap();
                match self.try_chain(points, Join::Continue, false, Shape::Spiral) {
                    Ok(trial) if trial.blocked.is_none() => {
                        take = Some((trial, to));
                        break;
                    }
                    Ok(trial) => last_failure = trial.blocked,
                    Err(block) => last_failure = Some(block),
                }
            }
            let Some((mut trial, to)) = take else {
                self.report_wall_stop(last_failure);
                return None;
            };
            trial.spiral = true;
            self.commit(trial);
            from = to;
        }
        let mut points = contour.points;
        points.push(points[0]);
        match self.try_chain(points, Join::Continue, false, Shape::Spiral) {
            Ok(trial) if trial.blocked.is_none() => {
                self.commit(trial);
                Some(smoothing)
            }
            Ok(trial) => {
                self.report_wall_stop(trial.blocked);
                None
            }
            Err(block) => {
                self.report_wall_stop(Some(block));
                None
            }
        }
    }

    fn report_wall_stop(&mut self, failure: Option<Block>) {
        if let Some(block) = failure {
            self.stops.push(block);
            self.fallbacks.push(super::Notice {
                kind: "wall_pass_blocked",
                location: block.at,
                reason: block.reason,
            });
        }
    }

    fn finish_notch(&mut self, seam: f64, smoothing: usize) {
        // Finish the local branch as part of the wrap if it can be reached
        // continuously. A second approach stays at the same wall and uses
        // the already cleared strip to offer a smaller remaining bite.
        for local in [false, true, true] {
            let mut best = None;
            let at = self.current().unwrap();
            let extra = usize::from(local && smoothing != 0);
            for smoothing in [smoothing, 0].into_iter().take(1 + extra) {
                let Some(route) = self.wall_route(seam, smoothing, false) else {
                    return;
                };
                let Some(corner) = route
                    .points
                    .windows(3)
                    .position(|p| signed_curvature(p[0], p[1], p[2]) > 2.0 / self.radius)
                    .map(|i| i + 1)
                else {
                    continue;
                };
                let mut points = route.points;
                let tip = points[corner];
                points.truncate(corner + 1);
                let join = if local {
                    let lead_steps = (3.0 * self.radius / (0.5 * self.spacing)).ceil() as usize;
                    let start = corner
                        .saturating_sub(lead_steps + (self.radius / self.spacing).ceil() as usize);
                    points.drain(..start);
                    if points.len() <= lead_steps {
                        continue;
                    }
                    let outward = left(unit(sub(points[1], points[0])));
                    let margin = self.radius * 0.45;
                    for (i, point) in points.iter_mut().take(lead_steps).enumerate() {
                        let t = i as f64 / lead_steps as f64;
                        *point = add(
                            *point,
                            scale(outward, margin * (1.0 - t * t * (3.0 - 2.0 * t))),
                        );
                    }
                    if !self
                        .field
                        .stock_clear(points[0], points[0], self.radius + LINK_MARGIN)
                    {
                        continue;
                    }
                    let Some(Join::Lift(air)) = self.join(points[0]) else {
                        continue;
                    };
                    Join::Lift(air)
                } else {
                    let Some((start, _)) = points
                        .iter()
                        .enumerate()
                        .min_by(|(_, a), (_, b)| distance(**a, at).total_cmp(&distance(**b, at)))
                    else {
                        return;
                    };
                    if start >= corner || distance(points[start], at) > self.spacing {
                        continue;
                    }
                    points.drain(..start);
                    points[0] = at;
                    Join::Continue
                };
                let Ok(base) = self.try_chain(points, join, false, Shape::Spiral) else {
                    continue;
                };
                let trial = self.finish_notch_arc(base);
                if trial.work <= self.field.pitch.powi(2) {
                    continue;
                }
                let cut = self
                    .material
                    .residue_near(tip, 1.5 * self.radius)
                    .filter(|&p| {
                        distance(p, tip) <= 1.5 * self.radius
                            && self.field.can_reach(p, self.radius)
                            && !trial.material.occupied(p)
                    })
                    .count();
                if cut > 1 && best.as_ref().is_none_or(|(_, old)| cut > *old) {
                    best = Some((trial, cut));
                }
            }
            if let Some((trial, _)) = best {
                if let Some(block) = trial.blocked {
                    self.stops.push(block);
                }
                self.commit(trial);
            } else if local {
                break;
            }
        }
    }

    fn finish_notch_arc(&self, base: Trial) -> Trial {
        let Some(block) = base.blocked else {
            return base;
        };
        if block.reason != "engagement above normal ceiling" {
            return base;
        }
        let prefix = base.chain.len().saturating_sub(12);
        if prefix < 2 {
            return base;
        }
        let Ok(mut lead_up) = self.try_chain(
            base.chain[..prefix].to_vec(),
            base.join,
            false,
            Shape::Spiral,
        ) else {
            return base;
        };
        if lead_up.blocked.is_some() {
            return base;
        }
        let _checks = self.profile.measure(Stage::Checks);
        let residue: Vec<_> = self
            .material
            .residue_near(block.at, 1.5 * self.radius)
            .filter(|&p| {
                distance(p, block.at) <= self.radius * 1.5 && self.field.can_reach(p, self.radius)
            })
            .collect();
        let swept = |trial: &Trial| {
            residue
                .iter()
                .filter(|&&p| !trial.material.occupied(p))
                .count()
        };
        let mut best = base.clone();
        let mut best_count = swept(&best);
        for &point in &base.chain[prefix..] {
            if self.advance(&mut lead_up, point, None, false).is_err() {
                break;
            }
            let n = lead_up.chain.len();
            let current = lead_up.chain[n - 1];
            let d = unit(sub(current, lead_up.chain[n - 2]));
            for fraction in [
                0.51, 0.56, 0.62, 0.69, 0.77, 0.86, 0.96, 1.04, 1.19, 1.37, 1.61, 1.9,
            ] {
                let points = roll(current, d, self.radius * fraction, 1.5, self.spacing * 0.5);
                let sweep = |finishing: bool| {
                    let mut trial = lead_up.clone();
                    for &to in &points[1..] {
                        if let Err(reason) = self.advance(&mut trial, to, None, finishing) {
                            trial.blocked = Some(Block { at: to, reason });
                            break;
                        }
                    }
                    trial
                };
                let normal = sweep(false);
                let count = swept(&normal);
                if count > best_count {
                    best_count = count;
                    best = normal.clone();
                }
                if normal
                    .blocked
                    .is_some_and(|block| block.reason == "engagement above normal ceiling")
                {
                    let finishing = sweep(true);
                    let count = swept(&finishing);
                    if count > best_count
                        && count == residue.len()
                        && finishing.blocked.is_none()
                        && self.finish_budget(&finishing)
                    {
                        return finishing;
                    }
                }
            }
        }
        best
    }

    fn wall_route(&self, seam: f64, smoothing: usize, round_notch: bool) -> Option<Contour> {
        let _timer = self.profile.measure(Stage::Tracing);
        let wall = self
            .level
            .section
            .centre_domain_polylines
            .iter()
            .find(|ring| {
                crate::section::segments(std::slice::from_ref(ring))
                    .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
                    .sum::<f64>()
                    < 0.0
            })?;
        let mut points = wall.clone();
        if points.first() == points.last() {
            points.pop();
        }
        let n = points.len();
        let (phase, top) = (0..n)
            .filter_map(|i| {
                let a = points[i];
                let b = points[(i + 1) % n];
                (a[0] <= seam && b[0] > seam)
                    .then(|| (i, lerp(a, b, (seam - a[0]) / (b[0] - a[0]))))
            })
            .max_by(|a, b| a.1[1].total_cmp(&b.1[1]))?;
        points.rotate_left((phase + 1) % n);
        if distance(points[n - 1], top) <= EPS {
            points.pop();
        }
        points.insert(0, top);
        let mut contour = Contour {
            points,
            closed: true,
        }
        .resample(self.spacing * 0.5, MAX_VERTICES)?;
        let raw = contour.points.clone();
        contour.smooth(smoothing);
        let n = raw.len();
        for (i, point) in contour.points.iter_mut().enumerate() {
            let tangent = unit(sub(raw[(i + 1) % n], raw[(i + n - 1) % n]));
            *point = add(
                raw[i],
                scale(left(tangent), 0.012 + distance(*point, raw[i]) * 1.1),
            );
        }
        contour.smooth(smoothing);
        if round_notch {
            round_wall_notches(&mut contour.points, self.radius * 0.53, self.spacing * 0.5);
        }
        Some(contour)
    }

    fn report_ring_stop(&mut self, blocked: Option<Block>) {
        if let Some(block) = blocked {
            self.stops.push(block);
            self.fallbacks.push(super::Notice {
                kind: "spiral_stopped",
                location: block.at,
                reason: block.reason,
            });
        }
    }
}

/// Offset both flanks into free space by the fillet radius. Their intersection
/// is the centre of a circle tangent to both flanks of a reentrant wall join.
fn round_wall_notches(points: &mut Vec<Point>, radius: f64, spacing: f64) {
    let scale_limit = (radius * 3.0 / spacing).ceil() as usize;
    let mut i = 2;
    while i + 2 < points.len() {
        let curvature = signed_curvature(points[i - 1], points[i], points[i + 1]);
        if curvature <= radius.recip() {
            i += 1;
            continue;
        }
        let lo = i.saturating_sub(scale_limit).max(1);
        let hi = (i + scale_limit).min(points.len() - 2);
        let offset = |j: usize| {
            let tangent = unit(sub(points[j + 1], points[j - 1]));
            add(points[j], scale(left(tangent), radius))
        };
        let mut best = None;
        for a in lo..i - 1 {
            for b in i + 1..hi {
                if let Some((t, u)) =
                    intersection(offset(a), offset(a + 1), offset(b), offset(b + 1))
                {
                    let score = b - a;
                    if best.is_none_or(|(before, after, _, _)| score < after - before) {
                        best = Some((a, b, t, u));
                    }
                }
            }
        }
        let Some((a, b, t, u)) = best else {
            i += 1;
            continue;
        };
        let center = lerp(offset(a), offset(a + 1), t);
        let angle = |p: Point| (p[1] - center[1]).atan2(p[0] - center[0]);
        let start = angle(lerp(points[a], points[a + 1], t));
        let end = angle(lerp(points[b], points[b + 1], u));
        let sweep = (end - start).rem_euclid(TAU);
        if sweep >= std::f64::consts::PI {
            i += 1;
            continue;
        }
        let count = (radius * sweep / spacing).ceil() as usize;
        if count == 0 {
            i += 1;
            continue;
        }
        points.splice(
            a + 1..=b,
            (0..=count).map(|j| {
                let theta = start + sweep * j as f64 / count as f64;
                add(center, scale([theta.cos(), theta.sin()], radius))
            }),
        );
        i = a + count + 2;
    }
}

fn wall_transition(contour: &Contour, outer: &[Point], from: f64, to: f64) -> Vec<Point> {
    let n = contour.points.len();
    (0..=n)
        .map(|i| {
            let t = i as f64 / n as f64;
            let blend = from + (to - from) * t * t * (3.0 - 2.0 * t);
            lerp(outer[i % n], contour.points[i % n], blend)
        })
        .collect()
}

/// Corresponding straight and circular segments are parameterized together.
/// Easing the blend at the seam keeps both endpoint tangents on the top face.
fn revolution(
    outer: Envelope,
    inner: Envelope,
    radius: f64,
    seam: f64,
    spacing: f64,
) -> Option<Vec<Point>> {
    let segments = |bounds: Envelope| {
        let corners = bounds.corners(radius);
        let seam = [seam, bounds.top];
        let mut segments = vec![Segment::Line(seam, add(corners[0], [0.0, radius]))];
        for (i, &center) in corners.iter().enumerate() {
            let angle = (1.0 - i as f64) * FRAC_PI_2;
            let arc = Segment::Arc(center, radius, angle);
            segments.push(arc);
            // The next arc starts at the same orientation as this arc ends.
            let end = if i == 3 {
                seam
            } else {
                let next_angle = angle - FRAC_PI_2;
                add(
                    corners[i + 1],
                    scale([next_angle.cos(), next_angle.sin()], radius),
                )
            };
            segments.push(Segment::Line(arc.point(1.0), end));
        }
        segments
    };
    let outer = segments(outer);
    let inner = segments(inner);
    let lengths: Vec<_> = outer.iter().map(|s| s.length()).collect();
    let total = lengths.iter().sum::<f64>();
    let mut travel = 0.0;
    let mut points = vec![outer[0].point(0.0)];
    for ((outer, inner), length) in outer.into_iter().zip(inner).zip(lengths) {
        let samples = (length / spacing).ceil() as usize;
        if points.len() + samples > MAX_VERTICES {
            return None;
        }
        for i in 1..=samples {
            let t = i as f64 / samples as f64;
            let f = (travel + t * length) / total;
            let blend = f * f * (3.0 - 2.0 * f);
            points.push(lerp(outer.point(t), inner.point(t), blend));
        }
        travel += length;
    }
    Some(points)
}

#[derive(Clone, Copy)]
enum Segment {
    Line(Point, Point),
    Arc(Point, f64, f64),
}

impl Segment {
    fn point(self, t: f64) -> Point {
        match self {
            Self::Line(from, to) => lerp(from, to, t),
            Self::Arc(center, radius, start) => {
                let angle = start - t * FRAC_PI_2;
                add(center, scale([angle.cos(), angle.sin()], radius))
            }
        }
    }

    fn length(self) -> f64 {
        match self {
            Self::Line(from, to) => distance(from, to),
            Self::Arc(_, radius, _) => radius * FRAC_PI_2,
        }
    }
}
