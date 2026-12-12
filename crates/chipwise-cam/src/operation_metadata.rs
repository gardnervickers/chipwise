//! Job display metadata for source operations and their native machining regions.
#[cfg(test)]
use crate::spec::naming::tap_designation;
use crate::{Operation, OperationRegion, spec::naming::native_naming};
use chipwise_feeds::{Cause, CauseCode};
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

/// The causes of an operation's calculation and of its regions'.
fn causes(values: &Value) -> Vec<Cause> {
    serde_json::from_value(values["causes"].clone()).unwrap_or_default()
}

/// An operation's chips too thin to cut, once each.
pub(crate) fn thin_chips(operation: &Operation) -> Vec<Cause> {
    let mut found: Vec<Cause> = Vec::new();
    let all = operation.calculated.iter().flat_map(causes).chain(
        operation
            .regions
            .iter()
            .flat_map(|region| region.calculation_causes.iter().cloned()),
    );
    for cause in all.filter(|cause| cause.code == CauseCode::ThinChip) {
        if !found.iter().any(|old| old.same_measurement(&cause)) {
            found.push(cause);
        }
    }
    found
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
        calculation_causes: causes(values),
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
mod tests {
    use super::*;
    use crate::spec::OpKind;

    /// Whether a cutter rubs is read from the calculation's causes, never
    /// from its sentences: a reworded cause still counts, and a sentence that
    /// reads like one, or advice that passes may rub, does not.
    #[test]
    fn thin_chips_come_from_causes_not_sentences() {
        let cause = |code: &str, observed: f64, text: &str| json!({"code":code, "observed":observed, "limit":0.01, "unit":"mm", "text":text});
        let thin = cause("feeds.thin_chip", 0.004, "Reworded.");
        let values = json!({
            "notes":["Actual maximum chip thickness 0.0020 mm is below the chipload range minimum 0.0100 mm at this stepover; the cutter may rub."],
            "causes":[cause("feeds.thin_chip", 0.004, "Regional wording."), cause("feeds.deflection", 0.06, "Bends.")],
        });
        let geometry = json!({"top_z":-4,"target_filter":"allHoleEdges"});
        let operation = Operation {
            calculated: Some(json!({
                "notes":[crate::cutting::PLASTIC_SPRING_PASS_NOTE],
                "causes":[thin, cause("feeds.thin_chip", 0.006, "Reworded.")],
            })),
            regions: vec![region(
                "r".into(),
                "edge_chamfer",
                &geometry,
                &values,
                "planned",
                None,
            )],
            ..Operation::new(OpKind::Roughing)
        };
        assert_eq!(operation.regions[0].calculation_causes.len(), 2);
        let found: Vec<_> = thin_chips(&operation)
            .iter()
            .map(|cause| (cause.observed, cause.limit))
            .collect();
        assert_eq!(found, [(0.004, 0.01), (0.006, 0.01)]);
    }
}
