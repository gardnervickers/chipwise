//! Engine choices and read-only canonical previews for workbench jobs.

use std::sync::Arc;

use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
};
use chipwise_cam::{
    Part, Planned, Planner,
    engine::{Engine, NextPlanError, NextRegistry},
};
use chipwise_camcheck::{gate::Gate, metrics::Metrics};
use chipwise_toolpath::ToolpathDocument;
use serde::Serialize;
use serde_json::{Value, json};

use super::{Edit, check_rev, expected, mutate};
use crate::{ApiError, JsonInput, draft::Draft, sessions::App};

#[path = "next/oracle.rs"]
mod oracle;

#[cfg(test)]
#[path = "next/tests.rs"]
mod tests;

pub(super) fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/api/next/kinds", get(kinds))
        .route("/api/jobs/{id}/engine", get(job_engine).put(set_job_engine))
        .route("/api/jobs/{id}/ops/{op}/engine", put(set_op_engine))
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

async fn job_engine(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let job = app.find(&id)?;
    let state = job.lock()?;
    let draft = &state.draft;
    let operations: Vec<_> = draft
        .engine
        .operations
        .iter()
        .filter(|operation| !draft.is_deleted(&operation.id))
        .map(|operation| {
            let note = state
                .current_plan()
                .and_then(|planned| {
                    planned
                        .operation_outcomes
                        .iter()
                        .find(|outcome| outcome["id"] == operation.id)
                })
                .and_then(|outcome| outcome.get("engineNote"));
            json!({"id":operation.id, "kind":operation.kind, "engine":operation.engine,
                "engineNote":note})
        })
        .collect();
    Ok(Json(
        json!({"rev":state.rev,"engine":draft.engine.engine,"operations":operations}),
    ))
}

async fn set_job_engine(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    JsonInput(body): JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    edit_choice(app, id, None, headers, body, "Change job engine").await
}

async fn set_op_engine(
    State(app): State<Arc<App>>,
    Path((id, op)): Path<(String, String)>,
    headers: HeaderMap,
    JsonInput(body): JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    edit_choice(app, id, Some(op), headers, body, "Change operation engine").await
}

async fn edit_choice(
    app: Arc<App>,
    id: String,
    target: Option<String>,
    headers: HeaderMap,
    body: Value,
    label: &'static str,
) -> Result<Json<Value>, ApiError> {
    mutate(
        app,
        id,
        headers,
        Edit {
            action: "next-engine",
            label,
            target,
            body,
        },
    )
    .await
}

pub(super) fn set_choice(
    draft: &mut Draft,
    op: Option<&str>,
    body: Value,
) -> Result<Value, ApiError> {
    let mut body = match body {
        Value::Object(body) => body,
        _ => {
            return Err(ApiError::invalid(
                "Expected an object with an engine choice",
            ));
        }
    };
    let engine = body
        .remove("engine")
        .ok_or_else(|| ApiError::invalid("engine is required"))?;
    if !body.is_empty() {
        return Err(ApiError::invalid("Unknown engine setting fields"));
    }
    let engine: Option<Engine> = serde_json::from_value(engine).map_err(ApiError::internal_json)?;
    if let Some(id) = op {
        if draft.is_deleted(id) {
            return Err(missing_operation(id));
        }
        let operation = draft
            .engine
            .operations
            .iter_mut()
            .find(|operation| operation.id == id)
            .ok_or_else(|| missing_operation(id))?;
        operation.engine = engine;
        Ok(json!({"opId":id}))
    } else {
        draft.engine.engine = engine;
        Ok(json!({}))
    }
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
    comparison: Comparison,
}

#[derive(Serialize)]
struct Comparison {
    camlib: Figures,
    next: Figures,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Figures {
    cycle_time_s: Option<f64>,
    cutting_length_mm: Option<f64>,
    point_count: Option<usize>,
    leftover_max_mm: Option<f64>,
    gouge_max_mm: Option<f64>,
    collision_count: Option<usize>,
}

impl Figures {
    fn add_stock_metrics(&mut self, metrics: &Metrics) {
        self.leftover_max_mm = Some(metrics.leftover_max_mm);
        self.gouge_max_mm = Some(metrics.gouge_max_mm);
        self.collision_count = Some(metrics.collisions.len());
    }
}

async fn plan_operation(
    State(app): State<Arc<App>>,
    Path((id, op)): Path<(String, String)>,
    registry_override: Option<Extension<Arc<NextRegistry>>>,
    headers: HeaderMap,
) -> Result<Json<Preview>, ApiError> {
    let requested_rev = expected(&headers, &mut Value::Null)?;
    let job = app.find(&id)?;
    let (rev, part, planned, baseline_input, run) = {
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
            let mut error = ApiError::invalid(format!(
                "Next is unavailable for operation kind {}",
                operation.kind
            ));
            error.details = Some(json!({"kind":operation.kind}));
            return Err(error);
        }
        let planned = state.require_plan()?;
        let part = state
            .part
            .clone()
            .ok_or_else(|| ApiError::invalid("No analyzed STEP"))?;
        let has_next = planned
            .operation_outcomes
            .iter()
            .any(|outcome| outcome["engine"] == "next");
        let baseline_input = has_next.then(|| state.draft.clone());
        (
            state.rev,
            part,
            planned,
            baseline_input,
            state.verification_run(),
        )
    };
    let result = app
        .run_simulation_work(&run, move || {
            let baseline;
            let planned = if let Some(draft) = baseline_input {
                let job = draft.prepare(&part).map_err(ApiError::invalid)?;
                baseline = Planner::default()
                    .plan_preview_with_registry(&part, job, &NextRegistry::default())
                    .map_err(ApiError::invalid)?;
                &baseline
            } else {
                &planned
            };
            preview(
                rev,
                &part,
                planned,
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
    let mut comparison = Comparison {
        camlib: oracle::camlib_figures(planned, operation),
        next: oracle::canonical_figures(&path),
    };
    let evaluation = oracle::evaluate(part, planned, operation, &path, &mut comparison);
    let (gates, gates_reason) = match evaluation {
        Ok(gates) => (Some(gates), None),
        Err(reason) => (None, Some(reason)),
    };
    Ok(Preview {
        rev,
        toolpath: ToolpathDocument::new(vec![path]),
        gates,
        gates_reason,
        comparison,
    })
}
