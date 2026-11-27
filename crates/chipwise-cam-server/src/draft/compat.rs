//! Bind workbench settings to typed fields present in the linked engine.
//!
//! Phase-one Job denies unknown fields. The compatibility checks probe only
//! the published phase-two fields, and failures in an available projection
//! are errors. Fields absent from the linked engine stay editable in Draft.

use std::sync::OnceLock;

use chipwise_cam::{Fixture, Job, Operation, Origin};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

fn job_shape() -> &'static Value {
    static SHAPE: OnceLock<Value> = OnceLock::new();
    SHAPE.get_or_init(|| serde_json::to_value(Job::default()).expect("native job serialization"))
}

pub(super) fn job_field(group: &str, field: &str) -> bool {
    job_shape()[group].get(field).is_some()
}

pub(super) fn machine_field(field: &str) -> bool {
    job_field("machine_overrides", field)
        || field == "rigidTap" && job_shape().get("rigidTap").is_some()
}

pub(super) fn plastic_finish() -> bool {
    // The operation preferences also describe plasticFinish. Actual preset
    // lowering landed with the job settings work.
    job_field("prefs", "plasticFinish") && machine_field("powerKw")
}

pub(super) fn independent_origin() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED
        .get_or_init(|| serde_json::from_value::<Origin>(json!({"x":"center","y":"min"})).is_ok())
}

pub(super) fn configure_origin(origin: Origin, raw: &Value) -> Result<Origin, String> {
    if !independent_origin() {
        return Ok(origin);
    }
    let mut native = serde_json::to_value(origin).map_err(|error| error.to_string())?;
    for key in ["x", "y", "custom"] {
        if let Some(value) = raw.get(key) {
            native[key] = value.clone();
        }
    }
    serde_json::from_value(native).map_err(|error| format!("origin: {error}"))
}

pub(super) fn scoped_fixtures() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED
        .get_or_init(|| serde_json::from_value::<Job>(json!({"fixtures":{"items":[]}})).is_ok())
}

pub(super) fn vise_complete(vise: &Value) -> bool {
    vise["gripDepth"].is_number() && vise["jawWidth"].is_number()
}

pub(super) fn fixtures<T: DeserializeOwned>(
    authored: &Value,
    model_boxes: Vec<Fixture>,
) -> Result<T, String> {
    let records = super::items(authored)?;
    let vise = &authored["vise"];
    let scoped = records.iter().any(|record| record["appliesTo"].is_array());
    let value = if scoped_fixtures() && (scoped || vise_complete(vise)) {
        let items = records
            .iter()
            .map(|record| {
                let mut item = json!({});
                for field in [
                    "id",
                    "kind",
                    "center",
                    "size",
                    "height",
                    "zMin",
                    "zMax",
                    "appliesTo",
                ] {
                    if let Some(value) = record.get(field).filter(|value| !value.is_null()) {
                        item[field] = value.clone();
                    }
                }
                item
            })
            .collect::<Vec<_>>();
        let vise = vise_complete(vise).then(|| {
            let mut native = json!({
                "gripDepth":vise["gripDepth"],
                "jawWidth":vise["jawWidth"],
                "axis":vise["axis"].as_str().unwrap_or("X"),
            });
            if let Some(thickness) = vise.get("jawThickness") {
                native["jawThickness"] = thickness.clone();
            }
            native
        });
        json!({"vise":vise,"items":items})
    } else {
        json!(model_boxes)
    };
    serde_json::from_value(value).map_err(|error| format!("fixtures: {error}"))
}

pub(super) fn operation_targets() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| serde_json::from_value::<Operation>(json!({"targets":{}})).is_ok())
}

pub(super) fn select_authored_geometry(
    operation: &mut Operation,
    edit: &super::OpEdit,
) -> Result<bool, String> {
    let Some(targets) = &edit.targets else {
        return Ok(false);
    };
    if !operation_targets() || operation.geometry.is_none() {
        return Ok(false);
    }
    let mut native = serde_json::to_value(&*operation).map_err(|error| error.to_string())?;
    native["geometry"] = Value::Null;
    native["targets"] = targets.clone();
    if let Some(faces) = targets["faces"].as_array() {
        let faces = faces
            .iter()
            .map(|face| {
                let id = face.as_str().unwrap_or_default();
                id.strip_prefix("face-")
                    .unwrap_or(id)
                    .parse::<u64>()
                    .map_err(|_| format!("invalid native face ID {id:?}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        native["targets"]["faces"] = json!(faces);
    }
    *operation = serde_json::from_value(native).map_err(|error| format!("targets: {error}"))?;
    Ok(true)
}

pub(super) fn apply_job_settings(job: Job, settings: &Value) -> Result<Job, String> {
    let groups = [
        ("machine", "machine_overrides"),
        ("prefs", "prefs"),
        ("tools", "tools"),
    ];
    if !groups
        .iter()
        .any(|(_, native)| job_shape().get(native).is_some())
        && job_shape().get("rigidTap").is_none()
    {
        return Ok(job);
    }
    let mut native = serde_json::to_value(job).map_err(|error| error.to_string())?;
    for (ui, engine) in groups {
        if let Some(defaults) = job_shape().get(engine) {
            native[engine] = defaults.clone();
        }
        for (key, value) in settings[ui].as_object().into_iter().flatten() {
            if !value.is_null() && job_field(engine, key) {
                native[engine][key] = value.clone();
            }
        }
    }
    if job_shape().get("rigidTap").is_some() {
        native["rigidTap"] = json!(settings["machine"]["rigidTap"].as_bool().unwrap_or(false));
    }
    serde_json::from_value(native).map_err(|error| format!("native job settings: {error}"))
}
