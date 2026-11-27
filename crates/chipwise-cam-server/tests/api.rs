use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use chipwise_cam_server::router;
use serde_json::{Value, json};
use tower::ServiceExt;

const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");

async fn json_request(
    app: &Router,
    method: &str,
    route: &str,
    content_type: &str,
    data: impl Into<Body>,
    expected: StatusCode,
) -> Value {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(route)
                .header("host", "127.0.0.1:8790")
                .header("content-type", content_type)
                .body(data.into())
                .unwrap(),
        )
        .await
        .unwrap();
    let actual = response.status();
    let body = to_bytes(response.into_body(), 128 * 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(actual, expected, "{}", String::from_utf8_lossy(&body));
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn bracket_upload_plan_save_simulate_and_post() {
    let directory = tempfile::tempdir().unwrap();
    let app = router(Some(directory.path().into())).unwrap();
    let part = json_request(
        &app,
        "POST",
        "/api/parts?filename=bracket.step",
        "application/step",
        BRACKET,
        StatusCode::OK,
    )
    .await;
    let id = part["part_id"].as_str().unwrap();
    assert_eq!(part["sha256"], id);
    assert_eq!(part["filename"], "bracket.step");
    let plan = json_request(
        &app,
        "POST",
        "/api/plan",
        "application/json",
        json!({"part_id": id}).to_string(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(plan["job"]["step"]["sha256"], id);
    assert_eq!(plan["job"]["step"]["filename"], "bracket.step");
    assert_eq!(plan["job"]["material"], "aluminum");
    assert_eq!(plan["job"]["machine"], "generic-vmc-linuxcnc");
    assert_eq!(
        plan["job"]["stock"],
        json!({
            "kind": "offsets",
            "min": [2.0, 2.0, 1.0],
            "max": [2.0, 2.0, 1.0],
        })
    );
    assert_eq!(plan["job"]["setups"][0]["side"], "top");
    assert_eq!(plan["job"]["postprocessor"], "linuxcnc");
    assert!(!plan["job"]["operations"].as_array().unwrap().is_empty());
    assert_eq!(plan["export"]["eligible"], true, "{}", plan["export"]);
    let job_route = format!("/api/jobs/{id}");
    json_request(
        &app,
        "PUT",
        &job_route,
        "application/json",
        plan["job"].to_string(),
        StatusCode::OK,
    )
    .await;
    let restarted = router(Some(directory.path().into())).unwrap();
    let saved = json_request(
        &restarted,
        "GET",
        &job_route,
        "application/json",
        Body::empty(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(saved, plan["job"]);

    let simulation = json_request(
        &app,
        "POST",
        "/api/simulate",
        "application/json",
        json!({"part_id": id, "job": saved}).to_string(),
        StatusCode::OK,
    )
    .await;
    assert!(!simulation["setups"].as_array().unwrap().is_empty());

    let posted = json_request(
        &app,
        "POST",
        "/api/post",
        "application/json",
        json!({"part_id": id, "options": {"line_numbers": true, "work_offset": "G55"}}).to_string(),
        StatusCode::OK,
    )
    .await;
    let file = &posted["files"][0];
    assert!(file["name"].as_str().unwrap().ends_with(".ngc"));
    let code = file["text"].as_str().unwrap();
    assert!(code.contains("G21") && code.contains("G55") && code.contains("M2"));
    assert!(code.lines().any(|line| line.starts_with('N')));
    assert!(posted["checks"][0]["checks"]["motions"].as_u64().unwrap() > 0);
}

#[tokio::test]
async fn local_catalog_and_embedded_assets() {
    let app = router(None).unwrap();
    let catalog = json_request(
        &app,
        "GET",
        "/api/catalog",
        "application/json",
        Body::empty(),
        StatusCode::OK,
    )
    .await;
    assert_eq!(catalog["postprocessors"][0]["id"], "linuxcnc");
    for path in [
        "/",
        "/app.js",
        "/vendor/three.module.js",
        "/vendor/controls/OrbitControls.js",
    ] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
    }
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/catalog")
                .header("host", "other.test")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}
