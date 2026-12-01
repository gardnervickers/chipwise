#[path = "fixtures/facing.rs"]
mod fixture;

use std::time::Instant;

use chipwise_camcheck::{
    Case, Error, Fixture, L4Options, NamedTransform, Operation, RunOptions, Tier,
    gate::{Comparison, Expected, Location, Measurement, Threshold},
    mutation::{ExpectedFailure, LocationWindow, Mutation, MutationKind},
    posted::post_case,
    run_case_with_l4,
};
use chipwise_camcore::{
    axis::{ChartNormal, MachineAdmissible},
    chart::{Chart, ChartGeometry, CylinderChart, PlaneChart},
    link::StandardLinker,
    pattern::{LineDirection, Pass, Pattern, PatternCtx},
    pipeline::{
        CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanError, PlanErrorKind, Stage, plan,
    },
};
use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_geom::{
    Bvh, Curve3, Part, Point2, Point3, PointIn, Rigid, Unit3, Vec3, glam::DQuat,
    tolerance::ToleranceBudget,
};
use chipwise_ops_prismatic::facing::{CutDirection, Facing, FacingParams, link_options};
use chipwise_stockview::{
    AnalyticStock, CommitOptions, DexelSettings, DexelStock, StockView, ToolTable,
};
use chipwise_toolpath::{Move, MoveKind, OpId, Span, ToolId, Toolpath};

const TOL: f64 = 0.01;
const PITCH: f64 = 0.04;
const RADIUS: f64 = 0.5;
const CUT_FEED: f64 = 240.0;
const OP: &str = "facing";
const POSTS: L4Options<'_> = L4Options::new("xyz");

const PARAMS: FacingParams = FacingParams {
    floor: 0.0,
    stepdown: 0.28,
    stepover: 0.88,
    angle: 0.0,
    direction: LineDirection::Zigzag,
    cut_direction: CutDirection::Climb,
    overhang: 0.05,
    lead_off: 0.0,
    finish_depth: None,
};

fn face<'a>(
    case: &'a Case,
    params: FacingParams,
    fixtures: &'a [&'a chipwise_geom::TriMesh],
) -> Facing<'a> {
    Facing {
        params,
        feed_mm_min: CUT_FEED,
        part: &case.part,
        fixtures,
        blank: None,
    }
}

fn plane() -> PlaneChart {
    PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap())
}

fn build(
    case: &Case,
    chart: &dyn Chart,
    pattern: &dyn Pattern,
    stock: &dyn StockView,
    mount: Rigid<Part, Part>,
    floor: f64,
) -> Result<Toolpath, PlanError> {
    let assembly = case.tools[0].assembly().unwrap();
    let mut scene = ClearanceScene::new();
    scene
        .add_part("retained part", &case.part, 0.0, 0.0)
        .unwrap();
    for fixture in &case.fixtures {
        scene
            .add_mesh(&fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.0)
            .unwrap();
    }
    let machine = chipwise_kinematics::profiles::named("xyz").unwrap();
    let setup = chipwise_kinematics::Setup {
        work_from_part: mount.to_matrix().transpose().to_cols_array(),
        ..Default::default()
    };
    let bvh = Bvh::new(&case.part);
    let mut env = PlanEnv {
        part: &case.part,
        part_bvh: &bvh,
        scene: &scene,
        pose_obstacles: None,
        assembly: &assembly,
        admissible: &MachineAdmissible {
            model: &machine,
            setup: &setup,
        },
        tolerance: ToleranceBudget::finishing(),
        stock: Some(stock),
        cancellation: Default::default(),
        progress: None,
    };
    let op = OpInput {
        op: OpId(OP.into()),
        tool: ToolId(case.tools[0].id().into()),
        chart,
        region: None,
        pattern,
        policy: &ChartNormal,
        projection: Default::default(),
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: floor,
        feeds: MoveFeeds {
            cut: CUT_FEED,
            lead: 120.0,
            plunge: 80.0,
            ramp: 120.0,
            link: 170.0,
            retract: 180.0,
            rapid: None,
        },
        clearance_margin: 2.0,
        parameters: Default::default(),
    };
    plan(
        &op,
        &mut env,
        &StandardLinker::new(link_options(), Some(stock)),
    )
}

fn cuts(path: &Toolpath) -> impl Iterator<Item = (usize, usize, &Move, Unit3)> {
    path.spans
        .iter()
        .enumerate()
        .flat_map(|(span, value)| match value {
            Span::ConstantAxis { axis, moves } => {
                Some(moves.iter().enumerate().filter_map(move |(item, motion)| {
                    (motion.kind == MoveKind::Cut).then_some((span, item, motion, *axis))
                }))
            }
            _ => None,
        })
        .flatten()
}

fn depths(path: &Toolpath) -> Vec<f64> {
    let mut levels = Vec::<f64>::new();
    for (_, _, motion, _) in cuts(path) {
        let z = motion.curve.start().z;
        if levels
            .last()
            .is_none_or(|previous| (previous - z).abs() > 1e-8)
        {
            levels.push(z);
        }
    }
    levels
}

fn operation(path: Toolpath) -> Operation {
    Operation {
        path,
        allowance_mm: 0.0,
        target_faces: vec!["top".into()],
    }
}

fn expected_zero(error: f64) -> Comparison {
    Comparison::EqualsWithin(Threshold::with_spacing(error, 0.0))
}

fn air_entry() -> Expected {
    Expected::custom(
        "air-entry",
        None,
        0.0,
        expected_zero(0.0),
        |case, _, _, _| {
            let footprint =
                chipwise_geom::Region2::rectangle(fixture::MIN.truncate(), fixture::MAX.truncate())
                    .unwrap();
            let violation = cuts(&case.operations[0].path).find_map(|(span, item, motion, _)| {
                let tip = motion.curve.start();
                (-footprint.signed_clearance(tip.truncate()) < RADIUS).then_some((span, item, tip))
            });
            Ok(Measurement {
                value: f64::from(violation.is_some()),
                location: violation.map(|(span, item, point)| Location {
                    op_id: Some(OP.into()),
                    span: Some(span),
                    item: Some(item),
                    point_mm: Some(point),
                }),
            })
        },
    )
}

fn flatness() -> Expected {
    Expected::custom(
        "flatness",
        Some("top".into()),
        0.0,
        expected_zero(TOL),
        |_, _, sweep, _| {
            let mut worst = (0.0_f64, Point3::ZERO);
            for x in -12..=12 {
                for y in -10..=10 {
                    let point = Point3::new(f64::from(x) * 0.1, f64::from(y) * 0.1, 0.0);
                    let height = sweep
                        .simulation
                        .top_z([point.x, point.y])
                        .ok_or_else(|| Error::Oracle(format!("Missing faced stock at {point}")))?;
                    if height.abs() > worst.0 {
                        worst = (height.abs(), point);
                    }
                }
            }
            Ok(Measurement {
                value: worst.0,
                location: Some(Location::at(worst.1).with_operation(OP)),
            })
        },
    )
}

fn mutation(
    name: &str,
    gate: &str,
    edit: impl Fn(&mut Case) -> Result<(), Error> + Send + Sync + 'static,
) -> Mutation {
    Mutation::new(
        MutationKind::Other,
        name,
        vec![ExpectedFailure {
            gate: gate.into(),
            window: LocationWindow {
                op_id: Some(OP.into()),
                ..Default::default()
            },
        }],
        edit,
    )
}

struct SkipRows<'a> {
    pattern: &'a Facing<'a>,
    every_other: bool,
}

impl Pattern for SkipRows<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let mut passes = self.pattern.generate(ctx)?;
        let start = passes
            .iter()
            .position(|pass| pass.info().depth == PARAMS.floor)
            .unwrap();
        if self.every_other {
            for i in (start + 1..passes.len()).step_by(2).rev() {
                passes.remove(i);
            }
        } else {
            passes.remove(start + (passes.len() - start) / 2);
        }
        Ok(passes)
    }
}

fn run_box(tier: Tier, pitch: f64) {
    let mut case = fixture::plate();
    let stock = AnalyticStock::new(fixture::blank(case.stock), TOL).unwrap();
    let chart = plane();
    let pattern = face(&case, PARAMS, &[]);
    let make = |pattern: &dyn Pattern, floor| {
        build(&case, &chart, pattern, &stock, Rigid::identity(), floor).unwrap()
    };
    let now = Instant::now();
    let path = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
        .install(|| make(&pattern, PARAMS.floor));
    let seconds = now.elapsed().as_secs_f64();
    let repeat = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap()
        .install(|| make(&pattern, PARAMS.floor));
    assert_eq!(
        serde_json::to_vec(&path).unwrap(),
        serde_json::to_vec(&repeat).unwrap()
    );
    let levels = depths(&path);
    assert_eq!(levels.len(), 3);
    assert_eq!(levels[2], 0.0);
    assert!((levels[0] - 0.54).abs() < 1e-10);
    assert!((levels[1] - 0.27).abs() < 1e-10);
    let count = cuts(&path).count();
    let min_entry = cuts(&path)
        .map(|(_, _, motion, _)| {
            let p = motion.curve.start();
            (p.x - p.x.clamp(fixture::MIN.x, fixture::MAX.x)).abs()
        })
        .fold(f64::INFINITY, f64::min);
    assert!(min_entry >= RADIUS + 0.4);

    let mut mutations = Vec::new();
    for (name, every_other) in [("drop-row", false), ("stepover-exceeds-diameter", true)] {
        let skip = SkipRows {
            pattern: &pattern,
            every_other,
        };
        let altered = make(&skip, PARAMS.floor);
        mutations.push(mutation(name, "leftover/facing/top", move |case| {
            case.operations[0].path = altered.clone();
            Ok(())
        }));
    }
    let high = face(
        &case,
        FacingParams {
            floor: PARAMS.stepdown,
            ..PARAMS
        },
        &[],
    );
    let altered = make(&high, high.params.floor);
    mutations.push(mutation("floor-one-step-high", "flatness", move |case| {
        case.operations[0].path = altered.clone();
        Ok(())
    }));
    mutations.push(mutation("start-row-inside-stock", "air-entry", |case| {
        let path = &mut case.operations[0].path;
        let (span, item, _, _) = cuts(path)
            .find(|(_, _, motion, _)| motion.curve.start().y.abs() < 0.8)
            .unwrap();
        let Span::ConstantAxis { moves, .. } = &mut path.spans[span] else {
            unreachable!()
        };
        let start = moves[item].curve.start();
        let end = moves[item].curve.end();
        let center = start.midpoint(end);
        let mut approach = moves[item].clone();
        approach.kind = MoveKind::Lead;
        approach.curve = Curve3::line(start, center).unwrap();
        moves[item].curve = Curve3::line(center, end).unwrap();
        moves.insert(item, approach);
        Ok(())
    }));

    let mut second = case.clone();
    second.operations.push(operation(repeat));
    case.operations.push(operation(path));
    case.expectations = vec![air_entry(), flatness()];
    case.mutations = mutations;
    assert_eq!(
        post_case(&case, POSTS).unwrap().program.text,
        post_case(&second, POSTS).unwrap().program.text,
    );
    let report = run_case_with_l4(
        &case,
        &RunOptions {
            tier,
            spacing_mm: Some(pitch),
            plan_time_s: Some(seconds),
            point_count: Some(count * 2),
            ..Default::default()
        },
        POSTS,
    )
    .unwrap();
    assert!(
        report.passed,
        "gates {:?}\nmutations {:?}",
        report.gates, report.mutations
    );
    assert!(report.metrics.as_ref().unwrap().gouge_max_mm <= TOL);
    eprintln!(
        "facing/{tier:?} plan {seconds:.6}s, rows {count}, entry {min_entry:.3}mm, gates {:?}",
        report.gates
    );
    if let Some(dir) = std::env::var_os("WP20_METRICS_DIR") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let suffix = if tier == Tier::Fast { "fast" } else { "full" };
        std::fs::write(
            dir.join(format!("block-{suffix}.json")),
            report.baseline_json().unwrap(),
        )
        .unwrap();
    }
}

#[test]
fn facing_block_and_mutation_gates() {
    run_box(Tier::Fast, PITCH);
}

#[test]
#[ignore = "fine-pitch posted stock replay and four mutations"]
fn facing_block_full_metrics() {
    run_box(Tier::Full, 0.02);
}

#[test]
fn facing_uses_the_same_rows_after_compound_tilt() {
    let rotation =
        DQuat::from_rotation_z(40_f64.to_radians()) * DQuat::from_rotation_x(25_f64.to_radians());
    let chart_z = plane();
    let chart_tilt =
        PlaneChart::new(Rigid::from_rotation_translation(rotation, Vec3::ZERO).unwrap());
    let rotate = Rigid::from_rotation_translation(rotation, Vec3::ZERO).unwrap();
    let mut upright = fixture::plate();
    upright.stock = chipwise_sim::stock::StockShape::Cylinder {
        start: [0.0, 0.0, fixture::MIN.z],
        end: [0.0, 0.0, fixture::TOP],
        radius: 2.2,
    };
    // A cylindrical blank preserves the exact stock shape under the harness's
    // rigid transform. The retained top is the same block coupon in both runs.
    let mut tilted = upright.transformed(&rotate).unwrap();
    let params = FacingParams {
        angle: 0.23,
        ..PARAMS
    };
    let mut results = Vec::new();
    for (case, chart, mount) in [
        (&mut upright, &chart_z, Rigid::identity()),
        (&mut tilted, &chart_tilt, rotate.inverse()),
    ] {
        let stock = AnalyticStock::new(fixture::blank(case.stock), TOL).unwrap();
        let now = Instant::now();
        let path = build(
            case,
            chart,
            &face(case, params, &[]),
            &stock,
            mount,
            params.floor,
        )
        .unwrap();
        eprintln!(
            "facing cylinder blank, mount {:?}, plan {:.6}s",
            mount,
            now.elapsed().as_secs_f64()
        );
        results.push(
            cuts(&path)
                .map(|(_, _, motion, axis)| {
                    assert!(axis.angle_to(&chart.lift(Point2::ZERO, 0.0).unwrap().normal) < 1e-8);
                    [motion.curve.start(), motion.curve.end()]
                        .map(|p| mount.apply_point(PointIn::new(p)).into_inner())
                })
                .collect::<Vec<_>>(),
        );
        case.operations.push(operation(path));
        let l4 = if mount == Rigid::identity() {
            POSTS
        } else {
            case.transforms.push(NamedTransform {
                name: "compound".into(),
                rigid: mount,
            });
            L4Options {
                setup: Some("compound"),
                ..POSTS
            }
        };
        let report = run_case_with_l4(
            case,
            &RunOptions {
                spacing_mm: Some(PITCH),
                ..Default::default()
            },
            l4,
        )
        .unwrap();
        assert!(report.passed, "{:?}", report.gates);
        assert!(report.metrics.as_ref().unwrap().gouge_max_mm <= TOL);
    }
    assert_eq!(results[0].len(), results[1].len());
    for (a, b) in results[0].iter().zip(&results[1]) {
        assert!(
            a[0].distance(b[0]) <= TOL && a[1].distance(b[1]) <= TOL,
            "{a:?} != {b:?}"
        );
    }
}

#[test]
fn facing_uses_committed_stock_top_and_section() {
    let case = fixture::plate();
    let chart = plane();
    let blank = fixture::blank(case.stock);
    let analytic = AnalyticStock::new(blank, TOL).unwrap();
    let stock = DexelStock::new(
        blank,
        DexelSettings {
            spacing: Some(PITCH),
            finish_tolerance: TOL,
        },
    )
    .unwrap();
    let upper = FacingParams {
        floor: 0.19,
        stepdown: 0.7,
        ..PARAMS
    };
    let first = build(
        &case,
        &chart,
        &face(&case, upper, &[]),
        &analytic,
        Rigid::identity(),
        upper.floor,
    )
    .unwrap();
    assert_eq!(depths(&first), [upper.floor]);
    let mut tools = ToolTable::new();
    tools.insert(first.tool.clone(), case.tools[0].assembly().unwrap());
    let committed = stock
        .commit(&first, &tools, CommitOptions::default())
        .unwrap();
    assert!(
        !committed
            .occupied(Point3::new(0.0, 0.0, 0.5))
            .unwrap()
            .inside
    );
    assert!(
        committed
            .occupied(Point3::new(0.0, 0.0, 0.1))
            .unwrap()
            .inside
    );
    let mut pattern = face(&case, PARAMS, &[]);
    pattern.blank = Some(&analytic);
    let second = build(
        &case,
        &chart,
        &pattern,
        &committed,
        Rigid::identity(),
        PARAMS.floor,
    )
    .unwrap();
    assert_eq!(depths(&second), [0.0]);
    let finished = committed
        .commit(&second, &tools, CommitOptions::default())
        .unwrap();
    assert!(
        !finished
            .occupied(Point3::new(0.0, 0.0, 0.1))
            .unwrap()
            .inside
    );
    assert!(finished.last_commit().unwrap().collisions.is_empty());
}

#[test]
fn facing_refuses_a_boss_above_the_floor() {
    let mut case = fixture::plate();
    case.part = Fixture::box_from_bounds("boss", fixture::MIN, Point3::new(0.4, 0.4, 0.18))
        .unwrap()
        .mesh;
    let blank = AnalyticStock::new(fixture::blank(case.stock), TOL).unwrap();
    let error = build(
        &case,
        &plane(),
        &face(&case, PARAMS, &[]),
        &blank,
        Rigid::identity(),
        PARAMS.floor,
    )
    .unwrap_err();
    assert_eq!(error.stage, Stage::Contact);
    assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved);
    assert_eq!(error.location.unwrap().z, 0.18);
    assert!(error.message.contains("part rises above the facing floor"));
}

#[test]
fn facing_finishing_depth_and_invalid_stepover() {
    let case = fixture::plate();
    let blank = AnalyticStock::new(fixture::blank(case.stock), TOL).unwrap();
    let chart = plane();
    let finish = FacingParams {
        finish_depth: Some(0.12),
        ..PARAMS
    };
    let path = build(
        &case,
        &chart,
        &face(&case, finish, &[]),
        &blank,
        Rigid::identity(),
        0.0,
    )
    .unwrap();
    let levels = depths(&path);
    assert_eq!(levels.len(), 4);
    assert_eq!(levels[2..], [0.12, 0.0]);
    let invalid = FacingParams {
        stepover: 2.1 * RADIUS,
        ..PARAMS
    };
    let error = build(
        &case,
        &chart,
        &face(&case, invalid, &[]),
        &blank,
        Rigid::identity(),
        0.0,
    )
    .unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::InvalidInput);
    assert!(error.location.is_some());
}

#[test]
fn facing_one_way_refuses_a_row_that_would_have_to_reverse() {
    let mut case = fixture::plate();
    case.fixtures.push(
        Fixture::box_from_bounds(
            "left clamp",
            Point3::new(-3.4, -2.0, -0.3),
            Point3::new(-2.99, 2.0, 0.95),
        )
        .unwrap(),
    );
    let stock = AnalyticStock::new(fixture::blank(case.stock), TOL).unwrap();
    let conventional = FacingParams {
        direction: LineDirection::OneWay,
        cut_direction: CutDirection::Conventional,
        ..PARAMS
    };
    let chart = plane();
    let fixtures = [&case.fixtures[0].mesh];
    let error = build(
        &case,
        &chart,
        &face(&case, conventional, &fixtures),
        &stock,
        Rigid::identity(),
        0.0,
    )
    .unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::NoAdmissibleEntry);
    assert!(error.location.is_some());
    assert!(error.message.contains("Facing row 1"));

    let climb = FacingParams {
        cut_direction: CutDirection::Climb,
        ..conventional
    };
    let path = build(
        &case,
        &chart,
        &face(&case, climb, &fixtures),
        &stock,
        Rigid::identity(),
        0.0,
    )
    .unwrap();
    assert!(cuts(&path).all(|(_, _, motion, _)| motion.curve.start().x > fixture::MAX.x));

    case.fixtures.push(
        Fixture::box_from_bounds(
            "right clamp",
            Point3::new(2.99, -2.0, -0.3),
            Point3::new(3.4, 2.0, 0.95),
        )
        .unwrap(),
    );
    let fixtures: Vec<_> = case.fixtures.iter().map(|fixture| &fixture.mesh).collect();
    let error = build(
        &case,
        &chart,
        &face(&case, climb, &fixtures),
        &stock,
        Rigid::identity(),
        0.0,
    )
    .unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::NoAdmissibleEntry);
    assert!(error.location.is_some());
    assert!(error.message.contains("Facing row 1"));
}

#[test]
#[ignore = "stockview and camcore lack a common periodic level-section region"]
fn facing_bar_on_cylinder_chart() {
    let case = fixture::plate();
    let stock = AnalyticStock::new(
        chipwise_stockview::StockBlank::Cylinder {
            start: Point3::new(-1.5, 0.0, 0.0),
            end: Point3::new(1.5, 0.0, 0.0),
            radius: 2.81,
        },
        TOL,
    )
    .unwrap();
    let chart = CylinderChart::new(Point3::ZERO, Unit3::X, 2.0, 0.0).unwrap();
    let assembly = case.tools[0].assembly().unwrap();
    let passes = face(&case, PARAMS, &[])
        .generate(&PatternCtx {
            op: &OpId(OP.into()),
            chart: &chart,
            region: None,
            cutter: assembly.cutter(),
            tolerance: &ToleranceBudget::finishing(),
            stock: Some(&stock),
            depth: 0.0,
            cancellation: &Default::default(),
        })
        .unwrap();
    let final_rows = passes
        .iter()
        .filter(|pass| pass.info().depth == 0.0)
        .count();
    assert!(
        final_rows > 1,
        "The final radius needs several axial rows around the bar"
    );
}
