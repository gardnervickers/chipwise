//! Read-only canonical previews for workbench jobs.

use std::sync::Arc;

use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use chipwise_cam::{
    Part, Planned,
    engine::{NextPlanError, NextRegistry},
};
use chipwise_camcheck::gate::Gate;
use chipwise_toolpath::ToolpathDocument;
use serde::Serialize;
use serde_json::{Value, json};

use super::{check_rev, expected};
use crate::{ApiError, sessions::App};

#[path = "next/oracle.rs"]
mod oracle;

#[cfg(test)]
#[path = "next/tests.rs"]
mod tests;

pub(super) fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/api/next/kinds", get(kinds))
        .route("/api/jobs/{id}/ops/{op}/next/plan", post(plan_operation))
}

fn registry(override_registry: Option<&Extension<Arc<NextRegistry>>>) -> &NextRegistry {
    match override_registry {
        Some(extension) => &extension.0,
        None => NextRegistry::production(),
    }
}

async fn kinds(registry_override: Option<Extension<Arc<NextRegistry>>>) -> Json<Vec<String>> {
    Json(
        registry(registry_override.as_ref())
            .kinds()
            .map(str::to_owned)
            .collect(),
    )
}

fn missing_operation(id: &str) -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, format!("Unknown operation {id}"))
}

fn planning_error(error: NextPlanError) -> ApiError {
    match error {
        NextPlanError::OperationNotFound { operation } => missing_operation(&operation),
        error => ApiError::invalid(error.to_string()),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Preview {
    rev: u64,
    toolpath: ToolpathDocument,
    gates: Option<Vec<Gate>>,
    gates_reason: Option<String>,
}

async fn plan_operation(
    State(app): State<Arc<App>>,
    Path((id, op)): Path<(String, String)>,
    registry_override: Option<Extension<Arc<NextRegistry>>>,
    headers: HeaderMap,
) -> Result<Json<Preview>, ApiError> {
    let requested_rev = expected(&headers, &mut Value::Null)?;
    let job = app.find(&id)?;
    let (rev, part, planned, run) = {
        let state = job.lock()?;
        check_rev(&state, requested_rev)?;
        let operation = state
            .draft
            .engine
            .operations
            .iter()
            .find(|operation| operation.id == op && !state.draft.is_deleted(&op))
            .ok_or_else(|| missing_operation(&op))?;
        if !registry(registry_override.as_ref()).supports(&operation.kind) {
            let mut error =
                ApiError::invalid(format!("no strategy available yet for {}", operation.kind));
            error.details = Some(json!({"kind":operation.kind}));
            return Err(error);
        }
        let planned = state.require_plan()?;
        let part = state
            .part
            .clone()
            .ok_or_else(|| ApiError::invalid("No analyzed STEP"))?;
        (state.rev, part, planned, state.verification_run())
    };
    let result = app
        .run_simulation_work(&run, move || {
            preview(
                rev,
                &part,
                &planned,
                &op,
                registry(registry_override.as_ref()),
            )
        })
        .await;
    check_rev(&*job.lock()?, Some(rev))?;
    let response = result
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, "Preview revision was superseded"))??;
    Ok(Json(response))
}

fn preview(
    rev: u64,
    part: &Part,
    planned: &Planned,
    id: &str,
    registry: &NextRegistry,
) -> Result<Preview, ApiError> {
    let path = registry
        .plan_operation(part, planned, id)
        .map_err(planning_error)?;
    let operation = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .ok_or_else(|| missing_operation(id))?;
    let (gates, gates_reason) = match oracle::evaluate(part, planned, operation, &path) {
        Ok(gates) => (Some(gates), None),
        Err(reason) => (None, Some(reason)),
    };
    Ok(Preview {
        rev,
        toolpath: ToolpathDocument::new(vec![path]),
        gates,
        gates_reason,
    })
}
