//! The resolved machining objective at the boundary between selections and
//! generation. Units are millimetres and radians unless a field says otherwise.
//! Every target names its own frame. A target describes requested work even
//! when a cut is omitted or no material remains.
//!
//! These values confer no removal, verification or posting authority.

pub use crate::{
    GeometryChain,
    engine::OperationFrame,
    spec::{OpKind, adaptive::Traversal},
};
// Public names for the payloads, including choices that clients need to
// pattern-match without depending on individual implementation crates.
pub use chipwise_ops_multiaxis::swarf::{
    SwarfDirection, SwarfInput, SwarfOptions, SwarfStationPair, SwarfSynchronization,
};
pub use chipwise_ops_prismatic::{
    chamfer::Edge as ChamferEdge,
    contour::{Boundary, Compensation, Direction as ContourDirection, Side, Tabs},
    facing::CutDirection,
    floor::FloorDirection,
    holes::{Hole, Thread, ThreadMill, ThreadMillForm},
    slot::{Slot, SlotEnd},
};
pub use chipwise_ops_rotary::wrapped::pocket::SlotEnds as WrappedSlotEnds;
pub use chipwise_ops_surface::{
    parallel::CuttingDirection, scallop::Source as ScallopSource, steep_shallow::Bands,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

mod holes;
pub use holes::*;
mod surface;
pub use surface::*;
mod planar;
pub use planar::*;
mod curves;
pub use curves::*;
mod rotary;
pub use rotary::*;
mod rest;
pub use rest::*;
mod roughing;
pub use roughing::*;
mod walls;
pub use walls::*;

/// One operation on the stock at this point in the job. The parent setup
/// identifies the mounting. The target carries the actual operation chart.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MachiningIntent {
    pub operation: String,
    pub setup: String,
    pub kind: OpKind,
    pub tool: String,
    pub target: Target,
}

/// Request-scoped observation of a proposal. A retry may replace it.
pub type IntentObserver = Arc<dyn Fn(&MachiningIntent) + Send + Sync>;

macro_rules! targets {
    ($($variant:ident($payload:ident) => $($kind:ident)|+),+ $(,)?) => {
        /// The family owns its geometry. Large selections share one allocation
        /// across the generator, the cached candidate and the returned plan.
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        #[non_exhaustive]
        pub enum Target {
            $($variant(Arc<$payload>)),+
        }

        $(impl From<Arc<$payload>> for Target {
            fn from(value: Arc<$payload>) -> Self {
                Self::$variant(value)
            }
        })+

        impl Target {
            pub(crate) fn accepts(&self, kind: OpKind) -> bool {
                match kind {
                    $($(OpKind::$kind)|+ => matches!(self, Self::$variant(_)),)+
                }
            }
        }
    };
}

targets! {
    Roughing(RoughingIntent) => Roughing,
    Rest(RestIntent) => Rest | RestRough | Pencil,
    RotaryRough(RotaryRoughIntent) => RotaryRough,
    RotaryFinish(RotaryFinishIntent) => RotaryFinish,
    WrappedPocket(WrappedPocketIntent) => WrappedPocket,
    WrappedTrace(WrappedTraceIntent) => WrappedTrace,
    Profile(ProfileIntent) => OutsideProfile,
    Chamfer(ChamferIntent) => EdgeChamfer,
    Trace(TraceIntent) => Trace,
    Facing(FacingIntent) => Facing,
    Floor(FloorIntent) => FlatFinish,
    Groove(GrooveIntent) => Groove,
    Slots(SlotIntent) => Slot,
    Surface(SurfaceIntent) => ParallelFinish | GuidedFinish | WaterlineFinish | SteepShallowFinish | ScallopFinish,
    Swarf(SwarfIntent) => SwarfFinish,
    Holes(HoleIntent) => Spot | Drilling | Holes | Bore | Counterbore | Reaming | Tap | Thread,
}
