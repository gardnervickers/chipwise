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
        .route(
            "/api/jobs/{id}/ops/{op}/boundary-preview",
            post(boundary_preview),
        )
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BoundaryRequest {
    targets: Value,
}

// The same target edit as Apply, on a private copy. Only the geometry
// normalization is deferred to the boundary query (no paths or undo entry).
async fn boundary_preview(
    State(app): State<Arc<App>>,
    Path((id, op)): Path<(String, String)>,
    headers: HeaderMap,
    crate::JsonInput(mut body): crate::JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    let requested_rev = expected(&headers, &mut body)?;
    let request: BoundaryRequest = serde_json::from_value(body).map_err(ApiError::internal_json)?;
    let job = app.find_job(&id).await?;
    let (rev, part, planned, mut draft) = {
        let state = job.lock()?;
        check_rev(&state, requested_rev)?;
        (
            state.rev,
            state.read_part()?,
            state.require_plan()?,
            state.editable_draft().clone(),
        )
    };
    draft.shop_tools = super::workbench::shop::tools(&app);
    super::workbench::apply_edit(
        &mut draft,
        "edit",
        Some(&op),
        &json!({"targets":request.targets}),
        None,
        &part,
    )?;
    let edited = draft.prepare(&part).map_err(ApiError::invalid)?;
    let setup = &edited
        .operations
        .iter()
        .find(|row| row.id == op)
        .ok_or_else(|| missing_operation(&op))?
        .setup;
    let parent = chipwise::frame::setup_frame(&planned, Some(setup)).map_err(ApiError::invalid)?;
    let boundary = planned
        .open_area_boundary(edited, &op, &part)
        .map_err(|e| match e {
            chipwise_cam::OpenAreaError::Other(reason) => ApiError::invalid(reason),
            chipwise_cam::OpenAreaError::ClosestTie {
                chain_index,
                reason,
            } => {
                let mut error = ApiError::invalid(reason);
                error.details = Some(json!({"closestTie":chain_index}));
                error
            }
        })?
        .ok_or_else(|| ApiError::invalid("Select an open chain on a planar area operation."))?;
    let chart = chipwise::frame::Frame {
        rows: boundary.frame.rotation,
        origin: boundary.frame.origin_model,
    };
    let point = |p: chipwise_geom::Point2| parent.work(chart.model([p.x, p.y, 0.]));
    // STEP area contours are straight sample segments. Preserve ring topology
    // and keep directed returns independent of normalized seams and winding.
    let ring = |c: &chipwise_geom::plane2d::Contour2| {
        c.segments()
            .iter()
            .map(|s| point(s.from()))
            .collect::<Vec<_>>()
    };
    let components = boundary
        .area
        .components()
        .iter()
        .map(|c| {
            json!({
                "outer":ring(&c.outer), "holes":c.holes.iter().map(ring).collect::<Vec<_>>()
            })
        })
        .collect::<Vec<_>>();
    let returns = boundary.returns.iter().map(|r| json!({
        "chainIndex":r.chain_index, "points":r.points.iter().copied().map(point).collect::<Vec<_>>(), "end":r.end
    })).collect::<Vec<_>>();
    Ok(Json(
        json!({"rev":rev,"components":components,"returns":returns}),
    ))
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
