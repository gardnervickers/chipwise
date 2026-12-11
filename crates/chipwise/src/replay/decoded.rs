//! Decode an immutable posted program against the lowering used to emit it.
//! Comments can change line maps and the controller's initial state can
//! change its motion, even when two NC instruction digests match, so a
//! decoded program is keyed by the content of all the posted program's
//! inputs, which include the lowering's. A program is decoded one
//! operation at a time, and each operation's stretch is kept under the
//! content of its text and the controller and decoder states it starts in,
//! so a program that differs in one operation decodes only that one and
//! those whose entry state it changes.

use std::sync::{Arc, Mutex, atomic::AtomicBool};

use chipwise_cam::traces::{TraceStore, input_key};
use chipwise_kinematics::Setup;
use chipwise_post::tcp::Posted;
use chipwise_sim::motion::{
    ControllerState, DecodeState, DecodedStretch, MotionProgram, MotionStretch, OperationLines,
    Stretch, StretchInput, StretchStore, decode_by_operation_with_stretches,
};
use chipwise_verify::{PlannedAxis, positioning_lines};

use super::{LoweredSetup, ReplayError, planned_feed};

type Store<V> = Mutex<TraceStore<[u8; 32], (), Arc<V>>>;

pub(super) struct DecodedPrograms {
    programs: Store<DecodedProgram>,
    interpreted: Store<Stretch>,
    stretches: Store<DecodedStretch>,
}

impl DecodedPrograms {
    pub(super) fn stats(&self) -> chipwise_cam::traces::TraceStats {
        self.programs.lock().expect("replay traces").stats()
    }

    pub(super) fn stretch_stats(&self) -> chipwise_cam::traces::TraceStats {
        self.stretches.lock().expect("replay traces").stats()
    }

    pub(super) fn is_enabled(&self) -> bool {
        self.programs.lock().expect("decoded programs").is_enabled()
    }
}

impl Default for DecodedPrograms {
    fn default() -> Self {
        Self {
            programs: Mutex::new(TraceStore::new(32, 64 << 20)),
            interpreted: Mutex::new(TraceStore::new(1024, 64 << 20)),
            stretches: Mutex::new(TraceStore::new(1024, 64 << 20)),
        }
    }
}

/// The stretch store as one decoding sees it: every key also names the
/// kinematics and gauge lengths the decoding reads.
struct Stretches<'a> {
    store: &'a DecodedPrograms,
    context: [u8; 32],
}

/// The value under `key` in `store`, or `make`'s, kept when keyed.
fn kept<V>(
    store: &Store<V>,
    key: Option<[u8; 32]>,
    make: impl FnOnce() -> Option<V>,
    bytes: impl Fn(&V) -> usize,
) -> Option<Arc<V>> {
    if let Some(key) = key
        && let Some(known) = store
            .lock()
            .expect("decoded stretches")
            .get(&key, |_, _| true)
    {
        return Some(Arc::clone(known));
    }
    let fresh = Arc::new(make()?);
    if let Some(key) = key {
        let size = bytes(&fresh);
        store
            .lock()
            .expect("decoded stretches")
            .insert(key, (), Arc::clone(&fresh), size);
    }
    Some(fresh)
}

impl StretchStore for Stretches<'_> {
    fn interpreted(
        &self,
        input: &StretchInput,
        entry: Option<&ControllerState>,
        interpret: &dyn Fn() -> Stretch,
    ) -> Arc<Stretch> {
        let key = input_key(&(self.context, input, entry));
        let bytes = |stretch: &Stretch| {
            input.text.len()
                + std::mem::size_of_val(stretch.program.segments.as_slice())
                + std::mem::size_of_val(stretch.program.events.as_slice())
                + 256 * stretch.program.diagnostics.len()
        };
        kept(&self.store.interpreted, key, || Some(interpret()), bytes)
            .expect("interpretation always answers")
    }

    fn decoded(
        &self,
        input: &StretchInput,
        entry: Option<&ControllerState>,
        state: &DecodeState,
        later_length_tcp: Option<bool>,
        decode: &dyn Fn() -> Option<DecodedStretch>,
    ) -> Option<(Arc<DecodedStretch>, Option<[u8; 32]>)> {
        let key = input_key(&(self.context, input, entry, state, later_length_tcp));
        kept(
            &self.store.stretches,
            key,
            decode,
            DecodedStretch::estimated_bytes,
        )
        .map(|stretch| (stretch, key))
    }
}

#[derive(Clone)]
pub(super) struct DecodedProgram {
    pub(super) motion: MotionProgram,
    /// The program's stretches, one operation each, as decoded.
    pub(super) stretches: Vec<MotionStretch>,
    pub(super) axes: Vec<PlannedAxis>,
    pub(super) identity: String,
}

impl DecodedProgram {
    pub(super) fn for_replay(
        posted: &Arc<Posted>,
        lowering: &crate::post::Lowering,
        store: Option<(&DecodedPrograms, [u8; 32])>,
    ) -> Result<Self, ReplayError> {
        let Some((store, key)) = store else {
            return Self::decode(posted, &lowering.setup, None);
        };
        let known = store
            .programs
            .lock()
            .expect("decoded programs")
            .get(&key, |_, _| true)
            .cloned();
        if let Some(known) = known {
            return Ok((*known).clone());
        }
        let result = Arc::new(Self::decode(posted, &lowering.setup, Some(store))?);
        let bytes = result.estimated_bytes();
        store.programs.lock().expect("decoded programs").insert(
            key,
            (),
            Arc::clone(&result),
            bytes,
        );
        // Each replay binds the controller tool numbers to its own tool list.
        Ok(Arc::unwrap_or_clone(result))
    }

    fn estimated_bytes(&self) -> usize {
        use std::mem::{size_of, size_of_val};
        let motion = &self.motion;
        size_of_val(self)
            + self.axes.capacity() * size_of::<PlannedAxis>()
            + self.identity.capacity()
            + motion.moves.capacity() * size_of::<chipwise_sim::motion::JointMove>()
            + motion.tools.capacity() * size_of::<u32>()
            + motion.findings.capacity() * size_of::<chipwise_sim::motion::MotionFinding>()
            + motion
                .findings
                .iter()
                .map(|f| f.code.capacity() + f.message.capacity())
                .sum::<usize>()
    }

    fn decode(
        posted: &Posted,
        lowered: &LoweredSetup,
        store: Option<&DecodedPrograms>,
    ) -> Result<Self, ReplayError> {
        let machine = lowered
            .lowering
            .machine
            .kinematics(&Setup::default())
            .map_err(|error| error.to_string())?;
        let items = &lowered.lowering.lowered.items;
        let mut lines: Vec<_> = posted
            .move_lines
            .iter()
            .filter_map(|entry| {
                let lines = entry.lines?;
                Some(OperationLines {
                    first: lines.first,
                    last: lines.last,
                    op: entry.operation,
                    planned_feed: items.get(entry.item).and_then(planned_feed),
                })
            })
            .collect();
        // A rotary turn at a tool change belongs to the following operation.
        lines.extend(positioning_lines(&lines, &posted.rotary_position_lines));
        let config = chipwise_post::tcp::commanded_config(
            &posted.machine_config,
            lowered.lowering.setup().start_joints,
        );
        let stretches = store.and_then(|store| {
            let machine = lowered.lowering.machine.machine();
            Some(Stretches {
                store,
                context: input_key(&(machine, &posted.gauge_lengths))?,
            })
        });
        let (motion, stretches) = decode_by_operation_with_stretches(
            &posted.text,
            &config,
            machine.as_ref(),
            &lines,
            None,
            &posted.gauge_lengths,
            stretches.as_ref().map(|store| store as &dyn StretchStore),
            &AtomicBool::new(false),
        )
        .ok_or("Decoding was canceled")?;
        let axes = lowered
            .lowering
            .lowered
            .moves()
            .zip(&posted.move_lines)
            .filter_map(|(planned, entry)| {
                let lines = entry.lines?;
                Some(PlannedAxis {
                    first: lines.first,
                    last: lines.last,
                    from: planned.from,
                    to: planned.to,
                })
            })
            .collect();
        Ok(Self {
            motion,
            stretches,
            axes,

            identity: crate::post::program_identity(&posted.text),
        })
    }
}
