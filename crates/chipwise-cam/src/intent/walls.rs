//! Wall guides in the cutting plane, before cutter compensation and reach checks.

use std::collections::BTreeSet;

use chipwise_geom::{FaceId, plane2d::Region2};
use chipwise_ops_prismatic::contour::{Boundary, Direction};
use serde::{Deserialize, Serialize};

use crate::engine::OperationFrame;

/// Finish the specified wall bands. Lengths are in millimetres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WallIntent {
    /// Maps chart coordinates to the part.
    pub frame: OperationFrame,
    /// Faces selected across all regions, including bands excluded by the depth limit.
    pub faces: BTreeSet<FaceId>,
    /// One guide per selected continuous run with a nonempty axial interval.
    pub bands: Vec<WallBandIntent>,
    /// Authored chart Z limit, before clamping to each wall's own floor.
    pub requested_floor_z: Option<f64>,
    /// Distance above each selected floor at which the tool tip must stop.
    pub floor_clearance_mm: f64,
    /// Assumed radial stock to cut through. The chain checks the actual stock.
    pub incoming_radial_stock_mm: f64,
    /// Intended material left at the wall, excluding any numerical reserve.
    pub final_offset_mm: f64,
    /// Cutting sense relative to retained material.
    pub direction: Direction,
    /// Repeat the finish line at each axial level.
    pub spring_pass: bool,
}

/// A selected wall in chart coordinates. Reach checks may split this guide into passes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WallBandIntent {
    /// Ordered lines and arcs including open ends, with the side clear for cutting.
    pub boundary: Boundary,
    /// Faces supporting this guide, in source order.
    pub faces: Vec<FaceId>,
    /// Upper edge of the band.
    pub top_z: f64,
    /// The wall's own lower edge before applying a depth limit.
    pub nominal_floor_z: f64,
    /// Authored lower limit for this band, before model clearance.
    pub requested_floor_z: Option<f64>,
    /// Floor after the depth limit but before floor clearance.
    pub selected_floor_z: f64,
    /// Effective clearance for this wall, including an authored group override.
    #[serde(default)]
    pub floor_clearance_mm: f64,
    /// Deepest tip height, including the floor clearance.
    pub cut_z: f64,
    /// Additional radial protection for uncertain geometry.
    pub mesh_reserve_mm: f64,
    /// Surrounding pocket when the selected cutter needs local width checks.
    pub island_pocket: Option<Region2>,
}
