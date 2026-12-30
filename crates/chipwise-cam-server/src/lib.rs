//! Local STEP CAM HTTP and CLI entry points.

use std::{
    io::{self, Write},
    path::Path,
};

use axum::{
    Json,
    extract::{FromRequest, Request},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use chipwise_cam::{Job, NO_TOOLPATHS, Part, Planned, Planner, bodies};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tempfile::NamedTempFile;

mod aligned_part;
mod api;
#[cfg(test)]
#[path = "../tests/support/authored.rs"]
mod authored;
#[cfg(test)]
mod coupon_selection;
use chipwise::config as draft;
mod event_log;
mod geometry;
mod lab; // WP-07 Lab
mod output;
mod part_cache;
mod plan_cache;
mod plan_queue;
mod presentation;
use chipwise::program;
mod release;
mod sessions;
use chipwise::setup_context;
mod simulation;
#[cfg(test)]
mod spec_tables;

pub use aligned_part::{write_aligned_job_parts, write_aligned_parts};
pub use api::{router, router_with_event_log};
pub use geometry::{WorkFrameMesh, work_frame_mesh};

const MAX_STEP_BYTES: usize = 32 * 1024 * 1024;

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

    fn internal_json(error: serde_json::Error) -> Self {
        Self::invalid(error.to_string())
    }

    /// A job file this build cannot open, with what the reader found.
    fn job_file(error: chipwise_cam::authoring::JobFileError) -> Self {
        use chipwise_cam::authoring::JobFileError;
        let details = match &error {
            JobFileError::UnsupportedVersion { found, supported } => json!({
                "code": "unsupported_job_version", "found": found, "supported": supported,
            }),
            JobFileError::Malformed(_) => json!({"code": "malformed_job"}),
        };
        Self {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            message: error.to_string(),
            details: Some(details),
        }
    }

    /// Pinned options the operation's method refuses, one per field.
    fn options(errors: Vec<chipwise_cam::authoring::OptionError>) -> Self {
        let message = errors
            .iter()
            .map(|error| format!("{}: {}", error.field, error.reason))
            .collect::<Vec<_>>()
            .join(" ");
        Self {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            message,
            details: Some(json!({"code": "invalid_options", "fields": errors})),
        }
    }

    fn internal(error: impl std::fmt::Display) -> Self {
        eprintln!("chipwise-cam: {error}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "Local CAM service error")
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

pub(crate) fn prepare_job(part: &Part, filename: &str, mut job: Job) -> Result<Job, String> {
    if job.step.filename.is_empty() {
        job.step.filename = check_filename(filename)?;
    } else {
        check_filename(&job.step.filename)?;
    }
    if !job.step.sha256.is_empty() && job.step.sha256 != part.sha256 {
        return Err("Job SHA-256 does not match the supplied STEP".into());
    }
    job.step.sha256.clone_from(&part.sha256);
    Ok(job)
}

/// Parse a standalone engine job or the workbench file returned by the HTTP API.
pub fn read_job_file(part: &Part, bytes: &[u8]) -> Result<Job, String> {
    read_job_with_draft(part, bytes).map(|(job, _, _)| job)
}

/// Read a saved workbench draft upload through the versioned job reader.
fn read_saved_draft(bytes: &[u8]) -> Result<draft::Draft, ApiError> {
    let file: Value = serde_json::from_slice(bytes).map_err(ApiError::internal_json)?;
    draft::read_draft(file).map_err(ApiError::job_file)
}

fn read_job_with_draft(
    part: &Part,
    bytes: &[u8],
) -> Result<(Job, Option<draft::Draft>, Option<Part>), String> {
    let file: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if !file["engine"].is_object() {
        let job =
            chipwise_cam::authoring::read_job_value(file).map_err(|error| error.to_string())?;
        job.check_step_frame(part)?;
        let machined = bodies::machined(part, &job.bodies)?;
        return Ok((job, None, machined));
    }
    let draft = draft::read_draft(file).map_err(|error| error.to_string())?;
    draft.engine.check_step_frame(part)?;
    let limitations = draft.limitations_details();
    if !limitations.is_empty() {
        return Err(limitations
            .into_iter()
            .map(|finding| finding.text)
            .collect::<Vec<_>>()
            .join("\n"));
    }
    // As with a reopened workbench job, resolve picks and setup geometry
    // against the retained part. Planning separately applies stock and
    // fixture roles to the job.
    let machined = bodies::machined(part, &draft.engine.bodies)?;
    let job = draft.prepare_for_plan(machined.as_ref().unwrap_or(part))?;
    Ok((job, Some(draft), machined))
}

pub fn plan_for_part(part: &Part, filename: &str, job: Job) -> Result<Planned, String> {
    let input = prepare_job(part, filename, job)?;
    input.check_step_frame(part)?;
    let target = bodies::machined(part, &input.bodies)?;
    chipwise::plan::plan_with_machine(
        &mut Planner::default(),
        target.as_ref().unwrap_or(part),
        || input.clone(),
        sessions::application_registry(),
        &Default::default(),
        &Default::default(),
        false,
    )
    .map_err(|err| err.to_string())
}

#[derive(Serialize)]
pub struct File {
    pub name: String,
    pub text: String,
}

#[derive(Serialize)]
pub struct PostResult {
    pub files: Vec<File>,
    /// What the program was posted past, one plain line each.
    pub warnings: Vec<String>,
    checks: Vec<Value>,
}

fn post_job(
    part: &Part,
    filename: &str,
    job: Job,
    draft: Option<&draft::Draft>,
) -> Result<PostResult, ApiError> {
    // Plan, replay and decide exactly as the workbench does before it posts.
    let planned = plan_for_part(part, filename, job).map_err(ApiError::invalid)?;
    if !planned.has_toolpaths() {
        return Err(ApiError::invalid(NO_TOOLPATHS));
    }
    // The workbench reconciles a loaded file with its plan before it lists
    // operations or posts, so a saved operation that did not plan blocks here too.
    let draft = match draft {
        Some(draft) => {
            let mut draft = draft.clone();
            draft.reconcile(&planned);
            draft
        }
        None => {
            let mut draft = draft::Draft::new(&planned.job.step.filename, &part.sha256);
            draft.engine = planned.job.clone();
            draft
        }
    };
    let released = release::release(part, &planned, &draft).map_err(ApiError::invalid)?;
    let export = &released.response["export"];
    let strings = |value: &Value| -> Vec<String> {
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    Ok(PostResult {
        files: released
            .files
            .into_iter()
            .map(|(name, text)| File { name, text })
            .collect(),
        // Each setup held back with everything that holds it, by its own
        // cause and place, the post's own limitations, then each warning it
        // was posted past as the Issues list words it.
        warnings: released
            .held
            .iter()
            .cloned()
            .chain(strings(&export["limitations"]))
            .chain(
                export["warnings"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|warning| warning["text"].as_str().map(str::to_owned)),
            )
            .collect(),
        checks: released.response["checks"]
            .as_array()
            .cloned()
            .unwrap_or_default(),
    })
}

pub fn post_for_part(part: &Part, filename: &str, job: Job) -> Result<PostResult, String> {
    let machined = bodies::machined(part, &job.bodies)?;
    post_for_part_with_draft(machined.as_ref().unwrap_or(part), filename, job, None)
}

/// Post a standalone or saved workbench job with its operation display labels.
pub fn post_job_file_for_part(
    part: &Part,
    filename: &str,
    bytes: &[u8],
    post: Option<&str>,
) -> Result<PostResult, String> {
    let (mut job, draft, machined) = read_job_with_draft(part, bytes)?;
    if let Some(post) = post {
        job.postprocessor = post.into();
    }
    post_for_part_with_draft(
        machined.as_ref().unwrap_or(part),
        filename,
        job,
        draft.as_ref(),
    )
}

fn post_for_part_with_draft(
    part: &Part,
    filename: &str,
    job: Job,
    draft: Option<&draft::Draft>,
) -> Result<PostResult, String> {
    post_job(part, filename, job, draft).map_err(|error| match error.details {
        Some(details) => format!("{}\n{details}", error.message),
        None => error.message,
    })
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
