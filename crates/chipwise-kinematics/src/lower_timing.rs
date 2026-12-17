//! Shared exact-stop timing for TCP blocks.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::f64::consts::TAU;

use chipwise_tools::RotarySide;

use crate::{Joint, JointName, Joints, Kinematics, Point, add, cross, dot, norm, scale, sub};

use super::TcpMotion;

const ANGLE_TOLERANCE: f64 = 0.5_f64.to_radians();
const POSITION_RESOLUTION: f64 = 0.0001;
const MAX_TCP_SPANS: usize = 65_536;
const EPSILON: f64 = 1e-9;

/// The angular step and the chord error (curvature / (8 * spans²))
/// both limit the spacing of the trace. Near an integer a few rounding
/// errors in an equivalent frame can move one bound across the ceiling.
/// Use the finer grid on both sides so the sampled slopes and their
/// curvature padding agree. Check the unpadded demand against the work
/// limit first: the roundoff allowance alone must never refuse a path.
fn trace_spans(angle: f64, curvature: f64) -> Option<usize> {
    if !angle.is_finite() || !curvature.is_finite() || curvature < 0.0 {
        return None;
    }
    let required = (angle / ANGLE_TOLERANCE).max((curvature / (8.0 * POSITION_RESOLUTION)).sqrt());
    if required > MAX_TCP_SPANS as f64 {
        return None;
    }
    let padded = required * (1.0 + 32.0 * f64::EPSILON);
    Some((padded.ceil() as usize).clamp(1, MAX_TCP_SPANS))
}

/// One straight, circular or helical TCP interpolation in program coordinates.
pub struct TcpPath {
    from: Joints,
    to: Joints,
    arc: Option<ArcGeometry>,
}

impl TcpPath {
    /// Construct a path between tip positions and physical rotary commands.
    pub fn new(from: Joints, to: Joints, motion: TcpMotion) -> Self {
        let arc = match motion {
            TcpMotion::Arc {
                center,
                normal,
                sweep,
            } => Some(ArcGeometry::new(xyz(from), xyz(to), center, normal, sweep)),
            TcpMotion::Rapid | TcpMotion::Linear => None,
        };
        Self { from, to, arc }
    }

    /// G94 distance in millimetres, or Euclidean degrees for a rotary-only move.
    pub fn commanded_distance(&self) -> f64 {
        let length = self.arc.map_or_else(
            || norm(sub(xyz(self.to), xyz(self.from))),
            ArcGeometry::length,
        );
        if length == 0.0 {
            norm(std::array::from_fn(|i| self.to[i + 3] - self.from[i + 3]))
        } else {
            length
        }
    }

    /// Speed and curvature bounds for direct joint-space interpolation.
    pub fn joint_derivatives(&self, joint: JointName) -> (f64, f64) {
        let i = joint.index();
        let delta = (self.to[i] - self.from[i]).abs();
        match self.arc {
            Some(arc) if !joint.is_rotary() && arc.normal[i].abs() <= 0.5 => {
                (arc.radial_speed(), arc.curvature())
            }
            _ => (delta, 0.0),
        }
    }

    fn joints_at(&self, f: f64) -> Joints {
        if f == 0.0 {
            return self.from;
        }
        if f == 1.0 {
            return self.to;
        }
        let mut commanded = std::array::from_fn(|i| lerp(self.from[i], self.to[i], f));
        if let Some(arc) = self.arc {
            commanded[..3].copy_from_slice(&arc.point(f));
        }
        commanded
    }

    fn axis_span(&self, axis: &chipwise_tools::RotaryAxis) -> f64 {
        JointName::parse(&axis.name).map_or(0.0, |joint| {
            let i = joint.index();
            (self.to[i] - self.from[i]).abs().to_radians()
        })
    }
    fn program_bounds(&self, arc: Option<ArcGeometry>, first: f64, last: f64) -> PathBounds {
        if let Some(arc) = arc {
            PathBounds {
                radius: norm(arc.center) + arc.radius_between(first, last) + arc.rise.abs() * last,
                speed: arc.speed_at(first).max(arc.speed_at(last)),
                curvature: arc.curvature_between(first, last),
            }
        } else {
            let from = xyz(self.from);
            let delta = sub(xyz(self.to), from);
            PathBounds {
                radius: norm(add(from, scale(delta, first)))
                    .max(norm(add(from, scale(delta, last)))),
                speed: norm(delta),
                curvature: 0.0,
            }
        }
    }

    fn head_bounds(&self, machine: &dyn Kinematics, gauge_length: f64) -> PathBounds {
        let mut head = PathBounds::default();
        for axis in machine
            .rotary()
            .iter()
            .filter(|axis| axis.moves == RotarySide::Head)
        {
            if head.radius == 0.0 {
                head.radius = gauge_length;
            }
            head.rotate_about(axis.center, self.axis_span(axis));
        }
        if head.radius > 0.0 {
            head.radius += gauge_length;
        }
        head
    }

    /// Bound physical joint derivatives and record sampled range and singularity.
    ///
    /// Offsets are the difference between machine and programmed coordinates
    /// at each endpoint. A constant offset changes position without changing rate.
    /// Returns `None` for invalid coordinates, excessive work or cancellation.
    pub fn trace(
        &self,
        machine: &dyn Kinematics,
        gauge_length: f64,
        offsets: [Joints; 2],
        canceled: impl Fn() -> bool,
    ) -> Option<TcpTrace> {
        self.trace_path(
            machine,
            gauge_length,
            offsets,
            self.program_bounds(self.arc, 0.0, 1.0),
            |f| self.joints_at(f),
            canceled,
        )
    }

    /// Trace a supplied tip curve with these endpoints and affine rotary commands.
    ///
    /// `bounds` must enclose the tip curve and its derivatives over `[0, 1]`.
    pub fn trace_with_tip_curve(
        &self,
        machine: &dyn Kinematics,
        gauge_length: f64,
        offsets: [Joints; 2],
        bounds: PathBounds,
        tip_at: impl Fn(f64) -> Point,
        canceled: impl Fn() -> bool,
    ) -> Option<TcpTrace> {
        self.trace_path(
            machine,
            gauge_length,
            offsets,
            bounds,
            |f| {
                let mut commanded = self.joints_at(f);
                if f > 0.0 && f < 1.0 {
                    commanded[..3].copy_from_slice(&tip_at(f));
                }
                commanded
            },
            canceled,
        )
    }

    fn trace_path(
        &self,
        machine: &dyn Kinematics,
        gauge_length: f64,
        offsets: [Joints; 2],
        mut bounds: PathBounds,
        joints_at: impl Fn(f64) -> Joints,
        canceled: impl Fn() -> bool,
    ) -> Option<TcpTrace> {
        let frame = machine.work_from_part();
        bounds.radius += norm([frame[3], frame[7], frame[11]]);
        for axis in machine
            .rotary()
            .iter()
            .filter(|axis| axis.moves == RotarySide::Table)
        {
            bounds.rotate_about(axis.center, self.axis_span(axis));
        }
        bounds.add_offset(self.head_bounds(machine, gauge_length));
        if !bounds.curvature.is_finite() || !bounds.speed.is_finite() {
            return None;
        }
        let angle = machine
            .rotary()
            .iter()
            .map(|axis| self.axis_span(axis))
            .sum::<f64>()
            + self.arc.map_or(0.0, |arc| arc.sweep.abs());
        let spans = trace_spans(angle, bounds.curvature)?;
        let step = (spans as f64).recip();
        let [offset_from, offset_to] = offsets;
        let at = |f| {
            let commanded = joints_at(f);
            let inverse = machine.joints_for_tip(xyz(commanded), commanded, gauge_length);
            let position: Joints = std::array::from_fn(|i| {
                if i < 3 {
                    inverse[i] + lerp(offset_from[i], offset_to[i], f)
                } else {
                    commanded[i] + lerp(offset_from[i], offset_to[i], f)
                }
            });
            position
                .into_iter()
                .all(f64::is_finite)
                .then(|| (position, machine.rotary_singular(commanded)))
        };
        let (mut previous, initial_singular) = at(0.0)?;
        let mut trace = TcpTrace {
            ranges: previous.map(|position| ((position, 0.0), (position, 0.0))),
            velocity: [(0.0, 0.0); 6],
            speed: [0.0; 6],
            curvature: [0.0; 6],
            first_singular: initial_singular.then_some(0.0),
            ends_singular: initial_singular,
        };
        for i in 1..=spans {
            if i % 256 == 0 && canceled() {
                return None;
            }
            let f = i as f64 / spans as f64;
            let (joints, singular) = at(f)?;
            if singular {
                trace.first_singular.get_or_insert(f);
            }
            trace.ends_singular = singular;
            for axis in 0..6 {
                let value = joints[axis];
                let (lo, hi) = &mut trace.ranges[axis];
                if value < lo.0 {
                    *lo = (value, f);
                }
                if value > hi.0 {
                    *hi = (value, f);
                }
                let speed = if axis < 3 {
                    (value - previous[axis]).abs() / step
                } else {
                    // The rotary commands are affine in progress. Use their
                    // endpoint delta to avoid cancellation near large windings.
                    ((self.to[axis] - self.from[axis]) + (offset_to[axis] - offset_from[axis]))
                        .abs()
                };
                if speed > trace.velocity[axis].0 {
                    trace.velocity[axis] = (speed, f - step * 0.5);
                }
            }
            previous = joints;
        }
        for axis in 0..6 {
            // The derivative of a chord is the mean derivative over the span.
            // A Lipschitz derivative differs from that mean by at most M h/2.
            let curvature = if axis < 3 { bounds.curvature } else { 0.0 };
            trace.curvature[axis] = curvature;
            trace.speed[axis] = trace.velocity[axis].0 + curvature * step * 0.5;
        }
        Some(trace)
    }
}

/// Bounds on a path and its first and second derivatives.
#[derive(Default)]
pub struct PathBounds {
    /// Maximum distance from the origin.
    pub radius: f64,
    /// Maximum speed per unit progress.
    pub speed: f64,
    /// Maximum second derivative with respect to progress.
    pub curvature: f64,
}

impl PathBounds {
    /// Sum bounds for the addition of two paths.
    pub fn add_offset(&mut self, offset: Self) {
        self.radius += offset.radius;
        self.speed += offset.speed;
        self.curvature += offset.curvature;
    }

    /// Transform the bounds by a pivoted rotation at constant progress rate.
    pub fn rotate_about(&mut self, center: Point, omega: f64) {
        // Norm bounds hold for either sign, with a fixed pivot and a constant
        // rate in path fraction. A transformed point has acceleration terms
        // from its input, Coriolis motion, and its own centripetal motion.
        let center = norm(center);
        let lever = self.radius + center;
        self.curvature += 2.0 * omega * self.speed + omega * omega * lever;
        self.speed += omega * lever;
        self.radius += 2.0 * center;
    }
}

/// Physical derivative bounds for a TCP block, indexed by XYZABC slot.
pub struct TcpTrace {
    /// Sampled extrema, each with its progress witness.
    pub ranges: [((f64, f64), (f64, f64)); 6],
    /// Maximum observed secant magnitude and its progress witness.
    pub velocity: [(f64, f64); 6],
    /// Upper bound on the derivative magnitude.
    pub speed: [f64; 6],
    /// Upper bound on the second derivative magnitude.
    pub curvature: [f64; 6],
    /// First sampled singularity, if any.
    pub first_singular: Option<f64>,
    /// Whether the last sample is near a singularity.
    pub ends_singular: bool,
}

impl TcpTrace {
    /// Highest commanded progress per second permitted by all joint velocity bounds.
    pub fn velocity_limit(&self, machine: &dyn Kinematics) -> f64 {
        machine
            .joints()
            .iter()
            .filter_map(|joint| {
                let speed = self.speed[joint.name.index()];
                joint
                    .max_velocity
                    .filter(|_| speed > 0.0)
                    .map(|limit| limit / speed)
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// Joint warnings established by the sampled secants at the requested speed.
    pub fn velocity_warnings<'a>(
        &'a self,
        machine: &'a dyn Kinematics,
        fraction_rate: f64,
    ) -> impl Iterator<Item = JointVelocity> + 'a {
        machine.joints().iter().filter_map(move |joint| {
            let limit = joint.max_velocity?;
            let (derivative, fraction) = self.velocity[joint.name.index()];
            let requested = derivative * fraction_rate;
            (requested > limit + EPSILON).then_some(JointVelocity {
                joint: joint.name,
                requested,
                limit,
                fraction,
            })
        })
    }
}

/// A joint velocity violation observed along the command.
pub struct JointVelocity {
    /// Physical joint.
    pub joint: JointName,
    /// Requested velocity in mm/s or degrees/s.
    pub requested: f64,
    /// Configured velocity limit in the same units.
    pub limit: f64,
    /// Witness in block progress.
    pub fraction: f64,
}

/// Limits on speed and acceleration through a unit of block progress.
pub struct Rates {
    /// Maximum progress per second.
    pub max_fraction_velocity: f64,
    /// Maximum progress per second squared.
    pub max_fraction_acceleration: f64,
    /// All moving joints have specified acceleration.
    pub accel_known: bool,
}

impl Default for Rates {
    fn default() -> Self {
        Self {
            max_fraction_velocity: f64::INFINITY,
            max_fraction_acceleration: f64::INFINITY,
            accel_known: true,
        }
    }
}

impl Rates {
    /// Intersect the current progress limits with one joint's limits.
    pub fn constrain(&mut self, joint: Joint, speed: f64, curvature: f64) {
        if speed == 0.0 {
            return;
        }
        if let Some(limit) = joint.max_velocity {
            self.max_fraction_velocity = self.max_fraction_velocity.min(limit / speed);
        }
        if let Some(acceleration) = joint.max_acceleration {
            // For unit progress, peak² <= ramp acceleration (both ramps
            // together cover at most one block). Joint acceleration is
            // bounded by speed * ramp + curvature * peak². Thus a ramp
            // of limit / (speed + curvature) suffices, continuously down
            // to a straight path. For curvature above speed the separate
            // peak cap below already pays for half the limit, leaving
            // the other half for the ramp.
            let ramp = acceleration / (speed + curvature.min(speed));
            self.max_fraction_acceleration = self.max_fraction_acceleration.min(ramp);
            if curvature > 0.0 {
                // Also applies when another joint lacks acceleration
                // data and the block falls back to a linear profile.
                let peak = (0.5 * acceleration / curvature).sqrt();
                self.max_fraction_velocity = self.max_fraction_velocity.min(peak);
            }
        } else {
            self.accel_known = false;
        }
    }

    /// Build the fastest exact-stop profile at or below the requested progress rate.
    pub fn profile(&self, requested: f64) -> Profile {
        let velocity = self.max_fraction_velocity.min(requested);
        if self.accel_known && self.max_fraction_acceleration.is_finite() {
            Profile::trapezoid(velocity, self.max_fraction_acceleration)
        } else {
            Profile::Linear {
                duration: velocity.recip(),
            }
        }
    }
}

fn xyz(joints: Joints) -> Point {
    [joints[0], joints[1], joints[2]]
}

fn lerp(from: f64, to: f64, f: f64) -> f64 {
    from + (to - from) * f
}

/// Progress through one exact-stop block.
#[derive(Clone, Copy, Debug)]
pub enum Profile {
    /// Constant speed fallback when joint acceleration is unavailable.
    Linear {
        /// Duration in seconds.
        duration: f64,
    },
    /// Symmetric acceleration and deceleration with an optional cruise.
    Trapezoid {
        /// Progress per second squared on the ramp.
        acceleration: f64,
        /// Progress at the end of the first ramp.
        ramp_fraction: f64,
        /// Maximum progress per second.
        peak_speed: f64,
        /// Duration in seconds.
        duration: f64,
    },
}

impl Profile {
    /// Construct a unit-distance exact-stop profile.
    pub fn trapezoid(velocity: f64, acceleration: f64) -> Self {
        let peak_speed = velocity.min(acceleration.sqrt());
        let ramp_fraction = 0.5 * (peak_speed / acceleration) * peak_speed;
        let duration = (1.0 + 2.0 * ramp_fraction) / peak_speed;
        Self::Trapezoid {
            acceleration,
            ramp_fraction,
            peak_speed,
            duration,
        }
    }

    /// Total duration in seconds.
    pub fn duration(self) -> f64 {
        match self {
            Self::Linear { duration } | Self::Trapezoid { duration, .. } => duration,
        }
    }

    /// Reconstruct the exact-stop profile for a longer block time. Keep
    /// the available acceleration, as in [Rates::profile]. Scaling the
    /// fastest triangle in time would assume a lower acceleration and
    /// could report nearly twice the intended cruise speed.
    pub fn slow_to(self, requested: f64) -> Self {
        if requested <= self.duration() {
            return self;
        }
        match self {
            Self::Linear { .. } => Self::Linear {
                duration: requested,
            },
            Self::Trapezoid { acceleration, .. } => {
                // For unit travel T = 1/v + v/a. Use the smaller root
                // (v <= sqrt(a)), rationalized for long cruise intervals.
                let ratio = (2.0 / acceleration.sqrt()) / requested;
                let peak_speed = (2.0 / requested) / (1.0 + (1.0 - ratio * ratio).max(0.).sqrt());
                Self::Trapezoid {
                    acceleration,
                    ramp_fraction: 0.5 * (peak_speed / acceleration) * peak_speed,
                    peak_speed,
                    duration: requested,
                }
            }
        }
    }

    /// Peak progress per second.
    pub fn peak_speed(self) -> f64 {
        match self {
            Self::Linear { duration } => duration.recip(),
            Self::Trapezoid { peak_speed, .. } => peak_speed,
        }
    }

    /// Progress at the end of the initial acceleration ramp.
    pub fn ramp_fraction(self) -> f64 {
        match self {
            Self::Linear { .. } => 0.0,
            Self::Trapezoid { ramp_fraction, .. } => ramp_fraction,
        }
    }

    /// Progress per second at the given fraction.
    pub fn speed_at(self, f: f64) -> f64 {
        match self {
            Self::Linear { duration } => duration.recip(),
            Self::Trapezoid {
                acceleration,
                ramp_fraction,
                peak_speed,
                ..
            } => {
                let ramp_progress = f.min(1.0 - f);
                if ramp_progress < ramp_fraction {
                    (2.0 * ramp_progress * acceleration).sqrt()
                } else {
                    peak_speed
                }
            }
        }
    }

    /// Elapsed time at the given fraction.
    pub fn time_at(self, f: f64) -> f64 {
        match self {
            Self::Linear { duration } => f * duration,
            Self::Trapezoid {
                acceleration,
                ramp_fraction,
                peak_speed,
                duration,
            } => {
                if f < ramp_fraction {
                    (2.0 * f / acceleration).sqrt()
                } else if f > 1.0 - ramp_fraction {
                    duration - (2.0 * (1.0 - f) / acceleration).sqrt()
                } else {
                    (f + ramp_fraction) / peak_speed
                }
            }
        }
    }
}

/// Arc geometry, including a controller-rounded change in endpoint radius.
#[derive(Clone, Copy)]
pub struct ArcGeometry {
    /// Arc centre in the start plane.
    pub center: Point,
    /// Unit normal.
    pub normal: Point,
    start_radial: Point,
    start_perpendicular: Point,
    radius0: f64,
    radius1: f64,
    /// Axial travel in millimetres.
    pub rise: f64,
    /// Signed sweep in radians.
    pub sweep: f64,
}

impl ArcGeometry {
    /// Whether the two endpoint radii agree exactly.
    pub fn constant_radius(self) -> bool {
        self.radius0 == self.radius1
    }

    /// Construct an arc or helix from controller coordinates.
    pub fn new(start: Point, end: Point, center: Point, normal: Point, sweep: f64) -> Self {
        let normal = scale(normal, norm(normal).recip());
        let start_delta = sub(start, center);
        let end_delta = sub(end, center);
        let rise = dot(sub(end, start), normal);
        let center = add(center, scale(normal, dot(start_delta, normal)));
        let start_radial = sub(start_delta, scale(normal, dot(start_delta, normal)));
        let radius0 = norm(start_radial);
        let radius1 = norm(sub(end_delta, scale(normal, dot(end_delta, normal))));
        let start_radial = scale(start_radial, radius0.recip());
        Self {
            center,
            normal,
            start_radial,
            start_perpendicular: cross(normal, start_radial),
            radius0,
            radius1,
            rise,
            sweep,
        }
    }

    fn radial(self, f: f64) -> (Point, Point) {
        let (sin, cos) = chipwise_trig::sin_cos(f * self.sweep);
        (
            add(
                scale(self.start_radial, cos),
                scale(self.start_perpendicular, sin),
            ),
            add(
                scale(self.start_radial, -sin),
                scale(self.start_perpendicular, cos),
            ),
        )
    }

    /// Position at a fraction of the signed sweep.
    pub fn point(self, f: f64) -> Point {
        let (radial, _) = self.radial(f);
        add(
            self.center,
            add(
                scale(radial, lerp(self.radius0, self.radius1, f)),
                scale(self.normal, f * self.rise),
            ),
        )
    }

    /// Tip derivative with respect to path progress.
    pub fn velocity(self, f: f64) -> Point {
        let (radial, tangent) = self.radial(f);
        let radial = scale(radial, self.radius1 - self.radius0);
        let angular = scale(tangent, lerp(self.radius0, self.radius1, f) * self.sweep);
        add(add(radial, angular), scale(self.normal, self.rise))
    }

    /// Tip speed per unit progress.
    pub fn speed_at(self, f: f64) -> f64 {
        chipwise_trig::hypot(
            lerp(self.radius0, self.radius1, f) * self.sweep,
            chipwise_trig::hypot(self.radius1 - self.radius0, self.rise),
        )
    }

    /// Maximum transverse speed per unit progress.
    pub fn radial_speed(self) -> f64 {
        chipwise_trig::hypot(
            self.radius0.max(self.radius1) * self.sweep,
            self.radius1 - self.radius0,
        )
    }

    /// Bound on tip second derivative with respect to progress.
    pub fn curvature(self) -> f64 {
        self.curvature_between(0.0, 1.0)
    }

    /// Maximum radius over a range of progress.
    pub fn radius_between(self, first: f64, last: f64) -> f64 {
        lerp(self.radius0, self.radius1, first).max(lerp(self.radius0, self.radius1, last))
    }

    /// Bound on the second derivative over a range of progress.
    pub fn curvature_between(self, first: f64, last: f64) -> f64 {
        (chipwise_trig::hypot(
            2.0 * (self.radius1 - self.radius0),
            self.radius_between(first, last) * self.sweep,
        )) * self.sweep.abs()
    }

    /// Integrated tip distance using three-point Gaussian quadrature.
    pub fn length(self) -> f64 {
        let offset = (3.0_f64 / 5.0).sqrt() / 2.0;
        self.speed_at(0.5 - offset) * (5.0 / 18.0)
            + self.speed_at(0.5) * (4.0 / 9.0)
            + self.speed_at(0.5 + offset) * (5.0 / 18.0)
    }

    /// Minimum and maximum XYZ coordinate with progress witnesses, if the slot exists.
    pub fn range(self, i: usize) -> Option<((f64, f64), (f64, f64))> {
        if i >= 3 {
            return None;
        }
        // At matching angles the outer turn controls both sides' extrema.
        // For a near-arc spiral only inspect the outer revolution and the
        // exact endpoints (the latter are merged by the caller).
        let span = (TAU / self.sweep.abs()).min(1.0);
        let (start, end) = if self.radius0 > self.radius1 {
            (0.0, span)
        } else {
            (1.0 - span, 1.0)
        };
        let mut lo = (self.point(start)[i], start);
        let mut hi = lo;
        for step in 0..8 {
            let left = lerp(start, end, f64::from(step) / 8.0);
            let right = lerp(start, end, f64::from(step + 1) / 8.0);
            let left_slope = self.velocity(left)[i];
            let right_slope = self.velocity(right)[i];
            let f = if left_slope * right_slope < 0.0 {
                let mut a = left;
                let mut b = right;
                for _ in 0..40 {
                    let middle = a.midpoint(b);
                    if self.velocity(middle)[i] * left_slope > 0.0 {
                        a = middle;
                    } else {
                        b = middle;
                    }
                }
                a.midpoint(b)
            } else {
                right
            };
            for f in [f, right] {
                let p = self.point(f)[i];
                if p < lo.0 {
                    lo = (p, f);
                }
                if p > hi.0 {
                    hi = (p, f);
                }
            }
        }
        Some((lo, hi))
    }
}

#[cfg(test)]
mod rate_tests {
    use super::*;

    fn joint(name: JointName, limit: f64) -> Joint {
        Joint {
            max_acceleration: Some(limit),
            ..Joint::new(name)
        }
    }

    #[test]
    fn trace_grid_is_stable_and_conservative_at_both_subdivision_boundaries() {
        let angle = std::f64::consts::FRAC_PI_2;
        // A quadratic tip path whose bound alone requires 25 spans.
        let curvature = 8.0 * POSITION_RESOLUTION * 25.0_f64.powi(2);
        for scale in [1.0 - f64::EPSILON, 1.0, 1.0 + f64::EPSILON] {
            assert_eq!(trace_spans(angle * scale, 0.0), Some(181));
            assert_eq!(trace_spans(0.0, curvature * scale * scale), Some(26));
        }
        assert_eq!(trace_spans(0.0, 0.0), Some(1));
        assert_eq!(trace_spans(angle * 0.999, curvature), Some(180));
        let limit = ANGLE_TOLERANCE * MAX_TCP_SPANS as f64;
        assert_eq!(trace_spans(limit, 0.0), Some(MAX_TCP_SPANS));
        assert_eq!(trace_spans(limit.next_up(), 0.0), None);
        assert_eq!(trace_spans(f64::NAN, 0.0), None);
    }

    #[test]
    fn exact_stop_is_continuous_at_zero_curvature_and_the_budget_transition() {
        let duration = |curvature| {
            let mut rates = Rates::default();
            rates.constrain(joint(JointName::Z, 1000.0), 0.006, curvature);
            rates.profile(f64::INFINITY).duration()
        };
        let straight = duration(0.0);
        assert!((straight - 2.0 * (0.006_f64 / 1000.0).sqrt()).abs() < 1e-14);
        for boundary in [0.0, 0.006] {
            let left = duration((boundary - 1e-15_f64).max(0.0));
            let right = duration(boundary + 1e-15);
            assert!((right - left).abs() < 1e-14, "{left} vs {right}");
        }
    }

    #[test]
    fn mixed_axes_respect_combined_ramp_and_curvature_at_any_feed() {
        for bend in [0.0, 1e-12, 0.2, 0.99, 1.0, 1.01, 4.0, 1e6] {
            let axes = [
                (joint(JointName::X, 300.0), 12.0, 12.0 * bend),
                (joint(JointName::A, 900.0), 24.0, 8.0),
            ];
            let mut rates = Rates::default();
            for (axis, speed, curvature) in axes {
                rates.constrain(axis, speed, curvature);
            }
            for feed in [0.01, 3.0, f64::INFINITY] {
                let profile = rates.profile(feed);
                let Profile::Trapezoid { acceleration, .. } = profile else {
                    panic!("expected exact stop");
                };
                let peak = profile.peak_speed();
                assert!(peak <= feed);
                for (axis, speed, curvature) in axes {
                    let demand = speed * acceleration + curvature * peak * peak;
                    assert!(demand <= axis.max_acceleration.unwrap() + 1e-10);
                }
            }
        }
    }

    #[test]
    fn missing_acceleration_retains_the_curved_joint_speed_limit() {
        let mut rates = Rates::default();
        rates.constrain(joint(JointName::A, 800.0), 12.0, 100.0);
        rates.constrain(Joint::new(JointName::Y), 1.0, 0.0);
        let profile = rates.profile(f64::INFINITY);
        assert!(matches!(profile, Profile::Linear { .. }));
        assert_eq!(profile.peak_speed(), 2.0);
    }

    #[test]
    fn inverse_time_recovers_feed_limited_ramps_from_duration_alone() {
        for velocity in [1., 4., f64::INFINITY] {
            let rates = Rates {
                max_fraction_velocity: velocity,
                max_fraction_acceleration: 16.,
                accel_known: true,
            };
            let fastest = rates.profile(f64::INFINITY);
            for requested in [0.0001, 0.25, 1., 3.9, 4., 10.] {
                let planned = rates.profile(requested);
                let replay = fastest.slow_to(planned.duration());
                assert_eq!(replay.duration(), planned.duration());
                assert!((replay.peak_speed() - planned.peak_speed()).abs() < 1e-12);
                for f in [0., 0.01, 0.25, 0.5, 0.9, 1.] {
                    assert!((replay.time_at(f) - planned.time_at(f)).abs() < 1e-10);
                }
            }
            assert_eq!(fastest.slow_to(0.001).duration(), fastest.duration());
        }
        let fallback = Profile::Linear { duration: 0.1 }.slow_to(2.);
        assert_eq!(fallback.speed_at(0.75), 0.5);
    }
}
