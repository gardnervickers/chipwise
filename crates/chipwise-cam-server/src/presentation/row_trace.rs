//! A base operation row and the notes it contributes, before the current
//! revision's motion, planning and verification overlays are applied.

use std::{cell::RefCell, collections::BTreeMap};

use chipwise_cam::{
    JobPreferences, Operation,
    traces::{TraceStore, input_key},
};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{
    DiagnosticLabels, Draft, chuck_clear, operation_display_name, render_row, tool_entry,
    vise_raise,
};
use crate::draft::OpEdit;

/// Shared by every row in one snapshot. Diagnostic labels include sibling
/// operation names as well as tool descriptions.
#[derive(Serialize)]
pub(super) struct RowContext<'a> {
    pub settings: &'a Value,
    pub preferences: Option<&'a JobPreferences>,
    pub profile: &'a Value,
    pub labels: &'a DiagnosticLabels,
}

impl RowContext<'_> {
    pub(super) fn key(&self) -> [u8; 32] {
        digest(self)
    }
}

#[derive(Serialize)]
pub(super) struct RowInputs<'a> {
    pub op: &'a Operation,
    pub edit: Option<&'a OpEdit>,
    pub geometry: &'a Value,
    pub outcome: &'a Value,
    pub stock: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_chamfer_gap: Option<crate::geometry::Vec3>,
    pub stickout_cap: Option<f64>,
    pub working: bool,
    pub deleted: bool,
    pub name: String,
    pub fixture_action: Option<Value>,
    tools: BTreeMap<&'a str, &'a Value>,
}

impl<'a> RowInputs<'a> {
    pub(super) fn new(
        draft: &'a Draft,
        op: &'a Operation,
        setup: &'a Value,
        geometry: &'a Value,
        outcome: &'a Value,
        working: bool,
    ) -> Self {
        let edit = draft.ops.get(&op.id);
        let primary = edit
            .and_then(|edit| edit.tool_id.as_deref())
            .or_else(|| op.overrides.get("tool").and_then(Value::as_str))
            .or_else(|| op.calculated.as_ref()?.get("tool")?.as_str());
        let tools = primary
            .into_iter()
            .chain(op.tool_ids.iter().map(String::as_str))
            .chain(
                op.regions
                    .iter()
                    .filter_map(|region| region.tool.as_deref()),
            )
            .filter_map(|id| Some((id, tool_entry(&draft.engine, id)?)))
            .collect();
        let diagnostic = &outcome["diagnostic"];
        let fixture_action =
            chuck_clear(draft, op, setup, diagnostic).or_else(|| vise_raise(draft, op, diagnostic));
        // A part-space witness may remain unchanged through a work-zero edit.
        // Include its displayed position in the key for the located warning.
        let first_chamfer_gap = outcome["chamfer_notes"].as_array().and_then(|notes| {
            let xyz = serde_json::from_value(notes.first()?["location"].clone()).ok()?;
            Some(crate::geometry::Frame::from_setup(setup).ok()?.work(xyz))
        });
        Self {
            op,
            edit,
            geometry,
            outcome,
            stock: &setup["stock"],
            first_chamfer_gap,
            stickout_cap: draft.engine.tools.max_stickout,
            working,
            deleted: draft.is_deleted(&op.id),
            name: operation_display_name(Some(draft), op, geometry),
            fixture_action,
            tools,
        }
    }

    pub(super) fn tool(&self, id: &str) -> Option<&Value> {
        self.tools.get(id).copied()
    }
}

type Row = (Value, Vec<Value>);

/// Owned by the job, which already serializes snapshot reads with its mutex.
pub(crate) struct RowStore(RefCell<TraceStore<[u8; 32], (), Row>>);

impl Default for RowStore {
    fn default() -> Self {
        Self(RefCell::new(TraceStore::new(256, 4 * 1024 * 1024)))
    }
}

fn digest(value: &impl Serialize) -> [u8; 32] {
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, value).expect("presentation input is serializable");
    hash.finalize().into()
}

impl RowStore {
    pub(super) fn is_enabled(&self) -> bool {
        self.0.borrow().is_enabled()
    }

    pub(super) fn row(
        &self,
        input: &RowInputs<'_>,
        context: &RowContext<'_>,
        context_key: &[u8; 32],
    ) -> Row {
        let Some(key) = input_key(&(context_key, input)) else {
            return render_row(input, context);
        };
        let mut store = self.0.borrow_mut();
        if let Some(row) = store.get(&key, |(), _| true) {
            return row.clone();
        }
        let row = render_row(input, context);
        let bytes = serde_json::to_vec(&row).expect("JSON row").len();
        store.insert(key, (), row.clone(), bytes);
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_cam::spec::OpKind;
    use serde_json::json;

    #[test]
    fn row_traces_match_rendering_after_catalog_name_and_working_edits() {
        let store = RowStore::default();
        let mut draft = Draft::new("coupon.step", "");
        let op = Operation {
            id: "cut".into(),
            kind: OpKind::Facing,
            calculated: Some(json!({"tool":"coupon-cutter","spindle_rpm":1000})),
            ..Operation::new(OpKind::Facing)
        };
        draft.engine.tool_library.tools.push(json!({
            "id":"coupon-cutter","description":"Coupon mill","number":1,"diameter":3,"flutes":2
        }));
        let profile = json!({"powerKw": 1});
        let setup = json!({"stock":{"min":[0,0,0],"max":[8,8,8]}});
        let geometry = json!({"floor_z":6.0});
        let outcome = json!({"status":"refused","reason":"cut: coupon-cutter cannot reach"});
        for edit in 0..4 {
            match edit {
                1 => draft.engine.tool_library.tools[0]["description"] = json!("Reground mill"),
                2 => draft.ops.entry("cut".into()).or_default().name = Some("Top face".into()),
                _ => {}
            }
            let labels = DiagnosticLabels::new(Some(&draft), None);
            let preferences = draft.operation_preferences().ok();
            let context = RowContext {
                settings: &draft.settings,
                preferences: preferences.as_ref(),
                profile: &profile,
                labels: &labels,
            };
            let key = context.key();
            let input = RowInputs::new(&draft, &op, &setup, &geometry, &outcome, edit == 3);
            let fresh = render_row(&input, &context);
            for _ in 0..2 {
                assert_eq!(
                    serde_json::to_vec(&store.row(&input, &context, &key)).unwrap(),
                    serde_json::to_vec(&fresh).unwrap()
                );
            }
            assert_eq!(
                fresh.0["toolDescription"],
                if edit == 0 {
                    "Coupon mill"
                } else {
                    "Reground mill"
                }
            );
            if edit >= 2 {
                assert_eq!(fresh.0["name"], "Top face");
            }
            assert_eq!(
                fresh.0["status"],
                if edit == 3 { "planning" } else { "refused" }
            );
            assert_eq!(fresh.1.is_empty(), edit == 3);
        }
    }
}
