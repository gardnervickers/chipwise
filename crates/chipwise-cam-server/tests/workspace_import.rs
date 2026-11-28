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
use chipwise_cam_server::router;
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
    timeout(Duration::from_secs(15), async {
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
    fs::read_dir(workspace.join(".chipwise-cache/plans-v1"))
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "plan"))
        .collect()
}

async fn wait_for_plan_files(workspace: &Path, count: usize) -> Vec<PathBuf> {
    timeout(Duration::from_secs(15), async {
        loop {
            let files = plan_files(workspace);
            if files.len() == count {
                return files;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("checked plan cache filled")
}

#[tokio::test]
async fn recent_workspace_jobs_restore_by_step_fingerprint_after_restart() {
    let workspace = tempfile::tempdir().unwrap();
    let new_app = || router(Some(workspace.path().to_owned())).unwrap();
    let app = new_app();
    let original = route(&upload(&app, CUBE, None, StatusCode::ACCEPTED).await);
    let original_snapshot = wait_for_plan(&app, &original).await;
    let original_edited = json_request(
        &app,
        "PATCH",
        &format!("{original}/settings"),
        json!({"rev":original_snapshot["rev"], "stock":{"sides":3}}),
        StatusCode::OK,
    )
    .await;

    let centimeter_cube = include_bytes!("../../../cam/fixtures/step-units/cube-cm.step");
    let other = route(&upload(&app, centimeter_cube, None, StatusCode::ACCEPTED).await);
    let other_snapshot = wait_for_plan(&app, &other).await;
    let same_step = route(&upload(&app, CUBE, None, StatusCode::ACCEPTED).await);
    let same_snapshot = wait_for_plan(&app, &same_step).await;
    assert_ne!(original, same_step);
    assert_eq!(
        original_snapshot["file"]["sha256"],
        same_snapshot["file"]["sha256"]
    );

    let list = async |app: &Router| {
        json_request(app, "GET", "/api/jobs/recent", Value::Null, StatusCode::OK).await
    };
    let expected = |first: &Value, second: &Value| {
        json!({"jobs":[
            {"jobId":first["jobId"], "file":{"name":first["file"]["name"], "sha256":first["file"]["sha256"]}},
            {"jobId":second["jobId"], "file":{"name":second["file"]["name"], "sha256":second["file"]["sha256"]}},
        ]})
    };
    assert_eq!(list(&app).await, expected(&same_snapshot, &other_snapshot));
    drop(app);

    let app = new_app();
    assert_eq!(list(&app).await, expected(&same_snapshot, &other_snapshot));
    let restored = wait_for_plan(&app, &original).await;
    assert_eq!(restored["rev"], original_edited["job"]["rev"]);
    assert_eq!(restored["settings"]["stock"]["sides"], 3.);
    request(
        &app,
        "POST",
        &format!("{original}/resume"),
        "application/json",
        "",
        StatusCode::NO_CONTENT,
    )
    .await;
    assert_eq!(list(&new_app()).await, expected(&restored, &other_snapshot));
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
    let plan_files_before = wait_for_plan_files(workspace.path(), 1).await;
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
        assert_eq!(check["deviationMesh"], format!("{job}/verify/stock?rev=1"));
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
    wait_for_plan_files(workspace.path(), 2).await;
    drop(app);

    fs::write(path, b"corrupt checked plan").unwrap();
    let app = new_app();
    let repaired = route(&upload(&app, CUBE, None, StatusCode::ACCEPTED).await);
    assert_eq!(
        wait_for_verification(&app, &repaired).await["problems"],
        original_check["problems"]
    );
    timeout(Duration::from_secs(15), async {
        while fs::metadata(path).unwrap().len() <= 32 {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("corrupt plan replaced");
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
