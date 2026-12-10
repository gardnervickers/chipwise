//! Formatting of fixed-axis, uncompensated G0/G1 motion. Candidates are
//! grouped by operation. Each use verifies the exact inputs read by the
//! formatter. Modal commands, framing, attribution and readback run anew.
use std::sync::Arc;

use chipwise_toolpath::OpId;

/// The host's bounded store of formatted block candidates, by operation.
pub trait BlockStore: Sync {
    /// Get candidates. The emitter verifies every formatting input before reuse.
    fn load(&self, op: &str) -> Option<Arc<OperationBlocks>>;
    /// Remember the successful emission of this operation.
    fn save(&self, op: &str, blocks: Arc<OperationBlocks>);
    /// Count verified nonempty blocks reused during this emission.
    fn verified_blocks(&self, _count: usize) {}
}

/// Recorded formatter inputs and physical text, in operation order.
#[derive(Default)]
pub struct OperationBlocks {
    entries: Vec<Entry>,
    text_bytes: usize,
}

impl OperationBlocks {
    /// Storage charged to the owning trace store, including shared text.
    pub fn estimated_bytes(&self) -> usize {
        size_of::<Self>() + self.entries.capacity() * size_of::<Entry>() + self.text_bytes
    }
}

#[derive(Clone)]
struct Entry {
    read: Line,
    block: Option<Arc<str>>,
}

#[derive(Clone, PartialEq)]
pub(super) struct Line {
    pub from: [u64; 3],
    pub to: [u64; 3],
    pub abc: [u64; 3],
    pub feed: Option<u64>,
    pub linear_decimals: usize,
    pub rotary_decimals: usize,
    pub feed_decimals: usize,
}

struct Operation {
    previous: Option<Arc<OperationBlocks>>,
    current: OperationBlocks,
    index: usize,
    changed: bool,
}
pub(super) struct Run {
    operations: Vec<Operation>,
    bytes: usize,
    reused: usize,
}

impl Run {
    pub(super) fn new(ops: &[OpId], store: &dyn BlockStore) -> Self {
        Self {
            operations: ops
                .iter()
                .map(|op| Operation {
                    previous: store.load(&op.0),
                    current: Default::default(),
                    index: 0,
                    changed: false,
                })
                .collect(),
            bytes: 0,
            reused: 0,
        }
    }

    pub(super) fn lookup(&mut self, op: usize, read: &Line) -> Option<Option<Arc<str>>> {
        let operation = &mut self.operations[op];
        let index = operation.index;
        operation.index += 1;
        let entry = operation.previous.as_ref()?.entries.get(index)?;
        if &entry.read != read {
            return None;
        }
        self.reused += usize::from(entry.block.is_some());
        Some(entry.block.clone())
    }

    pub(super) fn record(&mut self, op: usize, read: Line, block: Option<Arc<str>>, hit: bool) {
        // Cap recording even when a single lowered job contains millions of
        // moves. Once the temporary budget is exhausted the suffix stays fresh.
        const MAX_BYTES: usize = 16 << 20;
        let text_bytes = block
            .as_ref()
            .map_or(0, |text| text.len() + 2 * size_of::<usize>());
        let charge = text_bytes + 2 * size_of::<Entry>();
        if self.bytes + charge > MAX_BYTES {
            self.bytes = MAX_BYTES;
            return;
        }
        self.bytes += charge;
        let operation = &mut self.operations[op];
        operation.current.text_bytes += text_bytes;
        operation.current.entries.push(Entry { read, block });
        operation.changed |= !hit;
    }
    pub(super) fn publish(self, ops: &[OpId], store: &dyn BlockStore) {
        for (id, op) in ops.iter().zip(self.operations) {
            if op.changed {
                store.save(&id.0, Arc::new(op.current));
            }
        }
        store.verified_blocks(self.reused);
    }
}
