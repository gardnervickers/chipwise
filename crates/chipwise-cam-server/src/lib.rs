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
use chipwise_cam::{
    Job, Part, Planned, plan,
    verification::{PostedForceReplay, ProgramVerification, restricted_tool_numbers},
};
use chipwise_post::lookup;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tempfile::NamedTempFile;

mod api;
mod draft;
mod geometry;
mod guided_workbench;
mod output;
mod presentation;
mod roughing;
mod roughing_force;
mod roughing_score;
mod sessions;
mod setup_context;

pub use api::router;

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

/// Parse a standalone engine job or the workbench file returned by the HTTP API.
pub fn read_job_file(part: &Part, bytes: &[u8]) -> Result<Job, String> {
    let file: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if file.get("engine").is_none() {
        return serde_json::from_value(file).map_err(|error| error.to_string());
    }
    let draft: draft::Draft = serde_json::from_value(file).map_err(|error| error.to_string())?;
    let limitations = draft.limitations_details();
    if !limitations.is_empty() {
        return Err(limitations
            .into_iter()
            .map(|finding| finding.text)
            .collect::<Vec<_>>()
            .join("\n"));
    }
    draft.prepare(part)
}

pub fn plan_for_part(part: &Part, filename: &str, job: Job) -> Result<Planned, String> {
    prepare_plan(part, filename, job)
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
        let labels = presentation::DiagnosticLabels::new(None, Some(&planned));
        blocked.details = Some(json!(
            planned
                .export
                .blocking_reasons
                .iter()
                .map(|reason| labels.text(reason))
                .collect::<Vec<_>>()
        ));
        return Err(blocked);
    }
    write_posts(&planned).map_err(ApiError::invalid)
}

fn write_posts(planned: &Planned) -> Result<PostResult, String> {
    let post = lookup(&planned.job.postprocessor)
        .ok_or_else(|| format!("Unknown postprocessor {}", planned.job.postprocessor))?;
    let labels = presentation::DiagnosticLabels::new(None, Some(planned));
    let mut results = PostResult {
        files: vec![],
        warnings: planned
            .warnings
            .iter()
            .map(|warning| labels.text(warning))
            .collect(),
        checks: vec![],
    };
    let tools = output::effective_tools(planned);
    let allowed_tools = restricted_tool_numbers(planned);
    let mut force = PostedForceReplay::new(planned);
    force.check_native_constraints()?;
    if force.is_active() && post.id() != "linuxcnc" {
        return Err("Posted force replay requires a supported LinuxCNC program".into());
    }
    for setup in &planned.programs {
        let mut options = planned.effective_post_options.clone();
        output::configure_setup_post(planned, setup, None, &tools, &mut options);
        let posted = post.post(&setup.program, &options).map_err(|error| {
            format!("Setup {}: {}", setup.setup, labels.text(&error.to_string()))
        })?;
        let name = output_name(
            &planned.job.step.filename,
            &setup.setup,
            post.file_extension(),
        );
        let mut readback = Vec::new();
        if post.id() == "linuxcnc" {
            let verification =
                ProgramVerification::new(setup, &posted, &options, allowed_tools.clone());
            let mut blockers = Vec::new();
            let decoded = output::collect_post_checks(
                &verification,
                &posted.text,
                &name,
                &setup.setup,
                &mut readback,
                &mut blockers,
            );
            if !blockers.is_empty() {
                return Err(labels.text(&blockers.join("\n")));
            }
            let certs = force.check_setup(
                setup,
                &posted.motion_lines,
                &decoded,
                0,
                posted.text.lines().count(),
            )?;
            output::collect_force_checks(&mut readback, &name, &setup.setup, certs);
        }
        results.files.push(File {
            name,
            text: posted.text,
        });
        results
            .warnings
            .extend(posted.warnings.iter().map(|warning| labels.text(warning)));
        results
            .checks
            .push(json!({"setup": setup.setup, "checks": posted.checks, "readback":readback}));
    }
    Ok(results)
}

pub fn post_for_part(part: &Part, filename: &str, job: Job) -> Result<PostResult, String> {
    post_job(part, filename, job).map_err(|error| match error.details {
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
