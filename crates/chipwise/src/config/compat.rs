//! Bind workbench settings to typed fields present in the linked engine.
//!
//! Phase-one Job denies unknown fields. The compatibility checks probe only
//! the published phase-two fields, and failures in an available projection
//! are errors. Fields absent from the linked engine stay editable in Draft.

use std::sync::OnceLock;

use chipwise_cam::{Job, JobPreferences, Origin};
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
        || field == "rigidTap" && (rigid_override() || job_shape().get("rigidTap").is_some())
}

fn rigid_override() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        serde_json::from_value::<Job>(json!({"machine_overrides":{"rigidTap":true}})).is_ok()
    })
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
    for key in ["x", "y", "custom", "offset"] {
        if let Some(value) = raw.get(key) {
            native[key] = value.clone();
        }
    }
    // A picked face or edge, written as the workbench names it (`face-3`).
    if let Some(pick) = raw.get("pick").filter(|value| !value.is_null()) {
        let pick = pick
            .as_str()
            .ok_or("origin pick must name a face or edge")?;
        native["pick"] = serde_json::to_value(chipwise_cam::tool_axis::parse_pick(pick)?)
            .map_err(|error| error.to_string())?;
    }
    serde_json::from_value(native).map_err(|error| format!("origin: {error}"))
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
        if let Some(value) = settings_group(engine, &settings[ui]) {
            native[engine] = value;
        }
    }
    if rigid_override() {
        let overrides = native
            .get_mut("machine_overrides")
            .and_then(Value::as_object_mut);
        if let Some(overrides) = overrides {
            overrides.remove("rigidTap");
        }
        if let Some(value) = settings["machine"]["rigidTap"].as_bool() {
            native["machine_overrides"]["rigidTap"] = json!(value);
        }
    }
    if job_shape().get("rigidTap").is_some() {
        native["rigidTap"] = json!(!rigid_override() && settings["machine"]["rigidTap"] == true);
    }
    serde_json::from_value(native).map_err(|error| format!("native job settings: {error}"))
}

pub(super) fn operation_preferences(settings: &Value) -> Result<JobPreferences, serde_json::Error> {
    settings_group("prefs", &settings["prefs"])
        .map(serde_json::from_value)
        .unwrap_or_else(|| Ok(JobPreferences::default()))
}

fn settings_group(engine: &str, settings: &Value) -> Option<Value> {
    let mut native = job_shape().get(engine)?.clone();
    for (key, value) in settings.as_object().into_iter().flatten() {
        if !value.is_null() && job_field(engine, key) {
            native[key] = value.clone();
        }
    }
    Some(native)
}
