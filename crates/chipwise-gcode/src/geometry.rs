use std::{
    f64::consts::{FRAC_PI_2, PI, SQRT_2, TAU},
    fmt,
};

use crate::contract::{Cubic, Plane, Xyz};

// Arc angle follows the right-handed order when viewed along the positive normal.
pub(crate) fn plane_axes(plane: Plane) -> [usize; 3] {
    match plane {
        Plane::Xy => [0, 1, 2],
        Plane::Zx => [2, 0, 1],
        Plane::Yz => [1, 2, 0],
    }
}

// LinuxCNC 2.9 interp_internal.hh, normalized to mm in both unit modes.
pub const MIN_ARC_RADIUS_MM: f64 = 0.00005 * 25.4;
const RELATIVE_RADIUS_TOLERANCE: f64 = 0.001;

#[derive(Clone, Copy, Debug)]
pub(crate) enum ArcError {
    InvalidGeometry,
    RadiusMismatch { start_radius: f64, end_radius: f64 },
    RadiusTooSmall { radius: f64, half_chord: f64 },
    CoincidentRadiusEndpoints,
}

impl ArcError {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::RadiusMismatch { .. } | Self::RadiusTooSmall { .. } => "arc_radius_mismatch",
            Self::InvalidGeometry | Self::CoincidentRadiusEndpoints => "invalid_arc",
        }
    }
}

impl fmt::Display for ArcError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidGeometry => write!(
                formatter,
                "Arc geometry is degenerate or exceeds the supported numeric range."
            ),
            Self::RadiusMismatch {
                start_radius,
                end_radius,
            } => write!(
                formatter,
                "Arc start radius {start_radius:.3} mm differs from end radius {end_radius:.3} mm."
            ),
            Self::RadiusTooSmall { radius, half_chord } => write!(
                formatter,
                "Arc radius {radius:.3} mm is smaller than half the endpoint separation ({half_chord:.3} mm)."
            ),
            Self::CoincidentRadiusEndpoints => write!(
                formatter,
                "An R-format arc needs distinct endpoints in its plane. Use IJK for a full circle."
            ),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ArcPath {
    start: Xyz,
    end: Xyz,
    axes: [usize; 3],
    pub(crate) center: Xyz,
    pub(crate) start_angle: f64,
    pub(crate) sweep: f64,
    pub(crate) start_radius: f64,
    pub(crate) end_radius: f64,
}

impl ArcPath {
    pub(crate) fn new(
        start: Xyz,
        end: Xyz,
        mut center: Xyz,
        plane: Plane,
        clockwise: bool,
        turns: u32,
    ) -> Option<Self> {
        if turns == 0
            || !start
                .into_iter()
                .chain(end)
                .chain(center)
                .all(f64::is_finite)
        {
            return None;
        }
        let axes @ [u, v, w] = plane_axes(plane);
        center[w] = start[w];
        let start_u = start[u] - center[u];
        let start_v = start[v] - center[v];
        let end_u = end[u] - center[u];
        let end_v = end[v] - center[v];
        let start_radius = chipwise_trig::hypot(start_u, start_v);
        let end_radius = chipwise_trig::hypot(end_u, end_v);
        let max_radius = start_radius.max(end_radius);
        if start_radius <= 0.0
            || end_radius <= 0.0
            || !max_radius.is_finite()
            || !(end[w] - start[w]).is_finite()
            || !(center[u].abs() + max_radius).is_finite()
            || !(center[v].abs() + max_radius).is_finite()
        {
            return None;
        }

        let start_angle = chipwise_trig::atan2(start_v, start_u);
        let end_angle = chipwise_trig::atan2(end_v, end_u);
        let direction = if clockwise { -1.0 } else { 1.0 };
        let mut partial = (direction * (end_angle - start_angle)).rem_euclid(TAU);
        if partial == 0.0 {
            partial = TAU;
        }
        let sweep = direction * (partial + f64::from(turns - 1) * TAU);
        let path = Self {
            start,
            end,
            axes,
            center,
            start_angle,
            sweep,
            start_radius,
            end_radius,
        };
        path.speed_at(0.0)
            .max(path.speed_at(1.0))
            .is_finite()
            .then_some(path)
    }

    pub(crate) fn from_radius(
        start: Xyz,
        end: Xyz,
        signed_radius: f64,
        plane: Plane,
        clockwise: bool,
        turns: u32,
    ) -> Result<Self, ArcError> {
        let [u, v, _] = plane_axes(plane);
        let du = end[u] - start[u];
        let dv = end[v] - start[v];
        let chord = chipwise_trig::hypot(du, dv);
        let radius = signed_radius.abs();
        if chord == 0.0 {
            return Err(ArcError::CoincidentRadiusEndpoints);
        }
        if !chord.is_finite() || !radius.is_finite() || radius == 0.0 {
            return Err(ArcError::InvalidGeometry);
        }

        let half_chord = chord / 2.0;
        if half_chord - radius > MIN_ARC_RADIUS_MM {
            return Err(ArcError::RadiusTooSmall { radius, half_chord });
        }
        // An R rounded just below the half chord denotes a semicircle.
        let ratio = (half_chord / radius).min(1.0);
        let offset = if ratio > 1.0 - 1e-12 {
            0.0
        } else {
            radius * ((1.0 - ratio) * (1.0 + ratio)).sqrt()
        };
        let side = if clockwise == signed_radius.is_sign_positive() {
            -1.0
        } else {
            1.0
        };
        let mut center = start;
        center[u] = start[u].midpoint(end[u]) - side * (dv / chord) * offset;
        center[v] = start[v].midpoint(end[v]) + side * (du / chord) * offset;
        Self::new(start, end, center, plane, clockwise, turns).ok_or(ArcError::InvalidGeometry)
    }

    pub(crate) fn validate_center(&self, inches: bool) -> Result<(), ArcError> {
        if self.start_radius.min(self.end_radius) < MIN_ARC_RADIUS_MM {
            return Err(ArcError::InvalidGeometry);
        }
        let tolerance = if inches {
            2.0 * 0.001 * SQRT_2 * 25.4
        } else {
            2.0 * 0.01 * SQRT_2
        };
        let difference = (self.end_radius - self.start_radius).abs();
        if difference > tolerance * 100.0
            || (difference > tolerance
                && difference / self.start_radius.max(self.end_radius) > RELATIVE_RADIUS_TOLERANCE)
        {
            return Err(ArcError::RadiusMismatch {
                start_radius: self.start_radius,
                end_radius: self.end_radius,
            });
        }
        Ok(())
    }

    fn radius_at(&self, t: f64) -> f64 {
        self.start_radius + t * (self.end_radius - self.start_radius)
    }

    pub(crate) fn point(&self, t: f64) -> Xyz {
        if t == 0.0 {
            return self.start;
        }
        if t == 1.0 {
            return self.end;
        }
        let [u, v, w] = self.axes;
        let radius = self.radius_at(t);
        let (sin, cos) = chipwise_trig::sin_cos(self.start_angle + t * self.sweep);
        let mut point = self.center;
        point[u] += radius * cos;
        point[v] += radius * sin;
        point[w] += t * (self.end[w] - self.start[w]);
        point
    }

    fn speed_at(&self, t: f64) -> f64 {
        let w = self.axes[2];
        let radial = self.end_radius - self.start_radius;
        let axial = self.end[w] - self.start[w];
        chipwise_trig::hypot(
            self.radius_at(t) * self.sweep,
            chipwise_trig::hypot(radial, axial),
        )
    }

    pub(crate) fn inverse_time_length(&self) -> f64 {
        let w = self.axes[2];
        chipwise_trig::hypot(self.start_radius * self.sweep, self.end[w] - self.start[w])
    }

    pub(crate) fn length(&self) -> f64 {
        if self.start_radius == self.end_radius {
            return self.inverse_time_length();
        }
        // Three-point Gauss-Legendre integration of the spiral's speed.
        let offset = (3.0_f64 / 5.0).sqrt() / 2.0;
        self.speed_at(0.5 - offset) * (5.0 / 18.0)
            + self.speed_at(0.5) * (4.0 / 9.0)
            + self.speed_at(0.5 + offset) * (5.0 / 18.0)
    }

    pub(crate) fn bounds(&self) -> Bounds {
        let mut bounds = Bounds::new(self.start, self.end);
        let [u, v, _] = self.axes;
        let radius_per_radian = (self.end_radius - self.start_radius) / self.sweep;
        if !radius_per_radian.is_finite() {
            return bounds;
        }
        // Each planar coordinate has stationary points at cardinal values of
        // this phase. It is monotone with angle, including when radius drifts.
        let phase = |t| {
            self.start_angle + t * self.sweep
                - chipwise_trig::atan2(radius_per_radian, self.radius_at(t))
        };
        let phase_start = phase(0.0);
        let phase_end = phase(1.0);
        let ascending = phase_start < phase_end;
        let low = phase_start.min(phase_end);
        let high = phase_start.max(phase_end);

        // At a stationary point the distance from center along the axis is
        // monotone with radius. Only the first/last occurrence for each sign
        // can be an extreme, regardless of the number of arc turns.
        for (axis, cardinal) in [(u, 0.0), (v, FRAC_PI_2), (u, PI), (v, 3.0 * FRAC_PI_2)] {
            let first = cardinal + ((low - cardinal) / TAU).ceil() * TAU;
            let last = cardinal + ((high - cardinal) / TAU).floor() * TAU;
            for angle in [first, last] {
                if angle <= low || angle >= high {
                    continue;
                }
                let t = if radius_per_radian == 0.0 {
                    (angle - self.start_angle) / self.sweep
                } else {
                    let (mut left, mut right) = (0.0_f64, 1.0_f64);
                    for _ in 0..53 {
                        let mid = left.midpoint(right);
                        if (phase(mid) < angle) == ascending {
                            left = mid;
                        } else {
                            right = mid;
                        }
                    }
                    left.midpoint(right)
                };
                let mut point = self.point(t);
                let radius = self.radius_at(t);
                let sign = if cardinal < PI { 1.0 } else { -1.0 };
                point[axis] = self.center[axis]
                    + sign * radius * (radius / chipwise_trig::hypot(radius, radius_per_radian));
                bounds.include(point);
            }
        }
        bounds
    }
}

fn difference(a: Xyz, b: Xyz) -> Xyz {
    std::array::from_fn(|i| a[i] - b[i])
}

fn norm(p: Xyz) -> f64 {
    chipwise_trig::hypot(chipwise_trig::hypot(p[0], p[1]), p[2])
}

fn lerp(a: Xyz, b: Xyz, t: f64) -> Xyz {
    std::array::from_fn(|i| a[i] * (1.0 - t) + b[i] * t)
}

impl Cubic {
    fn split(self, t: f64) -> (Self, Self) {
        let [a, b, c, d] = self.controls_work;
        let ab = lerp(a, b, t);
        let bc = lerp(b, c, t);
        let cd = lerp(c, d, t);
        let abc = lerp(ab, bc, t);
        let bcd = lerp(bc, cd, t);
        let p = lerp(abc, bcd, t);
        (
            Self {
                controls_work: [a, ab, abc, p],
            },
            Self {
                controls_work: [p, bcd, cd, d],
            },
        )
    }

    /// Evaluate the commanded cubic at a parameter in [0, 1].
    pub fn point(&self, t: f64) -> Xyz {
        self.split(t).1.controls_work[0]
    }

    /// Uniform bound in millimetres on the difference between the curve and
    /// its endpoint chord at equal parameters. On any subinterval of width
    /// h, multiply by h squared.
    pub fn chord_error_bound(&self) -> f64 {
        let [a, b, c, d] = self.controls_work;
        let ab = difference(b, a);
        let bc = difference(c, b);
        let cd = difference(d, c);
        0.75 * norm(difference(bc, ab)).max(norm(difference(cd, bc)))
    }

    /// Upper bound on the distance between two cubics at equal parameters.
    /// The difference curve has the control differences as its convex hull.
    pub fn deviation_bound(&self, other: &Self) -> f64 {
        self.controls_work
            .into_iter()
            .zip(other.controls_work)
            .map(|(a, b)| norm(difference(a, b)))
            .fold(0.0, f64::max)
    }

    /// Arc length in millimetres, from adaptive upper and lower length bounds.
    pub fn length(&self) -> f64 {
        fn bound(curve: Cubic, depth: u8) -> f64 {
            let [a, b, c, d] = curve.controls_work;
            let low = norm(difference(d, a));
            let high = norm(difference(b, a)) + norm(difference(c, b)) + norm(difference(d, c));
            if !high.is_finite() || depth == 16 || high - low <= 1e-8 * high {
                return low.midpoint(high);
            }
            let (left, right) = curve.split(0.5);
            bound(left, depth + 1) + bound(right, depth + 1)
        }
        bound(*self, 0)
    }

    /// Minimum and maximum coordinates on the given XYZ axis, with their parameters.
    pub fn range(&self, axis: usize) -> ((f64, f64), (f64, f64)) {
        let [p0, p1, p2, p3] = self.controls_work.map(|p| p[axis]);
        let mut min = (p0, 0.0);
        let mut max = (p0, 0.0);
        let d = [p1 - p0, p2 - p1, p3 - p2];
        let scale = d.into_iter().map(f64::abs).fold(0.0, f64::max);
        let roots = if scale > 0.0 {
            let [u, v, w] = d.map(|x| x / scale);
            let a = u - 2.0 * v + w;
            let b = 2.0 * (v - u);
            if a == 0.0 {
                [-u / b, f64::NAN]
            } else {
                let disc = b.mul_add(b, -4.0 * a * u);
                let q = -0.5 * (b + disc.sqrt().copysign(b));
                [q / a, u / q]
            }
        } else {
            [f64::NAN; 2]
        };
        for (x, t) in roots
            .into_iter()
            .filter(|&t| t > 0.0 && t < 1.0)
            .map(|t| (self.point(t)[axis], t))
            .chain([(p3, 1.0)])
        {
            if x < min.0 {
                min = (x, t);
            }
            if x > max.0 {
                max = (x, t);
            }
        }
        (min, max)
    }
}

pub(crate) struct Bounds {
    // Store an actual witness point for each axis extremum.
    pub(crate) min: [Xyz; 3],
    pub(crate) max: [Xyz; 3],
}

impl Bounds {
    pub(crate) fn new(start: Xyz, end: Xyz) -> Self {
        let mut bounds = Self {
            min: [start; 3],
            max: [start; 3],
        };
        bounds.include(end);
        bounds
    }

    fn include(&mut self, point: Xyz) {
        for (axis, coordinate) in point.into_iter().enumerate() {
            if coordinate < self.min[axis][axis] {
                self.min[axis] = point;
            }
            if coordinate > self.max[axis][axis] {
                self.max[axis] = point;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }

    #[test]
    fn quadrant_extrema_and_radius_sign_in_zx_plane() {
        let start = [0.0, 2.0, 1.0];
        let end = [1.0, 3.0, 0.0];
        let short = ArcPath::from_radius(start, end, 1.0, Plane::Zx, false, 1).unwrap();
        near(short.sweep, FRAC_PI_2);
        near(short.bounds().min[0][0], 0.0);
        let long = ArcPath::from_radius(start, end, -1.0, Plane::Zx, false, 1).unwrap();
        near(long.sweep, 3.0 * FRAC_PI_2);
        let bounds = long.bounds();
        near(bounds.max[0][0], 2.0);
        near(bounds.max[2][2], 2.0);
        near(bounds.min[1][1], 2.0);
        near(bounds.max[1][1], 3.0);
    }

    #[test]
    fn full_circle_helical_and_multiple_turns() {
        let start = [5.0, 0.0, 0.0];
        let end = [5.0, 0.0, -10.0];
        let path = ArcPath::new(start, end, [0.0; 3], Plane::Xy, true, 2).unwrap();
        near(path.sweep, -2.0 * TAU);
        near(path.length(), chipwise_trig::hypot(10.0 * TAU, 10.0));
        let bounds = path.bounds();
        near(bounds.min[0][0], -5.0);
        near(bounds.min[1][1], -5.0);
        near(bounds.max[1][1], 5.0);
        near(bounds.min[2][2], -10.0);
        near(path.point(0.25)[2], -2.5);
    }

    #[test]
    fn rounded_arc_has_extrema_for_variable_radius() {
        let center = [3.0, 0.0, 1.0];
        let start = [3.0, 0.0, 3.0];
        let end = [0.0, 0.0, 3.02];
        let path = ArcPath::new(start, end, center, Plane::Yz, false, 3).unwrap();
        path.validate_center(false).unwrap();
        let bounds = path.bounds();
        for i in 0..=1000 {
            let point = path.point(f64::from(i) / 1000.0);
            for (axis, value) in point.into_iter().enumerate() {
                assert!(value >= bounds.min[axis][axis] - 1e-10);
                assert!(value <= bounds.max[axis][axis] + 1e-10);
            }
        }
    }
}
