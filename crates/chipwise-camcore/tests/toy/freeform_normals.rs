use super::*;
use chipwise_camcore::{
    axis::Admissible,
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{PlanStats, Projection, ResolvedOperation},
};
use chipwise_geom::Polyline3;

const DEPTH: f64 = 0.42;
const HALF_WIDTH: f64 = 1.16;
const ROWS: [f64; 6] = [-1.04, -0.63, -0.22, 0.19, 0.60, 1.01];
const RADIUS: f64 = 0.45;
const LEAN_POLICY: LeadLean = LeadLean {
    lead: 12.0_f64.to_radians(),
    lean: 9.0_f64.to_radians(),
};

// An asymmetric patch with different curvatures along and across the feed.
// The cross and cubic terms vary the principal directions over a raster row.
fn height(x: f64, y: f64) -> f64 {
    1.0 - 0.155 * x * x - 0.205 * y * y + 0.055 * x * y + 0.018 * x.powi(3) - 0.013 * y.powi(3)
        + 0.012 * x * y * y
}

fn normal_at(x: f64, y: f64) -> Unit3 {
    let dx = -0.31 * x + 0.055 * y + 0.054 * x * x + 0.012 * y * y;
    let dy = -0.41 * y + 0.055 * x - 0.039 * y * y + 0.024 * x * y;
    Unit3::new(Vec3::new(-dx, -dy, 1.0)).unwrap()
}

fn bump() -> TriMesh {
    const DIVISIONS: u32 = 48;
    const WIDTH: f64 = 3.84;
    let coord = |i| WIDTH * (f64::from(i) / f64::from(DIVISIONS) - 0.5);
    let vertices = (0..=DIVISIONS)
        .flat_map(|row| {
            (0..=DIVISIONS).map(move |col| {
                let (x, y) = (coord(col), coord(row));
                Point3::new(x, y, height(x, y))
            })
        })
        .collect();
    let triangles = (0..DIVISIONS)
        .flat_map(|row| {
            (0..DIVISIONS).flat_map(move |col| {
                let a = row * (DIVISIONS + 1) + col;
                let b = a + 1;
                let c = a + DIVISIONS + 1;
                let d = c + 1;
                if (row + col) % 2 == 0 {
                    [[a, b, d], [a, d, c]]
                } else {
                    [[a, b, c], [b, d, c]]
                }
            })
        })
        .collect();
    mesh(vertices, triangles)
}

struct BumpRaster;

impl Pattern for BumpRaster {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(ROWS
            .into_iter()
            .enumerate()
            .map(|(i, y)| Pass::Guide {
                info: PassInfo::cut(i as u32, DEPTH),
                path: Polyline3::new(
                    [-HALF_WIDTH, HALF_WIDTH]
                        .map(|x| Point3::new(x, y, DEPTH))
                        .to_vec(),
                )
                .unwrap(),
                projection: None,
            })
            .collect())
    }
}

fn bump_assembly() -> Assembly {
    Assembly::new(
        Cutter::new(
            CutterShape::Ball {
                diameter: 2.0 * RADIUS,
            },
            2.4,
        )
        .unwrap(),
        AssemblyGeometry {
            stickout: 3.4,
            shank_diameter: 2.0 * RADIUS,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn bump_budget() -> ToleranceBudget {
    BUDGET.scaled_to(0.045).unwrap()
}

fn resolve_bump(part: &TriMesh, workers: usize) -> (ResolvedOperation, PlanStats) {
    let part_bvh = Bvh::new(part);
    let mut scene = ClearanceScene::new();
    scene.add_part("bicubic bump", part, 0.0, 0.0).unwrap();
    let assembly = bump_assembly();
    let chart = sphere_chart();
    let job = OpInput {
        op: OpId("bicubic-bump".into()),
        tool: ToolId("ball-nose".into()),
        chart: &chart,
        region: None,
        pattern: &BumpRaster,
        policy: &LEAN_POLICY,
        projection: Projection::Fixed(Unit3::Z),
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: DEPTH,
        feeds: MoveFeeds {
            cut: 120.0,
            lead: 100.0,
            plunge: 80.0,
            ramp: 100.0,
            link: 120.0,
            retract: 200.0,
            rapid: None,
        },
        clearance_margin: 1.25,
        parameters: Default::default(),
    };
    let env = PlanEnv {
        pose_obstacles: None,
        part,
        part_bvh: &part_bvh,
        scene: &scene,
        assembly: &assembly,
        admissible: &Admissible::All,
        tolerance: bump_budget(),
        stock: None,
        cancellation: Default::default(),
        progress: None,
    };
    ThreadPoolBuilder::new()
        .num_threads(workers)
        .build()
        .unwrap()
        .install(|| pipeline::resolve_with_stats(&job, &env, &PlanOptions::default()).unwrap())
}

#[test]
fn freeform_height_coupon_resolves_smooth_normals() {
    let part = bump();
    assert!(
        part.faces()
            .iter()
            .all(|face| face.hint == SurfaceHint::Freeform)
    );
    let (resolved, one) = resolve_bump(&part, 1);
    let (parallel, many) = resolve_bump(&part, 3);
    assert_eq!(resolved, parallel);
    assert_eq!(one.work, many.work);
    assert_eq!(one.work.policy_splits, 0);
    assert_eq!(resolved.passes.len(), ROWS.len());
    let limit = bump_budget().share(ToleranceStage::Orientation);
    let reach = bump_assembly().reach();
    let (sin_lead, cos_lead) = LEAN_POLICY.lead.sin_cos();
    let (sin_lean, cos_lean) = LEAN_POLICY.lean.sin_cos();
    for pass in &resolved.passes {
        assert_eq!((pass.split_before, pass.split_after), (None, None));
        let s = pass.guide_parameters.as_ref().unwrap();
        assert_eq!(s[0], 0.0);
        assert!((s.last().unwrap() - 2.0 * HALF_WIDTH).abs() < 1e-12);
        for sample in &pass.samples {
            let point = sample.contact.unwrap().point;
            let n = normal_at(point.x, point.y).get();
            let feed = (Vec3::X - n.x * n).normalize();
            let expected = sin_lead * feed + cos_lead * (cos_lean * n + sin_lean * feed.cross(n));
            let error = reach * sample.axis.get().distance(expected);
            assert!(
                error <= limit,
                "row {} at {point:?} deviates {error} mm from the analytic normal at reach",
                pass.info.id,
            );
        }
    }
}
