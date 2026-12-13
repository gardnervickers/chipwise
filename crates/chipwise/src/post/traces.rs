//! Replay-owned posting traces and their retained program size.
use super::{Lowering, options_key};
use chipwise_cam::{
    chain::{self, ChainError},
    traces::{TraceStore, input_key},
};
use chipwise_post::tcp;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

/// The checked NC and line attribution for a built-in dialect, keyed by
/// the content of the lowering's inputs and of every posting input.
pub(crate) struct PostingTraces {
    checked: Mutex<Checked>,
    /// Each operation's posted stretch, under the content of the operation's
    /// lowering, the setup-wide posting inputs and the state it starts in.
    stretches: Mutex<TraceStore<[u8; 32], (), Arc<tcp::PostedStretch>>>,
    candidates: Mutex<TraceStore<String, (), Arc<tcp::OperationBlocks>>>,
    verified_blocks: AtomicUsize,
}

const CHECKED_BYTES: usize = 32 << 20;
type Key = [u8; 32];

/// Only successful built-in posts can supply this. The projection cannot
/// be decoded or used as evidence for replay, coverage or permission.
pub(crate) struct Export {
    pub(crate) text: String,
    pub(crate) emitted: Box<[usize]>,
}

impl Export {
    fn operations(posted: &tcp::Posted) -> Box<[usize]> {
        crate::release::emitted_operations(posted)
            .into_iter()
            .collect()
    }

    fn bytes(&self) -> usize {
        size_of::<(Key, Arc<Self>)>()
            + 2 * size_of::<usize>()
            + size_of::<Self>()
            + self.text.capacity()
            + size_of_val(&*self.emitted)
    }
}

// One lock covers both limits. A single oversized program can borrow the
// remaining space, but only the complete posts participate in replay LRU.
struct Checked {
    max_bytes: usize,
    full: TraceStore<Key, (), Arc<tcp::Posted>>,
    export: Option<(Key, Arc<Export>)>,
}

impl Checked {
    fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            full: TraceStore::new(4, max_bytes),
            export: None,
        }
    }

    fn remember(&mut self, key: Key, posted: &Arc<tcp::Posted>, bytes: usize) {
        if bytes <= self.max_bytes {
            self.full.insert(key, (), Arc::clone(posted), bytes);
            if self.export.as_ref().is_some_and(|(stored, export)| {
                *stored == key || !self.full.can_fit_without_eviction(export.bytes())
            }) {
                self.export = None;
            }
        } else if self.full.can_fit_without_eviction(posted.text.len())
            && self
                .export
                .as_ref()
                .is_none_or(|(stored, _)| *stored != key)
        {
            let export = Export {
                text: posted.text.clone(),
                emitted: Export::operations(posted),
            };
            if self.full.can_fit_without_eviction(export.bytes()) {
                self.export = Some((key, Arc::new(export)));
            }
        }
    }
}

fn checked_key(lowering: &Lowering, input: &chain::PostInput<'_>) -> Option<Key> {
    let motion = lowering.evidence.motion?;
    input_key(&(
        input.dialect.id(),
        options_key(input.options)?,
        input.assignments,
        input.operation_names,
        input.work_offset,
        input.header_comments,
        motion,
    ))
}

impl Default for PostingTraces {
    fn default() -> Self {
        Self {
            checked: Mutex::new(Checked::new(CHECKED_BYTES)),
            stretches: Mutex::new(TraceStore::new(1024, 64 * 1024 * 1024)),
            candidates: Mutex::new(TraceStore::new(64, 8 * 1024 * 1024)),
            verified_blocks: AtomicUsize::default(),
        }
    }
}

/// The stretch store as one program's posting sees it.
struct Stretches<'a> {
    store: &'a Mutex<TraceStore<[u8; 32], (), Arc<tcp::PostedStretch>>>,
    /// Everything the posting reads that is the same for the whole program.
    scope: [u8; 32],
    /// The key of each operation's lowering.
    operations: &'a [[u8; 32]],
}

impl Stretches<'_> {
    fn key(&self, key: &tcp::StretchKey<'_>) -> Option<[u8; 32]> {
        let own = match key.operation {
            Some(op) => Some(self.operations.get(op)?),
            None => None,
        };
        input_key(&(self.scope, own, key))
    }
}

impl tcp::StretchStore for Stretches<'_> {
    fn load(&self, key: &tcp::StretchKey<'_>) -> Option<Arc<tcp::PostedStretch>> {
        let key = self.key(key)?;
        self.store
            .lock()
            .expect("posted stretches")
            .get(&key, |_, _| true)
            .cloned()
    }

    fn save(&self, key: &tcp::StretchKey<'_>, stretch: &Arc<tcp::PostedStretch>) {
        if let Some(key) = self.key(key) {
            self.store.lock().expect("posted stretches").insert(
                key,
                (),
                Arc::clone(stretch),
                stretch.estimated_bytes(),
            );
        }
    }
}

impl PostingTraces {
    pub(crate) fn stats(&self) -> chipwise_cam::traces::TraceStats {
        self.checked.lock().expect("posting traces").full.stats()
    }

    pub(crate) fn stretch_stats(&self) -> chipwise_cam::traces::TraceStats {
        self.stretches.lock().expect("posted stretches").stats()
    }

    pub(crate) fn verified_blocks(&self) -> usize {
        self.verified_blocks.load(Ordering::Relaxed)
    }

    pub(super) fn export(
        &self,
        lowering: &Lowering,
        input: chain::PostInput<'_>,
    ) -> Result<Arc<Export>, ChainError> {
        if let Some(key) = checked_key(lowering, &input) {
            let mut checked = self.checked.lock().expect("posting traces");
            if let Some((stored, export)) = &checked.export
                && *stored == key
            {
                return Ok(Arc::clone(export));
            }
            if let Some(full) = checked.full.get(&key, |_, _| true).cloned() {
                drop(checked);
                return Ok(Arc::new(Export {
                    text: full.text.clone(),
                    emitted: Export::operations(&full),
                }));
            }
        }
        let posted = super::post_fresh(lowering, input)?;
        Ok(Arc::new(Export {
            emitted: Export::operations(&posted),
            text: posted.text,
        }))
    }

    /// The posted program, and the content of all its inputs, which names it.
    pub(super) fn post(
        &self,
        lowering: &Lowering,
        input: chain::PostInput<'_>,
    ) -> Result<(Arc<tcp::Posted>, Option<[u8; 32]>), ChainError> {
        let key = checked_key(lowering, &input);
        if let Some(key) = key
            && let Some(known) = self
                .checked
                .lock()
                .expect("posting traces")
                .full
                .get(&key, |_, _| true)
        {
            return Ok((Arc::clone(known), Some(key)));
        }
        let lowered = &lowering.setup.lowering;
        let stretches =
            lowering
                .evidence
                .operations
                .as_ref()
                .and_then(|(lowering_scope, operations)| {
                    let scope = input_key(&(
                        input.dialect.id(),
                        options_key(input.options)?,
                        input.assignments,
                        input.work_offset,
                        input.header_comments,
                        lowering_scope,
                        &lowered.lowered.tools,
                    ))?;
                    Some(Stretches {
                        store: &self.stretches,
                        scope,
                        operations,
                    })
                });
        let posted = Arc::new(chain::post_with_blocks(
            lowered,
            input,
            Some(self),
            stretches
                .as_ref()
                .map(|store| store as &dyn tcp::StretchStore),
        )?);

        if let Some(key) = key {
            let bytes = retained_bytes(&posted);
            self.checked
                .lock()
                .expect("posting traces")
                .remember(key, &posted, bytes);
        }
        Ok((posted, key))
    }
}

// A candidate is private formatting evidence. The emitter compares the exact
// current formatting inputs for each line and remaps it to this execution.
impl tcp::BlockStore for PostingTraces {
    fn load(&self, op: &str) -> Option<Arc<tcp::OperationBlocks>> {
        self.candidates
            .lock()
            .expect("posted operation blocks")
            .get(&op.to_owned(), |_, _| true)
            .cloned()
    }

    fn save(&self, op: &str, blocks: Arc<tcp::OperationBlocks>) {
        let bytes = op.len() + blocks.estimated_bytes();
        self.candidates
            .lock()
            .expect("posted operation blocks")
            .insert(op.to_owned(), (), blocks, bytes);
    }

    fn verified_blocks(&self, count: usize) {
        self.verified_blocks.fetch_add(count, Ordering::Relaxed);
    }
}

fn retained_bytes(posted: &tcp::Posted) -> usize {
    // The independently decoded program can dwarf the NC text. Charge the
    // allocated capacities of the line, motion, and event tables, even for
    // programs dominated by dwells or controller-managed events.
    fn heap<T>(v: &Vec<T>) -> usize {
        v.capacity() * std::mem::size_of::<T>()
    }
    let program = &posted.readback.program;
    let trace = &posted.readback.trace;
    let machine = &posted.machine_config;
    let tree_entries = trace.tool_words.len()
        + trace.machine_motion_lines.len()
        + machine.work_offsets.len()
        + machine.tools.len()
        + machine.wear_diameters_mm.len()
        + machine.tool_change_xyz_by_line.len()
        + machine.tool_change_retract_lines.len()
        + posted.gauge_lengths.len();

    std::mem::size_of::<tcp::Posted>()
        + posted.text.capacity()
        + heap(&posted.move_lines)
        + heap(&posted.decoded_moves)
        + heap(&posted.item_lines)
        + heap(&posted.warnings)
        + posted.warnings.iter().map(String::capacity).sum::<usize>()
        + heap(&posted.joint_velocity_warnings)
        + posted
            .joint_velocity_warnings
            .iter()
            .map(|w| w.joint.capacity())
            .sum::<usize>()
        + heap(&posted.tool_changes)
        + heap(&posted.rotary_position_lines)
        + heap(&posted.spindle_speeds_rpm)
        + posted.spindle_speeds_rpm.iter().map(heap).sum::<usize>()
        + heap(&posted.cut_feeds)
        + posted
            .cut_feeds
            .iter()
            .map(|feeds| heap(&feeds.listed))
            .sum::<usize>()
        + heap(&posted.operation_heights)
        + heap(&posted.path_control)
        + heap(&posted.wear_registers)
        + heap(&program.segments)
        + program
            .segments
            .iter()
            .map(|s| s.work_offset.capacity() + s.cycle.as_ref().map_or(0, String::capacity))
            .sum::<usize>()
        + heap(&program.events)
        + program
            .events
            .iter()
            .flat_map(|e| [&e.code, &e.work_offset, &e.message])
            .flatten()
            .map(String::capacity)
            .sum::<usize>()
        + heap(&program.diagnostics)
        + program
            .diagnostics
            .iter()
            .map(|d| d.code.capacity() + d.message.capacity())
            .sum::<usize>()
        + heap(&program.totals.by_tool)
        + heap(&trace.xy_rapids)
        + 96 * tree_entries
}

#[cfg(test)]
mod tests;
