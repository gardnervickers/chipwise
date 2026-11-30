//! Short-lived progress for an active force search on one immutable revision.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use serde_json::{Value, json};

#[derive(Default)]
pub(crate) struct SearchProgress {
    active: HashMap<(usize, u64), Weak<Mutex<Value>>>,
}

/// The worker owns the progress record. Finishing or cancelling a search
/// releases it even if another request is polling at the time.
#[derive(Default)]
pub(crate) struct Reporter(Option<Arc<Mutex<Value>>>);

impl SearchProgress {
    pub fn start(&mut self, operation: usize, limit: Option<f64>) -> Reporter {
        self.active.retain(|_, entry| entry.strong_count() > 0);
        let Some(limit) = limit else {
            return Reporter::default();
        };
        let record = Arc::new(Mutex::new(Value::Null));
        self.active
            .insert((operation, limit.to_bits()), Arc::downgrade(&record));
        Reporter(Some(record))
    }

    pub fn get(&self, operation: usize, limit: f64) -> Value {
        self.active
            .get(&(operation, limit.to_bits()))
            .and_then(Weak::upgrade)
            .and_then(|record| record.lock().ok().map(|v| v.clone()))
            .unwrap_or(Value::Null)
    }
}

impl Reporter {
    pub fn update(&self, stage: &str, candidate: &str, index: usize, total: usize) {
        if let Some(record) = &self.0
            && let Ok(mut value) = record.lock()
        {
            *value =
                json!({ "stage": stage, "candidate": candidate, "index": index, "total": total });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_only_describes_a_matching_active_search() {
        let mut state = SearchProgress::default();
        let reporter = state.start(3, Some(250.));
        reporter.update("checking", "Offset", 1, 2);
        assert_eq!(state.get(3, 250.)["candidate"], "Offset");
        assert!(state.get(2, 250.).is_null());
        assert!(state.get(3, 300.).is_null());
        drop(reporter);
        assert!(state.get(3, 250.).is_null());
    }
}
