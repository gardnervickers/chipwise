//! Operation previews: an operation edit is made and planned on a copy of
//! the job, read through the usual job routes under its own id, and then
//! applied to the job as one revision or discarded.
//!
//! A preview is opened at the job's revision and applies only while the job
//! is still there, so an edit made meanwhile, by another page or the same
//! one, is never overwritten. It is never saved to the workspace, listed
//! with the recent jobs, posted or exported, and takes operation edits only.

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    routing::post,
};
use serde_json::{Value, json};

use super::{Edit, check_rev, expected, header_revision, mutate};
use crate::{
    ApiError, JsonInput,
    draft::Draft,
    sessions::{App, JobState, Session},
};

pub(super) fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/api/jobs/{id}/preview", post(open).delete(discard))
        .route("/api/jobs/{id}/preview/apply", post(apply))
}

/// The edits a preview takes: those of its operations, and of the tools
/// they cut with. Its setups, stock, machine and settings are the job's.
const OPERATION_EDITS: &[&str] = &[
    "add",
    "edit",
    "delete",
    "duplicate",
    "reorder",
    "bulk_feeds",
    "method",
    "tool",
    "undo",
    "redo",
];

/// Whether a preview takes this edit.
pub(super) fn edits(action: &str, body: &Value) -> bool {
    match action {
        "batch" => body["commands"].as_array().is_some_and(|commands| {
            commands.iter().all(|command| {
                command["action"]
                    .as_str()
                    .is_some_and(|action| OPERATION_EDITS.contains(&action))
            })
        }),
        action => OPERATION_EDITS.contains(&action),
    }
}

pub(super) fn job_wide() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "A preview edits operations only: apply or discard it first",
    )
}

pub(super) fn unknown() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "Unknown preview")
}

/// Refuse to post or export a preview.
pub(super) fn published(job: &Session) -> Result<(), ApiError> {
    match job.preview {
        Some(_) => Err(ApiError::new(
            StatusCode::CONFLICT,
            "A preview is not posted or exported: apply or discard it first",
        )),
        None => Ok(()),
    }
}

fn revision_required() -> ApiError {
    ApiError::new(
        StatusCode::PRECONDITION_REQUIRED,
        "If-Match must name the job revision",
    )
}

/// Open a preview of the job at the revision `If-Match` names.
async fn open(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Option<Json<Value>>,
) -> Result<Json<Value>, ApiError> {
    let mut body = body.map_or_else(|| json!({}), |Json(value)| value);
    let rev = expected(&headers, &mut body)?.ok_or_else(revision_required)?;
    let base = app.find_job(&id).await?;
    let preview = app.open_preview(&base, rev)?;
    let mut state = preview.lock()?;
    Ok(Json(json!({
        "jobId":preview.id, "rev":state.rev, "baseId":base.id, "baseRev":rev,
        "job":preview.client_snapshot(&mut state, "edit"),
    })))
}

/// Discard a preview: `id` is the preview's own.
async fn discard(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    app.discard_preview(&id)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Apply the preview `{jobId, rev}` to the job at the revision `If-Match`
/// names, as one revision and one undo step. A preview with nothing to
/// apply is closed and the job left as it is.
async fn apply(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    JsonInput(body): JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    // The body's `rev` is the preview's; only the header names the job's.
    let base_rev = headers
        .get(header::IF_MATCH)
        .map(|value| {
            header_revision(value)
                .ok_or_else(|| ApiError::invalid("If-Match must be a job revision"))
        })
        .transpose()?
        .ok_or_else(revision_required)?;
    let preview = body["jobId"]
        .as_str()
        .ok_or_else(|| ApiError::invalid("jobId must name the preview"))?;
    body["rev"]
        .as_u64()
        .ok_or_else(|| ApiError::invalid("rev must be the preview revision"))?;
    let body = json!({"preview":preview, "previewRev":body["rev"], "label":body["label"]});
    let base = app.find_job(&id).await?;
    {
        let mut state = base.lock()?;
        check_rev(&state, Some(base_rev))?;
        let previewed = find(&app, &base, &body)?;
        let mut previewed_state = previewed.lock()?;
        let draft = take(&state, &previewed, &previewed_state, &body)?;
        if same(&draft, state.editable_draft())? {
            previewed.close(&mut previewed_state);
            drop(previewed_state);
            app.show_again(&previewed);
            app.forget_preview(&previewed.id);
            return Ok(Json(json!({
                "rev":state.rev, "job":base.client_snapshot(&mut state, "edit"), "changed":null,
            })));
        }
    }
    mutate(
        app,
        id,
        headers,
        Edit {
            action: "apply",
            label: "Apply preview",
            target: None,
            body,
        },
    )
    .await
}

fn same(a: &Draft, b: &Draft) -> Result<bool, ApiError> {
    let value = |draft: &Draft| serde_json::to_value(draft).map_err(ApiError::internal);
    Ok(value(a)? == value(b)?)
}

/// The open preview `body.preview` of `base`.
pub(super) fn find(app: &App, base: &Session, body: &Value) -> Result<Arc<Session>, ApiError> {
    if base.preview.is_some() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "A preview is applied to its job",
        ));
    }
    let id = body["preview"].as_str().ok_or_else(unknown)?;
    let preview = app
        .known_job(id)
        .filter(|job| job.preview.is_some())
        .ok_or_else(unknown)?;
    if preview
        .preview
        .as_ref()
        .is_some_and(|of| of.base != base.id)
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "This preview is of another job",
        ));
    }
    Ok(preview)
}

/// The draft to apply: the preview's at the revision the request saw, on
/// the job at the revision the preview was opened on.
pub(super) fn take(
    base: &JobState,
    preview: &Session,
    state: &JobState,
    body: &Value,
) -> Result<Draft, ApiError> {
    let of = preview.preview.as_ref().ok_or_else(unknown)?;
    if state.closed {
        return Err(unknown());
    }
    if body["previewRev"].as_u64() != Some(state.rev) {
        return Err(ApiError {
            status: StatusCode::CONFLICT,
            message: format!("Preview changed to revision {}", state.rev),
            details: Some(json!({"previewRev":state.rev})),
        });
    }
    if base.rev != of.rev {
        return Err(ApiError {
            status: StatusCode::CONFLICT,
            message: format!(
                "Job changed to revision {} since this preview opened",
                base.rev
            ),
            details: Some(json!({"rev":base.rev})),
        });
    }
    Ok(state.editable_draft().clone())
}

/// What undo names the applied preview: the label sent, or the first edit
/// made in the preview.
pub(super) fn label(state: &JobState, body: &Value) -> String {
    body["label"]
        .as_str()
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .map(|label| label.chars().take(80).collect())
        .or_else(|| state.undo.front().map(|(label, _)| label.clone()))
        .unwrap_or_else(|| "Apply preview".into())
}
