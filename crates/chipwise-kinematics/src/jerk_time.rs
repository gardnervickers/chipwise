//! Machine-profile cycle time for lowered tool-tip motion.
//!
//! Uses a scalar Cartesian path limit and velocity-only lowering durations as
//! feed caps, retaining their linear and rotary rate limits. Rotaries-only
//! retain their nominal time. No rotary jerk, TCP carriage dynamics, or tool
//! change delay beyond the lowered dwell schedule is modeled.

use std::collections::BTreeMap;

use chipwise_feeds::{
    FeedsError,
    cycle_time::jerk::{self, Limits, Segment},
};
use chipwise_geom::Vec3;
use chipwise_toolpath::{CubicSpline, Feed};

use crate::{Joints, Lowered, LoweredItem, MachineModel, TcpMotion, TcpMove};

/// Estimates jerk-limited seconds for a lowered program and a machine profile.
///
/// Returns `None` when the profile does not supply jerk or XYZ accelerations.
/// The minimum configured XYZ acceleration is used as the path acceleration.
/// Pass a positive blending tolerance to estimate rounding or zero for exact
/// path. `native_spline` receives the first flattened move index of each
/// canonical spline. When it returns false, time the existing lowered chords.
pub fn estimate(
    lowered: &Lowered,
    machine: &MachineModel,
    blend_tolerance_mm: f64,
    native_spline: impl Fn(usize) -> bool,
) -> Result<Option<f64>, FeedsError> {
    estimate_with_blending(lowered, machine, |_| blend_tolerance_mm, native_spline)
}

/// Estimate with the modal deviation supplied for each flattened move index.
/// A change in allowance starts a new timing run.
pub fn estimate_with_blending(
    lowered: &Lowered,
    machine: &MachineModel,
    blend_tolerance_mm: impl Fn(usize) -> f64,
    native_spline: impl Fn(usize) -> bool,
) -> Result<Option<f64>, FeedsError> {
    let Some(jerk_mm_s3) = machine.machine().max_jerk_mm_s3 else {
        return Ok(None);
    };
    let Some(acceleration_mm_s2) = machine
        .linear()
        .iter()
        .try_fold(f64::INFINITY, |value, joint| {
            joint.max_acceleration.map(|limit| value.min(limit))
        })
    else {
        return Ok(None);
    };
    let mut timing = Timing {
        machine,
        limits: Limits {
            acceleration_mm_s2,
            jerk_mm_s3,
            deviation_mm: 0.0,
        },
        segments: Vec::new(),
        previous: None,
        seconds: 0.0,
        lowered_end: 0.0,
    };
    let splines: BTreeMap<_, _> = lowered
        .splines
        .iter()
        .map(|spline| ((spline.op, spline.source.span, spline.source.index), spline))
        .collect();
    let mut items = lowered.items.iter().peekable();
    let mut index = 0;
    while let Some(item) = items.next() {
        match item {
            LoweredItem::Move(movement) => {
                timing.set_deviation(blend_tolerance_mm(index))?;
                let key = (movement.op, movement.source.span, movement.source.index);
                if let Some(spline) = splines.get(&key) {
                    let native = native_spline(index);
                    if !native {
                        timing.push_move(movement)?;
                    }
                    let mut last = movement;
                    let mut velocity_only_s = movement.duration_s;
                    while let Some(LoweredItem::Move(next)) = items.peek().copied() {
                        if next.op != movement.op || next.source != movement.source {
                            break;
                        }
                        last = next;
                        items.next();
                        index += 1;
                        if native {
                            velocity_only_s += next.duration_s;
                        } else {
                            timing.set_deviation(blend_tolerance_mm(index))?;
                            timing.push_move(next)?;
                        }
                    }
                    if native {
                        timing.push(
                            movement,
                            last,
                            Geometry::spline(&spline.curve),
                            velocity_only_s,
                        )?;
                    }
                } else {
                    timing.push_move(movement)?;
                }
                index += 1;
            }
            LoweredItem::Cycle(cycle) => {
                timing.set_deviation(blend_tolerance_mm(index))?;
                timing.isolated(&cycle.expanded)?;
                index += cycle.expanded.len();
            }
            LoweredItem::Reposition(reposition) => {
                timing.set_deviation(blend_tolerance_mm(index))?;
                timing.isolated(&reposition.expanded)?;
                index += reposition.expanded.len();
            }
            LoweredItem::Event(_) => timing.flush()?,
        }
    }
    timing.flush()?;
    let total = timing.seconds + (lowered.total_time_s - timing.lowered_end).max(0.0);
    if !total.is_finite() {
        return Err(FeedsError::new(
            "Machine cycle time exceeds the supported range",
        ));
    }
    Ok(Some(total))
}

struct Timing<'a> {
    machine: &'a MachineModel,
    limits: Limits,
    segments: Vec<Segment>,
    previous: Option<&'a TcpMove>,
    seconds: f64,
    lowered_end: f64,
}

impl<'a> Timing<'a> {
    fn set_deviation(&mut self, deviation_mm: f64) -> Result<(), FeedsError> {
        if self.limits.deviation_mm != deviation_mm {
            self.flush()?;
            self.limits.deviation_mm = deviation_mm;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), FeedsError> {
        self.seconds += jerk::estimate(&self.segments, self.limits)?;
        self.segments.clear();
        self.previous = None;
        Ok(())
    }

    fn isolated(&mut self, movements: &'a [TcpMove]) -> Result<(), FeedsError> {
        self.flush()?;
        for movement in movements {
            self.push_move(movement)?;
        }
        self.flush()
    }

    fn push_move(&mut self, movement: &'a TcpMove) -> Result<(), FeedsError> {
        self.push(
            movement,
            movement,
            Geometry::movement(movement),
            movement.duration_s,
        )
    }

    fn push(
        &mut self,
        first: &'a TcpMove,
        last: &'a TcpMove,
        geometry: Geometry,
        velocity_only_s: f64,
    ) -> Result<(), FeedsError> {
        let rapid = first.feed == Feed::Rapid;
        let gap = (first.start_s - self.lowered_end).max(0.0);
        if gap > 0.0
            || self.previous.is_some_and(|previous| {
                previous.op != first.op
                    || previous.tool != first.tool
                    || (previous.feed == Feed::Rapid) != rapid
                    || previous
                        .to
                        .into_iter()
                        .zip(first.from)
                        .any(|(a, b)| (a - b).abs() > 1e-8)
            })
        {
            self.flush()?;
        }
        self.seconds += gap;
        self.lowered_end = last.start_s + last.achievable_duration_s();
        if geometry.length == 0.0 {
            // A pure-rotary block has no Cartesian path to schedule.
            self.flush()?;
            self.seconds += velocity_only_s;
            return Ok(());
        }
        let profile = self.machine.machine();
        let axis_cap = self
            .machine
            .linear()
            .iter()
            .filter_map(|a| a.max_velocity)
            .fold(f64::INFINITY, f64::min);
        let feed_cap = match first.feed {
            Feed::Rapid => profile
                .max_rapid_mm_min
                .map_or(axis_cap, |speed| speed / 60.0),
            Feed::PerMinute(feed) => feed.min(profile.max_feed_mm_min) / 60.0,
            Feed::PerRevolution(feed) => {
                (feed * first.spindle_rpm.unwrap_or(0.0)).min(profile.max_feed_mm_min) / 60.0
            }
        };
        self.segments.push(Segment {
            length_mm: geometry.length,
            speed_mm_s: feed_cap
                .min(axis_cap)
                .min(geometry.length / velocity_only_s),
            tangents: geometry.tangents.map(|tangent| tangent.to_array()),
            curvature_per_mm: geometry.curvature,
            curvature_vector_rate_per_mm2: geometry.curvature_rate,
        });
        self.previous = Some(last);
        Ok(())
    }
}

struct Geometry {
    length: f64,
    tangents: [Vec3; 2],
    curvature: f64,
    curvature_rate: f64,
}

impl Geometry {
    fn movement(movement: &TcpMove) -> Self {
        let from = tip(movement.from);
        let to = tip(movement.to);
        let TcpMotion::Arc {
            center,
            normal,
            sweep,
        } = movement.motion
        else {
            let delta = to - from;
            return Self {
                length: delta.length(),
                tangents: [delta.normalize_or_zero(); 2],
                curvature: 0.0,
                curvature_rate: 0.0,
            };
        };
        let normal = Vec3::from_array(normal);
        let center = Vec3::from_array(center);
        let radial = |point: Vec3| {
            let relative = point - center;
            relative - normal * normal.dot(relative)
        };
        let start = radial(from);
        let end = radial(to);
        let radius = start.length();
        let rise = (to - from).dot(normal);
        let pitch = rise / sweep;
        let scale = radius.hypot(pitch);
        let tangent = |r: Vec3| (normal.cross(r) + normal * pitch).normalize();
        Self {
            length: scale * sweep,
            tangents: [tangent(start), tangent(end)],
            curvature: radius / scale.powi(2),
            curvature_rate: radius / scale.powi(3),
        }
    }

    fn spline(curve: &CubicSpline) -> Self {
        let points = curve.control_points();
        let chord = (points[3] - points[0]).normalize();
        let third = curve.third_derivative();
        let mut curvature: f64 = 0.0;
        let mut curvature_rate: f64 = 0.0;
        // Restrict the derivative control polygons to subintervals to get
        // tighter analytic bounds. The knots are for bounding only: this
        // still times the original mathematical spline as one block.
        const INTERVALS: u32 = 16;
        for i in 0..INTERVALS {
            let a = f64::from(i) / f64::from(INTERVALS);
            let b = f64::from(i + 1) / f64::from(INTERVALS);
            let u = curve.derivative(a);
            let v = curve.derivative(b);
            let derivative = [u, 2.0 * curve.derivative(a.midpoint(b)) - (u + v) * 0.5, v];
            let acceleration = [curve.second_derivative(a), curve.second_derivative(b)];
            let min_speed = derivative
                .iter()
                .map(|d| d.dot(chord))
                .fold(f64::INFINITY, f64::min);
            let max_cross = derivative
                .iter()
                .flat_map(|d| acceleration.map(|a| d.cross(a).length()))
                .fold(0.0, f64::max);
            let max_cross_third = derivative
                .iter()
                .map(|d| d.cross(third).length())
                .fold(0.0, f64::max);
            let max_acceleration = acceleration
                .map(Vec3::length)
                .into_iter()
                .fold(0.0, f64::max);
            let k = max_cross / min_speed.powi(3);
            // For parameter derivatives u, a, b and parameter speed q,
            // |d²T/ds²| <= |u × b| / q⁴ + 3κ|a| / q² + κ².
            let rate = max_cross_third / min_speed.powi(4)
                + 3.0 * k * max_acceleration / min_speed.powi(2)
                + k.powi(2);
            curvature = curvature.max(k);
            curvature_rate = curvature_rate.max(rate);
        }
        Self {
            length: curve.length(),
            tangents: [
                curve.derivative(0.0).normalize(),
                curve.derivative(1.0).normalize(),
            ],
            curvature,
            curvature_rate,
        }
    }
}

fn tip(joints: Joints) -> Vec3 {
    Vec3::new(joints[0], joints[1], joints[2])
}
