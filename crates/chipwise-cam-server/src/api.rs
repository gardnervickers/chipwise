//! Design section 8 HTTP routing and transport.

use std::{
    convert::Infallible,
    io::{self, Write},
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
    time::Instant,
};

use axum::{
    Json, Router,
    body::{Body, Bytes, to_bytes},
    extract::{DefaultBodyLimit, FromRequest, MatchedPath, Multipart, Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{get, patch, post, put},
};
use chipwise_cam::{NO_TOOLPATHS, Planned};
use futures_util::stream;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{broadcast::error::RecvError, mpsc};
use uuid::Uuid;

use crate::{
    ApiError, JsonInput, MAX_STEP_BYTES, check_filename,
    draft::Draft,
    event_log::{ClientBatch, MAX_CLIENT_BODY},
    geometry, output, presentation,
    sessions::{App, JobState, Session, log_timing, problem_key},
    simulation::{Checked, SetupPlayback, SetupSimulation},
};

#[path = "next.rs"]
mod next;
#[path = "preview.rs"]
mod preview;
#[path = "workbench.rs"]
pub(crate) mod workbench;
pub(crate) use workbench::{collect_issues, round_numbers};

const MAX_JSON_BYTES: usize = 2 * 1024 * 1024;

pub fn router(workspace: Option<PathBuf>) -> io::Result<Router> {
    router_with_event_log(workspace, None)
}

/// Use an explicit event-log root (or "off") instead of the environment default.
pub fn router_with_event_log(
    workspace: Option<PathBuf>,
    event_log_dir: Option<PathBuf>,
) -> io::Result<Router> {
    Ok(router_for(App::open(workspace, None, event_log_dir)?))
}

pub(super) fn router_for(app: Arc<App>) -> Router {
    Router::new()
        .route(
            "/api/jobs",
            get(recent_jobs).post(create).layer(DefaultBodyLimit::max(
                MAX_STEP_BYTES + MAX_JSON_BYTES + 8192,
            )),
        )
        .route("/api/jobs/{id}", get(job))
        .route(
            "/api/jobs/{id}/events",
            get(events)
                .post(client_events)
                .layer(DefaultBodyLimit::max(MAX_CLIENT_BODY)),
        )
        .route("/api/event-log", get(event_log_config))
        .route(
            "/api/lab/events/{session}",
            post(lab_events).layer(DefaultBodyLimit::max(MAX_CLIENT_BODY)),
        )
        .route("/api/jobs/{id}/mesh", get(mesh))
        .route("/api/jobs/{id}/features", get(features))
        .route("/api/jobs/{id}/toolpaths", get(toolpaths))
        .route("/api/jobs/{id}/built", get(built_toolpaths))
        .route("/api/jobs/{id}/settings", patch(settings))
        .route("/api/jobs/{id}/tools/{tool}", put(save_tool))
        .route("/api/jobs/{id}/fixtures", put(fixtures))
        .route("/api/jobs/{id}/ops", post(add_op))
        .route("/api/jobs/{id}/ops/bulk-feeds", patch(bulk_feeds))
        .route("/api/jobs/{id}/ops/reorder", post(reorder))
        .route("/api/jobs/{id}/ops/{op}", patch(edit_op).delete(delete_op))
        .route("/api/jobs/{id}/ops/{op}/duplicate", post(duplicate))
        .route("/api/jobs/{id}/ops/{op}/calculate", get(calculate_cut))
        .route(
            "/api/jobs/{id}/ops/{op}/rotary-estimates",
            get(rotary_estimates),
        )
        .route("/api/jobs/{id}/ops/{op}/method", post(change_method))
        .route("/api/jobs/{id}/setups", post(setup))
        .route("/api/jobs/{id}/bodies", get(bodies).put(pick_bodies))
        .route(
            "/api/jobs/{id}/model",
            post(reimport).layer(DefaultBodyLimit::max(MAX_STEP_BYTES + 8192)),
        )
        .route(
            "/api/jobs/{id}/setups/{setup}",
            patch(edit_setup).delete(delete_setup),
        )
        .route("/api/jobs/{id}/setups/{setup}/preview", post(setup_preview))
        .route("/api/jobs/{id}/verify", get(verification).post(verify))
        .route("/api/jobs/{id}/verify/stock", get(deviation))
        .route("/api/jobs/{id}/sim", get(simulation))
        .route("/api/jobs/{id}/sim/volume", get(simulation_volume))
        .route("/api/jobs/{id}/sim/loads", get(simulation_loads))
        .route("/api/jobs/{id}/sim/section", get(simulation_section))
        .route("/api/jobs/{id}/sim/region", get(simulation_region))
        .route("/api/jobs/{id}/sim/surface", get(simulation_surface))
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
        .merge(crate::lab::router()) // WP-07 Lab
        .merge(next::router())
        .merge(preview::router())
        .merge(workbench::router())
        .fallback(get(asset))
        .layer(DefaultBodyLimit::max(MAX_JSON_BYTES))
        .layer(middleware::from_fn_with_state(app.clone(), log_api_errors))
        .layer(middleware::from_fn(local_request))
        .with_state(app)
}

async fn log_api_errors(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    let Some(log) = &app.event_log else {
        return next.run(request).await;
    };
    if !request.uri().path().starts_with("/api/") {
        return next.run(request).await;
    }
    let route = request.extensions().get::<MatchedPath>().cloned();
    let job_id = request
        .uri()
        .path()
        .strip_prefix("/api/jobs/")
        .and_then(|path| path.split('/').next())
        .filter(|id| Uuid::parse_str(id).is_ok())
        .map(str::to_owned);
    let requested_revision = request
        .headers()
        .get(header::IF_MATCH)
        .and_then(header_revision)
        .or_else(|| {
            request
                .uri()
                .query()?
                .split('&')
                .find_map(|field| field.strip_prefix("rev=")?.parse::<u64>().ok())
        });
    let method = match *request.method() {
        Method::GET => "GET",
        Method::POST => "POST",
        Method::PATCH => "PATCH",
        Method::PUT => "PUT",
        Method::DELETE => "DELETE",
        _ => "other",
    };
    let response = next.run(request).await;
    let status = response.status();
    let route = route.as_ref().map_or("/api/*", MatchedPath::as_str);
    let telemetry_upload =
        method == "POST" && matches!(route, "/api/jobs/{id}/events" | "/api/lab/events/{session}");
    if !telemetry_upload && (status.is_client_error() || status.is_server_error()) {
        let job = job_id
            .as_deref()
            .or_else(|| {
                response
                    .extensions()
                    .get::<ErrorJob>()
                    .map(|job| job.0.as_str())
            })
            .and_then(|id| app.known_job(id));
        let revision = job.as_ref().and_then(|job| Some(job.lock().ok()?.rev));
        log.server(
            job.as_ref().map(|job| job.id.as_str()),
            revision,
            "api_error",
            json!({
                "route":route,
                "method":method, "status":status.as_u16(), "requested_revision":requested_revision,
            }),
        );
    }
    response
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
        ($($file:literal),+; $($vendor:literal),+ $(,)?) => {
            match uri.path() {
                "/lab/" => ("index.html", &include_bytes!("../../../cam/lab/index.html")[..]),
                $(concat!("/lab/", $file) =>
                    ($file, &include_bytes!(concat!("../../../cam/lab/", $file))[..]),)+
                $(concat!("/workbench/vendor/", $vendor) =>
                    ($vendor, &include_bytes!(concat!("../../../cam/workbench/vendor/", $vendor))[..]),)+
                _ => return StatusCode::NOT_FOUND.into_response(),
            }
        };
    }
    let (path, contents) = assets!(
        "index.html",
        "main.js",
        "logic.js",
        "scene.js",
        "machine.js",
        "lab.css",
        "lib/api.js",
        "lib/event-log.js",
        "lib/simulation.js",
        "lib/ui.js",
        "lib/viewport.js",
        "lib/chipwise.css",
        "lib/workbench.css";
        "three.module.min.js",
        "LICENSE",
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
#[serde(rename_all = "camelCase")]
enum Import {
    Sample(String),
    Saved(Value),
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
    // Saved jobs carry their edits. A bare STEP starts from defaults.
    let (job, fresh) = if content_type.starts_with("multipart/form-data;") {
        let mut multipart = Multipart::from_request(request, &app)
            .await
            .map_err(|error| ApiError::new(error.status(), error.body_text()))?;
        let mut step = None;
        let mut saved = None;
        while let Some(field) = multipart
            .next_field()
            .await
            .map_err(|error| ApiError::new(error.status(), error.body_text()))?
        {
            if field.name() == Some("saved") {
                if saved.is_some() {
                    return Err(ApiError::invalid("Upload one saved draft per request"));
                }
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|error| ApiError::new(error.status(), error.body_text()))?;
                if bytes.len() > MAX_JSON_BYTES {
                    return Err(ApiError::new(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "Saved draft exceeds 2 MiB",
                    ));
                }
                saved = Some(crate::read_saved_draft(&bytes)?);
                continue;
            }
            if field.name() == Some("autoToolpaths") {
                return Err(ApiError::invalid(
                    "Automatic toolpaths have been removed. Upload the STEP and add a setup.",
                ));
            }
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
        let (filename, bytes) =
            step.ok_or_else(|| ApiError::invalid("Multipart upload requires a file field"))?;
        if let Some(draft) = saved {
            (app.reopen(draft, Some(bytes))?, false)
        } else {
            (app.create(&filename, bytes)?, true)
        }
    } else {
        let body = to_bytes(request.into_body(), MAX_JSON_BYTES)
            .await
            .map_err(|_| {
                ApiError::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "Import request exceeds 2 MiB",
                )
            })?;
        match serde_json::from_slice(&body).map_err(ApiError::internal_json)? {
            Import::Sample(sample) => {
                let step: &[u8] = match sample.as_str() {
                    "bracket" => include_bytes!("../../../cam/samples/bracket.step"),
                    "manifold" => include_bytes!("../../../cam/samples/manifold.step"),
                    "mold" => include_bytes!("../../../cam/samples/mold.step"),
                    "shaft" => include_bytes!("../../../cam/samples/shaft.step"),
                    "bearing-block" => include_bytes!("../../../cam/samples/bearing-block.step"),
                    _ => {
                        return Err(ApiError::invalid(
                            "Select the bracket, manifold, mold, shaft or bearing-block sample",
                        ));
                    }
                };
                let filename = format!("{sample}.step");
                (app.create(&filename, step.to_vec())?, true)
            }
            Import::Saved(draft) => (
                app.reopen(
                    crate::draft::read_draft(draft).map_err(ApiError::job_file)?,
                    None,
                )?,
                false,
            ),
        }
    };
    let earlier = if fresh {
        let sha = job.lock()?.draft.engine.step.sha256.clone();
        app.earlier_edits(&sha, &job.id)
    } else {
        None
    };
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "jobId": job.id, "rev": 1, "progress": format!("/api/jobs/{}/events", job.id),
            "eventLogEnabled": app.event_log.is_some(),
            "earlier": earlier,
            "changed": {"opsRecalculated": 0, "opsNoTool": [], "cycleTime": {"before":0,"after":0}},
        })),
    ))
}

/// The jobs to go back to: the workspace's edited jobs, the latest first.
async fn recent_jobs(State(app): State<Arc<App>>) -> Json<Value> {
    Json(json!(app.recent_jobs(8)))
}

#[derive(Deserialize)]
struct JobQuery {
    /// Set by a page that has the job on screen.
    #[serde(default)]
    view: Option<u8>,
}

async fn job(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<JobQuery>,
) -> Result<Json<Value>, ApiError> {
    let job = app.find_job(&id).await?;
    if query.view == Some(1) {
        job.view();
    }
    let mut state = job.lock()?;
    Ok(Json(job.client_snapshot(&mut state, "poll")))
}

async fn event_log_config(State(app): State<Arc<App>>) -> impl IntoResponse {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"enabled":app.event_log.is_some()})),
    )
}

type ClientEvents = Vec<Map<String, Value>>;

fn invalid_events() -> ApiError {
    ApiError::invalid("Invalid client events")
}

fn event_result(written: bool) -> Result<StatusCode, ApiError> {
    if written {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Event log unavailable or full",
        ))
    }
}

async fn client_events(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    JsonInput(events): JsonInput<ClientEvents>,
) -> Result<StatusCode, ApiError> {
    let Some(log) = &app.event_log else {
        return Ok(StatusCode::NO_CONTENT);
    };
    // Telemetry must not resume a persisted job or enqueue planning.
    let job = app
        .known_job(&id)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Unknown CAM job"))?;
    let revision = job.lock()?.rev;
    let batch = ClientBatch::validate(events, Some(revision)).ok_or_else(invalid_events)?;
    event_result(log.client(&job.id, batch))
}

async fn lab_events(
    State(app): State<Arc<App>>,
    Path(session): Path<String>,
    JsonInput(events): JsonInput<ClientEvents>,
) -> Result<StatusCode, ApiError> {
    let Some(log) = &app.event_log else {
        return Ok(StatusCode::NO_CONTENT);
    };
    let id = Uuid::parse_str(&session).map_err(|_| invalid_events())?;
    let batch = ClientBatch::validate(events, None).ok_or_else(invalid_events)?;
    event_result(log.lab(id, batch))
}

async fn events(State(app): State<Arc<App>>, Path(id): Path<String>) -> Result<Response, ApiError> {
    let job = app.find_job(&id).await?;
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
    setup: Option<String>,
    rev: Option<u64>,
    /// An exact model variant from a re-import preview, in place of the job's part.
    model: Option<String>,
}

fn part_mesh() -> String {
    "part".into()
}

async fn mesh(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<MeshQuery>,
) -> Result<Response, ApiError> {
    let job = app.find_job(&id).await?;
    let (part, planned, selection) = {
        let state = job.lock()?;
        check_rev(&state, query.rev)?;
        let planned = state.display_plan()?;
        // The bodies left out of the machined part are drawn from the
        // part as it was read.
        let part = if query.what == "bodies" {
            state.whole_part()?
        } else {
            state.part.clone().expect("planned part")
        };
        (part, planned, state.draft.engine.bodies.clone())
    };
    let part = match &query.model {
        Some(key) => app.cached_part(key).ok_or_else(|| {
            ApiError::invalid("The model preview has expired: send the file again")
        })?,
        None => part,
    };
    let bytes = tokio::task::spawn_blocking(move || {
        geometry::mesh(
            &part,
            &planned,
            &selection,
            &query.what,
            query.setup.as_deref(),
        )
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::invalid)?;
    Ok(glb(bytes))
}

#[derive(Deserialize)]
struct CutQuery {
    rev: u64,
}

/// Calculate a possible edit without changing the draft, its revision, or its
/// preview. Applying it is an ordinary, undoable operation edit.
async fn calculate_cut(
    State(app): State<Arc<App>>,
    Path((id, op)): Path<(String, String)>,
    Query(CutQuery { rev }): Query<CutQuery>,
) -> Result<Json<Value>, ApiError> {
    let session = app.find_job(&id).await?;
    let (part, draft) = {
        let state = session.lock()?;
        check_rev(&state, Some(rev))?;
        (state.whole_part()?, state.draft.clone())
    };
    let report =
        tokio::task::spawn_blocking(move || draft.calculate_cut(&part, &op, app.registry()))
            .await
            .map_err(ApiError::internal)?
            .map_err(ApiError::invalid)?;
    let state = session.lock()?;
    check_rev(&state, Some(rev))?;
    Ok(Json(json!({"rev":rev,"values":report})))
}

#[derive(Deserialize)]
struct EstimatesQuery {
    /// Comma-separated tool ids; the tools that fit the operation if absent.
    tools: Option<String>,
}

/// Rows, minutes and unreached faces a rotary finish would take with each
/// tool, from each tool's reach map alone. Information for comparing tools:
/// the job is not changed and no tool is chosen.
async fn rotary_estimates(
    State(app): State<Arc<App>>,
    Path((id, op)): Path<(String, String)>,
    Query(query): Query<EstimatesQuery>,
) -> Result<Json<Value>, ApiError> {
    let job = app.find_job(&id).await?;
    let (part, draft, tools) = {
        let state = job.lock()?;
        let part = state
            .part
            .clone()
            .ok_or_else(|| ApiError::invalid("The job has no part yet"))?;
        let tools: Vec<String> = match &query.tools {
            Some(tools) => tools
                .split(',')
                .map(str::trim)
                .filter(|tool| !tool.is_empty())
                .map(str::to_owned)
                .collect(),
            None => state
                .require_plan()?
                .job
                .operations
                .iter()
                .find(|operation| operation.id == op)
                .and_then(|operation| operation.readouts["toolFits"].as_array().cloned())
                .unwrap_or_default()
                .into_iter()
                .filter_map(|tool| tool.as_str().map(str::to_owned))
                .collect(),
        };
        (part, state.draft.engine.clone(), tools)
    };
    let estimates = tokio::task::spawn_blocking(move || {
        chipwise_cam::Planner::default().rotary_finish_estimates(
            &part,
            &draft,
            &op,
            &tools,
            app.registry(),
        )
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::invalid)?;
    Ok(Json(json!({ "estimates": estimates })))
}

fn glb(bytes: Vec<u8>) -> Response {
    ([(header::CONTENT_TYPE, "model/gltf-binary")], bytes).into_response()
}

#[derive(Deserialize)]
struct FeaturesQuery {
    setup: Option<String>,
    rev: Option<u64>,
}

async fn features(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<FeaturesQuery>,
) -> Result<Json<Value>, ApiError> {
    let job = app.find_job(&id).await?;
    let (part, planned) = {
        let state = job.lock()?;
        check_rev(&state, query.rev)?;
        (state.part.clone(), state.display_plan()?)
    };
    let result = tokio::task::spawn_blocking(move || {
        geometry::features(
            &part.expect("planned part"),
            &planned,
            query.setup.as_deref(),
        )
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::invalid)?;
    Ok(Json(result))
}

#[derive(Deserialize)]
struct PathsQuery {
    ops: Option<String>,
    setup: Option<String>,
    rev: Option<u64>,
}

async fn toolpaths(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<PathsQuery>,
) -> Result<Response, ApiError> {
    let job = app.find_job(&id).await?;
    let (planned, setups, display) = {
        let state = job.lock()?;
        check_rev(&state, query.rev)?;
        let planned = state.require_plan()?;
        let display =
            geometry::display_frame(&planned, query.setup.as_deref()).map_err(ApiError::invalid)?;
        let selected =
            geometry::toolpath_selection(query.ops.as_deref()).map_err(ApiError::invalid)?;
        let mut number = 0;
        let setups = state
            .draft
            .engine
            .setups
            .iter()
            .filter_map(|setup| {
                let operations = state.draft.ordered_operations(&setup.id);
                if query.setup.as_ref().is_some_and(|id| *id != setup.id) {
                    number += operations.len() as u64;
                    return None;
                }
                let operations = operations
                    .into_iter()
                    .filter_map(|op| {
                        number += 1;
                        selected
                            .as_ref()
                            .is_none_or(|ops| ops.contains(&number))
                            .then(|| op.id.clone())
                    })
                    .collect::<Vec<_>>();
                Some((setup.id.clone(), operations))
            })
            .collect::<Vec<_>>();
        (planned, setups, display)
    };
    let body =
        toolpath_body(move |writer| geometry::write_toolpaths(writer, &planned, &setups, display));
    Ok(([(header::CONTENT_TYPE, "application/json")], body).into_response())
}

#[derive(Deserialize)]
struct BuiltQuery {
    rev: Option<u64>,
    op: Option<String>,
}

/// The toolpaths planned so far while the job's revision is still being
/// planned, or one of them. Empty once the plan is published.
async fn built_toolpaths(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<BuiltQuery>,
) -> Result<Response, ApiError> {
    let job = app.find_job(&id).await?;
    let (rev, base, part, mut paths) = {
        let state = job.lock()?;
        check_rev(&state, query.rev)?;
        let paths: Vec<_> = if state.working && state.built.rev == state.rev {
            state
                .built
                .ops
                .iter()
                .filter(|(op, ..)| query.op.as_ref().is_none_or(|id| id == op))
                .map(|(op, frame, path, result)| {
                    let setup = state.built.setups.get(op).cloned();
                    (op.clone(), *frame, path.clone(), result.clone(), setup)
                })
                .collect()
        } else {
            Vec::new()
        };
        (state.rev, state.built_base(), state.part.clone(), paths)
    };
    // Each made toolpath is timed once, lowered alone, and its times kept.
    let untimed = paths
        .iter()
        .any(|(_, _, path, result, _)| path.is_some() && result.get("time").is_none());
    if untimed && let (Some(base), Some(part)) = (base, part) {
        let memo = app.replay_memo.clone();
        paths = tokio::task::spawn_blocking(move || {
            for (_, _, path, result, setup) in &mut paths {
                if let (Some(path), Some(setup)) = (path, setup)
                    && result.get("time").is_none()
                    && let Some(times) =
                        presentation::built_times(&part, &base, setup, path, Some(&memo))
                    && let (Some(result), Some(times)) = (result.as_object_mut(), times.as_object())
                {
                    result.extend(times.clone());
                }
            }
            paths
        })
        .await
        .map_err(ApiError::internal)?;
        if let Ok(mut state) = job.lock()
            && state.rev == rev
            && state.built.rev == rev
        {
            for (op, _, _, timed, _) in &paths {
                if let Some((.., result)) = state.built.ops.iter_mut().find(|(id, ..)| id == op) {
                    cache_built_time(result, timed);
                }
            }
        }
    }
    let body = toolpath_body(move |writer| {
        geometry::write_built_toolpaths(
            writer,
            paths.iter().map(|(op, frame, path, result, _)| {
                (
                    op.as_str(),
                    *frame,
                    path.as_deref().map(|path| &**path),
                    result,
                )
            }),
        )
    });
    Ok(([(header::CONTENT_TYPE, "application/json")], body).into_response())
}

// The same operation can be built again, or refused, while its first
// path is being timed on another worker.
fn cache_built_time(result: &mut Value, timed: &Value) {
    if result["built"] == timed["built"]
        && result.get("time").is_none()
        && timed.get("time").is_some()
    {
        result["time"] = timed["time"].clone();
        result["playbackTime"] = timed["playbackTime"].clone();
        if let Some(timing) = timed.get("timing") {
            result["timing"] = timing.clone();
        }
    }
}

const TOOLPATH_CHUNK_BYTES: usize = 64 * 1024;

#[test]
fn late_built_time_belongs_only_to_the_path_that_was_timed() {
    let timed = json!({"built":1, "time":13, "playbackTime":10});
    for mut replacement in [json!({"built":2}), json!({"built":2, "refused":true})] {
        let expected = replacement.clone();
        cache_built_time(&mut replacement, &timed);
        assert_eq!(replacement, expected);
    }
    let mut original = json!({"built":1});
    cache_built_time(&mut original, &timed);
    assert_eq!(original, timed);
}

struct ToolpathChunkSink(mpsc::Sender<io::Result<Bytes>>);

impl Write for ToolpathChunkSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let len = bytes.len().min(TOOLPATH_CHUNK_BYTES);
        self.0
            .blocking_send(Ok(Bytes::copy_from_slice(&bytes[..len])))
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(len)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn toolpath_body(
    write: impl FnOnce(&mut io::BufWriter<ToolpathChunkSink>) -> io::Result<()> + Send + 'static,
) -> Body {
    let (sender, receiver) = mpsc::channel(4);
    tokio::task::spawn_blocking(move || {
        let mut writer =
            io::BufWriter::with_capacity(TOOLPATH_CHUNK_BYTES, ToolpathChunkSink(sender));
        if let Err(error) = write(&mut writer).and_then(|()| writer.flush()) {
            // Don't flush JSON buffered after the failure.
            let (sink, _) = writer.into_parts();
            let _ = sink.0.blocking_send(Err(error));
        }
    });
    Body::from_stream(stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|chunk| (chunk, receiver))
    }))
}

#[cfg(test)]
#[tokio::test]
async fn toolpath_json_is_streamed_in_bounded_chunks() {
    use axum::body::HttpBody;
    use std::{future::poll_fn, pin::Pin};

    let payload = "a".repeat(3 * TOOLPATH_CHUNK_BYTES);
    let expected = payload.clone();
    let mut body = toolpath_body(move |writer| {
        serde_json::to_writer(writer, &json!({"ops":[{"segments":payload}]}))?;
        Ok(())
    });
    let mut received = Vec::new();
    let mut count = 0;
    while let Some(frame) = poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
        let data = frame.unwrap().into_data().unwrap();
        assert!(data.len() <= TOOLPATH_CHUNK_BYTES);
        received.extend_from_slice(&data);
        count += 1;
    }
    assert!(count >= 4);
    let decoded: Value = serde_json::from_slice(&received).unwrap();
    assert_eq!(decoded["ops"][0]["segments"], expected);
}

fn header_revision(value: &HeaderValue) -> Option<u64> {
    value.to_str().ok()?.trim().trim_matches('"').parse().ok()
}

fn expected(headers: &HeaderMap, body: &mut Value) -> Result<Option<u64>, ApiError> {
    let header = headers
        .get(header::IF_MATCH)
        .map(|value| {
            header_revision(value)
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

pub(crate) fn check_rev(state: &JobState, rev: Option<u64>) -> Result<(), ApiError> {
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
    let started = Instant::now();
    let expected_rev = expected(&headers, &mut edit.body)?;
    let edits_geometry_groups = edit.body.get("groupOverrides").is_some();
    if edits_geometry_groups && edit.action != "edit" {
        return Err(ApiError::invalid(
            "Set geometry group overrides on an existing operation.",
        ));
    }
    if edits_geometry_groups && expected_rev.is_none() {
        return Err(ApiError::new(
            StatusCode::PRECONDITION_REQUIRED,
            "Name the job revision with If-Match or rev before editing geometry groups.",
        ));
    }
    let job = app.find_job(&id).await?;
    // The client follows the plan through events and can edit again meanwhile.
    let respond_async = headers
        .get("prefer")
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"respond-async"));
    let action = edit.action;
    let applied = (action == "apply")
        .then(|| edit.body["preview"].as_str().map(str::to_owned))
        .flatten();
    // The edit, its checks and the saved file run on a blocking thread, so
    // the async workers keep serving other requests meanwhile.
    let (rev, previous, extra, replanning) = {
        let (app, job, id) = (app.clone(), job.clone(), id.clone());
        tokio::task::spawn_blocking(move || -> Result<_, ApiError> {
            let mut state = job.lock()?;
            if state.closed {
                return Err(preview::unknown());
            }
            if job.preview.is_some() && !preview::edits(edit.action, &edit.body) {
                return Err(preview::job_wide());
            }
            check_rev(&state, expected_rev)?;
            if state.working && state.part.is_none() {
                return Err(ApiError::new(
                    StatusCode::TOO_EARLY,
                    "Wait for the current plan before editing",
                ));
            }
            // The preview being applied stays locked until the job has
            // taken its draft, so no edit of it is lost or half applied.
            let applying = match edit.action {
                "apply" => Some(preview::find(&app, &job, &edit.body)?),
                _ => None,
            };
            let mut applying_state = applying
                .as_ref()
                .map(|preview| preview.lock())
                .transpose()?;
            let mut label = if edits_geometry_groups {
                "Edit geometry group".to_owned()
            } else {
                edit.label.to_owned()
            };
            let (mut settled, mut focus) = (None, edit.target.clone());
            let part = state.read_part()?;
            // A geometry pick is checked against the features of the last plan
            // with the same setups, so picking goes on while a plan is made.
            // Accepting a finding needs that finding's own plan. Any other edit
            // replaces the plan in progress.
            let picks = if edit.action == "batch" {
                workbench::batch_needs_plan(state.editable_draft(), &edit.body)
            } else {
                workbench::needs_pick_plan(
                    state.editable_draft(),
                    edit.action,
                    edit.target.as_deref(),
                    &edit.body,
                )
            };
            let prior = if picks && !edits_geometry_groups {
                state.pick_plan(&part)
            } else {
                state.current_plan()
            };
            if state.working && (edit.action == "accept" || picks && prior.is_none()) {
                return Err(ApiError::new(
                    StatusCode::TOO_EARLY,
                    "Wait for the current plan before editing",
                ));
            }
            let rev = state.rev + 1;
            let before = state.snapshot(&id);
            let mut draft = state.editable_draft().clone();
            // The shop as it is now, for a job limited to its tools.
            draft.shop_tools = workbench::shop::tools(&app);
            let extra = match edit.action {
                "restore" => {
                    draft = crate::draft::read_draft(edit.body).map_err(ApiError::job_file)?;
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
                                    || problem["regionFingerprint"].as_str() == Some(pid)
                                    || problem["finding"].as_str() == Some(pid)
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
                    if let Some(review) = output::region_review_key(problem) {
                        let setup = problem["setup"].as_str().expect("verified stock setup");
                        draft
                            .stock_reviews
                            .entry(setup.into())
                            .or_default()
                            .insert(review);
                    } else {
                        draft.accepted.insert(problem_key(problem));
                    }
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
                "apply" => {
                    let (preview, preview_state) = applying
                        .as_deref()
                        .zip(applying_state.as_deref())
                        .expect("locked preview");
                    draft = preview::take(&state, preview, preview_state, &edit.body)?;
                    draft.shop_tools = workbench::shop::tools(&app);
                    label = preview::label(preview_state, &edit.body);
                    settled = preview_state.settled_plan();
                    focus = preview_state.focus.clone();
                    json!({})
                }
                "method" => draft
                    .change_method(edit.target.as_deref().unwrap_or(""), &edit.body)
                    .map_err(ApiError::invalid)?,
                "batch" => workbench::apply_batch(&mut draft, &edit.body, prior, &part)?,
                action => workbench::apply_edit(
                    &mut draft,
                    action,
                    edit.target.as_deref(),
                    &edit.body,
                    prior,
                    &part,
                )?,
            };
            draft.stamp_authoring();
            app.save(&job, rev, &draft)?;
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
                    JobState::push_history(&mut state.undo, (label, prior_draft));
                    state.redo.clear();
                }
            }
            job.begin_revision(&mut state, draft, rev);
            if let Some(settled) = settled {
                state.adopt(settled);
            }
            if let (Some(preview), Some(preview_state)) = (&applying, applying_state.as_deref_mut())
            {
                state.apply_work(preview_state);
                preview.close(preview_state);
            }
            state.focus = focus;
            let replanning = respond_async.then(|| job.client_snapshot(&mut state, "edit"));
            Ok((rev, before, extra, replanning))
        })
        .await
        .map_err(ApiError::internal)??
    };
    if let Some(preview) = applied {
        app.forget_preview(&preview);
    }
    log_timing(rev, "authoring mutation", started);
    let plan = app.start_plan(&job, rev, None, action);
    let snapshot = match replanning {
        Some(snapshot) => snapshot,
        // The snapshot describes this committed edit even if another client has
        // edited the job since publication. A conflict here would invite a replay.
        None => match plan.await.map_err(ApiError::internal)? {
            Some(snapshot) => snapshot,
            // A later edit replaced this plan.
            None => job.client_snapshot(&mut *job.lock()?, "edit"),
        },
    };
    let planned = snapshot["planning"] == false;
    let mut result = json!({
        "rev":rev, "job":snapshot,
        "changed":planned.then(|| presentation::changed(&previous, &snapshot)),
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
    log_timing(rev, "edit response", started);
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
job_edit!(bulk_feeds, "bulk_feeds", "Edit cutting values in bulk");
job_edit!(reorder, "reorder", "Reorder operations");
job_edit!(setup, "setup", "Add setup");

async fn save_tool(
    State(app): State<Arc<App>>,
    Path((id, tool)): Path<(String, String)>,
    headers: HeaderMap,
    JsonInput(body): JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    mutate(
        app,
        id,
        headers,
        Edit {
            action: "tool",
            label: "Change job tool library",
            target: Some(tool),
            body,
        },
    )
    .await
}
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
targeted_edit!(change_method, "method", "Change operation method");
targeted_edit!(accept, "accept", "Accept verification note");
targeted_edit!(edit_setup, "setupEdit", "Edit setup");
job_edit!(pick_bodies, "bodies", "Pick bodies");

/// Match a changed STEP (`file`), or another product of the job's STEP
/// (`product`), to the job's part. The report says which faces and edges
/// are kept, moved or lost, and which setups and operations lose a pick.
/// With `apply=true` the job opens on the new model as a new job.
async fn reimport(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    // A preview's draft opens as a job only by being applied.
    preview::published(&*app.find_job(&id).await?)?;
    let mut multipart = Multipart::from_request(request, &app)
        .await
        .map_err(|error| ApiError::new(error.status(), error.body_text()))?;
    let (mut step, mut product, mut mesh_limit, mut apply) = (None, None, None, false);
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|error| ApiError::new(error.status(), error.body_text()))?
    {
        match field.name() {
            Some("apply") => {
                apply = field
                    .text()
                    .await
                    .map_err(|error| ApiError::new(error.status(), error.body_text()))?
                    == "true";
            }
            Some("occurrence" | "instance" | "body") => {
                return Err(ApiError::invalid(
                    "Only the first occurrence of a STEP product can be machined",
                ));
            }
            Some("product") => {
                let text = field
                    .text()
                    .await
                    .map_err(|error| ApiError::new(error.status(), error.body_text()))?;
                product = Some(
                    text.parse::<usize>()
                        .map_err(|_| ApiError::invalid("product must be a product index"))?,
                );
            }
            Some("meshLimitMm") => {
                let text = field
                    .text()
                    .await
                    .map_err(|error| ApiError::new(error.status(), error.body_text()))?;
                let limit = if text == "default" {
                    None
                } else {
                    Some(text.parse::<f64>().map_err(|_| {
                        ApiError::invalid("Enter a mesh deflection limit in millimetres.")
                    })?)
                };
                chipwise_cam::StepReference::validate_mesh_limit(limit)
                    .map_err(ApiError::invalid)?;
                mesh_limit = Some(limit);
            }
            Some("file") => {
                let filename = field.file_name().unwrap_or("part.step").to_owned();
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|error| ApiError::new(error.status(), error.body_text()))?;
                step = Some((filename, bytes.to_vec()));
            }
            _ => {}
        }
    }
    let result =
        tokio::task::spawn_blocking(move || app.reimport(&id, step, product, mesh_limit, apply))
            .await
            .map_err(ApiError::internal)??;
    Ok(Json(result))
}

/// The part's solids, and which the job machines, holds as stock or uses
/// as its fixture. An unpicked slot is generated.
async fn bodies(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let job = app.find_job(&id).await?;
    let state = job.lock()?;
    let part = state.read_part()?;
    Ok(Json(json!({
        "rev": state.rev,
        "bodies": chipwise_cam::bodies::summary(&part),
        "product": chipwise_cam::bodies::product(&part),
        "selection": state.draft.engine.bodies,
    })))
}
targeted_edit!(delete_setup, "setupDelete", "Delete setup");
/// A setup as an edit would leave it, for live dragging and hovering. Reads
/// the job and applies nothing.
async fn setup_preview(
    State(app): State<Arc<App>>,
    Path((id, setup)): Path<(String, String)>,
    JsonInput(body): JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    let job = app.find_job(&id).await?;
    let state = job.lock()?;
    let part = state.read_part()?;
    let mut preview = state
        .draft
        .setup_preview(&setup, &body, &part)
        .map_err(ApiError::invalid)?;
    preview["rev"] = json!(state.rev);
    Ok(Json(preview))
}

#[derive(Clone)]
struct ErrorJob(String);

macro_rules! history {
    ($handler:ident, $label:literal) => {
        async fn $handler(
            State(app): State<Arc<App>>,
            headers: HeaderMap,
            JsonInput(mut body): JsonInput<Value>,
        ) -> Result<Json<Value>, Response> {
            let id = body
                .as_object_mut()
                .and_then(|body| body.remove("jobId"))
                .and_then(|id| id.as_str().map(str::to_owned))
                .ok_or_else(|| ApiError::invalid("jobId is required").into_response())?;
            mutate(
                app,
                id.clone(),
                headers,
                Edit {
                    action: stringify!($handler),
                    label: $label,
                    target: None,
                    body,
                },
            )
            .await
            .map_err(|error| {
                let mut response = error.into_response();
                response.extensions_mut().insert(ErrorJob(id));
                response
            })
        }
    };
}
history!(undo, "Undo");
history!(redo, "Redo");

async fn read_file(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> Result<Json<Draft>, ApiError> {
    let job = app.find_job(&id).await?;
    preview::published(&job)?;
    let state = job.lock()?;
    job.record(
        state.rev,
        "export_downloaded",
        || json!({"kind":"job_file"}),
    );
    Ok(Json(state.download_draft()))
}

async fn verification(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let job = app.find_job(&id).await?;
    let state = job.lock()?;
    Ok(Json(state.verification.as_ref().map_or_else(
        || {
            if state
                .current_plan()
                .is_some_and(|plan| !plan.has_toolpaths())
            {
                return output::empty_verification(state.rev, false, state.verification_pct);
            }
            json!({"rev":state.rev, "current":false, "pct":state.verification_pct, "problems":[],
            "deviationMesh":state.current_plan().map(|_| job.deviation_url(state.rev))})
        },
        output::verification_response,
    )))
}

async fn verify(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Option<Json<Value>>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let mut body = body.map_or_else(|| json!({}), |Json(value)| value);
    let job = app.find_job(&id).await?;
    let (rev, program_empty) = {
        let state = job.lock()?;
        check_rev(&state, expected(&headers, &mut body)?)?;
        (state.rev, !state.require_plan()?.has_toolpaths())
    };
    if !app.start_verification(&job, rev) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "Job changed before verification started",
        ));
    }
    let pct = {
        let state = job.lock()?;
        check_rev(&state, Some(rev))?;
        state.verification_pct
    };
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "rev":rev, "pct":pct, "changed":{"opsRecalculated":0, "opsNoTool":[]},
            "programEmpty":program_empty, "programMessage":program_empty.then_some(NO_TOOLPATHS),
        })),
    ))
}

#[derive(Deserialize)]
struct SimulationQuery {
    rev: Option<u64>,
    setup: Option<String>,
    resolution: Option<i64>,
    /// While the revision is still being planned: simulate the toolpaths made
    /// so far. 0 asks for the latest; a volume names the one its manifest had.
    built: Option<u64>,
}

/// Use the same plan revision and replay grid as the returned simulation.
/// An explicit display resolution never changes the swept stock.
fn display_resolution(
    requested: Option<i64>,
    planned: &Planned,
    playback: &SetupPlayback,
) -> usize {
    match requested {
        Some(value) => value.clamp(32, 384) as usize,
        None => planned
            .job
            .stock_accuracy
            .volume_resolution(playback.as_ref().grid().dims),
    }
}

fn simulation_setup<'a>(
    planned: &'a Planned,
    query: &SimulationQuery,
) -> Result<&'a str, ApiError> {
    geometry::display_setup(planned, query.setup.as_deref()).map_err(ApiError::invalid)?["id"]
        .as_str()
        .ok_or_else(|| ApiError::internal("Plan is missing a setup ID"))
}

fn setup_has_toolpaths(planned: &Planned, setup: &str) -> bool {
    planned
        .programs
        .iter()
        .any(|program| program.setup == setup && !program.toolpaths.is_empty())
}

/// Run `response` on the verification replay of a setup. This waits its
/// turn behind the verifier; playback does not go through here.
async fn with_simulation<T: Send + 'static>(
    app: &Arc<App>,
    job: Arc<Session>,
    query: SimulationQuery,
    response: impl FnOnce(u64, &str, &SetupSimulation, &AtomicBool) -> Result<T, String>
    + Send
    + 'static,
) -> Result<T, ApiError> {
    let (rev, setup, planned, part, run, cache) = {
        let state = job.lock()?;
        check_rev(&state, query.rev)?;
        let plan = state.require_plan()?;
        let setup = simulation_setup(&plan, &query)?.to_owned();
        if !setup_has_toolpaths(&plan, &setup) {
            return Err(ApiError::invalid(NO_TOOLPATHS));
        }
        let run = state.verification_run();
        let cache = app.simulation_cache(&job.id, state.rev, &run, &plan);
        (
            state.rev,
            setup,
            plan,
            state.part.clone().expect("planned part"),
            run,
            cache,
        )
    };
    let still_current = || check_rev(&*job.lock()?, Some(rev));
    let work_job = job.clone();
    let result = app
        .run_simulation_work(&run, move || {
            {
                let state = work_job.lock()?;
                check_rev(&state, Some(rev))?;
                state.require_plan()?;
            }
            let simulation = cache
                .get(rev, &setup, &part, &planned)
                .map_err(|error| ApiError::invalid(error.to_string()))?;
            response(rev, &setup, &simulation, cache.canceled()).map_err(ApiError::invalid)
        })
        .await;
    still_current()?;
    result
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, "Simulation revision was superseded"))?
}

/// What the verification of this revision has to add to a setup's playback.
struct PlaybackChecks {
    problems: Vec<Value>,
    replay: Option<Arc<SetupSimulation>>,
}

/// Run `response` on the playback of a published plan's setup.
///
/// Playback needs only the toolpaths, so it neither waits for verification
/// nor queues behind it. With `with_checks`, verification is started if it
/// has not been, and whatever it has already reported for this revision is
/// handed over with the playback: nothing while it is still running.
async fn with_playback<T: Send + 'static>(
    app: &Arc<App>,
    job: Arc<Session>,
    query: SimulationQuery,
    response: impl FnOnce(
        u64,
        &str,
        &SetupPlayback,
        &Planned,
        Option<Checked<'_>>,
        &presentation::DiagnosticLabels,
        &AtomicBool,
    ) -> Result<T, String>
    + Send
    + 'static,
    with_checks: bool,
) -> Result<T, ApiError> {
    let (rev, setup, planned, part, draft, run, cache) = {
        let state = job.lock()?;
        check_rev(&state, query.rev)?;
        let plan = state.require_plan()?;
        let setup = simulation_setup(&plan, &query)?.to_owned();
        if !setup_has_toolpaths(&plan, &setup) {
            return Err(ApiError::invalid(NO_TOOLPATHS));
        }
        let run = state.verification_run();
        let cache = app.simulation_cache(&job.id, state.rev, &run, &plan);
        (
            state.rev,
            setup,
            plan,
            state.part.clone().expect("planned part"),
            state.draft.clone(),
            run,
            cache,
        )
    };
    let still_current = || check_rev(&*job.lock()?, Some(rev));
    let work_job = job.clone();
    let result = app
        .run_playback_work(&run, move || {
            let playback = cache
                .playback(rev, &setup, &part, &planned)
                .map_err(|error| ApiError::invalid(error.to_string()))?;
            // Read the report after the playback is made, so a verification
            // that finished meanwhile is not missed.
            let report = {
                let state = work_job.lock()?;
                check_rev(&state, Some(rev))?;
                state.require_plan()?;
                with_checks.then(|| state.verification.clone()).flatten()
            };
            let checks = report
                .map(|report| {
                    let response = output::verification_response(&report);
                    let mut problems: Vec<_> = response["problems"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|problem| problem["setup"] == setup)
                        .cloned()
                        .collect();
                    geometry::reframe_problems(&planned, &setup, &mut problems)
                        .map_err(ApiError::invalid)?;
                    let replay = cache.completed(&setup);
                    playback.retime(&mut problems, replay.as_deref());
                    Ok::<_, ApiError>(PlaybackChecks { problems, replay })
                })
                .transpose()?;
            let labels = presentation::DiagnosticLabels::new(Some(&draft), Some(&planned));
            let checked = checks.as_ref().map(|checks| Checked {
                problems: &checks.problems,
                replay: checks.replay.as_deref(),
            });
            response(
                rev,
                &setup,
                &playback,
                &planned,
                checked,
                &labels,
                cache.canceled(),
            )
            .map_err(ApiError::invalid)
        })
        .await;
    // The playback on screen comes first; verification shares the
    // workers, so it starts once the playback is made.
    if with_checks {
        app.start_verification(&job, rev);
    }
    still_current()?;
    result
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, "Simulation revision was superseded"))?
}

/// An unversioned request can follow the latest playback. A volume or
/// load report for a specific prefix cannot use the published plan.
fn wants_partial(job: &Session, query: &SimulationQuery) -> Result<bool, ApiError> {
    let state = job.lock()?;
    check_rev(&state, query.rev)?;
    if let Some(version) = query.built.filter(|v| *v != 0) {
        check_partial(&state, version)?;
    }
    Ok(query.built.is_some() && state.require_plan().is_err())
}

fn check_partial(state: &JobState, version: u64) -> Result<(), ApiError> {
    if state.working
        && state.built.rev == state.rev
        && state.built.version == version
        && !state.built.ops.is_empty()
    {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::CONFLICT,
            "Partial playback was replaced",
        ))
    }
}

/// Run `response` on the simulation of the toolpaths made so far.
async fn with_partial_simulation<T: Send + 'static>(
    app: &Arc<App>,
    job: Arc<Session>,
    query: SimulationQuery,
    response: impl FnOnce(u64, &str, u64, &SetupPlayback, &Planned, &AtomicBool) -> Result<T, String>
    + Send
    + 'static,
) -> Result<Option<T>, ApiError> {
    let (rev, version, setup, planned, simulations, part, run) = {
        let mut state = job.lock()?;
        check_rev(&state, query.rev)?;
        let rev = state.rev;
        let part = state.read_part()?;
        let run = state.verification_run();
        if let Some(version) = query.built.filter(|v| *v != 0) {
            check_partial(&state, version)?;
        }
        let partial = state.partial_simulation(app)?;
        let setup = simulation_setup(&partial.planned, &query)?.to_owned();
        if !setup_has_toolpaths(&partial.planned, &setup) {
            return Ok(None);
        }
        (
            rev,
            partial.version,
            setup,
            partial.planned.clone(),
            partial.simulations.clone(),
            part,
            run,
        )
    };
    let result = app
        .run_playback_work(&run, move || {
            let simulation = simulations
                .playback(rev, &setup, &part, &planned)
                .map_err(|error| ApiError::invalid(error.to_string()))?;
            response(
                rev,
                &setup,
                version,
                &simulation,
                &planned,
                simulations.canceled(),
            )
            .map_err(ApiError::invalid)
        })
        .await;
    let state = job.lock()?;
    check_rev(&state, Some(rev))?;
    check_partial(&state, version)?;
    result
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, "Simulation revision was superseded"))?
        .map(Some)
}

async fn partial_simulation(
    app: &Arc<App>,
    id: &str,
    job: Arc<Session>,
    query: SimulationQuery,
) -> Result<Response, ApiError> {
    let requested = query.resolution;
    let draft = job.lock()?.draft.clone();
    let id = id.to_owned();
    let bytes = with_partial_simulation(app, job, query, move |rev, setup, version, simulation, planned, _| {
        let resolution = display_resolution(requested, planned, simulation);
        let url = format!(
            "/api/jobs/{id}/sim/volume?rev={rev}&setup={setup}&resolution={resolution}&built={version}"
        );
        let labels = presentation::DiagnosticLabels::new(Some(&draft), Some(planned));
        let mut manifest = simulation.manifest(rev, setup, url, resolution, None, &labels);
        manifest["partial"] = json!(true);
        manifest["built"] = json!(version);
        serde_json::to_vec(&manifest).map_err(|error| error.to_string())
    })
    .await?;
    Ok(match bytes {
        Some(bytes) => ([(header::CONTENT_TYPE, "application/json")], bytes).into_response(),
        None => Json(json!({"programEmpty":true, "programMessage":NO_TOOLPATHS, "partial":true}))
            .into_response(),
    })
}

async fn simulation(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<SimulationQuery>,
) -> Result<Response, ApiError> {
    let job = app.find_job(&id).await?;
    if wants_partial(&job, &query)? {
        return partial_simulation(&app, &id, job, query).await;
    }
    {
        let state = job.lock()?;
        check_rev(&state, query.rev)?;
        let planned = state.require_plan()?;
        let setup = simulation_setup(&planned, &query)?;
        if !setup_has_toolpaths(&planned, setup) {
            return Ok(Json(json!({
                "rev":state.rev, "setup":setup, "programEmpty":true, "programMessage":NO_TOOLPATHS,
            }))
            .into_response());
        }
    }
    let requested = query.resolution;
    let bytes = with_playback(
        &app,
        job,
        query,
        move |rev, setup, playback, planned, checked, labels, _| {
            let resolution = display_resolution(requested, planned, playback);
            let started = Instant::now();
            let url = format!(
                "/api/jobs/{id}/sim/volume?rev={rev}&setup={setup}&resolution={resolution}"
            );
            let bytes = serde_json::to_vec(&playback.manifest(
                rev,
                setup,
                url,
                resolution,
                checked.as_ref(),
                labels,
            ));
            log_timing(rev, "simulation manifest serialization", started);
            bytes.map_err(|error| error.to_string())
        },
        true,
    )
    .await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}

/// Load estimates are optional. They read the exact playback sweep and
/// never start verification or change a release decision.
async fn simulation_loads(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<SimulationQuery>,
) -> Result<Response, ApiError> {
    let job = app.find_job(&id).await?;
    let render = |rev: u64,
                  setup: &str,
                  built: Option<u64>,
                  playback: &SetupPlayback,
                  planned: &Planned,
                  canceled: &AtomicBool| {
        let mut report = crate::simulation::loads::loads(playback, planned, canceled)
            .map_err(|error| error.to_string())?;
        report["rev"] = json!(rev);
        report["setup"] = json!(setup);
        if let Some(version) = built {
            report["built"] = json!(version);
        }
        serde_json::to_vec(&report).map_err(|error| error.to_string())
    };
    let bytes = if wants_partial(&job, &query)? {
        with_partial_simulation(
            &app,
            job,
            query,
            move |rev, setup, version, playback, planned, canceled| {
                render(rev, setup, Some(version), playback, planned, canceled)
            },
        )
        .await?
        .ok_or_else(|| ApiError::invalid(NO_TOOLPATHS))?
    } else {
        if query.built.is_some() {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "Partial playback was replaced",
            ));
        }
        with_playback(
            &app,
            job,
            query,
            move |rev, setup, playback, planned, _, _, canceled| {
                render(rev, setup, None, playback, planned, canceled)
            },
            false,
        )
        .await?
    };
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}

/// A local section is tied to a completed plan, even while its independent
/// verification is pending. A provisional motion index is never interchangeable
/// with the same index in a completed setup.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SectionQuery {
    rev: u64,
    setup: String,
    plane: String,
    x: f64,
    y: f64,
    z: f64,
    span: f64,
    clock: f64,
    op: Option<String>,
}

async fn simulation_section(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(request): Query<SectionQuery>,
) -> Result<Response, ApiError> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use chipwise::replay::SectionPlane;

    let plane = match request.plane.as_str() {
        "XY" => SectionPlane::Xy,
        "XZ" => SectionPlane::Xz,
        "YZ" => SectionPlane::Yz,
        _ => return Err(ApiError::invalid("Choose an XY, XZ or YZ section.")),
    };
    let job = app.find_job(&id).await?;
    let query = SimulationQuery {
        rev: Some(request.rev),
        setup: Some(request.setup),
        resolution: None,
        built: None,
    };
    let center = [request.x, request.y, request.z];
    let section = with_playback(
        &app,
        job,
        query,
        move |rev, setup, playback, _, _, _, canceled| {
            let highlighted = request
                .op
                .as_ref()
                .map(|id| {
                    playback
                        .native
                        .ops
                        .iter()
                        .position(|op| op == id)
                        .ok_or("The selected operation is not in this setup's playback.")
                })
                .transpose()?;
            let result = playback
                .native
                .inspect_stock(plane, center, request.span, request.clock, canceled)
                .map_err(|error| crate::simulation::SimulationError::from(error).to_string())?;
            // One byte per sample, bottom row first. Bit 0 is material.
            // Bits 1–2 are the independent target (outside, inside, unknown).
            // Bit 3 identifies removal by the selected operation so far.
            let pixels: Vec<_> = result
                .stock
                .into_iter()
                .zip(result.target)
                .zip(result.removed_by)
                .map(|((stock, target), owner)| {
                    let removed = highlighted.is_some() && owner == highlighted;
                    stock | (target << 1) | (u8::from(removed) << 3)
                })
                .collect();
            Ok(json!({
                "rev": rev, "setup": setup, "source": "planned",
                "plane": request.plane, "center": center, "span": request.span,
                "clock": request.clock, "pitchMm": result.pitch_mm, "size": result.size,
                "wholeCutMm3":highlighted.and_then(|op| playback.cut_volume(op)),
                "op":request.op, "pixels": STANDARD.encode(pixels),
            }))
        },
        false,
    )
    .await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(section)).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RegionQuery {
    rev: u64,
    setup: String,
    min_x: f64,
    min_y: f64,
    min_z: f64,
    max_x: f64,
    max_y: f64,
    max_z: f64,
    clock: f64,
}

async fn simulation_region(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(request): Query<RegionQuery>,
) -> Result<Response, ApiError> {
    use chipwise::replay::{RegionUncertainty, StockRegion};

    let job = app.find_job(&id).await?;
    let query = SimulationQuery {
        rev: Some(request.rev),
        setup: Some(request.setup),
        resolution: None,
        built: None,
    };
    let min = [request.min_x, request.min_y, request.min_z];
    let max = [request.max_x, request.max_y, request.max_z];
    let result = with_playback(
        &app,
        job,
        query,
        move |rev, setup, playback, _, _, _, canceled| {
            let result = playback
                .native
                .inspect_region(min, max, request.clock, canceled)
                .map_err(|error| crate::simulation::SimulationError::from(error).to_string())?;
            let (status, reason, witness) = match result {
                StockRegion::OutsideBlank => ("clear", "outsideBlank", None),
                StockRegion::Covered => ("clear", "covered", None),
                StockRegion::InteriorPoint(p) => ("material", "interiorPoint", Some(p)),
                StockRegion::Unresolved(why) => (
                    "unresolved",
                    match why {
                        RegionUncertainty::History => "history",
                        RegionUncertainty::Motion => "motion",
                        RegionUncertainty::Boundary => "boundary",
                        RegionUncertainty::Budget => "budget",
                    },
                    None,
                ),
            };
            Ok(json!({
                "rev": rev, "setup": setup, "source": "planned",
                "min": min, "max": max, "clock": request.clock,
                "status": status, "reason": reason, "witness": witness,
            }))
        },
        false,
    )
    .await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(result)).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SurfaceQuery {
    rev: u64,
    setup: String,
    x: f64,
    y: f64,
    z: f64,
    nx: f64,
    ny: f64,
    nz: f64,
    reach: f64,
    clock: f64,
}

async fn simulation_surface(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(request): Query<SurfaceQuery>,
) -> Result<Response, ApiError> {
    use chipwise::replay::SurfaceStock;

    let job = app.find_job(&id).await?;
    let query = SimulationQuery {
        rev: Some(request.rev),
        setup: Some(request.setup),
        resolution: None,
        built: None,
    };
    let point = [request.x, request.y, request.z];
    let normal = [request.nx, request.ny, request.nz];
    let result = with_playback(
        &app,
        job,
        query,
        move |rev, setup, playback, _, _, _, canceled| {
            let result = playback
                .native
                .inspect_surface(point, normal, request.reach, request.clock, canceled)
                .map_err(|error| crate::simulation::SimulationError::from(error).to_string())?;
            let (state, thickness) = match result.stock {
                SurfaceStock::Estimated(mm) => ("estimated", Some(mm)),
                SurfaceStock::NoneDetected => ("none_detected", None),
                SurfaceStock::AtLimit => ("at_limit", None),
                SurfaceStock::TargetBoundary => ("target_boundary", None),
                SurfaceStock::UnresolvedSurface => ("unresolved_surface", None),
            };
            Ok(json!({
                "rev": rev, "setup": setup, "source": "planned",
                "point": point, "normal": normal, "reach": request.reach, "clock": request.clock,
                "state": state, "thicknessMm": thickness, "pitchMm": result.pitch_mm,
                "sampleMm": result.sample_mm, "meshDeflectionMm": result.mesh_deflection_mm,
            }))
        },
        false,
    )
    .await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(result)).into_response())
}

async fn simulation_volume(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<SimulationQuery>,
) -> Result<Response, ApiError> {
    let job = app.find_job(&id).await?;
    let requested = query.resolution;
    let bytes = if wants_partial(&job, &query)? {
        with_partial_simulation(
            &app,
            job,
            query,
            move |rev, _, _, simulation, planned, canceled| {
                simulation.volume(
                    rev,
                    display_resolution(requested, planned, simulation),
                    canceled,
                )
            },
        )
        .await?
        .ok_or_else(|| ApiError::invalid(NO_TOOLPATHS))?
    } else {
        with_playback(
            &app,
            job,
            query,
            move |rev, _, playback, planned, _, _, canceled| {
                playback.volume(
                    rev,
                    display_resolution(requested, planned, playback),
                    canceled,
                )
            },
            false,
        )
        .await?
    };
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response())
}

async fn deviation(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<SimulationQuery>,
) -> Result<Response, ApiError> {
    let job = app.find_job(&id).await?;
    let bytes = with_simulation(&app, job, query, |rev, _, simulation, canceled| {
        let started = Instant::now();
        let bytes = geometry::deviation(&simulation.stock, canceled);
        log_timing(rev, "simulation deviation mesh export", started);
        bytes
    })
    .await?;
    Ok(glb(bytes))
}

async fn post_program(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    JsonInput(mut body): JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    let requested_rev = expected(&headers, &mut body)?;
    let job = app.find_job(&id).await?;
    preview::published(&job)?;
    let (rev, part, planned, verification, verification_error, snapshot, key) = {
        let mut state = job.lock()?;
        job.record(
            state.rev,
            "post_requested",
            || json!({"requested_revision":requested_rev}),
        );
        check_rev(&state, requested_rev)?;
        let planned = state.require_plan()?;
        if !planned.has_toolpaths() {
            return Err(ApiError::invalid(NO_TOOLPATHS));
        }
        let rev = state.rev;
        let verification = state.verification.clone();
        let verification_error = state.verification_error.clone();
        // An in-progress verification never shares a key with a finished check, even if
        // the editing revision and post options are identical.
        let key = format!(
            "{:x}",
            Sha256::digest(
                json!([&id, rev, &body, &verification, &verification_error]).to_string()
            )
        );
        if let Some(response) = state.saved_post(&key).map(|post| post.response.clone()) {
            state.latest_post = Some(key);
            record_post(&job, rev, &response, true);
            return Ok(Json(response));
        }
        let snapshot = state.snapshot(&id);
        job.phase(&mut state, "posting", 0);
        let part = state.part.clone().expect("planned part");
        (
            rev,
            part,
            planned,
            verification,
            verification_error,
            snapshot,
            key,
        )
    };
    let base = format!("/api/jobs/{id}/posted/{key}");
    let post_verification = verification.clone();
    let replayed = app.replayed(&id, rev);
    let mut posted = tokio::task::spawn_blocking(move || {
        output::post(
            &part,
            &planned,
            &snapshot,
            &body,
            rev,
            &base,
            post_verification.as_ref(),
            &|setup| replayed.as_ref()?.completed(setup)?.lowering.clone(),
        )
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::invalid)?;
    let mut state = job.lock()?;
    check_rev(&state, Some(rev))?;
    if state.verification != verification || state.verification_error != verification_error {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "Verification changed during posting. Retry with the current report.",
        ));
    }
    posted.response["changed"] = json!({"opsRecalculated":0, "opsNoTool":[]});
    posted.response["postKey"] = json!(key);
    let response = posted.response.clone();
    if state.saved_post(&key).is_none() {
        state.save_post(key, posted);
    } else {
        state.latest_post = Some(key);
    }
    job.phase(&mut state, "posting", 100);
    record_post(&job, rev, &response, false);
    Ok(Json(response))
}

fn record_post(job: &Session, rev: u64, response: &Value, cached: bool) {
    job.record(rev, "post_completed", || json!({
        "eligible":response["export"]["eligible"], "file_count":response["files"].as_array().map_or(0, Vec::len),
        "cached":cached,
    }));
}

async fn program(
    State(app): State<Arc<App>>,
    Path((id, key, name)): Path<(String, String, String)>,
) -> Result<Response, ApiError> {
    let job = app.find_job(&id).await?;
    preview::published(&job)?;
    let state = job.lock()?;
    let (revision, text) = state
        .saved_post(&key)
        .and_then(|post| {
            post.files
                .iter()
                .find(|(file, _)| *file == name)
                .map(|(_, text)| {
                    (
                        post.response["rev"].as_u64().unwrap_or(state.rev),
                        text.clone(),
                    )
                })
        })
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Unknown posted file"))?;
    job.record(revision, "export_downloaded", || json!({"kind":"program"}));
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response())
}

#[derive(Deserialize)]
struct SetupSheetQuery {
    download: Option<String>,
    post: Option<String>,
}

async fn setup_sheet(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<SetupSheetQuery>,
    uri: Uri,
) -> Result<Response, ApiError> {
    let job = app.find_job(&id).await?;
    preview::published(&job)?;
    let (snapshot, verification, post) = {
        let state = job.lock()?;
        let posted = match &query.post {
            Some(key) => Some(
                state
                    .saved_post(key)
                    .filter(|post| post.response["rev"] == state.rev)
                    .ok_or_else(|| {
                        ApiError::new(
                            StatusCode::NOT_FOUND,
                            "This posted program is no longer current",
                        )
                    })?,
            ),
            None => state
                .latest_post()
                .filter(|post| post.response["rev"] == state.rev),
        };
        (
            state.snapshot(&id),
            state.verification.clone(),
            posted.cloned(),
        )
    };
    let revision = snapshot["rev"].as_u64().expect("job snapshot revision");
    let sheet = output::setup_sheet(
        snapshot,
        verification.as_ref(),
        post.as_deref(),
        &chipwise_report::generated_at(),
        presentation::libraries(),
    )
    .map_err(ApiError::internal)?;
    let html = uri.path().ends_with(".html");
    let html_download = html && query.download.as_deref() == Some("1");
    let (content_type, body) = if html {
        (
            "text/html; charset=utf-8",
            if html_download {
                chipwise_report::render_html(&sheet)
            } else {
                let text = query.post.as_ref().map_or_else(
                    || "setup-sheet.txt".to_owned(),
                    |key| format!("setup-sheet.txt?post={key}"),
                );
                chipwise_report::render_html_with_text_link(&sheet, &text)
            },
        )
    } else if uri.path().ends_with(".json") {
        ("application/json", chipwise_report::render_json(&sheet))
    } else {
        (
            "text/plain; charset=utf-8",
            chipwise_report::render_text(&sheet),
        )
    };
    if !uri.path().ends_with("/summary.txt") {
        job.record(revision, "export_downloaded", || {
            json!({"kind":"setup_sheet", "download":html_download || uri.path().ends_with("/setup-sheet.txt")})
        });
    }
    let mut response = (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response();
    if html_download || uri.path().ends_with("/setup-sheet.txt") {
        let stem = chipwise_report::input::encode_segment(&sheet.stem);
        let extension = if html_download { "html" } else { "txt" };
        response.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename*=UTF-8''{stem}-setup-sheet.{extension}")
                .parse()
                .expect("percent-encoded filename is valid header text"),
        );
    }
    Ok(response)
}
