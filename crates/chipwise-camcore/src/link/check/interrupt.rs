use super::*;
use crate::{
    axis::{Admissible, ChartNormal},
    chart::PlaneChart,
    pattern::{LineDirection, ParallelLines},
    pipeline::{CancellationToken, CollisionResponse, MoveFeeds},
};
use chipwise_contact::{
    BoundaryPoint, BoundaryTriangle, ClearanceScene, ContactError, ObstacleKind,
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter};
use chipwise_geom::{Bvh, Rigid, TriMesh, glam::DQuat, tolerance::ToleranceBudget};
use chipwise_stockview::{AnalyticStock, SourceLog, StockDistance};
use chipwise_toolpath::{OpId, ToolId};

// Stop only once the real mesh sweep asks for its initial boundary seed.
// Delegate everything, including the stop, to the logged stock source.
struct Interrupt<'a>(StockDistance<'a>, CancellationToken);
impl DistanceSource for Interrupt<'_> {
    fn bounds(&self) -> Option<Aabb3> {
        self.0.bounds()
    }
    fn contains(&self, point: Point3) -> bool {
        self.0.contains(point)
    }
    fn nearest_boundary(&self, point: Point3) -> Option<BoundaryPoint> {
        self.0.nearest_boundary(point)
    }
    fn nearest_boundary_until(
        &self,
        point: Point3,
        flag: &AtomicBool,
    ) -> Result<Option<BoundaryPoint>, ContactError> {
        assert!(std::ptr::eq(flag, self.1.flag()));
        self.1.cancel();
        self.0.nearest_boundary_until(point, flag)
    }
    fn boundary_candidates(
        &self,
        bounds: &Aabb3,
        visit: &mut dyn FnMut(BoundaryTriangle),
    ) -> Result<(), ContactError> {
        self.0.boundary_candidates(bounds, visit)
    }
}

fn run(
    certificates: &StockCertificates,
    interrupt: bool,
    log: &SourceLog,
) -> Result<bool, PlanError> {
    let bounds = Aabb3 {
        min: Point3::ZERO,
        max: Point3::splat(4.),
    };
    let blank = StockBlank::Box(bounds);
    let stock = AnalyticStock::new(blank, 0.01).unwrap();
    let cancel = CancellationToken::default();
    let mesh = TriMesh::new(vec![], vec![], vec![], vec![], Default::default()).unwrap();
    let bvh = Bvh::new(&mesh);
    let scene = ClearanceScene::new();
    let assembly = Assembly::new(
        Cutter::new(CutterShape::Ball { diameter: 1.0 }, 3.0).unwrap(),
        AssemblyGeometry {
            stickout: 5.0,
            shank_diameter: 1.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let pattern = ParallelLines {
        angle: 0.0,
        stepover: 1.0,
        direction: LineDirection::OneWay,
        extend: 0.0,
    };
    let job = OpInput {
        op: OpId("interrupted sweep".into()),
        tool: ToolId("ball".into()),
        chart: &chart,
        region: None,
        pattern: &pattern,
        policy: &ChartNormal,
        projection: crate::pipeline::Projection::ToolAxis,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 0.0,
        feeds: MoveFeeds {
            cut: 120.0,
            lead: 120.0,
            plunge: 120.0,
            ramp: 120.0,
            link: 120.0,
            retract: 120.0,
            rapid: None,
        },
        clearance_margin: 2.0,
        parameters: Default::default(),
    };
    let env = PlanEnv {
        part: &mesh,
        part_bvh: &bvh,
        scene: &scene,
        assembly: &assembly,
        admissible: &Admissible::All,
        tolerance: ToleranceBudget::finishing(),
        stock: Some(&stock),
        pose_obstacles: None,
        cancellation: cancel.clone(),
        progress: None,
    };

    let mut scenes = std::sync::Arc::into_inner(
        stock
            .logged_clearance_scenes(scene.backend(), log.clone())
            .unwrap(),
    )
    .unwrap();
    if interrupt {
        scenes.solid = ClearanceScene::new();
        scenes
            .solid
            .add_source(
                "stock",
                ObstacleKind::Fixture,
                Interrupt(scenes.source.clone(), cancel),
                0.,
                0.,
            )
            .unwrap();
    }
    let fixed = ClearanceChecker::new(&scene, &assembly, SweepOptions::default()).unwrap();
    let checks = Checks {
        proof: None,
        job: &job,
        env: &env,
        options: &LinkOptions::default(),
        scene_checked: false,
        prepared_contacts: Default::default(),
        fixture_relink: false,
        bands: &assembly.bounding_cylinders(),
        stock_support: &corners(bounds),
        support_cache: &SupportCache::default(),
        line_certificates: &LineCertificates::default(),
        material: Default::default(),
        stock_certificates: certificates,
        cut_track: &CutTrack::default(),
        virtual_stock: false,
        test_fault: Default::default(),
        fixed: &fixed,
        avoid: None,
        machine: Default::default(),
        stock_bounds: Some(bounds),
        stock_blank: Some(blank),
        stock: Some(&scenes),
        local_stock: None,
        entry_screen: None,
        incoming_stock: Some(&stock),
        live: None,
        finish_stock: None,
        count: &AtomicUsize::new(0),
        radius: 5.,
        travel_clearance: 2.,
        entry_gouge: AtomicU64::new(f64::NAN.to_bits()),
        entry_held: AtomicBool::new(false),
        boundary_held: AtomicBool::new(false),
    };
    let motion = Motion::line(
        Point3::new(1., 2., 3.9),
        Point3::new(3., 2., 3.9),
        Unit3::Z,
        MoveKind::Rapid,
    )
    .unwrap();
    checks.stock_clear(motion, false, 0.01)
}

#[test]
fn interrupted_link_sweep_cannot_certify_the_retry() {
    let certificates = StockCertificates::default();
    let partial = SourceLog::default();
    let error = run(&certificates, true, &partial).unwrap_err();
    assert_eq!(error.stage, Stage::Linking);
    assert!(matches!(error.kind, PlanErrorKind::Cancelled));
    assert!(partial.freeze().is_none());
    assert!(certificates.entries.lock().unwrap().is_empty());
    let retry = SourceLog::default();
    let fresh = SourceLog::default();
    let clear = run(&certificates, false, &retry).unwrap();
    assert!(!clear, "the rapid intersects the top of the box");
    assert_eq!(
        clear,
        run(&StockCertificates::default(), false, &fresh).unwrap()
    );
    assert_eq!(certificates.hits(), 0);
    assert_eq!(certificates.entries.lock().unwrap().len(), 1);
    assert!(!retry.reads().is_empty());
    assert!(retry.freeze().is_some());
    assert_eq!(retry.reads(), fresh.reads());
}
