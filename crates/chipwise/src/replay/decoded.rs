//! Decode an immutable posted program against the lowering used to emit it.
//! Comments can change line maps and the controller's initial state can
//! change its motion, even when two NC instruction digests match.

use std::sync::{Arc, Mutex, Weak};

use chipwise_cam::traces::TraceStore;
use chipwise_kinematics::Setup;
use chipwise_post::tcp::Posted;
use chipwise_sim::motion::{MotionProgram, OperationLines, decode_with_tools};
use chipwise_verify::{PlannedAxis, positioning_lines};

use super::{LoweredSetup, ReplayError, planned_feed};

#[derive(Clone)]
pub(super) struct Inputs {
    posted: Weak<Posted>,
    lowering: Weak<()>,
}

impl Inputs {
    pub(super) fn new(posted: &Arc<Posted>, lowering: &crate::post::Lowering) -> Option<Self> {
        Some(Self {
            posted: Arc::downgrade(posted),
            lowering: Arc::downgrade(lowering.evidence.motion_trace.as_ref()?),
        })
    }
}

impl PartialEq for Inputs {
    fn eq(&self, other: &Self) -> bool {
        self.posted.ptr_eq(&other.posted) && self.lowering.ptr_eq(&other.lowering)
    }
}

pub(super) struct DecodedPrograms(Mutex<TraceStore<Inputs, (), Arc<DecodedProgram>>>);

impl DecodedPrograms {
    pub(super) fn stats(&self) -> chipwise_cam::traces::TraceStats {
        self.0.lock().expect("replay traces").stats()
    }
    pub(super) fn is_enabled(&self) -> bool {
        self.0.lock().expect("decoded programs").is_enabled()
    }
}

impl Default for DecodedPrograms {
    fn default() -> Self {
        Self(Mutex::new(TraceStore::new(32, 64 << 20)))
    }
}

#[derive(Clone)]
pub(super) struct DecodedProgram {
    pub(super) motion: MotionProgram,
    pub(super) axes: Vec<PlannedAxis>,
    pub(super) identity: String,
}

impl DecodedProgram {
    pub(super) fn for_replay(
        posted: &Arc<Posted>,
        lowering: &crate::post::Lowering,
        store: Option<&DecodedPrograms>,
    ) -> Result<Self, ReplayError> {
        let Some((store, key)) = store.zip(Inputs::new(posted, lowering)) else {
            return Self::decode(posted, &lowering.setup);
        };
        // Weak identities reserve the allocation addresses for this trace's
        // lifetime without retaining the input geometry or posted vectors.
        let known = store
            .0
            .lock()
            .expect("decoded programs")
            .get(&key, |_, _| true)
            .cloned();
        if let Some(known) = known {
            return Ok((*known).clone());
        }
        let result = Arc::new(Self::decode(posted, &lowering.setup)?);
        let bytes = result.estimated_bytes();
        store
            .0
            .lock()
            .expect("decoded programs")
            .insert(key, (), Arc::clone(&result), bytes);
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

    fn decode(posted: &Posted, lowered: &LoweredSetup) -> Result<Self, ReplayError> {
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
        let motion = decode_with_tools(
            &posted.text,
            &config,
            machine.as_ref(),
            &lines,
            None,
            &posted.gauge_lengths,
        );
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
            axes,
            identity: crate::post::program_identity(&posted.text),
        })
    }
}
