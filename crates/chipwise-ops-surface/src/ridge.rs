//! Measured inter-pass ridges and the cusp auto-tune for ball-nose finishing.
//!
//! The planner's spacing rules predict the crest between passes. This module
//! measures what a planned path actually leaves: it sweeps the ball along the
//! cutting moves, walks transects across the passes on the part mesh, and
//! solves for each crest where the envelopes of two neighbouring passes meet.
//! [`tune`] then widens a conservative spacing parameter until the measured
//! worst ridge sits just under the nominal target. It never tightens: a plan
//! that already measures at or over the band is kept and reported.
//!
//! The probe is analytic. It resolves micrometre crests that the voxel
//! simulation cannot, at a cost of a few thousand transects per plan.

use std::collections::HashMap;

use chipwise_geom::{Bvh, Point3, Unit3, Vec3};
use chipwise_toolpath::{MoveKind, Span, Toolpath};
use rayon::prelude::*;

/// Fraction of the limit the tuner aims for. It leaves room for the spread
/// between plans with nearby targets.
const AIM: f64 = 0.95;
/// Lower edge of the accepted band, as a fraction of the limit.
const BAND_LOW: f64 = 0.90;
/// The tuning statistic ignores the worst 1% of crests once there are enough
/// of them to say so. Isolated crests are reported separately.
const WORST_QUANTILE: f64 = 0.99;
const MIN_CRESTS: usize = 16;
const BISECTIONS: usize = 16;

/// Probe sampling limits.
#[derive(Debug, Clone, Copy)]
pub struct RidgeOptions {
    /// Ball radius in mm.
    pub radius_mm: f64,
    /// Radial stock to leave in mm. Measured heights are reported above it.
    pub allowance_mm: f64,
    /// Ridge limit in mm. It sets the transect step and search window.
    pub limit_mm: f64,
    /// Upper bound on transects across the whole path.
    pub max_stations: usize,
}

impl RidgeOptions {
    /// Default sampling for a ball of `radius_mm` against `limit_mm`.
    pub fn new(radius_mm: f64, allowance_mm: f64, limit_mm: f64) -> Self {
        Self {
            radius_mm,
            allowance_mm,
            limit_mm,
            max_stations: 6_000,
        }
    }
}

/// Crest heights measured on one planned path.
#[derive(Debug, Clone, PartialEq)]
pub struct RidgeReport {
    /// Number of bracketed crests measured.
    pub crests: usize,
    /// Tuning statistic: the 99th percentile crest above the allowance, in mm.
    /// With fewer than 100 crests this is the maximum.
    pub worst_mm: f64,
    /// Largest crest above the allowance, in mm.
    pub max_mm: f64,
    /// Mean crest above the allowance, in mm.
    pub mean_mm: f64,
    /// Part-frame point of the largest crest.
    pub max_at: Point3,
    /// Transects started from cutting moves.
    pub stations: usize,
}

#[derive(Clone, Copy)]
struct Segment {
    start: Point3,
    end: Point3,
    direction: Vec3,
    length: f64,
    /// Cut arc length at the segment midpoint. Runs separated by non-cutting
    /// motion are spaced apart so they never read as the same pass.
    s: f64,
}

/// Swept ball envelopes of a toolpath's cutting moves.
pub struct RidgeProbe<'a> {
    bvh: &'a Bvh<'a>,
    options: RidgeOptions,
    segments: Vec<Segment>,
    cells: HashMap<[i32; 3], Vec<u32>>,
    cell: f64,
    window: f64,
    separation: f64,
    cut_length: f64,
}

impl<'a> RidgeProbe<'a> {
    /// Collect the cutting moves of `path` and index them against the part
    /// surface. Both are in the part frame. Returns `None` for invalid options
    /// or a path without cutting motion.
    pub fn new(surface: &'a Bvh<'a>, path: &Toolpath, options: RidgeOptions) -> Option<Self> {
        let RidgeOptions {
            radius_mm: radius,
            limit_mm: limit,
            ..
        } = options;
        if !(radius.is_finite() && radius > 0.0 && limit.is_finite() && limit > 0.0) {
            return None;
        }
        if !options.allowance_mm.is_finite() {
            return None;
        }
        let chord = (0.05 * limit).clamp(1e-4, 5e-3);
        let separation = 4.0 * radius;
        let mut segments = Vec::new();
        let mut s = 0.0;
        let mut previous: Option<Point3> = None;
        let mut push = |center: Point3, previous: &mut Option<Point3>, s: &mut f64| {
            if let Some(start) = *previous {
                let length = start.distance(center);
                if length > 1e-9 {
                    segments.push(Segment {
                        start,
                        end: center,
                        direction: (center - start) / length,
                        length,
                        s: *s + 0.5 * length,
                    });
                    *s += length;
                }
            }
            *previous = Some(center);
        };
        let gap = |previous: &mut Option<Point3>, s: &mut f64| {
            if previous.take().is_some() {
                *s += 2.0 * separation;
            }
        };
        for span in &path.spans {
            match span {
                Span::ConstantAxis { axis, moves } => {
                    let lift = radius * axis.get();
                    for motion in moves {
                        if motion.kind != MoveKind::Cut {
                            gap(&mut previous, &mut s);
                            continue;
                        }
                        let points = motion.curve.flatten(chord);
                        if points.is_empty() {
                            gap(&mut previous, &mut s);
                            continue;
                        }
                        if previous.is_none_or(|p| p.distance(points[0] + lift) > 1e-6) {
                            gap(&mut previous, &mut s);
                        }
                        for point in points {
                            push(point + lift, &mut previous, &mut s);
                        }
                    }
                }
                Span::Spline {
                    axis, curve, kind, ..
                } => {
                    if *kind != MoveKind::Cut {
                        gap(&mut previous, &mut s);
                        continue;
                    }
                    let Ok(line) = curve.linearize(chord) else {
                        gap(&mut previous, &mut s);
                        continue;
                    };
                    let lift = radius * axis.get();
                    if previous.is_none_or(|p| p.distance(line.points[0] + lift) > 1e-6) {
                        gap(&mut previous, &mut s);
                    }
                    for point in line.points {
                        push(point + lift, &mut previous, &mut s);
                    }
                }
                Span::Simultaneous { samples, .. } => {
                    for sample in samples {
                        // A sample's kind describes the segment arriving at it.
                        if sample.kind != MoveKind::Cut {
                            gap(&mut previous, &mut s);
                        }
                        push(
                            sample.tip + radius * sample.axis.get(),
                            &mut previous,
                            &mut s,
                        );
                    }
                }
                Span::Event(_) => {}
                Span::Cycle { .. } | Span::Reposition { .. } => gap(&mut previous, &mut s),
            }
        }
        if segments.is_empty() {
            return None;
        }
        let window = (20.0 * limit).clamp(0.1, radius);
        let cell = radius.max(0.25);
        let mut probe = Self {
            bvh: surface,
            options,
            segments,
            cells: HashMap::new(),
            cell,
            window,
            separation,
            cut_length: s,
        };
        let pad = Vec3::splat(radius + window);
        for (index, segment) in probe.segments.iter().enumerate() {
            let low = probe.key(segment.start.min(segment.end) - pad);
            let high = probe.key(segment.start.max(segment.end) + pad);
            for x in low[0]..=high[0] {
                for y in low[1]..=high[1] {
                    for z in low[2]..=high[2] {
                        probe.cells.entry([x, y, z]).or_default().push(index as u32);
                    }
                }
            }
        }
        Some(probe)
    }

    fn key(&self, p: Point3) -> [i32; 3] {
        let q = (p / self.cell).floor();
        [q.x as i32, q.y as i32, q.z as i32]
    }

    /// Distance along `normal` from `point` to the first swept ball, over the
    /// segments accepted by `keep`, with the owning segment.
    fn height(
        &self,
        point: Point3,
        normal: Vec3,
        keep: impl Fn(usize) -> bool,
    ) -> Option<(f64, usize)> {
        self.cells
            .get(&self.key(point))?
            .iter()
            .map(|&index| index as usize)
            .filter(|&index| keep(index))
            .filter_map(|index| {
                let h = self.segments[index].entry(point, normal, self.options.radius_mm)?;
                (h.abs() <= self.window).then_some((h, index))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    fn same_pass(&self, a: usize, b: usize) -> bool {
        let (a, b) = (&self.segments[a], &self.segments[b]);
        (a.s - b.s).abs() <= self.separation + 0.5 * (a.length + b.length)
    }

    /// Nearest mesh point within `reach` and its winding normal.
    fn surface(&self, point: Point3, reach: f64) -> Option<(Point3, Vec3)> {
        let hit = self.bvh.closest_point(point, reach)?;
        Some((hit.point, hit.normal.get()))
    }

    /// Measure crests along transects started from cutting moves.
    pub fn measure(&self) -> Option<RidgeReport> {
        let RidgeOptions {
            radius_mm: radius,
            allowance_mm: allowance,
            limit_mm: limit,
            max_stations,
        } = self.options;
        // Expected stepover on a plane at the limit sets the transect step.
        let h = limit.min(radius);
        let stepover = 2.0 * (2.0 * radius * h - h * h).sqrt();
        let step = (stepover / 6.0).max(1e-3);
        let max_steps = ((2.0 * radius / step).ceil() as usize).clamp(8, 160);
        let spacing = (self.cut_length / max_stations.max(1) as f64).max(step);

        let mut stations = Vec::new();
        // Distance travelled since the last station, starting half a spacing in.
        let mut carry = 0.5 * spacing;
        for (index, segment) in self.segments.iter().enumerate() {
            let mut at = spacing - carry;
            while at <= segment.length {
                stations.push((index, at / segment.length, stations.len() % 2 == 0));
                at += spacing;
            }
            carry = segment.length - (at - spacing);
        }

        let crests: Vec<(f64, Point3)> = stations
            .par_iter()
            .filter_map(|&(index, t, left)| self.transect(index, t, left, step, max_steps))
            .map(|(height, at)| (height - allowance, at))
            .collect();
        if crests.len() < MIN_CRESTS {
            return None;
        }
        let mut heights: Vec<f64> = crests.iter().map(|c| c.0).collect();
        heights.sort_by(f64::total_cmp);
        let (max_mm, max_at) = crests
            .iter()
            .copied()
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap();
        let worst_mm = if heights.len() >= 100 {
            heights[((heights.len() - 1) as f64 * WORST_QUANTILE).round() as usize]
        } else {
            max_mm
        };
        Some(RidgeReport {
            crests: heights.len(),
            worst_mm,
            max_mm,
            mean_mm: heights.iter().sum::<f64>() / heights.len() as f64,
            max_at,
            stations: stations.len(),
        })
    }

    /// Walk across the passes from a contact on `index` until another pass
    /// owns the surface, then solve for the crest between the two.
    fn transect(
        &self,
        index: usize,
        t: f64,
        left: bool,
        step: f64,
        max_steps: usize,
    ) -> Option<(f64, Point3)> {
        let radius = self.options.radius_mm;
        let segment = &self.segments[index];
        let center = segment.start + t * (segment.end - segment.start);
        let reach = radius + self.options.allowance_mm.max(0.0) + self.window;
        let (mut point, mut normal) = self.surface(center, reach)?;
        if normal.dot(center - point) < 0.0 {
            normal = -normal;
        }
        // The station must be in contact with its own pass.
        let (start_height, owner) = self.height(point, normal, |_| true)?;
        if !self.same_pass(owner, index)
            || (start_height - self.options.allowance_mm).abs() > 0.25 * self.window
        {
            return None;
        }
        let side = if left { 1.0 } else { -1.0 };
        let mut across = normal.cross(segment.direction) * side;
        for _ in 0..max_steps {
            let tangent = across - normal * across.dot(normal);
            let tangent = Unit3::new(tangent)?;
            across = tangent.get();
            let (next, mut next_normal) =
                self.surface(point + step * across, 2.0 * step + reach)?;
            if next_normal.dot(normal) < 0.0 {
                next_normal = -next_normal;
            }
            let (_, next_owner) = self.height(next, next_normal, |_| true)?;
            if !self.same_pass(next_owner, index) {
                return self.crest(
                    (point, normal),
                    (next, next_normal),
                    index,
                    next_owner,
                    step,
                    reach,
                );
            }
            point = next;
            normal = next_normal;
        }
        None
    }

    fn crest(
        &self,
        mut low: (Point3, Vec3),
        mut high: (Point3, Vec3),
        a: usize,
        b: usize,
        step: f64,
        reach: f64,
    ) -> Option<(f64, Point3)> {
        let height = |(point, normal): (Point3, Vec3), owner: usize| {
            self.height(point, normal, |index| self.same_pass(index, owner))
                .map_or(f64::INFINITY, |(h, _)| h)
        };
        let mut best = None;
        for _ in 0..BISECTIONS {
            let middle = low.0.lerp(high.0, 0.5);
            let (point, mut normal) = self.surface(middle, step + reach)?;
            if normal.dot(low.1) < 0.0 {
                normal = -normal;
            }
            let (ha, hb) = (height((point, normal), a), height((point, normal), b));
            best = Some((ha.min(hb), point));
            if ha <= hb {
                low = (point, normal);
            } else {
                high = (point, normal);
            }
        }
        best.filter(|(h, _)| h.is_finite())
    }
}

impl Segment {
    /// First intersection of the line `point + h * normal` with the capsule
    /// swept by the ball centre along this segment.
    fn entry(&self, point: Point3, normal: Vec3, radius: f64) -> Option<f64> {
        let quadratic = |offset: Vec3, ray: Vec3| {
            let a = ray.length_squared();
            let b = offset.dot(ray);
            let c = offset.length_squared() - radius * radius;
            let discriminant = b * b - a * c;
            (a > 1e-12 && discriminant >= 0.0).then(|| (-b - discriminant.sqrt()) / a)
        };
        let offset = point - self.start;
        let ray_along = normal.dot(self.direction);
        let offset_along = offset.dot(self.direction);
        let cylinder = quadratic(
            offset - offset_along * self.direction,
            normal - ray_along * self.direction,
        )
        .filter(|h| (0.0..=self.length).contains(&(offset_along + h * ray_along)));
        [
            quadratic(offset, normal),
            quadratic(point - self.end, normal),
            cylinder,
        ]
        .into_iter()
        .flatten()
        .min_by(f64::total_cmp)
    }
}

/// One plan in a tuning run.
#[derive(Debug, Clone, PartialEq)]
pub struct TuneAttempt {
    /// Spacing parameter the plan used.
    pub parameter: f64,
    /// Measured ridges, if enough crests were bracketed.
    pub ridge: Option<RidgeReport>,
}

/// How the tuner chose its result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuneOutcome {
    /// The measured worst ridge is within 90–100% of the limit.
    InBand,
    /// The attempt budget ran out. The widest plan at or under the limit was
    /// kept, or the first plan.
    Closest,
    /// The first plan already measures above the band. It is kept as planned.
    Over,
    /// Too few crests were bracketed to measure the first plan.
    Unmeasured,
}

/// The chosen plan and every attempt in order.
pub struct Tuned<T> {
    /// The chosen plan.
    pub plan: T,
    /// Index of the chosen attempt.
    pub chosen: usize,
    /// Each plan's parameter and measurement.
    pub attempts: Vec<TuneAttempt>,
    /// Why this plan was chosen.
    pub outcome: TuneOutcome,
}

/// Widen a spacing parameter so the measured worst ridge sits within 90–100%
/// of `limit_mm`.
///
/// Only a first plan measuring under 90% of the limit is replanned, and only
/// wider. The chosen plan's worst ridge never exceeds the limit or the first
/// plan's, whichever is larger.
///
/// The ridge is modelled as proportional to `parameter.powf(exponent)`: 1 for
/// a cusp target, 2 for a stepover. `plan` returns a plan and its measurement.
/// At most `max_plans` plans are made, so the cost is bounded independently
/// of wall time and the result is deterministic. A plan error ends the run
/// with the best plan so far, or the error on the first plan.
pub fn tune<T, E>(
    limit_mm: f64,
    initial: f64,
    exponent: f64,
    max_plans: usize,
    mut plan: impl FnMut(f64) -> Result<(T, Option<RidgeReport>), E>,
) -> Result<Tuned<T>, E> {
    let in_band = |r: &RidgeReport| (BAND_LOW * limit_mm..=limit_mm).contains(&r.worst_mm);
    let (first, ridge) = plan(initial)?;
    let mut plans = vec![first];
    let mut attempts = vec![TuneAttempt {
        parameter: initial,
        ridge,
    }];
    let outcome = loop {
        let last = attempts.last().unwrap();
        let Some(ridge) = &last.ridge else {
            break if attempts.len() == 1 {
                TuneOutcome::Unmeasured
            } else {
                TuneOutcome::Closest
            };
        };
        if in_band(ridge) {
            break TuneOutcome::InBand;
        }
        if attempts.len() == 1 && ridge.worst_mm > limit_mm {
            break TuneOutcome::Over;
        }
        if attempts.len() >= max_plans.max(1) || ridge.worst_mm <= 0.0 {
            break TuneOutcome::Closest;
        }
        let next = next_parameter(&attempts, limit_mm, exponent);
        // Every replan is wider than the first plan.
        if !next.is_finite() || next <= initial || attempts.iter().any(|a| a.parameter == next) {
            break TuneOutcome::Closest;
        }
        match plan(next) {
            Ok((path, ridge)) => {
                plans.push(path);
                attempts.push(TuneAttempt {
                    parameter: next,
                    ridge,
                });
            }
            Err(_) => break TuneOutcome::Closest,
        }
    };
    let chosen = choose(&attempts, limit_mm);
    let plan = plans.swap_remove(chosen);
    let outcome = if outcome == TuneOutcome::Closest
        && attempts[chosen].ridge.as_ref().is_some_and(in_band)
    {
        TuneOutcome::InBand
    } else {
        outcome
    };
    Ok(Tuned {
        plan,
        chosen,
        attempts,
        outcome,
    })
}

fn next_parameter(attempts: &[TuneAttempt], limit: f64, exponent: f64) -> f64 {
    let target = AIM * limit;
    let measured: Vec<(f64, f64)> = attempts
        .iter()
        .filter_map(|a| Some((a.parameter, a.ridge.as_ref()?.worst_mm)))
        .filter(|&(_, w)| w > 0.0)
        .collect();
    let &(x1, w1) = measured.last().unwrap();
    // Fit the local power law through the last two measurements when they
    // bracket a usable slope. Otherwise use the model exponent.
    let slope = match measured.len() {
        n if n >= 2 => {
            let (x0, w0) = measured[n - 2];
            let slope = (w1 / w0).ln() / (x1 / x0).ln();
            if slope.is_finite() && (0.25 * exponent..=4.0 * exponent).contains(&slope) {
                slope
            } else {
                exponent
            }
        }
        _ => exponent,
    };
    let ratio = (target / w1).powf(1.0 / slope);
    // Large jumps leave the model's range. Bound each step.
    x1 * ratio.clamp(0.33, 3.0_f64.powf(1.0 / exponent))
}

fn choose(attempts: &[TuneAttempt], limit: f64) -> usize {
    let worst = |i: usize| attempts[i].ridge.as_ref().map(|r| r.worst_mm);
    // Never exceed the limit or the first plan's own measurement.
    let cap = worst(0).map_or(limit, |first| first.max(limit));
    // Prefer the plan closest to the cap without exceeding it.
    (0..attempts.len())
        .filter(|&i| worst(i).is_some_and(|w| w <= cap))
        .max_by(|&a, &b| worst(a).unwrap().total_cmp(&worst(b).unwrap()))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
