//! Shared operation configuration and borrowed planning services.

use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use chipwise_contact::{ClearanceScene, ObstacleKind, ToolPose};
use chipwise_cutter::Assembly;
use chipwise_geom::{
    Aabb3, Bvh, Point3, TriMesh, Unit3, plane2d::Region2, tolerance::ToleranceBudget,
};
use chipwise_stockview::StockView;
use chipwise_toolpath::{Feed, MoveKind, OpId, ToolId};
use serde::{Deserialize, Serialize};

use crate::{
    axis::{AdmissibleAxes, AxisPolicy},
    chart::Chart,
    pattern::Pattern,
};

use super::{FingerprintHasher, PlanError, PlanErrorKind, Stage};

/// Shared cancellation flag for an operation.
#[derive(Debug, Clone, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    /// Request cancellation at the next cancellation check.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether cancellation was requested.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// The flag itself, for work that polls an atomic.
    pub fn flag(&self) -> &AtomicBool {
        &self.0
    }

    /// Return the operation's cancellation error if requested.
    pub fn check(&self, op: &OpId, stage: Stage) -> Result<(), PlanError> {
        if self.is_cancelled() {
            Err(PlanError::new(
                op,
                stage,
                None,
                PlanErrorKind::Cancelled,
                "Planning was cancelled.",
            ))
        } else {
            Ok(())
        }
    }
}

/// Ordered stage updates on the planning caller.
pub trait ProgressSink: Send + Sync {
    /// Report a fraction of operation completion in `[0, 1]` and a stage.
    fn report(&self, fraction: f64, stage: Stage);
}

/// What a pose-dependent obstacle provider found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PoseHitKind {
    /// Two bodies touch or cannot be certified clear.
    Body,
    /// A machine joint would leave its travel.
    Travel,
}

/// A blocked or uncertified pose or chord reported by [`PoseObstacles`].
#[derive(Debug, Clone, PartialEq)]
pub struct PoseHit {
    /// Classification for diagnostics and reports.
    pub kind: PoseHitKind,
    /// The moving body, tool component or joint.
    pub first: String,
    /// The other body, fixture, part or stock. Empty for travel.
    pub second: String,
    /// Programmed part-frame tip at the finding.
    pub location: Point3,
    /// Clearance could not be established and no contact was witnessed.
    pub unresolved: bool,
}

impl std::fmt::Display for PoseHit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.kind {
            PoseHitKind::Travel => write!(f, "{} would leave its travel", self.first),
            PoseHitKind::Body if self.unresolved => write!(
                f,
                "{} could not be certified clear of {}",
                self.first, self.second
            ),
            PoseHitKind::Body => write!(f, "{} cannot clear {}", self.first, self.second),
        }
    }
}

/// Obstacles whose part-frame placement depends on the tool pose, such as
/// machine bodies and joint travel.
///
/// The planner consults the provider wherever it checks the fixed scene: at
/// resolved samples, on cutting chords and for each recovery candidate.
/// Verdicts must be a function of the query alone so that planning stays
/// deterministic across threads. A provider predicts the machine for
/// planning. Lowering remains the authority for emitted motion.
pub trait PoseObstacles: Send + Sync {
    /// A finding if the pose cannot be certified available, else `None`.
    fn pose_hit(&self, tip: Point3, axis: Unit3) -> Option<PoseHit>;

    /// A finding on the chord between two poses, else `None`. The tip
    /// follows the line between them.
    fn motion_hit(&self, from: ToolPose, to: ToolPose) -> Option<PoseHit>;

    /// A finding on the chords through `poses`, in order, else `None`,
    /// judged on the rotary branch the machine continues on from `near`:
    /// the pose the motion leaves from in the program. A machine with more
    /// than one way to reach an axis can meet different bodies on each, and
    /// lowering keeps the one continuous with the move before. The default
    /// asks [`Self::motion_hit`] chord by chord, for a provider whose
    /// verdict does not depend on the branch.
    fn path_hit_from(&self, near: ToolPose, poses: &[ToolPose]) -> Option<PoseHit> {
        let _ = near;
        poses
            .windows(2)
            .find_map(|pair| self.motion_hit(pair[0], pair[1]))
    }

    /// The machine's own safe height for a retract from `tip` along `axis`:
    /// the distance along the axis at which the retract reaches the top of
    /// travel, as a retract to home Z or to the limit does, with the way up
    /// clear of machine bodies. `None` when it cannot be determined, as the
    /// default says. The linker climbs there only after every lower route
    /// between two pieces has been refused, and checks that route as any
    /// other.
    fn safe_height(&self, tip: Point3, axis: Unit3) -> Option<f64> {
        let _ = (tip, axis);
        None
    }

    /// Append stable content for every input that affects a verdict. The
    /// default opts the operation out of caching.
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.mark_uncacheable();
    }
}

/// Shared services and state for one operation.
pub struct PlanEnv<'a> {
    /// Finished part mesh.
    pub part: &'a TriMesh,
    /// Acceleration structure for the part above.
    pub part_bvh: &'a Bvh<'a>,
    /// Fixed part-frame obstacles. Register the finished part with the
    /// operation's allowance and any stock, fixtures, or fixed machine
    /// bodies that need clearance checks.
    pub scene: &'a ClearanceScene<'a>,
    /// Machine bodies and travel at each pose. `None` checks the fixed scene only.
    pub pose_obstacles: Option<&'a dyn PoseObstacles>,
    /// Cutting geometry and non-cutting components.
    pub assembly: &'a Assembly,
    /// Machine-profile reachable axes in the part frame.
    pub admissible: &'a dyn AdmissibleAxes,
    /// Operation's error budget in millimetres.
    pub tolerance: ToleranceBudget,
    /// Incoming in-process stock snapshot, if supplied.
    pub stock: Option<&'a dyn StockView>,
    /// Polled by the planner.
    pub cancellation: CancellationToken,
    /// Optional callback for stage progress.
    pub progress: Option<&'a dyn ProgressSink>,
}

impl PlanEnv<'_> {
    pub(crate) fn fixture_bounds(&self) -> impl Iterator<Item = Aabb3> + '_ {
        self.scene
            .obstacles()
            .filter(|obstacle| obstacle.kind == ObstacleKind::Fixture)
            .filter_map(|obstacle| {
                obstacle
                    .source
                    .bounds()
                    .map(|bounds| bounds.expanded(obstacle.required_clearance))
            })
    }

    pub(super) fn progress(&self, fraction: f64, stage: Stage) {
        if let Some(progress) = self.progress {
            progress.report(fraction, stage);
        }
    }

    // A support plane needs only the material enclosure. Defer contouring
    // until the linker needs detailed swept clearance.
    pub(crate) fn stock_bounds(&self) -> Option<Aabb3> {
        self.stock.and_then(StockView::material_bounds)
    }

    /// Part vertices and the corners of the incoming stock's conservative
    /// AABB, obtained from `stock_bounds` for the current snapshot.
    pub(crate) fn bound_vertices(&self, stock: Option<Aabb3>) -> impl Iterator<Item = Point3> + '_ {
        let stock_corners = stock.into_iter().flat_map(|bounds| {
            let Aabb3 { min, max } = bounds;
            [
                min,
                Point3::new(max.x, min.y, min.z),
                Point3::new(min.x, max.y, min.z),
                Point3::new(max.x, max.y, min.z),
                Point3::new(min.x, min.y, max.z),
                Point3::new(max.x, min.y, max.z),
                Point3::new(min.x, max.y, max.z),
                max,
            ]
        });
        self.part.vertices().iter().copied().chain(stock_corners)
    }
}

/// Action when a motion cannot be cleared.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum CollisionResponse<'a> {
    /// Search nearest-first over projected rings around the primary direction.
    TiltAway {
        /// Maximum departure from the primary direction in radians.
        max_tilt: f64,
        /// Number of evenly spaced azimuths on each ring.
        directions: usize,
    },
    /// Move the tool along its spindle direction, leaving material behind.
    Lift {
        /// Maximum lift in millimetres.
        max: f64,
    },
    /// Try the responses in order. Trim and Fail end the search.
    /// An exhausted chain fails at the blocked pose or chord.
    Sequence(&'a [CollisionResponse<'a>]),
    /// Split the pass and drop colliding samples or uncertified chords.
    Trim,
    /// Fail planning with the collision location.
    Fail,
}

/// Tool-tip feeds in mm/min. `None` for rapids selects machine rapid speed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveFeeds {
    /// Cutting feed.
    pub cut: f64,
    /// Lead feed.
    pub lead: f64,
    /// Axial entry feed.
    pub plunge: f64,
    /// Ramped entry feed.
    pub ramp: f64,
    /// Fed link speed.
    pub link: f64,
    /// Fed withdrawal speed.
    pub retract: f64,
    /// Optional programmed rapid traverse speed.
    pub rapid: Option<f64>,
}

impl MoveFeeds {
    /// Convert a move intent to its canonical tool-tip feed.
    pub fn for_kind(self, kind: MoveKind) -> Feed {
        let value = match kind {
            MoveKind::Cut => self.cut,
            MoveKind::Lead => self.lead,
            MoveKind::Plunge => self.plunge,
            MoveKind::Ramp => self.ramp,
            MoveKind::Link => self.link,
            MoveKind::Retract => self.retract,
            MoveKind::Rapid => return self.rapid.map_or(Feed::Rapid, Feed::PerMinute),
        };
        Feed::PerMinute(value)
    }
}

/// Operation inputs. A strategy can supply its own pattern and parameters.
#[derive(Clone)]
pub struct OpInput<'a> {
    /// Operation identifier.
    pub op: OpId,
    /// Tool identifier for canonical motion.
    pub tool: ToolId,
    /// Chart for this operation.
    pub chart: &'a dyn Chart,
    /// Optional filled chart-space region.
    pub region: Option<&'a Region2>,
    /// Pass generator.
    pub pattern: &'a dyn Pattern,
    /// Desired tool-axis policy.
    pub policy: &'a dyn AxisPolicy,
    /// Contact projection used by guide passes without an override.
    pub projection: Projection,
    /// Fit and recheck constant-axis located cutting curves within the fitting share.
    pub fit_located_arcs: bool,
    /// Behavior when clearance is unavailable.
    pub collision_response: CollisionResponse<'a>,
    /// Stock to leave on the part, in mm.
    pub allowance: f64,
    /// Default chart level for patterns that do not specify their own depth.
    pub depth: f64,
    /// Entry, cut and traversal feeds.
    pub feeds: MoveFeeds,
    /// Additional distance past the bounds of the part and stock for entry and retract, in mm.
    pub clearance_margin: f64,
    /// Strategy-defined numeric parameters, ordered for stable consumption.
    pub parameters: BTreeMap<String, f64>,
}

impl OpInput<'_> {
    /// Check each supplied direction before accepting motion that bypasses guide evaluation.
    /// Reorienting a solved pose could move the contact point.
    pub fn check_explicit_axis(&self, tip: Point3, axis: Unit3) -> Result<(), PlanError> {
        use crate::axis::ExplicitAxes;
        let message = match self.policy.explicit_axes() {
            ExplicitAxes::Solver => return Ok(()),
            ExplicitAxes::Fixed(expected) if expected.angle_to(&axis) <= 1e-9 => return Ok(()),
            ExplicitAxes::Fixed(_) => {
                "The solved tool axis disagrees with the requested fixed direction."
            }
            ExplicitAxes::Reject => {
                "This axis policy requires guides. Use solver axes or a matching fixed direction for solved poses."
            }
        };
        Err(PlanError::new(
            &self.op,
            Stage::AxisPolicy,
            Some(tip),
            PlanErrorKind::AxisPolicyConflict,
            message,
        ))
    }
}

/// How a guide becomes a tool-tip path. Directions point toward the start of
/// the locate line and are independent of the tool's spindle direction.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Projection {
    /// Locate along the selected tool axis.
    #[default]
    ToolAxis,
    /// Locate along the same part-frame direction at every point.
    Fixed(Unit3),
    /// Locate along directions supplied at the original guide vertices.
    /// Chart paths use one direction at each segment junction, including both
    /// ends. Directions interpolate on the shortest spherical arc.
    PerVertex(Vec<Unit3>),
    /// Locate along the outward chart normal at each guide vertex.
    ChartNormal,
    /// Use the supplied tool-tip geometry and run pose and swept checks.
    CheckOnly,
    /// Check exact planar curves without tessellating their fixed tool axis.
    /// With trimming, retain dense stations wherever a whole interval cannot
    /// be certified for selection and clearance. Other charts or axis policies
    /// use the normal check-only path.
    CheckOnlyAnalytic,
}
