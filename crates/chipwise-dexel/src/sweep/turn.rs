//! Ray intersection with a cylindrical tool layer turned about a line that
//! the tool points through at a right angle.
//!
//! Measure a point by its position x along the line from the tool's station
//! on it, its distance d from the line and its angle about the line from the
//! tool's first direction. A cylindrical layer of radius R between heights
//! `inner` and `outer` from the line, turned through an angle, covers the
//! wedge of the ring
//!
//!   |x| <= R,  inner <= d <= outer,  0 <= angle about the line <= turn
//!
//! and the layer itself at its first and last pose, which ordinary
//! zero-length sweeps record. Every bound of the wedge is a plane or a
//! circular cylinder, so a ray meets it in closed form.
//!
//! A ray can cross the ring twice, on either side of the hole. A sweep gives
//! one run per ray, so the wedge is recorded as two halves: each keeps the
//! part of the crossing on its side of the hole.
//!
//! The rim of the layer's top face sweeps a torus that rises above `outer`
//! by at most R² / (2 outer). The wedge leaves that sliver out, so it never
//! covers more than the layer does. With [Outer::Ball] the wedge reaches out
//! to the sphere through that rim instead, d² + x² <= outer² + R², and
//! covers everything the layer does: the bound for a layer whose contact
//! must not be missed.

use chipwise_geom::array::{Point, add, cross, dot, scale, sub};

use super::{EPSILON, Range};

/// Which side of the ring's hole a half keeps, along the ray.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Half {
    /// Before the hole, and the whole crossing of a ray that misses it.
    Low,
    /// After the hole.
    High,
}

/// How far out a wedge reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outer {
    /// To the layer's top face: nothing beyond the layer.
    Top,
    /// To the sphere through the top face's rim: all of the layer.
    Ball,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Turn {
    /// The tool's station on the line.
    centre: Point,
    /// Unit direction of the line; the turn is right-handed about it.
    line: Point,
    /// Unit direction of the tool at the first pose, from the line.
    first: Point,
    /// Unit direction of increasing angle at the first pose.
    ahead: Point,
    /// Unit direction of increasing angle at the last pose.
    ahead_last: Point,
    /// Angle turned, in (0, π).
    angle: f64,
    inner: f64,
    outer: f64,
    radius: f64,
    reach: Outer,
    half: Half,
}

impl Turn {
    /// Everything the wedge solver reads, including the selected crossing
    /// and whether the near or far side of the rim bounds the sweep.
    pub(super) fn hash_geometry(self, hash: &mut sha2::Sha256) {
        use sha2::Digest;
        let Self {
            centre,
            line,
            first,
            ahead,
            ahead_last,
            angle,
            inner,
            outer,
            radius,
            reach,
            half,
        } = self;
        for value in centre
            .into_iter()
            .chain(line)
            .chain(first)
            .chain(ahead)
            .chain(ahead_last)
            .chain([angle, inner, outer, radius])
        {
            hash.update(value.to_bits().to_le_bytes());
        }
        hash.update([reach as u8, half as u8]);
    }

    /// Both halves of the wedge a layer of `radius` sweeps between
    /// distances `inner` and `outer` from the line, turning by `angle`
    /// about `line` from the direction `first`.
    pub(crate) fn halves(
        centre: Point,
        line: Point,
        first: Point,
        angle: f64,
        [inner, outer]: [f64; 2],
        radius: f64,
        reach: Outer,
    ) -> [Self; 2] {
        let ahead = cross(line, first);
        let (sin, cos) = chipwise_trig::sin_cos(angle);
        let ahead_last = add(scale(first, -sin), scale(ahead, cos));
        [Half::Low, Half::High].map(|half| Self {
            centre,
            line,
            first,
            ahead,
            ahead_last,
            angle,
            inner: inner.max(0.0),
            outer,
            radius,
            reach,
            half,
        })
    }

    /// The square of the distance from the station the wedge reaches to,
    /// on the centre plane for the top face, anywhere for the ball.
    fn outer_squared(&self) -> f64 {
        match self.reach {
            Outer::Top => self.outer * self.outer,
            Outer::Ball => self.outer * self.outer + self.radius * self.radius,
        }
    }

    /// A box that holds the wedge.
    pub(crate) fn bounds(&self) -> [Point; 2] {
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        let last = add(
            scale(self.first, chipwise_trig::cos(self.angle)),
            scale(self.ahead, chipwise_trig::sin(self.angle)),
        );
        for i in 0..3 {
            // The farthest the ring's arc reaches along this coordinate:
            // at its ends, or where it runs square to the coordinate.
            let mut reach = vec![self.first[i], last[i]];
            let peak = chipwise_trig::atan2(self.ahead[i], self.first[i]);
            for turn in [
                peak,
                peak + std::f64::consts::PI,
                peak - std::f64::consts::PI,
            ] {
                if turn >= 0.0 && turn <= self.angle {
                    let (sin, cos) = chipwise_trig::sin_cos(turn);
                    reach.push(self.first[i] * cos + self.ahead[i] * sin);
                }
            }
            let thick = self.radius * self.line[i].abs();
            for direction in reach {
                for distance in [self.inner, self.outer_squared().sqrt()] {
                    let at = self.centre[i] + distance * direction;
                    min[i] = min[i].min(at - thick);
                    max[i] = max[i].max(at + thick);
                }
            }
        }
        [min, max]
    }

    /// The run of the ray `point + s * direction` inside this half.
    pub(crate) fn ray(&self, point: Point, direction: Point, limits: Range) -> Option<Range> {
        let p = sub(point, self.centre);
        let along = dot(p, self.line);
        let along_rate = dot(direction, self.line);
        // Across the line: the part of the ray square to it.
        let q = sub(p, scale(self.line, along));
        let e = sub(direction, scale(self.line, along_rate));
        let run = limits
            .affine(along, along_rate, Range::new(-self.radius, self.radius))?
            .affine(
                dot(q, self.ahead),
                dot(e, self.ahead),
                Range::new(0.0, f64::INFINITY),
            )?
            .affine(
                dot(q, self.ahead_last),
                dot(e, self.ahead_last),
                Range::new(f64::NEG_INFINITY, 0.0),
            )?;
        let run = match self.reach {
            Outer::Top => run,
            Outer::Ball => run
                .quadratic(
                    dot(direction, direction),
                    2.0 * dot(p, direction),
                    dot(p, p) - self.outer_squared(),
                )
                .into_iter()
                .flatten()
                .next()?,
        };
        let (a, b, c) = (dot(e, e), 2.0 * dot(q, e), dot(q, q));
        if a <= EPSILON {
            // Parallel to the line: one distance from it throughout.
            let inside = c >= self.inner * self.inner
                && (self.reach == Outer::Ball || c <= self.outer * self.outer);
            return (inside && self.half == Half::Low && run.high > run.low + EPSILON)
                .then_some(run);
        }
        let run = match self.reach {
            Outer::Top => run
                .quadratic(a, b, c - self.outer * self.outer)
                .into_iter()
                .flatten()
                .next()?,
            Outer::Ball => run,
        };
        // The hole: where the ray is nearer the line than the layer's foot.
        let discriminant = b * b - 4.0 * a * (c - self.inner * self.inner);
        if discriminant <= 0.0 {
            return (self.half == Half::Low && run.high > run.low + EPSILON).then_some(run);
        }
        let root = discriminant.sqrt();
        let side = match self.half {
            Half::Low => Range::new(f64::NEG_INFINITY, (-b - root) / (2.0 * a)),
            Half::High => Range::new((-b + root) / (2.0 * a), f64::INFINITY),
        };
        run.intersect(side)
    }

    /// The fraction of the turn at which the layer first reaches a point.
    pub(crate) fn first_contact(&self, point: Point) -> Option<f64> {
        let p = sub(point, self.centre);
        let along = dot(p, self.line);
        let q = sub(p, scale(self.line, along));
        let distance = dot(q, q).sqrt();
        if along.abs() > self.radius || distance <= 0.0 {
            return None;
        }
        let at = chipwise_trig::atan2(dot(q, self.ahead), dot(q, self.first));
        // The layer leads its centre by its half-width at this distance.
        let half_width = (self.radius * self.radius - along * along).max(0.0).sqrt();
        let lead = chipwise_trig::asin((half_width / distance).min(1.0))
            .min(chipwise_trig::acos((self.inner / distance).min(1.0)));
        Some(((at - lead) / self.angle).clamp(0.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const X: Point = [1.0, 0.0, 0.0];
    const Y: Point = [0.0, 1.0, 0.0];

    /// A quarter turn about X from +Y toward +Z of a 4 mm radius layer
    /// between 10 and 30 mm from the line.
    fn quarter() -> [Turn; 2] {
        Turn::halves(
            [0.0; 3],
            X,
            Y,
            std::f64::consts::FRAC_PI_2,
            [10.0, 30.0],
            4.0,
            Outer::Top,
        )
    }

    fn runs(point: Point, direction: Point) -> Vec<[f64; 2]> {
        quarter()
            .iter()
            .filter_map(|half| half.ray(point, direction, Range::new(-100.0, 100.0)))
            .map(|range| [range.low, range.high])
            .collect()
    }

    fn close(runs: &[[f64; 2]], expected: &[[f64; 2]]) {
        assert_eq!(runs.len(), expected.len(), "{runs:?}");
        for (run, expected) in runs.iter().zip(expected) {
            assert!((run[0] - expected[0]).abs() < 1e-9, "{runs:?}");
            assert!((run[1] - expected[1]).abs() < 1e-9, "{runs:?}");
        }
    }

    #[test]
    fn a_ray_through_the_ring_keeps_its_wall() {
        // Along +Y at z = 5: inside the wedge from the hole out to the rim.
        let hole = (100.0_f64 - 25.0).sqrt();
        let rim = (900.0_f64 - 25.0).sqrt();
        close(&runs([0.0, 0.0, 5.0], Y), &[[hole, rim]]);
        // Off the layer's width along the line, nothing.
        close(&runs([4.5, 0.0, 5.0], Y), &[]);
        // Below the first pose's side of the wedge, nothing.
        close(&runs([0.0, 0.0, -5.0], Y), &[]);
    }

    #[test]
    fn a_ray_across_the_hole_gives_a_run_on_each_side() {
        // From (y, z) = (30, 0) toward (0, 30): the chord of the quarter
        // dips inside the hole only if it passes within 10 mm of the line.
        // This one passes at 30 / sqrt(2), so it stays in the wall.
        let direction = [0.0, -0.5_f64.sqrt(), 0.5_f64.sqrt()];
        close(
            &runs([0.0, 30.0, 0.0], direction),
            &[[0.0, 30.0 * 2.0_f64.sqrt()]],
        );
        // A full half turn's worth is out of reach of one wedge, so cross
        // the hole inside a wide wedge instead.
        let wide = Turn::halves([0.0; 3], X, Y, 3.0, [10.0, 30.0], 4.0, Outer::Top);
        let crossing: Vec<_> = wide
            .iter()
            .filter_map(|half| half.ray([0.0, 0.0, 5.0], Y, Range::new(-100.0, 100.0)))
            .map(|range| [range.low, range.high])
            .collect();
        let hole = (100.0_f64 - 25.0).sqrt();
        let rim = (900.0_f64 - 25.0).sqrt();
        close(&crossing, &[[-rim, -hole], [hole, rim]]);
    }

    #[test]
    fn a_ray_along_the_line_spans_the_layer_width() {
        close(&runs([-50.0, 15.0, 15.0], X), &[[46.0, 54.0]]);
        // Inside the hole or outside the rim there is nothing.
        close(&runs([-50.0, 5.0, 5.0], X), &[]);
        close(&runs([-50.0, 25.0, 25.0], X), &[]);
    }

    #[test]
    fn the_box_holds_the_wedge_and_no_more_than_its_quarter() {
        let [min, max] = quarter()[0].bounds();
        assert_eq!([min[0], max[0]], [-4.0, 4.0]);
        assert!(
            min[1].abs() < 1e-9 && (max[1] - 30.0).abs() < 1e-9,
            "{min:?} {max:?}"
        );
        assert!(
            min[2].abs() < 1e-9 && (max[2] - 30.0).abs() < 1e-9,
            "{min:?} {max:?}"
        );
    }

    #[test]
    fn a_point_is_first_reached_by_the_leading_flank() {
        let turn = quarter()[0];
        // On the centre plane at 45°, 20 mm out: the 4 mm flank leads by
        // asin(4 / 20).
        let at = [0.0, 20.0 * 0.5_f64.sqrt(), 20.0 * 0.5_f64.sqrt()];
        let expected =
            (std::f64::consts::FRAC_PI_4 - chipwise_trig::asin(0.2)) / std::f64::consts::FRAC_PI_2;
        assert!((turn.first_contact(at).unwrap() - expected).abs() < 1e-12);
        assert_eq!(turn.first_contact([5.0, 20.0, 0.0]), None);
    }

    #[test]
    fn the_ball_reaches_the_rim_of_the_top_face_and_the_top_does_not() {
        let ball = Turn::halves(
            [0.0; 3],
            X,
            Y,
            std::f64::consts::FRAC_PI_2,
            [10.0, 30.0],
            4.0,
            Outer::Ball,
        );
        let run = |turn: &[Turn; 2], point: Point, direction: Point| {
            turn.iter()
                .filter_map(|half| half.ray(point, direction, Range::new(-100.0, 100.0)))
                .map(|range| [range.low, range.high])
                .collect::<Vec<_>>()
        };
        // On the centre plane the ball stands R² / (2 outer) and a little
        // more above the top face; at the layer's edge along the line it
        // meets the top face.
        let rim = (916.0_f64 - 25.0).sqrt();
        let hole = (100.0_f64 - 25.0).sqrt();
        close(&run(&ball, [0.0, 0.0, 5.0], Y), &[[hole, rim]]);
        let edge = (900.0_f64 - 25.0).sqrt();
        close(&run(&ball, [4.0, 0.0, 5.0], Y), &[[hole, edge]]);
        close(&run(&quarter(), [4.0, 0.0, 5.0], Y), &[[hole, edge]]);
        // Along the line, just above the top face: only the ball, and only
        // as wide as the sphere is there.
        let width = (916.0_f64 - 30.2 * 30.2).sqrt();
        let above = 30.2 * 0.5_f64.sqrt();
        close(&run(&quarter(), [-50.0, above, above], X), &[]);
        close(
            &run(&ball, [-50.0, above, above], X),
            &[[50.0 - width, 50.0 + width]],
        );
        let [_, max] = ball[0].bounds();
        assert!((max[1] - 916.0_f64.sqrt()).abs() < 1e-9, "{max:?}");
    }
}
