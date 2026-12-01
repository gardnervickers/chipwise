//! Read-only accessibility suggestions for an existing job revision.

use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use chipwise_cam::auto_index::{AutoIndexOptions, AutoIndexReport, suggest_for_job};
use chipwise_geom::FaceId;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{check_rev, expected};
use crate::{ApiError, JsonInput, geometry, sessions::App};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    setup: Option<String>,
    tool: String,
    faces: Option<Vec<FaceId>>,
    max_indexes: Option<usize>,
    min_gain_fraction: Option<f64>,
    allowed_normal_angle_rad: Option<f64>,
}

#[derive(Serialize)]
pub(super) struct Response {
    rev: u64,
    setup: String,
    tool: String,
    #[serde(flatten)]
    report: AutoIndexReport,
}

pub(super) async fn suggest(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    JsonInput(request): JsonInput<Request>,
) -> Result<Json<Response>, ApiError> {
    let requested_rev = expected(&headers, &mut Value::Null)?;
    let job = app.find(&id)?;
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
        ..defaults
    };
    let result = app
        .run_simulation_work(&run, move || {
            let report = suggest_for_job(
                &part,
                &planned,
                &setup,
                &request.tool,
                request.faces,
                &options,
            )
            .map_err(ApiError::invalid)?;
            Ok::<_, ApiError>(Response {
                rev,
                setup,
                tool: request.tool,
                report,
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
