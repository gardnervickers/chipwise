use chipwise_cam::{
    Job, Part, Planned, Planner, Stock, Workholding, analyse_step, effective_tool_library,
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
use chipwise_contact::{
    ClearanceScene, LinearMove, ObstacleKind, SweepOptions, SweepStatus, ToolPose, swept_clearance,
};
use chipwise_gate::chain::{FixtureMesh, PlanInput, plan_and_link};
use chipwise_geom::{Aabb3, Point2, Point3, Region2, Rigid, Unit3, tolerance::ToleranceBudget};
use chipwise_kinematics::{Setup, profiles};
use chipwise_sim::stock::StockShape;
use chipwise_stockview::{AnalyticStock, StockBlank};
use chipwise_toolpath::{MoveKind, OpId, ToolId};
use serde_json::json;

const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");

fn bracket_operation(kind: &str) -> (Part, Planner, Job, String) {
    let part = analyse_step(BRACKET).unwrap();
    let mut planner = Planner::default();
    let job = Job {
        workholding: Some(Workholding::Plate),
        stock: Stock::Offsets {
            min: [22., 22., 0.],
            max: [22., 22., 1.],
        },
        ..Job::default()
    };
    let mut job = planner
        .plan_preview_with_registry(&part, job, &NextRegistry::default())
        .unwrap()
        .job;
    let mut id = None;
    for operation in &mut job.operations {
        operation.enabled = operation.kind == kind;
        if operation.enabled {
            id = Some(operation.id.clone());
            if kind == "outside_profile" {
                operation
                    .overrides
                    .insert("floor_z_mm".into(), json!(-25.5));
            }
        }
    }
    (
        part,
        planner,
        job,
        id.expect("the bracket has this operation"),
    )
}

fn bracket_case(part: &Part, planned: &Planned, id: &str) -> Case {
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

fn check_bracket_fixture(part: &Part, planned: &Planned, id: &str, fixture: &str) {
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
    let case = bracket_case(part, planned, id);
    assert!(case.operations[0].path.cutting_length() > 0.0);
    check_posted(&case, 0.5, 0.0);
}

#[test]
fn bracket_facing_and_outside_profile_trim_the_corner_keepout() {
    for kind in ["facing", "outside_profile"] {
        let (part, mut planner, mut job, id) = bracket_operation(kind);
        job.fixtures = serde_json::from_value(json!({"items":[{
            "kind":"keepout", "id":"K1", "corner":"-X-Y", "size":[18.,16.], "depth":"all"
        }]}))
        .unwrap();
        let planned = planner.plan_preview(&part, job).unwrap();
        check_bracket_fixture(&part, &planned, &id, "K1");
    }
}

#[test]
fn facing_trims_a_clamp_touching_the_part() {
    let (part, mut planner, mut job, id) = bracket_operation("facing");
    assert_eq!(job.setups[0].side, "top");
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
    check_bracket_fixture(&part, &planned, &id, "C1");
}

#[test]
fn a_fixture_covering_the_operation_refuses_with_its_id() {
    let (part, mut planner, mut job, id) = bracket_operation("facing");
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
    let planned = plan_and_link(
        &op,
        PlanInput {
            part: &case.part,
            fixtures: &[FixtureMesh {
                name: &case.fixtures[0].name,
                mesh: &case.fixtures[0].mesh,
                clearance_mm: clearance,
            }],
            assembly: &case.tools[0].assembly().unwrap(),
            machine: &profiles::named("xyz").unwrap(),
            setup: &Setup::default(),
            tolerance: ToleranceBudget::finishing()
                .scaled_to(case.tolerance_mm)
                .unwrap(),
            stock: &stock,
            link_options: LinkOptions {
                entry: vec![EntryStyle::RampZigzag {
                    ramp_angle: 20.0_f64.to_radians(),
                }],
                ..LinkOptions::default()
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
