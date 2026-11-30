//! Design section 8 HTTP routing and transport.

mod operation_preview;

use std::{convert::Infallible, io, path::PathBuf, sync::Arc};

use axum::{
    Json, Router,
    body::{Bytes, to_bytes},
    extract::{DefaultBodyLimit, FromRequest, Multipart, Path, Query, Request, State},
    http::{HeaderMap, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{get, patch, post, put},
};
use futures_util::stream;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::broadcast::error::RecvError;

use crate::{
    ApiError, JsonInput, check_filename,
    draft::Draft,
    geometry, output, presentation,
    sessions::{App, ComparisonKey, JobState, problem_key},
};

const MAX_STEP_BYTES: usize = 32 * 1024 * 1024;
const MAX_JSON_BYTES: usize = 2 * 1024 * 1024;

pub fn router(workspace: Option<PathBuf>) -> io::Result<Router> {
    Ok(Router::new()
        .route(
            "/api/jobs",
            post(create).layer(DefaultBodyLimit::max(MAX_STEP_BYTES + 8192)),
        )
        .route("/api/jobs/{id}", get(job))
        .route("/api/jobs/{id}/events", get(events))
        .route("/api/jobs/{id}/mesh", get(mesh))
        .route("/api/jobs/{id}/features", get(features))
        .route("/api/jobs/{id}/toolpaths", get(toolpaths))
        .route("/api/jobs/{id}/settings", patch(settings))
        .route("/api/jobs/{id}/fixtures", put(fixtures))
        .route("/api/jobs/{id}/ops", post(add_op))
        .route("/api/jobs/{id}/ops/reorder", post(reorder))
        .route("/api/jobs/{id}/ops/{op}", patch(edit_op).delete(delete_op))
        .route("/api/jobs/{id}/ops/{op}/preview", post(operation_preview::preview))
        .route("/api/jobs/{id}/ops/{op}/duplicate", post(duplicate))
        .route(
            "/api/jobs/{id}/ops/{op}/roughing-options",
            post(roughing_options),
        )
        .route(
            "/api/jobs/{id}/ops/{op}/roughing-options/progress",
            get(roughing_progress),
        )
        .route("/api/jobs/{id}/suggest", post(suggest))
        .route("/api/jobs/{id}/setups", post(setup))
        .route("/api/jobs/{id}/verify", get(verification).post(verify))
        .route("/api/jobs/{id}/verify/stock", get(deviation))
        .route(
            "/api/jobs/{id}/verify/problems/{problem}/accept",
            post(accept),
        )
        .route("/api/jobs/{id}/post", post(post_program))
        .route("/api/jobs/{id}/posted/{key}/{name}", get(program))
        .route("/api/jobs/{id}/summary.txt", get(setup_sheet))
        .route("/api/jobs/{id}/setup-sheet.html", get(setup_sheet))
        .route("/api/jobs/{id}/setup-sheet.txt", get(setup_sheet))
        .route("/api/jobs/{id}/setup-sheet.json", get(setup_sheet))
        .route("/api/jobs/{id}/file", get(read_file).put(restore))
        .route("/api/undo", post(undo))
        .route("/api/redo", post(redo))
        .route("/api/materials", get(|| async { library("materials") }))
        .route("/api/machines", get(|| async { library("machines") }))
        .route("/api/tools", get(|| async { library("tools") }))
        .route(
            "/api/operation-kinds",
            get(|| async { library("operationKinds") }),
        )
        .route("/api/posts", get(|| async { library("posts") }))
        .merge(crate::guided_workbench::routes())
        .fallback(get(asset))
        .layer(DefaultBodyLimit::max(MAX_JSON_BYTES))
        .layer(middleware::from_fn(local_request))
        .with_state(App::open(workspace)?))
}

async fn local_request(request: Request, next: Next) -> Response {
    let headers = request.headers();
    let authority = headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok());
    if authority.is_some_and(|host| {
        host.parse::<axum::http::uri::Authority>()
            .map_or(true, |parsed| {
                !matches!(parsed.host(), "127.0.0.1" | "localhost")
            })
    }) {
        return ApiError::new(StatusCode::FORBIDDEN, "Expected a localhost host").into_response();
    }
    if let Some(origin) = headers.get(header::ORIGIN) {
        let expected = authority.map(|host| format!("http://{host}"));
        if origin.to_str().ok() != expected.as_deref() || expected.is_none() {
            return ApiError::new(StatusCode::FORBIDDEN, "Cross-origin request refused")
                .into_response();
        }
    }
    next.run(request).await
}

async fn asset(uri: Uri) -> Response {
    macro_rules! assets {
        ($($file:literal),+ $(,)?) => {
            match uri.path() {
                "/" => ("index.html", &include_bytes!("../../../cam/web-next/index.html")[..]),
                $(concat!("/", $file) =>
                    ($file, &include_bytes!(concat!("../../../cam/web-next/", $file))[..]),)+
                _ => return StatusCode::NOT_FOUND.into_response(),
            }
        };
    }
    let (path, contents) = assets!(
        "index.html",
        "app.js",
        "api.js",
        "workbench.js",
        "setup.js",
        "ui.js",
        "views.js",
        "operations.js",
        "viewport.js",
        "chipwise.css",
        "workbench.css",
        "vendor/three.module.min.js",
        "vendor/GLTFLoader.js",
        "vendor/BufferGeometryUtils.js",
        "vendor/LICENSE",
    );
    (
        [(
            header::CONTENT_TYPE,
            mime_guess::from_path(path)
                .first_or_octet_stream()
                .to_string(),
        )],
        contents,
    )
        .into_response()
}

fn library(name: &str) -> Json<&'static Value> {
    Json(&presentation::libraries()[name])
}

#[derive(Deserialize)]
struct Sample {
    sample: String,
}

async fn create(
    State(app): State<Arc<App>>,
    request: Request,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let (filename, bytes) = if content_type.starts_with("multipart/form-data;") {
        let mut multipart = Multipart::from_request(request, &app)
            .await
            .map_err(|error| ApiError::new(error.status(), error.body_text()))?;
        let mut step = None;
        while let Some(field) = multipart
            .next_field()
            .await
            .map_err(|error| ApiError::new(error.status(), error.body_text()))?
        {
            if field.name() != Some("file") {
                continue;
            }
            if step.is_some() {
                return Err(ApiError::invalid("Upload one STEP file per request"));
            }
            let filename = check_filename(field.file_name().unwrap_or("part.step"))
                .map_err(ApiError::invalid)?;
            let bytes = field
                .bytes()
                .await
                .map_err(|error| ApiError::new(error.status(), error.body_text()))?;
            if bytes.len() > MAX_STEP_BYTES {
                return Err(ApiError::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "STEP upload exceeds 32 MiB",
                ));
            }
            step = Some((filename, bytes.to_vec()));
        }
        step.ok_or_else(|| ApiError::invalid("Multipart upload requires a file field"))?
    } else {
        let body = to_bytes(request.into_body(), MAX_JSON_BYTES)
            .await
            .map_err(|_| {
                ApiError::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "Sample request exceeds 2 MiB",
                )
            })?;
        let Sample { sample } = serde_json::from_slice(&body).map_err(ApiError::internal_json)?;
        let step: &[u8] = match sample.as_str() {
            "bracket" => include_bytes!("../../../cam/samples/bracket.step"),
            "manifold" => include_bytes!("../../../cam/samples/manifold.step"),
            "mold" => include_bytes!("../../../cam/samples/mold.step"),
            _ => {
                return Err(ApiError::invalid(
                    "Select the bracket, manifold or mold sample",
                ));
            }
        };
        (format!("{sample}.step"), step.to_vec())
    };
    let job = app.create(&filename, bytes)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "jobId": job.id, "rev": 1, "progress": format!("/api/jobs/{}/events", job.id),
            "changed": {"opsRecalculated": 0, "opsNoTool": [], "cycleTime": {"before":0,"after":0}},
        })),
    ))
}

async fn job(State(app): State<Arc<App>>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    let job = app.find(&id)?;
    Ok(Json(job.lock()?.snapshot(&id)))
}

async fn events(State(app): State<Arc<App>>, Path(id): Path<String>) -> Result<Response, ApiError> {
    let job = app.find(&id)?;
    let (history, receiver) = job.subscribe()?;
    let events = stream::unfold(
        (history, receiver),
        |(mut history, mut receiver)| async move {
            let value = if let Some(event) = history.pop_front() {
                event
            } else {
                loop {
                    match receiver.recv().await {
                        Ok(value) => break value,
                        Err(RecvError::Closed) => return None,
                        Err(RecvError::Lagged(_)) => continue,
                    }
                }
            };
            Some((
                Ok::<_, Infallible>(Event::default().data(value.to_string())),
                (history, receiver),
            ))
        },
    );
    Ok(Sse::new(events)
        .keep_alive(KeepAlive::default())
        .into_response())
}

#[derive(Deserialize)]
struct MeshQuery {
    #[serde(default = "part_mesh")]
    what: String,
}

fn part_mesh() -> String {
    "part".into()
}

async fn mesh(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<MeshQuery>,
) -> Result<Response, ApiError> {
    let job = app.find(&id)?;
    let (part, planned, settings) = {
        let state = job.lock()?;
        let planned = state.require_plan()?;
        (
            state.part.clone().expect("planned part"),
            planned,
            state.draft.settings.clone(),
        )
    };
    let bytes = tokio::task::spawn_blocking(move || {
        geometry::mesh(&part, &planned, &query.what, &settings)
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::invalid)?;
    Ok(glb(bytes))
}

fn glb(bytes: Vec<u8>) -> Response {
    ([(header::CONTENT_TYPE, "model/gltf-binary")], bytes).into_response()
}

async fn features(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let job = app.find(&id)?;
    let (part, planned) = {
        let state = job.lock()?;
        (state.part.clone(), state.require_plan()?)
    };
    let result = tokio::task::spawn_blocking(move || {
        geometry::features(&part.expect("planned part"), &planned)
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::invalid)?;
    Ok(Json(result))
}

#[derive(Deserialize)]
struct PathsQuery {
    ops: Option<String>,
}

async fn toolpaths(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<PathsQuery>,
) -> Result<Json<Value>, ApiError> {
    let job = app.find(&id)?;
    let (planned, snapshot, posted) = {
        let state = job.lock()?;
        (
            state.require_plan()?,
            state.snapshot(&id),
            state
                .latest_post
                .as_deref()
                .and_then(|key| state.saved_post(key))
                .cloned(),
        )
    };
    let response = tokio::task::spawn_blocking(move || {
        geometry::toolpaths(
            &planned,
            &snapshot,
            query.ops.as_deref(),
            posted.as_ref().map(|post| &post.line_maps),
        )
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::invalid)?;
    Ok(Json(response))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProgressQuery {
    max_cutting_force_n: f64,
}

async fn roughing_progress(
    State(app): State<Arc<App>>,
    Path((id, op)): Path<(String, String)>,
    headers: HeaderMap,
    Query(query): Query<ProgressQuery>,
) -> Result<Json<Value>, ApiError> {
    let requested = expected(&headers, &mut json!({}))?;
    let limit = crate::draft::cutting_force_limit(&json!(query.max_cutting_force_n))
        .map_err(ApiError::invalid)?;
    let job = app.find(&id)?;
    let state = job.lock()?;
    check_rev(&state, requested)?;
    let plan = state.require_plan()?;
    let index = crate::roughing::selected_operation(&plan, &op)?;
    Ok(Json(state.search_progress.get(index, limit)))
}

async fn roughing_options(
    State(app): State<Arc<App>>,
    Path((id, op)): Path<(String, String)>,
    headers: HeaderMap,
    JsonInput(mut body): JsonInput<Value>,
) -> Result<Response, ApiError> {
    let requested = expected(&headers, &mut body)?;
    let fields = body
        .as_object()
        .ok_or_else(|| ApiError::invalid("Expected comparison options"))?;
    if fields.keys().any(|k| k != "maxCuttingForceN") {
        return Err(ApiError::invalid("Unknown roughing comparison option"));
    }
    let limit = fields
        .get("maxCuttingForceN")
        .map(crate::draft::cutting_force_limit)
        .transpose()
        .map_err(ApiError::invalid)?;
    let job = app.find(&id)?;
    let (rev, plan, operation_index) = {
        let state = job.lock()?;
        check_rev(&state, requested)?;
        let plan = state.require_plan()?;
        let operation_index = crate::roughing::selected_operation(&plan, &op)?;
        (state.rev, plan, operation_index)
    };
    let key = ComparisonKey {
        job: id,
        rev,
        operation: operation_index,
        limit_bits: limit.map(f64::to_bits),
    };
    let bytes = app
        .comparisons
        .get_or_compute(key, || async {
            let admission = app.comparison_permit().await;
            let (permit, draft, part, planner, nominal_times, progress) = {
                let mut state = job.lock()?;
                check_rev(&state, Some(rev))?;
                let permit = admission?;
                let planner = state.comparison_planner()?;
                let part = state
                    .part
                    .clone()
                    .ok_or_else(|| ApiError::invalid("No analyzed STEP"))?;
                let progress = state.search_progress.start(operation_index, limit);
                (
                    permit,
                    state.draft.clone(),
                    part,
                    planner,
                    state.nominal_times.clone(),
                    progress,
                )
            };
            let worker = job.clone();
            // Dropping the HTTP future also drops the only strong owner. A native stage
            // already running may finish, but no subsequent candidate will start.
            let request = Arc::new(());
            let active = Arc::downgrade(&request);
            let result = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let current = || {
                    if active.strong_count() == 0 {
                        return Err(ApiError::new(
                            StatusCode::REQUEST_TIMEOUT,
                            "Comparison request ended",
                        ));
                    }
                    check_rev(&*worker.lock()?, Some(rev))
                };
                let result = crate::roughing::compare(
                    &part,
                    &draft,
                    &plan,
                    &planner,
                    &nominal_times,
                    &progress,
                    operation_index,
                    rev,
                    limit,
                    current,
                )?;
                serde_json::to_vec(&result)
                    .map(Bytes::from)
                    .map_err(ApiError::internal)
            })
            .await
            .map_err(ApiError::internal)??;
            drop(request);
            check_rev(&*job.lock()?, Some(rev))?;
            Ok(result)
        })
        .await?;
    check_rev(&*job.lock()?, Some(rev))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}

fn expected(headers: &HeaderMap, body: &mut Value) -> Result<Option<u64>, ApiError> {
    let header = headers
        .get(header::IF_MATCH)
        .map(|value| {
            value
                .to_str()
                .ok()
                .and_then(|value| value.trim().trim_matches('"').parse::<u64>().ok())
                .ok_or_else(|| ApiError::invalid("If-Match must be a job revision"))
        })
        .transpose()?;
    let field = body
        .as_object_mut()
        .and_then(|body| body.remove("rev"))
        .map(|value| {
            value
                .as_u64()
                .ok_or_else(|| ApiError::invalid("rev must be a job revision"))
        })
        .transpose()?;
    if header.is_some() && field.is_some() && header != field {
        return Err(ApiError::invalid("If-Match and rev disagree"));
    }
    Ok(header.or(field))
}

fn check_rev(state: &JobState, rev: Option<u64>) -> Result<(), ApiError> {
    if rev.is_some_and(|rev| rev != state.rev) {
        return Err(ApiError {
            status: StatusCode::CONFLICT,
            message: format!(
                "Job changed to revision {}. Refresh before editing.",
                state.rev
            ),
            details: Some(json!({"rev":state.rev})),
        });
    }
    Ok(())
}

struct Edit {
    action: &'static str,
    label: &'static str,
    target: Option<String>,
    body: Value,
}

async fn mutate(
    app: Arc<App>,
    id: String,
    headers: HeaderMap,
    mut edit: Edit,
) -> Result<Json<Value>, ApiError> {
    let expected_rev = expected(&headers, &mut edit.body)?;
    let job = app.find(&id)?;
    let (rev, previous, extra) = {
        let mut state = job.lock()?;
        check_rev(&state, expected_rev)?;
        if state.working {
            return Err(ApiError::new(
                StatusCode::TOO_EARLY,
                "Wait for the current plan before editing",
            ));
        }
        let part = state
            .part
            .clone()
            .ok_or_else(|| ApiError::invalid("No analyzed STEP"))?;
        let rev = state.rev + 1;
        let before = state.snapshot(&id);
        let mut draft = state.draft.clone();
        let extra = match edit.action {
            "restore" => {
                draft =
                    serde_json::from_value::<Draft>(edit.body).map_err(ApiError::internal_json)?;
                if draft.engine.step.sha256 != part.sha256 {
                    return Err(ApiError::invalid(
                        "Job file SHA-256 does not match the uploaded STEP",
                    ));
                }
                check_filename(&draft.engine.step.filename).map_err(ApiError::invalid)?;
                json!({})
            }
            "accept" => {
                let pid = edit.target.as_deref().unwrap_or("");
                let problem = state
                    .verification
                    .as_ref()
                    .and_then(|verification| verification["problems"].as_array())
                    .and_then(|problems| {
                        problems.iter().find(|problem| {
                            problem["id"].as_str() == Some(pid)
                                || problem["id"]
                                    .as_u64()
                                    .is_some_and(|id| id.to_string() == pid)
                        })
                    })
                    .ok_or_else(|| {
                        ApiError::new(
                            StatusCode::NOT_FOUND,
                            "No current verification problem matches",
                        )
                    })?;
                if !output::can_accept(problem) {
                    return Err(ApiError::invalid(
                        "Resolve blocking verification problems in the plan",
                    ));
                }
                draft.accepted.insert(problem_key(problem));
                json!({})
            }
            "undo" | "redo" => {
                let history = if edit.action == "undo" {
                    &state.undo
                } else {
                    &state.redo
                };
                let (label, target) = history.back().ok_or_else(|| {
                    ApiError::new(StatusCode::CONFLICT, "No matching history entry")
                })?;
                draft = target.clone();
                json!({"label":label})
            }
            action => draft
                .edit(
                    action,
                    edit.target.as_deref(),
                    &edit.body,
                    state.current_plan(),
                    &part,
                )
                .map_err(|error| {
                    let labels =
                        presentation::DiagnosticLabels::new(Some(&draft), state.current_plan());
                    ApiError::invalid(labels.text(&error))
                })?,
        };
        app.persist(&id, rev, &draft)?;
        let prior_draft = state.draft.clone();
        match edit.action {
            "undo" => {
                let (label, _) = state.undo.pop_back().expect("undo entry");
                JobState::push_history(&mut state.redo, (label, prior_draft));
            }
            "redo" => {
                let (label, _) = state.redo.pop_back().expect("redo entry");
                JobState::push_history(&mut state.undo, (label, prior_draft));
            }
            _ => {
                JobState::push_history(&mut state.undo, (edit.label.into(), prior_draft));
                state.redo.clear();
            }
        }
        job.begin_revision(&mut state, draft, rev);
        (rev, before, extra)
    };
    let _ = app.start_plan(&job, rev, None).await;
    let state = job.lock()?;
    check_rev(&state, Some(rev))?;
    let snapshot = state.snapshot(&id);
    let mut result = json!({
        "rev":rev, "job":snapshot,
        "changed":presentation::changed(&previous, &snapshot),
    });
    if let Some(op_id) = extra["opId"].as_str() {
        result["op"] = snapshot["setups"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|setup| setup["ops"].as_array().into_iter().flatten())
            .find(|op| op["id"] == op_id)
            .cloned()
            .unwrap_or(Value::Null);
    }
    if let Some(setup_id) = extra["setupId"].as_str() {
        result["setup"] = snapshot["setups"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|setup| setup["id"] == setup_id)
            .cloned()
            .unwrap_or(Value::Null);
    }
    if let (Some(target), Some(fields)) = (result.as_object_mut(), extra.as_object()) {
        target.extend(
            fields
                .iter()
                .filter(|(key, _)| !matches!(key.as_str(), "opId" | "setupId"))
                .map(|(key, value)| (key.clone(), value.clone())),
        );
    }
    Ok(Json(result))
}

macro_rules! job_edit {
    ($handler:ident, $action:literal, $label:literal) => {
        async fn $handler(
            State(app): State<Arc<App>>,
            Path(id): Path<String>,
            headers: HeaderMap,
            JsonInput(body): JsonInput<Value>,
        ) -> Result<Json<Value>, ApiError> {
            mutate(
                app,
                id,
                headers,
                Edit {
                    action: $action,
                    label: $label,
                    target: None,
                    body,
                },
            )
            .await
        }
    };
}
job_edit!(settings, "settings", "Change job settings");
job_edit!(fixtures, "fixtures", "Change fixtures");
job_edit!(add_op, "add", "Add operation");
job_edit!(reorder, "reorder", "Reorder operations");
job_edit!(suggest, "suggest", "Suggest operations");
job_edit!(setup, "setup", "Add setup");
job_edit!(restore, "restore", "Restore job");

async fn edit_op(
    State(app): State<Arc<App>>,
    Path((id, op)): Path<(String, String)>,
    headers: HeaderMap,
    JsonInput(body): JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    mutate(
        app,
        id,
        headers,
        Edit {
            action: "edit",
            label: "Edit operation",
            target: Some(op),
            body,
        },
    )
    .await
}

macro_rules! targeted_edit {
    ($handler:ident, $action:literal, $label:literal) => {
        async fn $handler(
            State(app): State<Arc<App>>,
            Path((id, target)): Path<(String, String)>,
            headers: HeaderMap,
            parsed: Option<Json<Value>>,
        ) -> Result<Json<Value>, ApiError> {
            mutate(
                app,
                id,
                headers,
                Edit {
                    action: $action,
                    label: $label,
                    target: Some(target),
                    body: parsed.map_or_else(|| json!({}), |Json(value)| value),
                },
            )
            .await
        }
    };
}
targeted_edit!(duplicate, "duplicate", "Duplicate operation");
targeted_edit!(delete_op, "delete", "Delete operation");
targeted_edit!(accept, "accept", "Accept verification note");

macro_rules! history {
    ($handler:ident, $label:literal) => {
        async fn $handler(
            State(app): State<Arc<App>>,
            headers: HeaderMap,
            JsonInput(mut body): JsonInput<Value>,
        ) -> Result<Json<Value>, ApiError> {
            let id = body
                .as_object_mut()
                .and_then(|body| body.remove("jobId"))
                .and_then(|id| id.as_str().map(str::to_owned))
                .ok_or_else(|| ApiError::invalid("jobId is required"))?;
            mutate(
                app,
                id,
                headers,
                Edit {
                    action: stringify!($handler),
                    label: $label,
                    target: None,
                    body,
                },
            )
            .await
        }
    };
}
history!(undo, "Undo");
history!(redo, "Redo");

async fn read_file(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> Result<Json<Draft>, ApiError> {
    let job = app.find(&id)?;
    Ok(Json(job.lock()?.draft.clone()))
}

async fn verification(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let job = app.find(&id)?;
    let state = job.lock()?;
    Ok(Json(state.verification.clone().unwrap_or_else(
        || json!({"rev":state.rev, "current":false, "problems":[]}),
    )))
}

async fn verify(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Option<Json<Value>>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let mut body = body.map_or_else(|| json!({}), |Json(value)| value);
    let job = app.find(&id)?;
    let rev = {
        let state = job.lock()?;
        check_rev(&state, expected(&headers, &mut body)?)?;
        state.require_plan()?;
        state.rev
    };
    if !app.start_verification(&job, rev) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "Job changed before verification started",
        ));
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "rev":rev, "changed":{"opsRecalculated":0, "opsNoTool":[]},
        })),
    ))
}

#[derive(Deserialize)]
struct DeviationQuery {
    rev: Option<u64>,
}

async fn deviation(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<DeviationQuery>,
) -> Result<Response, ApiError> {
    let job = app.find(&id)?;
    let (part, planned) = {
        let state = job.lock()?;
        check_rev(&state, query.rev)?;
        if state.verification.is_none() {
            return Err(ApiError::new(
                StatusCode::TOO_EARLY,
                "Verification is in progress",
            ));
        }
        (
            state.part.clone().expect("verified part"),
            state.require_plan()?,
        )
    };
    let bytes = tokio::task::spawn_blocking(move || {
        let simulation = chipwise_cam::simulate(&planned);
        geometry::deviation(&part, &planned, &simulation)
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::invalid)?;
    Ok(glb(bytes))
}

async fn post_program(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    JsonInput(mut body): JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    let requested_rev = expected(&headers, &mut body)?;
    let job = app.find(&id)?;
    let (rev, planned, verification, snapshot, key) = {
        let mut state = job.lock()?;
        check_rev(&state, requested_rev)?;
        let planned = state.require_plan()?;
        let rev = state.rev;
        let verification = state.verification.clone();
        // An in-progress verification never shares a key with a finished check, even if
        // the editing revision and post options are identical.
        let key = format!(
            "{:x}",
            Sha256::digest(json!([rev, &body, &verification]).to_string())
        );
        if let Some(response) = state.saved_post(&key).map(|post| post.response.clone()) {
            state.latest_post = Some(key);
            return Ok(Json(response));
        }
        let snapshot = state.snapshot(&id);
        job.phase(&mut state, "posting", 0);
        (rev, planned, verification, snapshot, key)
    };
    let base = format!("/api/jobs/{id}/posted/{key}");
    let post_snapshot = snapshot.clone();
    let mut posted = tokio::task::spawn_blocking(move || {
        output::post(
            &planned,
            &post_snapshot,
            &body,
            rev,
            &base,
            verification.as_ref(),
        )
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::invalid)?;
    let mut state = job.lock()?;
    check_rev(&state, Some(rev))?;
    if state.verification.is_none() || snapshot["readiness"]["state"] != "ready" {
        posted.response["export"]["eligible"] = json!(false);
        let reasons = posted.response["export"]["blockedReasons"]
            .as_array_mut()
            .expect("post returns a list of blocked reasons");
        for blocker in snapshot["readiness"]["blockers"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if !reasons.contains(&blocker["text"]) {
                reasons.push(blocker["text"].clone());
            }
        }
        if state.verification.is_none() {
            reasons.push(json!(
                "Complete verification at this revision before exporting"
            ));
        }
    }
    posted.response["changed"] = json!({"opsRecalculated":0, "opsNoTool":[]});
    let response = posted.response.clone();
    if state.saved_post(&key).is_none() {
        state.save_post(key, posted);
    } else {
        state.latest_post = Some(key);
    }
    job.phase(&mut state, "posting", 100);
    Ok(Json(response))
}

async fn program(
    State(app): State<Arc<App>>,
    Path((id, key, name)): Path<(String, String, String)>,
) -> Result<Response, ApiError> {
    let job = app.find(&id)?;
    let text = job
        .lock()?
        .saved_post(&key)
        .and_then(|post| post.files.iter().find(|(file, _)| *file == name))
        .map(|(_, text)| text.clone())
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Unknown posted file"))?;
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response())
}

async fn setup_sheet(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    uri: Uri,
) -> Result<Response, ApiError> {
    let job = app.find(&id)?;
    let (job, verification, post) = {
        let state = job.lock()?;
        let mut snapshot = state.snapshot(&id);
        if let Some(planned) = state.current_plan() {
            for setup in snapshot["setups"].as_array_mut().into_iter().flatten() {
                if let Some(context) = setup["id"]
                    .as_str()
                    .and_then(|id| crate::setup_context::SetupContext::find(planned, id))
                {
                    context.add_sheet_fields(setup);
                }
            }
        }
        (
            snapshot,
            state.verification.clone(),
            state.latest_post().map(|post| post.response.clone()),
        )
    };
    let sheet = output::setup_sheet(
        job,
        verification.as_ref(),
        post.as_ref(),
        presentation::libraries(),
    )
    .map_err(ApiError::internal)?;
    let (content_type, body) = if uri.path().ends_with(".html") {
        (
            "text/html; charset=utf-8",
            chipwise_report::render_html_with_text_link(&sheet, "setup-sheet.txt"),
        )
    } else if uri.path().ends_with(".json") {
        ("application/json", chipwise_report::render_json(&sheet))
    } else {
        (
            "text/plain; charset=utf-8",
            chipwise_report::render_text(&sheet),
        )
    };
    Ok((
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response())
}

#[cfg(test)]
mod tests;
