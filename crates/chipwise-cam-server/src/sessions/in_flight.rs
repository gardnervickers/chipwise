//! A revision owns publication. While holding the per-part planner, its
//! current operation may still be useful to the next revision. Keep only
//! that operation alive and let the normal cache prove any later reuse.
//! The worker's progress callback stops it at the next operation boundary.

use super::{Arc, CancellationToken, Draft, JobState, Weak};
use std::collections::BTreeSet;

pub(super) struct Operation {
    id: String,
    stop: Weak<CancellationToken>,
}

/// Scheduling hint only. A change after this row can still change its path
/// (for example via a shared assembly). Never use this to accept a path.
/// Work in authored setup and row order, including ties and disabled rows.
fn prefix(draft: &Draft, through: &str) -> Option<[u8; 32]> {
    let rows = draft
        .engine
        .setups
        .iter()
        .flat_map(|setup| draft.ordered_operations(&setup.id));
    let mut ids = BTreeSet::new();
    for row in rows {
        if !ids.insert(&row.id) {
            return None;
        }
        if row.id == through {
            let mut prefix = draft.clone();
            prefix.engine.operations.retain(|op| ids.contains(&op.id));
            prefix.ops.retain(|id, _| ids.contains(id));
            // Shop tools are deliberately absent from serialized drafts.
            return chipwise_cam::traces::input_key(&(prefix, &draft.shop_tools));
        }
    }
    None
}

impl JobState {
    pub(super) fn track_operation(&mut self, id: &str) {
        self.in_flight = Some(Operation {
            id: id.to_owned(),
            stop: Arc::downgrade(&self.cancellation),
        });
    }

    /// Detach the current revision. A queued request and the operation
    /// holding the planner can belong to different revisions after an edit.
    fn supersede(&mut self, next: Option<&Draft>) -> Option<Operation> {
        let request = std::mem::take(&mut self.cancellation);
        let active = self
            .in_flight
            .take()
            .and_then(|op| Some((op.stop.upgrade()?, op)));
        let Some((stop, op)) = active else {
            request.cancel();
            return None;
        };
        if !Arc::ptr_eq(&request, &stop) {
            request.cancel();
        }
        if self.working
            && !stop.is_cancelled()
            && let Some(next) = next
            && let Some(key) = prefix(self.editable_draft(), &op.id)
            && prefix(next, &op.id) == Some(key)
        {
            return Some(op);
        }
        stop.cancel();
        None
    }

    pub(super) fn replace_work(&mut self, next: &Draft) {
        self.in_flight = self.supersede(Some(next));
    }

    pub(super) fn stop_work(&mut self) {
        self.supersede(None);
    }

    /// Apply already checked the preview and parent revisions and holds
    /// both job locks. Transfer only the right to stop the in-progress step.
    /// The preview still closes, with no right to publish into its parent.
    pub(crate) fn apply_work(&mut self, preview: &mut JobState) {
        if let Some(active) = preview.supersede(Some(self.editable_draft())) {
            if let Some(other) = self.in_flight.replace(active)
                && let Some(stop) = other.stop.upgrade()
            {
                stop.cancel();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{PlanProgress, Session};
    use super::*;
    use chipwise_cam::{Operation, spec::OpKind};
    use serde_json::json;

    fn draft() -> Draft {
        let mut draft = Draft::new("plate.step", "plate");
        let top = draft.add_setup("top", None).unwrap();
        let bottom = draft.add_setup("bottom", None).unwrap();
        // The wire order differs from the authored order.
        for (id, kind, setup, order) in [
            ("flip", OpKind::Facing, &bottom, 0),
            ("rough", OpKind::Roughing, &top, 1),
            ("face", OpKind::Facing, &top, 0),
            ("floor", OpKind::FlatFinish, &top, 2),
        ] {
            let mut op = Operation::new(kind);
            op.setup = setup.clone();
            op.id = id.to_owned();
            op.order = Some(order);
            draft.engine.operations.push(op);
        }
        draft
    }

    fn roughing(job: &Session) -> Arc<CancellationToken> {
        assert!(job.plan_progress(
            1,
            PlanProgress {
                operation: "rough",
                done: 1,
                total: 4,
                pass: 0,
            },
            true
        ));
        job.lock().unwrap().cancellation.clone()
    }

    #[test]
    fn later_edits_keep_only_the_running_operation_until_a_dependency_changes() {
        let job = Session::new("a".into(), 1, draft(), None);
        let running = roughing(&job);
        let mut state = job.lock().unwrap();
        let mut after = state.draft.clone();
        after.engine.operations[3]
            .overrides
            .insert("stepover".into(), json!(0.42));
        job.begin_revision(&mut state, after.clone(), 2);
        assert!(!running.is_cancelled());
        assert!(!state.accepts_revision(1));
        let waiting = state.cancellation.clone();
        after.engine.operations[0].enabled = false;
        job.begin_revision(&mut state, after.clone(), 3);
        assert!(waiting.is_cancelled());
        assert!(!running.is_cancelled());
        after.engine.operations[2].enabled = false;
        job.begin_revision(&mut state, after, 4);
        assert!(running.is_cancelled());
        assert!(!state.cancellation.is_cancelled());
    }

    #[test]
    fn apply_keeps_the_active_preview_step_but_discard_stops_it() {
        let job = Session::new("a".into(), 1, draft(), None);
        let mut state = job.lock().unwrap();
        for apply in [true, false] {
            let preview = Session::new("p".into(), 1, state.draft.clone(), None);
            let running = roughing(&preview);
            let mut edited = preview.lock().unwrap();
            if apply {
                job.begin_revision(&mut state, edited.draft.clone(), 2);
                state.apply_work(&mut edited);
            }
            preview.close(&mut edited);
            assert!(!edited.accepts_revision(1));
            assert_eq!(running.is_cancelled(), !apply);
            if apply {
                let mut changed = state.draft.clone();
                changed.engine.operations[1]
                    .overrides
                    .insert("tool".into(), json!("endmill"));
                job.begin_revision(&mut state, changed, 3);
                assert!(running.is_cancelled());
            }
        }
    }

    #[test]
    fn moving_a_later_row_before_the_current_one_or_changing_the_shop_stops_work() {
        let before = draft();
        let mut reordered = before.clone();
        reordered.engine.operations[3].order = Some(0);
        let mut shop = before.clone();
        shop.shop_tools.push(json!({"id":"tool"}));
        let mut stock = before.clone();
        stock.settings["stock"] = json!({"top":1.});
        for after in [reordered, shop, stock] {
            let job = Session::new("a".into(), 1, before.clone(), None);
            let running = roughing(&job);
            job.begin_revision(&mut job.lock().unwrap(), after, 2);
            assert!(running.is_cancelled());
        }
    }
}
