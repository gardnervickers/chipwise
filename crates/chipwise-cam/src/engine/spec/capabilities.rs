//! Library strategies backing each spec, and the cells the app adapters expose.

use super::{
    AxisMode::{self, Fixed, Radial, SolverOwned},
    Capabilities,
    ChartKind::{self, Cylinder, Plane, Tilted},
    Machine::{self, Xyz, XyzaTable, XyzacTableTable},
    Strategy,
};

type Cell = (ChartKind, AxisMode, Machine);

// The name and passing cells both come from the strategy's own claims.
const fn library(strategy: Strategy) -> Capabilities {
    Capabilities {
        library: Some(strategy.name()),
        supported: strategy.supported(),
    }
}

pub(super) const FACING: Capabilities = library(Strategy::Facing);
pub(super) const PARALLEL: Capabilities = library(Strategy::Parallel);
pub(super) const WATERLINE: Capabilities = library(Strategy::Waterline);
pub(super) const STEEP_SHALLOW: Capabilities = library(Strategy::SteepShallow);
pub(super) const SWARF: Capabilities = library(Strategy::Swarf);
pub(super) const SCALLOP: Capabilities = library(Strategy::Scallop);
pub(super) const FLOOR: Capabilities = library(Strategy::Floor);
pub(super) const CONTOUR: Capabilities = library(Strategy::Contour);
pub(super) const SLOT: Capabilities = library(Strategy::Slot);
pub(super) const HOLES: Capabilities = library(Strategy::Holes);
pub(super) const WALL: Capabilities = library(Strategy::Wall);
pub(super) const CHAMFER: Capabilities = library(Strategy::Chamfer);
pub(super) const REST: Capabilities = library(Strategy::Rest);
pub(super) const REST_ROUGH: Capabilities = library(Strategy::RestRough);
pub(super) const PENCIL: Capabilities = library(Strategy::Pencil);
pub(super) const TRACE: Capabilities = library(Strategy::Trace);
pub(super) const WRAPPED_POCKET: Capabilities = library(Strategy::WrappedPocket);
pub(super) const WRAPPED_TRACE: Capabilities = library(Strategy::WrappedTrace);
pub(super) const ROTARY_ROUGH: Capabilities = library(Strategy::RotaryRough);
pub(super) const ROTARY_FINISH: Capabilities = library(Strategy::RotaryFinish);

pub(super) const UNMAPPED: Capabilities = Capabilities {
    library: None,
    supported: &[],
};

// Planar adapters cut along the setup axis or at a locked index.
pub(super) const PLANAR_FIXED: &[Cell] = &[
    (Plane, Fixed, Xyz),
    (Plane, Fixed, XyzaTable),
    (Plane, Fixed, XyzacTableTable),
    (Tilted, Fixed, XyzaTable),
    (Tilted, Fixed, XyzacTableTable),
];

// Adapters that resolve their frame from the physical setup keep its axis.
pub(super) const SETUP_FIXED: &[Cell] = &[
    (Plane, Fixed, Xyz),
    (Plane, Fixed, XyzaTable),
    (Plane, Fixed, XyzacTableTable),
];

// The app uses the solved wall rulings even when the coupon is vertical.
pub(super) const SWARF_APP: &[Cell] = &[
    (Plane, SolverOwned, Xyz),
    (Plane, SolverOwned, XyzaTable),
    (Plane, SolverOwned, XyzacTableTable),
];

pub(super) const WRAPPED_SOLVER: &[Cell] = &[
    (Cylinder, SolverOwned, XyzaTable),
    (Cylinder, SolverOwned, XyzacTableTable),
];

pub(super) const ROTARY_FINISH_APP: &[Cell] = &[
    (Cylinder, Radial, XyzaTable),
    (Cylinder, Radial, XyzacTableTable),
];
