//! Project native references in diagnostic prose without changing wire IDs.

use std::collections::BTreeMap;

use chipwise_cam::Planned;
use serde_json::Value;

use super::{Draft, libraries, operation_display_name, rows, tool_description};

pub(crate) fn motion_message(message: &str) -> Option<&'static str> {
    if message.contains("Move duration is outside the representable range") {
        Some("Could not calculate a valid time for a move")
    } else if message.contains("A cutting guide needs a valid tangent") {
        Some("The cut has no usable approach direction")
    } else {
        None
    }
}

#[derive(serde::Serialize)]
pub(crate) struct DiagnosticLabels {
    operations: BTreeMap<String, String>,
    tools: BTreeMap<String, String>,
}

impl DiagnosticLabels {
    pub(crate) fn new(draft: Option<&Draft>, planned: Option<&Planned>) -> Self {
        let job = planned
            .map(|plan| &plan.job)
            .or_else(|| draft.map(|draft| &draft.engine));
        let mut labels = Self {
            operations: BTreeMap::new(),
            tools: rows(&libraries()["tools"])
                .filter_map(|tool| {
                    Some((
                        tool["id"].as_str()?.to_owned(),
                        tool["description"].as_str()?.to_owned(),
                    ))
                })
                .collect(),
        };
        if let Some(job) = job {
            for tool in &job.tool_library.tools {
                if let Some(id) = tool["id"].as_str() {
                    labels.tools.insert(id.into(), tool_description(tool));
                }
            }
            for op in &job.operations {
                let geometry = planned
                    .and_then(|plan| {
                        rows(&plan.plan["setups"])
                            .find(|setup| setup["id"] == op.setup)
                            .and_then(|setup| {
                                rows(&setup["operations"]).find(|geometry| geometry["id"] == op.id)
                            })
                    })
                    .or(op.geometry.as_ref())
                    .unwrap_or(&Value::Null);
                labels
                    .operations
                    .insert(op.id.clone(), operation_display_name(draft, op, geometry));
                if let Some(tool) = op.overrides.get("tool").and_then(Value::as_str) {
                    labels
                        .tools
                        .entry(tool.into())
                        .or_insert_with(|| "unlisted cutter".into());
                }
            }
        }
        if let Some(draft) = draft {
            for (id, edit) in &draft.ops {
                if let Some(name) = &edit.name {
                    labels.operations.insert(id.clone(), name.clone());
                }
                if let Some(tool) = &edit.tool_id {
                    labels
                        .tools
                        .entry(tool.clone())
                        .or_insert_with(|| "unlisted cutter".into());
                }
            }
        }
        labels
    }

    pub(crate) fn from_snapshot(snapshot: &Value, planned: &Planned) -> Self {
        let mut labels = Self::new(None, Some(planned));
        for op in rows(&snapshot["setups"]).flat_map(|setup| rows(&setup["ops"])) {
            if let (Some(id), Some(name)) = (op["id"].as_str(), op["name"].as_str()) {
                labels.operations.insert(id.into(), name.into());
            }
            if let (Some(id), Some(description)) =
                (op["toolId"].as_str(), op["toolDescription"].as_str())
            {
                labels.tools.insert(id.into(), description.into());
            }
        }
        labels
    }

    pub(crate) fn operation(&self, id: &str) -> Option<&str> {
        self.operations.get(id).map(String::as_str)
    }

    pub(crate) fn text(&self, mut message: &str) -> String {
        // Some engine layers wrap a refusal that already has the operation
        // prefix. Present that operation once.
        while let Some((id, rest)) = message.split_once(": ")
            && self.operation(id).is_some()
            && rest.split_once(": ").is_some_and(|(next, _)| next == id)
        {
            message = rest;
        }
        // The native identifier alphabet includes embedded dots and colons.
        // Match a complete identifier, keeping sentence punctuation and never
        // scanning replacement text (an authored display name can contain IDs).
        let delimiter = |c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '.' | ':');
        let mut output = String::with_capacity(message.len());
        for piece in message.split_inclusive(delimiter) {
            let token = piece.trim_end_matches(delimiter);
            let bare = token.trim_end_matches(['.', ':']);
            let describe = |id| {
                self.operation(id)
                    .or_else(|| self.tools.get(id).map(String::as_str))
            };
            if let Some(label) = describe(token) {
                output.push_str(label);
                output.push_str(&piece[token.len()..]);
            } else if let Some(label) = describe(bare) {
                output.push_str(label);
                output.push_str(&piece[bare.len()..]);
            } else {
                output.push_str(piece);
            }
        }
        output
    }

    pub(crate) fn edit_text(&self, message: &str) -> String {
        let text = self.text(message);
        text.replace(
            "one or more selected face, edge, or feature IDs have no reachable geometry for this operation",
            "The toolpath cannot reach part of the selection from this setup.",
        )
    }

    pub(crate) fn for_operation(&self, id: &str, message: &str) -> String {
        let text = self.text(message);
        let Some(name) = self.operation(id) else {
            return text;
        };
        if let Some(reason) = text.strip_prefix("operation ")
            && reason.starts_with(name)
        {
            return reason.to_owned();
        }
        if !text.starts_with(name) {
            return format!("{name}: {text}");
        }
        text
    }
}

#[cfg(test)]
#[test]
fn geometry_edit_error_describes_the_selection_without_native_ids() {
    let labels = DiagnosticLabels::new(None, None);
    assert_eq!(
        labels.edit_text(
            "Geometry selection was not applied. one or more selected face, edge, or feature IDs have no reachable geometry for this operation"
        ),
        "Geometry selection was not applied. The toolpath cannot reach part of the selection from this setup."
    );
}
