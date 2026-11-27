//! Roughing strategy metadata and compatibility for native operation editors.
//! Job preferences are resolved before cutting data in operation_settings.
use serde_json::{Value, json};

pub const AUTOMATIC: &str = "automatic";
pub const RASTER: &str = "raster";
pub const OFFSET: &str = "offset";

pub fn capabilities() -> Value {
    json!({"version":1,"operations":{"roughing":{
        "key":"strategy","default":AUTOMATIC,"automaticEffective":RASTER,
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
        .filter(|value| [AUTOMATIC, RASTER, OFFSET].contains(value))
        .ok_or_else(|| {
            format!(
                "{id}: unsupported roughing strategy {value}; choose automatic, raster or offset"
            )
        })?;
    if requested == AUTOMATIC {
        return Ok(());
    }
    let stepover = operation["clearing"]["stepover_mm"]
        .as_f64()
        .filter(|step| step.is_finite() && *step > 0.)
        .ok_or_else(|| format!("{id}: roughing strategy has no valid native stepover"))?;
    operation["clearing"] = match requested {
        RASTER => json!({"kind":RASTER,"stepover_mm":stepover,"routing":"economical"}),
        // Camlib's Offset variant owns its coverage-margin default and validates
        // actual guide construction against the same target, tool and stock.
        OFFSET => json!({"kind":OFFSET,"stepover_mm":stepover}),
        _ => unreachable!(),
    };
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
        .cloned()
        .unwrap_or(json!(AUTOMATIC));
    settings["strategy"] = requested;
    settings["effective_strategy"] = operation["clearing"]["kind"].clone();
}

pub fn editor_row(outcome: &Value) -> Value {
    let mut row = json!({"id":outcome["id"],"kind":outcome["kind"]});
    if outcome["kind"] == "roughing" {
        row["strategy"] = json!(AUTOMATIC);
        row["effective_strategy"] = Value::Null;
    }
    row
}
