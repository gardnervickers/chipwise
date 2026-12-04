//! The shaft sample's wrapped pocket through the workbench API on a 4th-axis
//! machine whose controller has no TCP.

use std::collections::BTreeMap;

use chipwise_cam::engine::environment::{assembly_for_machine, part_mesh, setup_mount};
use chipwise_camcheck::{
    Case, Operation as OracleOperation, ToolDefinition, gate::standard_gates, posted::PostedCase,
};
use chipwise_sim::stock::StockShape;
use chipwise_toolpath::{MoveKind, Span};

use super::*;
use crate::{output, presentation::DiagnosticLabels, program::LoweredSetup};
use chipwise_cam::spec::targets::{ROTARY_FINISH, WRAPPED_POCKET};

const SPACING_MM: f64 = 0.3;

#[tokio::test]
#[ignore = "STEP sample and whole-stock posted replay"]
async fn shaft_wrapped_pocket_posts_with_pivot_math() {
    // The pocket floor is the 10 mm radius cylinder of the 24 mm bar.
    shaft_wrapped(None, WRAPPED_POCKET, 10.0, "em3", "wrapped/shaft").await;
}

/// The groove around the shaft: rows and walls turn full circles.
#[tokio::test]
#[ignore = "STEP sample and whole-stock posted replay"]
async fn shaft_groove_runs_all_the_way_around() {
    // The groove floor is the 10.5 mm radius cylinder.
    shaft_wrapped(
        Some(SHAFT_GROOVE),
        WRAPPED_POCKET,
        10.5,
        "em3",
        "wrapped/shaft-groove",
    )
    .await;
}

/// Rotary finishing of the bar's outside: rings around the bar, the ball
/// dropped radially onto whatever surface lies under it.
#[tokio::test]
#[ignore = "STEP sample and whole-stock posted replay"]
async fn shaft_rotary_finish_rings_the_bar() {
    // The bar's outside between its left end and the groove: already at
    // size, so the rings are planned, posted and replayed without stock
    // ahead of them.
    shaft_wrapped(
        Some(SHAFT_GROOVE),
        ROTARY_FINISH,
        12.0,
        "bm3",
        "rotary/shaft-finish",
    )
    .await;
}

/// The shaft sample with a groove all the way around it.
const SHAFT_GROOVE: &[u8] = include_bytes!("../../../../../cam/samples/shaft-groove.step");

/// Plan one operation of `kind` on the cylinder face of `floor_radius`
/// with `tool`, then verify, post with pivot math and replay the post. The
/// part is the shaft sample, or `step` opened with the sample's settings.
async fn shaft_wrapped(
    step: Option<&[u8]>,
    kind: &str,
    floor_radius: f64,
    tool: &str,
    case_id: &str,
) {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let job = match step {
        None => {
            let created = call(
                &app,
                "POST",
                "/api/jobs",
                json!({"sample":"shaft"}),
                StatusCode::ACCEPTED,
            )
            .await;
            format!("/api/jobs/{}", created["jobId"].as_str().unwrap())
        }
        Some(step) => {
            let (job, _) = upload(&app, "shaft-groove.step", step, None).await;
            call(
                &app,
                "PATCH",
                &format!("{job}/settings"),
                json!({"stock":{"mode":"cylinder","axis":"x","diameter":24.,"ends":1.},
                    "origin":{"custom":[0.,0.,0.]},"machine":{"profileId":"pm728vt"},
                    "workholding":"none"}),
                StatusCode::OK,
            )
            .await;
            job
        }
    };
    wait_for_plan(&app, &job).await;
    let file = format!("{job}/file");
    let part = server
        .find(job.rsplit('/').next().unwrap())
        .unwrap()
        .lock()
        .unwrap()
        .part
        .clone()
        .unwrap();
    let floor_face = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|face| {
            face["kind"] == "cylinder"
                && face["radius"]
                    .as_f64()
                    .is_some_and(|r| (r - floor_radius).abs() < 1e-6)
        })
        .and_then(|face| face["id"].as_u64())
        .unwrap();
    let mut draft = call(&app, "GET", &file, Value::Null, StatusCode::OK).await;
    // The sample opens on round bar stock, on the bar's axis, on the PM728.
    assert_eq!(draft["settings"]["stock"]["mode"], "cylinder");
    assert_eq!(draft["settings"]["machine"]["profileId"], "pm728vt");
    let setup = draft["engine"]["setups"][0]["id"].clone();
    for op in draft["engine"]["operations"].as_array_mut().unwrap() {
        op["enabled"] = json!(false);
    }
    call(&app, "PUT", &file, draft, StatusCode::OK).await;
    // Added the way the workbench adds it: the kind, then a click on the
    // pocket's floor face. The bar stock supplies the reference radius.
    let added = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({"kind":kind,"setup":setup,"targets":{"faces":[format!("face-{floor_face}")]}}),
        StatusCode::OK,
    )
    .await;
    let pocket = added["op"]["id"].as_str().unwrap().to_owned();
    let edit = call(
        &app,
        "PATCH",
        &format!("{job}/ops/{pocket}"),
        json!({"toolId":tool}),
        StatusCode::OK,
    )
    .await;
    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    let planned = session.lock().unwrap().require_plan().unwrap();
    let op = edit["job"]["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == pocket.as_str())
        .unwrap();
    assert_eq!(op["status"], "generated", "{op}");
    let path = &planned.programs[0].toolpaths[0];
    assert!(path.spans.iter().any(|span| matches!(
        span,
        Span::Simultaneous { samples, .. } if samples.iter().any(|s| s.kind == MoveKind::Cut)
    )));

    // Verify replays the plan into the round stock before posting is allowed.
    call(
        &app,
        "POST",
        &format!("{job}/verify"),
        json!({}),
        StatusCode::ACCEPTED,
    )
    .await;
    let verification = timeout(Duration::from_secs(120), async {
        loop {
            let value = call(
                &app,
                "GET",
                &format!("{job}/verify"),
                Value::Null,
                StatusCode::OK,
            )
            .await;
            if value["current"] == true {
                break value;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    eprintln!("{verification}");
    assert!(
        verification["problems"]
            .as_array()
            .unwrap()
            .iter()
            .all(|issue| issue["severity"] != "error"),
        "{verification}"
    );
    let posted = call(
        &app,
        "POST",
        &format!("{job}/post"),
        json!({"programNumber":4040,"split":"single"}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
    let text = request(
        &app,
        "GET",
        posted["files"][0]["url"].as_str().unwrap(),
        "",
        Body::empty(),
        StatusCode::OK,
    )
    .await;
    let text = String::from_utf8(text.to_vec()).unwrap();
    // The PM728 runs plain XYZA: pivot math, inverse time and no TCP switch.
    assert!(text.contains("G93") && text.lines().any(|line| line.contains(" A")));
    assert!(!text.contains("M428") && !text.contains("G43.4"));

    // Replay the posted text through independent kinematics into round stock.
    let part = session.lock().unwrap().part.clone().unwrap();
    let program = &planned.programs[0];
    let lowered = LoweredSetup::build(&part, &planned, program, None).unwrap();
    let checked = output::post_setup(
        &part,
        &planned,
        program,
        output::lookup("linuxcnc").unwrap().as_ref(),
        &Default::default(),
        4040,
        &DiagnosticLabels::new(None, Some(&planned)),
        &[],
    )
    .unwrap();
    assert_eq!(checked.text, text);
    let bar = planned.job.stock.bar(part.bbox).unwrap().unwrap();
    let mut case = Case::from_mesh(
        case_id,
        "Shaft wrapped pocket",
        part_mesh(&part).unwrap(),
        StockShape::Cylinder {
            start: bar.start,
            end: bar.end,
            radius: bar.radius,
        },
    );
    case.tolerance_mm = planned.job.finish_tolerance_mm;
    case.operations.push(OracleOperation {
        path: path.clone(),
        allowance_mm: 0.,
        target_faces: Vec::new(),
    });
    let mut levers = BTreeMap::new();
    for (id, definition) in &lowered.definitions {
        levers.insert(
            id.clone(),
            assembly_for_machine(&lowered.library, definition, &lowered.lowering.machine)
                .unwrap()
                .reach(),
        );
        case.tools.push(ToolDefinition {
            definition: definition.clone(),
            holder: lowered.library.holder_for(definition).cloned(),
            tool_number: lowered.assignments[id].number,
        });
    }
    let setup = setup_mount(&planned.plan["setups"][0]).unwrap();
    let evidence = PostedCase::from_program(
        lowered.lowering.machine,
        setup,
        lowered.lowering.lowered,
        checked,
        levers,
    )
    .unwrap();
    let replay = evidence.replay(&case, SPACING_MM).unwrap();
    let metrics = replay.measure(&case, SPACING_MM).unwrap();
    let gates = standard_gates(&case, &metrics);
    eprintln!(
        "{}",
        json!({"case":case_id,"removed_mm3":metrics.removed_volume_mm3,"gates":gates})
    );
    assert!(
        replay
            .fidelity_gates
            .iter()
            .chain(&gates)
            .all(|gate| gate.pass),
        "{:?} {gates:?}",
        replay.fidelity_gates
    );
    assert!(metrics.gouge_max_mm <= case.tolerance_mm);
    assert!(metrics.removed_volume_mm3 > 0.);
    // CHIPWISE_LAB_OUT=cam/web-next/.cache/lab-data writes the case for the Lab.
    if let Some(out) = std::env::var_os("CHIPWISE_LAB_OUT") {
        case.id = format!("{case_id}/em3");
        case.tags = vec!["rotary".into(), "wrapped".into()];
        chipwise_camcheck::lab::export(
            std::path::Path::new(&out),
            &[case],
            chipwise_camcheck::Tier::Fast,
            &chipwise_camcheck::lab::metrics_root(),
        )
        .unwrap();
    }
}

/// A floor finish after roughing on round bar stock resolves the finishing
/// stock check (#58).
#[tokio::test]
async fn shaft_flat_finish_after_roughing_on_bar_stock() {
    use chipwise_cam::spec::targets::{FLAT_FINISH, ROUGHING};
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let created = call(
        &app,
        "POST",
        "/api/jobs",
        json!({"sample":"shaft"}),
        StatusCode::ACCEPTED,
    )
    .await;
    let job = format!("/api/jobs/{}", created["jobId"].as_str().unwrap());
    let snapshot = wait_for_plan(&app, &job).await;
    let setup = snapshot["setups"][0]["id"].clone();
    let mut ids = Vec::new();
    for kind in [ROUGHING, FLAT_FINISH] {
        let added = call(
            &app,
            "POST",
            &format!("{job}/ops"),
            json!({"kind":kind,"setup":setup}),
            StatusCode::OK,
        )
        .await;
        let op = added["op"]["id"].as_str().unwrap().to_owned();
        // The 1.5 mm flat on the -Z side, turned up to face the tool.
        call(
            &app,
            "PATCH",
            &format!("{job}/ops/{op}"),
            json!({"orientation":{"kind":"tool_axis","axis":[0.,0.,-1.]},
                "targets":{"faces":["face-2"]}}),
            StatusCode::OK,
        )
        .await;
        ids.push(op);
    }
    let planned = wait_for_plan_with_deadline(&app, &job, Duration::from_secs(600)).await;
    let ops: Vec<_> = planned["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["ops"].as_array().unwrap())
        .collect();
    let roughing = ops.iter().find(|op| op["id"] == ids[0].as_str()).unwrap();
    assert_eq!(roughing["status"], "generated", "{roughing}");
    // The check resolves on the bar: it either passes or reports the real
    // stock height, as it does on a box blank.
    let finish = ops.iter().find(|op| op["id"] == ids[1].as_str()).unwrap();
    let reason = finish["reason"].as_str().unwrap_or_default();
    assert!(
        finish["status"] == "generated" || reason.contains("Incoming stock stands"),
        "{finish}"
    );
    assert!(!reason.contains("Could not verify"), "{finish}");
}
