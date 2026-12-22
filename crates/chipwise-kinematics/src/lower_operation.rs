//! One operation's lowering, relative to the operation, and the state the
//! operation before it hands on. Indexes into the program's tables and the
//! program clock are assigned when the operations are joined.
use std::sync::Arc;

use chipwise_toolpath::ToolId;
use serde::Serialize;

use super::{Lowered, LoweredItem, LoweringError, LoweringFinding, State, TcpMove};

/// What one operation hands the next: the joints it stands at, the spindle,
/// the tool known to be in position and whether any operation came before.
/// Lowering an operation reads nothing else of the operations before it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Carried {
    pub(super) current: Option<State>,
    pub(super) spindle: Option<f64>,
    pub(super) positioned_tool: Option<ToolId>,
    pub(super) started: bool,
    // Whether this operation must withdraw to the setup clearance
    // before handoff or shutdown. Part of the store key even when a path becomes last.
    pub(super) park_after: bool,
}

/// One operation's place in a joined program: how many items it has, and
/// the state it was lowered from. The suffix may select a different exit.
#[derive(Clone, Debug, PartialEq)]
pub struct OperationSpan {
    /// How many items the operation has.
    pub items: usize,
    /// The state the operation was lowered from.
    pub entry: Carried,
}

/// One operation lowered as the only entry of its own operation and tool
/// tables, on a clock that starts at zero, and the state it hands on.
pub struct OperationLowering {
    pub(super) interruptions: usize,
    pub(super) costly: bool,
    pub(super) more: bool,
    pub(super) lowered: Lowered,
    pub(super) exit: Carried,
}

impl OperationLowering {
    /// The state this operation hands the next one.
    pub fn exit(&self) -> &Carried {
        &self.exit
    }

    /// Retained heap and inline size, for a store's byte budget.
    pub fn estimated_bytes(&self) -> usize {
        use std::mem::{size_of, size_of_val};
        let motion = &self.lowered;
        let mut bytes = size_of::<Self>()
            + size_of_val(motion.items.as_slice())
            + size_of_val(motion.splines.as_slice())
            + size_of_val(motion.findings.as_slice())
            + size_of_val(motion.tools.as_slice())
            + size_of_val(motion.ops.as_slice())
            + motion.ops.iter().map(|op| op.0.len()).sum::<usize>()
            + motion
                .tools
                .iter()
                .map(|tool| tool.id.0.len())
                .sum::<usize>();
        for item in &motion.items {
            bytes += match item {
                LoweredItem::Move(_) => 0,
                LoweredItem::Cycle(cycle) => {
                    size_of_val(cycle.expanded.as_slice()) + size_of_val(cycle.holes.as_slice())
                }
                LoweredItem::Reposition(reposition) => size_of_val(reposition.expanded.as_slice()),
                LoweredItem::Event(super::MachineEvent::ToolChange { tool, .. }) => tool.0.len(),
                LoweredItem::Event(super::MachineEvent::Comment(text)) => text.len(),
                LoweredItem::Event(_) => 0,
            };
        }
        bytes
            + motion
                .moves()
                .map(|movement| {
                    size_of_val(&*movement.stations)
                        + movement
                            .tag
                            .as_ref()
                            .map_or(0, |tag| size_of_val(tag.source.as_slice()))
                })
                .sum::<usize>()
    }
}

/// Operation lowerings kept by a host. The host keys an entry by
/// everything the operation reads: the setup-wide inputs, its toolpath and
/// any stock it reads, and the carried state, which it can key through
/// [Carried]'s serialization.
pub trait OperationStore: Sync {
    /// The lowering of operation `op` entered with `carried`, if known.
    fn load(&self, op: usize, carried: &Carried) -> Option<Arc<OperationLowering>>;
    /// Remember a lowering made for operation `op` entered with `carried`.
    fn save(&self, op: usize, carried: &Carried, lowered: &Arc<OperationLowering>);
}

impl Lowered {
    /// Join one operation's lowering to the end of this program: number its
    /// operation and tool in this program's tables and start its clock
    /// where this program's ends. Extremes join by their maximum.
    pub(super) fn append(&mut self, part: &Lowered) -> Result<(), LoweringError> {
        let op = self.ops.len();
        self.ops.extend(part.ops.iter().cloned());
        let [own] = part.tools.as_slice() else {
            return Err(LoweringError::InvalidOptions(
                "An operation lowering has one tool",
            ));
        };
        let tool = match self.tools.iter().position(|tool| tool.id == own.id) {
            Some(index) => index,
            None => {
                self.tools.push(own.clone());
                self.tools.len() - 1
            }
        };
        // Rebuild the program clock in move order. Adding the same offset to
        // every local start can produce (start + duration) + offset !=
        // (start + offset) + duration. Even one extra ulp looks like a pause
        // to a downstream scheduler. Only gaps on the local clock are dwells,
        // including leading, trailing and expanded-cycle dwells.
        let mut local_end = 0.;
        let mut program_end = self.total_time_s;
        let mut rebase = |motion: &mut TcpMove| {
            motion.op = op;
            motion.tool = tool;
            let duration = motion.achievable_duration_s();
            let gap = motion.start_s - local_end;
            local_end = motion.start_s + duration;
            motion.start_s = program_end + gap;
            program_end = motion.start_s + duration;
        };
        self.items.extend(part.items.iter().map(|item| {
            let mut item = item.clone();
            match &mut item {
                LoweredItem::Move(motion) => rebase(motion),
                LoweredItem::Cycle(cycle) => cycle.expanded.iter_mut().for_each(&mut rebase),
                LoweredItem::Reposition(reposition) => {
                    reposition.expanded.iter_mut().for_each(&mut rebase)
                }
                LoweredItem::Event(_) => {}
            }
            item
        }));
        self.splines.extend(part.splines.iter().map(|spline| {
            let mut spline = spline.clone();
            spline.op = op;
            spline
        }));
        self.findings
            .extend(part.findings.iter().map(|finding| match finding {
                LoweringFinding::LinearTravelSkipped { .. } => {
                    LoweringFinding::LinearTravelSkipped { op }
                }
            }));
        self.total_time_s = program_end + (part.total_time_s - local_end);
        if !self.total_time_s.is_finite() {
            return Err(LoweringError::InvalidOptions("Program time overflow"));
        }
        self.max_orientation_deviation_rad = self
            .max_orientation_deviation_rad
            .max(part.max_orientation_deviation_rad);
        self.max_orientation_deviation_mm = self
            .max_orientation_deviation_mm
            .max(part.max_orientation_deviation_mm);
        self.max_tessellation_deviation_mm = self
            .max_tessellation_deviation_mm
            .max(part.max_tessellation_deviation_mm);
        Ok(())
    }
}

impl LoweringError {
    /// Name the operation an operation's own lowering failed in by its
    /// index in the whole program.
    pub(super) fn at_operation(mut self, index: usize) -> Self {
        if let Self::ContinuationLimit { witness } = self {
            return Self::ContinuationLimit {
                witness: Box::new(witness.at_operation(index)),
            };
        }
        match &mut self {
            Self::InvalidToolpath { op, .. } => *op = index,
            Self::UnreachableOrientation { at }
            | Self::WindingExhausted { at }
            | Self::Singular { at }
            | Self::OrientationTolerance { at }
            | Self::Tessellation { at }
            | Self::RepositionBlocked { at }
            | Self::MachineCollision { at, .. }
            | Self::MissingIndexReposition { at }
            | Self::TravelExceeded { at, .. }
            | Self::Timing { at, .. }
            | Self::WorkLimit { at } => at.op = index,
            Self::ContinuationLimit { .. }
            | Self::Canceled
            | Self::Kinematics(_)
            | Self::InvalidOptions(_)
            | Self::MachineGeometry(_) => {}
        }
        self
    }
}
