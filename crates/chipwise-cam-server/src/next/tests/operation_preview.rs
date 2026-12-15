//! Operation previews (#582): an operation edit made on a copy of the job,
//! applied as one revision and one undo step, or discarded. On the cube with
//! the stand-in facing planner unless a test needs a real plan.

use std::sync::{Arc, Condvar, Mutex};

use chipwise_cam::engine::spec::targets::FACING;

use super::coupon_jobs::{op, ops, verified};
use super::*;

/// The stand-in facing, held while the test keeps the gate shut.
struct Gated(Arc<(Mutex<bool>, Condvar)>);

impl NextPlanner for Gated {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        let (shut, opened) = &*self.0;
        let mut held = shut.lock().unwrap();
        while *held {
            held = opened.wait(held).unwrap();
        }
        drop(held);
        FacingPlanner.plan(input, chain)
    }
}

fn gate(shut: bool, gate: &(Mutex<bool>, Condvar)) {
    *gate.0.lock().unwrap() = shut;
    gate.1.notify_all();
}

fn server(workspace: Option<&std::path::Path>) -> (Arc<App>, Router, Arc<(Mutex<bool>, Condvar)>) {
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let mut registry = NextRegistry::default();
    registry.register(FACING, Gated(gate.clone()));
    let server = App::open_with_registry(workspace.map(Into::into), Some(registry)).unwrap();
    (server.clone(), crate::api::router_for(server), gate)
}

async fn send_with(
    app: &Router,
    method: &str,
    uri: &str,
    rev: Option<u64>,
    respond_async: bool,
    body: Value,
    status: StatusCode,
) -> Value {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(rev) = rev {
        request = request.header(header::IF_MATCH, format!("\"{rev}\""));
    }
    if respond_async {
        request = request.header("prefer", "respond-async");
    }
    let body = if body.is_null() {
        Body::empty()
    } else {
        request = request.header(header::CONTENT_TYPE, "application/json");
        Body::from(body.to_string())
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let actual = response.status();
    let bytes = to_bytes(response.into_body(), 64 * 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(
        actual,
        status,
        "{method} {uri}: {}",
        String::from_utf8_lossy(&bytes)
    );
    if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    }
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    rev: Option<u64>,
    body: Value,
    status: StatusCode,
) -> Value {
    send_with(app, method, uri, rev, false, body, status).await
}

/// The job once `rev` is planned.
async fn planned(app: &Router, job: &str, rev: u64) -> Value {
    timeout(Duration::from_secs(60), async {
        loop {
            let snapshot = send(app, "GET", job, None, Value::Null, StatusCode::OK).await;
            if snapshot["rev"] == rev && snapshot["planning"] == false {
                return snapshot;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{job} revision {rev} did not settle"))
}

/// Open a preview of `job` at `rev`: its route and the response.
async fn open(app: &Router, job: &str, rev: u64) -> (String, Value) {
    let opened = send(
        app,
        "POST",
        &format!("{job}/preview"),
        Some(rev),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(opened["rev"], rev, "{opened}");
    assert_eq!(opened["baseRev"], rev, "{opened}");
    assert_eq!(opened["job"]["preview"]["baseRev"], rev, "{opened}");
    let id = opened["jobId"].as_str().unwrap();
    assert_eq!(
        format!("/api/jobs/{}", opened["baseId"].as_str().unwrap()),
        job
    );
    (format!("/api/jobs/{id}"), opened)
}

fn id(route: &str) -> &str {
    route.rsplit('/').next().unwrap()
}

async fn apply(
    app: &Router,
    job: &str,
    base_rev: Option<u64>,
    preview: &str,
    preview_rev: u64,
    status: StatusCode,
) -> Value {
    send(
        app,
        "POST",
        &format!("{job}/preview/apply"),
        base_rev,
        json!({"jobId": id(preview), "rev": preview_rev}),
        status,
    )
    .await
}

fn facing(snapshot: &Value) -> String {
    ops(snapshot)
        .find(|op| op["kind"] == FACING)
        .expect("automatic facing operation")["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn geometry_group_overrides_stage_apply_and_reload_on_one_operation() {
    const STEPS: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/open-steps.step");
    let server = App::open_with_registry(None, None).unwrap();
    let app = crate::api::router_for(server.clone());
    let (job, initial) = create_job(&app, "open-steps.step", STEPS).await;
    let part = server
        .find(id(&job))
        .unwrap()
        .lock()
        .unwrap()
        .part
        .clone()
        .unwrap();
    let flat_faces: Vec<_> = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|face| {
            face["kind"] == "plane"
                && face["centroid"][2]
                    .as_f64()
                    .is_some_and(|z| [9.7, 6.25].iter().any(|shelf| (z - shelf).abs() < 1e-8))
                && face["direction"][2].as_f64().is_some_and(|z| z > 0.999)
        })
        .filter_map(|face| face["id"].as_u64())
        .collect();
    assert_eq!(flat_faces.len(), 2, "{flat_faces:?}");
    let added = call(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({"rev":initial["rev"],"kind":"flatFinish","setup":"top",
            "toolId":"em6","targets":{"faces":flat_faces},"params":{"leaveFloors":0.2}}),
        StatusCode::OK,
    )
    .await;
    let operation = added["op"]["id"].as_str().unwrap();
    let base_rev = added["rev"].as_u64().unwrap();
    let original = planned(&app, &job, base_rev).await;
    let base = op(&original, operation);
    let groups = base["geometryGroups"].as_array().unwrap();
    assert_eq!(groups.len(), 2, "{base}");
    for face in &flat_faces {
        assert!(
            groups
                .iter()
                .any(|group| group["selector"]["faces"] == json!([face])),
            "{groups:?}"
        );
    }
    let selected = &groups[0]["selector"];
    let sibling = &groups[1]["selector"];
    let pins = json!([{"selector":selected,"params":{"additionalAxialStock":0.2}}]);
    let (preview, _) = open(&app, &job, base_rev).await;
    let route = format!("{preview}/ops/{operation}");
    for (revision, patch, status) in [
        (
            None,
            json!({"groupOverrides":pins}),
            StatusCode::PRECONDITION_REQUIRED,
        ),
        (
            Some(base_rev - 1),
            json!({"groupOverrides":pins}),
            StatusCode::CONFLICT,
        ),
        (
            Some(base_rev),
            json!({"groupOverrides":pins,"targets":{"faces":sibling["faces"]}}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            Some(base_rev),
            json!({"groupOverrides":[{"selector":{"faces":[1234567]},"params":{"additionalAxialStock":0.0}}]}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            Some(base_rev),
            json!({"groupOverrides":[pins[0], pins[0]]}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            Some(base_rev),
            json!({"groupOverrides":[pins[0],{"selector":sibling,"params":{"feed":55}}]}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            Some(base_rev),
            json!({"groupOverrides":[{"selector":selected,"params":{"additionalAxialStock":-0.21}}]}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            Some(base_rev),
            json!({"groupOverrides":[{"selector":selected,"params":{"additionalAxialStock":null}}]}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        send(&app, "PATCH", &route, revision, patch, status).await;
    }
    let edited = send(
        &app,
        "PATCH",
        &route,
        Some(base_rev),
        json!({"groupOverrides":pins}),
        StatusCode::OK,
    )
    .await;
    let preview_rev = edited["rev"].as_u64().unwrap();
    let previewed = planned(&app, &preview, preview_rev).await;
    let edited = op(&previewed, operation);
    assert_eq!(edited["groupOverrides"], pins);
    assert_eq!(edited["params"]["leaveFloors"]["value"], 0.2);
    assert_eq!(
        edited["geometryGroups"][0]["inherited"]["additionalAxialStock"],
        0.2
    );
    assert_eq!(
        edited["geometryGroups"][0]["params"]["additionalAxialStock"],
        0.4
    );
    assert_eq!(
        edited["geometryGroups"][1]["params"]["additionalAxialStock"],
        0.2
    );

    let applied = apply(
        &app,
        &job,
        Some(base_rev),
        &preview,
        preview_rev,
        StatusCode::OK,
    )
    .await;
    assert_eq!(applied["rev"], base_rev + 1);
    let applied = planned(&app, &job, base_rev + 1).await;
    assert_eq!(op(&applied, operation)["groupOverrides"], pins);
    assert_eq!(ops(&applied).count(), ops(&original).count());
    for (action, revision, expected) in [
        ("undo", base_rev + 1, json!([])),
        ("redo", base_rev + 2, pins.clone()),
    ] {
        call(
            &app,
            "POST",
            &format!("/api/{action}"),
            json!({"jobId":id(&job),"rev":revision}),
            StatusCode::OK,
        )
        .await;
        assert_eq!(
            op(&planned(&app, &job, revision + 1).await, operation)["groupOverrides"],
            expected
        );
    }

    let saved = call(
        &app,
        "GET",
        &format!("{job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let (reopened, loaded) = upload(&app, "open-steps.step", STEPS, Some(&saved)).await;
    assert_eq!(op(&loaded, operation)["groupOverrides"], pins);
    assert_eq!(
        op(&loaded, operation)["geometryGroups"][0]["params"]["additionalAxialStock"],
        0.4
    );
    let route = format!("{reopened}/ops/{operation}");
    let parent = call(
        &app,
        "PATCH",
        &route,
        json!({"rev":loaded["rev"],"params":{"leaveFloors":0.35}}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(parent["op"]["groupOverrides"], pins);
    assert_eq!(
        parent["op"]["geometryGroups"][0]["params"]["additionalAxialStock"],
        0.55
    );
    assert_eq!(
        parent["op"]["geometryGroups"][1]["params"]["additionalAxialStock"],
        0.35
    );
    let retargeted = call(
        &app,
        "PATCH",
        &route,
        json!({"rev":parent["rev"],"targets":{"faces":sibling["faces"]}}),
        StatusCode::OK,
    )
    .await;
    let retargeted = planned(&app, &reopened, retargeted["rev"].as_u64().unwrap()).await;
    assert_eq!(op(&retargeted, operation)["groupOverrides"], pins);
    assert_eq!(op(&retargeted, operation)["status"], "refused");
    let cleared = call(
        &app,
        "PATCH",
        &route,
        json!({"rev":retargeted["rev"],"groupOverrides":[]}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(cleared["op"]["groupOverrides"], json!([]));
}

#[tokio::test]
async fn a_preview_applies_as_one_revision_and_one_undo_and_is_never_saved() {
    let workspace = tempfile::tempdir().unwrap();
    let (server, app, _) = server(Some(workspace.path()));
    let (job, initial) = create_job(&app, "test-cube.step", CUBE).await;
    let facing = facing(&initial);
    let original = op(&initial, &facing).clone();

    // Opening names the revision the page saw.
    let route = format!("{job}/preview");
    send(
        &app,
        "POST",
        &route,
        None,
        Value::Null,
        StatusCode::PRECONDITION_REQUIRED,
    )
    .await;
    send(
        &app,
        "POST",
        &route,
        Some(2),
        Value::Null,
        StatusCode::CONFLICT,
    )
    .await;
    let (preview, opened) = open(&app, &job, 1).await;
    // It starts from the job's published plan: nothing is planned again.
    assert_eq!(opened["job"]["planning"], false);
    assert_eq!(op(&opened["job"], &facing)["status"], original["status"]);

    // Two edits in the preview; the job does not change.
    let op_route = format!("{preview}/ops/{facing}");
    let renamed = send(
        &app,
        "PATCH",
        &op_route,
        Some(1),
        json!({"name": "Preview pass"}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(renamed["rev"], 2);
    send(
        &app,
        "PATCH",
        &op_route,
        Some(2),
        json!({"enabled": false}),
        StatusCode::OK,
    )
    .await;
    let previewed = planned(&app, &preview, 3).await;
    assert_eq!(op(&previewed, &facing)["name"], "Preview pass");
    assert_eq!(op(&previewed, &facing)["enabled"], false);
    let base = send(&app, "GET", &job, None, Value::Null, StatusCode::OK).await;
    assert_eq!(base["rev"], 1);
    assert_eq!(op(&base, &facing)["name"], original["name"]);
    assert!(base["preview"].is_null());

    // A preview edits operations only, and is never posted or exported.
    for (method, tail, body) in [
        ("PATCH", "/settings", json!({"coolant": "flood"})),
        ("PUT", "/fixtures", json!({"items": []})),
        ("POST", "/setups", json!({"side": "bottom"})),
        (
            "POST",
            "/commands",
            json!({"commands": [{"action": "settings", "body": {"coolant": "flood"}}]}),
        ),
        ("POST", "/post", json!({})),
    ] {
        send(
            &app,
            method,
            &format!("{preview}{tail}"),
            Some(3),
            body,
            StatusCode::CONFLICT,
        )
        .await;
    }
    for tail in ["/file", "/setup-sheet.json", "/summary.txt"] {
        send(
            &app,
            "GET",
            &format!("{preview}{tail}"),
            None,
            Value::Null,
            StatusCode::CONFLICT,
        )
        .await;
    }
    // Nothing of it is saved or listed.
    assert!(
        !workspace
            .path()
            .join(format!("{}.job.json", id(&preview)))
            .exists()
    );
    let recent = send(&app, "GET", "/api/jobs", None, Value::Null, StatusCode::OK).await;
    assert!(
        recent
            .as_array()
            .unwrap()
            .iter()
            .all(|job| job["jobId"] != id(&preview)),
        "{recent}"
    );

    // Applying needs the preview's latest revision, on the job's revision it
    // was opened at.
    apply(
        &app,
        &job,
        None,
        &preview,
        3,
        StatusCode::PRECONDITION_REQUIRED,
    )
    .await;
    let stale = apply(&app, &job, Some(1), &preview, 2, StatusCode::CONFLICT).await;
    assert_eq!(stale["details"]["previewRev"], 3, "{stale}");
    let stale = apply(&app, &job, Some(2), &preview, 3, StatusCode::CONFLICT).await;
    assert_eq!(stale["details"]["rev"], 1, "{stale}");
    let applied = apply(&app, &job, Some(1), &preview, 3, StatusCode::OK).await;
    assert_eq!(applied["rev"], 2);
    assert!(applied["changed"].is_object(), "{applied}");
    assert_eq!(applied["job"]["history"]["undo"], "Edit operation");
    let base = planned(&app, &job, 2).await;
    assert_eq!(op(&base, &facing)["name"], "Preview pass");
    assert_eq!(op(&base, &facing)["enabled"], false);
    // The applied preview is gone; the job is saved at its new revision.
    send(
        &app,
        "GET",
        &preview,
        None,
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    apply(&app, &job, Some(2), &preview, 3, StatusCode::NOT_FOUND).await;
    let saved: Value = serde_json::from_slice(
        &std::fs::read(workspace.path().join(format!("{}.job.json", id(&job)))).unwrap(),
    )
    .unwrap();
    assert_eq!(saved["rev"], 2);
    assert!(server.known_job(id(&preview)).is_none());

    // One undo takes back every edit made in the preview.
    let undone = send(
        &app,
        "POST",
        "/api/undo",
        None,
        json!({"jobId": id(&job), "rev": 2}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(undone["rev"], 3);
    let base = planned(&app, &job, 3).await;
    assert_eq!(op(&base, &facing)["name"], original["name"]);
    assert_eq!(op(&base, &facing)["enabled"], original["enabled"]);
    assert_eq!(base["history"]["redo"], "Edit operation");
}

#[tokio::test]
async fn previews_never_overwrite_another_edit_and_stay_recoverable() {
    let (server, app, _) = server(None);
    let (job, initial) = create_job(&app, "test-cube.step", CUBE).await;
    let facing = facing(&initial);
    let (first, _) = open(&app, &job, 1).await;
    let (second, _) = open(&app, &job, 1).await;
    for (preview, name) in [(&first, "First"), (&second, "Second")] {
        send(
            &app,
            "PATCH",
            &format!("{preview}/ops/{facing}"),
            Some(1),
            json!({"name": name}),
            StatusCode::OK,
        )
        .await;
    }
    apply(&app, &job, Some(1), &first, 2, StatusCode::OK).await;

    // The second was opened on revision 1: applying it would undo the first.
    let refused = apply(&app, &job, Some(2), &second, 2, StatusCode::CONFLICT).await;
    assert_eq!(refused["details"]["rev"], 2, "{refused}");
    apply(&app, &job, Some(1), &second, 2, StatusCode::CONFLICT).await;
    // The refused preview stays as it was, to read or discard.
    let kept = planned(&app, &second, 2).await;
    assert_eq!(op(&kept, &facing)["name"], "Second");

    // An edit of the job itself leaves a preview stale too.
    let (third, _) = open(&app, &job, 2).await;
    for (rev, name) in [(2, "Third"), (3, "Third again")] {
        send(
            &app,
            "PATCH",
            &format!("{third}/ops/{facing}"),
            Some(rev),
            json!({"name": name}),
            StatusCode::OK,
        )
        .await;
    }
    send(
        &app,
        "PATCH",
        &format!("{job}/ops/{facing}"),
        Some(2),
        json!({"name": "Direct"}),
        StatusCode::OK,
    )
    .await;
    apply(&app, &job, Some(3), &third, 4, StatusCode::CONFLICT).await;

    // A preview is of its own job only, and is not previewed in turn.
    let (other, _) = create_job(&app, "other-cube.step", CUBE).await;
    let (elsewhere, _) = open(&app, &other, 1).await;
    let crossed = apply(&app, &job, Some(3), &elsewhere, 1, StatusCode::CONFLICT).await;
    assert!(
        crossed["error"].as_str().unwrap().contains("another job"),
        "{crossed}"
    );
    apply(&app, &job, Some(3), &other, 1, StatusCode::NOT_FOUND).await;
    // Every refusal over which kind of job a route was given is a conflict.
    let nested = send(
        &app,
        "POST",
        &format!("{third}/preview"),
        Some(4),
        Value::Null,
        StatusCode::CONFLICT,
    )
    .await;
    assert!(
        nested["error"]
            .as_str()
            .unwrap()
            .contains("cannot be previewed"),
        "{nested}"
    );
    let onto_preview = apply(&app, &third, Some(4), &second, 2, StatusCode::CONFLICT).await;
    assert!(
        onto_preview["error"]
            .as_str()
            .unwrap()
            .contains("applied to its job"),
        "{onto_preview}"
    );

    // An edited preview, here the latest revision of the STEP, is never
    // offered as earlier edits of it.
    let sha = server
        .known_job(id(&job))
        .unwrap()
        .lock()
        .unwrap()
        .draft
        .engine
        .step
        .sha256
        .clone();
    let earlier = server
        .earlier_edits(&sha, "none")
        .expect("the job's own edits");
    assert_eq!(earlier["jobId"], id(&job));

    // Discarding drops a preview and leaves the job as it is.
    send(
        &app,
        "DELETE",
        &format!("{second}/preview"),
        None,
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    send(
        &app,
        "GET",
        &second,
        None,
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    send(
        &app,
        "DELETE",
        &format!("{second}/preview"),
        None,
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
    let kept = send(
        &app,
        "DELETE",
        &format!("{job}/preview"),
        None,
        Value::Null,
        StatusCode::CONFLICT,
    )
    .await;
    assert!(
        kept["error"].as_str().unwrap().contains("Only a preview"),
        "{kept}"
    );
    let base = planned(&app, &job, 3).await;
    assert_eq!(op(&base, &facing)["name"], "Direct");

    // A preview with nothing changed closes without a revision.
    let (unchanged, _) = open(&app, &job, 3).await;
    let closed = apply(&app, &job, Some(3), &unchanged, 3, StatusCode::OK).await;
    assert_eq!(closed["rev"], 3);
    assert!(closed["changed"].is_null(), "{closed}");
    assert_eq!(closed["job"]["history"]["undo"], "Edit operation");
    send(
        &app,
        "GET",
        &unchanged,
        None,
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;
}

/// The replays of job `route` at `rev`, once they are made.
async fn replays(
    server: &App,
    route: &str,
    rev: u64,
) -> std::sync::Weak<crate::simulation::Simulations> {
    timeout(Duration::from_secs(60), async {
        loop {
            if let Some(replays) = server.replayed(id(route), rev) {
                return Arc::downgrade(&replays);
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{route} revision {rev} was not played"))
}

/// Discarded after edits that each played again, more than the replays
/// kept for recent revisions, a preview shows the job on the replays it
/// had: the job is not played or replayed again.
#[tokio::test]
async fn a_discarded_preview_leaves_the_job_its_replays() {
    let (server, app, _) = server(None);
    let (job, initial) = create_job(&app, "test-cube.step", CUBE).await;
    let facing = facing(&initial);
    let kept = replays(&server, &job, 1).await;
    // Its check done, nothing but the kept replays holds them.
    timeout(Duration::from_secs(60), async {
        loop {
            let snapshot = send(&app, "GET", &job, None, Value::Null, StatusCode::OK).await;
            let check = &snapshot["verification"];
            if check["current"] == true || check["error"].is_string() {
                return;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the job was checked");
    let (preview, _) = open(&app, &job, 1).await;
    for rev in 1..4 {
        send(
            &app,
            "PATCH",
            &format!("{preview}/ops/{facing}"),
            Some(rev),
            json!({"name": format!("Preview {rev}")}),
            StatusCode::OK,
        )
        .await;
        replays(&server, &preview, rev + 1).await;
    }
    send(
        &app,
        "DELETE",
        &format!("{preview}/preview"),
        None,
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;
    let again = server
        .replayed(id(&job), 1)
        .expect("the job's replays are kept");
    assert!(std::sync::Weak::ptr_eq(&kept, &Arc::downgrade(&again)));
}

/// A job still planning hands its draft to the preview, which plans it; a
/// preview still planning is applied as its draft, which the job plans.
#[tokio::test(flavor = "multi_thread")]
async fn a_preview_opened_or_applied_mid_plan_carries_its_draft() {
    let (_, app, held) = server(None);
    let (job, initial) = create_job(&app, "test-cube.step", CUBE).await;
    let facing = facing(&initial);
    let setup = initial["setups"][0]["id"].as_str().unwrap().to_owned();
    let facings = |snapshot: &Value| -> Vec<Value> {
        ops(snapshot)
            .filter(|op| op["kind"] == FACING)
            .cloned()
            .collect()
    };
    let count = facings(&initial).len();

    gate(true, &held);
    let route = format!("{job}/ops/{facing}");
    send_with(
        &app,
        "PATCH",
        &route,
        Some(1),
        true,
        json!({"name": "Renamed"}),
        StatusCode::OK,
    )
    .await;
    let (preview, opened) = open(&app, &job, 2).await;
    assert_eq!(opened["job"]["planning"], true);
    let added = send_with(
        &app,
        "POST",
        &format!("{preview}/commands"),
        Some(2),
        true,
        json!({"commands": [{"action": "add", "body": {"kind": FACING, "setup": setup, "toolId": "T31", "after": facing, "targets": {"filter": "allTopFaces"}}}]}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(added["rev"], 3);
    let applied = send_with(
        &app,
        "POST",
        &format!("{job}/preview/apply"),
        Some(2),
        true,
        json!({"jobId": id(&preview), "rev": 3}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(applied["rev"], 3);
    gate(false, &held);

    let base = planned(&app, &job, 3).await;
    assert_eq!(facings(&base).len(), count + 1);
    assert_eq!(op(&base, &facing)["name"], "Renamed");
    assert!(
        facings(&base).iter().all(|op| op["status"] == "generated"),
        "{}",
        base["setups"]
    );
    send(
        &app,
        "GET",
        &preview,
        None,
        Value::Null,
        StatusCode::NOT_FOUND,
    )
    .await;

    // Undo takes back the preview's addition, not the edit before it.
    send(
        &app,
        "POST",
        "/api/undo",
        None,
        json!({"jobId": id(&job), "rev": 3}),
        StatusCode::OK,
    )
    .await;
    let base = planned(&app, &job, 4).await;
    assert_eq!(facings(&base).len(), count);
    assert_eq!(op(&base, &facing)["name"], "Renamed");
}

/// A preview of an edit that changes the toolpath plans and verifies its own
/// result while the job keeps its own. Applied, the job publishes that same
/// plan with that verification, planned and checked once. A rename, which no
/// toolpath reads, keeps the plan it had; a feed edit plans nothing again
/// and writes the new rate into the cuts. An edit of the job itself is
/// planned and verified anew. Plan reuse needs the application planner,
/// which the stand-in registry turns off.
#[tokio::test]
async fn an_applied_settled_preview_keeps_its_plan_and_verification() {
    if !chipwise_cam::traces::reuse_enabled() {
        return;
    }
    let server = App::open(None, None, Some("off".into())).unwrap();
    let app = crate::api::router_for(server.clone());
    let plan = |route: &str| {
        server
            .known_job(id(route))
            .unwrap()
            .lock()
            .unwrap()
            .plan
            .clone()
            .unwrap()
    };
    let seconds = |snapshot: &Value, id: &str| op(snapshot, id)["time"].as_f64().unwrap();
    let (job, initial) = create_job(&app, "test-cube.step", CUBE).await;
    let facing = facing(&initial);
    verified(&app, &job, 1).await;
    let before = send(&app, "GET", &job, None, Value::Null, StatusCode::OK).await;
    let job_plan = plan(&job);
    let params = &op(&initial, &facing)["params"];
    let feed = params["feed"]["value"].as_f64().expect("a calculated feed");
    let stepover = params["stepover"]["value"]
        .as_f64()
        .expect("a facing stepover");

    // The preview opens on the job's plan and its finished check.
    let (renamed, opened) = open(&app, &job, 1).await;
    assert!(Arc::ptr_eq(&job_plan, &plan(&renamed)));
    assert_eq!(opened["job"]["verification"]["current"], true, "{opened}");
    send(
        &app,
        "PATCH",
        &format!("{renamed}/ops/{facing}"),
        Some(1),
        json!({"name": "Renamed"}),
        StatusCode::OK,
    )
    .await;
    assert!(Arc::ptr_eq(&job_plan, &plan(&renamed)));
    // A feed edit plans nothing again. Facing reads the feed only to write
    // it into its cuts, so its plan is taken with the new rate written in;
    // the stock it leaves, and every later toolpath, are as they were.
    let slower = feed * 0.9;
    send(
        &app,
        "PATCH",
        &format!("{renamed}/ops/{facing}"),
        Some(2),
        json!({"params": {"feed": slower}}),
        StatusCode::OK,
    )
    .await;
    planned(&app, &renamed, 3).await;
    let fed = plan(&renamed);
    let made: Vec<_> = fed
        .operation_outcomes
        .iter()
        .filter(|outcome| {
            outcome.planning.is_some_and(|planning| {
                planning.source == chipwise_cam::OperationPlanningSource::Planned
            })
        })
        .map(|outcome| outcome["id"].clone())
        .collect();
    assert!(made.is_empty(), "planned again: {made:?}");
    // Each toolpath by operation, with its setup.
    let paths = |plan: &chipwise_cam::Planned| {
        let mut paths = std::collections::BTreeMap::new();
        for program in &plan.programs {
            for path in program.toolpaths.iter() {
                paths.insert(path.op.0.clone(), (program.setup.clone(), path.clone()));
            }
        }
        paths
    };
    let (job_paths, fed_paths) = (paths(&*job_plan), paths(&*fed));
    assert!(
        job_paths.keys().eq(fed_paths.keys()),
        "{:?} then {:?}",
        job_paths.keys(),
        fed_paths.keys()
    );
    let setup = &fed_paths[&facing].0;
    assert!(
        fed_paths
            .iter()
            .any(|(id, (other, _))| *id != facing && other == setup),
        "facing's setup has another toolpath"
    );
    for (id, (_, path)) in &fed_paths {
        if *id != facing {
            assert!(*path == job_paths[id].1, "{id} changed");
        }
    }
    // Facing's moves are where they were. Each cut was at the calculated
    // feed, which the job shows to the whole mm/min, and is now at the
    // feed sent, as sent.
    let moves = |path: &chipwise_toolpath::Toolpath| -> Vec<chipwise_toolpath::Move> {
        path.spans
            .iter()
            .flat_map(|span| match span {
                chipwise_toolpath::Span::ConstantAxis { moves, .. } => moves.clone(),
                _ => Vec::new(),
            })
            .collect()
    };
    let (was, now) = (moves(&job_paths[&facing].1), moves(&fed_paths[&facing].1));
    assert_eq!(was.len(), now.len());
    let mut cuts = 0;
    for (a, b) in was.iter().zip(&now) {
        assert!(a.curve == b.curve && a.kind == b.kind);
        if a.kind != chipwise_toolpath::MoveKind::Cut {
            continue;
        }
        cuts += 1;
        match (&a.feed, &b.feed) {
            (chipwise_toolpath::Feed::PerMinute(a), chipwise_toolpath::Feed::PerMinute(b)) => {
                assert!(
                    a.round() == feed && (b - slower).abs() <= 1e-9 * slower,
                    "cut at {a} then {b}: shown {feed}, sent {slower}"
                )
            }
            feeds => panic!("cut feeds {feeds:?}"),
        }
    }
    assert!(cuts > 0, "facing cuts");
    send(
        &app,
        "DELETE",
        &format!("{renamed}/preview"),
        None,
        Value::Null,
        StatusCode::NO_CONTENT,
    )
    .await;

    // Half the feed and stepover: a longer cut, planned in the preview alone.
    let (preview, _) = open(&app, &job, 1).await;
    send(
        &app,
        "PATCH",
        &format!("{preview}/ops/{facing}"),
        Some(1),
        json!({"params": {"feed": feed / 2., "stepover": stepover / 2.}}),
        StatusCode::OK,
    )
    .await;
    let previewed = planned(&app, &preview, 2).await;
    let checked = verified(&app, &preview, 2).await;
    let previewed_plan = plan(&preview);
    assert!(!Arc::ptr_eq(&previewed_plan, &job_plan));
    assert!(
        seconds(&previewed, &facing) > seconds(&before, &facing),
        "{} then {}",
        op(&before, &facing),
        op(&previewed, &facing)
    );
    let unchanged = send(&app, "GET", &job, None, Value::Null, StatusCode::OK).await;
    assert_eq!(unchanged["rev"], 1);
    assert_eq!(seconds(&unchanged, &facing), seconds(&before, &facing));
    assert!(Arc::ptr_eq(&plan(&job), &job_plan));

    let applied = apply(&app, &job, Some(1), &preview, 2, StatusCode::OK).await;
    let applied = &applied["job"];
    assert_eq!(applied["planning"], false);
    assert_eq!(applied["planRevision"], 2);
    assert_eq!(seconds(applied, &facing), seconds(&previewed, &facing));
    for param in ["feed", "stepover"] {
        let value = &op(applied, &facing)["params"][param];
        assert_eq!(value, &op(&previewed, &facing)["params"][param]);
        assert_eq!(value["source"], "override", "{value}");
        assert_ne!(value["value"], params[param]["value"], "{value}");
    }
    assert!(
        Arc::ptr_eq(&plan(&job), &previewed_plan),
        "the applied preview was planned again"
    );
    assert_eq!(applied["verification"]["current"], true, "{applied}");
    let report = send(
        &app,
        "GET",
        &format!("{job}/verify"),
        None,
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(report["rev"], 2);
    assert_eq!(report["current"], true);
    assert_eq!(report["problems"], checked["problems"]);
    if let Some(mesh) = report["deviationMesh"].as_str() {
        assert_eq!(mesh, format!("{job}/verify/stock?rev=2"));
    }

    let edited = send(
        &app,
        "PATCH",
        &format!("{job}/ops/{facing}"),
        Some(2),
        json!({"reset": ["feed", "stepover"]}),
        StatusCode::OK,
    )
    .await;
    assert!(!Arc::ptr_eq(&plan(&job), &previewed_plan));
    assert_eq!(seconds(&edited["job"], &facing), seconds(&before, &facing));
    assert_eq!(edited["job"]["verification"]["current"], false);
}
