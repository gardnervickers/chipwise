//! Passing combinations from the gate's strategy matrix.

use super::{
    AxisMode::{self, Fixed, LeadLean},
    Capabilities,
    ChartKind::{self, Cylinder, Plane, Tilted},
    Machine::{self, Xyz, XyzaTable, XyzacTableTable},
};

type Cell = (ChartKind, AxisMode, Machine);

pub(super) const PLANAR_FIXED: &[Cell] = &[
    (Plane, Fixed, Xyz),
    (Plane, Fixed, XyzaTable),
    (Plane, Fixed, XyzacTableTable),
    (Tilted, Fixed, XyzaTable),
    (Tilted, Fixed, XyzacTableTable),
];

// Adapters that resolve their frame from the physical setup keep its axis.
pub(super) const SETUP_FIXED: &[Cell] = PLANAR_FIXED.split_at(3).0;

const ALL_CHARTS: &[Cell] = &[
    (Plane, Fixed, Xyz),
    (Plane, Fixed, XyzaTable),
    (Plane, Fixed, XyzacTableTable),
    (Plane, LeadLean, Xyz),
    (Plane, LeadLean, XyzaTable),
    (Plane, LeadLean, XyzacTableTable),
    (Tilted, Fixed, XyzaTable),
    (Tilted, Fixed, XyzacTableTable),
    (Tilted, LeadLean, Xyz),
    (Tilted, LeadLean, XyzaTable),
    (Tilted, LeadLean, XyzacTableTable),
    (Cylinder, Fixed, Xyz),
    (Cylinder, Fixed, XyzaTable),
    (Cylinder, Fixed, XyzacTableTable),
    (Cylinder, LeadLean, Xyz),
    (Cylinder, LeadLean, XyzaTable),
    (Cylinder, LeadLean, XyzacTableTable),
];

const SCALLOP_CELLS: &[Cell] = &[
    (Plane, Fixed, Xyz),
    (Plane, Fixed, XyzaTable),
    (Plane, Fixed, XyzacTableTable),
    (Plane, LeadLean, Xyz),
    (Plane, LeadLean, XyzacTableTable),
    (Tilted, Fixed, XyzaTable),
    (Tilted, Fixed, XyzacTableTable),
    (Tilted, LeadLean, Xyz),
    (Tilted, LeadLean, XyzacTableTable),
    (Cylinder, Fixed, Xyz),
    (Cylinder, Fixed, XyzaTable),
    (Cylinder, Fixed, XyzacTableTable),
    (Cylinder, LeadLean, Xyz),
    (Cylinder, LeadLean, XyzaTable),
];

const PLANE_ONLY: &[Cell] = ALL_CHARTS.split_at(6).0;
const PLANE_AND_TILTED: &[Cell] = ALL_CHARTS.split_at(11).0;

const fn library(row: &'static str, supported: &'static [Cell]) -> Capabilities {
    Capabilities {
        library: Some(row),
        supported,
    }
}

pub(super) const FACING: Capabilities = library("Facing", PLANAR_FIXED);
pub(super) const ADAPTIVE: Capabilities = library("Adaptive", PLANAR_FIXED);
pub(super) const PARALLEL: Capabilities = library("Parallel", ALL_CHARTS);
pub(super) const WATERLINE: Capabilities = library("Waterline", ALL_CHARTS);
pub(super) const SWARF: Capabilities = library("Swarf", PLANAR_FIXED);
pub(super) const SCALLOP: Capabilities = library("Scallop", SCALLOP_CELLS);
pub(super) const FLOOR: Capabilities = library("Floor", PLANAR_FIXED);
pub(super) const CONTOUR: Capabilities = library("Contour", ALL_CHARTS);
pub(super) const HOLES: Capabilities = library("Holes", PLANAR_FIXED);
pub(super) const WALL: Capabilities = library("Wall", PLANAR_FIXED);
pub(super) const CHAMFER: Capabilities = library("Chamfer", PLANE_ONLY);
pub(super) const REST: Capabilities = library("Rest", PLANE_AND_TILTED);
pub(super) const REST_ROUGH: Capabilities = library("RestRough", PLANE_ONLY);
pub(super) const PENCIL: Capabilities = library("Pencil", PLANAR_FIXED);
pub(super) const TRACE: Capabilities = library("Trace", PLANAR_FIXED);

// Wrapped operations plan on the cylinder about a part-carrying rotary.
pub(super) const WRAPPED_APP: &[Cell] = &[
    (Cylinder, Fixed, XyzaTable),
    (Cylinder, Fixed, XyzacTableTable),
];

pub(super) const UNMAPPED: Capabilities = Capabilities {
    library: None,
    supported: &[],
};
