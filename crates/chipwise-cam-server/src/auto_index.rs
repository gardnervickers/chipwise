//! Read-only accessibility suggestions for an existing job revision.

use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use chipwise_cam::auto_index::{
    AutoIndexOptions, AutoIndexReport, IndexVisit, PartitionOptions, partition_for_job,
    suggest_for_job,
};
use chipwise_geom::FaceId;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{check_rev, expected};
use crate::{ApiError, JsonInput, geometry, sessions::App};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    setup: Option<String>,
    /// The toolpath's tool; a toolpath without one yet sends null.
    tool: Option<String>,
    faces: Option<Vec<FaceId>>,
    max_indexes: Option<usize>,
    min_gain_fraction: Option<f64>,
    allowed_normal_angle_rad: Option<f64>,
    /// Test each orientation with the cutter tangent to the surface, which
    /// covers sloped and curved faces.
    tangent_contact: Option<bool>,
    /// Also divide the faces among the orientations and order the visits.
    visits: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Response {
    rev: u64,
    setup: String,
    tool: String,
    #[serde(flatten)]
    report: AutoIndexReport,
    /// One fixed-axis operation per visit, in visiting order.
    #[serde(skip_serializing_if = "Option::is_none")]
    visits: Option<Vec<IndexVisit>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rotary_travel_deg: Option<f64>,
}

pub(super) async fn suggest(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    JsonInput(request): JsonInput<Request>,
) -> Result<Json<Response>, ApiError> {
    let requested_rev = expected(&headers, &mut Value::Null)?;
    let tool = request.tool.clone().ok_or_else(|| {
        ApiError::invalid(
            "Pick a tool for this toolpath first: the rotary positions are the ones its tool can reach",
        )
    })?;
    let job = app.find_job(&id).await?;
    let (rev, part, planned, run) = {
        let state = job.lock()?;
        check_rev(&state, requested_rev)?;
        let part = state
            .part
            .clone()
            .ok_or_else(|| ApiError::invalid("No analyzed STEP"))?;
        (
            state.rev,
            part,
            state.require_plan()?,
            state.verification_run(),
        )
    };
    let setup = geometry::display_setup(&planned, request.setup.as_deref())
        .map_err(ApiError::invalid)?["id"]
        .as_str()
        .ok_or_else(|| ApiError::internal("Plan is missing a setup ID"))?
        .to_owned();
    let defaults = AutoIndexOptions::default();
    let options = AutoIndexOptions {
        max_indexes: request.max_indexes.unwrap_or(defaults.max_indexes),
        min_gain_fraction: request
            .min_gain_fraction
            .unwrap_or(defaults.min_gain_fraction),
        allowed_normal_angle_rad: request
            .allowed_normal_angle_rad
            .unwrap_or(defaults.allowed_normal_angle_rad),
        tangent_contact: request.tangent_contact.unwrap_or(defaults.tangent_contact),
        ..defaults
    };
    let result = app
        .run_simulation_work(&run, move || {
            if request.visits == Some(true) {
                let plan = partition_for_job(
                    &part,
                    &planned,
                    &setup,
                    &tool,
                    request.faces,
                    &options,
                    &PartitionOptions::default(),
                )
                .map_err(ApiError::invalid)?;
                return Ok::<_, ApiError>(Response {
                    rev,
                    setup,
                    tool: tool.clone(),
                    report: plan.report,
                    visits: Some(plan.visits),
                    rotary_travel_deg: Some(plan.rotary_travel_deg),
                });
            }
            let report = suggest_for_job(
                &part,
                &planned,
                &setup,
                &tool,
                request.faces,
                &options,
            )
            .map_err(ApiError::invalid)?;
            Ok::<_, ApiError>(Response {
                rev,
                setup,
                tool,
                report,
                visits: None,
                rotary_travel_deg: None,
            })
        })
        .await;
    check_rev(&*job.lock()?, Some(rev))?;
    let response = result.map_err(ApiError::internal)?.ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "Index suggestion revision was superseded",
        )
    })??;
    Ok(Json(response))
}
