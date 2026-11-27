//! Local, synchronous-per-job STEP CAM API. Geometry and planning run off the HTTP executor.

use std::{
    collections::VecDeque,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    body::to_bytes,
    extract::{DefaultBodyLimit, FromRequest, Multipart, Path as RoutePath, Query, Request, State},
    http::{StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chipwise_cam::{Job, Part, Planned, analyse_step, plan, simulate};
use chipwise_post::{PostOptions, lookup, registry};
use include_dir::{Dir, include_dir};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tempfile::NamedTempFile;
use tokio::sync::Semaphore;

const MAX_STEP_BYTES: usize = 32 * 1024 * 1024;
const MAX_JSON_BYTES: usize = 2 * 1024 * 1024;
const CACHED_PARTS: usize = 8;
static WEB: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/../../cam/web");

#[derive(Clone)]
struct Uploaded {
    filename: String,
    part: Arc<Part>,
}

struct App {
    workspace: Option<PathBuf>,
    parts: Mutex<VecDeque<Uploaded>>,
    jobs: Mutex<std::collections::HashMap<String, Job>>,
    workers: Arc<Semaphore>,
}

pub fn router(workspace: Option<PathBuf>) -> io::Result<Router> {
    let workspace = workspace
        .map(|path| -> io::Result<PathBuf> {
            fs::create_dir_all(&path)?;
            path.canonicalize()
        })
        .transpose()?;
    let app = Arc::new(App {
        workspace,
        parts: Mutex::new(VecDeque::new()),
        jobs: Mutex::default(),
        workers: Arc::new(Semaphore::new(1)),
    });
    Ok(Router::new()
        .route(
            "/api/parts",
            post(upload).layer(DefaultBodyLimit::max(MAX_STEP_BYTES + 8192)),
        )
        .route("/api/catalog", get(catalog))
        .route("/api/plan", post(plan_route))
        .route("/api/simulate", post(simulate_route))
        .route("/api/post", post(post_route))
        .route("/api/jobs/{part_id}", get(load_job).put(save_job))
        .fallback(get(asset))
        .layer(DefaultBodyLimit::max(MAX_JSON_BYTES))
        .layer(middleware::from_fn(local_request))
        .with_state(app))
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
    let path = match uri.path() {
        "/" => "index.html",
        rest => rest.trim_start_matches('/'),
    };
    let Some(file) = WEB.get_file(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [(
            header::CONTENT_TYPE,
            mime_guess::from_path(path)
                .first_or_octet_stream()
                .to_string(),
        )],
        file.contents(),
    )
        .into_response()
}

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    message: String,
    details: Option<Value>,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            details: None,
        }
    }

    fn invalid(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, message)
    }

    fn internal(error: impl std::fmt::Display) -> Self {
        eprintln!("chipwise-cam: {error}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "Local CAM service error")
    }

    fn from_job_io(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::NotFound {
            Self::new(StatusCode::NOT_FOUND, "No saved job for this STEP")
        } else {
            Self::internal(error)
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({"error": self.message, "details": self.details})),
        )
            .into_response()
    }
}

struct JsonInput<T>(T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for JsonInput<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        Json::<T>::from_request(request, state)
            .await
            .map(|Json(value)| Self(value))
            .map_err(|error| ApiError::new(error.status(), error.body_text()))
    }
}

async fn process<T: Send + 'static>(
    app: &App,
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    let permit = Arc::clone(&app.workers).try_acquire_owned().map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "A CAM calculation is running. Retry when it finishes.",
        )
    })?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await
    .map_err(ApiError::internal)?
}

fn check_filename(name: &str) -> Result<String, String> {
    let suffix = Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("");
    if name.len() > 200
        || name.contains(['/', '\\'])
        || name.chars().any(char::is_control)
        || !(suffix.eq_ignore_ascii_case("step") || suffix.eq_ignore_ascii_case("stp"))
    {
        return Err("Expected a basename ending in .step or .stp".into());
    }
    Ok(name.into())
}

#[derive(Deserialize)]
struct UploadQuery {
    filename: Option<String>,
}

async fn upload(
    State(app): State<Arc<App>>,
    Query(query): Query<UploadQuery>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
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
            if field.name() == Some("file") {
                if step.is_some() {
                    return Err(ApiError::invalid("Upload one STEP file per request"));
                }
                let filename = check_filename(field.file_name().unwrap_or("part.step"))
                    .map_err(ApiError::invalid)?;
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|error| ApiError::new(error.status(), error.body_text()))?;
                step = Some((filename, bytes));
            }
        }
        step.ok_or_else(|| ApiError::invalid("Multipart upload requires a file field"))?
    } else {
        let filename = request
            .headers()
            .get("x-filename")
            .and_then(|name| name.to_str().ok())
            .or(query.filename.as_deref())
            .unwrap_or("part.step");
        let filename = check_filename(filename).map_err(ApiError::invalid)?;
        let bytes = to_bytes(request.into_body(), MAX_STEP_BYTES)
            .await
            .map_err(|_| {
                ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "STEP upload exceeds 32 MiB")
            })?;
        (filename, bytes)
    };
    if bytes.len() > MAX_STEP_BYTES {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "STEP upload exceeds 32 MiB",
        ));
    }
    let part = process(&app, move || {
        analyse_step(&bytes).map_err(ApiError::invalid)
    })
    .await?;
    let fingerprint = part.sha256.clone();
    let part = Arc::new(part);
    let mut parts = app.parts.lock().map_err(ApiError::internal)?;
    if let Some(index) = parts
        .iter()
        .position(|entry| entry.part.sha256 == fingerprint)
    {
        parts.remove(index);
    }
    parts.push_front(Uploaded {
        filename: filename.clone(),
        part: Arc::clone(&part),
    });
    parts.truncate(CACHED_PARTS);
    drop(parts);

    let mut response = part.summary();
    response["part_id"] = json!(fingerprint);
    response["sha256"] = json!(fingerprint);
    response["filename"] = json!(filename);
    Ok(Json(response))
}

async fn catalog() -> Json<Value> {
    let mut catalog = chipwise_cam::cutting::catalog();
    catalog["postprocessors"] = json!(
        registry()
            .into_iter()
            .map(|post| json!({
                "id": post.id(),
                "display_name": post.display_name(),
                "file_extension": post.file_extension(),
                "options_schema": post.options_schema(),
            }))
            .collect::<Vec<_>>()
    );
    catalog["operation_kinds"] = chipwise_cam::operation_catalog();
    Json(catalog)
}

#[derive(Deserialize)]
struct PlanRequest {
    part_id: String,
    #[serde(default)]
    job: Job,
}

fn check_id(id: &str) -> Result<(), ApiError> {
    if id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        Ok(())
    } else {
        Err(ApiError::invalid(
            "part_id must be the lowercase STEP SHA-256",
        ))
    }
}

fn find_part(app: &App, id: &str) -> Result<Uploaded, ApiError> {
    check_id(id)?;
    let mut parts = app.parts.lock().map_err(ApiError::internal)?;
    let index = parts
        .iter()
        .position(|item| item.part.sha256 == id)
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "Upload the STEP to restore it to the active part cache",
            )
        })?;
    let entry = parts.remove(index).expect("index resolved under lock");
    parts.push_front(entry.clone());
    Ok(entry)
}

fn prepare_plan(part: &Part, filename: &str, mut job: Job) -> Result<Planned, String> {
    if job.step.filename.is_empty() {
        job.step.filename = check_filename(filename)?;
    } else {
        check_filename(&job.step.filename)?;
    }
    if !job.step.sha256.is_empty() && job.step.sha256 != part.sha256 {
        return Err("Job SHA-256 does not match the supplied STEP".into());
    }
    job.step.sha256.clone_from(&part.sha256);
    plan(part, job)
}

pub fn plan_for_part(part: &Part, filename: &str, job: Job) -> Result<Planned, String> {
    let mut planned = prepare_plan(part, filename, job)?;
    if planned.export.eligible
        && let Err(reason) = write_posts(&planned)
    {
        planned.export.eligible = false;
        planned.export.blocking_reasons.push(reason);
    }
    Ok(planned)
}

async fn plan_route(
    State(app): State<Arc<App>>,
    JsonInput(request): JsonInput<PlanRequest>,
) -> Result<Json<Planned>, ApiError> {
    let input = find_part(&app, &request.part_id)?;
    process(&app, move || {
        plan_for_part(&input.part, &input.filename, request.job)
            .map(Json)
            .map_err(ApiError::invalid)
    })
    .await
}

async fn simulate_route(
    State(app): State<Arc<App>>,
    JsonInput(request): JsonInput<PlanRequest>,
) -> Result<Json<Value>, ApiError> {
    let input = find_part(&app, &request.part_id)?;
    process(&app, move || {
        let planned =
            plan_for_part(&input.part, &input.filename, request.job).map_err(ApiError::invalid)?;
        Ok(Json(simulate(&planned)))
    })
    .await
}

#[derive(Deserialize)]
struct PostRequest {
    part_id: String,
    #[serde(default)]
    job: Job,
    #[serde(default)]
    postprocessor: Option<String>,
    #[serde(default)]
    options: Option<Value>,
}

#[derive(Serialize)]
pub struct File {
    pub name: String,
    pub text: String,
}

#[derive(Serialize)]
pub struct PostResult {
    pub files: Vec<File>,
    warnings: Vec<String>,
    checks: Vec<Value>,
}

fn merge_options(job: &mut Job, options: Option<Value>) -> Result<(), ApiError> {
    if let Some(options) = options {
        let overrides = options
            .as_object()
            .ok_or_else(|| ApiError::invalid("options must be an object"))?;
        let mut combined = serde_json::to_value(&job.post_options).map_err(ApiError::internal)?;
        combined
            .as_object_mut()
            .expect("post options serialize to an object")
            .extend(overrides.clone());
        job.post_options = serde_json::from_value::<PostOptions>(combined)
            .map_err(|error| ApiError::invalid(error.to_string()))?;
    }
    Ok(())
}

fn output_name(filename: &str, setup: &str, extension: &str) -> String {
    fn clean(text: &str) -> String {
        text.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                    c
                } else {
                    '-'
                }
            })
            .collect()
    }
    let stem = Path::new(filename)
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("part");
    format!(
        "{}-{}.{}",
        clean(stem),
        clean(setup),
        extension.trim_start_matches('.')
    )
}

fn post_job(part: &Part, filename: &str, job: Job) -> Result<PostResult, ApiError> {
    let planned = prepare_plan(part, filename, job).map_err(ApiError::invalid)?;
    if !planned.export.eligible {
        let mut blocked = ApiError::invalid("Export is blocked by the plan");
        blocked.details = Some(json!(planned.export.blocking_reasons));
        return Err(blocked);
    }
    write_posts(&planned).map_err(ApiError::invalid)
}

fn write_posts(planned: &Planned) -> Result<PostResult, String> {
    let post = lookup(&planned.job.postprocessor)
        .ok_or_else(|| format!("Unknown postprocessor {}", planned.job.postprocessor))?;
    let mut results = PostResult {
        files: vec![],
        warnings: planned.warnings.clone(),
        checks: vec![],
    };
    for setup in &planned.programs {
        let posted = post
            .post(&setup.program, &planned.effective_post_options)
            .map_err(|error| format!("Setup {}: {error}", setup.setup))?;
        let name = output_name(
            &planned.job.step.filename,
            &setup.setup,
            post.file_extension(),
        );
        results.files.push(File {
            name,
            text: posted.text,
        });
        results.warnings.extend(posted.warnings);
        results
            .checks
            .push(json!({"setup": setup.setup, "checks": posted.checks}));
    }
    Ok(results)
}

pub fn post_for_part(part: &Part, filename: &str, job: Job) -> Result<PostResult, String> {
    post_job(part, filename, job).map_err(|error| match error.details {
        Some(details) => format!("{}\n{details}", error.message),
        None => error.message,
    })
}

async fn post_route(
    State(app): State<Arc<App>>,
    JsonInput(mut request): JsonInput<PostRequest>,
) -> Result<Json<PostResult>, ApiError> {
    let input = find_part(&app, &request.part_id)?;
    if let Some(postprocessor) = request.postprocessor {
        request.job.postprocessor = postprocessor;
    }
    merge_options(&mut request.job, request.options)?;
    process(&app, move || {
        post_job(&input.part, &input.filename, request.job).map(Json)
    })
    .await
}

fn job_path(workspace: &Path, id: &str) -> PathBuf {
    workspace.join(format!("{id}.job.json"))
}

async fn load_job(
    State(app): State<Arc<App>>,
    RoutePath(id): RoutePath<String>,
) -> Result<Json<Job>, ApiError> {
    check_id(&id)?;
    if let Some(workspace) = &app.workspace {
        let bytes = fs::read(job_path(workspace, &id)).map_err(ApiError::from_job_io)?;
        return serde_json::from_slice(&bytes)
            .map(Json)
            .map_err(ApiError::internal);
    }
    app.jobs
        .lock()
        .map_err(ApiError::internal)?
        .get(&id)
        .cloned()
        .map(Json)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "No saved job for this STEP"))
}

async fn save_job(
    State(app): State<Arc<App>>,
    RoutePath(id): RoutePath<String>,
    JsonInput(mut job): JsonInput<Job>,
) -> Result<Json<Job>, ApiError> {
    check_id(&id)?;
    if !job.step.sha256.is_empty() && job.step.sha256 != id {
        return Err(ApiError::invalid("Job STEP SHA-256 differs from part_id"));
    }
    if job.step.filename.is_empty() {
        job.step.filename = find_part(&app, &id)?.filename;
    }
    check_filename(&job.step.filename).map_err(ApiError::invalid)?;
    job.step.sha256 = id.clone();
    if let Some(workspace) = &app.workspace {
        let bytes = serde_json::to_vec_pretty(&job).map_err(ApiError::internal)?;
        write_atomic(&job_path(workspace, &id), &bytes).map_err(ApiError::internal)?;
    } else {
        app.jobs
            .lock()
            .map_err(ApiError::internal)?
            .insert(id, job.clone());
    }
    Ok(Json(job))
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = NamedTempFile::new_in(directory)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}
