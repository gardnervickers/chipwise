//! Proposals: ranked, applicable suggestions for a selection. A proposal's
//! commands are exactly what the workbench would send to make the edit
//! itself, so accepting one is a `POST /commands` at the proposal's revision.
//!
//! Providers here: `plan` (the runs of toolpaths that machine features like
//! a picked one), `machine-feature` (toolpaths for a picked feature),
//! `fix-issue` (a refused toolpath's repair actions) and `stock-left` (a rest
//! toolpath kept to one place a toolpath leaves material).

use std::{
    collections::BTreeMap,
    collections::BTreeSet,
    sync::{Arc, Mutex},
};

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use chipwise_cam::{CancellationToken, Part, Planned, Planner, engine::NextRegistry, spec::picker};
use serde_json::{Value, json};

use crate::{ApiError, JsonInput, draft::Draft, geometry, sessions::App};

pub(super) async fn proposals(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    JsonInput(body): JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    let setup = body["setup"]
        .as_str()
        .ok_or_else(|| ApiError::invalid("setup is required"))?
        .to_owned();
    let job = app.find_job(&id).await?;
    let (rev, snapshot, part, planned, draft, prior) = {
        let state = job.lock()?;
        super::super::check_rev(&state, body["rev"].as_u64())?;
        let part = state
            .part
            .clone()
            .ok_or_else(|| ApiError::new(StatusCode::TOO_EARLY, "Wait for the part to load"))?;
        let prior = match state.current_plan() {
            Some(_) => Some(state.require_plan()?),
            None => None,
        };
        (
            state.rev,
            state.snapshot(&id),
            part,
            state.display_plan()?,
            state.editable_draft().clone(),
            prior,
        )
    };
    let mut out = Vec::new();
    let mut existing = Vec::new();
    if let Some(op) = body["op"].as_str() {
        out.extend(fix_issue(&snapshot, op));
    }
    if body["left"].is_object() {
        let mut proposals = stock_left(&snapshot, &setup, &body["left"], super::manifest());
        for proposal in proposals.iter_mut() {
            if let Err(why) = trial(&draft, &proposal["commands"], prior.as_deref(), &part) {
                proposal["available"] = json!(false);
                proposal["why"] = json!(why);
            }
        }
        out.extend(proposals);
    }
    if let Some(feature) = body["feature"].as_str().map(str::to_owned) {
        let wanted = setup.clone();
        let (found, proposals) = tokio::task::spawn_blocking(move || {
            let features = geometry::features(&part, &planned, Some(&wanted))?;
            let features = features.as_array().cloned().unwrap_or_default();
            let Some(picked) = features.iter().find(|f| f["id"] == feature.as_str()) else {
                return Ok((None, Vec::new()));
            };
            let mut proposals =
                feature_plans(&snapshot, &features, picked, &wanted, super::manifest());
            proposals.extend(machine_feature(
                &snapshot,
                &features,
                picked,
                &wanted,
                super::manifest(),
            ));
            proposals.extend(hole_recipes(
                &snapshot,
                Some(&planned.plan),
                picked,
                &wanted,
                super::manifest(),
            ));
            for proposal in proposals.iter_mut().filter(|p| p["available"] == true) {
                if let Err(why) = trial(&draft, &proposal["commands"], prior.as_deref(), &part) {
                    proposal["available"] = json!(false);
                    proposal["suggested"] = json!(false);
                    proposal["why"] = json!(why);
                }
            }
            sort(&mut proposals);
            Ok::<_, String>((Some(machined_by(&snapshot, picked)), proposals))
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::invalid)?;
        existing = found.ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                format!("Unknown feature {}", body["feature"]),
            )
        })?;
        out.extend(proposals);
    }
    Ok(Json(
        json!({"rev":rev, "proposals":out, "existing":existing}),
    ))
}

/// Applies a proposal's commands to a copy of the draft, the same checks a
/// real edit runs, so the card can say why an option does not fit.
fn trial(
    draft: &Draft,
    commands: &Value,
    prior: Option<&Planned>,
    part: &Part,
) -> Result<(), String> {
    let mut copy = draft.clone();
    super::apply_batch(&mut copy, &json!({"commands": commands}), prior, part)
        .map(|_| ())
        .map_err(|error| error.message)
}

/// The machine time one option's toolpaths add, in seconds, planned on a
/// copy of the job. The workbench asks for each suggested option in turn,
/// so each time shows as soon as it is planned. `busy` means the job's own
/// plan has the planner; ask again once it has planned.
pub(super) async fn option_time(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    JsonInput(body): JsonInput<Value>,
) -> Result<Json<Value>, ApiError> {
    let job = app.find_job(&id).await?;
    let (draft, prior, part, planner) = {
        let state = job.lock()?;
        super::super::check_rev(&state, body["rev"].as_u64())?;
        let (Some(part), Some(planner)) = (state.part.clone(), state.option_planner()) else {
            return Err(ApiError::new(
                StatusCode::TOO_EARLY,
                "Wait for the part to load",
            ));
        };
        if state.working {
            return Ok(Json(json!({"seconds": null, "busy": true})));
        }
        let prior = match state.current_plan() {
            Some(_) => Some(state.require_plan()?),
            None => None,
        };
        (state.editable_draft().clone(), prior, part, planner)
    };
    let commands = body["commands"].clone();
    let timed = tokio::task::spawn_blocking(move || {
        let (engine, timing) = planner;
        timed_option(
            &draft,
            &commands,
            prior.as_deref(),
            &part,
            &engine,
            &timing,
            app.registry(),
        )
    })
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(match timed {
        Ok(seconds) => json!({"seconds": seconds, "busy": false}),
        Err(Busy) => json!({"seconds": null, "busy": true}),
    }))
}

/// The job's own plan has, or took, the part's planner.
struct Busy;

/// Plans the job with the option's toolpaths added and those after them
/// left out; the part's planner reuses every toolpath before them. `None`
/// if the option does not apply, its plan fails, or its toolpaths make no
/// motion, as when earlier toolpaths already cut the feature.
fn timed_option(
    draft: &Draft,
    commands: &Value,
    prior: Option<&Planned>,
    part: &Part,
    planner: &Mutex<Planner>,
    timing: &Mutex<CancellationToken>,
    registry: &NextRegistry,
) -> Result<Option<f64>, Busy> {
    let mut copy = draft.clone();
    let Ok(result) = super::apply_batch(&mut copy, &json!({"commands": commands}), prior, part)
    else {
        return Ok(None);
    };
    let added: BTreeSet<&str> = result["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|result| result["opId"].as_str())
        .collect();
    // Toolpaths after the option's own cannot change its time.
    let sequence: Vec<String> = copy
        .engine
        .setups
        .iter()
        .flat_map(|setup| copy.ordered_operations(&setup.id))
        .map(|op| op.id.clone())
        .collect();
    let Some(last) = sequence.iter().rposition(|id| added.contains(id.as_str())) else {
        return Ok(None);
    };
    for id in &sequence[last + 1..] {
        let _ = copy.edit("delete", Some(id), &json!({}), prior, part);
    }
    let Ok(job) = copy.prepare(part) else {
        return Ok(None);
    };
    // Never wait for the planner: a job planning now goes first, and a job
    // plan that starts meanwhile cancels this one.
    let cancellation = CancellationToken::default();
    *timing.lock().map_err(|_| Busy)? = cancellation.clone();
    let mut engine = planner.try_lock().map_err(|_| Busy)?;
    if cancellation.is_cancelled() {
        return Err(Busy);
    }
    engine.set_cancellation(cancellation.clone());
    let planned = engine.plan_preview_with_registry(part, job, registry);
    engine.set_cancellation(CancellationToken::default());
    drop(engine);
    if cancellation.is_cancelled() {
        return Err(Busy);
    }
    let Ok(planned) = planned else {
        return Ok(None);
    };
    let profile = crate::presentation::libraries()["machines"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|machine| machine["id"] == planned.job.machine)
        .unwrap_or(&Value::Null);
    let summary = crate::presentation::operation_motion_summary(part, &planned, profile, None);
    let seconds: Option<f64> = added.iter().map(|id| summary.seconds(id)).sum();
    Ok(seconds.map(|seconds| (seconds * 10.0).round() / 10.0))
}

fn sort(proposals: &mut [Value]) {
    proposals.sort_by(|a, b| {
        (b["available"] == true)
            .cmp(&(a["available"] == true))
            .then(b["score"].as_u64().cmp(&a["score"].as_u64()))
            .then(
                a["label"]
                    .as_str()
                    .unwrap_or_default()
                    .cmp(b["label"].as_str().unwrap_or_default()),
            )
    });
}

fn ops(snapshot: &Value) -> impl Iterator<Item = (&Value, &Value)> {
    snapshot["setups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|setup| {
            setup["ops"]
                .as_array()
                .into_iter()
                .flatten()
                .map(move |op| (setup, op))
        })
}

fn strings(value: &Value) -> impl Iterator<Item = &str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

fn faces(value: &Value) -> BTreeSet<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .map(|face| match face {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        })
        .collect()
}

/// How a toolpath addresses a feature of this kind, from the manifest.
pub(crate) fn targets_for(manifest: &Value, feature: &Value) -> Value {
    let address = manifest["featureKinds"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|kind| kind["id"] == feature["kind"])
        .and_then(|kind| kind["address"].as_str())
        .unwrap_or("features");
    match address {
        "faces" => json!({"faces": feature["faces"]}),
        address => json!({ address: [feature["id"]] }),
    }
}

/// Toolpaths that already cut this feature, by id, face or edge.
pub(crate) fn machined_by(snapshot: &Value, feature: &Value) -> Vec<Value> {
    ops(snapshot)
        .filter(|(_, op)| cuts(op, feature))
        .map(|(setup, op)| json!({"op":op["id"], "setup":setup["id"], "n":op["n"], "name":op["name"]}))
        .collect()
}

fn cuts(op: &Value, feature: &Value) -> bool {
    let id = feature["id"].as_str().unwrap_or_default();
    let owned = faces(&feature["faces"]);
    let t = &op["targets"];
    strings(&t["features"]).any(|f| f == id)
        || strings(&t["edges"]).any(|e| e == id)
        || faces(&t["faces"]).iter().any(|f| owned.contains(f))
}

/// Plans for a feature: each run of toolpath kinds that machines other
/// features of its kind in this setup, in machining order, as one proposal
/// that adds them all. Only runs of two or more kinds (one kind is an option
/// of its own). Runs on features of the same size come first, then the most
/// common. A generic face or edge is cut by too many kinds of toolpath for a
/// run to mean anything, so it gets none.
pub(crate) fn feature_plans(
    snapshot: &Value,
    features: &[Value],
    feature: &Value,
    setup: &str,
    manifest: &Value,
) -> Vec<Value> {
    let Some(spec) = manifest["featureKinds"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|kind| kind["id"] == feature["kind"])
        .filter(|kind| kind["generic"] == false)
    else {
        return Vec::new();
    };
    let sizes = size_paths(spec["dimensions"].as_str().unwrap_or_default());
    let same_size = |other: &Value| {
        !sizes.is_empty()
            && sizes.iter().all(|path| {
                let (a, b) = (other.pointer(path), feature.pointer(path));
                match (a.and_then(Value::as_f64), b.and_then(Value::as_f64)) {
                    (Some(a), Some(b)) => (a - b).abs() < 0.05,
                    _ => a == b,
                }
            })
    };
    let here: Vec<&Value> = ops(snapshot)
        .filter(|(s, op)| s["id"] == setup && op["enabled"] != false)
        .map(|(_, op)| op)
        .collect();
    // Each run with how many features it machines and how many of the same size.
    let mut runs: Vec<(Vec<&str>, u64, u64)> = Vec::new();
    for other in features
        .iter()
        .filter(|f| f["kind"] == feature["kind"] && f["id"] != feature["id"])
    {
        let mut run: Vec<&str> = Vec::new();
        for kind in here
            .iter()
            .filter(|op| cuts(op, other))
            .filter_map(|op| op["kind"].as_str())
        {
            if !run.contains(&kind) {
                run.push(kind);
            }
        }
        if run.len() < 2 {
            continue;
        }
        let like = u64::from(same_size(other));
        match runs.iter_mut().find(|(seen, ..)| *seen == run) {
            Some((_, count, alike)) => {
                *count += 1;
                *alike += like;
            }
            None => runs.push((run, 1, like)),
        }
    }
    let kinds = manifest["toolpathKinds"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let targets = targets_for(manifest, feature);
    let feature_id = feature["id"].as_str().unwrap_or_default();
    let mut plans: Vec<Value> = runs
        .into_iter()
        .filter_map(|(run, count, like)| {
            if !run.iter().all(|id| picker::offers_kind(id)) {
                return None;
            }
            let specs = run
                .iter()
                .map(|id| kinds.iter().find(|k| k["id"] == *id))
                .collect::<Option<Vec<_>>>()?;
            if specs
                .iter()
                .any(|k| k["available"] == false || declares(manifest, k, feature) == Some(false))
            {
                return None;
            }
            let label = specs
                .iter()
                .filter_map(|k| k["name"].as_str())
                .collect::<Vec<_>>()
                .join(" + ");
            Some(json!({
                "id": format!("plan:{}:{feature_id}", run.join("+")),
                "provider": "plan",
                "kinds": run,
                "label": label,
                "available": true,
                "suggested": true,
                "score": 200 + 1000 * like + count,
                "commands": run.iter().map(|kind| json!({"action":"add", "body":{"kind":kind, "setup":setup, "targets":targets}})).collect::<Vec<_>>(),
            }))
        })
        .collect();
    sort(&mut plans);
    plans
}

/// Multi-tool hole processes from the manifest for a picked hole. Each
/// adds one ordinary toolpath per step, in order, as one edit. A threaded
/// hole is offered the tapping process; a plain one the drilling and
/// reaming processes. A reamer's pilot is the largest library drill that
/// leaves it no more than its allowable stock.
pub(crate) fn hole_recipes(
    snapshot: &Value,
    plan: Option<&Value>,
    feature: &Value,
    setup: &str,
    manifest: &Value,
) -> Vec<Value> {
    let Some(diameter) = feature["dia"].as_f64() else {
        return Vec::new();
    };
    let feature_id = feature["id"].as_str().unwrap_or_default();
    let threaded = plan.is_some_and(|plan| {
        plan["setups"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|setup| setup["operations"].as_array().into_iter().flatten())
            .any(|target| {
                target["kind"]
                    .as_str()
                    .is_some_and(chipwise_cam::authoring::threads_kind)
                    && strings(&target["features"]).any(|id| id == feature_id)
            })
    });
    let tools: Vec<&Value> = snapshot["toolLibrary"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    let largest = |kind: &str, range: std::ops::RangeInclusive<f64>| {
        tools
            .iter()
            .filter(|tool| tool["type"] == kind)
            .filter_map(|tool| tool["diameter"].as_f64())
            .filter(|size| range.contains(size))
            .max_by(f64::total_cmp)
    };
    let targets = targets_for(manifest, feature);
    let mut out = Vec::new();
    for recipe in manifest["recipes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|recipe| recipe["featureKind"] == feature["kind"])
    {
        let id = recipe["id"].as_str().unwrap_or_default();
        let steps = recipe["steps"].as_array().cloned().unwrap_or_default();
        if recipe["threads"].as_bool() != Some(threaded) {
            continue;
        }
        let mut params = vec![json!({}); steps.len()];
        let mut why = Value::Null;
        let pilot = &recipe["reamerPilot"];
        if let (Some(drill), Some(drill_tool), Some(ream_tool), Some(stock)) = (
            pilot["drillStep"].as_u64(),
            pilot["drillTool"].as_str(),
            pilot["reamTool"].as_str(),
            pilot["maxStockMm"].as_f64(),
        ) {
            if largest(ream_tool, diameter - 0.005..=diameter + 0.005).is_none() {
                why = json!(format!("No Ø{diameter} mm reamer in the tool library."));
            } else if let Some(size) = largest(drill_tool, diameter - stock..=diameter - 0.05) {
                params[drill as usize] = json!({"pilot_diameter_mm": size});
            } else {
                why = json!(format!(
                    "No drill in the tool library leaves a Ø{diameter} mm reamer 0.05 to {stock} mm."
                ));
            }
        }
        out.push(json!({
            "id": format!("recipe:{id}:{feature_id}"),
            "provider": "recipe",
            "kinds": steps.iter().map(|step| step["kind"].clone()).collect::<Vec<_>>(),
            "label": recipe["label"],
            "available": why.is_null(),
            "why": why,
            "suggested": false,
            "score": 150,
            "commands": steps.iter().zip(params).map(|(step, params)| {
                let mut body = json!({"kind": step["kind"], "setup": setup, "targets": targets});
                if params.as_object().is_some_and(|params| !params.is_empty()) {
                    body["params"] = params;
                }
                json!({"action":"add", "body": body})
            }).collect::<Vec<_>>(),
        }));
    }
    out
}

/// The feature fields a kind's dimensions line reads, as JSON pointers:
/// "Ø{dia} · {depth} deep" reads /dia and /depth.
fn size_paths(dimensions: &str) -> Vec<String> {
    dimensions
        .split('{')
        .skip(1)
        .filter_map(|part| part.split_once('}'))
        .map(|(path, _)| format!("/{}", path.replace('.', "/")))
        .collect()
}

/// Every toolpath kind, ranked for this feature: kinds whose spec declares
/// the feature kind first, then kinds this job already uses on features of
/// the same kind. A kind whose spec declares other targets is left out.
pub(crate) fn machine_feature(
    snapshot: &Value,
    features: &[Value],
    feature: &Value,
    setup: &str,
    manifest: &Value,
) -> Vec<Value> {
    let kind_of: BTreeMap<&str, &Value> = features
        .iter()
        .filter_map(|f| Some((f["id"].as_str()?, &f["kind"])))
        .collect();
    let mut usage: BTreeMap<&str, u32> = BTreeMap::new();
    for (_, op) in ops(snapshot) {
        let Some(kind) = op["kind"].as_str() else {
            continue;
        };
        if strings(&op["targets"]["features"]).any(|f| kind_of.get(f) == Some(&&feature["kind"])) {
            *usage.entry(kind).or_default() += 1;
        }
    }
    let targets = targets_for(manifest, feature);
    let feature_id = feature["id"].as_str().unwrap_or_default();
    let mut out: Vec<Value> = manifest["toolpathKinds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|kind| {
            let id = kind["id"].as_str()?;
            if !picker::offers_kind(id) {
                return None;
            }
            let declared = declares(manifest, kind, feature);
            if declared == Some(false) && kind["targets"].is_array() {
                return None;
            }
            let available = kind["available"] != false;
            let score = if declared == Some(true) {
                100
            } else {
                usage.get(id).copied().unwrap_or(0)
            };
            Some(json!({
                "id": format!("machine-feature:{id}:{feature_id}"),
                "provider": "machine-feature",
                "kind": id,
                "label": kind["name"],
                "available": available,
                "why": if available { Value::Null } else { kind["reason"].clone() },
                "score": score,
                "suggested": available && score > 0,
                "commands": [{"action":"add", "body":{"kind":id, "setup":setup, "targets":targets}}],
            }))
        })
        .collect();
    sort(&mut out);
    out
}

/// Whether a kind's spec says it machines this feature: `Some(true)` when it
/// names the feature's kind (or, for a generic face or edge, takes faces or
/// edges at all), `Some(false)` when it names targets that leave it out, and
/// `None` when the spec says nothing.
fn declares(manifest: &Value, kind: &Value, feature: &Value) -> Option<bool> {
    if let Some(list) = kind["targets"].as_array() {
        return Some(list.contains(&feature["kind"]));
    }
    let targets = &kind["schema"]["targets"];
    if !targets.is_object() {
        return None;
    }
    let named = |key: &str| targets[key].as_array().is_some_and(|list| !list.is_empty());
    let address = manifest["featureKinds"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|k| k["id"] == feature["kind"])
        .and_then(|k| k["address"].as_str());
    Some(match address {
        Some("faces") => named("faces"),
        Some("edges") => named("edges"),
        _ => targets["featureKinds"]
            .as_array()
            .is_some_and(|list| list.contains(&feature["kind"])),
    })
}

/// Half the side of the square a stock-left rest toolpath stays inside,
/// round the place the material is left.
const LEFT_REACH_MM: f64 = 6.0;

/// A rest toolpath kept to a square round one place a toolpath leaves
/// material, placed after that toolpath. Which rest toolpath follows which
/// comes from the spec registry.
pub(crate) fn stock_left(
    snapshot: &Value,
    setup: &str,
    left: &Value,
    manifest: &Value,
) -> Vec<Value> {
    let source = left["op"].as_str().and_then(|id| {
        ops(snapshot)
            .find(|(s, op)| s["id"] == setup && op["id"] == id)
            .map(|(_, op)| op)
    });
    let Some(wanted) = picker::follow_up(source.and_then(|op| op["kind"].as_str())) else {
        return Vec::new();
    };
    let Some(kind) = manifest["toolpathKinds"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|kind| kind["id"] == wanted)
    else {
        return Vec::new();
    };
    let xyz: Vec<f64> = left["xyz"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .collect();
    let [x, y, _] = xyz[..] else {
        return Vec::new();
    };
    let reach = left["reach"]
        .as_f64()
        .filter(|r| r.is_finite() && *r > 0.0)
        .unwrap_or(LEFT_REACH_MM);
    let round = |v: f64| (v * 1e4).round() / 1e4;
    let box_ = json!({"minX":round(x - reach),"maxX":round(x + reach),"minY":round(y - reach),"maxY":round(y + reach)});
    let after = source.and_then(|op| op["id"].as_str());
    let mut body = json!({"kind":kind["id"],"setup":setup,"params":{"containment":box_},
        "name":format!("{} X{} Y{}", kind["name"].as_str().unwrap_or("Rest"), round(x), round(y))});
    if let Some(after) = after {
        body["after"] = json!(after);
    }
    vec![json!({
        "id": format!("stock-left:{}:{}", round(x), round(y)),
        "provider": "stock-left",
        "label": kind["name"],
        "available": kind["available"] != false,
        "suggested": true,
        "score": 0,
        "commands": [{"action":"add","body":body}],
    })]
}

/// A refused toolpath's repair actions, as proposals.
pub(crate) fn fix_issue(snapshot: &Value, op_id: &str) -> Vec<Value> {
    let Some((_, op)) = ops(snapshot).find(|(_, op)| op["id"] == op_id) else {
        return Vec::new();
    };
    op["refusal"]["actions"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, action)| action["patch"].is_object())
        .map(|(index, action)| {
            json!({
                "id": format!("fix-issue:{op_id}:{index}"),
                "provider": "fix-issue",
                "label": action["label"],
                "available": true,
                "suggested": index == 0,
                "score": 0,
                "commands": [{"action":"edit", "target":op_id, "body":action["patch"]}],
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> Value {
        json!({
            "featureKinds": [
                {"id":"f1","address":"features","generic":false,"dimensions":"Ø{dia}"},
                {"id":"f2","address":"faces","generic":true},
                {"id":"f3","address":"edges","generic":true},
            ],
            "toolpathKinds": [
                {"id":"parallel","name":"Spiral"},
                {"id":"contour","name":"Contour"},
                {"id":"wrapped_pocket","name":"Wrapped","available":false,"reason":"Needs a rotary axis."},
                {"id":"trace","name":"Other","targets":["f9"]},
                {"id":"drill","name":"Declared","targets":["f1"]},
            ],
        })
    }

    fn snapshot() -> Value {
        json!({"setups":[{"id":"s1","ops":[
            {"id":"a","n":1,"name":"A","kind":"parallel","targets":{"features":["h1"]}},
            {"id":"b","n":2,"name":"B","kind":"contour","targets":{"faces":[3]},
             "refusal":{"actions":[{"label":"Use a longer tool","patch":{"toolId":"t9"}},{"label":"Read more"}]}},
        ]}]})
    }

    #[test]
    fn plans_follow_the_runs_that_machine_features_of_the_same_kind() {
        let m = manifest();
        let snapshot = json!({"setups":[{"id":"s1","ops":[
            {"id":"a","kind":"contour","targets":{"features":["h1","h2","h3"]}},
            {"id":"b","kind":"parallel","targets":{"features":["h1","h2"]}},
            {"id":"c","kind":"drill","targets":{"features":["h3","h5"]}},
            {"id":"d","kind":"wrapped_pocket","targets":{"features":["h3"]}},
            {"id":"e","kind":"parallel","enabled":false,"targets":{"features":["h3"]}},
            {"id":"g","kind":"parallel","targets":{"features":["h5"]}},
        ]},{"id":"s2","ops":[
            {"id":"f","kind":"drill","targets":{"features":["h2"]}},
        ]}]});
        let features = [
            json!({"id":"h1","kind":"f1","dia":5.0}),
            json!({"id":"h2","kind":"f1","dia":5.0}),
            json!({"id":"h3","kind":"f1","dia":9.0}),
            json!({"id":"h4","kind":"f1","dia":9.0}),
            json!({"id":"g1","kind":"f2","faces":[1]}),
            json!({"id":"h5","kind":"f1","dia":9.0}),
        ];
        let plans = feature_plans(&snapshot, &features, &features[3], "s1", &m);
        // h5's run is on a hole of the same size, so it leads the more common
        // run of h1 and h2; h3's run takes an unavailable kind.
        let ranked: Vec<_> = plans
            .iter()
            .map(|p| (p["label"].clone(), p["score"].clone()))
            .collect();
        assert_eq!(
            ranked,
            [
                (json!("Declared + Spiral"), json!(1201)),
                (json!("Contour + Spiral"), json!(202)),
            ]
        );
        assert_eq!(
            plans[1]["commands"],
            json!([
                {"action":"add","body":{"kind":"contour","setup":"s1","targets":{"features":["h4"]}}},
                {"action":"add","body":{"kind":"parallel","setup":"s1","targets":{"features":["h4"]}}},
            ])
        );
        // A feature is not offered a plan from itself alone, nor a generic face.
        assert!(feature_plans(&snapshot, &features[..1], &features[0], "s1", &m).is_empty());
        assert!(feature_plans(&snapshot, &features, &features[4], "s1", &m).is_empty());
        assert_eq!(size_paths("Ø{dia} · {size.0} deep"), ["/dia", "/size/0"]);
    }

    #[test]
    fn targets_follow_the_manifest_address() {
        let m = manifest();
        assert_eq!(
            targets_for(&m, &json!({"id":"h1","kind":"f1","faces":[1]})),
            json!({"features":["h1"]})
        );
        assert_eq!(
            targets_for(&m, &json!({"id":"x","kind":"f2","faces":[3,4]})),
            json!({"faces":[3,4]})
        );
        assert_eq!(
            targets_for(&m, &json!({"id":"e","kind":"f3","faces":[5]})),
            json!({"edges":["e"]})
        );
    }

    #[test]
    fn machined_by_matches_ids_and_faces() {
        let found = machined_by(&snapshot(), &json!({"id":"x","kind":"f2","faces":[3]}));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["op"], "b");
    }

    #[test]
    fn ranks_declared_then_used_kinds_and_keeps_unavailable_last() {
        let features = vec![
            json!({"id":"h1","kind":"f1","faces":[1]}),
            json!({"id":"h2","kind":"f1","faces":[2]}),
        ];
        let out = machine_feature(&snapshot(), &features, &features[1], "s1", &manifest());
        let order: Vec<_> = out.iter().map(|p| p["kind"].as_str().unwrap()).collect();
        assert_eq!(order, ["drill", "parallel", "contour", "wrapped_pocket"]);
        assert_eq!(out[1]["suggested"], true);
        assert_eq!(out[2]["suggested"], false);
        assert_eq!(out[3]["available"], false);
        assert_eq!(
            out[1]["commands"],
            json!([{"action":"add","body":{"kind":"parallel","setup":"s1","targets":{"features":["h2"]}}}])
        );
    }

    #[test]
    fn spec_targets_rank_kinds_that_name_the_feature_first() {
        let m = json!({
            "featureKinds": [
                {"id":"f1","address":"features"},
                {"id":"f2","address":"faces"},
            ],
            "toolpathKinds": [
                {"id":"parallel","name":"Names f1","schema":{"targets":{"featureKinds":["f1"],"faces":[],"edges":[]}}},
                {"id":"contour","name":"Faces only","schema":{"targets":{"featureKinds":[],"faces":["planarUp"],"edges":[]}}},
                {"id":"wrapped_pocket","name":"Silent"},
            ],
        });
        let snap = json!({"setups":[]});
        let hole = json!({"id":"h1","kind":"f1","faces":[1]});
        let out = machine_feature(&snap, std::slice::from_ref(&hole), &hole, "s1", &m);
        let order: Vec<_> = out.iter().map(|p| p["kind"].as_str().unwrap()).collect();
        assert_eq!(order[0], "parallel");
        assert_eq!(
            out.len(),
            3,
            "a kind the spec leaves out is still offered, just not suggested"
        );
        let face = json!({"id":"face-1","kind":"f2","faces":["face-1"]});
        let out = machine_feature(&snap, std::slice::from_ref(&face), &face, "s1", &m);
        assert_eq!(out[0]["kind"], "contour");
        assert_eq!(out[0]["suggested"], true);
    }

    #[test]
    fn stock_left_adds_a_pencil_after_finishing_and_nothing_after_clearing() {
        // Pencil follows a finishing toolpath. Rest roughing, which would
        // follow one that clears stock, is withdrawn for now: nothing is
        // offered after one.
        let rough = "restRough";
        let pencil = picker::follow_up(Some("contour")).unwrap();
        let manifest = json!({"toolpathKinds":[
            {"id":rough,"name":"Rest roughing"},
            {"id":pencil,"name":"Pencil"},
        ]});
        let mut snap = snapshot();
        snap["setups"][0]["ops"][0]["kind"] = json!(rough);
        let left = json!({"xyz":[33.0, 36.0, -11.0], "op":"a"});
        assert!(stock_left(&snap, "s1", &left, &manifest).is_empty());
        // What a finishing toolpath leaves is penciled, right after it.
        let finish = stock_left(
            &snap,
            "s1",
            &json!({"xyz":[1.0, 2.0, 0.0], "op":"b"}),
            &manifest,
        );
        let body = &finish[0]["commands"][0]["body"];
        assert_eq!(body["kind"], pencil);
        assert_eq!(body["after"], "b");
        assert!(stock_left(&snap, "s2", &left, &manifest).is_empty());
        assert!(stock_left(&snap, "s1", &json!({"xyz":[1.0]}), &manifest).is_empty());
        assert!(stock_left(&snap, "s1", &left, &json!({})).is_empty());
    }

    #[test]
    fn only_authoring_kinds_are_proposed_even_when_saved_operations_use_other_kinds() {
        let mut manifest = manifest();
        let hidden = [
            "drilling",
            "restRough",
            "steepShallow",
            "scallop",
            "rotary_rough",
        ];
        let new_kinds = hidden
            .iter()
            .map(|kind| json!({"id":kind,"name":kind,"available":true,"targets":["f1"]}));
        manifest["toolpathKinds"]
            .as_array_mut()
            .unwrap()
            .extend(new_kinds);
        let features = [
            json!({"id":"h1","kind":"f1"}),
            json!({"id":"h2","kind":"f1"}),
        ];
        let suggestions = machine_feature(&snapshot(), &features, &features[0], "s1", &manifest);
        assert_eq!(
            suggestions.iter().filter(|p| p["kind"] == "drill").count(),
            1
        );
        assert!(
            suggestions
                .iter()
                .all(|p| !hidden.contains(&p["kind"].as_str().unwrap()))
        );
        for kind in hidden {
            let saved = json!({"setups":[{"id":"s1","ops":[
                {"kind":"drill","targets":{"features":["h1"]}},
                {"kind":kind,"targets":{"features":["h1"]}},
            ]}]});
            assert!(
                feature_plans(&saved, &features, &features[1], "s1", &manifest).is_empty(),
                "{kind}"
            );
        }
    }

    #[test]
    fn fix_issue_offers_patch_actions_only() {
        let out = fix_issue(&snapshot(), "b");
        assert_eq!(out.len(), 1);
        assert_eq!(
            out[0]["commands"],
            json!([{"action":"edit","target":"b","body":{"toolId":"t9"}}])
        );
        assert!(fix_issue(&snapshot(), "a").is_empty());
    }

    /// A multi-tool hole process is one add command per step, in order, on
    /// the picked hole. A plain hole is offered drilling and reaming, a
    /// threaded one tapping, and a process the library has no tool for says
    /// which tool is missing.
    #[test]
    fn hole_processes_follow_the_hole_and_the_tool_library() {
        let manifest = super::super::manifest();
        let recipes = manifest["recipes"].as_array().unwrap();
        let ream = recipes
            .iter()
            .find(|recipe| recipe["id"] == "spot_drill_ream")
            .unwrap();
        let steps = |recipe: &Value| -> Vec<Value> {
            recipe["steps"]
                .as_array()
                .unwrap()
                .iter()
                .map(|step| step["kind"].clone())
                .collect()
        };
        assert_eq!(steps(ream).len(), 3);
        let reamer = manifest["commands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|command| command["id"] == "machine_holes")
            .unwrap()["methods"]
            .as_array()
            .unwrap()
            .iter()
            .find(|method| method["id"] == "ream")
            .unwrap();
        assert_eq!(reamer["cycles"][0]["value"], "G85");

        // A Ø6 hole and a library with no reamer.
        let feature = json!({"id": "holes:1", "kind": ream["featureKind"], "dia": 6.0});
        let snapshot = json!({"setups": [], "toolLibrary": []});
        let offered = |plan: Option<&Value>| -> std::collections::BTreeMap<String, Value> {
            hole_recipes(&snapshot, plan, &feature, "top", manifest)
                .into_iter()
                .map(|recipe| (recipe["label"].as_str().unwrap().to_owned(), recipe))
                .collect()
        };
        let plain = offered(None);
        assert!(!plain.contains_key("Spot, drill, tap"), "{plain:?}");
        let reamed = &plain["Spot, drill, ream"];
        assert_eq!(reamed["available"], false);
        assert_eq!(reamed["why"], "No Ø6 mm reamer in the tool library.");
        let chosen = &plain["Spot, drill"];
        assert_eq!(chosen["provider"], "recipe");
        assert_eq!(chosen["available"], true, "{chosen}");
        let targets = targets_for(manifest, &feature);
        let drilled = recipes
            .iter()
            .find(|recipe| recipe["label"] == "Spot, drill")
            .unwrap();
        assert_eq!(steps(drilled)[0], steps(ream)[0]);
        assert_eq!(steps(drilled)[1], "drill");
        assert_eq!(steps(ream)[1], "drilling");
        let adds: Vec<Value> = steps(drilled)
            .into_iter()
            .map(|kind| json!({"action":"add", "body":{"kind":kind, "setup":"top", "targets":targets}}))
            .collect();
        assert_eq!(chosen["commands"], json!(adds));

        // The plan reads this hole as threaded.
        let tap = recipes
            .iter()
            .find(|recipe| recipe["threads"] == true)
            .and_then(|recipe| steps(recipe).pop())
            .unwrap();
        assert!(chipwise_cam::authoring::threads_kind(tap.as_str().unwrap()));
        let threaded = json!({"setups": [{"operations": [
            {"kind": tap, "features": ["holes:1"]},
        ]}]});
        let tapped = offered(Some(&threaded));
        assert!(tapped.contains_key("Spot, drill, tap"), "{tapped:?}");
        assert!(!tapped.contains_key("Spot, drill"), "{tapped:?}");
    }

    /// Every reamer in the default library is offered its spot, drill and
    /// ream process on a plain hole of its size, with a library pilot drill
    /// that leaves it a reamable allowance (#78).
    #[test]
    fn default_reamers_offer_the_spot_drill_ream_process() {
        let library = chipwise_cam::cutting::default_library();
        let tools = library["tools"].as_array().unwrap();
        let snapshot = json!({"setups": [], "toolLibrary": tools});
        let manifest = super::super::manifest();
        let hole = crate::geometry::feature_kind("hole").unwrap_or("hole");
        let reamers: Vec<f64> = tools
            .iter()
            .filter(|tool| tool["type"] == "reamer")
            .filter_map(|tool| tool["diameter"].as_f64())
            .collect();
        assert!(reamers.len() >= 6, "{reamers:?}");
        for diameter in reamers {
            let feature = json!({"id": "h1", "kind": hole, "dia": diameter});
            let offered = hole_recipes(&snapshot, None, &feature, "top", manifest);
            let ream = offered
                .iter()
                .find(|recipe| recipe["label"] == "Spot, drill, ream")
                .unwrap_or_else(|| panic!("Ø{diameter}: {offered:?}"));
            assert_eq!(ream["available"], true, "Ø{diameter}: {ream}");
            let drill = &ream["commands"][1]["body"];
            assert_eq!(drill["kind"], "drilling");
            Draft::new("coupon.step", "coupon")
                .check_options("add", None, drill)
                .unwrap();
            let pilot = drill["params"]["pilot_diameter_mm"].as_f64().unwrap();
            let stock = chipwise_cam::authoring::MAX_REAM_STOCK_MM;
            assert!(
                (diameter - 2.0 * stock..=diameter - 0.05).contains(&pilot),
                "Ø{diameter} pilot {pilot}"
            );
        }
    }
}
