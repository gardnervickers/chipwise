use crate::authored;
use std::time::{Duration, Instant};

use axum::{
    body::{Body, to_bytes},
    http::{Request, header},
};
use base64::Engine;
use chipwise_cam::engine::{NextPlanInput, NextPlanner, PlanChain, PlannedOperation};
use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    link::{EntryStyle, LinkOptions},
    pattern::TraceCurve,
    pipeline::{CollisionResponse, MoveFeeds, OpInput},
};
use chipwise_gcode::{
    contract::{MachineConfig, Severity, Tool},
    linuxcnc,
};
use chipwise_geom::{Point2, Point3, Polyline2, Rigid, Unit3, glam::DQuat};
use chipwise_toolpath::{OpId, ToolId, ValidateOptions};
use tokio::{
    sync::broadcast::error::RecvError,
    time::{sleep, timeout},
};
use tower::ServiceExt;

use super::*;

#[path = "tests/bottom_roughing.rs"]
mod bottom_roughing;
#[path = "tests/collision_preview.rs"]
mod collision_preview;
#[path = "tests/contour_leads.rs"]
mod contour_leads;
#[path = "tests/coupon_jobs.rs"]
mod coupon_jobs;
#[path = "tests/default_finishing.rs"]
mod default_finishing;
#[path = "tests/edit_history.rs"]
mod edit_history;
#[path = "tests/flat_finish_limits.rs"]
mod flat_finish_limits;
#[path = "tests/floor_entry.rs"]
mod floor_entry;
#[path = "tests/heights.rs"]
mod heights;
#[path = "tests/indexed.rs"]
mod indexed;
#[path = "tests/operation_preview.rs"]
mod operation_preview;
#[path = "tests/picked_facing.rs"]
mod picked_facing;
#[path = "tests/picked_roughing.rs"]
mod picked_roughing;
#[path = "tests/rotary_commands.rs"]
mod rotary_commands;
#[path = "tests/saved_samples.rs"]
mod saved_samples;
#[path = "tests/workbench_preview.rs"]
mod workbench_preview;
#[path = "tests/wrapped.rs"]
mod wrapped;

const BRACKET: &[u8] = include_bytes!("../../../../cam/samples/bracket.step");
const CUBE: &[u8] = include_bytes!("../../../../cam/fixtures/step-units/cube-mm.step");

async fn request(
    app: &Router,
    method: &str,
    uri: &str,
    content_type: &str,
    body: impl Into<Body>,
    status: StatusCode,
) -> axum::body::Bytes {
    let result = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header(header::CONTENT_TYPE, content_type)
                .body(body.into())
                .unwrap(),
        )
        .await
        .unwrap();
    let actual = result.status();
    let bytes = to_bytes(result.into_body(), 64 * 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(actual, status, "{}", String::from_utf8_lossy(&bytes));
    bytes
}

async fn call(app: &Router, method: &str, uri: &str, body: Value, status: StatusCode) -> Value {
    let bytes = request(
        app,
        method,
        uri,
        "application/json",
        body.to_string(),
        status,
    )
    .await;
    serde_json::from_slice(&bytes).unwrap()
}

async fn wait_for_plan(app: &Router, job: &str) -> Value {
    // An uploaded STEP can plan a full default job with roughing and stock commits.
    wait_for_plan_with_deadline(app, job, Duration::from_secs(60)).await
}

async fn wait_for_plan_with_deadline(app: &Router, job: &str, deadline: Duration) -> Value {
    timeout(deadline, async {
        loop {
            let snapshot = call(app, "GET", job, Value::Null, StatusCode::OK).await;
            if !snapshot["planRevision"].is_null() {
                return snapshot;
            }
            assert_ne!(
                snapshot["planning"], false,
                "{job}: {}",
                snapshot["readiness"]
            );
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("planning uploaded STEP")
}

async fn wait_for_current_verification(app: &Router, job: &str) -> Value {
    // Posting rejects a verification report that changes mid-request, so
    // tests post only after the automatic verification has settled.
    let route = format!("{job}/verify");
    timeout(Duration::from_secs(60), async {
        loop {
            let check = call(app, "GET", &route, Value::Null, StatusCode::OK).await;
            if check["current"] == true {
                return check;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("verification settled before posting")
}

/// Switch a saved job's operation off as the operator does. A suggestion the
/// last plan switched off keeps that plan's status and reason, and the next
/// plan offers it again (#291); one switched off by hand does not.
pub(super) fn disable_by_hand(op: &mut Value) {
    op["enabled"] = json!(false);
    if let Some(op) = op.as_object_mut() {
        op.remove("status");
        op.remove("reason");
    }
}

async fn create_job(app: &Router, filename: &str, step: &[u8]) -> (String, Value) {
    upload(app, filename, step, None).await
}

/// Open a saved draft against its STEP, so only its enabled operations are planned.
async fn upload(
    app: &Router,
    filename: &str,
    step: &[u8],
    saved: Option<&Value>,
) -> (String, Value) {
    let job = submit_step(app, filename, step, saved).await;
    let snapshot = wait_for_plan(app, &job).await;
    (job, snapshot)
}

async fn submit_step(app: &Router, filename: &str, step: &[u8], saved: Option<&Value>) -> String {
    let mut body = format!(
        "--test\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(step);
    let program = saved
        .is_none()
        .then(|| authored::program(filename, step, false))
        .flatten();
    if let Some(saved) = saved.or(program.as_ref()) {
        body.extend_from_slice(
            format!("\r\n--test\r\nContent-Disposition: form-data; name=\"saved\"\r\n\r\n{saved}")
                .as_bytes(),
        );
    }
    body.extend_from_slice(b"\r\n--test--\r\n");
    let created = request(
        app,
        "POST",
        "/api/jobs",
        "multipart/form-data; boundary=test",
        body,
        StatusCode::ACCEPTED,
    )
    .await;
    let created: Value = serde_json::from_slice(&created).unwrap();
    format!("/api/jobs/{}", created["jobId"].as_str().unwrap())
}

#[tokio::test]
async fn wear_contour_reports_posted_lines_and_spindle_speed() {
    // Recognize the default operations without planning their paths.
    let recognized = App::open_with_registry(None, Some(NextRegistry::default())).unwrap();
    let recognized = super::super::router_for(recognized);
    let (job, _) = create_job(&recognized, "bracket.step", BRACKET).await;
    let file = format!("{job}/file");
    let mut draft = call(&recognized, "GET", &file, Value::Null, StatusCode::OK).await;
    draft["settings"]["stock"] = json!({"mode":"offset","sides":22.,"top":1.,"bottom":0.});
    draft["settings"]["workholding"] = json!("plate");
    let primary = draft["engine"]["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["id"] == "top")
        .unwrap()["id"]
        .clone();
    let mut contour = None;
    for op in draft["engine"]["operations"].as_array_mut().unwrap() {
        let selected = op["setup"] == primary
            && op["kind"] == "outside_profile"
            && op["name"] == "Mill outside profile";
        op["enabled"] = json!(selected);
        if selected {
            contour = op["id"].as_str().map(str::to_owned);
            op["overrides"]["floor_z_mm"] = json!(-25.5);
            op["overrides"]["compensation"] = json!("wear");
        }
    }
    let contour = contour.unwrap();
    let app = super::super::router(None).unwrap();
    let (job, plan) = upload(&app, "bracket.step", BRACKET, Some(&draft)).await;
    let row = plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["ops"].as_array().into_iter().flatten())
        .find(|op| op["id"] == contour)
        .unwrap();
    assert_eq!(row["status"], "generated", "{row}");
    let finishing_rpm = row["params"]["rpm"]["value"].as_f64().unwrap();

    wait_for_current_verification(&app, &job).await;
    let posted = call(
        &app,
        "POST",
        &format!("{job}/post"),
        json!({}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
    assert_eq!(posted["sections"][0]["op"], contour);
    let text = request(
        &app,
        "GET",
        posted["files"][0]["url"].as_str().unwrap(),
        "",
        Body::empty(),
        StatusCode::OK,
    )
    .await;
    let text = std::str::from_utf8(&text).unwrap();
    assert!(text.contains("#5410"));
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(posted["files"][0]["lines"], lines.len());
    assert_eq!(posted["files"][0]["bytes"], text.len());
    let section = &posted["sections"][0];
    let tool = section["toolNumbers"][0].as_u64().unwrap();
    assert_eq!(posted["cutterWear"]["registers"], json!([tool]));
    let start = section["startLine"].as_u64().unwrap() as usize - 1;
    let end = section["endLine"].as_u64().unwrap() as usize - 1;
    let is_motion = |line: &str| {
        line.split_whitespace()
            .any(|word| matches!(word, "G0" | "G1" | "G2" | "G3"))
    };
    assert!(is_motion(lines[start]) && is_motion(lines[end]));
    assert!(lines[start..=end].iter().any(|line| {
        line.contains(&format!("G41 D{tool}")) || line.contains(&format!("G42 D{tool}"))
    }));
    let commanded_rpm = text
        .lines()
        .find_map(|line| {
            line.strip_prefix('S')?
                .split_whitespace()
                .next()?
                .parse::<f64>()
                .ok()
        })
        .expect("spindle speed command");
    assert!(
        commanded_rpm == finishing_rpm,
        "{commanded_rpm} vs {finishing_rpm}"
    );
    assert_eq!(
        posted["sections"][0]["spindleSpeedsRpm"],
        json!([commanded_rpm])
    );
    let sheet = call(
        &app,
        "GET",
        &format!("{job}/setup-sheet.json"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        sheet["setups"][0]["ops"][0]["rpm"]["text"],
        format!("{commanded_rpm:.0}"),
        "{sheet}"
    );
}

#[tokio::test]
async fn next_kinds_are_listed_and_engine_routes_are_gone() {
    let app = super::super::router(None).unwrap();
    assert_eq!(
        call(&app, "GET", "/api/next/kinds", Value::Null, StatusCode::OK).await,
        json!([
            "bore",
            "counterbore",
            "drilling",
            "edge_chamfer",
            "facing",
            "flat_finish",
            "groove",
            "guided_finish",
            "holes",
            "outside_profile",
            "parallel_finish",
            "pencil",
            "reaming",
            "rest",
            "rest_rough",
            chipwise_cam::spec::targets::ROTARY_FINISH,
            chipwise_cam::spec::targets::ROTARY_ROUGH,
            "roughing",
            "scallop_finish",
            "slot",
            "spot",
            "spot_drill",
            chipwise_cam::spec::targets::STEEP_SHALLOW_FINISH,
            "swarf_finish",
            "tap",
            "tapping",
            "thread",
            "thread_mill",
            "trace",
            "waterline_finish",
            chipwise_cam::spec::targets::WRAPPED_POCKET,
            chipwise_cam::spec::targets::WRAPPED_TRACE
        ])
    );
    let (job, _) = create_job(&app, "cube.step", CUBE).await;
    let id = "3c1275d1-1008-407e-ba03-abb216640731";
    for path in [format!("{job}/engine"), format!("{job}/ops/{id}/engine")] {
        let result = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(result.status(), StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn contour_refuses_buried_wall_with_setup_location() {
    let step = include_bytes!("../../../../cam/samples/manifold.step");
    let recognized = App::open_with_registry(None, Some(NextRegistry::default())).unwrap();
    let recognized = super::super::router_for(recognized);
    let (job, _) = create_job(&recognized, "manifold.step", step).await;
    let mut draft = call(
        &recognized,
        "GET",
        &format!("{job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let mut wall_id = None;
    for op in draft["engine"]["operations"].as_array_mut().unwrap() {
        let enabled = op["kind"] == "outside_profile" && op["name"] == "Finish shoulder wall Z-7";
        op["enabled"] = json!(enabled);
        if enabled {
            wall_id = op["id"].as_str().map(str::to_owned);
        }
    }
    let wall_id = wall_id.expect("default Manifold shoulder");
    draft["ops"][&wall_id]["enabledEdited"] = json!(true);
    let app = super::super::router(None).unwrap();
    let (_, snapshot) = upload(&app, "manifold.step", step, Some(&draft)).await;
    let wall = snapshot["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["ops"].as_array().unwrap())
        .find(|op| op["id"] == wall_id)
        .unwrap();
    assert_eq!(wall["status"], "refused", "{wall}");
    let refusal = &wall["refusal"];
    assert_eq!(refusal["code"], "finish_stock", "{refusal}");
    assert_eq!(refusal["at"]["frame"], "setup", "{refusal}");
    assert_eq!(refusal["finishStockLimit"], "width", "{refusal}");
    let observed = refusal["finishStockObservedMm"].as_f64().unwrap();
    let checked = refusal["finishStockCheckedLimitMm"].as_f64().unwrap();
    assert!(observed >= checked, "{refusal}");
    assert!(
        refusal["stockAboveTipMm"].as_f64().unwrap() > 0.0,
        "{refusal}"
    );
    let detail = refusal["detail"].as_str().unwrap();
    assert!(
        detail.contains("Incoming stock stands") && detail.contains("Rough this first"),
        "{detail}"
    );
    assert_eq!(snapshot["readiness"]["state"], "blocked");
}

#[tokio::test]
async fn flat_finish_fresh_coupons_require_roughing() {
    let server = App::open(None, None, None).unwrap();
    let app = super::super::router_for(server.clone());
    let recognized = App::open_with_registry(None, Some(NextRegistry::default())).unwrap();
    let recognized = super::super::router_for(recognized);
    for (sample, step, expected_floors) in [
        // The flip coupon's second side finishes its own top face.
        (
            "pocket.step",
            include_bytes!("../../../../cam/fixtures/coupons/pocket.step").as_slice(),
            2,
        ),
        (
            "profile.step",
            include_bytes!("../../../../cam/fixtures/coupons/profile.step").as_slice(),
            2,
        ),
        (
            "flip.step",
            include_bytes!("../../../../cam/fixtures/coupons/flip.step").as_slice(),
            4,
        ),
    ] {
        let recognized_job = submit_step(&recognized, sample, step, None).await;
        wait_for_plan(&recognized, &recognized_job).await;
        let mut draft = call(
            &recognized,
            "GET",
            &format!("{recognized_job}/file"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        let facing_and_floors: Vec<_> = draft["engine"]["operations"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .filter_map(|op| {
                let enabled = matches!(op["kind"].as_str(), Some("facing" | "flat_finish"));
                op["enabled"] = json!(enabled);
                enabled.then(|| op["id"].as_str().unwrap().to_owned())
            })
            .collect();
        for id in facing_and_floors {
            draft["ops"][id]["enabledEdited"] = json!(true);
        }
        let start = Instant::now();
        let job = submit_step(&app, sample, step, Some(&draft)).await;
        let snapshot = wait_for_plan_with_deadline(&app, &job, Duration::from_secs(150)).await;
        let plan_ms = start.elapsed().as_secs_f64() * 1000.0;
        let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
        let planned = session.lock().unwrap().require_plan().unwrap();
        let operation_times: Vec<_> = planned.operation_outcomes.iter().filter_map(|outcome| {
            let timing = outcome.planning?;
            Some(json!({"name":outcome["name"],"setup":outcome["setup"],"kind":outcome["kind"],"status":outcome["status"],"plan_ms":timing.time_ms}))
        }).collect();
        let floors: Vec<_> = snapshot["setups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|setup| {
                setup["ops"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|op| op["kind"] == "flatFinish" && op["enabled"] == true)
                    .map(move |op| (setup, op))
            })
            .collect();
        assert_eq!(floors.len(), expected_floors, "{sample}");
        let statuses: Vec<_> = floors.iter().map(|(setup, floor)| {
            json!({"setup":setup["side"],"name":floor["name"],"status":floor["status"],"reason":floor["reason"]})
        }).collect();
        eprintln!(
            "{}",
            json!({"sample":sample,"plan_ms":plan_ms,"operation_times":operation_times,"floors":statuses})
        );
        for (setup, floor) in &floors {
            assert!(floor["params"]["stepover"]["value"].is_number(), "{floor}");
            assert_eq!(floor["params"]["leaveWalls"]["value"], 0.0, "{floor}");
            assert_eq!(floor["params"]["leaveFloors"]["value"], 0.0, "{floor}");
            let expected_z: f64 = floor["name"]
                .as_str()
                .unwrap()
                .rsplit_once(" Z")
                .unwrap()
                .1
                .parse()
                .unwrap();
            let facing = setup["ops"]
                .as_array()
                .unwrap()
                .iter()
                .find(|op| {
                    op["kind"] == "facing"
                        && op["status"] == "generated"
                        && op["n"].as_u64().unwrap() < floor["n"].as_u64().unwrap()
                })
                .expect("default facing precedes the floor finish");
            if expected_z == -1.0 {
                assert_eq!(floor["status"], "generated", "{floor}");
                let timing = &floor["timeBreakdown"];
                let cutting = timing["cutting"].as_f64().unwrap();
                let entries =
                    timing["ramps"].as_f64().unwrap() + timing["plunges"].as_f64().unwrap();
                eprintln!(
                    "{sample} {}: {entries:.2} s entries, {cutting:.2} s cutting, {:.2} s motion",
                    setup["side"],
                    floor["playbackTime"].as_f64().unwrap(),
                );
                assert!(cutting > 0.0, "{floor}");
                continue;
            }
            assert_eq!(floor["status"], "refused", "{floor}");
            let refusal = &floor["refusal"];

            assert_eq!(refusal["at"]["frame"], "setup", "{floor}");
            let [x, y, z]: [f64; 3] = serde_json::from_value(refusal["at"]["xyz"].clone()).unwrap();
            assert!((z - expected_z).abs() < 0.01, "{floor}");
            let faced_top = facing["params"]["floorZ"]["value"].as_f64().unwrap();
            let reserved_skin = facing["params"]["leaveFloors"]["value"].as_f64().unwrap();
            let detail = refusal["detail"].as_str().unwrap();
            assert_eq!(refusal["finishStockLimit"], "depth", "{floor}");
            let checked = refusal["finishStockCheckedLimitMm"].as_f64().unwrap();
            assert!(checked >= refusal["finishStockLimitMm"].as_f64().unwrap());
            assert!(
                detail.contains(&format!("X{x:.2}, Y{y:.2}, Z{z:.2} mm")),
                "{floor}"
            );
            if refusal["code"] == "finish_stock_unresolved" {
                assert!(refusal.get("finishStockObservedMm").is_none(), "{floor}");
                assert!(!detail.contains("Rough this area first"), "{floor}");
                assert!(detail.contains("Could not verify"), "{floor}");
            } else {
                assert_eq!(refusal["code"], "finish_stock", "{floor}");
                let height = refusal["finishStockObservedMm"].as_f64().unwrap();
                assert!(height > checked, "{floor}");
                // The earlier top finish removes the skin on its selected face.
                // A witness off that face can still see the original facing plane.
                let stock_top = height + expected_z;
                assert!(
                    (faced_top - reserved_skin - 0.02..=faced_top + 0.02).contains(&stock_top),
                    "{floor}"
                );
                assert!(detail.contains("Rough this area first"), "{floor}");
            }
            let id = floor["id"].as_str().unwrap();
            let response = call(
                &app,
                "POST",
                &format!("{job}/ops/{id}/next/plan"),
                Value::Null,
                StatusCode::UNPROCESSABLE_ENTITY,
            )
            .await;
            assert!(
                response["error"].as_str().unwrap().contains(detail),
                "{response}"
            );
        }
        // Posting compares the verifier's snapshot at the start and end of
        // the request. Wait for the import's automatic verification first.
        let verification = session.lock().unwrap().verification_run();
        assert!(server.start_verification(&session, snapshot["planRevision"].as_u64().unwrap()));
        timeout(Duration::from_secs(60), verification.wait_for_report())
            .await
            .expect("waiting for sample verification before posting");
        // A refused floor is left out of the program and listed as a
        // warning; it does not hold the post (Gardner, 2026-12-09).
        let verified = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
        assert_ne!(verified["readiness"]["state"], "ready", "{sample}");
        assert!(
            verified["readiness"]["warnings"].as_u64().unwrap() > 0,
            "{sample}"
        );
        let post = call(
            &app,
            "POST",
            &format!("{job}/post"),
            json!({}),
            StatusCode::OK,
        )
        .await;
        let export = &post["export"];
        eprintln!(
            "{}",
            json!({"sample":sample,"post_blockers":export["blockedReasons"]})
        );
        let blockers = export["blockedReasons"].as_array().unwrap();
        let warnings = export["warnings"].as_array().unwrap();
        let sections = post["sections"].as_array().unwrap();
        for (_, floor) in floors {
            let section = sections.iter().find(|section| section["op"] == floor["id"]);
            if floor["status"] == "generated" {
                let section = section.expect("generated top floor present in post preview");
                assert!(section["spindleSpeedsRpm"][0].is_number(), "{section}");
                continue;
            }
            assert!(section.is_none(), "{floor}: {post}");
            let name = floor["name"].as_str().unwrap();
            assert!(
                !blockers
                    .iter()
                    .any(|reason| reason.as_str().unwrap().contains(name)),
                "{floor}: {post}"
            );
            assert!(
                warnings.iter().any(|warning| {
                    let text = warning["text"].as_str().unwrap();
                    text.starts_with(name)
                        && text.ends_with("not in the program")
                        && warning["target"]["op"] == floor["id"]
                }),
                "{floor}: {post}"
            );
        }
    }
}

struct FacingPlanner;

impl NextPlanner for FacingPlanner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        // A single WP-14a planar trace on the cube's upper face.
        let depth = input.part.bbox.max[2];
        let pattern = TraceCurve::new(
            Polyline2::new(vec![Point2::new(7., 12.7), Point2::new(18., 12.7)]).unwrap(),
            depth,
        );
        chain(
            &OpInput {
                op: OpId(input.operation.id().to_owned()),
                tool: ToolId(input.tool.unwrap()["id"].as_str().unwrap().into()),
                chart: &PlaneChart::new(
                    Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
                ),
                region: None,
                pattern: &pattern,
                policy: &Fixed(Unit3::Z),
                projection: Default::default(),
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                allowance: 0.1,
                depth,
                feeds: MoveFeeds {
                    cut: 120.,
                    lead: 100.,
                    plunge: 80.,
                    ramp: 100.,
                    link: 120.,
                    retract: 200.,
                    rapid: None,
                },
                clearance_margin: 4.,
                parameters: Default::default(),
            },
            LinkOptions {
                entry: chipwise_camcore::link::EntryOptions {
                    styles: vec![EntryStyle::RampAlongPass {
                        ramp_angle: 35_f64.to_radians(),
                    }],
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .map(|planned| planned.with_spindle_rpm(10_000.0))
    }
}

#[tokio::test]
async fn registered_strategy_flows_through_workbench_endpoints() {
    let mut registry = NextRegistry::default();
    registry.register("facing", FacingPlanner);
    let server = App::open_with_registry(None, Some(registry)).unwrap();
    let app = super::super::router_for(server.clone());
    assert_eq!(
        call(&app, "GET", "/api/next/kinds", Value::Null, StatusCode::OK).await,
        json!(["facing"])
    );
    // The cube still recognizes facing and keeps both stock replays small.
    let job = submit_step(&app, "cube.step", CUBE, None).await;
    let session = server.find(job.rsplit('/').next().unwrap()).unwrap();
    // Subscribe before checking the state so a plan published during setup
    // can either be observed immediately or wake the waiter.
    let (_, mut events) = session.subscribe().unwrap();
    timeout(Duration::from_secs(60), async {
        while session.lock().unwrap().working {
            if let Err(RecvError::Closed) = events.recv().await {
                panic!("job event stream closed during planning");
            }
        }
    })
    .await
    .expect("planning uploaded STEP");
    let snapshot = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
    assert_eq!(snapshot["planRevision"], snapshot["rev"], "{snapshot}");
    let setup = &snapshot["setups"][0];
    let setup_id = setup["id"].as_str().unwrap();
    let operation = setup["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == "facing")
        .unwrap();
    let id = operation["id"].as_str().unwrap();
    assert_eq!(operation["status"], "generated", "{operation}");

    let display = call(
        &app,
        "GET",
        &format!("{job}/toolpaths?setup={setup_id}"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(display["ops"][0]["id"], id);
    assert!(!display["ops"][0]["segments"].as_str().unwrap().is_empty());

    let preview = call(
        &app,
        "POST",
        &format!("{job}/ops/{id}/next/plan"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(preview["rev"], snapshot["rev"]);
    let document = ToolpathDocument::from_json_str(&preview["toolpath"].to_string()).unwrap();
    let planned = session.lock().unwrap().require_plan().unwrap();
    let program = planned
        .programs
        .iter()
        .find(|program| program.setup == setup_id)
        .unwrap();
    assert_eq!(document.toolpaths, program.toolpaths[..]);
    let path = &program.toolpaths[0];
    let library = chipwise_cam::engine::environment::import_library(
        &chipwise_cam::effective_tool_library(&planned.job).unwrap(),
    )
    .unwrap();
    let tool = chipwise_cam::engine::environment::tool_definition(
        &library,
        planned
            .job
            .operations
            .iter()
            .find(|op| op.id == id)
            .unwrap(),
        &path.tool.0,
    )
    .unwrap();
    let assembly = chipwise_cam::engine::environment::assembly(&library, &tool).unwrap();
    document
        .validate(&ValidateOptions {
            budget: chipwise_geom::tolerance::ToleranceBudget::finishing()
                .scaled_to(planned.job.finish_tolerance_mm)
                .unwrap(),
            axis_lever: assembly.reach(),
            ..ValidateOptions::default()
        })
        .unwrap();
    assert!(path.cutting_length() > 0.);
    let frame = crate::geometry::display_frame(&planned, Some(setup_id)).unwrap();
    let expected_start = frame.work(path.start_pose().unwrap().tip.to_array());
    let segments = base64::engine::general_purpose::STANDARD
        .decode(display["ops"][0]["segments"].as_str().unwrap())
        .unwrap();
    for (bytes, value) in segments.chunks_exact(4).zip(expected_start) {
        assert_eq!(f32::from_le_bytes(bytes.try_into().unwrap()), value as f32);
    }
    let gates = preview["gates"]
        .as_array()
        .unwrap_or_else(|| panic!("{preview}"));
    assert!(gates.iter().any(|gate| gate["name"] == "gouge"));
    assert!(gates.iter().any(|gate| gate["name"] == "collisions"));

    let sim = call(
        &app,
        "GET",
        &format!("{job}/sim?setup={setup_id}&resolution=32"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(sim["source"], "planned");
    assert!(sim["segments"]["count"].as_u64().unwrap() > 0);
    assert_eq!(sim["ops"][0]["id"], id);
    assert!(sim["summary"]["remainingMm3"].as_f64().unwrap() > 0.);
    let volume = request(
        &app,
        "GET",
        sim["volume"]["url"].as_str().unwrap(),
        "",
        Body::empty(),
        StatusCode::OK,
    )
    .await;
    assert!(!volume.is_empty());

    // A post before the automatic verification settles is held, with no files.
    wait_for_current_verification(&app, &job).await;
    let posted = call(
        &app,
        "POST",
        &format!("{job}/post"),
        json!({}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
    assert_eq!(posted["sections"][0]["op"], id);
    let text = request(
        &app,
        "GET",
        posted["files"][0]["url"].as_str().unwrap(),
        "",
        Body::empty(),
        StatusCode::OK,
    )
    .await;
    let mut machine = MachineConfig::default();
    machine
        .work_offsets
        .insert(program.work_offset.clone(), [0.; 3]);
    machine.tools.insert(
        tool.number.unwrap(),
        Tool {
            length_mm: tool
                .assembly_gauge_length(library.holder_for(&tool))
                .unwrap_or_default(),
            diameter_mm: tool.geometry.diameter.unwrap(),
        },
    );
    let decoded = linuxcnc::interpret(std::str::from_utf8(&text).unwrap(), &machine);
    assert!(!decoded.segments.is_empty());
    assert!(decoded.program_ended);
    assert!(
        decoded
            .diagnostics
            .iter()
            .all(|finding| finding.severity != Severity::Error),
        "{:?}",
        decoded.diagnostics
    );

    let sheet = call(
        &app,
        "GET",
        &format!("{job}/setup-sheet.json"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        sheet["setups"][0]["ops"][0]["name"], operation["name"],
        "{sheet}"
    );
}
