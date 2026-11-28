//! Bind workbench settings to typed fields present in the linked engine.
//!
//! Phase-one Job denies unknown fields. The compatibility checks probe only
//! the published phase-two fields, and failures in an available projection
//! are errors. Fields absent from the linked engine stay editable in Draft.

use std::sync::OnceLock;

use chipwise_cam::{Job, Origin};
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

pub(crate) fn under_part() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| serde_json::from_value::<Job>(json!({"under_part":"air"})).is_ok())
}

fn offset_sources() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        serde_json::from_value::<chipwise_cam::Setup>(json!({"work_offset_source":"override"}))
            .is_ok()
    })
}

pub(super) fn apply_setup_settings(
    job: Job,
    settings: &Value,
    overrides: &std::collections::BTreeMap<String, String>,
) -> Result<Job, String> {
    let under_part = settings.get("underPart");
    if !offset_sources() && !(under_part.is_some() && self::under_part()) {
        return Ok(job);
    }
    let mut native = serde_json::to_value(job).map_err(|error| error.to_string())?;
    if let Some(value) = under_part.filter(|_| self::under_part()) {
        native["under_part"] = value.clone();
    }
    if offset_sources() {
        native["wcs"] = settings["wcs"].clone();
        if let Some(setups) = native["setups"].as_array_mut() {
            for (index, setup) in setups.iter_mut().enumerate() {
                let source = if setup["id"]
                    .as_str()
                    .is_some_and(|id| overrides.contains_key(id))
                {
                    "override"
                } else if index == 0 {
                    "job"
                } else {
                    // Preserve explicitly authored offsets from native jobs.
                    continue;
                };
                setup["work_offset_source"] = json!(source);
            }
        }
    }
    serde_json::from_value(native).map_err(|error| format!("native setup settings: {error}"))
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
