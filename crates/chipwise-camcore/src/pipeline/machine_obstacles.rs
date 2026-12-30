//! Machine bodies and joint travel as pose-dependent planning obstacles.

use std::sync::OnceLock;

use chipwise_contact::{
    BoundaryPoint, BoundaryTriangle, ClearanceScene, ContactError, DistanceSource, ToolPose,
};
use chipwise_cutter::Assembly;
use chipwise_geom::{Aabb3, Bvh, Point3, Unit3};
use chipwise_kinematics::{Joints, MachineHit, MachineModel, MachinePoseClearance, Setup};
use chipwise_stockview::{AnalyticStock, StockDistance, StockView, motion};

use super::{FingerprintHasher, PoseHit, PoseHitKind, PoseObstacles};

/// The machine profile's bodies and linear travel for one tool and setup.
///
/// Build it after the scene is complete and pass it as
/// [`PlanEnv::pose_obstacles`](super::PlanEnv::pose_obstacles). The same
/// scene, stock snapshot and assembly must be used for planning.
pub struct MachineObstacles<'a> {
    clearance: MachinePoseClearance<'a>,
    model: &'a MachineModel,
    setup: Setup,
    tool: String,
    near: Joints,
}

impl<'a> MachineObstacles<'a> {
    /// Prepare the machine for planning queries. `near` selects the inverse
    /// branch: pass the operation's physical index, or the preceding machine
    /// position. Returns `None` when the profile has no bodies and the setup
    /// has no known linear travel. An unusable profile or mounting also
    /// returns `None`, and lowering reports it.
    pub fn new(
        model: &'a MachineModel,
        setup: &Setup,
        tool: &str,
        assembly: &Assembly,
        scene: &'a ClearanceScene<'a>,
        stock: Option<&'a LazyStockDistance<'a>>,
        near: Joints,
    ) -> Option<Self> {
        let stock = stock.map(|stock| stock as &dyn DistanceSource);
        let clearance =
            MachinePoseClearance::new(model, setup, tool, assembly, scene, stock, near).ok()??;
        Some(Self {
            clearance,
            model,
            setup: setup.clone(),
            tool: tool.into(),
            near,
        })
    }
}

impl PoseObstacles for MachineObstacles<'_> {
    fn pose_hit(&self, tip: Point3, axis: Unit3) -> Option<PoseHit> {
        self.clearance.pose_hit(tip, axis).map(hit)
    }

    fn motion_hit(&self, from: ToolPose, to: ToolPose) -> Option<PoseHit> {
        self.clearance
            .motion_hit((from.tip, from.axis), (to.tip, to.axis))
            .map(hit)
    }

    fn path_hit_from(&self, near: ToolPose, poses: &[ToolPose]) -> Option<PoseHit> {
        self.clearance
            .path_hit_from(
                (near.tip, near.axis),
                poses.iter().map(|pose| (pose.tip, pose.axis)),
            )
            .map(hit)
    }

    fn safe_height(&self, tip: Point3, axis: Unit3) -> Option<f64> {
        self.clearance.safe_height(tip, axis)
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        // The scene, stock and assembly are part of the operation's own key.
        h.write_str("chipwise/machine-obstacles/1");
        h.write_value(self.model.machine());
        h.write_value(&self.setup.work_from_part);
        h.write_value(&self.setup.work_offset);
        h.write_value(&self.setup.table_from_work);
        h.write_value(&self.setup.gauge_lengths.get(&self.tool));
        h.write_value(&self.near);
    }
}

fn hit(found: MachineHit) -> PoseHit {
    let location = found.tip();
    match found {
        MachineHit::Collision(collision) => PoseHit {
            kind: PoseHitKind::Body,
            first: collision.first,
            second: collision.second,
            location,
            unresolved: collision.unresolved,
        },
        MachineHit::Travel { joint, .. } => PoseHit {
            kind: PoseHitKind::Travel,
            first: format!("{} axis", joint.as_str()),
            second: String::new(),
            location,
            unresolved: false,
        },
    }
}

/// Incoming stock for machine-body checks, bounded without building its
/// boundary. The boundary is prepared on the first query that reaches it,
/// which a body outside the stock's enclosure never does.
pub struct LazyStockDistance<'a> {
    view: &'a dyn StockView,
    bounds: Option<Aabb3>,
    source: OnceLock<Option<StockDistance<'a>>>,
}

impl<'a> LazyStockDistance<'a> {
    /// Missing sampled material still has an original stock enclosure.
    pub fn new(view: &'a dyn StockView) -> Option<Self> {
        let bounds = motion::enclosure(view)
            .and_then(|blank| {
                AnalyticStock::new(blank, chipwise_contact::SweepOptions::default().tolerance).ok()
            })
            .and_then(|stock| stock.material_bounds())?;
        Some(Self {
            view,
            bounds: Some(bounds),
            source: OnceLock::new(),
        })
    }

    fn source(&self) -> Option<&StockDistance<'a>> {
        self.source
            .get_or_init(|| {
                let blank = motion::machine_enclosure(self.view)?;
                AnalyticStock::new(blank, chipwise_contact::SweepOptions::default().tolerance)
                    .ok()?
                    .owned_distance()
                    .ok()
            })
            .as_ref()
    }
}

impl DistanceSource for LazyStockDistance<'_> {
    fn bounds(&self) -> Option<Aabb3> {
        self.bounds
    }

    fn nearest_boundary(&self, point: Point3) -> Option<BoundaryPoint> {
        self.source()?.nearest_boundary(point)
    }

    fn boundary_candidates(
        &self,
        bounds: &Aabb3,
        visit: &mut dyn FnMut(BoundaryTriangle),
    ) -> Result<(), ContactError> {
        // An unavailable boundary cannot certify clearance.
        self.source()
            .ok_or_else(|| ContactError::Clearance {
                location: bounds.center(),
                message: "Cannot query incoming stock for machine clearance.".into(),
            })?
            .boundary_candidates(bounds, visit)
    }

    fn boundary_bvh(&self) -> Option<&Bvh<'_>> {
        self.source()?.boundary_bvh()
    }

    fn contains(&self, point: Point3) -> bool {
        // Treat an unavailable boundary as occupied.
        self.source().is_none_or(|source| source.contains(point))
    }
}
