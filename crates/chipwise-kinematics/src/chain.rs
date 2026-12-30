//! Rotary chains. Each transform uses the axis and pivot at zero angles.

use crate::*;
use std::{cmp::Ordering, collections::BTreeSet, sync::Arc};

/// A chain of table and head rotaries with canonical XYZABC joint addresses.
/// Table entries precede head entries. The innermost rotary is first on each side.
#[derive(Clone, Debug)]
pub struct RotaryChain {
    frame: Frame,
    joints: Vec<Joint>,
    rotary: Vec<RotaryAxis>,
    indices: Vec<usize>,
    table_count: usize,
    linear_limits_in_work_frame: bool,
}

impl RotaryChain {
    /// Linear limits describe machine carriage coordinates and are exposed in
    /// `joints()` for verification after work and tool offsets are known.
    pub fn new(
        work_from_part: Transform,
        linear: [Joint; 3],
        mut rotary: Vec<RotaryAxis>,
    ) -> Result<Self, Error> {
        validate_linear(&linear)?;
        if rotary.is_empty() {
            return Err(Error::InvalidRotary);
        }
        let mut table_count = 0;
        let mut seen = BTreeSet::new();
        let mut indices = Vec::with_capacity(rotary.len());
        let mut joints = linear.to_vec();
        for geometry in &mut rotary {
            let name = JointName::parse(&geometry.name)
                .filter(|name| name.is_rotary())
                .ok_or_else(|| Error::UnsupportedRotary(geometry.name.clone()))?;
            let index = name.index();
            if !seen.insert(index)
                || (geometry.moves == RotarySide::Table && table_count != indices.len())
            {
                return Err(Error::InvalidLayout(
                    "Use each rotary name once and place table rotaries before head rotaries."
                        .into(),
                ));
            }
            if geometry.moves == RotarySide::Table {
                table_count += 1;
            }
            geometry.name = name.as_str().to_ascii_uppercase();
            geometry.axis = normalize(geometry.direction()).ok_or(Error::InvalidRotary)?;
            if !finite_point(geometry.center) || !matches!(geometry.sign, -1.0 | 1.0) {
                return Err(Error::InvalidRotary);
            }
            let joint = Joint {
                name,
                min: Some(geometry.min),
                max: Some(geometry.max),
                max_velocity: geometry.max_velocity,
                max_acceleration: geometry.max_acceleration,
                wrapped: geometry.wrapped,
            };
            joint.validate()?;
            joints.push(joint);
            indices.push(index);
        }
        joints.sort_unstable_by_key(|joint| joint.name.index());
        Ok(Self {
            frame: Frame::new(work_from_part)?,
            joints,
            rotary,
            indices,
            table_count,
            linear_limits_in_work_frame: false,
        })
    }

    /// Construct a chain whose XYZ bounds apply directly to work coordinates.
    /// A profile instead uses [Self::new] and supplies carriage offsets at inversion.
    pub fn with_work_limits(
        work_from_part: Transform,
        linear: [Joint; 3],
        rotary: Vec<RotaryAxis>,
    ) -> Result<Self, Error> {
        let mut chain = Self::new(work_from_part, linear, rotary)?;
        chain.linear_limits_in_work_frame = true;
        Ok(chain)
    }

    fn stages(
        &self,
    ) -> impl DoubleEndedIterator<Item = (&RotaryAxis, usize)> + ExactSizeIterator + '_ {
        self.rotary.iter().zip(self.indices.iter().copied())
    }

    fn table_forward(&self, mut tip: Point, joints: Joints) -> Point {
        for (axis, index) in self.stages().take(self.table_count) {
            tip = pivot(tip, axis, joints[index]);
        }
        tip
    }

    fn head_at(&self, joints: Joints, gauge_length: f64) -> (Point, Point) {
        if self.table_count == self.rotary.len() {
            return ([0.0; 3], SPINDLE_AXIS);
        }
        let gauge_to_zero_tip = scale(SPINDLE_AXIS, -gauge_length);
        let mut tip = gauge_to_zero_tip;
        let mut direction = SPINDLE_AXIS;
        for (axis, index) in self.stages().skip(self.table_count) {
            tip = pivot(tip, axis, joints[index]);
            direction = orient(direction, axis, joints[index]);
        }
        (sub(tip, gauge_to_zero_tip), direction)
    }

    /// Application order for tool direction expressed in zero-angle work space.
    fn orientation_stages(&self, rotary_offsets: Point) -> Result<Vec<IkAxis>, Error> {
        self.stages()
            .skip(self.table_count)
            .chain(self.stages().take(self.table_count).rev())
            .map(|(axis, index)| {
                let name = JointName::parse(&axis.name).expect("validated rotary name");
                Ok(IkAxis {
                    index,
                    direction: axis.axis,
                    factor: if axis.moves == RotarySide::Head {
                        axis.sign
                    } else {
                        -axis.sign
                    },
                    travel: AngleRange::work_travel(axis, name, rotary_offsets)?,
                })
            })
            .collect()
    }
}

impl Kinematics for RotaryChain {
    fn follows_rigid_chain(&self) -> bool {
        true
    }

    fn sweep_family(&self) -> Option<&'static str> {
        Some(std::any::type_name::<Self>())
    }

    fn kind(&self) -> &'static str {
        match (self.table_count, self.rotary.as_slice()) {
            (_, [axis]) => match axis.name.as_str() {
                "A" => "xyza",
                "B" => "xyzb",
                _ => "xyzc",
            },
            (0, _) => "head_head",
            (count, axes) if count == axes.len() => "table_table",
            _ => "head_table",
        }
    }

    fn joints(&self) -> &[Joint] {
        &self.joints
    }

    fn work_from_part(&self) -> Transform {
        self.frame.matrix()
    }

    fn rotary(&self) -> &[RotaryAxis] {
        &self.rotary
    }

    fn forward(&self, joints: Joints) -> Pose {
        self.forward_with_gauge(joints, 0.0)
    }

    fn forward_with_gauge(&self, joints: Joints, gauge_length: f64) -> Pose {
        let (offset, mut direction) = self.head_at(joints, gauge_length);
        let [x, y, z, ..] = joints;
        let mut tip = add([x, y, z], offset);
        for (axis, index) in self.stages().take(self.table_count).rev() {
            let undo = -axis.sign * (joints[index] % TURN);
            if undo != 0.0 {
                // Use one deterministic rotation for both the point and the vector.
                let (sin, cos) =
                    quadrant(undo).unwrap_or_else(|| chipwise_trig::sin_cos(undo.to_radians()));
                let unrotate = |v| math::rotate_with(v, axis.axis, sin, cos);
                tip = add(axis.center, unrotate(sub(tip, axis.center)));
                direction = unrotate(direction);
            }
        }
        Pose {
            tip: self.frame.part_point(tip),
            axis: self.frame.part_vector(direction),
        }
    }

    fn joints_for_tip(&self, tip: Point, mut commanded: Joints, gauge_length: f64) -> Joints {
        let work = self.table_forward(self.frame.work_point(tip), commanded);
        let (head, _) = self.head_at(commanded, gauge_length);
        commanded[..3].copy_from_slice(&sub(work, head));
        commanded
    }

    fn inverse(&self, pose: Pose, near: Joints) -> Result<InverseSolutions, Error> {
        self.inverse_with_gauge(pose, near, 0.0)
    }

    fn inverse_with_gauge(
        &self,
        pose: Pose,
        near: Joints,
        gauge_length: f64,
    ) -> Result<InverseSolutions, Error> {
        self.inverse_with_rotary_offsets(pose, near, gauge_length, [0.0; 3])
    }

    fn inverse_with_rotary_offsets(
        &self,
        pose: Pose,
        near: Joints,
        gauge_length: f64,
        rotary_offsets: Point,
    ) -> Result<InverseSolutions, Error> {
        let offsets = self.linear_limits_in_work_frame.then_some([0.0; 3]);
        self.inverse_in_frames(pose, near, gauge_length, offsets, rotary_offsets)
    }

    fn inverse_with_machine_offsets(
        &self,
        pose: Pose,
        near: Joints,
        gauge_length: f64,
        [x, y, z, a, b, c]: Joints,
    ) -> Result<InverseSolutions, Error> {
        self.inverse_in_frames(pose, near, gauge_length, Some([x, y, z]), [a, b, c])
    }
}

impl RotaryChain {
    fn inverse_in_frames(
        &self,
        pose: Pose,
        mut near: Joints,
        gauge_length: f64,
        carriage_offsets: Option<Point>,
        rotary_offsets: Point,
    ) -> Result<InverseSolutions, Error> {
        let (_, target) = work_pose(self.frame, pose)?;
        if !gauge_length.is_finite() {
            return Err(Error::InvalidPose);
        }
        for joint in self.joints.iter().filter(|joint| joint.name.is_rotary()) {
            if !near[joint.name.index()].is_finite() {
                return Err(Error::InvalidJoint(joint.name));
            }
        }
        for (index, angle) in near.iter_mut().enumerate().skip(3) {
            if !self.indices.contains(&index) {
                *angle = 0.0;
            }
        }
        let stages = self.orientation_stages(rotary_offsets)?;
        let mut branches = match stages.as_slice() {
            [a] => wind(&[(*a, phase(SPINDLE_AXIS, a.direction, target)?)], near)
                .into_iter()
                .collect(),
            [a, b] => orient_pair(*a, *b, target, near)?,
            _ => return Err(Error::UnsupportedRotaryInverse),
        };
        if let Some(offsets) = carriage_offsets {
            let mut linear: [Joint; 3] = self.joints[..3].try_into().expect("XYZ joint limits");
            rebase_linear_limits(&mut linear, offsets)?;
            let position = |angles| {
                let [x, y, z, ..] = self.joints_for_tip(pose.tip, angles, gauge_length);
                [x, y, z]
            };
            branches = branches
                .into_iter()
                .filter_map(|branch| branch.with_linear_travel(&linear, near, position))
                .collect();
        }
        let best = branches
            .iter()
            .map(|branch| branch.best)
            .min_by(|a, b| continuity(near, *a, *b))
            .ok_or(Error::UnreachablePosition)?;
        let continuous = branches.iter().any(|branch| branch.continuous);
        let machine = self.clone();
        let candidates = branches
            .into_iter()
            .flat_map(|branch| branch.candidates)
            .map(move |angles| machine.joints_for_tip(pose.tip, angles, gauge_length));
        Ok(InverseSolutions {
            best: self.joints_for_tip(pose.tip, best, gauge_length),
            continuous,
            candidates: Box::new(candidates),
        })
    }
}

/// Sine and cosine of a nonzero exact quarter turn or half turn.
/// Match the signed remainder in commanded degrees, before conversion to
/// radians. Adding 360 to a negative remainder can erase a real tilt.
/// Apply Rodrigues' formula about the actual axis, including oblique ones.
fn quadrant(remainder: f64) -> Option<(f64, f64)> {
    match remainder {
        90.0 | -270.0 => Some((1.0, 0.0)),
        -90.0 | 270.0 => Some((-1.0, 0.0)),
        180.0 | -180.0 => Some((0.0, -1.0)),
        _ => None,
    }
}

pub(super) fn orient(vector: Point, axis: &RotaryAxis, degrees: f64) -> Point {
    let turn = axis.sign * (degrees % TURN);
    if turn == 0.0 {
        vector
    } else if let Some((sin, cos)) = quadrant(turn) {
        math::rotate_with(vector, axis.axis, sin, cos)
    } else {
        rotate(vector, axis.axis, turn.to_radians())
    }
}

fn pivot(point: Point, axis: &RotaryAxis, degrees: f64) -> Point {
    if degrees % TURN == 0.0 {
        point
    } else {
        add(axis.center, orient(sub(point, axis.center), axis, degrees))
    }
}

pub(super) fn rotary_singular(axes: &[RotaryAxis], joints: Joints) -> bool {
    let degrees = |axis: &RotaryAxis| {
        joints[JointName::parse(&axis.name)
            .expect("validated rotary name")
            .index()]
    };
    let direction = axes
        .iter()
        .filter(|axis| axis.moves == RotarySide::Head)
        .fold(SPINDLE_AXIS, |spindle, axis| {
            orient(spindle, axis, degrees(axis))
        });
    let mut unit_derivatives = [[0.0; 3]; 3];
    // sin(0.5°). All nominal directions have unit length.
    const NEAR_PARALLEL: f64 = 0.008_726_535_498;
    for (i, axis) in axes.iter().enumerate() {
        let effective = axes[i + 1..]
            .iter()
            .filter(|outer| outer.moves == axis.moves)
            .fold(axis.axis, |direction, outer| {
                orient(direction, outer, degrees(outer))
            });
        let derivative = cross(effective, direction);
        let size = norm(derivative);
        if size <= NEAR_PARALLEL {
            return true;
        }
        let unit = scale(derivative, size.recip());
        if axes.len() == 2 && i == 1 && norm(cross(unit_derivatives[0], unit)) <= NEAR_PARALLEL {
            return true;
        }
        unit_derivatives[i] = unit;
    }
    false
}

#[derive(Clone, Copy)]
struct IkAxis {
    index: usize,
    direction: Point,
    factor: f64,
    travel: AngleRange,
}

#[derive(Clone, Copy)]
enum Phase {
    Angle(f64),
    Free,
}

/// Rotation angle in radians about the given positive axis, before joint sign.
fn phase(source: Point, axis: Point, target: Point) -> Result<Phase, Error> {
    let perpendicular = sub(source, scale(axis, dot(axis, source)));
    if norm(perpendicular) <= AXIS_EPS {
        return if norm(sub(source, target)) <= AXIS_EPS {
            Ok(Phase::Free)
        } else {
            Err(Error::UnreachableOrientation)
        };
    }
    let target_perpendicular = sub(target, scale(axis, dot(axis, target)));
    let angle = chipwise_trig::atan2(
        dot(axis, cross(perpendicular, target_perpendicular)),
        dot(perpendicular, target_perpendicular),
    );
    if norm(sub(rotate(source, axis, angle), target)) > AXIS_EPS {
        return Err(Error::UnreachableOrientation);
    }
    Ok(Phase::Angle(angle))
}

struct Branch {
    best: Joints,
    continuous: bool,
    free_axis: Option<IkAxis>,
    candidates: Box<dyn Iterator<Item = Joints> + Send + Sync>,
}

impl Branch {
    fn with_linear_travel(
        mut self,
        linear: &[Joint; 3],
        near: Joints,
        position: impl Fn(Joints) -> Point,
    ) -> Option<Self> {
        // All discrete windings of this branch share the same position.
        // A free joint can have several disconnected feasible intervals even
        // when the nearest angle already fits the carriage limits.
        let Some(free) = self.free_axis else {
            return linear_contains(linear, position(self.best)).then_some(self);
        };
        let index = free.index;
        let reference = near[index];
        let at_angle = |angle| {
            let mut angles = self.best;
            angles[index] = angle;
            position(angles)
        };
        // Varying one head/table joint while all others are fixed gives a
        // sinusoid in every Cartesian coordinate, even with offset pivots.
        let zero = at_angle(0.0);
        let center = add(scale(zero, 0.5), scale(at_angle(180.0), 0.5));
        let cosine = sub(zero, center);
        let sine = sub(at_angle(90.0), center);
        let intervals = linear_travel_intervals(linear, center, cosine, sine, at_angle);
        if matches!(intervals.as_slice(), [range] if range.end - range.start == TURN) {
            // One connected interval across every winding, already clamped by wind().
            return Some(self);
        }
        let windings: Arc<[WindingRange]> = intervals
            .into_iter()
            .filter_map(|range| WindingRange::new(range, free.travel))
            .collect();
        self.best[index] = windings
            .iter()
            .map(|range| range.nearest(reference, free.travel))
            .min_by(|a, b| compare_continuity(reference, *a, *b))?;
        self.candidates = Box::new(self.candidates.flat_map(move |angles| {
            let windings = Arc::clone(&windings);
            (0..windings.len()).flat_map(move |i| {
                let range = windings[i];
                turns(range.first, range.last).map(move |turn| {
                    let mut candidate = angles;
                    candidate[index] = range.phase.representative(turn, reference, free.travel);
                    candidate
                })
            })
        }));
        Some(self)
    }
}

fn orient_pair(a: IkAxis, b: IkAxis, target: Point, near: Joints) -> Result<Vec<Branch>, Error> {
    let axes_cosine = dot(a.direction, b.direction);
    if norm(cross(a.direction, b.direction)) <= AXIS_EPS {
        return parallel(a, b, axes_cosine.signum(), target, near);
    }
    // Rotation about B leaves B·axis constant. Solve that projection for A.
    let along = scale(a.direction, dot(a.direction, SPINDLE_AXIS));
    let cosine = dot(b.direction, sub(SPINDLE_AXIS, along));
    let sine = dot(b.direction, cross(a.direction, SPINDLE_AXIS));
    let radius = chipwise_trig::hypot(cosine, sine);
    if radius <= AXIS_EPS {
        let b_phase = phase(SPINDLE_AXIS, b.direction, target)?;
        return Ok(wind(&[(a, Phase::Free), (b, b_phase)], near)
            .into_iter()
            .collect());
    }
    let ratio = dot(b.direction, sub(target, along)) / radius;
    if ratio.abs() > 1.0 + AXIS_EPS {
        return Err(Error::UnreachableOrientation);
    }
    let shift = chipwise_trig::atan2(sine, cosine);
    let displacement = if radius == 1.0 && dot(b.direction, along) == 0.0 {
        // An AC/BC chain whose spin axis coincides with the zero spindle has
        // the full unit projection range. Use its transverse component near a
        // pole, where the axial cosine can round to 1 before the tilt is zero.
        chipwise_trig::atan2(norm(cross(b.direction, target)), dot(b.direction, target))
    } else {
        chipwise_trig::acos(ratio.clamp(-1.0, 1.0))
    };
    let first = shift - displacement;
    let second = shift + displacement;
    let unique = if chipwise_trig::sin(displacement).abs() <= AXIS_EPS {
        &[first][..]
    } else {
        &[first, second][..]
    };
    Ok(unique
        .iter()
        .filter_map(|&angle| {
            let middle = rotate(SPINDLE_AXIS, a.direction, angle);
            let b_phase = phase(middle, b.direction, target).ok()?;
            wind(&[(a, Phase::Angle(angle)), (b, b_phase)], near)
        })
        .collect())
}

fn wind(axes: &[(IkAxis, Phase)], near: Joints) -> Option<Branch> {
    let mut best = [0.0; 6];
    let mut continuous = false;
    let mut free_axis = None;
    let mut candidates: Box<dyn Iterator<Item = Joints> + Send + Sync> =
        Box::new(std::iter::once(best));
    for &(axis, phase) in axes {
        let index = axis.index;
        let travel = axis.travel;
        let reference = near[index];
        match phase {
            Phase::Free => {
                free_axis = (!continuous).then_some(axis);
                continuous = true;
                let angle = reference.clamp(travel.start, travel.end);
                best[index] = angle;
                candidates = Box::new(candidates.map(move |mut angles| {
                    angles[index] = angle;
                    angles
                }));
            }
            Phase::Angle(angle) => {
                // Keep signed phases. Adding a turn to a tiny negative angle
                // can round it to 360 before the winding is chosen.
                let angle = angle.to_degrees() / axis.factor;
                let winding = WindingRange::new(
                    AngleRange {
                        start: angle,
                        end: angle,
                    },
                    travel,
                )?;
                best[index] = winding.nearest(reference, travel);
                candidates = Box::new(candidates.flat_map(move |angles| {
                    turns(winding.first, winding.last).map(move |turn| {
                        let mut angles = angles;
                        angles[index] = winding.phase.representative(turn, reference, travel);
                        angles
                    })
                }));
            }
        }
    }
    Some(Branch {
        best,
        continuous,
        free_axis,
        candidates,
    })
}

fn parallel(
    a: IkAxis,
    b: IkAxis,
    alignment: f64,
    target: Point,
    near: Joints,
) -> Result<Vec<Branch>, Error> {
    let Phase::Angle(angle) = phase(SPINDLE_AXIS, b.direction, target)? else {
        return Ok(wind(&[(a, Phase::Free), (b, Phase::Free)], near)
            .into_iter()
            .collect());
    };
    let principal = angle.to_degrees();
    let a_factor = a.factor * alignment;
    let b_factor = b.factor;
    let signed = |span: AngleRange, factor: f64| {
        let (x, y) = (span.start * factor, span.end * factor);
        AngleRange {
            start: x.min(y),
            end: x.max(y),
        }
    };
    let ar = signed(a.travel, a_factor);
    let br = signed(b.travel, b_factor);
    let sum = AngleRange {
        start: ar.start + br.start,
        end: ar.end + br.end,
    };
    let Some(winding) = WindingRange::new(
        AngleRange {
            start: principal,
            end: principal,
        },
        sum,
    ) else {
        return Ok(Vec::new());
    };
    let project = move |turn: f64| {
        let total = (principal + turn * TURN).clamp(sum.start, sum.end);
        let left = ar.start.max(total - br.end);
        let right = ar.end.min(total - br.start);
        let a_target = 0.5 * (near[a.index] * a_factor + total - near[b.index] * b_factor);
        let a_target = a_target.max(left).min(right);
        let mut values = [0.0; 6];
        values[a.index] = a_target * a_factor;
        values[b.index] = (total - a_target) * b_factor;
        values
    };
    let preferred = (near[a.index] * a_factor).clamp(ar.start, ar.end)
        + (near[b.index] * b_factor).clamp(br.start, br.end);
    let turn = ((preferred - principal) / TURN).floor();
    let best = [turn, turn + 1.0]
        .map(|turn| project(turn.clamp(winding.first, winding.last)))
        .into_iter()
        .min_by(|a, b| continuity(near, *a, *b))
        .expect("two windings");
    Ok(vec![Branch {
        best,
        continuous: true,
        free_axis: None,
        candidates: Box::new(turns(winding.first, winding.last).map(project)),
    }])
}

fn turns(first: f64, last: f64) -> impl Iterator<Item = f64> {
    std::iter::successors(Some(first), move |&turn| {
        let next = turn + 1.0;
        (next > turn && next <= last).then_some(next)
    })
}

fn continuity(near: Joints, a: Joints, b: Joints) -> Ordering {
    let distance = |values: Joints| {
        rotary_rank(
            (3..6)
                .map(|i| (values[i] - near[i]).powi(2))
                .sum::<f64>()
                .sqrt(),
        )
    };
    distance(a).total_cmp(&distance(b)).then_with(|| {
        (3..6)
            .map(|i| rotary_rank(a[i]).total_cmp(&rotary_rank(b[i])))
            .find(|order| !order.is_eq())
            .unwrap_or(Ordering::Equal)
    })
}
