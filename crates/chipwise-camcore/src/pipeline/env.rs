//! Shared operation configuration and borrowed planning services.

use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use chipwise_contact::ClearanceScene;
use chipwise_cutter::Assembly;
use chipwise_geom::{Bvh, Point3, TriMesh, plane2d::Region2, tolerance::ToleranceBudget};
use chipwise_toolpath::{Feed, MoveKind, OpId, ToolId, Toolpath};

use crate::{
    axis::{AdmissibleAxes, AxisPolicy},
    chart::Chart,
    pattern::Pattern,
};

use super::{PlanError, PlanErrorKind, Stage};

/// Placeholder for WP-13's `chipwise-stockview` stock view.
pub trait StockSource: Send + Sync {
    /// Part-frame vertices of a convex bound enclosing any remaining stock.
    /// The direct linker uses this conservative enclosure for rapid traversal.
    fn clearance_vertices(&self) -> &[Point3];
}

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

/// Shared services and state for one operation.
pub struct PlanEnv<'a> {
    /// Finished part mesh.
    pub part: &'a TriMesh,
    /// Acceleration structure for the part above.
    pub part_bvh: &'a Bvh<'a>,
    /// Part, fixtures and other obstacles. Part allowance must match the operation.
    pub scene: &'a ClearanceScene<'a>,
    /// Cutting geometry and non-cutting components.
    pub assembly: &'a Assembly,
    /// Machine-profile reachable axes in the part frame.
    pub admissible: &'a dyn AdmissibleAxes,
    /// Operation's error budget in millimetres.
    pub tolerance: ToleranceBudget,
    /// Incoming stock, if supplied.
    pub stock: Option<&'a mut dyn StockSource>,
    /// Polled by the planner.
    pub cancellation: CancellationToken,
    /// Optional callback for stage progress.
    pub progress: Option<&'a dyn ProgressSink>,
}

impl PlanEnv<'_> {
    pub(super) fn progress(&self, fraction: f64, stage: Stage) {
        if let Some(progress) = self.progress {
            progress.report(fraction, stage);
        }
    }

    pub(super) fn bound_vertices(&self) -> impl Iterator<Item = Point3> + '_ {
        let stock = self
            .stock
            .as_deref()
            .map_or(&[][..], StockSource::clearance_vertices);
        self.part.vertices().iter().chain(stock).copied()
    }
}

/// Action when a motion cannot be cleared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CollisionResponse {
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
    /// Behavior when clearance is unavailable.
    pub collision_response: CollisionResponse,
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

/// A planned operation, typically implemented by selecting shared stages.
pub trait Strategy: Send + Sync {
    /// Plan one operation in the part frame.
    fn plan(&self, job: &OpInput<'_>, env: &mut PlanEnv<'_>) -> Result<Toolpath, PlanError>;
}
