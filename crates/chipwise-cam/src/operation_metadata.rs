//! Job display metadata for source operations and their native machining regions.
use crate::{Operation, OperationRegion, spec::targets};
use serde_json::{Value, json};

pub(crate) fn tap_designation(major: f64, pitch: f64) -> String {
    format!("M{major}x{pitch}")
}

pub(crate) fn name(kind: &str, geometry: &Value) -> String {
    let z = |label: &str, value: &Value| {
        value
            .as_f64()
            .map_or_else(|| label.into(), |z| format!("{label} Z{z}"))
    };
    let count = geometry["centers"].as_array().map_or(0, Vec::len);
    let holes = if count == 1 { "hole" } else { "holes" };
    let hole_group = |label: &str| match (geometry["diameter"].as_f64(), count) {
        (Some(diameter), 1..) => format!("{label} {count} × Ø{diameter} mm"),
        (_, 1..) => format!("{label} {count} {holes}"),
        _ => label.into(),
    };
    match kind {
        "facing" => "Face stock".into(),
        targets::ROUGHING => {
            if geometry["generated_rest"] == true {
                z("Rough floor rest", &geometry["floor_z"])
            } else {
                "Rough stock".into()
            }
        }
        "flat_finish" => z(
            if geometry["floor_rest_tool"].is_string() {
                "Finish floor rest"
            } else if geometry["sharp_pocket"].is_object() {
                "Finish open pocket floor"
            } else if geometry["top_face"] == true {
                "Finish top face"
            } else {
                "Finish floor"
            },
            &geometry["flat_levels"][0]["z"],
        ),
        "wall_finish" => {
            let key = geometry["target_key"].as_str().unwrap_or("");
            let label = if key.starts_with("island-") {
                "Finish island wall"
            } else if key.starts_with("shoulder-") {
                "Finish stepped shoulder"
            } else {
                "Finish pocket wall"
            };
            z(label, &geometry["floor_z"])
        }
        "parallel_finish" if geometry["slope_to_deg"].is_number() => {
            "Parallel finish — shallow surfaces".into()
        }
        "parallel_finish" if geometry["cross_finish"] == true => "Cross finish surface".into(),
        "parallel_finish" if geometry["ball_rest"] == true => "Rest finish shallow contours".into(),
        "parallel_finish" => "Parallel surface finish".into(),
        "waterline_finish" if geometry["slope_from_deg"].is_number() => {
            "Waterline finish — steep walls".into()
        }
        "waterline_finish" => "Waterline surface finish".into(),
        "swarf_finish" => "Swarf flank finish".into(),
        "scallop_finish" => "Scallop surface finish".into(),
        targets::OUTSIDE_PROFILE => {
            if geometry["wall_stock_preparation"] == true {
                "Rough outside wall stock".into()
            } else {
                "Mill outside profile".into()
            }
        }
        "slot" => geometry["width"]
            .as_f64()
            .map_or_else(|| "Mill slot".into(), |w| format!("Mill {w} mm slot")),
        "spot" if count > 0 => format!("Spot drill {count} {holes}"),
        "spot" => "Spot drill holes".into(),
        "holes" => hole_group("Machine"),
        "counterbore" => hole_group("Counterbore"),
        "tap" if count > 0 && geometry["designation"].is_string() => {
            let designation = geometry["designation"].as_str().unwrap();
            format!("Tap {designation} × {count}")
        }
        "tap" if count > 0 => match (geometry["major"].as_f64(), geometry["pitch"].as_f64()) {
            (Some(major), Some(pitch)) => {
                format!("Tap {} × {count}", tap_designation(major, pitch))
            }
            _ => "Tap holes".into(),
        },
        "tap" | "thread" => {
            let label = if kind == "tap" { "Tap" } else { "Thread mill" };
            let designation = geometry["designation"]
                .as_str()
                .or_else(|| geometry["spec"].as_str());
            match (designation, count) {
                (Some(spec), 1..) => format!("{label} {spec} × {count}"),
                _ => format!("{label} holes"),
            }
        }
        "edge_chamfer" if geometry["modeled"] == true => {
            z("Mill modeled chamfers", &geometry["top_z"])
        }
        "edge_chamfer" => z(
            match geometry["target_filter"].as_str() {
                Some("allHoleEdges") => "Deburr hole edges",
                Some("allOuterTopEdges") => "Deburr outside rim",
                _ => "Chamfer and deburr edges",
            },
            &geometry["top_z"],
        ),
        _ => {
            let words = kind.replace('_', " ");
            let mut chars = words.chars();
            chars.next().map_or_else(
                || "Machining operation".into(),
                |first| first.to_uppercase().chain(chars).collect(),
            )
        }
    }
}

pub(crate) fn name_operation(operation: &mut Operation, geometry: &Value) {
    if !operation.name.trim().is_empty()
        && (operation.targets.is_some() || operation.geometry.is_some())
    {
        return;
    }
    if operation.kind == "tap" && operation.overrides.get("tap_mode") == Some(&json!("threadMill"))
    {
        operation.name = name("thread", geometry);
        return;
    }
    let selected = match operation.kind.as_str() {
        "parallel_finish" | "waterline_finish" | "scallop_finish" => {
            match operation
                .overrides
                .get("finish_strategy")
                .and_then(Value::as_str)
            {
                Some("parallel") => Some("Parallel surface finish"),
                Some("waterline") => Some("Waterline surface finish"),
                Some("scallop") => Some("Scallop surface finish"),
                _ => None,
            }
        }
        _ => None,
    };
    operation.name = selected.map_or_else(|| name(&operation.kind, geometry), str::to_owned);
}

pub(crate) fn effective_cut(built: &Value) -> Value {
    let tap_feed = built["pitch_mm"]
        .as_f64()
        .zip(built["spindle_rpm"].as_f64())
        .filter(|_| built["kind"] == "tapping")
        .map(|(pitch, rpm)| pitch * rpm);
    let plunge = built["plunge_mm_min"]
        .as_f64()
        .or_else(|| built["entry_feed_mm_min"].as_f64());
    json!({
        "tool": built["tool"],
        "spindle_rpm": built["spindle_rpm"],
        "feed_mm_min": tap_feed.or_else(|| built["feed_mm_min"].as_f64()),
        "plunge_mm_min": tap_feed.or(plunge),
    })
}

pub(crate) fn rubbing_notes(operation: &Operation) -> impl Iterator<Item = &str> {
    let notes = operation
        .calculated
        .iter()
        .flat_map(|cut| cut["notes"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .chain(
            operation
                .regions
                .iter()
                .flat_map(|region| region.calculation_notes.iter().map(String::as_str)),
        );
    let mut seen = std::collections::BTreeSet::new();
    notes.filter(move |note| {
        (crate::cutting::is_low_chip_note(note)
            || *note == crate::cutting::PLASTIC_SPRING_PASS_NOTE)
            && seen.insert(*note)
    })
}

pub(crate) fn region(
    id: String,
    kind: &str,
    geometry: &Value,
    values: &Value,
    status: &str,
    reason: Option<String>,
) -> OperationRegion {
    let effective = &values["effective"];
    let mut params = values["params"].as_object().cloned().unwrap_or_default();
    if let Some(stickout) =
        crate::settings::parameters(values, &serde_json::Map::new()).get("stickout")
    {
        params
            .entry("stickout_mm")
            .or_insert_with(|| stickout.clone());
    }
    if let Some(rpm) = params.get_mut("spindle_rpm") {
        let hints: Vec<_> = values["explanations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|hint| hint["field"] == "rpm")
            .collect();
        if !hints.is_empty() {
            rpm["explanations"] = json!(hints);
        }
    }
    OperationRegion {
        id,
        name: name(kind, geometry),
        status: status.into(),
        reason,
        tool: effective["tool"].as_str().map(str::to_owned),
        spindle_rpm: effective["spindle_rpm"].as_f64(),
        feed_mm_min: effective["feed_mm_min"].as_f64(),
        plunge_mm_min: effective["plunge_mm_min"].as_f64(),
        calculation_notes: values["notes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        restricted_chamfer_edges: values["restrictedChamferEdges"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        params,
    }
}

/// Preserve the existing operation-level fields only when every region agrees.
pub(crate) fn common_calculation(regions: &[Value]) -> Option<Value> {
    let (first, remaining) = regions.split_first()?;
    let mut common = first.as_object()?.clone();
    common.retain(|key, value| {
        key == "params"
            || remaining
                .iter()
                .all(|region| region.get(key) == Some(value))
    });
    if let Some(params) = common.get_mut("params").and_then(Value::as_object_mut) {
        params.retain(|key, value| {
            remaining
                .iter()
                .all(|region| region["params"].get(key) == Some(value))
        });
    }
    Some(Value::Object(common))
}

#[cfg(test)]
#[path = "../tests/support/operation_metadata_capture.rs"]
mod operation_metadata_capture;
