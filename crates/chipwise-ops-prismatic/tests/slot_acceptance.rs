//! Verify generated slot motion against independent analytic coupons and posted replay.

use std::time::Instant;

use chipwise_camcheck::{
    Case, CaseReport, Fixture, L4Options, Operation, RunOptions, Tier,
    coupon::slot::{Coupon, PREPARE, SLOT, coupon, prepared_open},
    posted::post_case,
    run_case, run_case_with_l4,
};
use chipwise_camcore::{
    axis::{Fixed, MachineAdmissible},
    chart::PlaneChart,
    link::StandardLinker,
    pipeline::{self, CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanOptions, Projection},
};
use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_dexel::stock::{Settings, StockShape};
use chipwise_geom::{Aabb3, Point2, Point3, Rigid, Unit3, glam::DQuat, tolerance::ToleranceBudget};
use chipwise_kinematics::{Setup, profiles};
use chipwise_ops_prismatic::slot::{Slot, SlotEnd, SlotOptions, Slotting};
use chipwise_stockview::{CommitOptions, DexelStock, StockBlank, ToolTable};
use chipwise_toolpath::{Feed, MachineEvent, MoveKind, Span, SpindleDirection};

const STEPDOWN: f64 = 0.5;
const POST: L4Options<'static> = L4Options {
    dialect: "linuxcnc-tcp",
    ..L4Options::new("xyz")
};

#[test]
fn slot_coupons_plan_deterministically_and_replay_linuxcnc() {
    let pool = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
    };
    let (single, parallel) = (pool(1), pool(4));
    for kind in Coupon::ALL {
        let mut case = coupon(kind).unwrap();
        let (operation, seconds, leftovers) = single.install(|| replan(&case, kind));
        let (repeated, parallel_seconds, repeated_leftovers) =
            parallel.install(|| replan(&case, kind));
        assert_eq!(operation, repeated, "{} planning changed", case.id);
        assert!(leftovers.is_empty() && repeated_leftovers.is_empty());
        eprintln!(
            "{} plan {seconds:.6} s (1 thread), {parallel_seconds:.6} s (4 threads)",
            case.id
        );
        if std::env::var_os("CHIPWISE_ENFORCE_PLAN_BUDGET").is_some_and(|value| value == "1") {
            assert!(
                seconds.max(parallel_seconds) <= 5.0,
                "{} slot plan exceeds 5 s",
                case.id
            );
        }
        assert_motion(&operation, kind);
        case.operations[0] = operation;
        let posted = post_case(&case, POST).unwrap();
        // Like Fusion's post, the program sets no path mode.
        assert!(
            !posted
                .program
                .text
                .split_ascii_whitespace()
                .any(|word| matches!(word, "G61" | "G64")),
            "{} leaves path control to the controller",
            case.id
        );
        let options = RunOptions::default();
        accepted(&run_case(&case, &options).unwrap(), case.mutations.len());
        accepted(
            &run_case_with_l4(&case, &options, POST).unwrap(),
            case.mutations.len(),
        );
    }
}

#[test]
fn slot_coupons_report_fixture_trim() {
    let kind = Coupon::OpenNarrow;
    let mut case = coupon(kind).unwrap();
    case.fixtures.push(
        Fixture::box_from_bounds(
            "north-slot-jaw",
            Point3::new(-1.0, 1.21, 0.02),
            Point3::new(1.0, 2.0, 0.5),
        )
        .unwrap(),
    );
    let (operation, _, leftovers) = replan(&case, kind);
    assert_eq!(leftovers, ["north-slot-jaw"]);
    case.operations[0] = operation;
    let options = RunOptions {
        tier: Tier::Full,
        run_mutations: false,
        ..RunOptions::default()
    };
    let report = run_case_with_l4(&case, &options, POST).unwrap();
    let gate = |name| report.gates.iter().find(|gate| gate.name == name).unwrap();
    for name in [
        "validation",
        "gouge",
        "collisions",
        "rapid_through_stock",
        "leftover/mill-slot/south-wall",
    ] {
        assert!(gate(name).pass, "{:?}", gate(name));
    }
    let north = gate("leftover/mill-slot/north-wall");
    assert!(
        !north.pass,
        "fixture trim must leave material on the north wall: {north:?}"
    );
}

#[test]
fn slot_coupons_finish_remaining_stock_after_preparation() {
    let mut case = prepared_open().unwrap();
    let (operation, _, leftovers) = replan(&case, Coupon::OpenNarrow);
    assert!(leftovers.is_empty());
    case.operations[1] = operation;
    let options = RunOptions {
        tier: Tier::Full,
        ..RunOptions::default()
    };
    let report = run_case_with_l4(&case, &options, POST).unwrap();
    accepted(&report, 0);
    let metrics = report.metrics.unwrap();
    let stock_after_prep = metrics.per_operation[PREPARE].deviation.leftover_volume_mm3;
    let stock_after_finish = metrics.per_operation[SLOT].deviation.leftover_volume_mm3;
    assert!(
        stock_after_prep > 5.0
            && stock_after_prep < 0.5 * metrics.removed_volume_mm3
            && stock_after_finish < 0.1 * stock_after_prep,
        "allowance after preparation {stock_after_prep:.3} mm³, after slotting {stock_after_finish:.3} mm³, total removed {:.3} mm³",
        metrics.removed_volume_mm3
    );
    eprintln!("Prepared slot allowance {stock_after_prep:.3} → {stock_after_finish:.3} mm³");
}

#[test]
#[ignore = "Full tier fine-grid slot replay"]
fn slot_coupons_replay_full() {
    for kind in Coupon::ALL {
        let mut case = coupon(kind).unwrap();
        case.operations[0] = replan(&case, kind).0;
        let options = RunOptions {
            tier: Tier::Full,
            ..RunOptions::default()
        };
        accepted(&run_case(&case, &options).unwrap(), case.mutations.len());
        accepted(
            &run_case_with_l4(&case, &options, POST).unwrap(),
            case.mutations.len(),
        );
    }
}

fn replan(case: &Case, kind: Coupon) -> (Operation, f64, Vec<String>) {
    let (reference, preparations) = case.operations.split_last().unwrap();
    let mut operation = reference.clone();
    let tool = &operation.path.tool;
    let assembly = case.tool(&tool.0).unwrap().assembly().unwrap();
    let tolerance = ToleranceBudget::finishing()
        .scaled_to(case.tolerance_mm)
        .unwrap();
    let StockShape::Box { min, max } = case.stock else {
        unreachable!("slot coupons have a rectangular blank");
    };
    let mut stock = DexelStock::new(
        StockBlank::Box(Aabb3 {
            min: min.into(),
            max: max.into(),
        }),
        Settings {
            spacing: Some(0.1),
            finish_tolerance: case.tolerance_mm,
        },
    )
    .unwrap();
    for preparation in preparations {
        let path = &preparation.path;
        let mut tools = ToolTable::new();
        tools.insert(
            path.tool.clone(),
            case.tool(&path.tool.0).unwrap().assembly().unwrap(),
        );
        stock = stock
            .commit(
                path,
                &tools,
                CommitOptions {
                    budget: tolerance,
                    ..CommitOptions::default()
                },
            )
            .unwrap();
        assert!(stock.last_commit().unwrap().collisions.is_empty());
    }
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
        tolerance,
        stock: Some(&stock),
        cancellation: Default::default(),
        progress: None,
    };
    let slot = kind.slot();
    let pattern = Slotting::new(
        Slot {
            a: Point2::new(slot.start_x, 0.0),
            b: Point2::new(slot.end_x, 0.0),
            ends: [
                if slot.open_start {
                    SlotEnd::Open
                } else {
                    SlotEnd::Round
                },
                SlotEnd::Round,
            ],
            width: slot.width,
            top: 0.0,
            floor: slot.floor,
        },
        SlotOptions {
            stepdown_mm: STEPDOWN,
            stepover_mm: 0.25,
            rough_wall_allowance_mm: 0.16,
            radial_allowance_mm: 0.0,
            bottom_allowance_mm: 0.0,
            extra_clearance_mm: 0.0,
            chip_clearance: true,
            ramp_angle_deg: chipwise_ops_prismatic::slot::DEFAULT_RAMP_ANGLE_DEG,
        },
    );
    let job = OpInput {
        op: operation.path.op.clone(),
        tool: tool.clone(),
        chart: &chart,
        region: None,
        pattern: &pattern,
        policy: &Fixed(Unit3::Z),
        projection: Projection::CheckOnlyAnalytic,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: slot.floor,
        feeds: MoveFeeds {
            cut: if matches!(kind, Coupon::DeepClosed) {
                60.0
            } else {
                240.0
            },
            lead: 160.0,
            plunge: 100.0,
            ramp: 120.0,
            link: 180.0,
            retract: 240.0,
            rapid: None,
        },
        clearance_margin: 1.0,
        parameters: Default::default(),
    };
    let linker = StandardLinker::new(pattern.link_options(2.0), Some(&stock));
    let options = PlanOptions {
        local_stock_bounds: true,
        ..PlanOptions::for_setup()
    };
    let start = Instant::now();
    let (path, leftovers) =
        pipeline::plan_with_fixture_leftovers(&job, &mut env, &linker, &options)
            .unwrap_or_else(|err| panic!("{}: {err}", case.id));
    let seconds = start.elapsed().as_secs_f64();
    let spindle = operation.path.spans[0].clone();
    operation.path = path.path;
    operation.path.spans.insert(0, spindle);
    (operation, seconds, leftovers)
}

fn assert_motion(operation: &Operation, kind: Coupon) {
    assert!(matches!(
        operation.path.spans.first(),
        Some(Span::Event(MachineEvent::Spindle { rpm, direction: SpindleDirection::Cw }))
            if *rpm > 0.0
    ));
    let slot = kind.slot();
    let motions = operation.path.spans.iter().filter_map(|span| match span {
        Span::ConstantAxis { axis, moves } => {
            assert_eq!(*axis, Unit3::Z);
            Some(moves)
        }
        _ => None,
    });
    let moves: Vec<_> = motions.flatten().collect();
    let first_cut = moves
        .iter()
        .find(|motion| motion.kind.is_cutting())
        .unwrap();
    if slot.open_start {
        assert!(
            first_cut.curve.start().x <= slot.start_x - 1.0 + 1e-8,
            "approach should start with the cutter outside stock: {first_cut:?}"
        );
    } else {
        assert!(
            moves.iter().any(|motion| motion.kind == MoveKind::Ramp),
            "{kind:?} needs a material ramp"
        );
        let mut cleared = 0.0_f64;
        for motion in &moves {
            if motion.kind == MoveKind::Plunge {
                assert!(
                    motion.curve.end().z >= cleared - 1e-8,
                    "{kind:?} plunges below previously cleared depth {cleared}: {motion:?}"
                );
            }
            if motion.kind == MoveKind::Cut {
                cleared = cleared.min(motion.curve.end().z);
            }
        }
    }
    let mut depths: Vec<_> = moves
        .iter()
        .filter_map(|motion| (motion.kind == MoveKind::Cut).then(|| motion.curve.end().z))
        .collect();
    depths.sort_by(|a, b| b.total_cmp(a));
    depths.dedup_by(|a, b| (*a - *b).abs() < 1e-8);
    assert!(depths.len() >= (-slot.floor / STEPDOWN).ceil() as usize);
    assert!(
        (depths.last().unwrap() - slot.floor).abs() < 1e-8,
        "{depths:?}"
    );
    assert!(-depths[0] <= STEPDOWN + 1e-8, "{depths:?}");
    assert!(
        depths
            .windows(2)
            .all(|pair| pair[0] - pair[1] <= STEPDOWN + 1e-8),
        "{depths:?}"
    );
    if slot.open_start {
        let wall_offset = slot.width / 2.0 - 1.0;
        let cuts_wall = |offset: f64, direction: f64| {
            moves.iter().any(|motion| {
                let [start, end] = [motion.curve.start(), motion.curve.end()];
                motion.kind == MoveKind::Cut
                    && (start.y - offset).abs() < 1e-8
                    && (end.y - offset).abs() < 1e-8
                    && (end.z - slot.floor).abs() < 1e-8
                    && direction * (end.x - start.x) > 1.0
            })
        };
        assert!(
            cuts_wall(-wall_offset, 1.0),
            "south wall must climb toward the cap"
        );
        assert!(
            cuts_wall(wall_offset, -1.0),
            "north wall must climb toward the mouth"
        );
    }

    let chip: Vec<_> = moves
        .into_iter()
        .filter(|motion| motion.tag.chip_clearance)
        .collect();
    if matches!(kind, Coupon::DeepClosed) {
        assert!(!chip.is_empty(), "deep slots need chip evacuation");
        for pair in chip.chunks(2) {
            let [lift, back] = pair else {
                panic!("unpaired chip withdrawal {pair:?}")
            };
            assert_eq!(lift.kind, MoveKind::Retract);
            assert_eq!(back.kind, MoveKind::Link);
            assert!(matches!(lift.feed, Feed::PerMinute(feed) if feed > 0.0));
            assert!(matches!(back.feed, Feed::PerMinute(feed) if feed > 0.0));
            assert_eq!(lift.curve.start(), back.curve.end());
            assert_eq!(lift.curve.end(), back.curve.start());
            assert_eq!(lift.curve.start().truncate(), lift.curve.end().truncate());
            assert!(lift.curve.start().z < -5.0 && lift.curve.end().z > 0.0);
        }
        eprintln!("{kind:?}: {} chip withdrawals", chip.len() / 2);
    } else {
        assert!(chip.is_empty(), "{kind:?} has unnecessary chip withdrawals");
    }
}

fn accepted(report: &CaseReport, mutations: usize) {
    let failed: Vec<_> = report.gates.iter().filter(|gate| !gate.pass).collect();
    let bad_mutations: Vec<_> = report
        .mutations
        .iter()
        .filter(|mutation| !mutation.passed)
        .collect();
    assert_eq!(report.mutations.len(), mutations);
    if let Some(metrics) = &report.metrics {
        let leftover = metrics.per_operation[SLOT]
            .faces
            .values()
            .map(|face| face.leftover_max_mm)
            .fold(0.0_f64, f64::max);
        eprintln!(
            "{} {:?}/{:?} at {:.3} mm: gouge {:.5} mm, leftover {:.5} mm, {} collisions",
            report.case_id,
            report.tier,
            report.level,
            report.spacing_mm,
            metrics.gouge_max_mm,
            leftover,
            metrics.collisions.len(),
        );
    }
    assert!(
        report.passed,
        "{} {:?}: {failed:?}, {bad_mutations:?}",
        report.case_id, report.level
    );
}
