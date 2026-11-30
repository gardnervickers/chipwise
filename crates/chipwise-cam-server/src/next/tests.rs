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

fn choice<'a>(state: &'a Value, id: &str) -> &'a Value {
    state["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == id)
        .unwrap()
}

#[tokio::test]
async fn engine_edits_persist_and_undo_with_an_empty_registry() {
    let workspace = tempfile::tempdir().unwrap();
    let app = super::super::router(Some(workspace.path().into())).unwrap();
    assert_eq!(
        call(&app, "GET", "/api/next/kinds", Value::Null, StatusCode::OK).await,
        json!([])
    );
    let (job, snapshot) = create_job(&app).await;
    let id = snapshot["setups"][0]["ops"][0]["id"].as_str().unwrap();
    let job_engine = format!("{job}/engine");
    let op_engine = format!("{job}/ops/{id}/engine");
    let rev = snapshot["rev"].clone();
    let result = call(
        &app,
        "PUT",
        &job_engine,
        json!({"rev":rev,"engine":"next"}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        result["changed"]["cycleTime"]["before"],
        result["changed"]["cycleTime"]["after"]
    );
    let state = call(&app, "GET", &job_engine, Value::Null, StatusCode::OK).await;
    assert_eq!(state["engine"], "next");
    let kind = choice(&state, id)["kind"].as_str().unwrap();
    assert!(
        choice(&state, id)["engineNote"]
            .as_str()
            .unwrap()
            .contains(kind)
    );
    let error = call(
        &app,
        "POST",
        &format!("{job}/ops/{id}/next/plan"),
        Value::Null,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(error["details"]["kind"], kind);
    assert!(error["error"].as_str().unwrap().contains(kind));

    let result = call(
        &app,
        "PUT",
        &op_engine,
        json!({"rev":state["rev"],"engine":"camlib"}),
        StatusCode::OK,
    )
    .await;
    let state = call(&app, "GET", &job_engine, Value::Null, StatusCode::OK).await;
    assert_eq!(choice(&state, id)["engine"], "camlib");
    assert!(choice(&state, id)["engineNote"].is_null());
    let undo = json!({"rev":result["rev"],"jobId":job.rsplit('/').next().unwrap()});
    let undone = call(&app, "POST", "/api/undo", undo, StatusCode::OK).await;
    let state = call(&app, "GET", &job_engine, Value::Null, StatusCode::OK).await;
    assert_eq!(state["rev"], undone["rev"]);
    assert_eq!(state["engine"], "next");
    assert!(choice(&state, id)["engine"].is_null());
    let redo = json!({"rev":undone["rev"],"jobId":job.rsplit('/').next().unwrap()});
    call(&app, "POST", "/api/redo", redo, StatusCode::OK).await;

    let reloaded = super::super::router(Some(workspace.path().into())).unwrap();
    wait_for_plan(&reloaded, &job).await;
    let state = call(&reloaded, "GET", &job_engine, Value::Null, StatusCode::OK).await;
    assert_eq!(state["engine"], "next");
    assert_eq!(choice(&state, id)["engine"], "camlib");
    let saved = call(
        &reloaded,
        "GET",
        &format!("{job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let part = chipwise_cam::analyse_step(CUBE).unwrap();
    assert_eq!(
        crate::read_job_file(&part, saved.to_string().as_bytes())
            .unwrap()
            .engine,
        Some(Engine::Next)
    );
    let native = saved["engine"].to_string();
    assert_eq!(
        crate::read_job_file(&part, native.as_bytes())
            .unwrap()
            .engine,
        Some(Engine::Next)
    );
    call(
        &reloaded,
        "PUT",
        &op_engine,
        json!({"rev":state["rev"],"engine":null}),
        StatusCode::OK,
    )
    .await;
    let cleared = call(&reloaded, "GET", &job_engine, Value::Null, StatusCode::OK).await;
    assert!(choice(&cleared, id)["engine"].is_null());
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
async fn next_preview_returns_canonical_path_gates_and_camlib_comparison() {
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
    assert_eq!(preview["comparison"]["next"]["cycleTimeS"], 0.5);
    assert_eq!(preview["comparison"]["next"]["cuttingLengthMm"], 1.0);
    assert_eq!(preview["comparison"]["next"]["pointCount"], 2);
    let camlib = &preview["comparison"]["camlib"];
    assert!(camlib["cycleTimeS"].as_f64().unwrap() > 0.);
    assert!(camlib["cuttingLengthMm"].as_f64().unwrap() > 0.);
    assert!(camlib["pointCount"].as_u64().unwrap() > 2);
}
