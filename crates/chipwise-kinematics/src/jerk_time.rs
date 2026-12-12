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
/// Each move's deviation applies to the corner where it ends.
pub fn estimate_with_blending(
    lowered: &Lowered,
    machine: &MachineModel,
    blend_tolerance_mm: impl Fn(usize) -> f64,
    native_spline: impl Fn(usize) -> bool,
) -> Result<Option<f64>, FeedsError> {
    Ok(move_times(lowered, machine, blend_tolerance_mm, native_spline)?.map(|times| times.total_s))
}

/// Jerk-limited seconds attributed to each flattened move.
#[derive(Debug, Clone, PartialEq)]
pub struct MoveTimes {
    /// Motion seconds per flattened move index. A native spline's time is
    /// carried by its first move.
    pub moves: Vec<f64>,
    /// Program seconds, adding dwells and other gaps in the lowered timeline.
    pub total_s: f64,
}

/// [estimate_with_blending], keeping each move's share of the time.
pub fn move_times(
    lowered: &Lowered,
    machine: &MachineModel,
    blend_tolerance_mm: impl Fn(usize) -> f64,
    native_spline: impl Fn(usize) -> bool,
) -> Result<Option<MoveTimes>, FeedsError> {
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
    let count = lowered
        .items
        .iter()
        .map(|item| match item {
            LoweredItem::Move(_) => 1,
            LoweredItem::Cycle(cycle) => cycle.expanded.len(),
            LoweredItem::Reposition(reposition) => reposition.expanded.len(),
            LoweredItem::Event(_) => 0,
        })
        .sum();
    let mut timing = Timing {
        machine,
        limits: Limits {
            acceleration_mm_s2,
            jerk_mm_s3,
            deviation_mm: 0.0,
        },
        segments: Vec::new(),
        owners: Vec::new(),
        moves: vec![0.0; count],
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
                let key = (movement.op, movement.source.span, movement.source.index);
                if let Some(spline) = splines.get(&key) {
                    let native = native_spline(index);
                    if !native {
                        timing.push_move(movement, index, blend_tolerance_mm(index))?;
                    }
                    let first = index;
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
                            timing.push_move(next, index, blend_tolerance_mm(index))?;
                        }
                    }
                    if native {
                        timing.push(
                            movement,
                            last,
                            Geometry::spline(&spline.curve),
                            velocity_only_s,
                            first,
                            blend_tolerance_mm(index),
                        )?;
                    }
                } else {
                    timing.push_move(movement, index, blend_tolerance_mm(index))?;
                }
                index += 1;
            }
            LoweredItem::Cycle(cycle) => {
                timing.isolated(&cycle.expanded, index, &blend_tolerance_mm)?;
                index += cycle.expanded.len();
            }
            LoweredItem::Reposition(reposition) => {
                timing.isolated(&reposition.expanded, index, &blend_tolerance_mm)?;
                index += reposition.expanded.len();
            }
            LoweredItem::Event(_) => timing.flush()?,
        }
    }
    timing.flush()?;
    let total_s = timing.seconds + (lowered.total_time_s - timing.lowered_end).max(0.0);
    if !total_s.is_finite() {
        return Err(FeedsError::new(
            "Machine cycle time exceeds the supported range",
        ));
    }
    Ok(Some(MoveTimes {
        moves: timing.moves,
        total_s,
    }))
}

struct Timing<'a> {
    machine: &'a MachineModel,
    limits: Limits,
    segments: Vec<Segment>,
    /// Flattened move index and end deviation for each pending segment.
    owners: Vec<(usize, f64)>,
    moves: Vec<f64>,
    previous: Option<&'a TcpMove>,
    seconds: f64,
    lowered_end: f64,
}

impl<'a> Timing<'a> {
    fn flush(&mut self) -> Result<(), FeedsError> {
        let owners = &self.owners;
        let durations = jerk::durations(&self.segments, self.limits, |i| owners[i].1)?;
        for ((index, _), seconds) in owners.iter().zip(durations) {
            self.moves[*index] += seconds;
            self.seconds += seconds;
        }
        self.segments.clear();
        self.owners.clear();
        self.previous = None;
        Ok(())
    }

    fn isolated(
        &mut self,
        movements: &'a [TcpMove],
        first: usize,
        deviation: impl Fn(usize) -> f64,
    ) -> Result<(), FeedsError> {
        self.flush()?;
        for (offset, movement) in movements.iter().enumerate() {
            self.push_move(movement, first + offset, deviation(first + offset))?;
        }
        self.flush()
    }

    fn push_move(
        &mut self,
        movement: &'a TcpMove,
        index: usize,
        deviation_mm: f64,
    ) -> Result<(), FeedsError> {
        self.push(
            movement,
            movement,
            Geometry::movement(movement),
            movement.duration_s,
            index,
            deviation_mm,
        )
    }

    fn push(
        &mut self,
        first: &'a TcpMove,
        last: &'a TcpMove,
        geometry: Geometry,
        velocity_only_s: f64,
        index: usize,
        deviation_mm: f64,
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
            self.moves[index] += velocity_only_s;
            return Ok(());
        }
        self.segments.push(Segment {
            length_mm: geometry.length,
            speed_mm_s: speed_cap(
                self.machine,
                first.feed,
                first.spindle_rpm,
                joint_speed_cap(self.machine, None),
            )
            .min(geometry.length / velocity_only_s),
            tangents: geometry.tangents.map(|tangent| tangent.to_array()),
            curvature_per_mm: geometry.curvature,
            curvature_vector_rate_per_mm2: geometry.curvature_rate,
        });
        if deviation_mm.is_nan() || deviation_mm < 0.0 {
            return Err(FeedsError::new("Expected nonnegative blend tolerance"));
        }
        self.owners.push((index, deviation_mm));
        self.previous = Some(last);
        Ok(())
    }
}

/// Path speed limit in mm/s for a feed: the commanded rate within the
/// profile's feed or rapid limit and the linear joints' `axis_cap`.
fn speed_cap(machine: &MachineModel, feed: Feed, spindle_rpm: Option<f64>, axis_cap: f64) -> f64 {
    let profile = machine.machine();
    let feed_cap = match feed {
        Feed::Rapid => profile
            .max_rapid_mm_min
            .map_or(axis_cap, |speed| speed / 60.0),
        Feed::PerMinute(feed) => feed.min(profile.max_feed_mm_min) / 60.0,
        Feed::PerRevolution(feed) => {
            (feed * spindle_rpm.unwrap_or(0.0)).min(profile.max_feed_mm_min) / 60.0
        }
    };
    feed_cap.min(axis_cap)
}

/// The fastest path speed in mm/s at which no linear joint exceeds its
/// velocity. Along a unit direction in linear joint coordinates each joint
/// limits its share of the motion. Without one the slowest joint limits
/// every direction, as in some rigid frame that direction loads it fully.
fn joint_speed_cap(machine: &MachineModel, direction: Option<Vec3>) -> f64 {
    machine
        .linear()
        .iter()
        .filter_map(|joint| {
            let share = direction.map_or(1.0, |d| d[joint.name.index()].abs());
            joint
                .max_velocity
                .filter(|_| share > 0.0)
                .map(|v| v / share)
        })
        .fold(f64::INFINITY, f64::min)
}

/// Jerk-limited seconds to run straight legs as one path from rest to rest,
/// each corner rounded by at most `deviation_mm` (zero for exact path).
///
/// For comparing candidate motions before lowering, such as a retrace
/// against a lift. Each leg is `(from, to, feed)` in mm. With `joint_frame`
/// the legs are linear joint positions, and each joint caps a leg by its
/// share of the motion. Otherwise they are tip positions in any rigid frame
/// and the slowest joint caps every direction. Returns `None` when the
/// profile does not supply jerk or XYZ accelerations.
pub fn polyline_seconds(
    machine: &MachineModel,
    legs: &[([f64; 3], [f64; 3], Feed)],
    deviation_mm: f64,
    joint_frame: bool,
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
    let segments: Vec<_> = legs
        .iter()
        .filter_map(|&(from, to, feed)| {
            let delta = Vec3::from_array(to) - Vec3::from_array(from);
            let length = delta.length();
            (length > 0.0).then(|| {
                let tangent = delta / length;
                let axis_cap = joint_speed_cap(machine, joint_frame.then_some(tangent));
                Segment {
                    length_mm: length,
                    speed_mm_s: speed_cap(machine, feed, None, axis_cap),
                    tangents: [tangent.to_array(); 2],
                    curvature_per_mm: 0.0,
                    curvature_vector_rate_per_mm2: 0.0,
                }
            })
        })
        .collect();
    // An unbounded controller has infinite deviation at each corner.
    // The per-corner API handles this just as it does for lowered moves.
    jerk::durations(
        &segments,
        Limits {
            acceleration_mm_s2,
            jerk_mm_s3,
            deviation_mm: 0.0,
        },
        |_| deviation_mm,
    )
    .map(|times| Some(times.into_iter().sum()))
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
        let scale = chipwise_trig::hypot(radius, pitch);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polyline_corners_cost_less_when_blended() {
        let machine = crate::profiles::named("xyz").unwrap();
        let feed = Feed::PerMinute(3000.0);
        let lift = [
            ([0.0, 0.0, 0.0], [0.0, 0.0, 5.0], feed),
            ([0.0, 0.0, 5.0], [20.0, 0.0, 5.0], Feed::Rapid),
            ([20.0, 0.0, 5.0], [20.0, 0.0, 0.0], feed),
        ];
        let exact = polyline_seconds(&machine, &lift, 0.0, false)
            .unwrap()
            .unwrap();
        let blended = polyline_seconds(&machine, &lift, 0.05, false)
            .unwrap()
            .unwrap();
        assert!(0.0 < blended && blended < exact, "{blended} {exact}");
        // Collinear legs run through without stopping.
        let straight = [
            ([0.0; 3], [10.0, 0.0, 0.0], feed),
            ([10.0, 0.0, 0.0], [20.0, 0.0, 0.0], feed),
        ];
        let whole = [([0.0; 3], [20.0, 0.0, 0.0], feed)];
        let split = polyline_seconds(&machine, &straight, 0.0, false)
            .unwrap()
            .unwrap();
        let one = polyline_seconds(&machine, &whole, 0.0, false)
            .unwrap()
            .unwrap();
        assert!((split - one).abs() < 1e-9);
    }

    /// A slow X joint holds back legs in joint coordinates by their X
    /// share. Without a joint frame it holds back every direction, and
    /// the feed and rapid ceilings cap the path in either case.
    #[test]
    fn polyline_joint_caps_follow_the_joint_frame() {
        let mut slow_x = crate::profiles::named("xyz").unwrap().machine().clone();
        let motion = slow_x.linear_motion.as_mut().unwrap();
        motion.x.max_velocity = Some(20.0);
        // Long enough to cruise, so the time is close to length / speed.
        let machine = MachineModel::from_machine(&slow_x).unwrap();
        let time = |to: [f64; 3], feed, joint_frame| {
            polyline_seconds(&machine, &[([0.0; 3], to, feed)], 0.0, joint_frame)
                .unwrap()
                .unwrap()
        };
        let fast = Feed::PerMinute(60_000.0);
        let along_x = time([400.0, 0.0, 0.0], fast, true);
        let along_y = time([0.0, 400.0, 0.0], fast, true);
        // X at 20 mm/s; Y at the 12000 mm/min feed ceiling, 200 mm/s.
        assert!((along_x - 20.0).abs() < 0.5, "{along_x}");
        assert!((along_y - 2.0).abs() < 0.5, "{along_y}");
        // A diagonal loads X with its cosine share only.
        let diagonal = time([400.0, 400.0, 0.0], fast, true);
        assert!((diagonal - 20.0).abs() < 0.5, "{diagonal}");
        for to in [[400.0, 0.0, 0.0], [0.0, 400.0, 0.0]] {
            assert!((time(to, fast, false) - 20.0).abs() < 0.5);
        }
        // The rapid ceiling is 18000 mm/min, 300 mm/s, above the feed's.
        let rapid = time([0.0, 4000.0, 0.0], Feed::Rapid, true);
        assert!((rapid / (4000.0 / 300.0) - 1.0).abs() < 0.05, "{rapid}");
    }
}
