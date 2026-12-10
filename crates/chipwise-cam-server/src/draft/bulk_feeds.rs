use chipwise_cam::spec::OpKind;
use super::{Draft, Operation, Value, native_param, param_error};
use crate::presentation::tool_entry;
use serde::Deserialize;
use serde_json::{Map, json};
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    scope: Scope,
    field: Field,
    value: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Scope {
    Ops(Vec<String>),
    Tool(String),
    Material(String),
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Field {
    Rpm,
    SurfaceSpeed,
    ChipLoad,
    Feed,
    ScaleSpeeds,
}

impl Draft {
    pub(super) fn bulk_feeds(&mut self, body: &Value) -> Result<Value, String> {
        let request: Request = serde_json::from_value(body.clone())
            .map_err(|error| format!("Bulk cutting edit: {error}"))?;
        if !request.value.is_finite() || request.value <= 0. {
            return Err("Enter a positive cutting value.".into());
        }
        let selected = match &request.scope {
            Scope::Ops(ids) => {
                let selected = ids.iter().collect::<BTreeSet<_>>();
                if selected.len() != ids.len() {
                    return Err("Select each operation at most once.".into());
                }
                for id in ids {
                    self.operation_index(id)?;
                }
                selected
            }
            Scope::Material(id) if self.settings["material"] != id.as_str() => {
                return Err("Choose the job's current material.".into());
            }
            _ => BTreeSet::new(),
        };
        let mut edits = Vec::new();
        let mut skipped = Vec::new();
        for op in self
            .engine
            .operations
            .iter()
            .filter(|op| !self.is_deleted(&op.id))
        {
            match &request.scope {
                Scope::Ops(_) if !selected.contains(&op.id) => continue,
                Scope::Tool(id) => {
                    let tools = tool_ids(op);
                    let matches = |tool: &&str| {
                        id == *tool
                            || id
                                .strip_prefix('T')
                                .and_then(|number| number.parse::<u64>().ok())
                                .is_some_and(|number| {
                                    tool_entry(&self.engine, tool).is_some_and(|entry| {
                                        entry["number"].as_u64() == Some(number)
                                    })
                                })
                    };
                    if !tools.iter().any(matches) {
                        continue;
                    }
                    if !tools.iter().all(matches) {
                        skipped.push(
                            json!({"id":op.id,"reason":"This operation also uses other cutters."}),
                        );
                        continue;
                    }
                }
                _ => {}
            }
            match request.field.params(op, request.value) {
                Ok(params) => {
                    for (key, value) in &params {
                        if let Some(error) = param_error(key, value, &self.settings) {
                            return Err(format!("{}: {error} No operations were edited.", op.name));
                        }
                    }
                    edits.push((op.id.clone(), json!({"params":params})));
                }
                Err(reason) => skipped.push(json!({"id":op.id,"reason":reason})),
            }
        }
        if edits.is_empty() {
            return Err(skipped
                .first()
                .and_then(|item| item["reason"].as_str())
                .unwrap_or("Select at least one operation for the bulk cutting edit.")
                .into());
        }
        for (id, patch) in &edits {
            self.edit_op(None, id, patch)?;
        }
        Ok(json!({"bulkEdit":{
            "applied":edits.iter().map(|(id, _)| id).collect::<Vec<_>>(),
            "skipped":skipped
        }}))
    }
}

impl Field {
    fn params(self, op: &Operation, value: f64) -> Result<Map<String, Value>, &'static str> {
        let editable = |key| native_param(op.kind.as_str(), key).is_some();
        let single = |key: &'static str, value| {
            editable(key)
                .then(|| Map::from_iter([(key.into(), json!(value))]))
                .ok_or("This operation calculates that value from its cutting cycle.")
        };
        match self {
            Self::Rpm => single("rpm", value),
            Self::Feed => single("feed", value),
            Self::SurfaceSpeed => {
                let rpm = effective(op, "rpm")?;
                let speed = readout(op, "surfaceSpeed")?;
                single("rpm", (rpm * value / speed).round())
            }
            Self::ChipLoad => {
                if matches!(op.kind.as_str(), "tap" | "spot")
                    || op.kind == OpKind::Holes
                        && !op
                            .calculated
                            .as_ref()
                            .is_some_and(|calculation| calculation["operation_kind"] == "bore")
                {
                    return Err("This operation uses feed per revolution or thread pitch.");
                }
                let feed = effective(op, "feed")?;
                let chip_load = readout(op, "chipLoad")?;
                single("feed", feed * value / chip_load)
            }
            Self::ScaleSpeeds => {
                let factor = value / 100.;
                let mut params = Map::new();
                for key in ["rpm", "feed", "plunge"] {
                    if !editable(key) {
                        continue;
                    }
                    if key == "plunge" && !has_effective_value(op, key) {
                        continue;
                    }
                    let scaled = effective(op, key)? * factor;
                    let value = if key == "rpm" { scaled.round() } else { scaled };
                    params.insert(key.into(), json!(value));
                }
                if params.is_empty() {
                    return Err("This operation has no editable cutting speeds.");
                }
                Ok(params)
            }
        }
    }
}

fn tool_ids(op: &Operation) -> BTreeSet<&str> {
    let mut tools = op
        .regions
        .iter()
        .filter_map(|region| region.tool.as_deref())
        .collect::<BTreeSet<_>>();
    if let Some(id) = op
        .calculated
        .as_ref()
        .and_then(|calculation| calculation["tool"].as_str())
    {
        tools.insert(id);
    }
    tools
}

fn positive(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite() && *value > 0.)
}

fn readout(op: &Operation, key: &str) -> Result<f64, &'static str> {
    positive(op.readouts[key].as_f64())
        .ok_or("A common calculated cutting readout is required for this edit.")
}

fn effective(op: &Operation, key: &str) -> Result<f64, &'static str> {
    if op.params[key]["valid"] == false {
        return Err("Resolve the invalid cutting value before scaling or converting it.");
    }
    let mut regions = region_values(op, key);
    if let Some(first) = regions.next() {
        if regions.any(|value| (value - first).abs() > 1e-9) {
            return Err("The regions have different cutting values.");
        }
        return Ok(first);
    }
    let native = native_param(op.kind.as_str(), key).unwrap_or(key);
    positive(op.params[key]["value"].as_f64())
        .or_else(|| positive(op.calculated.as_ref()?.get(native)?.as_f64()))
        .ok_or("This operation has no applicable planned cutting value.")
}

fn has_effective_value(op: &Operation, key: &str) -> bool {
    op.params[key]["value"].is_number() || region_values(op, key).next().is_some()
}

fn region_values<'a>(op: &'a Operation, key: &'a str) -> impl Iterator<Item = f64> + 'a {
    op.regions.iter().filter_map(move |region| {
        positive(match key {
            "rpm" => region.spindle_rpm,
            "feed" => region.feed_mm_min,
            "plunge" => region.plunge_mm_min,
            _ => None,
        })
    })
}
