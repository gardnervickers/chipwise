//! Tool-tip kinematics in the part frame, using unwrapped physical joint coordinates.

#![forbid(unsafe_code)]

use std::fmt;

pub mod admissible;
pub mod axis_departure;
pub mod inverse;
pub mod jerk_time;
pub mod lower;
mod machine_clearance;
mod pose_clearance;
pub mod profile;
pub mod profiles;
pub mod table_seat;

pub use admissible::{Admissible, AzimuthRange, Projection};
pub use axis_departure::{AXIS_DEPARTURE_TOLERANCE_DEG, axis_departure_deg};
pub use inverse::{OrientationBranch, RotarySolution, Winding};
pub use lower::{
    Location, LowerControl, LowerOptions, LowerStage, Lowered, LoweredCycle, LoweredItem,
    LoweredReposition, LoweredSpline, LoweredTool, LoweringError, LoweringFinding, MoveFlags,
    PoseClearance, Source, TcpMotion, TcpMove, lower, lower_with_control,
};
pub use machine_clearance::{MachineBodyChecker, MachineCollision, MachineGeometry};
pub use pose_clearance::{MachineHit, MachinePoseClearance};
pub use profile::{
    BodyMount, BodyProfileError, MachineBody, MachineModel, ProfileError, RotaryProfile,
    RotaryTravel, Setup,
};
pub use table_seat::{TableFitError, TableSeat, check_table_fit, lift_to, seat_on_table};

use chipwise_tools::{Machine, RotaryAxis, RotarySide};

mod chain;
mod math;
pub use chain::RotaryChain;
use math::Frame;
pub use math::{IDENTITY, Point, Transform, add, cross, dot, norm, normalize, rotate, scale, sub};

/// Canonical XYZABC slots, in millimeters and degrees.
pub type Joints = [f64; 6];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JointName {
    X = 0,
    Y = 1,
    Z = 2,
    A = 3,
    B = 4,
    C = 5,
}

impl JointName {
    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::X => "x",
            Self::Y => "y",
            Self::Z => "z",
            Self::A => "a",
            Self::B => "b",
            Self::C => "c",
        }
    }

    pub const fn is_rotary(self) -> bool {
        matches!(self, Self::A | Self::B | Self::C)
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "x" | "X" => Some(Self::X),
            "y" | "Y" => Some(Self::Y),
            "z" | "Z" => Some(Self::Z),
            "a" | "A" => Some(Self::A),
            "b" | "B" => Some(Self::B),
            "c" | "C" => Some(Self::C),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Joint {
    pub name: JointName,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub max_velocity: Option<f64>,
    pub max_acceleration: Option<f64>,
    /// Whether the controller's absolute address wraps. Physical joints stay unwrapped.
    pub wrapped: bool,
}

impl Joint {
    pub const fn new(name: JointName) -> Self {
        Self {
            name,
            min: None,
            max: None,
            max_velocity: None,
            max_acceleration: None,
            wrapped: false,
        }
    }

    pub fn contains(self, position: f64) -> bool {
        position.is_finite()
            && self.min.is_none_or(|min| position >= min - POSITION_EPS)
            && self.max.is_none_or(|max| position <= max + POSITION_EPS)
    }

    fn validate(self) -> Result<(), Error> {
        if self.min.into_iter().chain(self.max).any(|v| !v.is_finite())
            || matches!((self.min, self.max), (Some(min), Some(max)) if min > max)
            || self
                .max_velocity
                .into_iter()
                .chain(self.max_acceleration)
                .any(|v| !v.is_finite() || v <= 0.0)
        {
            return Err(Error::InvalidJoint(self.name));
        }
        Ok(())
    }
}

const XYZ: [JointName; 3] = [JointName::X, JointName::Y, JointName::Z];
const SPINDLE_AXIS: Point = [0.0, 0.0, 1.0];
const AXIS_EPS: f64 = 1e-10;
const POSITION_EPS: f64 = 1e-9;
const TURN: f64 = 360.0;

pub use chipwise_geom::array::Pose;

/// The implied mounting and the transforms for a machine's active physical joints.
/// Inverse solutions use the supplied physical joints as a continuity reference;
/// controller-specific wrapped addresses belong to the decoder and post.
pub trait Kinematics: Send + Sync {
    /// Opt in to process-local sweep reuse only if this implementation's
    /// forward map is entirely determined by its frame and ordered rotaries.
    /// Custom implementations default to independent compilation.
    fn sweep_family(&self) -> Option<&'static str> {
        None
    }

    fn kind(&self) -> &'static str;
    fn joints(&self) -> &[Joint];
    fn work_from_part(&self) -> Transform;
    fn rotary(&self) -> &[RotaryAxis];
    fn forward(&self, joints: Joints) -> Pose;
    /// Resolve a physical tip and holder direction using the active gauge length.
    fn forward_with_gauge(&self, joints: Joints, _: f64) -> Pose {
        self.forward(joints)
    }
    /// Exact TCP inverse for an authoritative part-frame tip and commanded physical angles.
    /// XYZ is the zero-head-angle tip reference. Apply machine carriage offsets and
    /// check physical joint limits separately, since these belong to the active work offset.
    fn joints_for_tip(&self, tip: Point, mut commanded: Joints, gauge_length: f64) -> Joints {
        commanded[..3].fill(0.0);
        let delta = sub(tip, self.forward_with_gauge(commanded, gauge_length).tip);
        let matrix = self.work_from_part();
        let mut xyz = std::array::from_fn(|i| {
            dot([matrix[4 * i], matrix[4 * i + 1], matrix[4 * i + 2]], delta)
        });
        for axis in self
            .rotary()
            .iter()
            .filter(|axis| axis.moves == RotarySide::Table)
        {
            let i = JointName::parse(&axis.name)
                .expect("validated rotary name")
                .index();
            xyz = rotate(
                xyz,
                axis.axis,
                (axis.sign * (commanded[i] % TURN)).to_radians(),
            );
        }
        commanded[..3].copy_from_slice(&xyz);
        commanded
    }
    fn inverse(&self, pose: Pose, near: Joints) -> Result<InverseSolutions, Error>;
    fn inverse_with_gauge(
        &self,
        pose: Pose,
        near: Joints,
        _: f64,
    ) -> Result<InverseSolutions, Error> {
        self.inverse(pose, near)
    }
    /// Invert a part-frame pose using rotary travel in machine coordinates.
    /// `rotary_offsets` is the machine angle minus the work angle in ABC order.
    /// Returned angles and the continuity reference are unwrapped work angles.
    fn inverse_with_rotary_offsets(
        &self,
        pose: Pose,
        near: Joints,
        gauge_length: f64,
        rotary_offsets: Point,
    ) -> Result<InverseSolutions, Error> {
        if rotary_offsets != [0.0; 3] {
            return Err(Error::UnsupportedRotaryOffset);
        }
        self.inverse_with_gauge(pose, near, gauge_length)
    }
    /// Resolve an orientation with known machine-minus-work offsets. The
    /// Cartesian offsets include active tool length, in carriage coordinates.
    fn inverse_with_machine_offsets(
        &self,
        pose: Pose,
        near: Joints,
        gauge_length: f64,
        offsets: Joints,
    ) -> Result<InverseSolutions, Error> {
        let [x, y, z, a, b, c] = offsets;
        let solved = self.inverse_with_rotary_offsets(pose, near, gauge_length, [a, b, c])?;
        let mut linear = XYZ.map(Joint::new);
        for joint in self.joints().iter().filter(|joint| !joint.name.is_rotary()) {
            linear[joint.name.index()] = *joint;
        }
        rebase_linear_limits(&mut linear, [x, y, z])?;
        let feasible = move |&[x, y, z, ..]: &Joints| linear_contains(&linear, [x, y, z]);
        let mut candidates = solved.candidates.filter(feasible);
        let best = if feasible(&solved.best) {
            solved.best
        } else {
            candidates.next().ok_or(Error::UnreachablePosition)?
        };
        Ok(InverseSolutions {
            best,
            continuous: solved.continuous,
            candidates: Box::new(candidates),
        })
    }
    /// Check whether a physical rotary has negligible authority over tool orientation.
    fn rotary_singular(&self, joints: Joints) -> bool {
        chain::rotary_singular(self.rotary(), joints)
    }
}

pub struct InverseSolutions {
    pub best: Joints,
    /// The requested orientation leaves a degree of freedom. Enumeration yields
    /// the representative nearest the reference from each feasible interval.
    pub continuous: bool,
    candidates: Box<dyn Iterator<Item = Joints> + Send + Sync>,
}

impl InverseSolutions {
    /// Construct a solution set sorted by the implementation's continuity metric.
    pub fn discrete(candidates: Vec<Joints>) -> Result<Self, Error> {
        let best = *candidates.first().ok_or(Error::UnreachablePosition)?;
        Ok(Self {
            best,
            continuous: false,
            candidates: Box::new(candidates.into_iter()),
        })
    }

    /// Enumerate discrete solutions or representatives of continuous branches.
    pub fn candidates(self) -> impl Iterator<Item = Joints> {
        self.candidates
    }
}

impl fmt::Debug for InverseSolutions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InverseSolutions")
            .field("best", &self.best)
            .field("continuous", &self.continuous)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidFrame,
    InvalidJoint(JointName),
    InvalidRotary,
    InvalidLayout(String),
    UnsupportedRotary(String),
    UnsupportedRotaryInverse,
    UnsupportedRotaryOffset,
    InvalidPose,
    UnreachableOrientation,
    UnreachablePosition,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFrame => f.write_str("The part-to-work transform must be rigid."),
            Self::InvalidJoint(joint) => write!(f, "Invalid limits for joint {}.", joint.as_str()),
            Self::InvalidRotary => f.write_str("Invalid rotary axis, pivot or rotation sign."),
            Self::InvalidLayout(message) => f.write_str(message),
            Self::UnsupportedRotary(name) => write!(f, "Unsupported rotary joint {name}."),
            Self::UnsupportedRotaryInverse => f.write_str("Pose-only inverse supports up to two rotary joints. Use the TCP inverse with explicit angles for this chain."),
            Self::UnsupportedRotaryOffset => f.write_str("This inverse does not support rotary work offsets."),
            Self::InvalidPose => f.write_str("The tool pose must have a finite tip and axis."),
            Self::UnreachableOrientation => f.write_str("The tool orientation is unreachable."),
            Self::UnreachablePosition => f.write_str("The tool position is outside joint travel."),
        }
    }
}

impl std::error::Error for Error {}

/// Select the installed kinematics. Linear travel limits remain in machine
/// carriage coordinates for posted verification. A work-to-carriage offset
/// and active tool length are required to apply those limits during inverse.
pub fn for_machine(
    machine: &Machine,
    work_from_part: Transform,
) -> Result<Box<dyn Kinematics>, Error> {
    machine
        .validate_kinematic_layout()
        .map_err(Error::InvalidLayout)?;
    let motion = machine.linear_motion.unwrap_or_default();
    let fallback_velocity = machine.max_rapid_mm_min.map(|per_min| per_min / 60.0);
    let fallback_acceleration = machine
        .additional_fields
        .get("max_accel_mm_s2")
        .and_then(|value| value.as_f64());
    let linear = std::array::from_fn(|index| {
        let limit = [motion.x, motion.y, motion.z][index];
        Joint {
            name: XYZ[index],
            min: limit.min,
            max: limit.max,
            max_velocity: limit.max_velocity.or(fallback_velocity),
            max_acceleration: limit.max_acceleration.or(fallback_acceleration),
            wrapped: false,
        }
    });
    match machine.rotary_axes() {
        [axis] if axis.name == "A" && axis.moves == RotarySide::Table => {
            let mut machine = XyzA::with_joints(work_from_part, linear, axis.clone())?;
            machine.linear_limits_in_work_frame = false;
            Ok(Box::new(machine))
        }
        [] => {
            let mut machine = Xyz::with_joints(work_from_part, linear)?;
            machine.linear_limits_in_work_frame = false;
            Ok(Box::new(machine))
        }
        rotary => Ok(Box::new(RotaryChain::new(
            work_from_part,
            linear,
            rotary.to_vec(),
        )?)),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Xyz {
    frame: Frame,
    joints: [Joint; 3],
    linear_limits_in_work_frame: bool,
}

impl Default for Xyz {
    fn default() -> Self {
        Self {
            frame: Frame::identity(),
            joints: XYZ.map(Joint::new),
            linear_limits_in_work_frame: true,
        }
    }
}

impl Xyz {
    pub fn new(work_from_part: Transform) -> Result<Self, Error> {
        Self::with_joints(work_from_part, XYZ.map(Joint::new))
    }

    /// Explicit inverse-kinematics limits in work coordinates.
    pub fn with_joints(work_from_part: Transform, joints: [Joint; 3]) -> Result<Self, Error> {
        validate_linear(&joints)?;
        Ok(Self {
            frame: Frame::new(work_from_part)?,
            joints,
            linear_limits_in_work_frame: true,
        })
    }
}

impl Kinematics for Xyz {
    fn sweep_family(&self) -> Option<&'static str> {
        Some(std::any::type_name::<Self>())
    }

    fn kind(&self) -> &'static str {
        "xyz"
    }

    fn joints(&self) -> &[Joint] {
        &self.joints
    }

    fn work_from_part(&self) -> Transform {
        self.frame.matrix()
    }

    fn rotary(&self) -> &[RotaryAxis] {
        &[]
    }

    fn forward(&self, [x, y, z, ..]: Joints) -> Pose {
        Pose {
            tip: self.frame.part_point([x, y, z]),
            axis: self.frame.part_vector(SPINDLE_AXIS),
        }
    }

    fn joints_for_tip(&self, tip: Point, mut commanded: Joints, _: f64) -> Joints {
        commanded[..3].copy_from_slice(&self.frame.work_point(tip));
        commanded
    }

    fn inverse(&self, pose: Pose, _: Joints) -> Result<InverseSolutions, Error> {
        let (tip, axis) = work_pose(self.frame, pose)?;
        if norm(sub(axis, SPINDLE_AXIS)) > AXIS_EPS {
            return Err(Error::UnreachableOrientation);
        }
        if self.linear_limits_in_work_frame && !linear_contains(&self.joints, tip) {
            return Err(Error::UnreachablePosition);
        }
        let [x, y, z] = tip;
        InverseSolutions::discrete(vec![[x, y, z, 0.0, 0.0, 0.0]])
    }

    fn inverse_with_machine_offsets(
        &self,
        pose: Pose,
        near: Joints,
        _: f64,
        [x, y, z, a, b, c]: Joints,
    ) -> Result<InverseSolutions, Error> {
        if [a, b, c] != [0.0; 3] {
            return Err(Error::UnsupportedRotaryOffset);
        }
        let mut machine = *self;
        rebase_linear_limits(&mut machine.joints, [x, y, z])?;
        machine.linear_limits_in_work_frame = true;
        machine.inverse(pose, near)
    }
}

#[derive(Clone, Debug)]
pub struct XyzA {
    frame: Frame,
    joints: [Joint; 4],
    rotary: RotaryAxis,
    linear_limits_in_work_frame: bool,
}

impl XyzA {
    pub fn new(work_from_part: Transform, rotary: RotaryAxis) -> Result<Self, Error> {
        Self::with_joints(work_from_part, XYZ.map(Joint::new), rotary)
    }

    /// Explicit inverse-kinematics limits in work coordinates.
    pub fn with_joints(
        work_from_part: Transform,
        linear: [Joint; 3],
        mut rotary: RotaryAxis,
    ) -> Result<Self, Error> {
        if rotary.name != "A" || rotary.moves != RotarySide::Table {
            return Err(Error::UnsupportedRotary(rotary.name));
        }
        validate_linear(&linear)?;
        rotary.axis = normalize(rotary.direction()).ok_or(Error::InvalidRotary)?;
        if !finite_point(rotary.center) || !matches!(rotary.sign, -1.0 | 1.0) {
            return Err(Error::InvalidRotary);
        }
        let rotary_joint = Joint {
            name: JointName::A,
            min: Some(rotary.min),
            max: Some(rotary.max),
            max_velocity: rotary.max_velocity,
            max_acceleration: rotary.max_acceleration,
            wrapped: rotary.wrapped,
        };
        rotary_joint.validate()?;
        let [x, y, z] = linear;
        Ok(Self {
            frame: Frame::new(work_from_part)?,
            joints: [x, y, z, rotary_joint],
            rotary,
            linear_limits_in_work_frame: true,
        })
    }

    fn point_at_angle(&self, tip: Point, a: f64) -> Point {
        let rotary = &self.rotary;
        add(
            rotary.center,
            rotate(
                sub(tip, rotary.center),
                rotary.axis,
                (rotary.sign * (a % TURN)).to_radians(),
            ),
        )
    }

    fn parallel_axis_ranges(&self, tip: Point) -> Vec<AngleRange> {
        if !self.linear_limits_in_work_frame {
            return vec![AngleRange {
                start: 0.0,
                end: TURN,
            }];
        }
        let rotary = &self.rotary;
        let offset = sub(tip, rotary.center);
        let along = scale(rotary.axis, dot(offset, rotary.axis));
        let center = add(rotary.center, along);
        let cosine = sub(offset, along);
        let sine = scale(cross(rotary.axis, offset), rotary.sign);
        linear_travel_intervals(&self.joints[..3], center, cosine, sine, |angle| {
            self.point_at_angle(tip, angle)
        })
    }
}

impl Kinematics for XyzA {
    fn sweep_family(&self) -> Option<&'static str> {
        Some(std::any::type_name::<Self>())
    }

    fn kind(&self) -> &'static str {
        "xyza"
    }

    fn joints(&self) -> &[Joint] {
        &self.joints
    }

    fn work_from_part(&self) -> Transform {
        self.frame.matrix()
    }

    fn rotary(&self) -> &[RotaryAxis] {
        std::slice::from_ref(&self.rotary)
    }

    fn forward(&self, [x, y, z, a, ..]: Joints) -> Pose {
        let rotary = &self.rotary;
        let undo = (-rotary.sign * (a % TURN)).to_radians();
        let work = [x, y, z];
        if undo == 0.0 {
            return Pose {
                tip: self.frame.part_point(work),
                axis: self.frame.part_vector(SPINDLE_AXIS),
            };
        }
        let (sin, cos) = chipwise_trig::sin_cos(undo);
        let unrotate = |p| math::rotate_with(p, rotary.axis, sin, cos);
        let tip = add(rotary.center, unrotate(sub(work, rotary.center)));
        Pose {
            tip: self.frame.part_point(tip),
            axis: self.frame.part_vector(unrotate(SPINDLE_AXIS)),
        }
    }

    fn joints_for_tip(&self, tip: Point, mut commanded: Joints, _: f64) -> Joints {
        let xyz = self.point_at_angle(self.frame.work_point(tip), commanded[3]);
        commanded[..3].copy_from_slice(&xyz);
        commanded
    }

    fn inverse(&self, pose: Pose, near: Joints) -> Result<InverseSolutions, Error> {
        self.inverse_with_rotary_offsets(pose, near, 0.0, [0.0; 3])
    }

    fn inverse_with_machine_offsets(
        &self,
        pose: Pose,
        near: Joints,
        gauge_length: f64,
        [x, y, z, a, b, c]: Joints,
    ) -> Result<InverseSolutions, Error> {
        let mut machine = self.clone();
        rebase_linear_limits(&mut machine.joints[..3], [x, y, z])?;
        machine.linear_limits_in_work_frame = true;
        machine.inverse_with_rotary_offsets(pose, near, gauge_length, [a, b, c])
    }

    fn inverse_with_rotary_offsets(
        &self,
        pose: Pose,
        near: Joints,
        _: f64,
        rotary_offsets: Point,
    ) -> Result<InverseSolutions, Error> {
        let (tip, axis) = work_pose(self.frame, pose)?;
        let rotary = &self.rotary;
        let parallel = dot(rotary.axis, SPINDLE_AXIS);
        let spindle_perpendicular = sub(SPINDLE_AXIS, scale(rotary.axis, parallel));
        let continuous = norm(spindle_perpendicular) <= AXIS_EPS;
        let ranges = if continuous {
            if norm(sub(axis, SPINDLE_AXIS)) > AXIS_EPS {
                return Err(Error::UnreachableOrientation);
            }
            self.parallel_axis_ranges(tip)
        } else {
            let requested = sub(axis, scale(rotary.axis, dot(rotary.axis, axis)));
            let angle = chipwise_trig::atan2(
                dot(rotary.axis, cross(spindle_perpendicular, requested)),
                dot(spindle_perpendicular, requested),
            );
            if norm(sub(rotate(SPINDLE_AXIS, rotary.axis, angle), axis)) > AXIS_EPS {
                return Err(Error::UnreachableOrientation);
            }
            let a = -rotary.sign * angle.to_degrees();
            if self.linear_limits_in_work_frame
                && !linear_contains(&self.joints, self.point_at_angle(tip, a))
            {
                return Err(Error::UnreachablePosition);
            }
            vec![AngleRange { start: a, end: a }]
        };
        let near = near[3];
        if !near.is_finite() {
            return Err(Error::InvalidJoint(JointName::A));
        }
        let travel = AngleRange::work_travel(rotary, JointName::A, rotary_offsets)?;
        let unrestricted = matches!(ranges.as_slice(), [range] if range.end - range.start == TURN);
        let machine = self.clone();
        let joints_at = move |a| {
            let [x, y, z] = machine.point_at_angle(tip, a);
            [x, y, z, a, 0.0, 0.0]
        };
        if unrestricted {
            let best = joints_at(near.clamp(travel.start, travel.end));
            return Ok(InverseSolutions {
                best,
                continuous,
                candidates: Box::new(std::iter::once(best)),
            });
        }
        let branches: Vec<_> = ranges
            .into_iter()
            .filter_map(|range| WindingRange::new(range, travel))
            .collect();
        let best_angle = branches
            .iter()
            .map(|range| range.nearest(near, travel))
            .min_by(|a, b| compare_continuity(near, *a, *b))
            .ok_or(Error::UnreachablePosition)?;
        let best = joints_at(best_angle);
        let candidates = branches
            .into_iter()
            .flat_map(move |branch| {
                std::iter::successors(Some(branch.first), move |&turn| {
                    let next = turn + 1.0;
                    (next > turn && next <= branch.last).then_some(next)
                })
                .map(move |turn| branch.phase.representative(turn, near, travel))
            })
            .map(joints_at);
        Ok(InverseSolutions {
            best,
            continuous,
            candidates: Box::new(candidates),
        })
    }
}

#[derive(Clone, Copy)]
struct AngleRange {
    start: f64,
    end: f64,
}

impl AngleRange {
    fn work_travel(rotary: &RotaryAxis, name: JointName, offsets: Point) -> Result<Self, Error> {
        let offset = offsets[name.index() - 3];
        let start = rotary.min - offset;
        let end = rotary.max - offset;
        if start.is_finite() && end.is_finite() {
            Ok(Self { start, end })
        } else {
            Err(Error::InvalidJoint(name))
        }
    }

    fn representative(self, turn: f64, near: f64, travel: Self) -> f64 {
        let shift = turn * TURN;
        near.max(self.start + shift)
            .min(self.end + shift)
            .clamp(travel.start, travel.end)
    }
}

#[derive(Clone, Copy)]
struct WindingRange {
    phase: AngleRange,
    first: f64,
    last: f64,
}

impl WindingRange {
    fn new(phase: AngleRange, travel: AngleRange) -> Option<Self> {
        let first = ((travel.start - phase.end - POSITION_EPS) / TURN).ceil();
        let last = ((travel.end - phase.start + POSITION_EPS) / TURN).floor();
        (first <= last).then_some(Self { phase, first, last })
    }

    fn nearest(&self, near: f64, travel: AngleRange) -> f64 {
        let turn = ((near - self.phase.start) / TURN).floor();
        let current = self
            .phase
            .representative(turn.clamp(self.first, self.last), near, travel);
        let next =
            self.phase
                .representative((turn + 1.0).clamp(self.first, self.last), near, travel);
        if compare_continuity(near, current, next).is_le() {
            current
        } else {
            next
        }
    }
}

fn compare_continuity(near: f64, a: f64, b: f64) -> std::cmp::Ordering {
    let da = (near - a).abs();
    let db = (near - b).abs();
    if (da - db).abs() <= AXIS_EPS {
        a.total_cmp(&b)
    } else {
        da.total_cmp(&db)
    }
}

/// Intersect periodic XYZ joint travel along one free rotary axis.
/// The position is `center + cosine*cos(angle) + sine*sin(angle)`.
fn linear_travel_intervals(
    linear: &[Joint],
    center: Point,
    cosine: Point,
    sine: Point,
    position_at: impl Fn(f64) -> Point,
) -> Vec<AngleRange> {
    let mut breaks = vec![0.0, TURN];
    // Position on each joint is sinusoidal in the angle. The feasible set only
    // changes where one of those sinusoids reaches a travel limit.
    for (i, joint) in linear.iter().enumerate() {
        let radius = chipwise_trig::hypot(cosine[i], sine[i]);
        if radius == 0.0 {
            continue;
        }
        let shift = chipwise_trig::atan2(sine[i], cosine[i]);
        for bound in joint.min.into_iter().chain(joint.max) {
            let ratio = (bound - center[i]) / radius;
            if ratio.abs() <= 1.0 {
                let angle = chipwise_trig::acos(ratio);
                for root in [shift - angle, shift + angle] {
                    breaks.push(root.to_degrees().rem_euclid(TURN));
                }
            }
        }
    }
    breaks.sort_by(f64::total_cmp);
    breaks.dedup_by(|left, right| (*left - *right).abs() < AXIS_EPS);
    let mut ranges: Vec<AngleRange> = Vec::new();
    for (i, &start) in breaks.iter().enumerate() {
        let end = breaks.get(i + 1).copied().unwrap_or(start);
        let middle = (start + end) * 0.5;
        let feasible = |angle| linear_contains(linear, position_at(angle));
        let end = if feasible(middle) {
            end
        } else if feasible(start) {
            start
        } else {
            continue;
        };
        if let Some(last) = ranges.last_mut().filter(|range| range.end == start) {
            last.end = end;
        } else {
            ranges.push(AngleRange { start, end });
        }
    }
    // Join an interval that spans the seam across consecutive turns.
    if ranges.len() > 1 && ranges[0].start == 0.0 && ranges.last().unwrap().end == TURN {
        let end = ranges.remove(0).end;
        ranges.last_mut().unwrap().end = end + TURN;
    }
    ranges
}

fn validate_linear(joints: &[Joint; 3]) -> Result<(), Error> {
    for (joint, name) in joints.iter().zip(XYZ) {
        if joint.name != name || joint.wrapped {
            return Err(Error::InvalidJoint(name));
        }
        joint.validate()?;
    }
    Ok(())
}

fn rebase_linear_limits(joints: &mut [Joint], offsets: Point) -> Result<(), Error> {
    for (joint, offset) in joints.iter_mut().zip(offsets) {
        if !offset.is_finite() {
            return Err(Error::InvalidJoint(joint.name));
        }
        joint.min = joint.min.map(|bound| bound - offset);
        joint.max = joint.max.map(|bound| bound - offset);
        joint.validate()?;
    }
    Ok(())
}

fn linear_contains(joints: &[Joint], point: Point) -> bool {
    joints
        .iter()
        .zip(point)
        .all(|(joint, value)| joint.contains(value))
}

fn finite_point(point: Point) -> bool {
    point.into_iter().all(f64::is_finite)
}

fn work_pose(frame: Frame, pose: Pose) -> Result<(Point, Point), Error> {
    let tip = frame.work_point(pose.tip);
    let axis = normalize(pose.axis)
        .and_then(|axis| normalize(frame.work_vector(axis)))
        .ok_or(Error::InvalidPose)?;
    if !finite_point(tip) {
        return Err(Error::InvalidPose);
    }
    Ok((tip, axis))
}

#[cfg(test)]
mod tests;
