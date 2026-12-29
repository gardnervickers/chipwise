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
    axis::{Fixed, MachineAdmissible},
    chart::{ChartGeometry, CylinderChart, PlaneChart},
    link::StandardLinker,
    pattern::{LineDirection, Pass, Pattern, PatternCtx},
    pipeline::{
        CancellationToken, CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanError,
        PlanErrorKind, PlanOptions, Stage, plan_with_options,
    },
};
use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_geom::{
    Bvh, Curve3, Part, Point2, Point3, PointIn, Region2, Rigid, Unit3, Vec3, glam::DQuat,
    tolerance::ToleranceBudget,
};
use chipwise_ops_prismatic::facing::{CutDirection, Facing, FacingParams, link_options};
use chipwise_stockview::{
    AnalyticStock, CommitOptions, DexelSettings, DexelStock, StockView, ToolTable,
};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath};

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
    finish_feed_mm_min: None,
};

fn face(case: &Case, params: FacingParams) -> Facing<'_> {
    Facing {
        params,
        feed_mm_min: CUT_FEED,
        part: &case.part,
        blank: None,
        keep_outs: &[],
        assembly: None,
        stand_off: &[],
    }
}

fn plane() -> PlaneChart {
    PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap())
}

fn build(
    case: &Case,
    chart: &PlaneChart,
    pattern: &dyn Pattern,
    stock: &dyn StockView,
    mount: Rigid<Part, Part>,
    params: FacingParams,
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
    let axis = Fixed(chart.lift(Point2::ZERO, 0.0).unwrap().normal);
    let op = OpInput {
        op: OpId(OP.into()),
        tool: ToolId(case.tools[0].id().into()),
        chart,
        region: None,
        pattern,
        policy: &axis,
        projection: Default::default(),
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: params.floor,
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
    plan_with_options(
        &op,
        &mut env,
        &StandardLinker::new(link_options(params.direction), Some(stock)),
        &PlanOptions::for_setup(),
    )
    .map(|linked| linked.path)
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
    let pattern = face(&case, PARAMS);
    let make = |pattern: &dyn Pattern, params| {
        build(&case, &chart, pattern, &stock, Rigid::identity(), params).unwrap()
    };
    let now = Instant::now();
    let path = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
        .install(|| make(&pattern, PARAMS));
    let seconds = now.elapsed().as_secs_f64();
    let repeat = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap()
        .install(|| make(&pattern, PARAMS));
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
        let altered = make(&skip, PARAMS);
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
    );
    let altered = make(&high, high.params);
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
fn facing_omits_only_the_suffix_that_full_rows_already_cover() {
    let params = FacingParams {
        stepover: 0.515,
        stepdown: 1.0,
        lead_off: 0.8,
        ..PARAMS
    };
    let mut upright = fixture::plate();
    upright.stock = chipwise_dexel::stock::StockShape::Cylinder {
        start: [0.0, 0.0, fixture::MIN.z],
        end: [0.0, 0.0, fixture::TOP],
        radius: 1.2,
    };
    // Keep the coupon's retained top within the circular blank as well.
    upright.part = Fixture::box_from_bounds(
        "retained",
        Point3::new(-0.6, -0.6, fixture::MIN.z),
        Point3::new(0.6, 0.6, 0.0),
    )
    .unwrap()
    .mesh;
    let rotation = DQuat::from_rotation_z(0.6) * DQuat::from_rotation_x(0.4);
    for (rotation, translation) in [
        (DQuat::IDENTITY, Vec3::ZERO),
        (rotation, Vec3::ZERO),
        (rotation, Vec3::new(350_000.0, -225_000.0, 175_000.0)),
    ] {
        let frame = Rigid::from_rotation_translation(rotation, translation).unwrap();
        let chart = PlaneChart::new(frame);
        let inverse = frame.inverse();
        let case = upright
            .transformed(&Rigid::from_rotation_translation(rotation, translation).unwrap())
            .unwrap();
        let stock = AnalyticStock::new(fixture::blank(case.stock), TOL).unwrap();
        let assembly = case.tools[0].assembly().unwrap();
        let run = |params, region: Option<&Region2>, cancellation: &CancellationToken| {
            face(&case, params).generate(&PatternCtx {
                op: &OpId(OP.into()),
                chart: &chart,
                region,
                cutter: assembly.cutter(),
                tolerance: &ToleranceBudget::finishing(),
                stock: Some(&stock),
                depth: params.floor,
                cancellation,
            })
        };
        let uncancelled = CancellationToken::default();
        let rows = run(params, None, &uncancelled).unwrap();
        assert_eq!(rows.len(), 5);
        for (i, pass) in rows.iter().enumerate() {
            let Pass::Poses { samples, .. } = pass else {
                panic!("expected a resolved cut");
            };
            let [a, b] = [samples[0].tip, samples[1].tip]
                .map(|p| inverse.apply_point(PointIn::new(p)).into_inner());
            let station = (i as f64 - 2.5) * params.stepover;
            assert!((a.y - station).abs() < 1e-8 && (b.y - station).abs() < 1e-8);
            assert_eq!(a.x < b.x, i % 2 == 0);
            assert!(a.x.abs() >= 1.2 + RADIUS + 0.4 - 1e-8);
            assert!((b.x.abs() - (1.2 + params.lead_off)).abs() < 1e-8);
            if i == 0 {
                let first_bite = (station + RADIUS + 1.2).max(0.0);
                assert!(first_bite > 0.0 && first_bite <= params.stepover);
            }
        }
        let row_count = |params| run(params, None, &uncancelled).unwrap().len();
        assert_eq!(
            row_count(FacingParams {
                stepover: 0.506,
                ..params
            }),
            6
        );
        assert_eq!(
            row_count(FacingParams {
                stepover: 0.508,
                ..params
            }),
            5
        );
        assert_eq!(
            row_count(FacingParams {
                overhang: 0.07,
                ..params
            }),
            6
        );
        let finish = FacingParams {
            direction: LineDirection::OneWay,
            cut_direction: CutDirection::Conventional,
            finish_depth: Some(0.1),
            finish_feed_mm_min: Some(120.0),
            ..params
        };
        let one_way = run(finish, None, &uncancelled).unwrap();
        assert_eq!(one_way.len(), 5 + 6);
        for (i, pass) in one_way.iter().enumerate() {
            let Pass::Poses { samples, .. } = pass else {
                panic!("expected a resolved cut");
            };
            let [a, b] = [samples[0].tip, samples[1].tip]
                .map(|p| inverse.apply_point(PointIn::new(p)).into_inner());
            let (level, feed) = if i < 5 { (0.1, CUT_FEED) } else { (0.0, 120.0) };
            assert!(a.x < b.x);
            assert!((a.z - level).abs() < 1e-8 && (b.z - level).abs() < 1e-8);
            assert_eq!(samples[0].feed, Feed::PerMinute(feed));
        }
        // A wide explicit selection leaves the same grid and endpoints, but
        // still takes the selected path through the planner.
        let selected = Region2::rectangle(Point2::splat(-5.0), Point2::splat(5.0)).unwrap();
        assert_eq!(run(params, Some(&selected), &uncancelled).unwrap().len(), 6);
        let cancelled = CancellationToken::default();
        cancelled.cancel();
        assert_eq!(
            run(params, None, &cancelled).unwrap_err().kind,
            PlanErrorKind::Cancelled
        );
    }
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
    upright.stock = chipwise_dexel::stock::StockShape::Cylinder {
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
        let path = build(case, chart, &face(case, params), &stock, mount, params).unwrap();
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

/// Every row starts the cutter radius, the tolerance reserve and the air gap
/// beyond a round blank's true silhouette and leaves past it by the radius
/// and reserve, however the setup is turned.
#[test]
fn facing_rows_clear_a_round_blank_exactly_under_any_rotation() {
    let center = Point2::new(0.35, -0.25);
    let blank_radius = 2.6;
    let mut upright = fixture::plate();
    upright.stock = chipwise_dexel::stock::StockShape::Cylinder {
        start: [center.x, center.y, fixture::MIN.z],
        end: [center.x, center.y, 0.6],
        radius: blank_radius,
    };
    let params = FacingParams {
        stepover: 0.6,
        angle: -0.61,
        direction: LineDirection::OneWay,
        cut_direction: CutDirection::Conventional,
        ..PARAMS
    };
    let reserve = RADIUS + 2.0 * ToleranceBudget::finishing().total();
    let mut rows = Vec::new();
    for rotation in [
        DQuat::IDENTITY,
        // The tool axis stays on Z while the rows turn.
        DQuat::from_rotation_z(40_f64.to_radians()),
        // A cardinal tool axis other than Z.
        DQuat::from_rotation_x(std::f64::consts::FRAC_PI_2),
        DQuat::from_axis_angle(Vec3::new(1.0, -2.0, 3.0).normalize(), 1.1),
    ] {
        let rotate = Rigid::from_rotation_translation(rotation, Vec3::ZERO).unwrap();
        let chart =
            PlaneChart::new(Rigid::from_rotation_translation(rotation, Vec3::ZERO).unwrap());
        let mount = rotate.inverse();
        let case = upright.transformed(&rotate).unwrap();
        let stock = AnalyticStock::new(fixture::blank(case.stock), TOL).unwrap();
        let path = build(&case, &chart, &face(&case, params), &stock, mount, params).unwrap();
        rows.push(
            cuts(&path)
                .map(|(_, _, motion, _)| {
                    [motion.curve.start(), motion.curve.end()]
                        .map(|p| mount.apply_point(PointIn::new(p)).into_inner())
                })
                .collect::<Vec<_>>(),
        );
    }
    assert!(rows[0].len() >= 8, "{} rows", rows[0].len());
    for [start, end] in &rows[0] {
        let travel = (*end - *start).truncate().normalize();
        let along = |point: Point3| travel.dot(point.truncate() - center);
        assert!(
            (along(*start) + blank_radius + reserve + 0.4).abs() <= 1e-9
                && (along(*end) - blank_radius - reserve).abs() <= 1e-9,
            "row {start} -> {end} enters at {} and leaves at {}",
            along(*start),
            along(*end)
        );
    }
    for turned in &rows[1..] {
        assert_eq!(turned.len(), rows[0].len());
        for (a, b) in rows[0].iter().zip(turned) {
            assert!(
                a[0].distance(b[0]) <= 1e-6 && a[1].distance(b[1]) <= 1e-6,
                "{a:?} != {b:?}"
            );
        }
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
        &face(&case, upper),
        &analytic,
        Rigid::identity(),
        upper,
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
    let mut pattern = face(&case, PARAMS);
    pattern.blank = Some(&analytic);
    let second = build(
        &case,
        &chart,
        &pattern,
        &committed,
        Rigid::identity(),
        PARAMS,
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

/// A level at a depth part of the stock was already cut to faces only what
/// still stands there. The +Y half of the plate is cut down to the first
/// level's depth; that level's rows then stay over the -Y half, wherever the
/// depth falls between the stock model's rays (#139).
#[test]
fn facing_skips_what_an_earlier_cut_already_took_to_a_level() {
    let case = fixture::plate();
    let chart = plane();
    let blank = fixture::blank(case.stock);
    let analytic = AnalyticStock::new(blank, TOL).unwrap();
    let tool = ToolId("flat1".into());
    let mut tools = ToolTable::new();
    tools.insert(tool.clone(), case.tools[0].assembly().unwrap());
    let uncut = DexelStock::new(
        blank,
        DexelSettings {
            spacing: Some(PITCH),
            finish_tolerance: TOL,
        },
    )
    .unwrap();
    let cut = |from: [f64; 3], to: [f64; 3]| Move {
        curve: Curve3::line(Point3::from_array(from), Point3::from_array(to)).unwrap(),
        kind: MoveKind::Cut,
        feed: Feed::PerMinute(CUT_FEED),
        tag: Default::default(),
    };
    // A quarter of the ray spacing apart, so the first levels sit at every
    // position between two rays.
    for nominal in [0.57, 0.58, 0.59, 0.60] {
        let params = FacingParams {
            floor: 2.0 * nominal - fixture::TOP,
            stepdown: 0.25,
            ..PARAMS
        };
        let mut pattern = face(&case, params);
        pattern.blank = Some(&analytic);
        let plan = |stock: &DexelStock| {
            build(&case, &chart, &pattern, stock, Rigid::identity(), params).unwrap()
        };
        // The first level of the two, at the depth the planner works out.
        let depth = depths(&plan(&uncut))[0];
        assert!((depth - nominal).abs() < 1e-6, "{depth}");
        // Two passes of the 1 mm cutter along X clear Y0 to Y2 down to it.
        let half = Toolpath {
            op: OpId("half".into()),
            tool: tool.clone(),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![
                    cut([-2.5, 0.5, depth], [2.5, 0.5, depth]),
                    cut([2.5, 0.5, depth], [2.5, 1.5, depth]),
                    cut([2.5, 1.5, depth], [-2.5, 1.5, depth]),
                ],
            }],
            tolerance: Default::default(),
        };
        let stock = uncut
            .commit(&half, &tools, CommitOptions::default())
            .unwrap();

        let path = plan(&stock);
        let levels = depths(&path);
        assert_eq!(levels.len(), 2, "{levels:?}");
        assert_eq!(levels[0], depth);
        // The rows run along X, across the whole stock. How far they step
        // in Y shows what the level faces.
        let reach = |level: f64| {
            cuts(&path)
                .filter(|(_, _, motion, _)| (motion.curve.start().z - level).abs() < 1e-8)
                .flat_map(|(_, _, motion, _)| [motion.curve.start().y, motion.curve.end().y])
                .fold(f64::NEG_INFINITY, f64::max)
        };
        // The cut half begins at Y0. A row may sit past it by the overhang
        // and half a stepover, 0.49 mm. The floor level faces the whole
        // plate, to Y1.2.
        assert!(
            reach(levels[0]) < 0.6,
            "depth {depth}: the first level has a row at Y{}",
            reach(levels[0])
        );
        assert!(
            reach(levels[1]) > 0.7,
            "depth {depth}: {}",
            reach(levels[1])
        );
    }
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
        &face(&case, PARAMS),
        &blank,
        Rigid::identity(),
        PARAMS,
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
        &face(&case, finish),
        &blank,
        Rigid::identity(),
        finish,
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
        &face(&case, invalid),
        &blank,
        Rigid::identity(),
        invalid,
    )
    .unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::InvalidInput);
    assert!(error.location.is_some());
}

/// A cylinder chart has no planar stock section, so facing on it is an
/// unsupported chart, located at the floor's chart origin. Facing checks its
/// own parameters first, so a stepover wider than the cutter or a zero
/// stepdown is still an invalid input there, at the same place.
#[test]
fn facing_unsupported_chart_after_invalid_parameters() {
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
    let refuse = |params: FacingParams| {
        face(&case, params)
            .generate(&PatternCtx {
                op: &OpId(OP.into()),
                chart: &chart,
                region: None,
                cutter: assembly.cutter(),
                tolerance: &ToleranceBudget::finishing(),
                stock: Some(&stock),
                depth: params.floor,
                cancellation: &Default::default(),
            })
            .unwrap_err()
    };
    let unsupported = refuse(PARAMS);
    assert_eq!(unsupported.stage, Stage::Pattern);
    assert_eq!(unsupported.kind, PlanErrorKind::UnsupportedChart);
    assert_eq!(
        unsupported.finding().code.as_str(),
        "plan.unsupported_chart"
    );
    let floor = chart.lift(Point2::ZERO, PARAMS.floor).unwrap().point;
    assert_eq!(unsupported.location, Some(floor));
    for invalid in [
        FacingParams {
            stepover: 2.1 * RADIUS,
            ..PARAMS
        },
        FacingParams {
            stepdown: 0.0,
            ..PARAMS
        },
    ] {
        let error = refuse(invalid);
        assert_eq!(
            (error.stage, error.kind, error.location),
            (Stage::Pattern, PlanErrorKind::InvalidInput, Some(floor)),
            "{invalid:?}"
        );
    }
}

#[test]
fn facing_one_way_keeps_the_programmed_direction_at_a_clamp() {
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
    for (cut_direction, sign) in [
        (CutDirection::Conventional, 1.0),
        (CutDirection::Climb, -1.0),
    ] {
        let params = FacingParams {
            direction: LineDirection::OneWay,
            cut_direction,
            ..PARAMS
        };
        let path = build(
            &case,
            &plane(),
            &face(&case, params),
            &stock,
            Rigid::identity(),
            params,
        )
        .unwrap();
        assert!(path.cutting_length() > 0.0);
        for (_, _, motion, _) in cuts(&path) {
            assert!(sign * (motion.curve.end().x - motion.curve.start().x) > 0.0);
        }
    }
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
    let passes = face(&case, PARAMS)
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

#[test]
fn facing_clears_up_to_a_keep_out_over_a_corner() {
    // A block guarding a datum pad, just above the stock top.
    face_around_keep_out(
        Point3::new(-1.5, -1.2, fixture::TOP + 0.05),
        Point3::new(-0.9, -0.6, fixture::TOP + 0.7),
    );
}

#[test]
fn facing_clears_around_a_keep_out_inside_the_stock() {
    // The loop around an interior block continues the row that reaches it.
    face_around_keep_out(
        Point3::new(-0.3, -0.25, fixture::TOP + 0.05),
        Point3::new(0.3, 0.25, fixture::TOP + 0.7),
    );
}

fn face_around_keep_out(low: Point3, high: Point3) {
    let mut case = fixture::plate();
    let guard = Fixture::box_from_bounds("datum pad", low, high).unwrap();
    case.fixtures.push(guard.clone());
    let blank = fixture::blank(case.stock);
    let stock = DexelStock::new(
        blank,
        DexelSettings {
            spacing: Some(PITCH),
            finish_tolerance: TOL,
        },
    )
    .unwrap();
    let keep_outs = [guard.mesh.clone()];
    for direction in [LineDirection::Zigzag, LineDirection::OneWay] {
        let params = FacingParams {
            direction,
            ..PARAMS
        };
        let pattern = Facing {
            keep_outs: &keep_outs,
            ..face(&case, params)
        };
        let path = build(&case, &plane(), &pattern, &stock, Rigid::identity(), params).unwrap();
        let mut tools = ToolTable::new();
        tools.insert(path.tool.clone(), case.tools[0].assembly().unwrap());
        let faced = stock
            .commit(&path, &tools, CommitOptions::default())
            .unwrap();
        assert!(
            faced.last_commit().unwrap().collisions.is_empty(),
            "{direction:?}"
        );
        // Material beside the guard is cleared up to the keep-out clearance,
        // with no scallops left by the row ends.
        let near = 0.1 + 2.0 * PITCH;
        let mut left = Vec::new();
        for i in 0..=60 {
            for j in 0..=48 {
                let point =
                    Point3::new(-1.5 + 0.05 * f64::from(i), -1.2 + 0.05 * f64::from(j), 0.05);
                let outside = (low.x - point.x)
                    .max(point.x - high.x)
                    .max(low.y - point.y)
                    .max(point.y - high.y);
                if outside > near && faced.occupied(point).unwrap().inside {
                    left.push(point);
                }
            }
        }
        assert!(
            left.is_empty(),
            "{direction:?}: {} points uncut, first {:?}",
            left.len(),
            left.first()
        );
        // The pad under the guard keeps its stock.
        let under = Point3::new(low.x.midpoint(high.x), low.y.midpoint(high.y), 0.5);
        assert!(faced.occupied(under).unwrap().inside);
    }
}

#[test]
fn facing_load_peak_is_queryable_on_the_planned_path() {
    use chipwise_loads::{Calculator, Metric, Policy, ReplayOptions};
    use chipwise_stockview::{EngagementDensity, StockBlank, box_snapshot};

    let case = fixture::plate();
    let StockBlank::Box(bounds) = fixture::blank(case.stock) else {
        unreachable!()
    };
    let stock = box_snapshot(bounds, PITCH).unwrap();
    let params = FacingParams {
        floor: 0.19,
        stepdown: 0.7,
        ..PARAMS
    };
    let path = build(
        &case,
        &plane(),
        &face(&case, params),
        stock.as_ref(),
        Rigid::identity(),
        params,
    )
    .unwrap();
    let mut tools = ToolTable::new();
    tools.insert(path.tool.clone(), case.tools[0].assembly().unwrap());
    let profile = serde_json::from_value(serde_json::json!({
        "machine": {"name":"test", "max_feed_mm_min":6000., "max_rpm":4000.,
                    "min_rpm":75., "peak_torque_rpm":1000., "spindle_power_kw":0.746},
        "material":{"name":"aluminum","unit_power_kw_per_cm3_min":0.015,
                    "tooling":{"carbide":{"chipload_ratio":{"minimum":0.006,"maximum":0.012},
                    "surface_speed_m_min":{"minimum":380.,"maximum":760.}}}},
        "family":{"name":"flat_endmill","geometry":"flat"},
        "tool":{"name":"test mill","diameter_mm":2. * RADIUS,"flute_length_mm":3.,
                "flutes":3,"stickout_mm":4.,"tool_id":path.tool.0,"tool_material":"carbide"}
    }))
    .unwrap();
    let report = Calculator::new(&profile, None, Policy::default())
        .unwrap()
        .analyze_path(
            &path,
            &tools,
            stock,
            ReplayOptions {
                commit: CommitOptions {
                    spindle_rpm: Some(3000.),
                    ..Default::default()
                },
                density: EngagementDensity {
                    angular_samples: 48,
                    axial_step_mm: 0.1,
                    path_step_mm: Some(0.2),
                },
                ..Default::default()
            },
        )
        .unwrap()
        .report;
    let peak = report.peak(Metric::PeakResultantForceN).unwrap();
    assert!(peak.value > 0.);
    let point = report.at_time(peak.sample.time_s).unwrap();
    assert_eq!(point.op, path.op.0);
    assert_eq!(point.tip_mm, peak.sample.tip_mm);
}
