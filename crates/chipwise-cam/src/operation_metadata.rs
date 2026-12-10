//! Job display metadata for source operations and their native machining regions.
#[cfg(test)]
use crate::spec::naming::tap_designation;
use crate::{Operation, OperationRegion, spec::naming::native_naming};
use serde_json::{Value, json};

#[cfg(test)]
#[path = "../tests/support/operation_metadata_capture.rs"]
mod operation_metadata_capture;

pub(crate) fn name(kind: &str, geometry: &Value) -> String {
    native_naming(kind).name(kind, geometry)
}

pub(crate) fn name_operation(operation: &mut Operation, geometry: &Value) {
    if !operation.name.trim().is_empty()
        && (operation.targets.is_some() || operation.geometry.is_some())
    {
        return;
    }
    let kind = operation.kind.as_str();
    operation.name = native_naming(kind).operation_name(kind, geometry, &operation.overrides);
}

pub(crate) fn effective_cut(built: &Value) -> Value {
    // The built engine payload uses its own cycle kind for synchronous tapping.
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
