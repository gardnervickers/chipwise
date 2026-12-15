//! Verify generated wall finishing against independent camcheck fixtures.

use std::time::Instant;

use chipwise_camcheck::{
    Case, CaseReport, Fixture, L4Options, Operation, RunOptions, Tier,
    coupon::wall::{Coupon, FINISH, coupon},
    run_case, run_case_with_l4,
};
use chipwise_camcore::{
    axis::{Fixed, MachineAdmissible},
    chart::PlaneChart,
    link::{StandardLinker, StockLinking},
    pipeline::{self, CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanOptions, Projection},
    select::{Selection, Target},
};
use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_dexel::stock::{Settings, StockShape};
use chipwise_geom::{Aabb3, Curve3, Point3, Rigid, Unit3, glam::DQuat, tolerance::ToleranceBudget};
use chipwise_kinematics::{Setup, profiles};
use chipwise_ops_prismatic::contour::{
    Boundary, Direction, Side,
    bands::{BandedContour, WallBand, WallOptions, WallReport},
};
use chipwise_stockview::{CommitOptions, DexelStock, StockBlank, ToolTable};
use chipwise_toolpath::{MachineEvent, MoveKind, Span, SpindleDirection};

#[test]
fn wall_fixtures_plan_deterministically_and_replay_linuxcnc() {
    let pool = |count| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(count)
            .build()
            .unwrap()
    };
    let single = pool(1);
    let parallel = pool(4);
    for kind in Coupon::ALL {
        let mut case = coupon(kind).unwrap();
        let (finish, seconds, fixtures, wall) = single.install(|| replan(&case, kind));
        let (repeated, parallel_seconds, repeated_fixtures, repeated_wall) =
            parallel.install(|| replan(&case, kind));
        eprintln!(
            "{} finish plan {seconds:.6} s (1 thread), {parallel_seconds:.6} s (4 threads)",
            case.id
        );
        assert_eq!(finish, repeated, "{} planning changed", case.id);
        assert!(fixtures.is_empty());
        assert_eq!(fixtures, repeated_fixtures);
        assert_eq!(wall, repeated_wall);
        assert_corner_leftovers(kind, &wall);
        if std::env::var_os("CHIPWISE_ENFORCE_PLAN_BUDGET").is_some_and(|value| value == "1") {
            assert!(
                seconds.max(parallel_seconds) <= 5.0,
                "{} finish plan exceeds 5 s",
                case.id
            );
        }
        assert_motion(&finish, kind);
        case.operations[1] = finish;
        let canonical = run_case(&case, &RunOptions::default()).unwrap();
        assert_eq!(canonical.mutations.len(), case.mutations.len());
        accepted(&canonical);
        let posted = run_case_with_l4(
            &case,
            &RunOptions {
                run_mutations: false,
                ..RunOptions::default()
            },
            L4Options {
                dialect: "linuxcnc-tcp",
                ..L4Options::new("xyz")
            },
        )
        .unwrap();
        accepted(&posted);
        assert_sharp_pocket_no_gouge(kind, &canonical);
        assert_sharp_pocket_no_gouge(kind, &posted);
    }
}

#[test]
fn wall_fixtures_report_trimmed_riser_and_keep_clear_wall() {
    let kind = Coupon::SteppedShoulder;
    let mut case = coupon(kind).unwrap();
    case.fixtures.push(
        Fixture::box_from_bounds(
            "upper-riser-jaw",
            Point3::new(-2.1, -4.2, 0.0),
            Point3::new(-1.72, 4.2, 0.4),
        )
        .unwrap(),
    );
    let (finish, _, leftovers, wall) = replan(&case, kind);
    assert_eq!(leftovers, ["upper-riser-jaw"]);
    assert!(wall.leftovers.is_empty());
    case.operations[1] = finish;
    let report = run_case_with_l4(
        &case,
        &RunOptions {
            tier: Tier::Full,
            run_mutations: false,
            ..RunOptions::default()
        },
        L4Options {
            dialect: "linuxcnc-tcp",
            ..L4Options::new("xyz")
        },
    )
    .unwrap();
    let gate = |name| report.gates.iter().find(|gate| gate.name == name).unwrap();
    for name in [
        "validation",
        "gouge",
        "collisions",
        "rapid_through_stock",
        "leftover/finish-wall/lower-riser",
    ] {
        assert!(gate(name).pass, "{:?}", gate(name));
    }
    let uncut_riser = gate("leftover/finish-wall/upper-riser");
    assert!(!uncut_riser.pass, "{uncut_riser:?}");
    eprintln!(
        "fixture trim: {leftovers:?}, upper riser leftover {:.5} mm",
        uncut_riser.value.unwrap()
    );
}

#[test]
#[ignore = "Full tier fine-grid replay"]
fn wall_fixtures_replay_full() {
    for kind in Coupon::ALL {
        let mut case = coupon(kind).unwrap();
        case.operations[1] = replan(&case, kind).0;
        let report = run_case(
            &case,
            &RunOptions {
                tier: Tier::Full,
                ..RunOptions::default()
            },
        )
        .unwrap();
        assert_eq!(report.mutations.len(), case.mutations.len());
        accepted(&report);
        assert_sharp_pocket_no_gouge(kind, &report);
    }
}

fn assert_motion(finish: &Operation, kind: Coupon) {
    assert!(matches!(
        finish.path.spans[0],
        Span::Event(MachineEvent::Spindle {
            rpm,
            direction: SpindleDirection::Cw,
        }) if rpm > 0.0
    ));
    let mut depths = Vec::new();
    let mut leads = 0;
    for span in &finish.path.spans {
        if let Span::ConstantAxis { axis, moves } = span {
            assert_eq!(*axis, Unit3::Z);
            for motion in moves {
                if motion.kind == MoveKind::Cut {
                    depths.push(motion.curve.end().z);
                }
                if motion.kind == MoveKind::Lead && matches!(motion.curve, Curve3::Arc { .. }) {
                    leads += 1;
                }
            }
        }
    }
    let minimum_leads = if matches!(kind, Coupon::SharpPocket) {
        2
    } else {
        4
    };
    assert!(
        leads >= minimum_leads,
        "{kind:?} requires checked arc approaches and departures"
    );
    depths.sort_by(f64::total_cmp);
    depths.dedup_by(|a, b| (*a - *b).abs() < 1e-8);
    match kind {
        Coupon::PocketIsland | Coupon::SharpPocket => {
            assert_eq!(depths.len(), 1, "{depths:?}");
            assert!((depths[0] + 2.36).abs() < 1e-8, "{depths:?}");
        }
        Coupon::SteppedShoulder => {
            assert!(depths.len() >= 4, "{depths:?}");
            assert!((depths[0] + 2.71).abs() < 1e-8, "{depths:?}");
            assert!(
                depths.iter().any(|z| (*z + 1.21).abs() < 1e-8),
                "{depths:?}"
            );
        }
    }
}

fn assert_corner_leftovers(kind: Coupon, wall: &WallReport) {
    if !matches!(kind, Coupon::SharpPocket) {
        assert!(wall.leftovers.is_empty(), "{wall:?}");
        return;
    }
    assert_eq!(wall.leftovers.len(), 4);
    for leftover in &wall.leftovers {
        assert_eq!(leftover.band, 0);
        assert_eq!(
            leftover.at.truncate().abs(),
            chipwise_geom::Point2::new(6.0, 5.0)
        );
        assert!((leftover.at.z + 2.36).abs() < 1e-8);
        let corner = leftover.corner.unwrap();
        assert_eq!(corner.radius_mm, 1.0);
        assert!((corner.remaining_mm - (2.0_f64.sqrt() - 1.0)).abs() < 1e-8);
    }
}

fn assert_sharp_pocket_no_gouge(kind: Coupon, report: &CaseReport) {
    if matches!(kind, Coupon::SharpPocket) {
        assert_eq!(report.metrics.as_ref().unwrap().gouge_max_mm, 0.0);
    }
}

fn accepted(report: &CaseReport) {
    let failed = report
        .gates
        .iter()
        .filter(|gate| !gate.pass)
        .collect::<Vec<_>>();
    let bad_mutations = report
        .mutations
        .iter()
        .filter(|mutation| !mutation.passed)
        .collect::<Vec<_>>();
    if let Some(metrics) = &report.metrics {
        let leftovers = metrics.per_operation[FINISH]
            .faces
            .iter()
            .map(|(name, metric)| (name, metric.leftover_max_mm))
            .collect::<Vec<_>>();
        eprintln!(
            "{} {:?}/{:?} at {:.3} mm: gouge {:.5} mm, wall leftover {leftovers:?}, {} collisions",
            report.case_id,
            report.tier,
            report.level,
            report.spacing_mm,
            metrics.gouge_max_mm,
            metrics.collisions.len(),
        );
        if let Some(gouge) = metrics
            .regions
            .iter()
            .filter(|region| region.gouge)
            .max_by(|a, b| a.max_mm.total_cmp(&b.max_mm))
        {
            eprintln!("maximum replay gouge witness {:?}", gouge.location);
        }
    }
    assert!(
        report.passed,
        "{} {:?}: {failed:?}, {bad_mutations:?}",
        report.case_id, report.level
    );
}

fn incoming_stock(case: &Case, budget: ToleranceBudget) -> DexelStock {
    let StockShape::Box { min, max } = case.stock else {
        unreachable!("wall fixtures use a rectangular blank");
    };
    let blank = StockBlank::Box(Aabb3 {
        min: min.into(),
        max: max.into(),
    });
    let stock = DexelStock::new(
        blank,
        Settings {
            spacing: Some(0.08),
            finish_tolerance: case.tolerance_mm,
        },
    )
    .unwrap();
    let rough = &case.operations[0].path;
    let mut tools = ToolTable::new();
    tools.insert(
        rough.tool.clone(),
        case.tool(&rough.tool.0).unwrap().assembly().unwrap(),
    );
    let stock = stock
        .commit(
            rough,
            &tools,
            CommitOptions {
                budget,
                ..CommitOptions::default()
            },
        )
        .unwrap();
    assert!(
        stock.last_commit().unwrap().collisions.is_empty(),
        "roughing reference collided"
    );
    stock
}

fn replan(case: &Case, kind: Coupon) -> (Operation, f64, Vec<String>, WallReport) {
    let reference = &case.operations[1];
    let mut finish = reference.clone();
    let tool = &reference.path.tool;
    let assembly = case.tool(&tool.0).unwrap().assembly().unwrap();
    let budget = ToleranceBudget::finishing()
        .scaled_to(case.tolerance_mm)
        .unwrap();
    let stock = incoming_stock(case, budget);

    let machine = profiles::named("xyz").unwrap();
    let setup = Setup::default();
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap());
    let mut scene = ClearanceScene::new();
    scene.add_part("coupon", &case.part, 0.0, 0.0).unwrap();
    for fixture in &case.fixtures {
        scene
            .add_mesh(&fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.0)
            .unwrap();
    }
    let mut env = PlanEnv {
        part: &case.part,
        part_bvh: scene.part_bvh(&case.part).unwrap(),
        scene: &scene,
        pose_obstacles: None,
        assembly: &assembly,
        admissible: &MachineAdmissible {
            model: &machine,
            setup: &setup,
        },
        tolerance: budget,
        stock: Some(&stock),
        cancellation: Default::default(),
        progress: None,
    };
    let bands = kind
        .walls()
        .unwrap()
        .into_iter()
        .map(|wall| WallBand {
            mesh_reserve_mm: 0.0,
            boundary: Boundary {
                contour: wall.contour,
                side: if wall.inside {
                    Side::Inside
                } else {
                    Side::Outside
                },
            },
            top: wall.top,
            cut_z: wall.floor + 0.04,
        })
        .collect();
    let pattern = BandedContour::new(
        bands,
        WallOptions {
            stepdown_mm: 0.80,
            radial_allowance_mm: 0.0,
            max_radial_stock_mm: 0.62,
            final_offset_mm: 0.0,
            flute_length_mm: 4.0,
            full_depth: !matches!(kind, Coupon::SteppedShoulder),
            spring_pass: false,
            direction: Direction::Climb,
            lead_radius_mm: match kind {
                Coupon::PocketIsland | Coupon::SharpPocket => 0.88,
                Coupon::SteppedShoulder => 1.15,
            },
            floor_skin_mm: 0.0,
            overlap_mm: 0.0,
            start: None,
        },
    );
    let job = OpInput {
        op: reference.path.op.clone(),
        tool: tool.clone(),
        chart: &chart,
        region: None,
        pattern: &pattern,
        policy: &Fixed(Unit3::Z),
        projection: Projection::CheckOnlyAnalytic,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 0.0,
        feeds: MoveFeeds {
            cut: 500.0,
            lead: 300.0,
            plunge: 120.0,
            ramp: 180.0,
            link: 180.0,
            retract: 300.0,
            rapid: None,
        },
        clearance_margin: 1.0,
        parameters: Default::default(),
    };
    let target = if matches!(kind, Coupon::SharpPocket) {
        Target::Faces(case.face_sets.values().flatten().copied().collect())
    } else {
        Target::Faces(
            reference
                .target_faces
                .iter()
                .flat_map(|name| case.face_sets[name].iter().copied())
                .collect(),
        )
    };
    let selection = Selection {
        target,
        ..Selection::default()
    };
    let selected = job.with_selection(&selection);
    let links = {
        let mut policy = pattern.link_options();
        policy.stock.linking = StockLinking::Rolling;
        policy
    };
    let linker = StandardLinker::new(links, Some(&stock));
    let options = PlanOptions {
        local_stock_bounds: true,
        ..PlanOptions::for_setup()
    };
    let start = Instant::now();
    let (path, leftovers) =
        pipeline::plan_with_fixture_leftovers(&selected.as_input(), &mut env, &linker, &options)
            .unwrap_or_else(|err| panic!("{}: {err}", case.id));
    let seconds = start.elapsed().as_secs_f64();
    finish.path = path.path;
    finish.path.spans.insert(0, reference.path.spans[0].clone());
    (
        finish,
        seconds,
        leftovers,
        pattern.report().unwrap().clone(),
    )
}
