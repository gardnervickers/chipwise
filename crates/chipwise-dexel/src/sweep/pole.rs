//! PAUSED WORK, NOT COMPILED: this file is not a module of the crate yet and
//! has never been built or run. It is the first draft of option C of
//! docs/research/2026-12-09-rotary-turning-sweeps.md, kept so the work can
//! be picked up. Known gaps are listed in that note's last section.
//!
//! Ray intersection with a cylindrical tool layer that turns while its
//! distance from the line it turns about changes: a tool that follows a
//! surface as the rotary turns.
//!
//! In the plane square to the line, the rigid motion between the two poses
//! is a rotation about a pole. The pole lies off the tool's axis by the
//! rate at which the tool's reach changes with its angle. Seen from the
//! pole in the frame of the first pose, with ξ along the tool and η toward
//! increasing angle, the slice of the layer at position x along the line is
//! the rectangle
//!
//!   low <= ξ <= high,  offset - B <= η <= offset + B,  B = sqrt(R² - x²)
//!
//! and the layer covers a point of the slice when the rectangle, turned by
//! some angle of the move, holds it. On a circle about the pole the
//! rectangle spans one run of angles, or two beside its far face, so the
//! swept slice is those runs widened by the angle turned.
//!
//! - A ray in a slice crosses the boundary of the swept slice only on the
//!   edges of the rectangle at the first and last pose and on circles about
//!   the pole through its corners and faces. The ray is cut at those
//!   crossings and each piece is judged by its middle.
//! - A ray along the line keeps its place in the plane, and a wider slice
//!   covers whatever a narrower one does. The least half-width that covers
//!   the place gives the run in closed form.
//!
//! The move itself carries the tip along the chord between the two tips, not
//! around the pole. The two motions differ by a translation of at most
//! ρ (1 - cos(δ/2)) for a tip ρ from the pole turning by δ. The caller
//! shrinks a cutting layer and grows any other by that bound in every
//! direction, so a cutting layer covers nothing the cutter misses and
//! another layer misses nothing it touches.

use chipwise_geom::array::{Point, cross, dot, scale, sub};

use super::{EPSILON, Range, turn::Half};

/// How a layer treats what it sweeps beside its far face, where a circle
/// about the pole can cross it twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Beyond {
    /// A cutting layer the pole can lie under: nothing farther from the
    /// pole than its far face. It covers no more than the layer does.
    Stop,
    /// A cutting layer the pole never lies under: all of it. A circle
    /// about the pole crosses such a layer once.
    Whole,
    /// A layer that does not cut: all of it and what lies between the two
    /// crossings. It covers no less than the layer does.
    Fill,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PoleTurn {
    /// The pole at the tool's station on the line.
    pole: Point,
    /// Unit direction of the line; the turn is right-handed about it.
    line: Point,
    /// Unit direction of the tool at the first pose.
    first: Point,
    /// Unit direction of increasing angle at the first pose.
    ahead: Point,
    /// Angle turned, in (0, π/2].
    angle: f64,
    /// Distance of the tool's axis from the pole, toward `ahead`.
    offset: f64,
    /// Nearest and farthest face of the layer along the tool from the foot
    /// of the pole on its axis. The nearest is beyond the foot.
    low: f64,
    high: f64,
    radius: f64,
    beyond: Beyond,
    half: Half,
}

/// A run of angles about the pole, in the frame of the first pose.
type Arc = [f64; 2];

impl PoleTurn {
    /// Both halves of the sweep of a layer of `radius` between `low` and
    /// `high` along a tool that stands `offset` from the pole and turns by
    /// `angle` about `line` from the direction `first`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn halves(
        pole: Point,
        line: Point,
        first: Point,
        angle: f64,
        offset: f64,
        [low, high]: [f64; 2],
        radius: f64,
        beyond: Beyond,
    ) -> [Self; 2] {
        let ahead = cross(line, first);
        [Half::Low, Half::High].map(|half| Self {
            pole,
            line,
            first,
            ahead,
            angle,
            offset,
            low,
            high,
            radius,
            beyond,
            half,
        })
    }

    /// The runs of angles over which the slice rectangle of half-width
    /// `half_width` lies on the circle of radius `distance` about the pole.
    fn arcs(&self, distance: f64, half_width: f64) -> [Option<Arc>; 2] {
        if distance < self.low || distance <= 0.0 {
            return [None, None];
        }
        let (near, far) = (self.offset - half_width, self.offset + half_width);
        if near > distance || far < -distance {
            return [None, None];
        }
        // Inside the side faces and beyond the near face.
        let reach = chipwise_trig::acos((self.low / distance).min(1.0));
        let from = chipwise_trig::asin((near / distance).max(-1.0)).max(-reach);
        let to = chipwise_trig::asin((far / distance).min(1.0)).min(reach);
        if from > to {
            return [None, None];
        }
        if distance <= self.high {
            return [Some([from, to]), None];
        }
        // Past the far face: only beside it.
        let beside = chipwise_trig::acos(self.high / distance);
        let below = (from <= -beside).then(|| [from, to.min(-beside)]);
        let above = (to >= beside).then(|| [from.max(beside), to]);
        match self.beyond {
            Beyond::Stop => [None, None],
            Beyond::Whole => [below, above],
            Beyond::Fill => match (below, above) {
                (Some(below), Some(above)) => [Some([below[0], above[1]]), None],
                arcs => [arcs.0, arcs.1],
            },
        }
    }

    /// Whether the slice of half-width `half_width` covers the place
    /// `[along the first tool direction, ahead of it]` from the pole.
    fn covers_place(&self, [a, b]: [f64; 2], half_width: f64) -> bool {
        let distance = chipwise_trig::hypot(a, b);
        let at = chipwise_trig::atan2(b, a);
        self.arcs(distance, half_width)
            .into_iter()
            .flatten()
            .any(|[from, to]| at >= from - EPSILON && at <= to + self.angle + EPSILON)
    }

    /// Whether the sweep covers a point.
    #[cfg(test)]
    pub(crate) fn covers(&self, point: Point) -> bool {
        let p = sub(point, self.pole);
        let along = dot(p, self.line);
        let width = self.radius * self.radius - along * along;
        width >= 0.0 && self.covers_place([dot(p, self.first), dot(p, self.ahead)], width.sqrt())
    }

    /// A box that holds the sweep, the side of its hole included.
    pub(crate) fn bounds(&self) -> [Point; 2] {
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        let corners = [self.low, self.high].map(|along| {
            [-self.radius, self.radius].map(|across| [along, self.offset + across])
        });
        for i in 0..3 {
            let thick = self.radius * self.line[i].abs();
            let mut lowest = f64::INFINITY;
            let mut highest = f64::NEG_INFINITY;
            for [a, b] in corners.into_iter().flatten() {
                let distance = chipwise_trig::hypot(a, b);
                let at = chipwise_trig::atan2(b, a);
                // Along this coordinate a corner's arc is extreme at its
                // ends or where it runs square to the coordinate.
                let peak = chipwise_trig::atan2(self.ahead[i], self.first[i]);
                let mut turns = vec![at, at + self.angle];
                for whole in [-2.0, -1.0, 0.0, 1.0, 2.0] {
                    let turn = peak + whole * std::f64::consts::PI;
                    if turn >= at && turn <= at + self.angle {
                        turns.push(turn);
                    }
                }
                for turn in turns {
                    let (sin, cos) = chipwise_trig::sin_cos(turn);
                    let value = distance * (self.first[i] * cos + self.ahead[i] * sin);
                    lowest = lowest.min(value);
                    highest = highest.max(value);
                }
            }
            min[i] = self.pole[i] + lowest - thick;
            max[i] = self.pole[i] + highest + thick;
        }
        [min, max]
    }

    /// The run of the ray `point + s * direction` inside this half. The
    /// ray runs along the line or square to it.
    pub(crate) fn ray(&self, point: Point, direction: Point, limits: Range) -> Option<Range> {
        let p = sub(point, self.pole);
        let along = dot(p, self.line);
        let along_rate = dot(direction, self.line);
        let place = [dot(p, self.first), dot(p, self.ahead)];
        if along_rate.abs() > 1.0 - EPSILON {
            // Along the line: the widest slice that is needed gives the run.
            let needed = self.least_half_width(place)?;
            let reach = self.radius * self.radius - needed * needed;
            if self.half == Half::High || reach <= 0.0 {
                return None;
            }
            let reach = reach.sqrt();
            let ends = [(-reach - along) / along_rate, (reach - along) / along_rate];
            return limits.intersect(Range::new(ends[0].min(ends[1]), ends[0].max(ends[1])));
        }
        debug_assert!(along_rate.abs() <= EPSILON, "a ray askew to the line");
        let width = self.radius * self.radius - along * along;
        if width < 0.0 {
            return None;
        }
        let half_width = width.sqrt();
        let rate = [dot(direction, self.first), dot(direction, self.ahead)];
        // Where the ray can cross the boundary of the swept slice.
        let mut cuts = vec![limits.low, limits.high];
        let mut cut = |s: f64| {
            if s > limits.low && s < limits.high {
                cuts.push(s);
            }
        };
        let (near, far) = (self.offset - half_width, self.offset + half_width);
        let (sin, cos) = chipwise_trig::sin_cos(self.angle);
        // The faces of the rectangle at the first and the last pose.
        for [tool, side] in [[[1.0, 0.0], [0.0, 1.0]], [[cos, sin], [-sin, cos]]] {
            for (normal, levels) in [(tool, [self.low, self.high]), (side, [near, far])] {
                let (at, moving) = (
                    place[0] * normal[0] + place[1] * normal[1],
                    rate[0] * normal[0] + rate[1] * normal[1],
                );
                if moving.abs() > EPSILON {
                    for level in levels {
                        cut((level - at) / moving);
                    }
                }
            }
        }
        // Circles about the pole through its faces and corners.
        let (b, c) = (
            2.0 * (place[0] * rate[0] + place[1] * rate[1]),
            place[0] * place[0] + place[1] * place[1],
        );
        let nearest = near.max(0.0).max(-far);
        let farthest = near.abs().max(far.abs());
        for radius in [
            self.low,
            self.high,
            chipwise_trig::hypot(self.low, nearest),
            chipwise_trig::hypot(self.high, farthest),
            chipwise_trig::hypot(self.low, farthest),
            chipwise_trig::hypot(self.high, nearest),
        ] {
            let discriminant = b * b - 4.0 * (c - radius * radius);
            if discriminant > 0.0 {
                let root = discriminant.sqrt();
                cut(0.5 * (-b - root));
                cut(0.5 * (-b + root));
            }
        }
        cuts.sort_by(f64::total_cmp);
        // The ray is nearest the pole at the middle of the hole, if any.
        let middle = -0.5 * b;
        let mut run: Option<Range> = None;
        let mut best: Option<Range> = None;
        let mut keep = |run: Range| {
            let ours = match self.half {
                Half::Low => run.low < middle,
                Half::High => run.low >= middle,
            };
            if ours && run.high > run.low + EPSILON {
                best = Some(match (best, self.beyond) {
                    (None, _) => run,
                    // One run per sweep: a layer that must miss nothing
                    // takes all its runs as one.
                    (Some(best), Beyond::Fill) => {
                        Range::new(best.low.min(run.low), best.high.max(run.high))
                    }
                    // A layer that must cover nothing more keeps the
                    // longest of them.
                    (Some(best), _) if run.high - run.low > best.high - best.low => run,
                    (Some(best), _) => best,
                });
            }
        };
        for pair in cuts.windows(2) {
            let s = 0.5 * (pair[0] + pair[1]);
            let inside = pair[1] > pair[0]
                && self.covers_place(
                    [place[0] + rate[0] * s, place[1] + rate[1] * s],
                    half_width,
                );
            // A run that passes the middle of the hole belongs to each half
            // up to there.
            let pieces = if inside && pair[0] < middle && pair[1] > middle {
                [Some([pair[0], middle]), Some([middle, pair[1]])]
            } else {
                [inside.then_some([pair[0], pair[1]]), None]
            };
            if !inside
                && let Some(done) = run.take()
            {
                keep(done);
            }
            for [low, high] in pieces.into_iter().flatten() {
                match &mut run {
                    Some(open) if open.high == low && low != middle => open.high = high,
                    open => {
                        if let Some(done) = open.replace(Range::new(low, high)) {
                            keep(done);
                        }
                    }
                }
            }
        }
        if let Some(done) = run {
            keep(done);
        }
        best
    }

    /// The least half-width of a slice that covers a place, or `None` when
    /// no slice does.
    fn least_half_width(&self, [a, b]: [f64; 2]) -> Option<f64> {
        let distance = chipwise_trig::hypot(a, b);
        if distance < self.low || distance <= 0.0 {
            return None;
        }
        if distance > self.high && self.beyond == Beyond::Stop {
            return None;
        }
        let at = chipwise_trig::atan2(b, a);
        // Angles from the tool at which the place is between the faces.
        let reach = chipwise_trig::acos((self.low / distance).min(1.0));
        let spans: [Option<Arc>; 2] = if distance > self.high && self.beyond == Beyond::Whole {
            let beside = chipwise_trig::acos(self.high / distance);
            [Some([-reach, -beside]), Some([beside, reach])]
        } else {
            [Some([-reach, reach]), None]
        };
        // The tool stands at the place's angle less any angle of the turn.
        let turned = [at - self.angle, at];
        let mut least: Option<f64> = None;
        for [from, to] in spans.into_iter().flatten() {
            let (from, to) = (from.max(turned[0]), to.min(turned[1]));
            if from > to + EPSILON {
                continue;
            }
            // Its distance across the tool from the axis: least where it
            // crosses the axis, or at an end of the run.
            let across = |angle: f64| (distance * chipwise_trig::sin(angle) - self.offset).abs();
            let on_axis = (self.offset.abs() <= distance)
                .then(|| chipwise_trig::asin(self.offset / distance))
                .filter(|&angle| angle >= from && angle <= to);
            let here = match on_axis {
                Some(_) => 0.0,
                None => across(from).min(across(to)),
            };
            least = Some(least.map_or(here, |least| least.min(here)));
        }
        least.filter(|&needed| needed <= self.radius)
    }

    /// The fraction of the turn at which the layer first reaches a point.
    pub(crate) fn first_contact(&self, point: Point) -> Option<f64> {
        let p = sub(point, self.pole);
        let along = dot(p, self.line);
        let width = self.radius * self.radius - along * along;
        if width < 0.0 {
            return None;
        }
        let (a, b) = (dot(p, self.first), dot(p, self.ahead));
        let at = chipwise_trig::atan2(b, a);
        // The leading side of the rectangle reaches the point first.
        self.arcs(chipwise_trig::hypot(a, b), width.sqrt())
            .into_iter()
            .flatten()
            .filter(|[from, to]| at >= from - EPSILON && at <= to + self.angle + EPSILON)
            .map(|[_, to]| ((at - to) / self.angle).clamp(0.0, 1.0))
            .reduce(f64::min)
    }
}

/// The pole of the rotation by `angle` about `line` that carries the tip
/// `from` to the tip `to`, at the station of `from` along the line.
pub(crate) fn pole(from: Point, to: Point, line: Point, angle: f64) -> Point {
    let chord = sub(to, from);
    let middle = [0, 1, 2].map(|i| from[i] + 0.5 * chord[i]);
    let back = scale(cross(line, chord), 0.5 / chipwise_trig::tan(0.5 * angle));
    [0, 1, 2].map(|i| middle[i] + back[i])
}

#[cfg(test)]
mod tests {
    use chipwise_geom::array::{add, norm, normalize, rotate};

    use super::*;

    const X: Point = [1.0, 0.0, 0.0];
    const Y: Point = [0.0, 1.0, 0.0];

    /// Deterministic numbers in [0, 1).
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// A tool about X whose tip goes from `reach[0]` out along +Y to
    /// `reach[1]` out, `degrees` on toward +Z, and the sweeps of a layer of
    /// it between `heights` from the tip, shrunk or grown by `pad`.
    struct Riding {
        tips: [Point; 2],
        axes: [Point; 2],
        angle: f64,
        radius: f64,
        heights: [f64; 2],
    }

    impl Riding {
        fn new(reach: [f64; 2], degrees: f64) -> Self {
            let angle = degrees.to_radians();
            let last = rotate(Y, X, angle);
            Self {
                tips: [scale(Y, reach[0]), scale(last, reach[1])],
                axes: [Y, last],
                angle,
                radius: 4.0,
                heights: [0.0, 20.0],
            }
        }

        /// The most the move differs from the rotation about its pole.
        fn bound(&self) -> f64 {
            let pole = pole(self.tips[0], self.tips[1], X, self.angle);
            norm(sub(self.tips[0], pole)) * (1.0 - chipwise_trig::cos(0.5 * self.angle))
        }

        fn sweep(&self, pad: f64, beyond: Beyond) -> [PoleTurn; 2] {
            let pole = pole(self.tips[0], self.tips[1], X, self.angle);
            let from_pole = sub(self.tips[0], pole);
            let foot = dot(from_pole, self.axes[0]);
            PoleTurn::halves(
                pole,
                X,
                self.axes[0],
                self.angle,
                dot(from_pole, cross(X, self.axes[0])),
                [foot + self.heights[0] - pad, foot + self.heights[1] + pad],
                self.radius + pad,
                beyond,
            )
        }

        /// Whether the layer holds a point at some moment of the move as
        /// it is given: the tip on the chord, the axis turning evenly.
        fn truly_covers(&self, point: Point, steps: usize) -> bool {
            (0..=steps).any(|step| {
                let t = step as f64 / steps as f64;
                let tip = add(self.tips[0], scale(sub(self.tips[1], self.tips[0]), t));
                let axis = rotate(self.axes[0], X, self.angle * t);
                let p = sub(point, tip);
                let height = dot(p, axis);
                let off = norm(sub(p, scale(axis, height)));
                height >= self.heights[0] && height <= self.heights[1] && off <= self.radius
            })
        }

        /// A point near the layer.
        fn point(&self, random: &mut Random) -> Point {
            let t = random.next();
            let tip = add(self.tips[0], scale(sub(self.tips[1], self.tips[0]), t));
            let axis = rotate(self.axes[0], X, self.angle * t);
            let side = cross(X, axis);
            let spread = |random: &mut Random, width: f64| (2.0 * random.next() - 1.0) * width;
            [0, 1, 2].map(|i| {
                tip[i]
                    + axis[i] * (-2.0 + 24.0 * random.next())
                    + side[i] * spread(random, 6.0)
                    + X[i] * spread(random, 5.0)
            })
        }
    }

    fn moves() -> Vec<Riding> {
        vec![
            // Climbing a flat: the pole far off the tool.
            Riding::new([15.0, 15.6], 3.0),
            // Coming down one.
            Riding::new([16.0, 15.3], 4.0),
            // Nearly a plain turn: the pole under the cutter.
            Riding::new([12.0, 12.05], 5.0),
            Riding::new([12.0, 11.9], 5.0),
            // A plain turn.
            Riding::new([10.0, 10.0], 6.0),
        ]
    }

    #[test]
    fn the_pole_carries_the_first_tip_to_the_last() {
        for riding in moves() {
            let pole = pole(riding.tips[0], riding.tips[1], X, riding.angle);
            let carried = add(pole, rotate(sub(riding.tips[0], pole), X, riding.angle));
            assert!(norm(sub(carried, riding.tips[1])) < 1e-9);
            assert!(dot(sub(pole, riding.tips[0]), X).abs() < 1e-12);
        }
    }

    /// A cutting layer shrunk by the bound covers nothing the cutter
    /// misses, and another layer grown by it misses nothing it touches,
    /// over the whole move.
    #[test]
    fn a_shrunk_layer_stays_inside_the_move_and_a_grown_one_holds_it() {
        let mut random = Random(7);
        for riding in moves() {
            let bound = riding.bound();
            assert!(bound < 0.05, "{bound}");
            let pole_under = {
                let pole = pole(riding.tips[0], riding.tips[1], X, riding.angle);
                dot(sub(riding.tips[0], pole), cross(X, riding.axes[0])).abs() < riding.radius
            };
            let cutting = if pole_under {
                Beyond::Stop
            } else {
                Beyond::Whole
            };
            let shrunk = riding.sweep(-bound - 1e-6, cutting)[0];
            let grown = riding.sweep(bound + 1e-6, Beyond::Fill)[0];
            let (mut inside, mut held) = (0, 0);
            for _ in 0..4_000 {
                let point = riding.point(&mut random);
                let truly = riding.truly_covers(point, 400);
                if shrunk.covers(point) {
                    inside += 1;
                    assert!(truly, "{point:?} is outside the move");
                }
                if truly {
                    held += 1;
                    assert!(grown.covers(point), "{point:?} is missed");
                }
            }
            // Most of what the move covers is covered by the shrunk layer.
            assert!(inside * 10 > held * 8, "{inside} of {held}");
        }
    }

    /// The runs of rays on all three axes agree with the sweep point by
    /// point, the two halves never overlap, and the box holds every run.
    #[test]
    fn rays_on_every_axis_agree_with_the_sweep() {
        let mut random = Random(11);
        for riding in moves() {
            for beyond in [Beyond::Whole, Beyond::Stop, Beyond::Fill] {
                let halves = riding.sweep(0.0, beyond);
                let [min, max] = halves[0].bounds();
                for _ in 0..600 {
                    let point = riding.point(&mut random);
                    for axis in 0..3 {
                        let mut direction = [0.0; 3];
                        direction[axis] = 1.0;
                        let runs: Vec<Range> = halves
                            .iter()
                            .filter_map(|half| half.ray(point, direction, Range::new(-40.0, 40.0)))
                            .collect();
                        if let [low, high] = runs[..] {
                            assert!(low.high <= high.low + 1e-9, "{low:?} {high:?}");
                        }
                        for run in &runs {
                            for s in [run.low + 1e-6, 0.5 * (run.low + run.high), run.high - 1e-6] {
                                let at = add(point, scale(direction, s));
                                assert!(
                                    (0..3).all(|i| at[i] >= min[i] - 1e-6 && at[i] <= max[i] + 1e-6),
                                    "{at:?} outside {min:?}..{max:?}"
                                );
                                // A filled layer's run may span a gap.
                                assert!(
                                    beyond == Beyond::Fill || halves[0].covers(at),
                                    "{at:?} on axis {axis} is not covered"
                                );
                            }
                        }
                        // The point itself: in a run exactly when covered,
                        // but for the runs a single-run half leaves out.
                        let on_run = runs.iter().any(|run| run.low <= 0.0 && run.high >= 0.0);
                        if beyond == Beyond::Fill {
                            assert!(on_run || !halves[0].covers(point), "{point:?} is missed");
                        } else {
                            assert!(!on_run || halves[0].covers(point), "{point:?} is extra");
                        }
                    }
                }
            }
        }
    }

    /// Through the hole of a wide sweep a ray square to the line gives a
    /// run on each side, and a ray along the line one run.
    #[test]
    fn a_ray_across_the_hole_gives_a_run_on_each_side() {
        let riding = Riding::new([10.0, 10.5], 80.0);
        let halves = riding.sweep(0.0, Beyond::Whole);
        let direction = normalize([0.0, 1.0, 1.0]).unwrap();
        // Rays are on grid axes in use; this one is only square to the line.
        let start = [0.0, 12.0, -12.0];
        let runs: Vec<Range> = halves
            .iter()
            .filter_map(|half| half.ray(start, direction, Range::new(-60.0, 60.0)))
            .collect();
        assert!(runs.is_empty(), "the ray passes below the sweep: {runs:?}");
        let across: Vec<Range> = halves
            .iter()
            .filter_map(|half| half.ray([0.0, -30.0, 6.0], Y, Range::new(0.0, 80.0)))
            .collect();
        assert_eq!(across.len(), 1, "{across:?}");
        let through: Vec<Range> = halves
            .iter()
            .filter_map(|half| half.ray([-9.0, 14.0, 3.0], X, Range::new(0.0, 20.0)))
            .collect();
        assert_eq!(through.len(), 1, "{through:?}");
        assert!((through[0].high - through[0].low - 8.0).abs() < 1e-6, "{through:?}");
    }

    #[test]
    fn a_point_is_first_reached_by_the_leading_side() {
        let riding = Riding::new([15.0, 15.6], 3.0);
        let sweep = riding.sweep(0.0, Beyond::Whole)[0];
        // The tip at each end is reached at the start and by the end.
        let early = sweep.first_contact(add(riding.tips[0], scale(Y, 1.0))).unwrap();
        let late = sweep
            .first_contact(add(riding.tips[1], scale(riding.axes[1], 1.0)))
            .unwrap();
        assert!((0.0..=1.0).contains(&early) && (0.0..=1.0).contains(&late));
        assert!(early <= late, "{early} then {late}");
        assert_eq!(sweep.first_contact([9.0, 20.0, 0.0]), None);
    }
}
