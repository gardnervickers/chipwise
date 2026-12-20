//! The shaft sample's wrapped pocket through the workbench API on a 4th-axis
//! machine whose controller has no TCP.

use std::collections::BTreeMap;

use chipwise_cam::engine::environment::{assembly_for_machine, part_mesh, setup_mount};
use chipwise_camcheck::{
    Case, Operation as OracleOperation, ToolDefinition, gate::standard_gates, posted::PostedCase,
};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::Vec3;
use chipwise_toolpath::{MoveKind, Span, Toolpath};

use super::*;

async fn saved_rotary(app: &Router, name: &str) -> String {
    let (file, step): (&[u8], &[u8]) = match name {
        "shaft" => (
            include_bytes!("../../../../../cam/samples/shaft.job.json"),
            include_bytes!("../../../../../cam/samples/shaft.step"),
        ),
        "bearing-block" => (
            include_bytes!("../../../../../cam/samples/bearing-block.job.json"),
            include_bytes!("../../../../../cam/samples/bearing-block.step"),
        ),
        _ => unreachable!(),
    };
    let saved: Value = serde_json::from_slice(file).unwrap();
    submit_step(app, &format!("{name}.step"), step, Some(&saved)).await
}
use crate::{output, presentation::DiagnosticLabels, program::LoweredSetup};
use chipwise_cam::{
    rotary_plan::AxisSetting,
    spec::targets::{ROTARY_FINISH, ROTARY_ROUGH, WRAPPED_POCKET, WRAPPED_TRACE},
};

const SPACING_MM: f64 = 0.3;

#[tokio::test]
async fn a_distant_keep_out_allows_a_wrapped_cut_and_raises_its_radial_retract() {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let mut saved: Value =
        serde_json::from_slice(include_bytes!("../../../../../cam/samples/shaft.job.json"))
            .unwrap();
    saved["engine"]["operations"]
        .as_array_mut()
        .unwrap()
        .retain(|op| op["kind"] == WRAPPED_POCKET);
    let stop = json!({"items":[], "modelBoxes":[{"kind":"keepout", "label":"Stop",
        "min":[-23,10,10], "max":[-21,12,12]}]});
    saved["fixtures"] = stop.clone();
    saved["engine"]["fixtures"] = stop;
    let job = submit_step(
        &app,
        "shaft.step",
        include_bytes!("../../../../../cam/samples/shaft.step"),
        Some(&saved),
    )
    .await;
    let snapshot = wait_for_plan(&app, &job).await;
    let op = &snapshot["setups"][0]["ops"][0];
    assert_eq!(op["kind"], WRAPPED_POCKET);
    assert_eq!(op["status"], "generated", "{}", op["reason"]);
    assert!(
        snapshot["setups"][0]["fixtures"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["name"] == "Stop")
    );
    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    let planned = session.lock().unwrap().require_plan().unwrap();
    let path = &planned.programs[0].toolpaths[0];
    let tip = path.end_pose().unwrap().tip;
    // The stop's far corner is outside the original 12 mm bar.
    assert!(
        tip.y * tip.y + tip.z * tip.z > 12. * 12. + 12. * 12.,
        "{tip:?}"
    );
}

#[tokio::test]
#[ignore = "STEP sample and whole-stock posted replay"]
async fn shaft_wrapped_pocket_posts_with_pivot_math() {
    // The pocket floor is the 10 mm radius cylinder of the 24 mm bar.
    shaft_wrapped(None, WRAPPED_POCKET.as_str(), 10.0, None, "wrapped/shaft").await;
}

/// The groove around the shaft: rows and walls turn full circles.
#[tokio::test]
#[ignore = "STEP sample and whole-stock posted replay"]
async fn shaft_groove_runs_all_the_way_around() {
    // The groove floor is the 10.5 mm radius cylinder.
    shaft_wrapped(
        Some(SHAFT_GROOVE),
        WRAPPED_POCKET.as_str(),
        10.5,
        None,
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
        ROTARY_FINISH.as_str(),
        12.0,
        Some("bm3"),
        "rotary/shaft-finish",
    )
    .await;
}

/// A cam: an eccentric lobe between two journals on the bar's axis.
const LOBE: &[u8] = include_bytes!("../../../../../cam/samples/lobe.step");

/// The shaft sample with a groove all the way around it.
const SHAFT_GROOVE: &[u8] = include_bytes!("../../../../../cam/samples/shaft-groove.step");

/// Plan one operation of `kind` on the cylinder face of `floor_radius`
/// with `tool` or the one the job picks, then verify, post with pivot math and replay the post. The
/// part is the shaft sample, or `step` opened with the sample's settings.
async fn shaft_wrapped(
    step: Option<&[u8]>,
    kind: &str,
    floor_radius: f64,
    tool: Option<&str>,
    case_id: &str,
) {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let job = match step {
        None => saved_rotary(&app, "shaft").await,
        Some(step) => {
            let (job, _) = upload(&app, "shaft-groove.step", step, None).await;
            call(
                &app,
                "PATCH",
                &format!("{job}/settings"),
                json!({"stock":{"mode":"cylinder","axis":"x","diameter":24.,"ends":1.},
                    "machine":{"profileId":"pm728vt"},
                    "workholding":"none"}),
                StatusCode::OK,
            )
            .await;
            // The zero on the bar's axis at the model's origin.
            wait_for_plan(&app, &job).await;
            call(
                &app,
                "PATCH",
                &format!("{job}/setups/top"),
                json!({"origin":{"custom":[0., 0., 0.]}}),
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
    // The saved zero keeps that point on the rotary's centreline.
    let snapshot = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
    assert_eq!(
        snapshot["setups"][0]["origin"]["custom"],
        json!([0., 0., 0.]),
        "{}",
        snapshot["setups"][0]["origin"]
    );
    assert_eq!(draft["settings"]["stock"]["mode"], "cylinder");
    assert_eq!(draft["settings"]["machine"]["profileId"], "pm728vt");
    let setup = draft["engine"]["setups"][0]["id"].clone();
    for op in draft["engine"]["operations"].as_array_mut().unwrap() {
        disable_by_hand(op);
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
    // Without a tool the job picks one that fits the picked floor.
    let edit = match tool {
        Some(tool) => call(
            &app,
            "PATCH",
            &format!("{job}/ops/{pocket}"),
            json!({"toolId":tool}),
            StatusCode::OK,
        )
        .await["job"]
            .clone(),
        None => wait_for_plan(&app, &job).await,
    };
    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    let planned = session.lock().unwrap().require_plan().unwrap();
    let op = edit["setups"][0]["ops"]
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

    // Retarget the same operation by selecting its STEP edges manually. The
    // resolved cylindrical floor, cutter choice and every cutting movement
    // must agree with the single face pick, on a sector and on a full band.
    if kind == WRAPPED_POCKET.as_str() {
        let chains = part.face_chains(floor_face as usize).unwrap();
        call(
            &app,
            "PATCH",
            &format!("{job}/ops/{pocket}"),
            json!({"targets":{"chains":chains}}),
            StatusCode::OK,
        )
        .await;
        let snapshot = wait_for_plan(&app, &job).await;
        let op = snapshot["setups"][0]["ops"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["id"] == pocket)
            .unwrap();
        assert_eq!(op["status"], "generated", "{op}");
        let updated = session.lock().unwrap().require_plan().unwrap();
        let by_edges = &updated.programs[0]
            .toolpaths
            .iter()
            .find(|path| path.op.0 == pocket)
            .unwrap();
        assert!(
            by_edges.spans == path.spans,
            "manual edges changed the toolpath"
        );
    }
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
    // CHIPWISE_LAB_OUT=cam/lab/.cache/lab-data writes the case for the Lab.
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

/// A setup on a machine whose table rotary carries the part says which
/// line turns on it: taken from the bar, set from a pick or a line, and
/// the work zero's Y and Z sit on it. On the bar coupon, whose face-0 is a
/// side of the bar.
#[tokio::test]
async fn the_bar_coupons_stock_axis_can_be_replaced_and_seats_the_zero() {
    let (app, job) = bar_coupon_job();
    stock_axis_can_be_replaced_and_seats_the_zero(&app, &job).await;
}

/// The setup's rotary axis is taken from the bar, set from a picked face
/// (face-0, a side of the bar) or a line, and the zero's Y and Z follow the
/// line. A line across the rotary is refused with the reason, null returns
/// to the stock axis, and a setting that is neither a pick nor a line is
/// refused.
async fn stock_axis_can_be_replaced_and_seats_the_zero(app: &axum::Router, job: &str) {
    let snapshot = wait_for_plan(app, job).await;
    let axis = &snapshot["setups"][0]["rotaryAxis"];
    assert_eq!(axis["source"], "stock", "{axis}");
    assert_eq!(axis["direction"], json!([1., 0., 0.]), "{axis}");
    assert_eq!(axis["zeroOnAxis"], true, "{axis}");
    let set = |axis: Value| json!({"commands":[{"action":"setupSettings","target":"top","body":{"rotaryAxis":axis}}]});
    // A picked face gives its own axis, and the echo names the pick.
    let edited = call(
        &app,
        "POST",
        &format!("{job}/commands"),
        set(serde_json::to_value(AxisSetting {
            face: Some(json!("face-0")),
            ..AxisSetting::default()
        })
        .unwrap()),
        StatusCode::OK,
    )
    .await;
    let axis = &edited["job"]["setups"][0]["rotaryAxis"];
    assert_eq!(axis["source"], "set", "{axis}");
    assert!(
        axis.as_object()
            .unwrap()
            .values()
            .any(|value| value == "face-0"),
        "{axis}"
    );
    // A line beside the bar moves the zero's Y and Z onto it.
    call(
        &app,
        "POST",
        &format!("{job}/commands"),
        set(json!({"point":[0., 5., 3.],"direction":[1., 0., 0.]})),
        StatusCode::OK,
    )
    .await;
    let snapshot = wait_for_plan(&app, &job).await;
    let origin = &snapshot["setups"][0]["frame"]["originModel"];
    assert!(
        (origin[1].as_f64().unwrap() - 5.).abs() < 1e-9
            && (origin[2].as_f64().unwrap() - 3.).abs() < 1e-9,
        "{origin}"
    );
    // A line across the rotary is refused, with the reason.
    call(
        &app,
        "POST",
        &format!("{job}/commands"),
        set(json!({"point":[0., 0., 0.],"direction":[0., 1., 0.]})),
        StatusCode::OK,
    )
    .await;
    // That plan fails, so wait for planning to stop rather than for a plan.
    let snapshot = timeout(Duration::from_secs(60), async {
        loop {
            let snapshot = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
            if snapshot["planning"] == false {
                return snapshot;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        snapshot["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|blocker| blocker["text"]
                .as_str()
                .is_some_and(|text| text.contains("does not run along the machine's A axis"))),
        "{}",
        snapshot["readiness"]
    );
    // Null returns to the suggestion.
    let edited = call(
        &app,
        "POST",
        &format!("{job}/commands"),
        set(Value::Null),
        StatusCode::OK,
    )
    .await;
    assert_eq!(edited["job"]["setups"][0]["rotaryAxis"]["source"], "stock");
    // A shape that is neither a pick nor a line is refused.
    call(
        &app,
        "POST",
        &format!("{job}/commands"),
        set(serde_json::to_value(AxisSetting {
            face: Some(json!("face-0")),
            edge: Some(json!("edge-0")),
            ..AxisSetting::default()
        })
        .unwrap()),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
}

/// Bar stock on a rotary opens with a plan that turns the bar: a wrapped
/// pocket for each coaxial floor, the groove included, no three-axis
/// surface pass over the bar, and nothing refused.
#[tokio::test]
#[ignore = "STEP sample default plan"]
async fn rotary_bar_default_plan_wraps_its_floors() {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let (job, _) = upload(&app, "shaft-groove.step", SHAFT_GROOVE, None).await;
    call(
        &app,
        "PATCH",
        &format!("{job}/settings"),
        json!({"stock":{"mode":"cylinder","axis":"x","diameter":24.,"ends":1.},
            "machine":{"profileId":"pm728vt"},
            "workholding":"none"}),
        StatusCode::OK,
    )
    .await;
    // The zero on the bar's axis at the model's origin.
    wait_for_plan(&app, &job).await;
    call(
        &app,
        "PATCH",
        &format!("{job}/setups/top"),
        json!({"origin":{"custom":[0., 0., 0.]}}),
        StatusCode::OK,
    )
    .await;
    let snapshot = wait_for_plan(&app, &job).await;
    let setups = snapshot["setups"].as_array().unwrap();
    let first = setups[0]["ops"].as_array().unwrap();
    let wrapped: Vec<_> = first
        .iter()
        .filter(|op| op["kind"] == WRAPPED_POCKET)
        .collect();
    assert_eq!(wrapped.len(), 2, "{first:?}");
    // The upload kept the setups and operations its first, three-axis plan
    // found. The surface pass is switched off and nothing enabled refuses.
    for op in setups
        .iter()
        .flat_map(|setup| setup["ops"].as_array().unwrap())
        .filter(|op| op["enabled"] == true)
    {
        assert!(
            op["status"] == "generated",
            "{} {} {}",
            op["name"],
            op["status"],
            op["reason"]
        );
    }
}

/// A 12 mm bar 24 long along X with a flat 1.5 deep along its -Z side.
const BAR_FLAT: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/bar-flat.step");
/// The same bar with its flat only from x 8 to x 18, between two end walls:
/// the shaft sample's flat.
const BAR_FLAT_WALLED: &[u8] =
    include_bytes!("../../../../../cam/fixtures/coupons/bar-flat-walled.step");

/// The bar coupon held as the shaft sample is held: round stock along X with
/// 1 mm past each end, the 4th-axis mill, no vise and one setup zeroed on the
/// bar's axis. The setup starts with no suggested toolpaths.
fn bar_coupon_job() -> (axum::Router, String) {
    bar_job("bar-flat.step", BAR_FLAT)
}

/// [bar_coupon_job] on another bar's STEP.
fn bar_job(name: &str, step: &[u8]) -> (axum::Router, String) {
    let (_, app, job) = bar_server(name, step);
    (app, job)
}

/// [bar_job] with its server, to read the plan.
fn bar_server(name: &str, step: &[u8]) -> (std::sync::Arc<App>, axum::Router, String) {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let session = server
        .create_with(name, step.to_vec(), |draft| {
            let settings = &mut draft.settings;
            settings["stock"] = json!({"mode":"cylinder","axis":"x","diameter":12.,"ends":1.});
            settings["machine"]["profileId"] = json!("pm728vt");
            settings["workholding"] = json!("none");
            let top = draft.add_setup("top", None)?;
            draft
                .setup_settings
                .insert(top, json!({"origin":{"custom":[0., 0., 0.]}}));
            Ok(())
        })
        .unwrap();
    (server, app, format!("/api/jobs/{}", session.id))
}

/// A floor finish after roughing on round bar stock resolves the finishing
/// stock check (#58): on the walled bar coupon, whose flat between end walls
/// is the shaft sample's, held as the shaft is held.
#[tokio::test]
async fn bar_flat_finish_after_roughing_on_bar_stock() {
    use chipwise_cam::spec::targets::{FLAT_FINISH, ROUGHING};
    // The flat: the one plane face whose normal points down.
    let part = chipwise_cam::analyse_step(BAR_FLAT_WALLED).unwrap();
    let down = |face: &&Value| {
        face["kind"] == "plane" && face["direction"].as_array().unwrap()[2].as_f64() == Some(-1.0)
    };
    let faces = part.analysis["faces"].as_array().unwrap();
    let [flat] = faces.iter().filter(down).collect::<Vec<_>>()[..] else {
        panic!("one downward flat: {faces:?}");
    };
    let flat = format!("face-{}", flat["id"]);
    let (app, job) = bar_job("bar-flat-walled.step", BAR_FLAT_WALLED);
    let snapshot = wait_for_plan(&app, &job).await;
    let setup = snapshot["setups"][0]["id"].clone();
    let mut ids = Vec::new();
    for kind in [ROUGHING, FLAT_FINISH] {
        let added = call(
            &app,
            "POST",
            &format!("{job}/ops"),
            json!({"kind":kind,"setup":setup,"toolId":"em4"}),
            StatusCode::OK,
        )
        .await;
        let op = added["op"]["id"].as_str().unwrap().to_owned();
        // The flat on the -Z side, turned up to face the tool.
        call(
            &app,
            "PATCH",
            &format!("{job}/ops/{op}"),
            json!({"orientation":{"kind":"tool_axis","axis":[0.,0.,-1.]},
                "targets":{"faces":[flat]}}),
            StatusCode::OK,
        )
        .await;
        ids.push(op);
    }
    let planned = wait_for_plan(&app, &job).await;
    let ops: Vec<_> = planned["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["ops"].as_array().unwrap())
        .collect();
    // The roughing turns the bar half a turn to cut the flat.
    let roughing = ops.iter().find(|op| op["id"] == ids[0].as_str()).unwrap();
    assert_eq!(roughing["status"], "generated", "{roughing}");
    assert_eq!(
        roughing["readouts"]["rotaryIndex"]["A"], 180.0,
        "{roughing}"
    );
    // The check resolves on the bar: it either passes or reports the real
    // stock height, as it does on a box blank. Without the fix for #58 it
    // could not verify the stock at all.
    let finish = ops.iter().find(|op| op["id"] == ids[1].as_str()).unwrap();
    let reason = finish["reason"].as_str().unwrap_or_default();
    assert!(
        finish["status"] == "generated" || reason.contains("Incoming stock stands"),
        "{finish}"
    );
    assert!(!reason.contains("Could not verify"), "{finish}");
}

/// The shaft sample opens with a plan that turns the bar in its one setup:
/// the pocket wrapped, the flat roughed at A180 and the cross hole drilled
/// at A90, all generated.
#[tokio::test]
#[ignore = "STEP sample default plan"]
async fn shaft_default_plan_turns_the_bar() {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let job = saved_rotary(&app, "shaft").await;
    let snapshot = wait_for_plan(&app, &job).await;
    assert_eq!(snapshot["setups"].as_array().unwrap().len(), 1);
    let ops = snapshot["setups"][0]["ops"].as_array().unwrap();
    for op in ops {
        assert_eq!(op["status"], "generated", "{} {}", op["name"], op["reason"]);
    }
    let index = |op: &Value| op["readouts"]["rotaryIndex"]["A"].as_f64();
    assert!(ops.iter().any(|op| op["kind"] == WRAPPED_POCKET));
    assert!(
        ops.iter()
            .any(|op| index(op).is_some_and(|a| (a.abs() - 180.).abs() < 1e-6))
    );
    // The cross hole, along Y, is drilled with the bar turned a quarter turn.
    assert!(
        ops.iter()
            .any(|op| index(op).is_some_and(|a| (a.abs() - 90.).abs() < 1e-6))
    );
}

/// The cam lobe on round bar retains a rotary finish in its automatic plan.
#[tokio::test]
#[ignore = "STEP fixture default plan"]
async fn lobe_default_plan_omits_withdrawn_rotary_roughing() {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let (job, _) = upload(&app, "lobe.step", LOBE, None).await;
    call(
        &app,
        "PATCH",
        &format!("{job}/settings"),
        json!({"stock":{"mode":"cylinder","axis":"x","diameter":24.,"ends":1.},
            "machine":{"profileId":"pm728vt"},
            "workholding":"none"}),
        StatusCode::OK,
    )
    .await;
    // The zero on the bar's axis at the model's origin.
    wait_for_plan(&app, &job).await;
    call(
        &app,
        "PATCH",
        &format!("{job}/setups/top"),
        json!({"origin":{"custom":[0., 0., 0.]}}),
        StatusCode::OK,
    )
    .await;
    let snapshot = wait_for_plan(&app, &job).await;
    let setups = snapshot["setups"].as_array().unwrap();
    assert_eq!(
        setups.len(),
        1,
        "{:?}",
        setups
            .iter()
            .map(|setup| (
                &setup["id"],
                &setup["name"],
                setup["ops"].as_array().map(Vec::len)
            ))
            .collect::<Vec<_>>()
    );
    let ops = snapshot["setups"][0]["ops"].as_array().unwrap();
    let kinds: Vec<_> = ops.iter().map(|op| op["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains(&ROTARY_FINISH.as_str()), "{kinds:?}");
    assert!(!kinds.contains(&ROTARY_ROUGH.as_str()), "{kinds:?}");
}

/// A line drawn on the bar's cylinder is engraved wrapped around it: the
/// tool stays radial and A turns a full circle. Like any trace it follows
/// a cut in the model, here the groove, and never gouges the part.
#[tokio::test]
#[ignore = "STEP fixture engraving"]
async fn groove_line_is_engraved_around_the_bar() {
    const ENGRAVE: &str = "5e1f8a2c-6b3d-4c7e-9f01-2a3b4c5d6e7f";
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let (job, _) = upload(&app, "shaft-groove.step", SHAFT_GROOVE, None).await;
    call(
        &app,
        "PATCH",
        &format!("{job}/settings"),
        json!({"stock":{"mode":"cylinder","axis":"x","diameter":24.,"ends":1.},
            "machine":{"profileId":"pm728vt"},
            "workholding":"none"}),
        StatusCode::OK,
    )
    .await;
    // The zero on the bar's axis at the model's origin.
    wait_for_plan(&app, &job).await;
    call(
        &app,
        "PATCH",
        &format!("{job}/setups/top"),
        json!({"origin":{"custom":[0., 0., 0.]}}),
        StatusCode::OK,
    )
    .await;
    wait_for_plan(&app, &job).await;
    let file = format!("{job}/file");
    let mut draft = call(&app, "GET", &file, Value::Null, StatusCode::OK).await;
    // One turn at the 12 mm reference radius, in the middle of the groove,
    // 1.4 mm down: inside the groove the wrapped pocket clears.
    let turn = std::f64::consts::TAU * 12.;
    draft["engine"]["operations"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id":ENGRAVE,"name":"Engrave","setup":"top","kind":WRAPPED_TRACE,
            "geometry":{"points":[[5.5, -0.5 * turn],[5.5, 0.5 * turn]],"depth_mm":1.4},
            "overrides":{"tool":"em2"}
        }));
    call(&app, "PUT", &file, draft, StatusCode::OK).await;
    let snapshot = timeout(Duration::from_secs(60), async {
        loop {
            let snapshot = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
            if snapshot["planning"] == false {
                return snapshot;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    for blocker in snapshot["readiness"]["blockers"].as_array().unwrap() {
        assert_ne!(blocker["kind"], "plan", "{blocker}");
    }
    let engraving = snapshot["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == ENGRAVE)
        .unwrap();
    assert_eq!(engraving["status"], "generated", "{engraving}");
    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    let planned = session.lock().unwrap().require_plan().unwrap();
    let path = planned.programs[0]
        .toolpaths
        .iter()
        .find(|path| path.op.0 == ENGRAVE)
        .unwrap();
    let cuts: Vec<_> = path
        .spans
        .iter()
        .filter_map(|span| match span {
            Span::Simultaneous { samples, .. } => Some(samples),
            _ => None,
        })
        .flatten()
        .filter(|sample| sample.kind == MoveKind::Cut)
        .collect();
    assert!(!cuts.is_empty());
    // Octants around the axis, by the signs and sizes of Y and Z.
    let mut seen = [false; 8];
    for sample in &cuts {
        let radial = Vec3::new(0., sample.tip.y, sample.tip.z);
        assert!(sample.axis.get().x.abs() < 1e-9);
        assert!((sample.tip.x - 5.5).abs() < 1e-6, "{}", sample.tip);
        let (y, z) = (sample.tip.y, sample.tip.z);
        let octant =
            usize::from(y < 0.) * 4 + usize::from(z < 0.) * 2 + usize::from(z.abs() > y.abs());
        seen[octant] = true;
        // Every level down to 1.4 mm into the 12 mm bar.
        assert!(radial.length() >= 12. - 1.4 - 1e-6, "{radial}");
    }
    assert!(seen.iter().all(|&hit| hit), "{seen:?}");
}

/// A picked edge on the bar's own surface has nothing modelled to follow:
/// the engraving asks for a depth rather than cutting into the part.
#[tokio::test]
#[ignore = "STEP sample engraving"]
async fn surface_edge_engraving_asks_for_a_depth() {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let job = saved_rotary(&app, "shaft").await;
    wait_for_plan(&app, &job).await;
    // edge-0 is the bar's end circle, on its 12 mm surface.
    let added = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({"kind":WRAPPED_TRACE,"setup":"top","targets":{"edges":["edge-0"]}}),
        StatusCode::OK,
    )
    .await;
    let op = added["op"]["id"].as_str().unwrap().to_owned();
    let snapshot = timeout(Duration::from_secs(60), async {
        loop {
            let snapshot = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
            if snapshot["planning"] == false {
                return snapshot;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let engraving = snapshot["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["id"] == op.as_str())
        .unwrap();
    assert!(
        engraving["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("give a depth")),
        "{engraving}"
    );
}

/// On the rotary, a cut that turns the bar measures its heights as radii
/// from the rotary axis, and a clearance set on it is a cylinder its links
/// stay outside. An indexed cut keeps planes along its own tool axis and
/// shows the safe cylinder the bar turns inside to reach its index.
#[tokio::test]
#[ignore = "STEP sample default plan"]
async fn shaft_heights_are_radii_about_the_rotary() {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let job = saved_rotary(&app, "shaft").await;
    let snapshot = wait_for_plan(&app, &job).await;
    let ops = snapshot["setups"][0]["ops"].as_array().unwrap().clone();
    let wrapped = ops.iter().find(|op| op["kind"] == WRAPPED_POCKET).unwrap();
    let heights = &wrapped["readouts"]["heights"];
    assert_eq!(heights["chart"]["surface"], "cylinder", "{heights}");
    assert_eq!(heights["chart"]["axis"], json!([1.0, 0.0, 0.0]));
    assert_eq!(heights["levels"]["stockTop"], 12.0, "the bar's radius");
    // The pocket's floor is the R10 cylinder; its cuts sit between it and the bar.
    let radius = |key: &str| heights["used"][key]["z"].as_f64().unwrap();
    assert!((radius("bottom") - 10.0).abs() < 0.05, "{heights}");
    assert!(
        radius("top") <= 12.0 && radius("clearance") > 12.0,
        "{heights}"
    );
    let indexed = ops
        .iter()
        .find(|op| {
            op["readouts"]["rotaryIndex"]["A"]
                .as_f64()
                .is_some_and(|a| a.abs() > 1.0)
        })
        .unwrap();
    let heights = &indexed["readouts"]["heights"];
    assert!(heights["chart"]["rotation"].is_array(), "{heights}");
    let between = &heights["used"]["between"];
    assert_eq!(between["surface"], "cylinder", "{heights}");
    assert!(between["radius"].as_f64().unwrap() > 12.0);

    // A clearance radius set on the pocket bounds its links from outside.
    let id = wrapped["id"].as_str().unwrap();
    let edit = call(
        &app,
        "PATCH",
        &format!("{job}/ops/{id}"),
        json!({"params":{"heights":{"clearance":{"from":"stockTop","offset":20}}}}),
        StatusCode::OK,
    )
    .await;
    let edit = if edit["job"]["planning"] == true {
        wait_for_plan(&app, &job).await
    } else {
        edit["job"].clone()
    };
    let wrapped = edit["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == id)
        .unwrap();
    assert_eq!(wrapped["status"], "generated", "{wrapped}");
    let heights = &wrapped["readouts"]["heights"];
    assert_eq!(heights["clearance"]["z"], 32.0, "{heights}");
    // Its links now rise to that cylinder, where before they stayed below R 25.
    assert!(
        heights["used"]["clearance"]["z"].as_f64().unwrap() >= 32.0,
        "{heights}"
    );
}

/// Unwrap the tool tip's angle about X during a contiguous cut.
/// The destination sample labels the segment. A link, retract or pose
/// discontinuity breaks the run, even when the surrounding angles agree.
pub(super) fn winds_about_x(path: &Toolpath) -> bool {
    let mut previous = None;
    let (mut angle, mut low, mut high) = (0.0_f64, 0.0_f64, 0.0_f64);
    for span in &path.spans {
        let Span::Simultaneous { samples, .. } = span else {
            previous = None;
            continue;
        };
        for pair in samples.windows(2) {
            let [from, to] = [&pair[0], &pair[1]];
            if to.kind != MoveKind::Cut {
                previous = None;
                continue;
            }
            if previous != Some((from.tip, from.axis)) {
                (angle, low, high) = (0., 0., 0.);
            }
            let (a, b) = (from.tip, to.tip);
            angle += chipwise_trig::atan2(a.y * b.z - a.z * b.y, a.y * b.y + a.z * b.z);
            low = low.min(angle);
            high = high.max(angle);
            if high - low >= std::f64::consts::TAU - 1e-6 {
                return true;
            }
            previous = Some((to.tip, to.axis));
        }
    }
    false
}

fn cut_ball_centres(path: &Toolpath, radius: f64) -> Vec<Vec3> {
    let mut centres = Vec::new();
    for span in &path.spans {
        if let Span::Simultaneous { samples, .. } = span {
            for pair in samples
                .windows(2)
                .filter(|pair| pair[1].kind == MoveKind::Cut)
            {
                centres.extend(pair.iter().map(|pose| pose.tip + radius * pose.axis.get()));
            }
        }
    }
    centres
}

/// Surface probes from the sample's dimensions: flat faces, four R8
/// corners and both slot lips at Y ±8 mm. Exclude the bore mouths,
/// which are inside the 11 mm radius about the line at X 25, Z 6.
fn bearing_exterior_witnesses() -> Vec<Vec3> {
    let mut points = Vec::new();
    for x in [1., 5., 10., 15., 20., 25., 30., 35., 40., 45., 49.] {
        let flat_samples = [-10., -5., 0., 5., 10.];
        points.extend(flat_samples.map(|y| Vec3::new(x, y, -18.)));
        for side in [-1., 1.] {
            for y in [8., 9., 10.] {
                points.push(Vec3::new(x, side * y, 18.));
            }
            points.extend(flat_samples.map(|z| Vec3::new(x, side * 18., z)));
            for vertical in [-1., 1.] {
                for degrees in [22.5_f64, 45., 67.5] {
                    let (sin, cos) = chipwise_trig::sin_cos(degrees.to_radians());
                    points.push(Vec3::new(
                        x,
                        side * (10. + 8. * cos),
                        vertical * (10. + 8. * sin),
                    ));
                }
            }
        }
    }
    points.retain(|point| (point.x - 25.).powi(2) + (point.z - 6.).powi(2) > 11.0_f64.powi(2));
    points
}

fn ball_reaches(centres: &[Vec3], point: Vec3) -> bool {
    // A sampled pose brings the 3 mm ball within 0.10 mm of the probe.
    // This allows for sampling and cusp height at these points.
    centres
        .iter()
        .any(|centre| centre.distance_squared(point) <= 3.1_f64.powi(2))
}

fn missed_witness(centres: &[Vec3], witnesses: &[Vec3]) -> Option<Vec3> {
    witnesses
        .iter()
        .copied()
        .find(|point| !ball_reaches(centres, *point))
}

/// The bearing block sample, two bearing blocks across a slot with their
/// bores on one axis, opens on 46 mm bar along X on the PM728 with its
/// zero on the bar's axis and is cut from the round bar in one setup, as
/// its authored job writes it: roughed from above down to the axis, then
/// from each of its other three sides at its angle, and the bearing bores
/// cut halfway from each side. It verifies and posts. Each cut the bar turns to shows the safe cylinder
/// it turns inside.
#[tokio::test]
#[ignore = "release oracle: full bearing block, four indexed roughers, bores and rotary finish"]
async fn bearing_blocks_are_cut_from_round_bar() {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let job = saved_rotary(&app, "bearing-block").await;
    let snapshot = wait_for_plan_with_deadline(&app, &job, Duration::from_secs(600)).await;
    let draft = call(
        &app,
        "GET",
        &format!("{job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(draft["settings"]["stock"]["diameter"], 46.0);
    assert_eq!(draft["settings"]["machine"]["profileId"], "pm728vt");
    assert_eq!(snapshot["setups"].as_array().unwrap().len(), 1);
    assert_eq!(snapshot["readiness"]["blockers"], json!([]));
    let ops = snapshot["setups"][0]["ops"].as_array().unwrap();
    let quarter = |op: &Value| {
        op["readouts"]["rotaryIndex"]["A"]
            .as_f64()
            .map(|a| (a / 90.0).round().rem_euclid(4.0) as u8)
    };
    let roughed: std::collections::BTreeSet<_> = ops
        .iter()
        .filter(|op| op["kind"] == "adaptive" && op["status"] == "generated")
        .filter_map(quarter)
        .collect();
    let roughing: Vec<_> = ops
        .iter()
        .filter(|op| op["kind"] == "adaptive")
        .map(|op| (quarter(op), &op["status"], &op["reason"]))
        .collect();
    assert_eq!(roughed.len(), 4, "every side is roughed: {roughing:?}");
    let named = |part: &str, side: u8| {
        ops.iter()
            .filter(|op| op["status"] == "generated" && quarter(op) == Some(side))
            .filter(|op| op["name"].as_str().is_some_and(|name| name.contains(part)))
            .count()
    };
    assert_eq!(
        (named("Ø22", 1), named("Ø22", 3)),
        (1, 1),
        "the bores are cut from both sides"
    );
    let outside = ops
        .iter()
        .find(|op| op["kind"] == ROTARY_FINISH)
        .expect("a rotary finish around the outside");
    assert_eq!(outside["status"], "generated", "{}", outside["reason"]);
    let id = outside["id"].as_str().unwrap();
    let authored = draft["engine"]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == id)
        .unwrap();
    assert_eq!(authored["targets"]["faces"].as_array().unwrap().len(), 9);
    assert!(
        authored["overrides"].get("rotary_extent").is_none()
            && draft["ops"][id]["params"].get("rotaryExtent").is_none(),
        "{authored}"
    );

    // The 16 mm slot interrupts the 36 mm exterior at the two top lips.
    let half_opening = chipwise_trig::atan2(8.0, 18.0).to_degrees();
    let target = &outside["readouts"]["machiningTarget"];
    let degrees = |label: &str| {
        target["groups"][0]["facts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|fact| fact["label"] == label && fact["unit"] == "°")
            .unwrap()["value"]
            .as_f64()
            .unwrap()
    };
    assert!(
        (degrees("Sector start") - half_opening).abs() < 1e-6,
        "{target}"
    );
    assert!(
        (degrees("Sweep") - (360.0 - 2.0 * half_opening)).abs() < 1e-6,
        "{target}"
    );

    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    let planned = session.lock().unwrap().require_plan().unwrap();
    let path = planned.programs[0]
        .toolpaths
        .iter()
        .find(|path| path.op.0 == id)
        .unwrap();
    assert_eq!(path.tool.0, "bm6");
    let ball_centres = cut_ball_centres(path, 3.);
    let witnesses = bearing_exterior_witnesses();
    assert_eq!(
        missed_witness(&ball_centres, &witnesses),
        None,
        "exterior point beyond the finish ball's reach"
    );

    // The fed motion can pass through the slot angle as it rises and moves
    // to the next row. Its ball may run off either lip. It should leave
    // the floor and recessed walls alone, sampled here beyond the bores.
    for x in [5., 45.] {
        for [y, z] in [[-8., 10.], [0., 0.], [8., 10.]] {
            let point = Vec3::new(x, y, z);
            assert!(
                !ball_reaches(&ball_centres, point),
                "cut inside slot at {point:?}"
            );
        }
    }

    // Removing the cuts through a strip must leave real exterior uncovered.
    let with_gap: Vec<_> = ball_centres
        .into_iter()
        .filter(|centre| (centre.x - 15.).abs() > 3.5)
        .collect();
    assert_eq!(missed_witness(&with_gap, &witnesses).unwrap().x, 15.);
    // The finishes of its flat floors wait on #59, and the floor rest
    // finds nothing left; everything else generates.
    for op in ops {
        let name = op["name"].as_str().unwrap();
        if !name.starts_with("Finish") && !name.contains("rest") {
            assert_eq!(op["status"], "generated", "{} {}", op["name"], op["reason"]);
        }
    }
    let between: Vec<f64> = ops
        .iter()
        .filter_map(|op| op["readouts"]["heights"]["used"]["between"]["radius"].as_f64())
        .collect();
    assert!(
        !between.is_empty() && between.iter().all(|radius| *radius > 23.0),
        "{between:?}"
    );
    call(
        &app,
        "POST",
        &format!("{job}/verify"),
        json!({}),
        StatusCode::ACCEPTED,
    )
    .await;
    let verification = timeout(Duration::from_secs(600), async {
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
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(verification["rev"], snapshot["rev"], "{verification}");
    let setup = snapshot["setups"][0]["id"].as_str().unwrap();
    assert!(
        verification["evidence"][setup].is_string(),
        "{verification}"
    );
    let errors: Vec<_> = verification["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| issue["severity"] == "error")
        .map(|issue| (&issue["op"], &issue["kind"], &issue["text"], &issue["xyz"]))
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let posted = call(
        &app,
        "POST",
        &format!("{job}/post"),
        json!({"programNumber":4042,"split":"single"}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
    assert_eq!(posted["export"]["eligible"], true, "{posted}");
    assert!(posted["files"][0]["url"].is_string(), "{posted}");
}

/// A rotary finish over the bar's flat, a sector whose edges run out onto
/// the round, cutting both ways: the tool stays down from the first arc to the last, stepping
/// along the axis at the edges, rather than lifting clear wherever its
/// contact moves round the ball.
#[tokio::test]
async fn coupon_rotary_finish_on_a_flat_stays_down_between_its_arcs() {
    use chipwise_cam::spec::targets::{ROTARY_FINISH, ROUGHING};
    use chipwise_toolpath::{MoveKind, Span};
    let part = chipwise_cam::analyse_step(BAR_FLAT).unwrap();
    let down = |face: &&Value| {
        face["kind"] == "plane" && face["direction"].as_array().unwrap()[2].as_f64() == Some(-1.0)
    };
    let faces = part.analysis["faces"].as_array().unwrap();
    let [flat] = faces.iter().filter(down).collect::<Vec<_>>()[..] else {
        panic!("one downward flat: {faces:?}");
    };
    let flat = format!("face-{}", flat["id"]);
    let (server, app, job) = bar_server("bar-flat.step", BAR_FLAT);
    let snapshot = wait_for_plan(&app, &job).await;
    let setup = snapshot["setups"][0]["id"].clone();
    // The flat roughed to size from below first.
    let rough = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({"kind":ROUGHING,"setup":setup}),
        StatusCode::OK,
    )
    .await;
    let rough = rough["op"]["id"].as_str().unwrap().to_owned();
    call(
        &app,
        "PATCH",
        &format!("{job}/ops/{rough}"),
        json!({"orientation":{"kind":"tool_axis","axis":[0.,0.,-1.]},
            "targets":{"faces":[flat.clone()]},
            "params":{"leaveWalls":0.0,"leaveFloors":0.0}}),
        StatusCode::OK,
    )
    .await;
    // A short band clear of the stock past the bar's ends.
    let finish = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({"kind":ROTARY_FINISH,"setup":setup,"targets":{"faces":[flat]},"toolId":"bm3",
            "params":{"feed":600.0,"plunge":200.0,"rpm":3000.0,"stepover":1.0,
                "bandStart":2.0,"bandEnd":-18.0,"linking":"zigzag"}}),
        StatusCode::OK,
    )
    .await;
    let finish = finish["op"]["id"].as_str().unwrap().to_owned();
    let planned = wait_for_plan(&app, &job).await;
    let op = planned["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == finish.as_str())
        .unwrap();
    assert_eq!(op["status"], "generated", "{op}");
    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    let plan = session.lock().unwrap().require_plan().unwrap();
    let path = plan.programs[0]
        .toolpaths
        .iter()
        .find(|path| path.op.0 == finish)
        .unwrap();
    let moves: Vec<(MoveKind, chipwise_geom::Point3)> = path
        .spans
        .iter()
        .flat_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves
                .iter()
                .map(|motion| (motion.kind, motion.curve.start()))
                .collect(),
            Span::Simultaneous { samples, .. } => samples
                .iter()
                .map(|sample| (sample.kind, sample.tip))
                .collect(),
            _ => Vec::new(),
        })
        .collect();
    // Rapids only in and out: the flat's arcs never lift between them.
    let first_cut = moves
        .iter()
        .position(|(kind, _)| *kind == MoveKind::Cut)
        .unwrap();
    let last_cut = moves
        .iter()
        .rposition(|(kind, _)| *kind == MoveKind::Cut)
        .unwrap();
    assert!(
        moves[first_cut..last_cut]
            .iter()
            .all(|(kind, _)| *kind != MoveKind::Rapid),
        "the finish lifts between its arcs"
    );
    // The flat's edges are open, running out onto the round, so each arc
    // runs on past them by the ball's radius before it turns back (#235).
    // The flat is 1.5 mm deep on a 6 mm bar: it spans 2 acos(4.5 / 6), about
    // 83 degrees, and 1.5 mm of run-off at each edge adds about 14 more.
    let angles: Vec<f64> = path
        .spans
        .iter()
        .flat_map(|span| match span {
            Span::Simultaneous { samples, .. } => samples
                .iter()
                .filter(|sample| sample.kind == MoveKind::Cut)
                .map(|sample| chipwise_trig::atan2(sample.axis.get().z, sample.axis.get().y))
                .collect(),
            _ => Vec::new(),
        })
        .collect();
    let (low, high) = angles
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), &a| {
            (low.min(a), high.max(a))
        });
    let span = (high - low).to_degrees();
    assert!(span > 100.0, "the arcs span {span:.1} degrees");
}
