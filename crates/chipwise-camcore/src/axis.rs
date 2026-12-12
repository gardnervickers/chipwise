//! Policy requests and nearest-direction projection in the part frame.

use std::{f64::consts::PI, fmt};

use chipwise_contact::ClearanceScene;
use chipwise_cutter::{Cutter, ProfilePoint};
use chipwise_geom::{Bvh, Point2, Point3, Unit3, tolerance::ToleranceBudget};
use chipwise_kinematics::{MachineModel, RotaryTravel, Setup};
use serde::{Deserialize, Serialize};

use crate::{pattern::PassInfo, pipeline::FingerprintHasher};

pub(crate) mod accessible;
mod curvature_matched;
mod policies;

pub use accessible::{
    AccessCandidate, AccessGuideSample, AccessRefusal, AccessRefusalReason, Accessible,
    AccessibleOptions, AccessiblePass, AccessiblePiece, intersect_access_map,
};
pub use chipwise_kinematics::admissible::{Admissible, AzimuthRange, Projection};
pub use curvature_matched::{BarrelMatch, CurvatureMatched};
pub use policies::{
    FromCurve, FromPoint, Interpolated, LeadLean, NormalToAxis, Ruled, RulingSource, TowardCurve,
    TowardPoint,
};

/// A guide location at which an axis policy is evaluated.
#[derive(Debug, Clone, Copy)]
pub struct PassPoint {
    /// Guide location in the part frame.
    pub guide: Point3,
    /// Arc length along the original lifted guide, in mm.
    pub guide_parameter: f64,
    /// Metadata of the original pass, shared by its split pieces.
    pub pass: PassInfo,
    /// Axis of the last accepted pose in the current piece, when already known.
    ///
    /// Guide vertices and refinement probes have no resolved predecessor.
    /// In the ordered recheck this is the preceding accepted axis after any
    /// split already applied, before evaluating the incoming chord. Smoothing
    /// queries use the preceding axis from the checked field before smoothing.
    pub previous_axis: Option<Unit3>,
    /// Located tool tip in the part frame, when a locate has been performed.
    pub tip: Option<Point3>,
    /// Chart coordinates, when a chart supplies the guide.
    pub chart_point: Option<Point2>,
    /// Chart nominal direction at the guide.
    pub chart_normal: Unit3,
    /// Directed unit tangent along the guide. At a sharp corner each
    /// side supplies its one-sided tangent.
    pub feed_direction: Unit3,
    /// The part-frame surface normal reference at the located contact.
    /// The pipeline usually interpolates mesh normals within a smoothing group.
    /// A policy can request a verified analytic source normal where available.
    pub contact_normal: Option<Unit3>,
}

/// Immutable inputs available to a policy.
pub struct AxisCtx<'a> {
    /// Cutter whose axis is being planned.
    pub cutter: &'a Cutter,
    /// Planning tolerance in millimetres.
    pub tolerance: &'a ToleranceBudget,
    /// Shared planning services. The pipeline always supplies them. A
    /// standalone policy evaluation may omit them.
    pub env: Option<AxisEnv<'a>>,
}

/// Read-only, part-frame planning services available to axis policies.
#[derive(Clone, Copy)]
pub struct AxisEnv<'a> {
    /// Acceleration structure for the finished part.
    pub part_bvh: &'a Bvh<'a>,
    /// Part, fixtures and other clearance obstacles.
    pub scene: &'a ClearanceScene<'a>,
    /// Machine-profile reachable axes in the part frame.
    pub admissible: &'a dyn AdmissibleAxes,
}

/// Whether the policy permits a material change of axis before solving contact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisFreedom {
    /// A projected direction is acceptable. Contact uses that new direction.
    Flexible,
    /// Projection must stay within the linear orientation allowance at reach.
    Exact,
}

/// Role of a request in axis precedence.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[non_exhaustive]
pub enum AxisPriority {
    /// The primary operation policy.
    #[default]
    Primary,
    /// A request made while avoiding collisions.
    CollisionAvoidance,
    /// The operation's tilt limit, applied after collision avoidance.
    OperationTiltLimits,
    /// The final constraint from the machine profile.
    MachineLimits,
}

/// Obstacle that caused the framework to recover a cutting pose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ObstacleKind {
    /// Finished part and its machining allowance.
    Part,
    /// Workholding or setup fixture.
    Fixture,
    /// In-process material.
    Stock,
    /// Fixed machine body.
    Machine,
    /// Operation-specific avoid geometry.
    Avoid,
}

impl From<chipwise_contact::ObstacleKind> for ObstacleKind {
    fn from(kind: chipwise_contact::ObstacleKind) -> Self {
        use chipwise_contact::ObstacleKind as ContactKind;
        match kind {
            ContactKind::Part => Self::Part,
            ContactKind::Fixture => Self::Fixture,
            ContactKind::Stock => Self::Stock,
            ContactKind::Machine => Self::Machine,
        }
    }
}

/// Axis requests and the last constraint that redirected the sample.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AxisDecision {
    /// Direction requested by the primary policy.
    pub requested: Unit3,
    /// Collision stage's chosen direction before tilt and machine limits.
    pub after_collision: Unit3,
    /// Direction used by the resolved sample.
    #[serde(rename = "final")]
    pub final_axis: Unit3,
    /// Highest-precedence stage that changed the axis.
    pub binding: AxisPriority,
    /// Kind of obstacle that triggered successful recovery at this pose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collision_obstacle: Option<ObstacleKind>,
    /// Angular distance from the primary request to the resolved axis, in radians.
    pub error_rad: f64,
}

/// Desired tool direction and how it may be adjusted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AxisRequest {
    /// Unit direction toward the spindle.
    pub desired: Unit3,
    /// Permitted departure from the requested direction.
    pub freedom: AxisFreedom,
    /// Precedence role, available to the policy composition stage.
    pub priority: AxisPriority,
}

impl AxisRequest {
    /// Create a primary request.
    pub const fn new(desired: Unit3, freedom: AxisFreedom) -> Self {
        Self {
            desired,
            freedom,
            priority: AxisPriority::Primary,
        }
    }
}

/// Pose seed for a policy that controls the nominal point of contact.
///
/// The locator corrects the seed along the normal and checks the contact
/// witness against the policy's allowed zone.
#[derive(Debug, Clone, Copy)]
pub struct ContactSeed {
    /// Programmed tip at nominal contact.
    pub tip: Point3,
    /// Direction away from the nominal contact into free space.
    pub normal: Unit3,
}

/// Which already located cutter poses can satisfy a policy without re-locating contact.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExplicitAxes {
    /// The policy needs a guide and must run before contact is solved.
    Reject,
    /// Every supplied axis must agree with this part-frame direction.
    Fixed(Unit3),
    /// The strategy solved contact and orientation together.
    Solver,
}

/// Part-frame tool-axis policy, usable behind a shared trait object.
pub trait AxisPolicy: Send + Sync {
    /// Explicit poses bypass guide evaluation, so policies must opt in.
    fn explicit_axes(&self) -> ExplicitAxes {
        ExplicitAxes::Reject
    }

    /// Whether the policy can generate requests for chart and spatial guides.
    fn supports_guides(&self) -> bool {
        true
    }

    /// Request the axis at a guide point.
    fn axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> AxisRequest;

    /// Append this policy's stable identity and all parameters affecting its
    /// requests. The default opts the operation out of caching.
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.mark_uncacheable();
    }

    /// Evaluate and validate a policy request. The pipeline uses this entry point.
    fn try_axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> Result<AxisRequest, AxisPolicyError> {
        Ok(self.axis(at, ctx))
    }

    /// Whether requests use a normal at the located contact.
    fn needs_contact_normal(&self) -> bool {
        false
    }

    /// Whether to prefer a verified analytic source normal at a ball nose contact.
    ///
    /// The pipeline currently supports outward spherical source faces within
    /// the tessellation budget. Other contacts use the standard contact-normal
    /// selection in the planning options.
    fn prefers_source_normal(&self) -> bool {
        false
    }

    /// Whether requests are evaluated against the current located pose.
    fn needs_contact(&self) -> bool {
        self.needs_contact_normal()
    }

    /// Whether a guide denotes a surface contact rather than a tip floor for
    /// this cutter. Such policies seed the locate and may restrict its witness.
    fn controls_contact(&self, _: &Cutter) -> bool {
        false
    }

    /// Resolve the nominal tip at a known guide point and constrained axis.
    /// Only queried when [Self::controls_contact] is true.
    fn contact_seed(
        &self,
        _: &PassPoint,
        _: &AxisCtx<'_>,
        _: Unit3,
    ) -> Result<ContactSeed, AxisPolicyError> {
        Err(AxisPolicyError::new("The axis policy has no contact seed."))
    }

    /// Whether a locate witness in the cutter meridian is in the active
    /// contact zone, allowing the numeric error of the locate.
    fn permits_contact(&self, _: &Cutter, _: ProfilePoint, _: f64) -> bool {
        true
    }

    /// Orientation keys that must be sampled at their original guide arc lengths, in mm.
    ///
    /// Return strictly increasing finite parameters. Keys outside the guide are ignored.
    fn guide_keys(&self) -> &[(f64, Unit3)] {
        &[]
    }

    /// Whether the policy makes the same request at every guide location.
    fn is_constant(&self) -> bool {
        false
    }

    /// Optional operation tilt constraint, applied after collision avoidance.
    fn tilt_limit(&self) -> Option<Admissible> {
        None
    }

    /// Per-pass accessibility search to apply after locating the primary field.
    fn accessible_options(&self) -> Option<&AccessibleOptions> {
        None
    }
}

/// Invalid input to a tool-axis policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxisPolicyError(&'static str);

impl AxisPolicyError {
    /// Create a machinist-readable input error.
    pub const fn new(message: &'static str) -> Self {
        Self(message)
    }
}

impl fmt::Display for AxisPolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for AxisPolicyError {}

/// Compose a primary policy and an optional operation tilt limit.
///
/// The pipeline applies the primary request, collision response, operation
/// tilt limit, and machine projection in that order. The limit is a spherical
/// cone in the part frame. The pipeline rechecks contact and clearance after
/// later stages move an axis.
pub struct AxisStack<'a> {
    primary: &'a dyn AxisPolicy,
    tilt_limit: Option<Admissible>,
}

impl<'a> AxisStack<'a> {
    /// Use the given primary policy.
    pub const fn new(primary: &'a dyn AxisPolicy) -> Self {
        Self {
            primary,
            tilt_limit: None,
        }
    }

    /// Bound the tilt from a part-frame reference by an angle in `[0, π]` radians.
    pub fn max_tilt_from(
        mut self,
        reference: Unit3,
        radians: f64,
    ) -> Result<Self, AxisPolicyError> {
        if !(0.0..=PI).contains(&radians) {
            return Err(AxisPolicyError::new(
                "Operation tilt limit must be between zero and π radians.",
            ));
        }
        self.tilt_limit = Some(Admissible::Cone {
            axis: reference,
            min_tilt: 0.0,
            max_tilt: radians,
            azimuth: None,
        });
        Ok(self)
    }
}

impl AxisPolicy for AxisStack<'_> {
    fn supports_guides(&self) -> bool {
        self.primary.supports_guides()
    }

    fn explicit_axes(&self) -> ExplicitAxes {
        if self.tilt_limit.is_some() {
            ExplicitAxes::Reject
        } else {
            self.primary.explicit_axes()
        }
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/axis-stack");
        h.write_value(&self.tilt_limit);
        self.primary.fingerprint(h);
    }

    fn axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> AxisRequest {
        self.primary.axis(at, ctx)
    }

    fn try_axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> Result<AxisRequest, AxisPolicyError> {
        if self.primary.controls_contact(ctx.cutter)
            && let (Some(env), Some(tilt)) = (ctx.env, self.tilt_limit.as_ref())
        {
            let admissible = TiltedAdmissible {
                tilt,
                machine: env.admissible,
            };
            return self.primary.try_axis(
                at,
                &AxisCtx {
                    cutter: ctx.cutter,
                    tolerance: ctx.tolerance,
                    env: Some(AxisEnv {
                        admissible: &admissible,
                        ..env
                    }),
                },
            );
        }
        self.primary.try_axis(at, ctx)
    }

    fn needs_contact_normal(&self) -> bool {
        self.primary.needs_contact_normal()
    }

    fn prefers_source_normal(&self) -> bool {
        self.primary.prefers_source_normal()
    }

    fn needs_contact(&self) -> bool {
        self.primary.needs_contact()
    }

    fn controls_contact(&self, cutter: &Cutter) -> bool {
        self.primary.controls_contact(cutter)
    }

    fn contact_seed(
        &self,
        at: &PassPoint,
        ctx: &AxisCtx<'_>,
        axis: Unit3,
    ) -> Result<ContactSeed, AxisPolicyError> {
        self.primary.contact_seed(at, ctx, axis)
    }

    fn permits_contact(&self, cutter: &Cutter, contact: ProfilePoint, tolerance: f64) -> bool {
        self.primary.permits_contact(cutter, contact, tolerance)
    }

    fn guide_keys(&self) -> &[(f64, Unit3)] {
        self.primary.guide_keys()
    }

    fn tilt_limit(&self) -> Option<Admissible> {
        self.tilt_limit
            .clone()
            .or_else(|| self.primary.tilt_limit())
    }

    fn accessible_options(&self) -> Option<&AccessibleOptions> {
        self.primary.accessible_options()
    }
}

struct TiltedAdmissible<'a> {
    tilt: &'a Admissible,
    machine: &'a dyn AdmissibleAxes,
}

impl AdmissibleAxes for TiltedAdmissible<'_> {
    fn project(&self, desired: Unit3) -> Projection {
        let limited = self.tilt.project(desired);
        let projected = self.machine.project(limited.axis);
        if limited.error_rad.is_finite()
            && projected.error_rad.is_finite()
            && self.tilt.project(projected.axis).error_rad <= 1.0e-12
        {
            Projection {
                axis: projected.axis,
                error_rad: desired.angle_to(&projected.axis),
            }
        } else {
            Projection {
                axis: desired,
                error_rad: f64::INFINITY,
            }
        }
    }
}

/// Keep the axes supplied by a pose solver. Machine limits and clearance
/// checks still apply. This policy cannot generate axes for guides.
#[derive(Debug, Clone, Copy, Default)]
pub struct SolverAxes;

impl AxisPolicy for SolverAxes {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/solver-axes");
    }

    fn explicit_axes(&self) -> ExplicitAxes {
        ExplicitAxes::Solver
    }

    fn supports_guides(&self) -> bool {
        false
    }

    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        // Raw preview only. Planning rejects guides before evaluation.
        AxisRequest::new(at.chart_normal, AxisFreedom::Exact)
    }

    fn try_axis(&self, _: &PassPoint, _: &AxisCtx<'_>) -> Result<AxisRequest, AxisPolicyError> {
        Err(AxisPolicyError::new(
            "Solver axes require explicit tool poses.",
        ))
    }
}

/// A constant, exact tool axis.
#[derive(Debug, Clone, Copy)]
pub struct Fixed(pub Unit3);

impl AxisPolicy for Fixed {
    fn explicit_axes(&self) -> ExplicitAxes {
        ExplicitAxes::Fixed(self.0)
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/fixed-axis");
        h.write_value(&self.0);
    }

    fn axis(&self, _: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        AxisRequest::new(self.0, AxisFreedom::Exact)
    }

    fn is_constant(&self) -> bool {
        true
    }
}

/// The chart's outward direction, with machine projection allowed.
#[derive(Debug, Clone, Copy, Default)]
pub struct ChartNormal;

impl AxisPolicy for ChartNormal {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/chart-normal");
    }

    fn axis(&self, at: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        AxisRequest::new(at.chart_normal, AxisFreedom::Flexible)
    }
}

/// Reachable part-frame tool-axis directions, independent of machine lowering.
pub trait AdmissibleAxes: Send + Sync {
    /// Project onto the nearest reachable axis. Empty sets report infinite error.
    fn project(&self, desired: Unit3) -> Projection;

    /// Append stable content for this reachable set and any machine data
    /// used by planning. The default opts the operation out of caching.
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.mark_uncacheable();
    }

    /// Whether the direction is reachable within the given angular tolerance in radians.
    fn contains(&self, axis: Unit3, tol: f64) -> bool {
        tol.is_finite() && tol >= 0.0 && self.project(axis).error_rad <= tol
    }

    /// Machine and mounting for joint-rate checks, when available.
    fn machine(&self) -> Option<MachineAdmissible<'_>> {
        None
    }
}

impl AdmissibleAxes for Admissible {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/admissible");
        h.write_value(self);
    }

    fn project(&self, desired: Unit3) -> Projection {
        Admissible::project(self, desired)
    }
}

/// Exact part-frame projection for a configured machine and setup.
///
/// Uses the travel-boundary solver for nonmeridional rotary chains with
/// limited travel, where a standard spherical band may include unreachable
/// directions.
#[derive(Debug, Clone, Copy)]
pub struct MachineAdmissible<'a> {
    /// Machine geometry and the joint profiles.
    pub model: &'a MachineModel,
    /// Part mounting and physical setup references.
    pub setup: &'a Setup,
}

impl AdmissibleAxes for MachineAdmissible<'_> {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/machine-admissible");
        h.write_value(&self.setup.work_from_part);
        h.write_value(&self.setup.work_offset);
        h.write_value(&self.setup.gauge_lengths);
        h.write_value(&self.setup.start_joints);
        h.write_value(self.model.machine().rotary_axes());
        h.write_u64(self.model.rotaries().len() as u64);
        for rotary in self.model.rotaries() {
            match rotary.travel {
                RotaryTravel::Continuous => h.write_str("continuous"),
                RotaryTravel::Limited { min, max } => {
                    h.write_str("limited");
                    h.write_f64(min);
                    h.write_f64(max);
                }
            }
        }
        h.write_u64(self.model.linear().len() as u64);
        for axis in self.model.linear() {
            h.write_str(axis.name.as_str());
            h.write_value(&[axis.min, axis.max, axis.max_velocity, axis.max_acceleration]);
            h.write_value(&axis.wrapped);
        }
    }

    fn project(&self, desired: Unit3) -> Projection {
        Admissible::project_for_machine(self.model, self.setup, desired)
    }

    fn machine(&self) -> Option<MachineAdmissible<'_>> {
        Some(*self)
    }
}
