//! Project native references in diagnostic prose without changing wire IDs.

use std::collections::BTreeMap;

use chipwise_cam::{Job, Planned};
use serde_json::Value;

use super::{Draft, libraries, operation_display_name, rows};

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
        // Each visit of a multi-orientation operation is named for the
        // operation and the angles it cuts at.
        for (visit, parent) in planned.into_iter().flat_map(|plan| &plan.visit_of) {
            let Some(name) = labels.operations.get(parent).cloned() else {
                continue;
            };
            let orientation = job
                .and_then(|job| job.operations.iter().find(|op| &op.id == parent))
                .and_then(|op| rows(&op.readouts["visits"]).find(|row| row["id"] == visit.as_str()))
                .map(|row| &row["orientation"])
                .unwrap_or(&Value::Null);
            let angles: Vec<String> = ["a", "b", "c"]
                .into_iter()
                .filter_map(|axis| {
                    let angle = orientation[axis].as_f64()?;
                    Some(format!("{}{angle:.0}", axis.to_uppercase()))
                })
                .collect();
            let label = if angles.is_empty() {
                name
            } else {
                format!("{name} at {}", angles.join(" "))
            };
            labels.operations.insert(visit.clone(), label);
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

pub(crate) fn tool_entry<'a>(job: &'a Job, id: &str) -> Option<&'a Value> {
    job.tool_library
        .tools
        .iter()
        .find(|tool| tool["id"] == id)
        .or_else(|| rows(&libraries()["tools"]).find(|tool| tool["id"] == id))
}

pub(crate) fn tool_description(tool: &Value) -> String {
    let id = tool["id"].as_str().unwrap_or_default();
    if let Some(description) = tool["description"]
        .as_str()
        .filter(|description| !description.trim().is_empty() && *description != id)
    {
        return description.into();
    }
    let name = tool["name"]
        .as_str()
        .filter(|name| !name.trim().is_empty() && *name != id);
    let diameter = tool["diameter"].as_f64();
    let flutes = tool["flutes"].as_u64();
    if let (Some(name), Some(diameter), Some(flutes)) = (name, diameter, flutes)
        && let Some(kind) = name.strip_prefix(&format!("{diameter} mm "))
        && kind.contains("end mill")
        && !kind.contains("flute")
    {
        return format!("{diameter} mm {flutes}-flute {kind}");
    }
    if let Some(name) = name {
        return name.into();
    }
    let kind = match tool["type"].as_str() {
        Some("end_mill") => "flat end mill",
        Some("face_mill") => "face mill",
        Some("ball_mill") => "ball end mill",
        Some("bull_mill") => "corner-radius end mill",
        Some("barrel_mill") => "barrel end mill",
        Some("chamfer_mill") => "chamfer mill",
        Some("thread_mill") => "thread mill",
        Some("spot_drill") => "spot drill",
        Some("drill") => "drill",
        Some("tap") => "tap",
        _ => "cutter",
    };
    match (diameter, flutes) {
        (Some(diameter), Some(flutes)) => format!("{diameter} mm {flutes}-flute {kind}"),
        (Some(diameter), None) => format!("{diameter} mm {kind}"),
        (None, _) => kind.into(),
    }
}
