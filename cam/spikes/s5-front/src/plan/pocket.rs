//! Bounded passes around a pocket's swept footprint and legal wall.

use crate::section::{ExceptionKind, PassFamily, PathException, Point, bounds};

const MAX_TIP_PASSES: usize = 4;

use super::{
    Block, Join, Notice, Planner, Shape, Stage, TipCheck, Trial, Work,
    contour::{self, Contour},
    geometry::{add, distance, dot, left, lerp, scale, sub, unit},
};

const FRONT_LAYERS: usize = 64;

pub(super) fn contains(ring: &[Point], p: Point) -> bool {
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .filter(|&(a, b)| {
            (a[1] > p[1]) != (b[1] > p[1])
                && p[0] < a[0] + (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1])
        })
        .count()
        % 2
        != 0
}

/// Put successive contours on a common seam ray before matching by
/// arc length. A fixed seam keeps the blend from walking around the wall.
pub(super) fn align_at_seam(points: &[Point], seed: Point, ray: Point) -> Option<Vec<Point>> {
    let (i, at) = ray_hit(points, seed, ray)?;
    let rest = (1..=points.len()).map(|j| points[(i + j) % points.len()]);
    Some(std::iter::once(at).chain(rest).collect())
}

pub(super) fn ray_hit(points: &[Point], seed: Point, ray: Point) -> Option<(usize, Point)> {
    let axis = left(ray);
    (0..points.len())
        .filter_map(|i| {
            let a = points[i];
            let b = points[(i + 1) % points.len()];
            let da = dot(sub(a, seed), axis);
            let db = dot(sub(b, seed), axis);
            (da <= 0.0 && db > 0.0)
                .then(|| (i, lerp(a, b, da / (da - db))))
                .filter(|&(_, at)| dot(sub(at, seed), ray) > 0.0)
        })
        .min_by(|a, b| distance(a.1, seed).total_cmp(&distance(b.1, seed)))
}

pub(super) struct ArcLength<'a> {
    points: &'a [Point],
    stations: Vec<f64>,
}

impl<'a> ArcLength<'a> {
    pub(super) fn new(points: &'a [Point]) -> Self {
        let mut stations = vec![0.0];
        for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
            stations.push(stations.last().unwrap() + distance(a, b));
        }
        Self { points, stations }
    }

    pub(super) fn at(&self, fraction: f64) -> Point {
        let t = fraction * self.stations.last().unwrap();
        let i = self.stations.partition_point(|&s| s < t).saturating_sub(1);
        let a = self.stations[i];
        let b = self.stations[i + 1];
        lerp(
            self.points[i],
            self.points[(i + 1) % self.points.len()],
            if b > a { (t - a) / (b - a) } else { 0.0 },
        )
    }
}

impl Planner<'_> {
    pub(super) fn pocket_domain(&self, at: Point) -> Option<usize> {
        self.level
            .section
            .centre_domain_polylines
            .iter()
            .enumerate()
            .filter(|(_, ring)| contains(ring, at))
            .filter_map(|(index, ring)| {
                let area: f64 = ring
                    .iter()
                    .zip(ring.iter().cycle().skip(1))
                    .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
                    .sum();
                (area > 0.0 && self.field.enclosed_at(ring[0])).then_some((index, area))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }

    pub(super) fn finish_entry_pocket(&mut self, index: usize) {
        let ring = &self.level.section.centre_domain_polylines[index];
        if let Some((lo, hi)) = bounds(std::slice::from_ref(ring)) {
            self.clear_pocket([lo, hi], ring);
            self.finish_pocket_tips(ring);
        }
    }

    pub(super) fn record_pocket_exception(
        &mut self,
        first_chord: usize,
        kinds: &[ExceptionKind],
        reason: &str,
    ) {
        self.path_exceptions
            .extend(kinds.iter().map(|&kind| PathException {
                kind,
                first_chord,
                last_chord: self.path.len() - 1,
                reason: reason.into(),
            }));
    }

    /// Grow the seed into the wall instead of waiting until a circular lap
    /// is blocked. The outer arcs follow successive insets of the legal
    /// wall while the part of the lap crossing the pocket still follows
    /// the growing entry orbit.
    pub(super) fn morph_pocket(&mut self, seed: Point, seed_radius: f64) -> bool {
        let Some(index) = self.pocket_domain(seed) else {
            return false;
        };
        let ring = &self.level.section.centre_domain_polylines[index];
        let Some((lo, hi)) = bounds(std::slice::from_ref(ring)) else {
            return false;
        };
        let far = ring
            .iter()
            .map(|&p| distance(seed, p))
            .fold(seed_radius, f64::max);
        let wall_start = (self.field.sample_clearance(seed) - seed_radius - self.field.pitch)
            .min(self.step * 2.5);
        let wall_end = self.field.pitch * 0.27;
        if wall_start <= 2.0 * wall_end || far - seed_radius < self.step {
            return false;
        }
        let extent = far + self.field.pitch - seed_radius;
        let nominal = 0.80 * self.step;
        let layers = (extent / nominal).ceil() as usize;
        let window = [lo.map(|p| p - self.step), hi.map(|p| p + self.step)];
        let Some(current) = self.current() else {
            return false;
        };
        let seam = unit(sub(current, seed));
        let mut previous = (0..64)
            .map(|i| {
                let angle = std::f64::consts::TAU * i as f64 / 64.0;
                add(
                    seed,
                    scale(
                        add(scale(seam, angle.cos()), scale(left(seam), angle.sin())),
                        seed_radius,
                    ),
                )
            })
            .collect::<Vec<_>>();
        let mut phase = 0.0;
        // If advancing takes more than one checked pass per nominal layer,
        // hand the remaining fronts to the bounded contour routine.
        let laps = layers.min(FRONT_LAYERS);
        let mut stop = None;
        for _ in 0..laps {
            if phase >= 1.0 - super::EPS {
                break;
            }
            let mut next = None;
            let mut rejected = None;
            for advance in [1.0, 0.72, 0.50, 0.32, 0.18, 0.09] {
                let t = (phase + advance / layers as f64).min(1.0);
                let reach = seed_radius + extent * t;
                let inset = wall_start + (wall_end - wall_start) * t;
                let transition = self.step * (1.0 - t).min(0.85);
                let traces = {
                    let _timer = self.profile.measure(Stage::Tracing);
                    self.profile.count(Work::ContourTraces);
                    contour::trace_window(&self.field, window, 0.0, |i| {
                        let circle = distance(self.field.index_point(i), seed) - reach;
                        let wall = inset - self.field.clearance[i];
                        let overlap = (transition - (circle - wall).abs()).max(0.0);
                        -(circle.max(wall)
                            + if transition > super::EPS {
                                overlap * overlap / (4.0 * transition)
                            } else {
                                0.0
                            })
                    })
                };
                let Some(mut contour) = traces
                    .into_iter()
                    .find(|trace| trace.closed && contains(&trace.points, seed))
                    .and_then(|trace| trace.resample(self.spacing * 0.60, super::MAX_VERTICES))
                else {
                    continue;
                };
                contour.smooth(8);
                let Some(points) = align_at_seam(&contour.points, seed, seam) else {
                    continue;
                };
                match self.pocket_lap(&previous, &points) {
                    Ok(trial) => {
                        next = Some((t, points, trial, rejected));
                        break;
                    }
                    Err(block) => rejected = Some(block),
                }
            }
            let Some((t, points, mut trial, reduced)) = next else {
                stop = Some(rejected.unwrap_or(Block {
                    at: previous[0],
                    reason: "no dominant closed wall blend remains at this seam",
                }));
                break;
            };
            self.fallbacks.push(Notice {
                kind: "pocket_spiral_wall_offset",
                location: trial.chain[0],
                reason: "continuous seed lap blended into a closer inset of the legal wall",
            });
            if let Some(block) = reduced {
                self.fallbacks.push(Notice {
                    kind: "pocket_spiral_reduced_stepover",
                    location: block.at,
                    reason: block.reason,
                });
            }
            trial.spiral = true;
            self.commit_as(trial, PassFamily::SpiralToOffset);
            previous = points;
            phase = t;
        }
        if phase > 0.0 && phase < 1.0 - super::EPS {
            let stop = stop.unwrap_or(Block {
                at: previous[0],
                reason: "deterministic budget of one blended lap per nominal layer",
            });
            self.fallbacks.push(Notice {
                kind: "pocket_spiral_limit",
                location: stop.at,
                reason: stop.reason,
            });
        }
        phase > 0.0
    }

    fn pocket_lap(&self, previous: &[Point], target: &[Point]) -> Result<Trial, Block> {
        let n = target.len().max(previous.len());
        let current = previous[0];
        let mut chain = vec![current];
        let previous = ArcLength::new(previous);
        let target = ArcLength::new(target);
        for i in 1..=n {
            let t = i as f64 / n as f64;
            let advance = (t / 0.4).min(1.0);
            let rise = advance * advance * (3.0 - 2.0 * advance);
            chain.push(lerp(previous.at(t), target.at(t), rise));
        }
        let trial = self.try_chain(chain, Join::Continue, false, Shape::Front)?;
        if let Some(block) = trial.blocked {
            return Err(block);
        }
        if trial.engaged < 0.65 * trial.length || trial.work < 0.035 * self.step * trial.length {
            return Err(Block {
                at: current,
                reason: "the next blended lap does not sustain right-side cutting",
            });
        }
        Ok(trial)
    }

    pub(super) fn clear_entry_fronts(&mut self) {
        for component in self.stock_region_order() {
            if self
                .field
                .remaining
                .iter()
                .zip(&self.labels)
                .enumerate()
                .any(|(i, (&stock, &label))| {
                    stock
                        && label == component
                        && self.field.near_open(self.field.index_point(i), self.radius)
                })
            {
                self.clear_component(component);
            }
        }
    }

    fn clear_pocket(&mut self, bounds: [Point; 2], ring: &[Point]) {
        let window = [
            bounds[0].map(|p| p - self.radius),
            bounds[1].map(|p| p + self.radius),
        ];
        for _ in 0..FRONT_LAYERS {
            let mut best = None;
            let mut failure = None;
            for fraction in [0.82, 0.55, 0.35, 0.2, 0.10] {
                let iso = self.radius - self.step * fraction;
                let traces = {
                    let _timer = self.profile.measure(Stage::Tracing);
                    self.profile.count(Work::ContourTraces);
                    contour::trace_window(&self.field, window, iso, |i| self.field.distance[i])
                };
                for trace in traces {
                    let Some(mut contour) =
                        trace.resample(self.spacing * 0.85, super::MAX_VERTICES)
                    else {
                        continue;
                    };
                    contour.smooth(3);
                    for portion in self.clip_pocket(contour, bounds) {
                        let wrapped = self.wrap_pocket(&portion, ring);
                        let mut result = self.pocket_trial(&wrapped);
                        if (wrapped.closed != portion.closed || wrapped.points != portion.points)
                            && result.as_ref().map_or(true, |t| t.blocked.is_some())
                            && let Ok(open) = self.pocket_trial(&portion)
                            && result.as_ref().map_or(true, |t| open.work > t.work)
                        {
                            result = Ok(open);
                        }
                        match result {
                            Ok(trial) => {
                                failure = trial.blocked.or(failure);
                                if trial.work > self.step
                                    && best
                                        .as_ref()
                                        .is_none_or(|old: &Trial| trial.work > old.work)
                                {
                                    best = Some(trial);
                                }
                            }
                            Err(block) => failure = Some(block),
                        }
                    }
                }
                if best
                    .as_ref()
                    .is_some_and(|t| t.blocked.is_none() || t.work > 6.0 * self.step)
                {
                    break;
                }
            }
            let Some(mut trial) = best else {
                self.stops.extend(failure);
                break;
            };
            trial.front = true;
            self.fallbacks.push(Notice {
                kind: "pocket_front",
                location: trial.chain[0],
                reason: "bounded material-distance contour",
            });
            self.commit_pocket(trial);
        }
    }

    fn clip_pocket(&self, c: Contour, [lo, hi]: [Point; 2]) -> Vec<Contour> {
        let n = c.points.len();
        let inside = |p: Point| (0..2).all(|i| p[i] >= lo[i] && p[i] <= hi[i]) && self.legal(p, p);
        let legal: Vec<_> = c.points.iter().map(|&p| inside(p)).collect();
        if legal.iter().all(|&p| p) {
            return vec![c];
        }
        let first = if c.closed {
            legal.iter().position(|&p| !p).unwrap()
        } else {
            0
        };
        let steps = n - usize::from(!c.closed);
        let mut output = Vec::new();
        let mut points = Vec::new();
        for i in 0..steps {
            let a = (first + i) % n;
            let b = (a + 1) % n;
            let end_at_wall = |mut good: Point, mut bad: Point| {
                for _ in 0..9 {
                    let mid = lerp(good, bad, 0.5);
                    if inside(mid) {
                        good = mid;
                    } else {
                        bad = mid;
                    }
                }
                lerp(
                    good,
                    if legal[a] { c.points[a] } else { c.points[b] },
                    0.008,
                )
            };
            match (legal[a], legal[b]) {
                (true, true) => {
                    if points.is_empty() {
                        points.push(c.points[a]);
                    }
                    points.push(c.points[b]);
                }
                (false, true) => {
                    points.push(end_at_wall(c.points[b], c.points[a]));
                    points.push(c.points[b]);
                }
                (true, false) => {
                    points.push(end_at_wall(c.points[a], c.points[b]));
                    if points.len() > 2 {
                        output.push(Contour {
                            points: std::mem::take(&mut points),
                            closed: false,
                        });
                    }
                    points.clear();
                }
                _ => {}
            }
        }
        if points.len() > 2 {
            output.push(Contour {
                points,
                closed: false,
            });
        }
        output
    }

    fn wrap_pocket(&self, contour: &Contour, ring: &[Point]) -> Contour {
        if contour.closed {
            return contour.clone();
        }
        let wall = |at: Point, heading: Point, forward| {
            let n = ring.len() - usize::from(ring.first() == ring.last());
            let Some((i, projected)) = (0..n)
                .filter_map(|i| {
                    let a = ring[i];
                    let b = ring[(i + 1) % n];
                    let d = sub(b, a);
                    (dot(d, d) > 1e-12).then(|| {
                        let point = lerp(a, b, (dot(sub(at, a), d) / dot(d, d)).clamp(0.0, 1.0));
                        (i, point)
                    })
                })
                .min_by(|(_, a), (_, b)| distance(at, *a).total_cmp(&distance(at, *b)))
            else {
                return Vec::new();
            };
            let mut points = Vec::new();
            let mut current = projected;
            let mut length = 0.0;
            for j in 0..n {
                let segment = if forward {
                    (i + j) % n
                } else {
                    (i + n - j) % n
                };
                let from = ring[segment];
                let to = ring[(segment + 1) % n];
                let target = if forward { to } else { from };
                let d = unit(sub(to, from));
                if j == 0 && dot(d, heading) < -0.45 {
                    break;
                }
                let span = distance(current, target);
                let amount = span.min(self.radius * 0.52 - length);
                let count = (amount / (self.spacing * 0.8)).ceil() as usize;
                for k in 1..=count {
                    let s = amount * k as f64 / count as f64;
                    let p = lerp(current, target, s / span);
                    let inset = (s + length).min(self.radius * 0.22);
                    points.push(add(p, scale(left(d), 0.016 + 0.30 * inset)));
                }
                length += amount;
                current = target;
                if length >= self.radius * 0.52 {
                    break;
                }
            }
            points
        };
        let c = &contour.points;
        let n = c.len();
        let mut points = wall(c[0], unit(sub(c[1], c[0])), false);
        points.reverse();
        points.extend(c);
        points.extend(wall(c[n - 1], unit(sub(c[n - 1], c[n - 2])), true));
        let mut contour = Contour {
            points,
            closed: false,
        };
        contour.smooth(2);
        contour
    }

    /// At a pinched end of a centre corridor, an ordinary offset is
    /// clipped before it reaches the tip. Approach the tip with short
    /// climb sweeps across the two adjoining wall flanks.
    fn finish_pocket_tips(&mut self, ring: &[Point]) {
        let n = ring.len() - usize::from(ring.first() == ring.last());
        let mut tips = Vec::new();
        for i in 0..n {
            let tip = ring[i];
            let before = self.point_on_flank(ring, n, i, self.spacing, false);
            let after = self.point_on_flank(ring, n, i, self.spacing, true);
            let entrance = unit(sub(tip, before));
            let exit = unit(sub(after, tip));
            let bend = dot(entrance, exit);
            if bend < -0.16 && dot(left(entrance), exit) > 0.0 {
                tips.push((tip, unit(sub(exit, entrance)), bend));
            }
        }
        tips.sort_by(|a, b| a.2.total_cmp(&b.2));
        let mut finished = Vec::new();
        for (tip, inward, _) in tips {
            if finished
                .iter()
                .all(|&other| distance(other, tip) > self.spacing * 2.0)
            {
                self.sweep_tip(tip, inward);
                finished.push(tip);
            }
        }
    }

    fn sweep_tip(&mut self, tip: Point, inward: Point) {
        let tip = add(tip, scale(inward, 0.012));
        let heading = scale(left(inward), -1.0);
        let distance_to_stock = |p| distance(p, tip);
        let mut blocked = None;
        let mut last_rejection = None;

        for _ in 0..MAX_TIP_PASSES {
            let rest: Vec<_> = self
                .material
                .residue_near(tip, self.radius)
                .filter(|&p| distance_to_stock(p) <= self.radius)
                .collect();
            if rest.len() < 6 {
                break;
            }
            let mut starts: Vec<_> = self
                .cut_chords
                .near(tip, 1.35 * self.radius, self.step)
                .filter_map(|[_, p]| {
                    let d = distance(p, tip);
                    (0.10..1.35 * self.radius).contains(&d).then_some((p, d))
                })
                .collect();
            starts.sort_by(|a, b| a.1.total_cmp(&b.1));

            let mut best: Option<(Trial, usize)> = None;
            let mut tested = Vec::new();
            for (start, _) in starts {
                if tested
                    .iter()
                    .any(|&p| distance(p, start) < self.spacing * 0.55)
                    || !self.material.clear_capsule(start, start, self.radius)
                {
                    continue;
                }
                tested.push(start);
                for side in [0.0, 0.36, 0.68, 1.0, -0.31, -0.62, 1.35] {
                    let direction = unit(sub(heading, scale(inward, side)));
                    for length in [0.56, 0.31, 0.15] {
                        let end = add(start, scale(direction, self.step * length));
                        if dot(sub(end, tip), inward) < 0.0 || !self.legal(start, end) {
                            continue;
                        }
                        let cut = rest
                            .iter()
                            .filter(|&&p| distance(end, p) <= self.radius)
                            .count();
                        if cut <= best.as_ref().map_or(46, |(_, cut)| *cut) {
                            continue;
                        }
                        self.profile.last_guard.set(None);
                        match self.try_chain(
                            vec![start, end],
                            Join::Lift(None),
                            false,
                            Shape::Front,
                        ) {
                            Ok(trial) if trial.blocked.is_none() => best = Some((trial, cut)),
                            Ok(trial) => blocked = trial.blocked.or(blocked),
                            Err(block) => blocked = Some(block),
                        }
                        last_rejection = self.profile.last_guard.get().or(last_rejection);
                    }
                }
                if tested.len() == 5 {
                    break;
                }
            }

            if best.is_none() {
                best = self.terminal_tip_runup(tip, inward, heading, &rest);
                last_rejection = self.profile.last_guard.get().or(last_rejection);
            }
            let Some((mut trial, _)) = best else {
                if let Some(block) = blocked {
                    self.stops.push(block);
                    self.fallbacks.push(Notice {
                        kind: "pocket_terminal_blocked",
                        location: block.at,
                        reason: block.reason,
                    });
                }
                break;
            };
            self.extend_tip_trial(&mut trial, tip, inward, heading);
            self.fallbacks.push(Notice {
                kind: "pocket_terminal_front",
                location: *trial.chain.last().unwrap(),
                reason: "advanced a checked climb sweep towards a pinched centre tip",
            });
            let first = self.path.len();
            let old_family = self.pass_family.replace(PassFamily::CornerPeel);
            self.commit_pocket(trial);
            self.pass_family = old_family;
            self.record_pocket_exception(
                first,
                &[ExceptionKind::Family, ExceptionKind::TinyMove, ExceptionKind::ShortFamilyPass],
                "A pinched centre tip has stock reachable from its swept flank only in a short verified advance.",
            );
        }
        let reachable_samples = self
            .material
            .residue_near(tip, self.radius)
            .filter(|&p| distance_to_stock(p) <= self.radius)
            .count();
        self.pocket_checks.push(TipCheck {
            tip,
            reachable_samples,
            last_rejection,
        });
    }

    fn terminal_tip_runup(
        &self,
        tip: Point,
        inward: Point,
        across: Point,
        rest: &[Point],
    ) -> Option<(Trial, usize)> {
        let mut goals = Vec::new();
        for inset in [0.12, 0.30, 0.55] {
            for lateral in [-0.55, -0.30, 0.0, 0.30, 0.55] {
                let goal = add(
                    add(tip, scale(inward, inset * self.radius)),
                    scale(across, lateral * self.radius),
                );
                if self.legal(goal, goal) {
                    let cells = rest
                        .iter()
                        .filter(|&&p| distance(p, goal) <= self.radius)
                        .count();
                    if cells > 46 {
                        goals.push((cells, goal));
                    }
                }
            }
        }
        goals.sort_by(|a, b| b.0.cmp(&a.0));
        for (cells, goal) in goals.into_iter().take(6) {
            let mut origins = Vec::new();
            for [a, start] in self.cut_chords.near(goal, self.radius, self.step) {
                let length = distance(start, goal);
                if !(2.0 * self.spacing..=self.radius).contains(&length) {
                    continue;
                }
                let heading = unit(sub(start, a));
                let advance = unit(sub(goal, start));
                let pitch = -dot(sub(goal, start), left(heading));
                if dot(heading, advance) >= 0.80
                    && dot(advance, across) >= 0.25
                    && (0.025..=self.step).contains(&pitch)
                {
                    origins.push((length + pitch, length, start, heading, advance));
                }
            }
            origins.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, length, start, heading, advance) in origins.into_iter().take(8) {
                if !self.material.clear_capsule(start, start, self.radius) {
                    continue;
                }
                let n = (length / (0.55 * self.spacing)).ceil() as usize;
                let chain = contour::tangent_runup(start, heading, goal, advance, n);
                if chain.windows(2).all(|w| {
                    self.legal(w[0], w[1]) && !self.cut_chords.crosses(w[0], w[1], self.step)
                }) && let Ok(trial) = self.wall_certificate(chain, Join::Lift(None), true)
                {
                    return Some((trial, cells));
                }
            }
        }
        None
    }

    fn extend_tip_trial(&self, trial: &mut Trial, tip: Point, inward: Point, across: Point) {
        let _timer = self.profile.measure(Stage::Checks);
        for _ in 0..18 {
            let tail = trial.chain.len() - 1;
            let at = trial.chain[tail];
            let heading = unit(sub(at, trial.chain[tail - 1]));
            let rest: Vec<_> = trial
                .material
                .residue_near(tip, self.radius)
                .filter(|&p| distance(p, tip) <= self.radius)
                .collect();
            let mut proposals = Vec::new();
            for side in [0.0, 0.35, 0.7, 1.0, -0.35, -0.7, 1.4] {
                let direction = unit(sub(across, scale(inward, side)));
                if dot(direction, heading) < 0.91 {
                    continue;
                }
                for fraction in [0.53, 0.29, 0.15] {
                    let end = add(at, scale(direction, self.step * fraction));
                    if dot(sub(end, tip), inward) < 0.0 || !self.legal(at, end) {
                        continue;
                    }
                    let cut = rest
                        .iter()
                        .filter(|&&p| distance(end, p) <= self.radius)
                        .count();
                    if cut >= 12 {
                        proposals.push((end, cut));
                    }
                }
            }
            proposals.sort_by(|a, b| b.1.cmp(&a.1));
            if !proposals
                .into_iter()
                .take(6)
                .any(|(end, _)| self.advance(trial, end, None, false).is_ok())
            {
                break;
            }
        }
    }

    fn point_on_flank(
        &self,
        ring: &[Point],
        n: usize,
        tip: usize,
        mut length: f64,
        forward: bool,
    ) -> Point {
        let mut at = ring[tip];
        for j in 1..n {
            let next = if forward {
                (tip + j) % n
            } else {
                (tip + n - j) % n
            };
            let b = ring[next];
            let span = distance(at, b);
            if span > length {
                return lerp(at, b, length / span);
            }
            length -= span;
            at = b;
        }
        at
    }

    fn commit_pocket(&mut self, mut trial: Trial) {
        self.extend_pocket_exit(&mut trial);
        if super::link::legacy_links() && !matches!(trial.join, Join::Continue) {
            let start = trial.chain[0];
            if let Some(mut route) = self.pocket_link(start, trial.chain.get(1).copied()) {
                route.pop();
                trial.join = Join::Down;
                trial.return_link = route;
            } else {
                trial.join = Join::Lift(None);
            }
        }
        self.commit(trial);
    }

    fn extend_pocket_exit(&self, trial: &mut Trial) {
        let _timer = self.profile.measure(Stage::Checks);
        let i = trial.chain.len() - 1;
        let end = trial.chain[i];
        let safe_radius = self.radius + super::LINK_MARGIN;
        if trial.material.clear_capsule(end, end, safe_radius) {
            return;
        }
        let heading = unit(sub(end, trial.chain[i - 1]));
        for (radius, angle) in [(0.8, 0.55), (0.6, 0.85), (1.2, 0.65)] {
            let route =
                super::motion::roll(end, heading, radius * self.radius, angle, self.spacing);
            let cutoff = route
                .iter()
                .position(|&p| trial.material.clear_capsule(p, p, safe_radius));
            let Some(cutoff) = cutoff else {
                continue;
            };
            let mut exit = trial.clone();
            if route[1..=cutoff]
                .iter()
                .all(|&p| self.advance(&mut exit, p, None, false).is_ok())
            {
                *trial = exit;
                return;
            }
        }
    }

    fn pocket_trial(&self, contour: &Contour) -> Result<Trial, Block> {
        let n = contour.points.len();
        let mut starts: Vec<_> = (0..if contour.closed { n } else { 1 })
            .map(|i| {
                let p = contour.points[i];
                let clearance = self.field.sample_clearance(p);
                let air = self.field.sample_distance(p);
                (i, clearance.min(self.radius) + 2.0 * air.min(self.radius))
            })
            .collect();
        starts.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        if !contour.closed {
            starts = [0, n / 9, n / 5, n / 3, n / 2]
                .into_iter()
                .filter(|&i| i + 2 < n)
                .map(|i| (i, 0.0))
                .collect();
            starts.dedup_by_key(|(i, _)| *i);
        }
        let mut used = Vec::new();
        let mut best: Option<Trial> = None;
        let mut stop = Block {
            at: contour.points[0],
            reason: "no cleared start on the front",
        };
        for (index, _) in starts {
            if contour.closed
                && used.iter().any(|&i: &usize| {
                    let d = i.abs_diff(index);
                    d.min(n - d) < (self.radius / self.spacing) as usize
                })
            {
                continue;
            }
            used.push(index);
            let source: Vec<_> = (0..if contour.closed { n + 1 } else { n - index })
                .map(|i| contour.points[(index + i) % n])
                .collect();
            for shift in [
                0.0,
                0.12 * self.radius,
                0.24 * self.radius,
                0.38 * self.radius,
            ] {
                let mut traveled = 0.0;
                let chain: Vec<_> = source
                    .iter()
                    .enumerate()
                    .map(|(i, &p)| {
                        let prev = source[i.saturating_sub(1)];
                        let next = source[(i + 1).min(source.len() - 1)];
                        traveled += distance(prev, p);
                        let t = (traveled / (0.90 * self.radius)).min(1.0);
                        let weight = 1.0 - t * t * (3.0 - 2.0 * t);
                        add(p, scale(left(unit(sub(next, prev))), shift * weight))
                    })
                    .collect();
                let start = chain[0];
                if !self.legal(start, start)
                    || !self.material.clear_capsule(start, start, self.radius)
                {
                    continue;
                }
                let join = Join::Lift(None);
                match self.try_chain(chain, join, false, Shape::Front) {
                    Ok(trial) if trial.blocked.is_none() => return Ok(trial),
                    Ok(trial) => {
                        stop = trial.blocked.unwrap();
                        if best.as_ref().is_none_or(|old| old.work < trial.work) {
                            best = Some(trial);
                        }
                    }
                    Err(block) => stop = block,
                }
            }
            // A fresh lap may have no inflated clearance at the old
            // frontier. Depart from an actual previously swept station,
            // with a tangent on the stock side of the old chord.
            let goal = source[0];
            let heading = unit(sub(source[1], goal));
            let mut runups: Vec<_> = self
                .cut_chords
                .near(goal, 0.82 * self.radius, self.step)
                .filter_map(|[a, b]| {
                    let d = distance(b, goal);
                    if !(0.3 * self.spacing..0.82 * self.radius).contains(&d) {
                        return None;
                    }
                    let along = unit(sub(goal, b));
                    let tangent = unit(sub(b, a));
                    (dot(along, heading) > 0.70 && dot(along, tangent) > 0.75).then_some((
                        b,
                        tangent,
                        d * (2.5 - dot(along, heading) - dot(along, tangent)),
                    ))
                })
                .collect();
            runups.sort_by(|a, b| a.2.total_cmp(&b.2));
            for (start, tangent, _) in runups.into_iter().take(4) {
                if !self.material.clear_capsule(start, start, self.radius) {
                    continue;
                }
                let chord = distance(start, goal);
                let h0 = add(start, scale(tangent, chord * 0.31));
                let h1 = add(goal, scale(heading, -chord * 0.31));
                let samples = (chord / self.spacing).ceil() as usize + 1;
                let mut chain = vec![start];
                for j in 1..samples {
                    let t = j as f64 / samples as f64;
                    chain.push(lerp(
                        lerp(lerp(start, h0, t), lerp(h0, h1, t), t),
                        lerp(lerp(h0, h1, t), lerp(h1, goal, t), t),
                        t,
                    ));
                }
                chain.extend(&source);
                match self.try_chain(chain, Join::Lift(None), false, Shape::Front) {
                    Ok(trial) if trial.blocked.is_none() => return Ok(trial),
                    Ok(trial) => {
                        stop = trial.blocked.unwrap();
                        if best.as_ref().is_none_or(|old| old.work < trial.work) {
                            best = Some(trial);
                        }
                    }
                    Err(block) => stop = block,
                }
            }
            if contour.closed && used.len() == 3 {
                break;
            }
        }
        best.ok_or(stop)
    }
}
