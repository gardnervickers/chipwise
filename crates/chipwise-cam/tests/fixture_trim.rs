use chipwise_cam::spec::OpKind;
use chipwise_cam::{
    Job, OperationTargets, Part, Planned, Planner, Stock, Workholding, analyse_step,
    effective_tool_library,
    engine::{
        NextRegistry,
        environment::{fixture_meshes, import_library, part_mesh, tool_definition},
    },
};
use chipwise_camcheck::{
    Case, Fixture, Operation, ToolDefinition,
    posted::{L4Options, post_case},
};
use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    link::{EntryStyle, LinkOptions},
    pattern::{LineDirection, ParallelLines},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, Projection},
};
use chipwise_chain::{FixtureMesh, PlanInput, draft_and_link};
use chipwise_contact::{
    ClearanceScene, LinearMove, ObstacleKind, SweepOptions, SweepStatus, ToolPose, swept_clearance,
};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Aabb3, Point2, Point3, Region2, Rigid, Unit3, tolerance::ToleranceBudget};
use chipwise_kinematics::{Setup, profiles};
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::{MoveKind, OpId, Span, ToolId, Toolpath};
use serde_json::json;

const DRILLED_PLATE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/drilled-plate.step");
const SLOTS: &[u8] = include_bytes!("../../../cam/fixtures/coupons/slots.step");

fn coupon_operation(step: &[u8], kind: &str) -> (Part, Planner, Job, String) {
    let part = analyse_step(step).unwrap();
    let mut planner = Planner::default();
    let job = Job {
        workholding: Some(Workholding::Plate),
        stock: Stock::grown([22., 22., 0.], [22., 22., 1.]),
        ..Job::default()
    };
    // The outline names the suggested operations without planning them.
    let mut job = planner
        .outline(
            &part,
            chipwise_cam::Planner::default()
                .with_suggested_setups(&part, job)
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    let mut id = None;
    for operation in &mut job.operations {
        operation.enabled = operation.kind.as_str() == kind
            && (kind != "outside_profile" || operation.name == "Mill outside profile");
        if operation.enabled {
            id = Some(operation.id.clone());
            if kind == "outside_profile" {
                // 0.5 mm above the bottom of the 10 mm plate under 1 mm of
                // top stock.
                operation
                    .overrides
                    .insert("floor_z_mm".into(), json!(-10.5));
            }
        }
    }
    (
        part,
        planner,
        job,
        id.expect("the coupon has this operation"),
    )
}

fn operation_case(part: &Part, planned: &Planned, id: &str) -> Case {
    let path = NextRegistry::production()
        .plan_operation(planned, id)
        .unwrap();
    let operation = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    let setup = planned.plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["id"] == operation.setup)
        .unwrap();
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let mut case = Case::from_mesh(
        id,
        &operation.name,
        part_mesh(part).unwrap(),
        StockShape::Box {
            min: stock.min,
            max: stock.max,
        },
    );
    let library = import_library(&effective_tool_library(&planned.job).unwrap()).unwrap();
    let definition = tool_definition(&library, operation, &path.tool.0).unwrap();
    case.tools.push(ToolDefinition {
        tool_number: definition.number.unwrap(),
        holder: library.holder_for(&definition).cloned(),
        definition,
    });
    case.tolerance_mm = planned.job.finish_tolerance_mm;
    case.fixtures = fixture_meshes(setup, &[id])
        .unwrap()
        .into_iter()
        .map(|fixture| Fixture {
            name: fixture.name,
            mesh: fixture.mesh,
        })
        .collect();
    case.operations.push(Operation {
        path: path.clone(),
        allowance_mm: 0.0,
        target_faces: Vec::new(),
    });
    case
}

fn check_posted(case: &Case, spacing: f64, clearance: f64) {
    let posted = post_case(case, L4Options::new("xyz")).unwrap();
    assert!(
        posted
            .program
            .text
            .lines()
            .any(|line| line.starts_with("G1 "))
    );
    let replay = posted.replay(case, spacing).unwrap();
    assert!(replay.fidelity_gates.iter().all(|gate| gate.pass));
    assert!(
        replay.sweep.fixture_collisions.is_empty(),
        "{:?}",
        replay.sweep.fixture_collisions
    );
    let summary = replay.sweep.simulation.summary;
    assert!(summary.gouge_max_mm <= case.tolerance_mm, "{summary:?}");
    assert!(summary.leftover_max_mm > 0.0, "{summary:?}");
    assert!(replay.sweep.motion.origins.iter().any(|move_| {
        matches!(
            move_.kind,
            MoveKind::Rapid | MoveKind::Link | MoveKind::Retract
        )
    }));
    if clearance > 0.0 {
        let tool = case.tools[0].assembly().unwrap();
        let mut scene = ClearanceScene::new();
        for fixture in &case.fixtures {
            scene
                .add_mesh(
                    &fixture.name,
                    ObstacleKind::Fixture,
                    &fixture.mesh,
                    clearance,
                )
                .unwrap();
        }
        let tool_pose = |pose: chipwise_toolpath::Pose| ToolPose {
            tip: pose.tip,
            axis: pose.axis,
        };
        for (origin, line) in replay
            .sweep
            .motion
            .origins
            .iter()
            .zip(&replay.physical_lines)
        {
            let motion =
                LinearMove::new(tool_pose(origin.from), tool_pose(origin.to), &tool).unwrap();
            let report = swept_clearance(&scene, &tool, &motion, SweepOptions::default()).unwrap();
            assert!(
                matches!(report.status, SweepStatus::Clear),
                "posted line {line}, {:?}: {:?}",
                origin.kind,
                report.status
            );
        }
    }
}

fn check_fixture_leftover(part: &Part, planned: &Planned, id: &str, fixture: &str, spacing: f64) {
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|op| op["id"] == id)
        .unwrap();
    assert_eq!(outcome["status"], "planned", "{outcome:?}");
    assert_eq!(outcome["fixture_leftovers"], json!([fixture]));
    assert_eq!(planned.readiness["leftoverCount"], 1);
    assert!(
        planned.readiness["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note["kind"] == "left" && note["target"]["fixture"] == fixture),
        "{}",
        planned.readiness
    );
    let case = operation_case(part, planned, id);
    assert!(case.operations[0].path.cutting_length() > 0.0);
    assert_passes_unbroken(&case.operations[0].path);
    check_posted(&case, spacing, 0.0);
}

/// Each pass of a level-by-level cut is kept only up to where a fixture
/// first interrupts it: its cuts run as one unbroken stretch, never
/// resuming, turning back or returning past what it left.
fn assert_passes_unbroken(path: &Toolpath) {
    let cuts: Vec<_> = path
        .spans
        .iter()
        .flat_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.as_slice(),
            _ => &[],
        })
        .filter(|motion| motion.kind == MoveKind::Cut)
        .collect();
    let mut done = std::collections::HashSet::new();
    for pair in cuts.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        if a.tag.pass == b.tag.pass {
            let gap = a.curve.end().distance(b.curve.start());
            assert!(gap < 1e-6, "pass {:?} resumes {gap} mm on", a.tag.pass);
        } else {
            assert!(done.insert(a.tag.pass), "pass {:?} resumes", a.tag.pass);
        }
    }
    let last = cuts.last().map(|motion| motion.tag.pass);
    assert!(last.is_none() || !done.contains(&last.unwrap()));
}

/// Keepouts along every edge of the stock clip each pass of the face where
/// it starts, and every later pass runs beside one left out: nothing is
/// proved, so the face is not released, and the preview shows the
/// keepouts' collisions.
#[test]
fn facing_clipped_where_every_pass_starts_is_held_with_its_collisions() {
    let (part, mut planner, mut job, id) = coupon_operation(DRILLED_PLATE, "facing");
    let [ox, oy, oz] = chipwise_cam::plan::setup_coordinates(part.bbox, &job.stock, &job.setups[0])
        .unwrap()
        .origin_model;
    let stock = job.stock.bounds(part.bbox).unwrap();
    let [x0, y0] = [stock.min[0] - ox, stock.min[1] - oy];
    let [x1, y1] = [stock.max[0] - ox, stock.max[1] - oy];
    let [bottom, top] = [part.bbox.min[2] - oz, part.bbox.max[2] - oz + 5.0];
    let strip = |id: &str, min: [f64; 2], max: [f64; 2]| {
        json!({
            "kind":"keepout", "id":id,
            "min":[min[0], min[1], bottom], "max":[max[0], max[1], top],
        })
    };
    job.fixtures = serde_json::from_value(json!({"items":[
        strip("K-x0", [x0 - 1.0, y0 - 10.0], [x0 + 1.0, y1 + 10.0]),
        strip("K-x1", [x1 - 1.0, y0 - 10.0], [x1 + 1.0, y1 + 10.0]),
        strip("K-y0", [x0 - 10.0, y0 - 1.0], [x1 + 10.0, y0 + 1.0]),
        strip("K-y1", [x0 - 10.0, y1 - 1.0], [x1 + 10.0, y1 + 1.0]),
    ]}))
    .unwrap();
    let planned = planner.plan_preview(&part, job).unwrap();
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|op| op["id"] == id)
        .unwrap();
    assert!(
        outcome["status"] == "refused" || outcome.holds_collision(),
        "{outcome:?}"
    );
}

#[test]
fn facing_and_outside_profile_trim_the_corner_keepout() {
    for kind in ["facing", "outside_profile"] {
        let (part, mut planner, mut job, id) = coupon_operation(DRILLED_PLATE, kind);
        job.fixtures = serde_json::from_value(json!({"items":[{
            "kind":"keepout", "id":"K1", "corner":"-X-Y", "size":[18.,16.], "depth":"all"
        }]}))
        .unwrap();
        let planned = planner.plan_preview(&part, job).unwrap();
        check_fixture_leftover(&part, &planned, &id, "K1", 0.5);
    }
}

#[test]
fn facing_trims_a_clamp_touching_the_part() {
    let (part, mut planner, mut job, id) = coupon_operation(DRILLED_PLATE, "facing");
    assert_eq!(job.setups[0].axes.face(), Some("top"));
    let [ox, oy, oz] = chipwise_cam::plan::setup_coordinates(part.bbox, &job.stock, &job.setups[0])
        .unwrap()
        .origin_model;
    let x = part.bbox.min[0] - ox;
    let y = part.bbox.min[1] - oy;
    let bottom = part.bbox.min[2] - oz;
    let top = part.bbox.max[2] - oz;
    job.fixtures = serde_json::from_value(json!({"items":[{
        "kind":"clamp", "id":"C1",
        "min":[x - 8., y + 8., bottom], "max":[x, y + 24., top + 5.]
    }]}))
    .unwrap();
    let planned = planner.plan_preview(&part, job).unwrap();
    check_fixture_leftover(&part, &planned, &id, "C1", 0.5);
}

#[test]
fn a_fixture_covering_the_operation_refuses_with_its_id() {
    let (part, mut planner, mut job, id) = coupon_operation(DRILLED_PLATE, "facing");
    job.fixtures = serde_json::from_value(json!({"items":[{
        "kind":"keepout", "id":"K-cover",
        "min":[-1000.,-1000.,-100.], "max":[1000.,1000.,100.]
    }]}))
    .unwrap();
    let planned = planner.plan_preview(&part, job).unwrap();
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|op| op["id"] == id)
        .unwrap();
    assert_eq!(outcome["status"], "refused", "{outcome:?}");
    assert!(
        outcome["reason"].as_str().unwrap().contains("K-cover"),
        "{outcome:?}"
    );
    assert!(!planned.has_toolpaths());
}

#[test]
fn planar_pocket_trims_an_edge_fixture_with_clearance() {
    let mut case = chipwise_camcheck::cases()
        .into_iter()
        .find(|case| case.id == "coupon/pocket-box/flat6")
        .unwrap();
    case.operations.clear();
    case.expectations.clear();
    case.mutations.clear();
    case.tools[0].definition.geometry.diameter = Some(1.5);
    case.tools[0].definition.geometry.shank_diameter = Some(1.5);
    case.tools[0].definition.geometry.flute_length = Some(4.5);
    case.fixtures = vec![
        Fixture::box_from_bounds(
            "K-pocket",
            Point3::new(7.3, -8., -2.2),
            Point3::new(9., 1.5, 2.0),
        )
        .unwrap(),
    ];
    let chart = PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 1e-9).unwrap());
    let region = Region2::rectangle(Point2::new(4., -1.2), Point2::new(8., 1.2)).unwrap();
    let pattern = ParallelLines {
        angle: 0.0,
        stepover: 0.6,
        direction: LineDirection::Zigzag,
        extend: 0.0,
    };
    let op = OpInput {
        op: OpId("round-pocket".into()),
        tool: ToolId(case.tools[0].id().into()),
        chart: &chart,
        region: Some(&region),
        pattern: &pattern,
        policy: &Fixed(Unit3::Z),
        projection: Projection::CheckOnly,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: -2.0,
        feeds: MoveFeeds {
            cut: 240.0,
            lead: 120.0,
            plunge: 80.0,
            ramp: 120.0,
            link: 240.0,
            retract: 180.0,
            rapid: None,
        },
        clearance_margin: 2.0,
        parameters: Default::default(),
    };
    let StockShape::Box { min, max } = case.stock else {
        unreachable!("pocket coupon uses a box blank");
    };
    let stock = AnalyticStock::new(
        StockBlank::Box(Aabb3 {
            min: Point3::from_array(min),
            max: Point3::from_array(max),
        }),
        case.tolerance_mm,
    )
    .unwrap();
    let clearance = 0.25;
    let planned = draft_and_link(
        &op,
        PlanInput {
            part: &case.part,
            fixtures: &[FixtureMesh {
                name: &case.fixtures[0].name,
                mesh: &case.fixtures[0].mesh,
                clearance_mm: clearance,
                retract_over: false,
            }],
            assembly: &case.tools[0].assembly().unwrap(),
            machine: &profiles::named("xyz").unwrap(),
            setup: &Setup::default(),
            tolerance: ToleranceBudget::finishing()
                .scaled_to(case.tolerance_mm)
                .unwrap(),
            stock: &stock,
            link_options: LinkOptions {
                entry: chipwise_camcore::link::EntryOptions {
                    styles: vec![EntryStyle::RampZigzag {
                        ramp_angle: 20.0_f64.to_radians(),
                    }],
                    ..Default::default()
                },
                ..Default::default()
            },
            cancellation: Default::default(),
        },
    )
    .unwrap();
    assert_eq!(planned.fixture_leftovers, ["K-pocket"]);
    assert!(planned.path.cutting_length() > 0.0);
    case.operations.push(Operation {
        path: planned.path,
        allowance_mm: 0.0,
        target_faces: vec!["round-floor".into()],
    });
    check_posted(&case, 0.125, clearance);
}

#[test]
fn parallel_finish_trims_a_clamp_and_reports_fixture_leftovers() {
    check_finishing_fixture_trim("parallel_finish");
}

#[test]
fn flat_finish_trims_a_clamp_and_reports_fixture_leftovers() {
    check_finishing_fixture_trim("flat_finish");
}

#[test]
fn slot_strategy_trims_a_keepout_and_replays_the_named_leftover() {
    let (part, mut planner, mut job, _) = coupon_operation(SLOTS, "slot");
    let mut id = None;
    for op in &mut job.operations {
        op.enabled = op.kind == OpKind::Slot && op.name == "Mill 6 mm slot";
        if op.enabled {
            id = Some(op.id.clone());
        }
    }
    let id = id.unwrap();
    let baseline = planner.plan_preview(&part, job.clone()).unwrap();
    let registry = NextRegistry::production();
    let floor = part.bbox.max[2] - 4.0;
    let reaches_cap_at_floor = |path: &Toolpath| {
        path.spans.iter().any(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.iter().any(|motion| {
                let end = motion.curve.end();
                motion.kind == MoveKind::Cut && end.x >= 9.0 - 1e-6 && (end.z - floor).abs() < 1e-6
            }),
            _ => false,
        })
    };
    assert!(reaches_cap_at_floor(
        registry.plan_operation(&baseline, &id).unwrap()
    ));

    let [ox, oy, oz] = chipwise_cam::plan::setup_coordinates(part.bbox, &job.stock, &job.setups[0])
        .unwrap()
        .origin_model;
    // The slot's +X cap centre on the slots coupon.
    let [x, y] = [9.0 - ox, 10.0 - oy];
    let rim = part.bbox.max[2] - oz;
    job.fixtures = serde_json::from_value(json!({"items":[{
        "kind":"keepout", "id":"slot-end-keepout",
        "min":[x + 1.0, y - 2.0, rim - 4.0],
        "max":[x + 2.0, y + 2.0, rim + 0.5],
    }]}))
    .unwrap();
    let trimmed = planner.plan_preview(&part, job).unwrap();
    check_fixture_leftover(&part, &trimmed, &id, "slot-end-keepout", 0.5);
    assert!(!reaches_cap_at_floor(
        registry.plan_operation(&trimmed, &id).unwrap()
    ));
}

fn check_finishing_fixture_trim(kind: &str) {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let top = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|face| face["kind"] == "plane" && face["direction"] == json!([0., 0., 1.]))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let registry = NextRegistry::production();
    let mut planner = Planner::default();
    let mut job = planner
        .plan_preview_with_registry(
            &part,
            chipwise_cam::Planner::default()
                .with_suggested_setups(
                    &part,
                    Job {
                        workholding: Some(Workholding::None),
                        stock: Stock::grown([0.; 3], [0., 0., 0.15]),
                        ..Job::default()
                    },
                )
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    for operation in &mut job.operations {
        operation.enabled = false;
    }
    let [ox, oy, oz] = chipwise_cam::plan::setup_coordinates(part.bbox, &job.stock, &job.setups[0])
        .unwrap()
        .origin_model;
    let x = part.bbox.min[0] - ox;
    let y = part.bbox.min[1] - oy;
    let z = part.bbox.max[2] - oz;
    let with_clamp = |job: &Job, shift: f64| {
        let mut job = job.clone();
        job.fixtures = serde_json::from_value(json!({"items":[{
            "kind":"clamp", "id":"C-finish",
            "min":[x - 2. + shift, y + 8., z - 1.],
            "max":[x + 7. + shift, y + 17., z + 2.]
        }]}))
        .unwrap();
        job
    };
    let id = job
        .add_operation(
            kind,
            "top",
            OperationTargets {
                faces: vec![top],
                ..Default::default()
            },
            None,
            serde_json::from_value(json!({
                "tool":"em6", "stepover_mm":1.5
            }))
            .unwrap(),
        )
        .unwrap();
    let clear = planner.plan_preview(&part, job.clone()).unwrap();
    let baseline = registry
        .plan_operation(&clear, &id)
        .unwrap_or_else(|error| panic!("{kind}: {error}"));
    assert!(baseline.cutting_length() > 0.0, "{kind}");
    assert!(clear.readiness.get("leftoverCount").is_none(), "{kind}");

    let distant = planner.plan_preview(&part, with_clamp(&job, 75.)).unwrap();
    assert_eq!(
        registry.plan_operation(&distant, &id).unwrap(),
        baseline,
        "{kind}"
    );
    assert!(distant.readiness.get("leftoverCount").is_none(), "{kind}");

    if kind == "parallel_finish" {
        for response in ["refuse", "trim", "pullAway"] {
            let mut blocked = with_clamp(&job, 0.);
            let op = blocked
                .operations
                .iter_mut()
                .find(|op| op.id == id)
                .unwrap();
            op.overrides.insert("when_blocked".into(), json!(response));
            let plan = planner.plan_preview(&part, blocked).unwrap();
            let outcome = plan
                .operation_outcomes
                .iter()
                .find(|row| row["id"] == id)
                .unwrap();
            if response == "refuse" {
                // This clamp covers the entry, so there is no complete
                // linked route. Refuse must not silently trim the first row.
                assert_eq!(outcome["status"], "refused", "{outcome:?}");
                assert_eq!(outcome["diagnostic"]["code"], "fixture_clearance");
                assert_eq!(outcome["diagnostic"]["fixture"], "C-finish");
                assert!(outcome["diagnostic"]["at"]["xyz"].is_array());
                assert!(
                    plan.programs
                        .iter()
                        .flat_map(|s| &s.toolpaths)
                        .all(|p| p.op.0 != id)
                );
            } else {
                assert!(
                    outcome["avoidance"]
                        .as_array()
                        .is_some_and(|spans| !spans.is_empty()),
                    "{response}: {outcome:?}"
                );
            }
        }
    }
    let trimmed = planner.plan_preview(&part, with_clamp(&job, 0.)).unwrap();
    check_fixture_leftover(&part, &trimmed, &id, "C-finish", 0.2);
    let path = registry.plan_operation(&trimmed, &id).unwrap();
    assert!(path.cutting_length() < baseline.cutting_length(), "{kind}");
}

/// Both sides of the flip coupon have five zigzag rows. Give each exit
/// space outside the stock so the four transitions can stay at cut depth.
/// A full retract must still take each transition up to the transfer plane.
#[test]
fn facing_between_passes_on_both_setups() {
    let part = analyse_step(include_bytes!("../../../cam/fixtures/coupons/flip.step")).unwrap();
    let mut planner = Planner::default();
    let initial = planner
        .with_suggested_setups(&part, Job::default())
        .unwrap();
    let mut initial = planner
        .outline(&part, initial, NextRegistry::production())
        .unwrap()
        .job;
    for op in &mut initial.operations {
        op.enabled = op.kind == OpKind::Facing;
        if op.enabled {
            op.overrides.insert("run_past_mm".into(), json!(0.6));
        }
    }
    let ids = initial
        .operations
        .iter()
        .filter(|op| op.enabled)
        .map(|op| op.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 2);
    for mode in [None, Some("minimum"), Some("full")] {
        let mut job = initial.clone();
        if let Some(mode) = mode {
            for op in job.operations.iter_mut().filter(|op| op.enabled) {
                op.overrides
                    .insert("heights".into(), json!({"retraction":mode}));
            }
        }
        let plan = planner.plan_preview(&part, job).unwrap();
        for id in &ids {
            let path = NextRegistry::production()
                .plan_operation(&plan, id)
                .unwrap();
            let moves = path
                .spans
                .iter()
                .filter_map(|s| match s {
                    Span::ConstantAxis { moves, .. } => Some(moves),
                    _ => None,
                })
                .flatten()
                .collect::<Vec<_>>();
            let rows = moves
                .iter()
                .enumerate()
                .filter_map(|(i, m)| (m.kind == MoveKind::Cut).then_some(i))
                .collect::<Vec<_>>();
            assert!(rows.len() > 1);
            for pair in rows.windows(2) {
                let z = moves[pair[0]].curve.end().z;
                let link = &moves[pair[0] + 1..pair[1]];
                if mode == Some("full") {
                    assert!(
                        link.iter().any(|m| (m.curve.end().z - z).abs() > 2.),
                        "{id}: {link:?}"
                    );
                } else {
                    assert_eq!(link.len(), 1, "{id} {mode:?}: {link:?}");
                    assert_eq!(link[0].kind, MoveKind::Link);
                    assert!((link[0].curve.end().z - z).abs() < 1e-6);
                }
            }
        }
    }
}

/// A contour breaking 0.1 mm through onto a plate seated under the stock
/// loses its loop at the floor to the plate: the deepest complete loop it
/// keeps stands above the floor, and a note gives both depths. With a real
/// gap under the stock the loop at the floor stays and nothing is noted.
#[test]
fn profile_depth_names_the_deepest_loop_kept_over_a_seated_plate() {
    let part = analyse_step(DRILLED_PLATE).unwrap();
    let mut planner = Planner::default();
    let job = Job {
        workholding: Some(Workholding::Plate),
        stock: Stock::grown([2., 2., 0.], [2., 2., 1.]),
        ..Job::default()
    };
    let job = planner.with_suggested_setups(&part, job).unwrap();
    let mut job = planner
        .outline(&part, job, &NextRegistry::default())
        .unwrap()
        .job;
    job.setups[0].fixture_clearance = Some(0.);
    let mut id = None;
    for op in &mut job.operations {
        op.enabled = op.kind.as_str() == "outside_profile" && op.name == "Mill outside profile";
        if op.enabled {
            id = Some(op.id.clone());
            // Keep shallower cuts above the seated plate even if it takes the bottom loop.
            op.overrides.insert("roughing_passes".into(), json!(true));
            op.overrides.insert("multiple_depths".into(), json!(true));
            op.overrides.insert("breakthrough_mm".into(), json!(0.1));
        }
    }
    let id = id.expect("the coupon has a contour");
    let [ox, oy, oz] = chipwise_cam::plan::setup_coordinates(part.bbox, &job.stock, &job.setups[0])
        .unwrap()
        .origin_model;
    // The stock's bottom is the part's.
    let bottom = part.bbox.min[2] - oz;
    let [min, max] = [part.bbox.min, part.bbox.max];
    let plate = json!({
        "id":"plate", "kind":"box",
        "center":[(min[0] + max[0]) / 2. - ox, (min[1] + max[1]) / 2. - oy],
        "size":[max[0] - min[0] + 40., max[1] - min[1] + 40.],
        "zMin":bottom - 20., "zMax":bottom - 3.,
    });
    for seated in [true, false] {
        let mut job = job.clone();
        let mut plate = plate.clone();
        if seated {
            plate["seat"] = json!("stockBottom");
        }
        job.fixtures = serde_json::from_value(json!({ "items": [plate] })).unwrap();
        let planned = planner.plan_preview(&part, job).unwrap();
        let op = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == id)
            .unwrap();
        let depth = &op.readouts["contourDepth"];
        let floor = depth["floorZ"]
            .as_f64()
            .unwrap_or_else(|| panic!("{:?}", planned.operation_outcomes));
        assert!((floor - (bottom - 0.1)).abs() < 1e-9, "{depth}");
        let deepest = depth["deepestLoopZ"].as_f64().expect("a complete loop");
        let notes = op.readouts["operationNotes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|note| note.as_str())
            .filter(|note| note.contains("complete level loop"))
            .collect::<Vec<_>>();
        if seated {
            // No loop goes below the plate's top at the stock's bottom.
            assert!(
                deepest > floor + 1e-3 && deepest >= bottom - 1e-6,
                "{depth}"
            );
            assert!(
                notes.iter().any(|note| {
                    note.contains(&format!("Z {deepest:.3}"))
                        && note.contains(&format!("Z {floor:.3}"))
                }),
                "{}",
                op.readouts
            );
        } else {
            assert!((deepest - floor).abs() < 1e-6, "{depth}");
            assert!(notes.is_empty(), "{notes:?}");
        }
    }
}
