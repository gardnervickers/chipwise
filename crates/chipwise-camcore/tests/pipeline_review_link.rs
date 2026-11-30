use chipwise_camcore::{
    axis::{Admissible, ChartNormal},
    chart::PlaneChart,
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{
        CollisionResponse, DirectRetractLinker, Linker, MoveFeeds, OpInput, PlanEnv, PlanError,
        PlanErrorKind, ResolvedPass, Stage, plan, resolve,
    },
};
use chipwise_contact::{
    ClearanceScene, LinearMove, ObstacleKind, SweepOptions, SweepStatus, ToolPose, swept_clearance,
    swept_gouge,
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Aabb3, Bvh, Curve3, FaceId, FaceInfo, Point3, SurfaceHint, TriMesh, Unit3, Vec3, glam::DQuat,
    tolerance::ToleranceBudget,
};
use chipwise_stockview::{AnalyticStock, StockBlank, StockView};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, PoseSample, Span, ToolId, Toolpath};

const BUDGET: ToleranceBudget = ToleranceBudget::finishing();
const CLEARANCE_MARGIN: f64 = 2.0;

struct Rows(Vec<Pass>);

impl Pattern for Rows {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(self.0.clone())
    }
}

fn job<'a>(chart: &'a PlaneChart, pattern: &'a dyn Pattern) -> OpInput<'a> {
    OpInput {
        op: OpId("link safety".into()),
        tool: ToolId("ball".into()),
        chart,
        region: None,
        pattern,
        policy: &ChartNormal,
        projection: chipwise_camcore::pipeline::Projection::ToolAxis,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 0.0,
        feeds: MoveFeeds {
            cut: 120.0,
            lead: 110.0,
            plunge: 60.0,
            ramp: 110.0,
            link: 180.0,
            retract: 200.0,
            rapid: None,
        },
        clearance_margin: CLEARANCE_MARGIN,
        parameters: Default::default(),
    }
}

fn env<'a>(bvh: &'a Bvh<'a>, scene: &'a ClearanceScene<'a>, assembly: &'a Assembly) -> PlanEnv<'a> {
    PlanEnv {
        pose_obstacles: None,
        part: bvh.mesh(),
        part_bvh: bvh,
        scene,
        assembly,
        admissible: &Admissible::All,
        tolerance: BUDGET,
        stock: None,
        cancellation: Default::default(),
        progress: None,
    }
}

fn chart() -> PlaneChart {
    PlaneChart::new(
        chipwise_geom::Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap(),
    )
}

fn assembly(shape: CutterShape) -> Assembly {
    Assembly::new(
        Cutter::new(shape, 1.3).unwrap(),
        AssemblyGeometry {
            stickout: 7.0,
            shank_diameter: 0.2,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn corners(min: Point3, max: Point3) -> [Point3; 8] {
    let ring = [
        (min.x, min.y),
        (max.x, min.y),
        (max.x, max.y),
        (min.x, max.y),
    ];
    std::array::from_fn(|i| {
        let (x, y) = ring[i % 4];
        Point3::new(x, y, [min.z, max.z][i / 4])
    })
}

fn box_mesh(min: Point3, max: Point3) -> TriMesh {
    let vertices = corners(min, max).to_vec();
    let mut triangles = vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7]];
    for i in 0..4 {
        let j = (i + 1) % 4;
        triangles.extend([[i, j, i + 4], [j, j + 4, i + 4]]);
    }
    let face = FaceId(0);
    let tags = vec![face; triangles.len()];
    TriMesh::new(
        vertices,
        triangles,
        tags,
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Freeform,
        }],
        Default::default(),
    )
    .unwrap()
}

fn scene(part: &TriMesh) -> ClearanceScene<'_> {
    let mut scene = ClearanceScene::new();
    scene.add_part("part", part, 0.0, 0.0).unwrap();
    scene
}

fn row(id: u32, tips: [Point3; 2], axis: Unit3) -> Pass {
    Pass::Poses {
        info: PassInfo::cut(id, 0.0),
        samples: tips
            .map(|tip| PoseSample {
                tip,
                axis,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(120.0),
                contact: None,
                tag: Default::default(),
            })
            .to_vec(),
    }
}

#[test]
fn linker_rejects_an_axial_plunge_that_gouges_an_overhang() {
    let chart = chart();
    let assembly = assembly(CutterShape::Lollipop {
        diameter: 1.0,
        neck_diameter: 0.2,
    });
    let roof = box_mesh(Point3::new(-1.0, 0.2, 2.5), Point3::new(1.0, 1.5, 2.75));
    let (bvh, scene) = (Bvh::new(&roof), scene(&roof));
    let mut env = env(&bvh, &scene, &assembly);
    let start = Point3::new(-0.5, 0.0, 0.25);
    let pattern = Rows(vec![row(0, [start, Point3::new(0.5, 0.0, 0.25)], Unit3::Z)]);
    let job = job(&chart, &pattern);

    // The narrow neck and shank clear the shelf throughout the plunge.
    // The wider cutting head intersects it midway, so assembly clearance alone
    // does not protect the finished part here.
    let plunge = LinearMove::new(
        ToolPose {
            tip: Point3::new(start.x, start.y, 2.75 + CLEARANCE_MARGIN),
            axis: Unit3::Z,
        },
        ToolPose {
            tip: start,
            axis: Unit3::Z,
        },
        &assembly,
    )
    .unwrap();
    assert!(matches!(
        swept_clearance(&scene, &assembly, &plunge, SweepOptions::default())
            .unwrap()
            .status,
        SweepStatus::Clear
    ));
    assert!(matches!(
        swept_gouge(
            &scene,
            &assembly,
            &plunge,
            SweepOptions {
                tolerance: BUDGET.total(),
                ..SweepOptions::default()
            }
        )
        .unwrap()
        .status,
        SweepStatus::Violation { .. }
    ));

    assert_eq!(resolve(&job, &env).unwrap().passes.len(), 1);
    let error = plan(&job, &mut env, &DirectRetractLinker).unwrap_err();
    assert_eq!(error.stage, Stage::Linking);
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert!(error.message.contains("part and its machining allowance"));
    let location = error.location.unwrap();
    assert_eq!(location.truncate(), start.truncate());
    assert!((1.0..3.0).contains(&location.z), "{location:?}");
}

#[test]
fn reposition_requires_a_clearance_plane_over_the_stock_enclosure() {
    let (chart, assembly) = (chart(), assembly(CutterShape::Ball { diameter: 1.0 }));
    let part = box_mesh(Point3::new(-0.5, 0.8, -0.5), Point3::new(0.5, 1.0, 0.5));
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let min = Point3::splat(-1.0);
    let max = Point3::splat(1.0);
    let stock = AnalyticStock::new(
        StockBlank::Box(Aabb3::from_points([min, max])),
        BUDGET.total(),
    )
    .unwrap();
    let mut env = env(&bvh, &scene, &assembly);
    env.stock = Some(&stock);

    let from = [-0.25, 0.0].map(|y| Point3::new(-3.0, y, 0.0));
    let to = [0.0, 0.25].map(|y| Point3::new(0.0, y, -3.0));
    let pattern = Rows(vec![row(0, from, Unit3::Z), row(1, to, Unit3::X)]);
    let job = job(&chart, &pattern);
    assert_eq!(resolve(&job, &env).unwrap().passes.len(), 2);

    // The part lies off to the side, so the independent part-scene sweeps
    // pass. The two retract poses lie on opposite sides of the stock
    // enclosure. Their chord contains an interior point, precluding a
    // plane separating that chord from the enclosure.
    let first_top = ToolPose {
        tip: from[1] + (1.0 + CLEARANCE_MARGIN) * Vec3::Z,
        axis: Unit3::Z,
    };
    let second_top = ToolPose {
        tip: to[0] + (1.0 + CLEARANCE_MARGIN) * Vec3::X,
        axis: Unit3::X,
    };
    assert!(Aabb3::from_points([min, max]).contains_point(first_top.tip.lerp(second_top.tip, 0.5)));
    let traverse = LinearMove::new(first_top, second_top, &assembly).unwrap();
    assert!(matches!(
        swept_clearance(&scene, &assembly, &traverse, SweepOptions::default())
            .unwrap()
            .status,
        SweepStatus::Clear
    ));
    assert!(matches!(
        swept_gouge(&scene, &assembly, &traverse, SweepOptions::default())
            .unwrap()
            .status,
        SweepStatus::Clear
    ));

    let error = plan(&job, &mut env, &DirectRetractLinker).unwrap_err();
    assert_eq!(error.stage, Stage::Linking);
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert_eq!(error.location, Some(first_top.tip));
    assert!(error.message.contains("no common clearance plane"));
}

#[test]
fn stock_view_excludes_the_blocked_rapid_and_accepts_the_raised_traverse() {
    let (chart, assembly) = (chart(), assembly(CutterShape::Ball { diameter: 1.0 }));
    let part = box_mesh(Point3::new(-3.0, -1.0, -1.0), Point3::new(3.0, 1.0, 0.0));
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let stock = AnalyticStock::new(
        StockBlank::Box(Aabb3::from_points([
            Point3::new(-0.6, -0.5, 1.0),
            Point3::new(0.6, 0.5, 3.0),
        ])),
        BUDGET.total(),
    )
    .unwrap();
    let pattern = Rows(
        [-2.0, 2.0]
            .into_iter()
            .enumerate()
            .map(|(id, x)| {
                row(
                    id as u32,
                    [-0.25, 0.25].map(|y| Point3::new(x, y, 0.25)),
                    Unit3::Z,
                )
            })
            .collect(),
    );
    let job = job(&chart, &pattern);
    let mut env = env(&bvh, &scene, &assembly);
    let without_stock = plan(&job, &mut env, &DirectRetractLinker).unwrap();
    env.stock = Some(&stock);
    let with_stock = plan(&job, &mut env, &DirectRetractLinker).unwrap();

    let rapid = |path: &Toolpath| {
        let mut moves = path
            .spans
            .iter()
            .flat_map(|span| match span {
                Span::ConstantAxis { moves, .. } => moves.as_slice(),
                _ => &[],
            })
            .filter(|motion| motion.kind == MoveKind::Rapid);
        let Curve3::Line { from, to } = moves.next().expect("one rapid connector").curve else {
            panic!("the direct traverse should be a line");
        };
        assert!(moves.next().is_none());
        [from, to]
    };
    let [blocked_from, blocked_to] = rapid(&without_stock);
    let [clear_from, clear_to] = rapid(&with_stock);
    assert!(
        stock
            .occupied(blocked_from.lerp(blocked_to, 0.5))
            .unwrap()
            .inside
    );
    assert_eq!(clear_from.z, 3.0 + CLEARANCE_MARGIN);
    assert_eq!(clear_to.z, clear_from.z);

    // Independently verify both chords using the stock snapshot as an
    // obstacle for the whole cutter assembly, including the cutting edge.
    let mut stock_scene = ClearanceScene::new();
    stock_scene
        .add_source(
            "remaining stock",
            ObstacleKind::Fixture,
            stock.distance_source().unwrap(),
            0.0,
            0.0,
        )
        .unwrap();
    let sweep = |from, to| {
        let pose = |tip| ToolPose {
            tip,
            axis: Unit3::Z,
        };
        let motion = LinearMove::new(pose(from), pose(to), &assembly).unwrap();
        swept_clearance(&stock_scene, &assembly, &motion, SweepOptions::default())
            .unwrap()
            .status
    };
    assert!(matches!(
        sweep(blocked_from, blocked_to),
        SweepStatus::Violation { .. }
    ));
    assert!(matches!(sweep(clear_from, clear_to), SweepStatus::Clear));
}

struct InvalidFeedLinker;

impl Linker for InvalidFeedLinker {
    fn link(
        &self,
        passes: &[ResolvedPass],
        _: &OpInput<'_>,
        _: &mut PlanEnv<'_>,
    ) -> Result<Vec<Span>, PlanError> {
        let [pass] = passes else {
            panic!("expected one resolved pass")
        };
        let [start, end] = pass.samples.as_slice() else {
            panic!("expected two cut poses")
        };
        Ok(vec![Span::ConstantAxis {
            axis: start.axis,
            moves: vec![Move {
                curve: Curve3::Line {
                    from: start.tip,
                    to: end.tip,
                },
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(0.0),
                tag: start.tag.clone(),
            }],
        }])
    }
}

#[test]
fn plan_validates_the_canonical_path_returned_by_the_linker() {
    let (chart, assembly) = (chart(), assembly(CutterShape::Ball { diameter: 1.0 }));
    let part = box_mesh(Point3::new(-1.0, -1.0, -1.0), Point3::new(1.0, 1.0, 0.0));
    let (bvh, scene) = (Bvh::new(&part), scene(&part));
    let mut env = env(&bvh, &scene, &assembly);
    let start = Point3::new(-0.5, 0.0, 0.25);
    let pattern = Rows(vec![row(0, [start, Point3::new(0.5, 0.0, 0.25)], Unit3::Z)]);
    let job = job(&chart, &pattern);
    let error = plan(&job, &mut env, &InvalidFeedLinker).unwrap_err();
    assert_eq!(error.op, job.op);
    assert_eq!(error.stage, Stage::Validation);
    assert_eq!(error.kind, PlanErrorKind::Validation);
    assert_eq!(error.location, Some(start));
    assert!(error.message.contains("feed must be positive"));
}
