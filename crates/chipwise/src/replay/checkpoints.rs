//! The replay host owns the bounded stock checkpoint store. The kernel
//! supplies a key for the prefix it has checked against its current input.

use chipwise_cam::traces::TraceStore;
use chipwise_dexel::stock::{ReplayCheckpoint, ReplayCheckpointStore};
use std::sync::{Arc, Mutex};

pub(super) struct Checkpoints(Mutex<TraceStore<[u8; 32], (), Arc<ReplayCheckpoint>>>);

impl Checkpoints {
    pub(super) fn stats(&self) -> chipwise_cam::traces::TraceStats {
        self.0.lock().expect("replay traces").stats()
    }
}

impl Default for Checkpoints {
    fn default() -> Self {
        Self(Mutex::new(TraceStore::new(128, 128 << 20)))
    }
}

impl ReplayCheckpointStore for Checkpoints {
    fn lookup(&self, key: &[u8; 32]) -> Option<Arc<ReplayCheckpoint>> {
        self.0
            .lock()
            .expect("replay checkpoints")
            .get(key, |_, _| true)
            .cloned()
    }

    fn insert(&self, key: [u8; 32], checkpoint: Arc<ReplayCheckpoint>) {
        let bytes = checkpoint.estimated_bytes();
        self.0
            .lock()
            .expect("replay checkpoints")
            .insert(key, (), checkpoint, bytes);
    }
}
