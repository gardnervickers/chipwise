use std::time::Duration;

use axum::{
    body::{Body, to_bytes},
    http::{Request, header},
};
use chipwise_cam::engine::{NextPlanInput, NextPlanner};
use chipwise_geom::{Curve3, Point3, Unit3};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath, ValidateOptions};
use tokio::time::{sleep, timeout};
use tower::ServiceExt;

use super::*;

const CUBE: &[u8] = include_bytes!("../../../../cam/fixtures/step-units/cube-mm.step");

async fn request(
    app: &Router,
    method: &str,
    uri: &str,
    content_type: &str,
    body: impl Into<Body>,
    status: StatusCode,
) -> Value {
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
    let bytes = to_bytes(result.into_body(), 2 * 1024 * 1024).await.unwrap();
    assert_eq!(actual, status, "{}", String::from_utf8_lossy(&bytes));
    serde_json::from_slice(&bytes).unwrap()
}

async fn call(app: &Router, method: &str, uri: &str, body: Value, status: StatusCode) -> Value {
    request(
        app,
        method,
        uri,
        "application/json",
        body.to_string(),
        status,
    )
    .await
}

async fn wait_for_plan(app: &Router, job: &str) -> Value {
    timeout(Duration::from_secs(15), async {
        loop {
            let snapshot = call(app, "GET", job, Value::Null, StatusCode::OK).await;
            if !snapshot["planRevision"].is_null() {
                return snapshot;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("planning cube")
}

async fn create_job(app: &Router) -> (String, Value) {
    let mut body =
        b"--test\r\nContent-Disposition: form-data; name=\"file\"; filename=\"cube.step\"\r\n\r\n"
            .to_vec();
    body.extend_from_slice(CUBE);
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
    let job = format!("/api/jobs/{}", created["jobId"].as_str().unwrap());
    let snapshot = wait_for_plan(app, &job).await;
    (job, snapshot)
}

#[tokio::test]
async fn unsupported_kind_is_named_and_engine_routes_are_gone() {
    let app = super::super::router(None).unwrap();
    assert_eq!(
        call(&app, "GET", "/api/next/kinds", Value::Null, StatusCode::OK).await,
        json!([])
    );
    let (job, snapshot) = create_job(&app).await;
    let operation = &snapshot["setups"][0]["ops"][0];
    let id = operation["id"].as_str().unwrap();
    assert_eq!(operation["status"], "unavailable");
    let result = call(
        &app,
        "POST",
        &format!("{job}/ops/{id}/next/plan"),
        Value::Null,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let kind = result["details"]["kind"].as_str().unwrap();
    assert_eq!(
        result["error"],
        format!("no strategy available yet for {kind}")
    );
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

struct FacingPlanner;

impl NextPlanner for FacingPlanner {
    fn plan(&self, input: NextPlanInput<'_>) -> Result<Toolpath, NextPlanError> {
        let [x, y, _] = input.part.bbox.min;
        let z = input.part.bbox.max[2] + 0.5;
        Ok(Toolpath {
            op: OpId(input.operation.id.clone()),
            tool: ToolId("em2".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![Move {
                    curve: Curve3::Line {
                        from: Point3::new(x, y, z),
                        to: Point3::new(x + 1.0, y, z),
                    },
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(120.0),
                    tag: Default::default(),
                }],
            }],
            tolerance: Default::default(),
        })
    }
}

#[tokio::test]
async fn next_preview_returns_canonical_path_and_gates() {
    let mut registry = NextRegistry::default();
    registry.register("facing", FacingPlanner);
    let app = super::super::router(None)
        .unwrap()
        .layer(Extension(Arc::new(registry)));
    assert_eq!(
        call(&app, "GET", "/api/next/kinds", Value::Null, StatusCode::OK).await,
        json!(["facing"])
    );
    let (job, snapshot) = create_job(&app).await;
    let id = snapshot["setups"][0]["ops"][0]["id"].as_str().unwrap();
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
    assert_eq!(document.toolpaths.len(), 1);
    assert_eq!(document.toolpaths[0].op.0, id);
    document.validate(&ValidateOptions::default()).unwrap();
    let gates = preview["gates"]
        .as_array()
        .unwrap_or_else(|| panic!("{preview}"));
    assert!(gates.iter().any(|gate| gate["name"] == "gouge"));
    assert!(gates.iter().any(|gate| gate["name"] == "collisions"));
    assert!(preview["gatesReason"].is_null());
    assert!(preview.get("comparison").is_none());
}

#[test]
fn canonical_setup_flows_through_display_replay_and_tcp_post() {
    use crate::{
        draft::Draft, geometry, output, presentation::DiagnosticLabels, simulation::Simulations,
    };

    let part = chipwise_cam::analyse_step(CUBE).unwrap();
    let mut draft = Draft::new("cube.step", &part.sha256);
    let mut registry = NextRegistry::default();
    registry.register("facing", FacingPlanner);
    let planned = chipwise_cam::Planner::default()
        .plan_preview_with_registry(&part, draft.prepare(&part).unwrap(), &registry)
        .unwrap();
    draft.reconcile(&planned);
    let program = planned
        .programs
        .iter()
        .find(|program| !program.toolpaths.is_empty())
        .unwrap();
    let path = &program.toolpaths[0];
    let frame = geometry::display_frame(&planned, Some(&program.setup)).unwrap();
    let mut payload = Vec::new();
    geometry::write_toolpaths(
        &mut payload,
        &planned,
        &[(program.setup.clone(), vec![path.op.0.clone()])],
        frame,
    )
    .unwrap();
    let payload: Value = serde_json::from_slice(&payload).unwrap();
    assert_eq!(payload["ops"][0]["id"], path.op.0);
    assert_eq!(payload["ops"][0]["kinds"], json!(["cut"]));
    let expected_start = frame.work(path.start_pose().unwrap().tip.to_array());
    use base64::Engine;
    let segment = base64::engine::general_purpose::STANDARD
        .decode(payload["ops"][0]["segments"].as_str().unwrap())
        .unwrap();
    for (bytes, value) in segment.chunks_exact(4).zip(expected_start) {
        assert_eq!(f32::from_le_bytes(bytes.try_into().unwrap()), value as f32);
    }

    let sim = Simulations::default()
        .get(1, &program.setup, &part, &planned, &draft)
        .unwrap();
    let manifest = sim.manifest(1, &program.setup, "volume".into(), 32, &[]);
    assert_eq!(manifest["source"], "lowered");
    assert_eq!(manifest["segments"]["count"], 1);
    assert_eq!(manifest["ops"][0]["id"], path.op.0);
    assert_eq!(manifest["summary"]["gougeMaxMm"], 0.0);

    let dialect = output::lookup("linuxcnc").unwrap();
    let labels = DiagnosticLabels::new(Some(&draft), Some(&planned));
    let posted = output::post_setup(
        &planned,
        program,
        dialect.as_ref(),
        &Default::default(),
        1001,
        &labels,
        &[],
    )
    .unwrap();
    assert!(posted.text.contains("Program O1001"));
    assert!(posted.text.lines().any(|line| line.starts_with("G1 ")));
    assert_eq!(posted.move_lines.len(), 1);
    assert_eq!(posted.decoded_moves.len(), 1);
}
