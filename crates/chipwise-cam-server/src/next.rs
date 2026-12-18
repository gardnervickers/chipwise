//! Read-only canonical previews for workbench jobs.

use std::{sync::Arc, time::Instant};

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chipwise_cam::{
    Part, Planned,
    engine::{NextPlanError, NextRegistry},
};
use chipwise_camcheck::gate::Gate;
use chipwise_toolpath::ToolpathDocument;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{check_rev, expected};
use crate::{
    ApiError,
    sessions::{App, OperationPreviewGates, log_timing},
};

#[path = "next/oracle.rs"]
mod oracle;

#[cfg(test)]
#[path = "next/tests.rs"]
mod tests;

pub(super) fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/api/next/kinds", get(kinds))
        .route("/api/jobs/{id}/ops/{op}/axis-preview", post(axis_preview))
        .route("/api/jobs/{id}/ops/{op}/next/plan", post(plan_operation))
}

async fn kinds(State(app): State<Arc<App>>) -> Json<Vec<String>> {
    Json(app.registry().kinds().map(str::to_owned).collect())
}

fn missing_operation(id: &str) -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, format!("Unknown operation {id}"))
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum AxisRequest {
    Face {
        face: String,
        #[serde(default)]
        flip: bool,
    },
    Edge {
        edge: String,
        #[serde(default)]
        flip: bool,
    },
    Orientation {
        orientation: Value,
    },
}

async fn axis_preview(
    State(app): State<Arc<App>>,
    Path((id, op)): Path<(String, String)>,
    headers: HeaderMap,
    crate::JsonInput(mut body): crate::JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    let requested_rev = expected(&headers, &mut body)?;
    let request = serde_json::from_value(body).map_err(ApiError::internal_json)?;
    let job = app.find_job(&id).await?;
    let (rev, part, planned) = {
        let state = job.lock()?;
        check_rev(&state, requested_rev)?;
        if state.draft.is_deleted(&op) {
            return Err(missing_operation(&op));
        }
        (state.rev, state.part.clone(), state.require_plan()?)
    };
    let operation = planned
        .job
        .operations
        .iter()
        .find(|operation| operation.id == op)
        .ok_or_else(|| missing_operation(&op))?;
    let orientation = match request {
        AxisRequest::Face { face: pick, flip } | AxisRequest::Edge { edge: pick, flip } => {
            let part = part
                .as_ref()
                .ok_or_else(|| ApiError::invalid("No analyzed STEP"))?;
            let pick = chipwise_cam::tool_axis::parse_pick(&pick).map_err(ApiError::invalid)?;
            // A line points the way nearest the setup's own tool axis.
            let setup = planned
                .axis_preview(operation, None)
                .map_err(ApiError::invalid)?;
            let toward: [f64; 3] =
                serde_json::from_value(setup["axis"].clone()).map_err(ApiError::internal_json)?;
            let axis = chipwise_cam::tool_axis::direction(part, pick, toward)
                .map_err(ApiError::invalid)?;
            Some(chipwise_cam::Orientation::ToolAxis {
                axis: if flip { axis.map(|v| -v) } else { axis },
                from: Some(pick),
            })
        }
        AxisRequest::Orientation { orientation } => {
            serde_json::from_value(orientation).map_err(ApiError::internal_json)?
        }
    };
    let mut result = planned
        .axis_preview(operation, orientation)
        .map_err(ApiError::invalid)?;
    if let Some(chipwise_cam::Orientation::ToolAxis {
        from: Some(pick), ..
    }) = orientation
        && let Some(part) = &part
        && let Ok(point) = chipwise_cam::tool_axis::pick_point(part, pick)
    {
        result["pickPoint"] = json!(point);
    }
    check_rev(&*job.lock()?, Some(rev))?;
    result["rev"] = json!(rev);
    Ok(Json(result))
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
    #[serde(skip_serializing_if = "Option::is_none")]
    swarf_deviation: Option<Value>,
}

async fn plan_operation(
    State(app): State<Arc<App>>,
    Path((id, op)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let requested_rev = expected(&headers, &mut Value::Null)?;
    let job = app.find_job(&id).await?;
    let (rev, part, planned, run, gates) = {
        let mut state = job.lock()?;
        check_rev(&state, requested_rev)?;
        let operation = state
            .draft
            .engine
            .operations
            .iter()
            .find(|operation| operation.id == op && !state.draft.is_deleted(&op))
            .ok_or_else(|| missing_operation(&op))?;
        if !app.registry().supports(operation.kind.as_str()) {
            let mut error =
                ApiError::invalid(format!("no strategy available yet for {}", operation.kind));
            error.details = Some(json!({"kind":operation.kind}));
            return Err(error);
        }
        let planned = state.require_plan()?;
        let part = state.read_part()?;
        (
            state.rev,
            part,
            planned,
            state.verification_run(),
            state.operation_preview_gates(&op),
        )
    };
    let result = if gates.get().is_some() {
        Ok(Some(preview(
            rev,
            &part,
            &planned,
            &op,
            app.registry(),
            &gates,
        )))
    } else {
        let registry = app.clone();
        app.run_simulation_work(&run, move || {
            preview(rev, &part, &planned, &op, registry.registry(), &gates)
        })
        .await
    };
    check_rev(&*job.lock()?, Some(rev))?;
    let response = result
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, "Preview revision was superseded"))??;
    let started = Instant::now();
    let bytes = serde_json::to_vec(&response).map_err(ApiError::internal_json)?;
    log_timing(rev, "operation preview serialization", started);
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}

fn preview(
    rev: u64,
    part: &Part,
    planned: &Planned,
    id: &str,
    registry: &NextRegistry,
    gates: &OperationPreviewGates,
) -> Result<Preview, ApiError> {
    let path = registry
        .plan_operation(planned, id)
        .map_err(planning_error)?;
    let operation = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .ok_or_else(|| missing_operation(id))?;
    let (gates, gates_reason) = match gates.get_or_init(|| {
        let started = Instant::now();
        let result = oracle::evaluate(part, planned, operation, path);
        log_timing(rev, &format!("{id} operation preview oracle"), started);
        result
    }) {
        Ok(gates) => (Some(gates.clone()), None),
        Err(reason) => (None, Some(reason.clone())),
    };
    Ok(Preview {
        rev,
        toolpath: ToolpathDocument::new(vec![path.clone()]),
        gates,
        gates_reason,
        swarf_deviation: operation.readouts.get("swarfDeviation").cloned(),
    })
}
