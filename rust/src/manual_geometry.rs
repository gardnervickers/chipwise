//! Bounded editable feature repair into current setup-local operation inputs.
//!
//! This module consumes explicit intent, not inferred CAD geometry. A missed hole
//! needs its center, diameter, Z interval and bottom semantics in millimeters in
//! the selected setup. Selecting another source face without those inputs needs
//! geometry regeneration and is refused. The original operation is never mutated.
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

const HOLE_FIELDS: [&str; 6] = [
    "diameter",
    "center",
    "top_z",
    "bottom_z",
    "bottom",
    "exit_clear_mm",
];
const COSMETIC_FIELDS: [&str; 3] = ["name", "label", "notes"];

fn explicit(op: &Value, field: &str) -> bool {
    ["user", "tool"].contains(&op["fieldOrigins"][field].as_str().unwrap_or(""))
}

fn numeric_exit(value: &Value) -> Result<(), String> {
    if number(value, "exit_clear_mm")? < 0. {
        return Err("manual through-hole exit clearance must be nonnegative".into());
    }
    Ok(())
}

fn check_operation_exit_override(op: &Value) -> Result<(), String> {
    if op["kind"] == "holes"
        && op["bottom"] == "through"
        && ["centers", "diameter", "top_z", "bottom_z", "bottom"]
            .iter()
            .any(|field| explicit(op, field))
    {
        if !explicit(op, "exit_clear_mm") {
            return Err("changed through-hole geometry requires an explicit user/tool exit_clear_mm bound; old detected clearance is invalid".into());
        }
        numeric_exit(&op["exit_clear_mm"])?;
    }
    Ok(())
}

fn number(value: &Value, name: &str) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|number| number.is_finite() && number.abs() <= 1e6)
        .ok_or_else(|| format!("manual hole {name} must be a finite bounded millimeter value"))
}

fn point(value: &Value) -> Result<[f64; 2], String> {
    let coordinates = value
        .as_array()
        .filter(|coordinates| coordinates.len() == 2)
        .ok_or("manual hole center must have exactly two setup-local coordinates")?;
    Ok([
        number(&coordinates[0], "center.x")?,
        number(&coordinates[1], "center.y")?,
    ])
}

fn validate_field(field: &str, value: &Value) -> Result<(), String> {
    match field {
        "center" => {
            point(value)?;
        }
        "diameter" => {
            if number(value, "diameter")? <= 0. {
                return Err("manual hole diameter must be positive".into());
            }
        }
        "top_z" | "bottom_z" => {
            number(value, field)?;
        }
        "bottom" => {
            if !["through", "flat", "drill_point", "unknown"]
                .contains(&value.as_str().unwrap_or(""))
            {
                return Err(
                    "manual hole bottom must be through, flat, drill_point, or unknown".into(),
                );
            }
        }
        "exit_clear_mm" => {
            if !value.is_null() && number(value, "exit_clear_mm")? < 0. {
                return Err("manual hole exit clearance must be nonnegative or null".into());
            }
        }
        _ => {
            return Err(format!(
                "feature correction {field} is not consumed by this strategy; regenerate geometry"
            ));
        }
    }
    Ok(())
}

fn same_value(a: &Value, b: &Value) -> bool {
    a.as_f64()
        .zip(b.as_f64())
        .map_or_else(|| a == b, |(a, b)| a == b)
}

fn manual_hole(feature: &Value, setup_id: &str) -> Result<Map<String, Value>, String> {
    let definition = &feature["geometry"]["definition"];
    if definition["kind"] != "hole"
        || definition["units"] != "mm"
        || definition["space"] != "setup"
        || definition
            .get("setupId")
            .is_some_and(|id| id.as_str() != Some(setup_id))
    {
        return Err("manual feature selection requires fresh geometry generation, or an explicit setup-local millimeter hole definition".into());
    }
    let object = definition
        .as_object()
        .ok_or("manual hole definition must be an object")?;
    if object.keys().any(|key| {
        !["kind", "units", "space", "setupId"].contains(&key.as_str())
            && !HOLE_FIELDS.contains(&key.as_str())
    }) {
        return Err("manual hole definition contains an unsupported geometry field".into());
    }
    let mut corrected = Map::new();
    for field in ["diameter", "center", "top_z", "bottom_z", "bottom"] {
        let value = definition
            .get(field)
            .ok_or_else(|| format!("manual hole definition requires {field}"))?;
        validate_field(field, value)?;
        corrected.insert(field.into(), value.clone());
    }
    if number(&corrected["top_z"], "top_z")? <= number(&corrected["bottom_z"], "bottom_z")? {
        return Err("manual hole top_z must be above bottom_z".into());
    }
    // A null detector exit can mean verified external space. It cannot stand in
    // for unknown clearance after a manual geometry replacement.
    let exit = definition
        .get("exit_clear_mm")
        .cloned()
        .unwrap_or(Value::Null);
    if corrected["bottom"] == "through" {
        numeric_exit(&exit).map_err(|_| {
            "manual through hole requires an explicit numeric exit_clear_mm bound".to_string()
        })?;
    }
    validate_field("exit_clear_mm", &exit)?;
    corrected.insert("exit_clear_mm".into(), exit);
    Ok(corrected)
}

/// Feature-scoped values are defaults for their operation. Explicit operation
/// values take precedence. Mixed geometry in a group must be split instead of
/// assigning a correction to an unproven positional match.
pub fn resolve_feature_inputs(op: &Value, setup_id: &str) -> Result<Value, String> {
    check_operation_exit_override(op)?;
    let mut resolved = op.clone();
    let Some(definitions) = op.get("featureDefinitions") else {
        return Ok(resolved);
    };
    let definitions = definitions
        .as_array()
        .ok_or("featureDefinitions must be an array")?;
    if definitions.is_empty() {
        return Ok(resolved);
    }
    let mut ids = BTreeSet::new();
    let mut corrections: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for feature in definitions {
        let id = feature["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("feature definition requires a durable id")?;
        if !ids.insert(id) {
            return Err(format!("duplicate feature definition {id}"));
        }
        if feature["geometry"]["resolution"]["status"] != "resolved" {
            return Err(format!("feature {id} geometry is missing or ambiguous"));
        }
        let mut corrected = if feature["geometry"]["selection"] == "manual" {
            manual_hole(feature, setup_id)?
        } else {
            Map::new()
        };
        if let Some(origins) = feature.get("fieldOrigins") {
            for (field, origin) in origins
                .as_object()
                .ok_or("feature fieldOrigins must be an object")?
            {
                let origin = origin
                    .as_str()
                    .filter(|origin| ["auto", "tool", "user"].contains(origin))
                    .ok_or("invalid feature field origin")?;
                if origin != "auto" && !COSMETIC_FIELDS.contains(&field.as_str()) {
                    // Classification is consumable only when it agrees with the
                    // selected hole strategy. It cannot substitute for geometry.
                    if field == "kind"
                        && ["hole", "holes"].contains(&feature[field].as_str().unwrap_or(""))
                    {
                        if op["kind"] != "holes" {
                            return Err(
                                "corrected hole classification requires a hole operation".into()
                            );
                        }
                        continue;
                    }
                    let value = feature
                        .get(field)
                        .ok_or_else(|| format!("feature origin has no value for {field}"))?;
                    validate_field(field, value)?;
                    corrected.insert(field.clone(), value.clone());
                }
            }
        }
        if !corrected.is_empty() && op["kind"] != "holes" {
            return Err("feature corrections require a hole operation; other strategies need fresh geometry generation".into());
        }
        let changes_exit = ["center", "diameter", "top_z", "bottom_z", "bottom"]
            .iter()
            .any(|field| corrected.contains_key(*field));
        let bottom = corrected.get("bottom").unwrap_or(&op["bottom"]);
        if changes_exit && bottom == "through" && !explicit(op, "exit_clear_mm") {
            let exit = corrected.get("exit_clear_mm").ok_or("corrected through-hole geometry requires fresh explicit exit_clear_mm evidence; old detected clearance is invalid")?;
            numeric_exit(exit)?;
        }
        for (field, value) in corrected {
            corrections.entry(field).or_default().push(value);
        }
    }
    if corrections.is_empty() {
        return Ok(resolved);
    }
    for (field, values) in corrections {
        if explicit(op, &field) || (field == "center" && explicit(op, "centers")) {
            continue;
        }
        if field == "center" {
            if definitions.len() != values.len() {
                return Err("a corrected center in a grouped hole operation requires splitting the group or defining every center".into());
            }
            let mut centers = vec![];
            for value in values {
                let center = point(&value)?;
                if centers.contains(&center) {
                    return Err("manual hole group contains duplicate centers".into());
                }
                centers.push(center);
            }
            resolved["centers"] = json!(centers);
            continue;
        }
        let desired = &values[0];
        if values.iter().any(|value| !same_value(value, desired))
            || (definitions.len() > values.len()
                && op.get(&field).is_none_or(|old| !same_value(old, desired)))
        {
            return Err(format!(
                "corrected {field} differs across grouped holes; split the operation"
            ));
        }
        resolved[&field] = desired.clone();
        if field == "top_z" && !explicit(op, "bore_top_z") {
            resolved["bore_top_z"] = desired.clone();
        }
    }
    for field in ["diameter", "top_z", "bottom_z", "bottom"] {
        validate_field(field, &resolved[field])?;
    }
    if resolved["bottom"] == "through" {
        numeric_exit(&resolved["exit_clear_mm"])?;
        resolved["exitClearanceOrigin"] = if explicit(op, "exit_clear_mm") {
            op["fieldOrigins"]["exit_clear_mm"].clone()
        } else {
            json!("user_declared_feature")
        };
    }
    if number(&resolved["top_z"], "top_z")? <= number(&resolved["bottom_z"], "bottom_z")? {
        return Err("resolved hole top_z must be above bottom_z".into());
    }
    let centers = resolved["centers"]
        .as_array()
        .filter(|centers| !centers.is_empty())
        .ok_or("resolved hole needs explicit centers")?;
    for center in centers {
        point(center)?;
    }
    Ok(resolved)
}
