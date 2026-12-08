//! The operations a setup's recognized targets offer. Nothing is added to a
//! job from them: an operation authored with `geometry: {"template": id}`
//! cuts the candidate with that id.

use serde_json::{Map, Value, json};

use crate::{Operation, operation_id, operation_metadata};

/// Target fields a candidate shows; the rest, such as meshes, stay with
/// the plan.
const FIELDS: [&str; 12] = [
    "target_faces",
    "faces",
    "features",
    "target_key",
    "floor_z",
    "top_z",
    "flat_levels",
    "wall_bands",
    "centers",
    "diameter",
    "edge_ids",
    "target_filter",
];

/// One candidate for each template of `setup`, in the templates' order.
pub(crate) fn candidates(setup: &str, templates: &[Value]) -> Value {
    templates
        .iter()
        .enumerate()
        .filter_map(|(order, template)| {
            let kind = template["kind"].as_str()?;
            let id = operation_id(setup, kind, template);
            let mut operation = Operation {
                id: id.clone(),
                setup: setup.into(),
                kind: kind.into(),
                ..Operation::default()
            };
            operation_metadata::name_operation(&mut operation, template);
            let mut candidate = Map::new();
            candidate.insert("id".into(), json!(id));
            candidate.insert("kind".into(), json!(kind));
            candidate.insert("name".into(), json!(operation.name));
            candidate.insert("order".into(), json!(order));
            for field in FIELDS {
                if let Some(value) = template.get(field).filter(|value| !value.is_null()) {
                    candidate.insert(field.into(), value.clone());
                }
            }
            Some(Value::Object(candidate))
        })
        .collect()
}
