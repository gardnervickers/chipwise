//! Roughing strategy metadata and compatibility for native operation editors.
//! Job preferences are resolved before cutting data in operation_settings.
use serde_json::{Value, json};

pub const AUTOMATIC: &str = "automatic";
pub const RASTER: &str = "raster";
pub const OFFSET: &str = "offset";
pub const ADAPTIVE: &str = "adaptive";
// Mesh roughing clears a rectangular blank from its stock edge. Following
// offsets preserves exterior coverage while carrying row changes around the
// contour. The separate Adaptive choice follows the evolving stock front.
pub const AUTOMATIC_EFFECTIVE: &str = OFFSET;
pub const ENGAGEMENT_FRONT: &str = "engagement_front";

/// The editor's radial width selects the corresponding field in each native
/// clearing geometry, including Adaptive's upper engagement width.
pub(crate) fn stepover_pointer(operation: &Value) -> &'static str {
    if operation.get("radial_stepover_mm").is_some() {
        "/radial_stepover_mm"
    } else if operation["clearing"]["kind"] == "adaptive" {
        "/clearing/max_radial_engagement_mm"
    } else if operation["clearing"].get("stepover_mm").is_some() {
        "/clearing/stepover_mm"
    } else {
        "/stepover_mm"
    }
}

pub(crate) fn stepover(operation: &Value) -> Option<f64> {
    operation
        .pointer(stepover_pointer(operation))
        .and_then(Value::as_f64)
}

pub(crate) fn configure(operation: &mut Value, requested: &str, width: f64, climb: bool) {
    let effective = if requested == AUTOMATIC {
        AUTOMATIC_EFFECTIVE
    } else {
        requested
    };
    operation["clearing"] = match effective {
        ADAPTIVE => {
            // The front reads committed stock while planning every stroke.
            // Empty-cut suppression and outside-in peeling belong to other planners.
            if let Some(fields) = operation.as_object_mut() {
                fields.remove("omit_empty_cuts");
                fields.remove("peel_open_stock");
            }
            json!({"kind":ADAPTIVE, "path_strategy":ENGAGEMENT_FRONT,
                "max_radial_engagement_mm":width, "cutting_sense":if climb {"climb"} else {"conventional"}})
        }
        OFFSET => json!({"kind":OFFSET, "stepover_mm":width}),
        _ => json!({"kind":RASTER, "stepover_mm":width, "routing":"economical"}),
    };
}

pub fn capabilities() -> Value {
    json!({"version":1,"operations":{"roughing":{
        "key":"strategy","default":AUTOMATIC,"automaticEffective":AUTOMATIC_EFFECTIVE,
        "choices":[
            {"value":AUTOMATIC,"label":"Automatic"},
            {"value":RASTER,"label":"Raster"},
            {"value":OFFSET,"label":"Offset clearing"},
            {"value":"adaptive","label":"Adaptive"},
            {"value":"zigzag","label":"Zigzag"}
        ]
    }}})
}

/// Apply the enum before numeric overrides so changing pattern never discards
/// an authored stepover, regardless of JSON object field order.
pub fn apply(operation: &mut Value, wanted: &Value, id: &str) -> Result<(), String> {
    let Some(value) = wanted.get("strategy") else {
        return Ok(());
    };
    if operation["kind"] != "roughing" {
        return Err(format!(
            "{id}: strategy selection is only supported for roughing"
        ));
    }
    let requested = value
        .as_str()
        .filter(|value| [AUTOMATIC, RASTER, OFFSET, "adaptive", "zigzag"].contains(value))
        .ok_or_else(|| {
            format!(
                "{id}: unsupported roughing strategy {value}; choose automatic, raster, offset, adaptive or zigzag"
            )
        })?;
    let stepover = stepover(operation)
        .filter(|step| step.is_finite() && *step > 0.)
        .ok_or_else(|| format!("{id}: roughing strategy has no valid native stepover"))?;
    let climb = operation["clockwise"].as_bool().unwrap_or(true);
    configure(operation, requested, stepover, climb);
    Ok(())
}

pub fn decorate_settings(operation: &Value, library: &Value, settings: &mut Value) {
    if operation["kind"] != "roughing" {
        return;
    }
    let requested = operation["id"]
        .as_str()
        .and_then(|id| {
            library
                .get("overrides")
                .and_then(|overrides| overrides.get(id))
        })
        .and_then(|wanted| wanted.get("strategy"))
        .or_else(|| {
            library["prefs"]
                .get("pocketRoughing")
                .filter(|value| value.is_string())
        })
        .cloned()
        .unwrap_or(json!(AUTOMATIC));
    settings["strategy"] = requested;
    settings["effective_strategy"] = operation["clearing"]["kind"].clone();
    settings["path_strategy"] = operation["clearing"]["path_strategy"].clone();
}

pub fn editor_row(outcome: &Value) -> Value {
    let mut row = json!({"id":outcome["id"],"kind":outcome["kind"]});
    if outcome["kind"] == "roughing" {
        row["strategy"] = json!(AUTOMATIC);
        row["effective_strategy"] = Value::Null;
    }
    row
}
