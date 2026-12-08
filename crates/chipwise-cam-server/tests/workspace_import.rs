use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use chipwise_cam_server::{router, router_with_event_log};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};
use tower::ServiceExt;

const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");

async fn request(
    app: &Router,
    method: &str,
    path: &str,
    content_type: &str,
    body: impl Into<Body>,
    status: StatusCode,
) -> Vec<u8> {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header(header::HOST, "127.0.0.1:8737")
                .header(header::CONTENT_TYPE, content_type)
                .body(body.into())
                .unwrap(),
        )
        .await
        .unwrap();
    let actual = response.status();
    let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(actual, status, "{}", String::from_utf8_lossy(&bytes));
    bytes.to_vec()
}

async fn json_request(
    app: &Router,
    method: &str,
    path: &str,
    body: Value,
    status: StatusCode,
) -> Value {
    let bytes = request(
        app,
        method,
        path,
        "application/json",
        body.to_string(),
        status,
    )
    .await;
    serde_json::from_slice(&bytes).unwrap()
}

async fn upload(app: &Router, step: &[u8], saved: Option<&Value>, status: StatusCode) -> Value {
    let boundary = "chipwise-workspace-import";
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"uploaded.step\"\r\n\r\n",
    )
    .into_bytes();
    body.extend_from_slice(step);
    if let Some(saved) = saved {
        body.extend_from_slice(
            format!(
                "\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"saved\"\r\n\r\n{saved}"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let bytes = request(
        app,
        "POST",
        "/api/jobs",
        &format!("multipart/form-data; boundary={boundary}"),
        body,
        status,
    )
    .await;
    serde_json::from_slice(&bytes).unwrap()
}

fn route(accepted: &Value) -> String {
    format!("/api/jobs/{}", accepted["jobId"].as_str().unwrap())
}

async fn wait_for_plan(app: &Router, route: &str) -> Value {
    timeout(Duration::from_secs(60), async {
        loop {
            let job = json_request(app, "GET", route, Value::Null, StatusCode::OK).await;
            if !job["planRevision"].is_null() {
                return job;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("plan published")
}

async fn wait_for_verification(app: &Router, job: &str) -> Value {
    let route = format!("{job}/verify");
    timeout(Duration::from_secs(15), async {
        loop {
            let check = json_request(app, "GET", &route, Value::Null, StatusCode::OK).await;
            if check["current"] == true {
                return check;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("verification published")
}

fn plan_files(workspace: &Path) -> Vec<PathBuf> {
    fs::read_dir(workspace.join(".chipwise-cache/plans-v2"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "plan"))
        .collect()
}

fn event_rows(root: &Path, session: &str) -> Vec<Value> {
    fs::read_to_string(root.join(session).join("events.jsonl"))
        .unwrap()
        .split_inclusive('\n')
        .filter_map(|line| line.strip_suffix('\n'))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[tokio::test]
async fn event_log_records_generated_and_refused_plans_and_client_state() {
    let workspace = tempfile::tempdir().unwrap();
    let events = tempfile::tempdir().unwrap();
    let app = router_with_event_log(
        Some(workspace.path().to_owned()),
        Some(events.path().to_owned()),
    )
    .unwrap();
    let created = upload(&app, CUBE, None, StatusCode::ACCEPTED).await;
    assert_eq!(created["eventLogEnabled"], true);
    let id = created["jobId"].as_str().unwrap();
    let job = route(&created);
    let planned = wait_for_plan(&app, &job).await;
    let facing = planned["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == "facing")
        .unwrap();
    let op_route = format!("{job}/ops/{}", facing["id"].as_str().unwrap());
    let edit = json_request(
        &app,
        "PATCH",
        &op_route,
        json!({"rev":1, "name":"Private operation label", "params":{"floorZ":-0.00001}}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(edit["op"]["refusal"]["code"], "empty_region");
    assert_eq!(edit["job"]["planning"], false);
    assert_eq!(edit["job"]["planRevision"], 2);
    json_request(
        &app,
        "PATCH",
        &op_route,
        json!({"rev":1}),
        StatusCode::CONFLICT,
    )
    .await;

    let rows = event_rows(events.path(), id);
    for row in &rows {
        assert_eq!(row["version"], 1);
        assert_eq!(row["job_id"], id);
        assert_eq!(row["session_id"], id);
        assert!(row["ts_ms"].as_u64().is_some());
        assert!(!row.to_string().contains("Private operation label"));
    }
    let successful = rows
        .iter()
        .filter(|row| row["revision"] == 1)
        .collect::<Vec<_>>();
    let order = [
        "plan_requested",
        "plan_revision",
        "plan_queued",
        "plan_started",
        "op_generated",
        "plan_completed",
        "job_state",
    ];
    let mut observed = successful.iter();
    for event in order {
        assert!(observed.any(|row| row["event"] == event), "missing {event}");
    }
    assert!(rows.iter().any(|row| row["revision"] == 2
        && row["event"] == "op_refused"
        && row["reason"] == "empty_region"
        && row["stage"].is_string()
        && row["op_index"] == edit["op"]["n"]));
    assert!(rows.iter().any(|row| row["revision"] == 2
        && row["event"] == "job_state"
        && row["via"] == "edit"
        && row["planning"] == false));
    assert!(rows.iter().any(|row| row["revision"] == 2
        && row["event"] == "api_error"
        && row["route"] == "/api/jobs/{id}/ops/{op}"
        && row["status"] == 409));
    assert!(!workspace.path().join(id).exists());
}

#[tokio::test]
async fn event_log_endpoint_bounds_and_validates_client_batches() {
    let workspace = tempfile::tempdir().unwrap();
    let app = router_with_event_log(None, Some(workspace.path().to_owned())).unwrap();
    let created = upload(&app, CUBE, None, StatusCode::ACCEPTED).await;
    let id = created["jobId"].as_str().unwrap();
    let path = format!("{}/events", route(&created));
    let last_move = json!({
        "revision":1, "event":"seek_timeout", "seek_id":1, "target_time":12.5,
        "move_index":2, "move_total":3, "origin":"scrub", "elapsed_ms":3000,
    });
    let refusal = json!({"revision":1,"event":"refusal_shown","op_index":3});
    let pending = json!({
        "revision":1, "event":"stuck_pending", "state":"planning", "elapsed_ms":15000,
        "queued":false, "editing":false, "server_planning":true, "snapshot_revision":null,
    });
    let mut extra = refusal.clone();
    extra["xyz"] = json!([1, 2, 3]);
    let mut bad_revision = refusal.clone();
    bad_revision["revision"] = json!(2);
    let mut bad_move = last_move.clone();
    bad_move["move_index"] = json!(3);
    for invalid in [
        json!([]),
        json!(vec![refusal.clone(); 33]),
        json!([last_move, extra]),
        json!([bad_revision]),
        json!([bad_move]),
        json!([{"revision":1,"event":"plan_completed"}]),
    ] {
        request(
            &app,
            "POST",
            &path,
            "application/json",
            invalid.to_string(),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    request(
        &app,
        "POST",
        &path,
        "application/json",
        " ".repeat(16 * 1024 + 1),
        StatusCode::PAYLOAD_TOO_LARGE,
    )
    .await;
    assert!(
        event_rows(workspace.path(), id)
            .iter()
            .all(|row| row["source"] == "server")
    );
    request(
        &app,
        "POST",
        &path,
        "application/json",
        json!([last_move, refusal, pending]).to_string(),
        StatusCode::NO_CONTENT,
    )
    .await;
    let rows = event_rows(workspace.path(), id);
    assert_eq!(
        rows.iter().filter(|row| row["source"] == "client").count(),
        3
    );
    assert!(rows.iter().any(|row| row["source"] == "client"
        && row["event"] == "seek_timeout"
        && row["revision"] == 1
        && row["move_index"] == 2
        && row["move_total"] == 3));

    let lab_session = "271e8444-4988-44f2-bce5-6017325f11e3";
    let lab_seek = json!([{"event":"load_error","stage":"lab_case","status":404}]);
    request(
        &app,
        "POST",
        &format!("/api/lab/events/{lab_session}"),
        "application/json",
        lab_seek.to_string(),
        StatusCode::NO_CONTENT,
    )
    .await;
    let lab = event_rows(workspace.path(), &format!("lab-{lab_session}"));
    assert_eq!(lab[0]["event"], "load_error");
    assert!(lab[0]["job_id"].is_null());
    assert!(lab[0]["revision"].is_null());

    // Exhaust the client budget without writing many synthetic requests.
    fs::OpenOptions::new()
        .write(true)
        .open(workspace.path().join(id).join("events.jsonl"))
        .unwrap()
        .set_len(1024 * 1024)
        .unwrap();
    request(
        &app,
        "POST",
        &path,
        "application/json",
        json!([refusal]).to_string(),
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
}

#[tokio::test]
async fn importing_an_edited_step_again_offers_the_edited_job() {
    let workspace = tempfile::tempdir().unwrap();
    for root in [Some(workspace.path().to_owned()), None] {
        let app = router(root.clone()).unwrap();
        let first = upload(&app, CUBE, None, StatusCode::ACCEPTED).await;
        assert!(first["earlier"].is_null());
        let job = route(&first);
        wait_for_plan(&app, &job).await;
        let again = upload(&app, CUBE, None, StatusCode::ACCEPTED).await;
        assert!(again["earlier"].is_null(), "an unedited job is not offered");

        let edit = json_request(
            &app,
            "PATCH",
            &format!("{job}/settings"),
            json!({"rev":1, "coolant":"flood", "prefs":{"finishAllowance":{"walls":0.15}}}),
            StatusCode::OK,
        )
        .await;
        // A restarted server finds the edits in the workspace.
        let app = if root.is_some() {
            router(root).unwrap()
        } else {
            app
        };
        let created = upload(&app, CUBE, None, StatusCode::ACCEPTED).await;
        assert_eq!(created["earlier"]["jobId"], first["jobId"]);
        assert_eq!(created["earlier"]["rev"], edit["rev"]);
        let kept = wait_for_plan(&app, &job).await;
        assert_eq!(kept["settings"]["coolant"], "flood");
        assert_eq!(kept["settings"]["prefs"]["finishAllowance"]["walls"], 0.15);

        let saved = json_request(
            &app,
            "GET",
            &format!("{job}/file"),
            Value::Null,
            StatusCode::OK,
        )
        .await;
        let reopened = upload(&app, CUBE, Some(&saved), StatusCode::ACCEPTED).await;
        assert!(
            reopened["earlier"].is_null(),
            "a saved job keeps its own edits"
        );
    }
}

#[tokio::test]
async fn saved_contour_region_refuses_only_that_operation_on_restore_and_reopen() {
    let workspace = tempfile::tempdir().unwrap();
    let app = router(Some(workspace.path().to_owned())).unwrap();
    let job = route(&upload(&app, CUBE, None, StatusCode::ACCEPTED).await);
    let planned = wait_for_plan(&app, &job).await;
    let ops = planned["setups"][0]["ops"].as_array().unwrap();
    let contour = ops.iter().find(|op| op["kind"] == "contour").unwrap();
    let id = contour["id"].as_str().unwrap();
    let file = format!("{job}/file");
    let mut saved = json_request(&app, "GET", &file, Value::Null, StatusCode::OK).await;
    let bounds = json!({"minX":0, "maxX":10, "minY":0, "maxY":10});
    saved["ops"][id]["params"]["containment"] = bounds.clone();
    let restored = json_request(&app, "PUT", &file, saved.clone(), StatusCode::OK).await;

    // Older jobs can also store the region directly on the native operation.
    saved["ops"][id]["params"]
        .as_object_mut()
        .unwrap()
        .remove("containment");
    let native = saved["engine"]["operations"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|op| op["id"] == id)
        .unwrap();
    native["overrides"]["containment"] = bounds.clone();
    let reopened = json_request(
        &app,
        "POST",
        "/api/jobs",
        json!({"saved":saved}),
        StatusCode::ACCEPTED,
    )
    .await;
    let reopened = route(&reopened);
    for (route, job) in [
        (&job, restored["job"].clone()),
        (&reopened, wait_for_plan(&app, &reopened).await),
    ] {
        let ops = job["setups"][0]["ops"].as_array().unwrap();
        let refused = ops.iter().find(|op| op["id"] == id).unwrap();
        assert!(refused["refusal"].is_object());
        assert!(
            refused["reason"]
                .as_str()
                .unwrap()
                .contains("Contour containment")
        );
        assert_eq!(refused["params"]["containment"]["value"], bounds);
        assert!(
            ops.iter()
                .any(|op| op["kind"] == "facing" && op["status"] == "generated")
        );
        let path = format!("{route}/ops/{id}");
        json_request(
            &app,
            "POST",
            &format!("{path}/duplicate"),
            json!({}),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
        let cleared = json_request(
            &app,
            "PATCH",
            &path,
            json!({"reset":["containment"]}),
            StatusCode::OK,
        )
        .await;
        assert!(cleared["op"]["params"]["containment"].is_null());
        assert_eq!(cleared["op"]["status"], contour["status"]);
        wait_for_verification(&app, route).await;
    }
}

/// One invalid saved selection through every way a job is opened: the CLI
/// reader, a file restore, a reopened upload and a restarted server. Which
/// selections are invalid, in either layer of the file, is tested in
/// chipwise-cam's finish_selection and in the draft.
#[tokio::test]
async fn an_invalid_saved_finish_selection_is_a_local_refusal_on_every_open_path() {
    let workspace = tempfile::tempdir().unwrap();
    let open = || router(Some(workspace.path().to_owned())).unwrap();
    let app = open();
    let job = route(&upload(&app, CUBE, None, StatusCode::ACCEPTED).await);
    let file = format!("{job}/file");
    let baseline = wait_for_plan(&app, &job).await;
    let ops = baseline["setups"][0]["ops"].as_array().unwrap();
    let op_id = |kind: &str| {
        ops.iter().find(|op| op["kind"] == kind).unwrap()["id"]
            .as_str()
            .unwrap()
    };
    let (id, other_id) = (op_id("flatFinish"), op_id("facing"));
    // Only the two operations under check are planned from here on.
    let mut clean = json_request(&app, "GET", &file, Value::Null, StatusCode::OK).await;
    for op in clean["engine"]["operations"].as_array_mut().unwrap() {
        if op["id"] != id && op["id"] != other_id {
            op["enabled"] = false.into();
        }
    }
    let part = chipwise_cam::analyse_step(CUBE).unwrap();
    let fields = json!({"height":{"bottom":10,"top":1},"slopeMax":"steep"});
    let fields = fields.as_object().unwrap();
    let path = format!("{job}/ops/{id}");
    json_request(
        &app,
        "PATCH",
        &path,
        json!({"params":fields}),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;

    let mut saved = clean.clone();
    saved["ops"][id]["params"] = json!(fields);
    let check_file = |file: &Value, refused: bool| {
        let job =
            chipwise_cam_server::read_job_file(&part, &serde_json::to_vec(file).unwrap()).unwrap();
        let plan = chipwise_cam_server::plan_for_part(&part, "uploaded.step", job).unwrap();
        let op = plan
            .operation_outcomes
            .iter()
            .find(|op| op["id"] == id)
            .unwrap();
        assert_eq!(
            op["status"],
            if refused { "refused" } else { "planned" },
            "{op:?}"
        );
        if refused {
            assert_eq!(op["diagnostic"]["code"], "invalid_selection");
        }
        let has_path = |id: &str| {
            plan.programs
                .iter()
                .flat_map(|program| &program.toolpaths)
                .any(|path| path.op.0 == id)
        };
        assert_eq!(has_path(id), !refused);
        assert!(has_path(other_id));
    };
    check_file(&saved, true);

    let restored = json_request(&app, "PUT", &file, saved.clone(), StatusCode::OK).await;
    let reopened = route(
        &json_request(
            &app,
            "POST",
            "/api/jobs",
            json!({"saved":saved}),
            StatusCode::ACCEPTED,
        )
        .await,
    );
    let published = wait_for_plan(&app, &reopened).await;
    let check_view = |job: &Value| {
        let ops = job["setups"][0]["ops"].as_array().unwrap();
        let op = ops.iter().find(|op| op["id"] == id).unwrap();
        assert_eq!(op["status"], "refused", "{op}");
        assert_eq!(op["refusal"]["code"], "invalid_selection");
        let patch = &op["refusal"]["actions"][0]["patch"];
        for (key, value) in fields {
            assert_eq!(op["params"][key]["value"], *value);
            assert_eq!(op["params"][key]["valid"], false);
            assert!(patch["reset"].as_array().unwrap().contains(&json!(key)));
        }
        assert!(
            ops.iter()
                .any(|op| op["id"] == other_id && op["status"] == "generated")
        );
        patch.clone()
    };
    check_view(&published);
    // Load the already-persisted session by its original ID in a new server.
    let restarted = open();
    let loaded = wait_for_plan(&restarted, &reopened).await;
    for (server, path, snapshot) in [
        (&app, job.as_str(), &restored["job"]),
        (&restarted, reopened.as_str(), &loaded),
    ] {
        let patch = check_view(snapshot);
        let edit = format!("{path}/ops/{id}");
        json_request(
            server,
            "POST",
            &format!("{edit}/duplicate"),
            json!({}),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
        // Unrelated edits stay possible while the selection is refused.
        for (body, status) in [
            (json!({"name":"Renamed"}), "refused"),
            (json!({"enabled":false}), "disabled"),
            (json!({"enabled":true}), "refused"),
        ] {
            let edited = json_request(server, "PATCH", &edit, body, StatusCode::OK).await;
            assert_eq!(edited["op"]["status"], status, "{}", edited["op"]);
        }
        let cleared = json_request(server, "PATCH", &edit, patch, StatusCode::OK).await;
        assert_eq!(cleared["op"]["status"], "generated", "{}", cleared["op"]);
        for key in fields.keys() {
            assert_ne!(cleared["op"]["params"][key]["source"], "override");
        }
    }
    let repaired = json_request(&app, "GET", &file, Value::Null, StatusCode::OK).await;
    check_file(&repaired, false);
}

#[tokio::test]
async fn invalid_saved_finish_selections_are_local_refusals_on_every_open_path() {
    let workspace = tempfile::tempdir().unwrap();
    let open = || router(Some(workspace.path().to_owned())).unwrap();
    let app = open();
    let job = route(&upload(&app, CUBE, None, StatusCode::ACCEPTED).await);
    let file = format!("{job}/file");
    let baseline = wait_for_plan(&app, &job).await;
    let ops = baseline["setups"][0]["ops"].as_array().unwrap();
    let facing = ops.iter().find(|op| op["kind"] == "facing").unwrap()["id"]
        .as_str()
        .unwrap();
    let top = &ops.iter().find(|op| op["kind"] == "flatFinish").unwrap()["targets"]["faces"][0];
    let added = json_request(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({
            "setup":baseline["setups"][0]["id"], "kind":"parallel", "targets":{"faces":[top]},
            "toolId":"em6", "params":{"floorZ":-1.07}
        }),
        StatusCode::OK,
    )
    .await;
    let parallel = added["op"]["id"].as_str().unwrap();
    assert_eq!(added["op"]["status"], "generated");
    let clean = json_request(&app, "GET", &file, Value::Null, StatusCode::OK).await;
    let part = chipwise_cam::analyse_step(CUBE).unwrap();
    let boundary = json!({"source":{"kind":"silhouette"},"mode":"inside"});

    for (id, kind, fields) in [
        (parallel, "parallel", json!({"boundary":[]})),
        (facing, "facing", json!({"boundary":boundary})),
        (
            parallel,
            "parallel",
            json!({"boundary":boundary,"containment":{"minX":1,"maxX":6,"minY":2,"maxY":8}}),
        ),
        (
            parallel,
            "parallel",
            json!({"height":{"bottom":10,"top":1}}),
        ),
        (parallel, "parallel", json!({"avoid":{"name":"Side"}})),
        (parallel, "parallel", json!({"slopeMax":"steep"})),
        // These deserialize but cannot resolve against this part.
        (
            parallel,
            "parallel",
            json!({"avoid":[{"name":"Lost face","faces":["face-9999"]}], "slopeMin":-1}),
        ),
    ] {
        let other_id = if id == parallel { facing } else { parallel };
        let fields = fields.as_object().unwrap();
        let path = format!("{job}/ops/{id}");
        json_request(
            &app,
            "POST",
            &format!("{job}/ops"),
            json!({
                "kind":kind, "setup":baseline["setups"][0]["id"], "params":fields
            }),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
        json_request(
            &app,
            "PATCH",
            &path,
            json!({"params":fields}),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;

        for native_only in [false, true] {
            let mut saved = clean.clone();
            for (key, value) in fields {
                if native_only {
                    let op = saved["engine"]["operations"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|op| op["id"] == id)
                        .unwrap();
                    let key = if key == "slopeMax" {
                        "slope_to_deg"
                    } else {
                        key
                    };
                    op["overrides"][key] = value.clone();
                } else {
                    saved["ops"][id]["params"][key] = value.clone();
                }
            }
            let check_file = |file: &Value, refused: bool| {
                let job =
                    chipwise_cam_server::read_job_file(&part, &serde_json::to_vec(file).unwrap())
                        .unwrap();
                let plan = chipwise_cam_server::plan_for_part(&part, "uploaded.step", job).unwrap();
                let op = plan
                    .operation_outcomes
                    .iter()
                    .find(|op| op["id"] == id)
                    .unwrap();
                assert_eq!(
                    op["status"],
                    if refused { "refused" } else { "planned" },
                    "{op:?}"
                );
                if refused {
                    assert_eq!(op["diagnostic"]["code"], "invalid_selection");
                }
                let has_path = |id: &str| {
                    plan.programs
                        .iter()
                        .flat_map(|program| &program.toolpaths)
                        .any(|path| path.op.0 == id)
                };
                assert_eq!(has_path(id), !refused);
                assert!(has_path(other_id));
            };
            check_file(&saved, true);

            let restored = json_request(&app, "PUT", &file, saved.clone(), StatusCode::OK).await;
            let reopened = route(
                &json_request(
                    &app,
                    "POST",
                    "/api/jobs",
                    json!({"saved":saved}),
                    StatusCode::ACCEPTED,
                )
                .await,
            );
            let published = wait_for_plan(&app, &reopened).await;
            let check_view = |job: &Value| {
                let ops = job["setups"][0]["ops"].as_array().unwrap();
                let op = ops.iter().find(|op| op["id"] == id).unwrap();
                assert_eq!(op["status"], "refused", "{op}");
                assert_eq!(op["refusal"]["code"], "invalid_selection");
                let patch = &op["refusal"]["actions"][0]["patch"];
                for (key, value) in fields {
                    assert_eq!(op["params"][key]["value"], *value);
                    assert_eq!(op["params"][key]["valid"], false);
                    assert!(patch["reset"].as_array().unwrap().contains(&json!(key)));
                }
                assert!(
                    ops.iter()
                        .any(|op| op["id"] == other_id && op["status"] == "generated")
                );
                patch.clone()
            };
            check_view(&published);
            // Load the already-persisted session by its original ID in a new server.
            let restarted = open();
            let loaded = wait_for_plan(&restarted, &reopened).await;
            for (server, path, snapshot) in [
                (&app, job.as_str(), &restored["job"]),
                (&restarted, reopened.as_str(), &loaded),
            ] {
                let patch = check_view(snapshot);
                let edit = format!("{path}/ops/{id}");
                json_request(
                    server,
                    "POST",
                    &format!("{edit}/duplicate"),
                    json!({}),
                    StatusCode::UNPROCESSABLE_ENTITY,
                )
                .await;
                // Unrelated edits stay possible while the selection is refused.
                for (body, status) in [
                    (json!({"name":"Renamed"}), "refused"),
                    (json!({"enabled":false}), "disabled"),
                    (json!({"enabled":true}), "refused"),
                ] {
                    let edited = json_request(server, "PATCH", &edit, body, StatusCode::OK).await;
                    assert_eq!(edited["op"]["status"], status, "{}", edited["op"]);
                }
                let cleared = json_request(server, "PATCH", &edit, patch, StatusCode::OK).await;
                assert_eq!(cleared["op"]["status"], "generated", "{}", cleared["op"]);
                for key in fields.keys() {
                    assert_ne!(cleared["op"]["params"][key]["source"], "override");
                }
            }
            let repaired = json_request(&app, "GET", &file, Value::Null, StatusCode::OK).await;
            check_file(&repaired, false);
        }
    }
}

#[tokio::test]
async fn checked_plan_survives_restart_and_misses_for_changed_or_corrupt_input() {
    let workspace = tempfile::tempdir().unwrap();
    let new_app = || router(Some(workspace.path().to_owned())).unwrap();
    let app = new_app();
    let original = route(&upload(&app, CUBE, None, StatusCode::ACCEPTED).await);
    let original_check = wait_for_verification(&app, &original).await;
    let draft = json_request(
        &app,
        "GET",
        &format!("{original}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let plan_files_before = plan_files(workspace.path());
    let [path] = plan_files_before.as_slice() else {
        panic!("one checked plan: {plan_files_before:?}")
    };
    // A restart hit touches the file already on disk. A rebuild would atomically
    // replace it, leaving this handle's timestamp unchanged.
    let before = fs::File::open(path).unwrap();
    let marker = UNIX_EPOCH + Duration::from_secs(1_000_000);
    drop(app);
    for input in [None, Some(&draft)] {
        before.set_modified(marker).unwrap();
        let app = new_app();
        let created = if let Some(draft) = input {
            json_request(
                &app,
                "POST",
                "/api/jobs",
                json!({"saved":draft}),
                StatusCode::ACCEPTED,
            )
            .await
        } else {
            upload(&app, CUBE, None, StatusCode::ACCEPTED).await
        };
        let job = route(&created);
        assert_ne!(job, original);
        let check = wait_for_verification(&app, &job).await;
        assert_eq!(check["problems"], original_check["problems"]);
        if let Some(original_mesh) = original_check["deviationMesh"].as_str() {
            let mesh = check["deviationMesh"].as_str().unwrap();
            assert_eq!(
                mesh.strip_prefix(&job),
                original_mesh.strip_prefix(&original)
            );
        } else {
            assert!(check["deviationMesh"].is_null());
        }
        assert_eq!(check["programEmpty"], original_check["programEmpty"]);
        assert!(before.metadata().unwrap().modified().unwrap() > marker);
        assert_eq!(plan_files(workspace.path()), plan_files_before);
    }

    before.set_modified(marker).unwrap();
    let app = new_app();
    let mut changed = draft;
    changed["settings"]["stock"]["sides"] = json!(4.0);
    let job = route(
        &json_request(
            &app,
            "POST",
            "/api/jobs",
            json!({"saved":changed}),
            StatusCode::ACCEPTED,
        )
        .await,
    );
    assert_eq!(
        wait_for_plan(&app, &job).await["settings"]["stock"]["sides"],
        4.0
    );
    wait_for_verification(&app, &job).await;
    assert_eq!(before.metadata().unwrap().modified().unwrap(), marker);
    assert_eq!(plan_files(workspace.path()).len(), 2);
    drop(app);

    fs::write(path, b"corrupt checked plan").unwrap();
    let app = new_app();
    let repaired = route(&upload(&app, CUBE, None, StatusCode::ACCEPTED).await);
    assert_eq!(
        wait_for_verification(&app, &repaired).await["problems"],
        original_check["problems"]
    );
    assert!(fs::metadata(path).unwrap().len() > 32);
}

async fn get_mesh(app: &Router, route: &str) -> Vec<u8> {
    request(
        app,
        "GET",
        &format!("{route}/mesh"),
        "application/octet-stream",
        "",
        StatusCode::OK,
    )
    .await
}

#[tokio::test]
async fn workspace_reopens_portable_draft_and_reuses_step_analysis_and_mesh_after_restart() {
    let workspace = tempfile::tempdir().unwrap();
    let new_app = || router(Some(workspace.path().to_owned())).unwrap();
    let app = new_app();
    let original = route(&upload(&app, CUBE, None, StatusCode::ACCEPTED).await);
    wait_for_plan(&app, &original).await;
    let edited = json_request(
        &app,
        "PATCH",
        &format!("{original}/settings"),
        json!({"stock":{"sides":7.0}}),
        StatusCode::OK,
    )
    .await;
    let mesh = get_mesh(&app, &original).await;
    let saved = json_request(
        &app,
        "GET",
        &format!("{original}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let sha = saved["engine"]["step"]["sha256"].as_str().unwrap();
    let step_path = workspace.path().join(format!("{sha}.step"));
    let cache_path = workspace
        .path()
        .join(".chipwise-cache/parts-v1")
        .join(format!("{sha}.json"));
    let cache_modified = fs::metadata(&cache_path).unwrap().modified().unwrap();
    drop(app);

    let app = new_app();
    let reopen = |draft: &Value| json!({"saved":draft});
    let reopened = route(
        &json_request(
            &app,
            "POST",
            "/api/jobs",
            reopen(&saved),
            StatusCode::ACCEPTED,
        )
        .await,
    );
    assert_ne!(original, reopened);
    let planned = wait_for_plan(&app, &reopened).await;
    assert_eq!(planned["planRevision"], 1);
    assert_eq!(
        planned["settings"]["stock"],
        edited["job"]["settings"]["stock"]
    );
    assert_eq!(planned["file"], edited["job"]["file"]);
    assert_eq!(get_mesh(&app, &reopened).await, mesh);
    assert_eq!(
        fs::metadata(&cache_path).unwrap().modified().unwrap(),
        cache_modified
    );
    drop(app);

    let named_path = workspace.path().join("uploaded.step");
    fs::rename(&step_path, &named_path).unwrap();
    let app = new_app();
    let reopened = route(
        &json_request(
            &app,
            "POST",
            "/api/jobs",
            reopen(&saved),
            StatusCode::ACCEPTED,
        )
        .await,
    );
    assert_eq!(
        wait_for_plan(&app, &reopened).await["file"],
        planned["file"]
    );
    assert_eq!(fs::read(&step_path).unwrap(), CUBE);
    drop(app);

    fs::remove_file(&step_path).unwrap();
    fs::write(&named_path, "different STEP at the expected filename").unwrap();
    fs::write(&cache_path, "interrupted cache write").unwrap();
    let app = new_app();
    let missing = json_request(
        &app,
        "POST",
        "/api/jobs",
        reopen(&saved),
        StatusCode::NOT_FOUND,
    )
    .await;
    let expected = json!({"name":"uploaded.step","sha256":sha});
    assert_eq!(missing["details"]["file"], expected);
    let mismatch = upload(
        &app,
        b"wrong STEP",
        Some(&saved),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(mismatch["details"]["file"], expected);

    let recovered = route(&upload(&app, CUBE, Some(&saved), StatusCode::ACCEPTED).await);
    let planned = wait_for_plan(&app, &recovered).await;
    assert_eq!(
        planned["settings"]["stock"],
        edited["job"]["settings"]["stock"]
    );
    assert_eq!(get_mesh(&app, &recovered).await, mesh);
    assert_eq!(fs::read(&step_path).unwrap(), CUBE);
    let cache: Value = serde_json::from_slice(&fs::read(&cache_path).unwrap()).unwrap();
    assert_eq!(cache["sha256"], sha);
    assert!(cache["analysis"].is_object());
    assert!(cache["mesh"].is_object());
}

#[tokio::test]
async fn finishing_selection_survives_duplicate_undo_and_saved_job_reopen() {
    let workspace = tempfile::tempdir().unwrap();
    let app = router(Some(workspace.path().to_owned())).unwrap();
    let created = upload(&app, CUBE, None, StatusCode::ACCEPTED).await;
    let job = route(&created);
    let initial = wait_for_plan(&app, &job).await;
    let ops = initial["setups"][0]["ops"].as_array().unwrap();
    let flat = ops.iter().find(|op| op["kind"] == "flatFinish").unwrap();
    let top = &flat["targets"]["faces"][0];
    let faces = json_request(
        &app,
        "GET",
        &format!("{job}/features"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let features = faces.as_array().unwrap();
    let edges: Vec<_> = features
        .iter()
        .filter(|row| row["kind"] == "edge" && row["faces"].as_array().unwrap().contains(top))
        .map(|row| &row["id"])
        .collect();
    assert_eq!(edges.len(), 4);
    let avoid_face = features
        .iter()
        .find(|row| row["kind"] == "face" && row["id"] != *top)
        .unwrap()["id"]
        .clone();
    let params = json!({
        "boundary":{"source":{"kind":"edgeLoop","edges":edges},"mode":"inside","offset":0.1},
        "height":{"top":5,"bottom":-20},
        "avoid":[{"name":"Side","faces":[avoid_face],"clearance":0.1}]
    });
    let added = json_request(
        &app,
        "POST",
        &format!("{job}/ops"),
        json!({
            "setup":initial["setups"][0]["id"], "kind":"parallel",
            "targets":{"faces":[top]}, "toolId":"em6","params":params
        }),
        StatusCode::OK,
    )
    .await;
    let id = added["op"]["id"].as_str().unwrap();
    let check = |op: &Value| {
        for key in ["boundary", "height", "avoid"] {
            assert_eq!(op["params"][key]["source"], "override");
            assert_eq!(op["params"][key]["value"], params[key]);
        }
        assert_eq!(op["planFaces"], json!([top]));
    };
    check(&added["op"]);
    let copy = json_request(
        &app,
        "POST",
        &format!("{job}/ops/{id}/duplicate"),
        json!({}),
        StatusCode::OK,
    )
    .await;
    check(&copy["op"]);
    let path = format!("{job}/ops/{id}");
    for invalid in [
        json!({"boundary":[]}),
        json!({"height":{"bottom":5,"top":1}}),
    ] {
        json_request(
            &app,
            "PATCH",
            &path,
            json!({"params":invalid}),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    let cleared = json_request(
        &app,
        "PATCH",
        &path,
        json!({"reset":["boundary","avoid","height"]}),
        StatusCode::OK,
    )
    .await;
    assert!(cleared["op"]["params"]["boundary"]["value"].is_null());
    let undo = json_request(
        &app,
        "POST",
        "/api/undo",
        json!({"jobId":created["jobId"]}),
        StatusCode::OK,
    )
    .await;
    let original = undo["job"]["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == id)
        .unwrap();
    check(original);
    let mut file = json_request(
        &app,
        "GET",
        &format!("{job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    // A portable job may carry these values only on the native operation.
    // Reopen one copy in that form and the other with its workbench edit.
    let native = file["engine"]["operations"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|op| op["id"] == id)
        .unwrap();
    for (key, value) in params.as_object().unwrap() {
        native["overrides"][key] = value.clone();
    }
    file["ops"][id]["params"] = json!({});
    let reopened = json_request(
        &app,
        "POST",
        "/api/jobs",
        json!({"saved":file}),
        StatusCode::ACCEPTED,
    )
    .await;
    let route = route(&reopened);
    let restored = wait_for_plan(&app, &route).await;
    let ops = restored["setups"][0]["ops"].as_array().unwrap();
    for id in [&added["op"]["id"], &copy["op"]["id"]] {
        check(ops.iter().find(|op| op["id"] == *id).unwrap());
    }
    wait_for_verification(&app, &route).await;
}
