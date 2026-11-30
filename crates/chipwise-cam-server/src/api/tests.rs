use std::time::Duration;

use axum::{Router, body::Body, http::Request, routing::post};
use futures_util::FutureExt;
use tower::ServiceExt;

use super::{App, StatusCode, header, operation_preview, roughing_options};

#[tokio::test]
async fn busy_planner_preserves_validation_and_rechecks_queued_revision() {
    let app = App::open(None).unwrap();
    let job = app
        .create(
            "bracket.step",
            include_bytes!("../../../../cam/samples/bracket.step").to_vec(),
        )
        .unwrap();
    let (_, mut events) = job.subscribe().unwrap();
    tokio::time::timeout(Duration::from_secs(60), async {
        while job.lock().unwrap().verification.is_none() {
            events.recv().await.unwrap();
        }
    })
    .await
    .expect("bracket verification must finish before testing admission");
    let plan = job.lock().unwrap().require_plan().unwrap();
    let ops = &plan.job.operations;
    let rough = ops
        .iter()
        .find(|op| op.kind == "roughing" && op.enabled)
        .unwrap();
    let other = ops
        .iter()
        .find(|op| op.kind != "roughing" && op.enabled)
        .unwrap();
    let permit = app.comparison_permit().await.unwrap();
    let router = Router::new()
        .route(
            "/api/jobs/{id}/ops/{op}/roughing-options",
            post(roughing_options),
        )
        .route(
            "/api/jobs/{id}/ops/{op}/preview",
            post(operation_preview::preview),
        )
        .with_state(app);
    let compare = |op: &str| {
        router.clone().oneshot(
            Request::post(format!("/api/jobs/{}/ops/{op}/roughing-options", job.id))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::IF_MATCH, "1")
                .body(Body::from("{}"))
                .unwrap(),
        )
    };
    for (id, expected) in [
        ("missing-operation", StatusCode::NOT_FOUND),
        (other.id.as_str(), StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let response = compare(id)
            .now_or_never()
            .expect("validation must precede the planner queue")
            .unwrap();
        assert_eq!(response.status(), expected);
    }

    let mut queued = std::pin::pin!(compare(&rough.id));
    assert!(
        queued.as_mut().now_or_never().is_none(),
        "valid comparisons wait for a permit"
    );
    let mut preview = std::pin::pin!(
        router.clone().oneshot(
            Request::post(format!("/api/jobs/{}/ops/{}/preview", job.id, other.id))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::IF_MATCH, "1")
                .body(Body::from(r#"{"params":{"feed":911}}"#))
                .unwrap()
        )
    );
    assert!(
        preview.as_mut().now_or_never().is_none(),
        "operation preview waits behind active planning"
    );
    {
        let mut state = job.lock().unwrap();
        let draft = state.draft.clone();
        job.begin_revision(&mut state, draft, 2);
    }
    drop(permit);
    let response = queued
        .now_or_never()
        .expect("stale work must be rejected on admission")
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let stale = preview
        .now_or_never()
        .expect("queued operation preview must recheck its revision")
        .unwrap();
    assert_eq!(stale.status(), StatusCode::CONFLICT);
}
