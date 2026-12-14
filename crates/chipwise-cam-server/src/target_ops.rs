//! Planner-validated operation suggestions for a geometry selection.

use std::{collections::BTreeSet, sync::Arc};

use axum::{
    Json,
    extract::{Path, State},
    http::HeaderMap,
};
use chipwise_cam::{OperationTargets, Part, Planned};
use futures_util::{StreamExt, TryStreamExt, stream};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{check_rev, expected};
use crate::{
    ApiError, JsonInput,
    draft::{Draft, has_explicit_targets},
    geometry, presentation,
    sessions::App,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    setup: Option<String>,
    targets: Value,
}

struct Trials {
    setup: String,
    draft: Draft,
    part: Arc<Part>,
    planned: Arc<Planned>,
    targets: Value,
    group: Option<(f64, usize, Value)>,
}

pub(super) async fn suggest(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    JsonInput(mut body): JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    let requested_rev = expected(&headers, &mut body)?;
    let job = app.find(&id)?;
    let (rev, draft, part, planned) = {
        let state = job.lock()?;
        check_rev(&state, requested_rev)?;
        let planned = state.require_plan()?;
        let part = state.part.clone().expect("planned part");
        (state.rev, state.draft.clone(), part, planned)
    };
    let request = Request::deserialize(body).map_err(ApiError::internal_json)?;
    let setup = geometry::display_setup(&planned, request.setup.as_deref())
        .map_err(ApiError::invalid)?["id"]
        .as_str()
        .ok_or_else(|| ApiError::internal("Plan is missing a setup ID"))?
        .to_owned();
    let picks = OperationTargets::deserialize(&request.targets).map_err(ApiError::internal_json)?;
    if picks.filter.is_some() || !has_explicit_targets(&request.targets) {
        return Err(ApiError::invalid(
            "Select explicit faces, edges or features",
        ));
    }
    let group = same_size_holes(&planned, &part, &setup, &picks);
    let trials = Arc::new(Trials {
        setup,
        draft,
        part,
        planned,
        targets: request.targets,
        group,
    });
    let entries: Vec<_> = presentation::libraries()["operationKinds"]
        .as_array()
        .expect("operation catalog")
        .iter()
        .filter(|entry| {
            let native = entry["nativeKind"].as_str().expect("native kind ID");
            entry["available"] != false && app.registry().supports(native)
        })
        .cloned()
        .collect();
    let result = stream::iter(entries)
        .map(|entry| {
            let trials = trials.clone();
            tokio::task::spawn_blocking(move || trials.suggestions(&entry))
        })
        // Add trials are independent. Limit live geometry clones per request.
        .buffered(4)
        .try_collect::<Vec<_>>()
        .await;
    check_rev(&*job.lock()?, Some(rev))?;
    let mut suggestions: Vec<_> = result
        .map_err(ApiError::internal)?
        .into_iter()
        .flatten()
        .collect();
    suggestions.sort_by_key(|(priority, _)| *priority);
    Ok(Json(json!({
        "suggestions": suggestions.into_iter().map(|(_, item)| item).collect::<Vec<_>>()
    })))
}

impl Trials {
    fn suggestions(&self, entry: &Value) -> Vec<(u8, Value)> {
        let kind = entry["id"].as_str().expect("catalog kind ID");
        let label = match kind {
            "adaptive" => "Clear pocket (adaptive)",
            "flatFinish" => "Finish floor",
            _ => entry["name"].as_str().expect("catalog kind name"),
        };
        let primary = (label.to_owned(), &self.targets);
        let group = self.group.as_ref().map(|(dia, count, targets)| {
            let label = format!("{label} all Ø{dia} holes ({count})");
            (label, targets)
        });
        std::iter::once(primary)
            .chain(group)
            .filter_map(|(label, targets)| {
                self.draft
                    .clone()
                    .edit(
                        "add",
                        None,
                        &json!({"kind":kind, "setup":self.setup, "targets":targets}),
                        Some(&self.planned),
                        &self.part,
                    )
                    .ok()?;
                Some((
                    priority(kind),
                    json!({"kind":kind, "label":label, "targets":targets}),
                ))
            })
            .collect()
    }
}

// Display order only. Every suggestion above still goes through the add path.
fn priority(kind: &str) -> u8 {
    match kind {
        "adaptive" | "drill" | "chamfer" => 0,
        "face" | "facing" | "flatFinish" | "spot" => 1,
        "pocket" | "rough3d" | "wallFinish" => 2,
        _ => 3,
    }
}

fn same_size_holes(
    planned: &Planned,
    part: &Part,
    setup: &str,
    picks: &OperationTargets,
) -> Option<(f64, usize, Value)> {
    let [selected] = picks.features.as_slice() else {
        return None;
    };
    if !picks.faces.is_empty() || !picks.edges.is_empty() {
        return None;
    }
    let reachable = planned.setup_hole_features(setup).collect::<BTreeSet<_>>();
    if !reachable.contains(selected.as_str()) {
        return None;
    }
    let holes = part.analysis["features"]
        .as_array()?
        .iter()
        .filter(|feature| feature["family"] == "holes")
        .filter_map(|feature| {
            let id = feature["id"].as_str()?;
            let dia = feature["record"]["diameter"].as_f64()?;
            reachable
                .contains(id)
                .then_some((id, presentation::rounded(dia, 100.)))
        });
    let dia = holes.clone().find(|(id, _)| id == selected)?.1;
    let group = holes
        .filter(|(_, diameter)| *diameter == dia)
        .map(|(id, _)| id)
        .collect::<BTreeSet<_>>();
    (group.len() > 1).then(|| (dia, group.len(), json!({"features":group})))
}

#[cfg(test)]
#[path = "target_ops/tests.rs"]
mod tests;
