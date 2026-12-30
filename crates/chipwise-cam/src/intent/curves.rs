//! Profile boundaries, bevels and tip strokes in the operation chart.

use std::collections::BTreeMap;

use chipwise_camcore::select::Selection;
use chipwise_geom::{Point2, Point3, Polyline2};
use chipwise_ops_prismatic::{
    chamfer::Edge,
    contour::{Boundary, Compensation, Direction, Tabs, TangentExtensions},
};
use serde::{Deserialize, Serialize};

use super::PlanarSources;
use crate::{OperationTargets, engine::OperationFrame};

/// The directed picks and feature identities from which the guides were
/// resolved. A modeled upper edge may select a different lower bevel edge.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CurveSources {
    pub guides: PlanarSources,
    pub faces: Vec<u64>,
    pub edges: Vec<String>,
    pub features: Vec<String>,
}

impl CurveSources {
    pub(crate) fn resolve(
        geometry: &serde_json::Value,
        picks: Option<&OperationTargets>,
    ) -> Result<Self, String> {
        // A picked face can expand to wires absent from the original picks.
        let guides = PlanarSources::deserialize(geometry)
            .map_err(|err| format!("Invalid curve source chains: {err}"))?;
        Ok(Self {
            guides,
            faces: picks.map(|p| p.faces.clone()).unwrap_or_default(),
            edges: picks.map(|p| p.edges.clone()).unwrap_or_default(),
            features: picks.map(|p| p.features.clone()).unwrap_or_default(),
        })
    }
}

/// Which plane of the original blank a cut must reach between bridges.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabPlane {
    /// The full bridge thickness is left above the underside of the stock.
    StockBottom,
    /// Opposing profiles each leave half the thickness on their side.
    StockCenter,
}

impl TabPlane {
    /// Always measured from the original blank in the operation's chart,
    /// even after cuts from the other side.
    pub fn level(self, bottom: f64, top: f64) -> f64 {
        match self {
            Self::StockBottom => bottom,
            Self::StockCenter => bottom.midpoint(top),
        }
    }
}

/// Holding material specified on a contour, before adjusting for the actual
/// depth of this cut or for the motion needed to enter and leave it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProfileTabs {
    pub plane: TabPlane,
    /// Height is the total retained thickness. Triangles measure their
    /// base width on the selected plane, even when cuts overlap across it.
    pub requested: Tabs,
}

impl ProfileTabs {
    /// Height of the material on this side of the reference plane.
    pub fn rise_mm(&self) -> f64 {
        match self.plane {
            TabPlane::StockBottom => self.requested.height,
            TabPlane::StockCenter => self.requested.height / 2.,
        }
    }
}

/// One directed guide and the travel attached to its own endpoints.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProfileGuide {
    /// Includes the signed guide offset, before cutter compensation.
    pub boundary: Boundary,
    /// Combined chain and operation distances. Travel never lengthens the
    /// material on which holding tabs are distributed.
    pub extensions: TangentExtensions,
}

/// Nominal guides, before cutter compensation, seam choice or pass scheduling.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProfileIntent {
    /// Per-guide axial limits and clearance when the selected contours follow model walls.
    /// The scalar depths below summarize the deepest cut across these bands.
    pub walls: Option<super::WallIntent>,
    pub frame: OperationFrame,
    pub sources: CurveSources,
    /// Connected runs in source order. Inside is left on an open guide.
    pub guides: Vec<ProfileGuide>,
    /// Setup blank limits before any predecessor cuts.
    pub stock_top_z: f64,
    pub stock_bottom_z: f64,
    /// Upper level for pass scheduling. Wall bands have their own upper limits.
    pub cut_top_z: f64,
    /// Resolved floor before breakthrough and stock allowance.
    pub nominal_floor_z: f64,
    /// A positive breakthrough references the blank bottom instead.
    pub breakthrough_mm: f64,
    pub floor_allowance_mm: f64,
    /// Effective stop including allowance.
    pub cut_z: f64,
    /// Stock remaining on compensated sides after finishing.
    pub wall_allowance_mm: f64,
    pub tabs: Option<ProfileTabs>,
    /// Minimum tool-centre distance beyond the setup blank bounds at both open ends.
    pub stock_exit_mm: f64,
    pub start_near: Option<Point2>,
    pub direction: Direction,
    pub compensation: Compensation,
    pub spring_pass: bool,
    pub overlap_mm: f64,
}

/// Bevels on directed edges with retained material on the left. Availability
/// on the incoming stock and authorization are checked during generation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChamferIntent {
    pub frame: OperationFrame,
    pub sources: CurveSources,
    /// Each edge carries its identity, supporting faces, top, draft and
    /// both legs of the modeled bevel when present.
    pub edges: Vec<Edge>,
    /// Non-level upper supports for sharp edges, in the operation chart.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub receivers: BTreeMap<String, chipwise_ops_prismatic::chamfer::Receiver>,
    pub selection: Selection,
    /// Edge ID to directed guide index and reversal after compensation.
    pub guide_edges: BTreeMap<String, (usize, bool)>,
    /// Horizontal leg on sharp edges. The selected cutting cone and wall
    /// draft determine the corresponding axial engagement.
    pub sharp_width_mm: f64,
    /// Pinned distance below the wall, or automatic cone placement.
    pub tip_offset_mm: Option<f64>,
    pub radial_allowance_mm: f64,
    pub mesh_reserve_mm: f64,
}

/// Fixed-axis engraving at tip depth, with independent, ordered strokes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TraceIntent {
    pub frame: OperationFrame,
    pub sources: CurveSources,
    pub strokes: Vec<TraceStroke>,
    /// Explicitly separate chains require a full retract between pieces.
    pub separate_chains: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TraceStroke {
    /// Source picks in order, empty for an authored polyline.
    pub edges: Vec<String>,
    /// Directed chart points, including any tangent extensions.
    pub guide: Polyline2,
    pub depth: TraceDepth,
    pub start_z: f64,
    pub cut_z: f64,
}

/// What sets the final tip height on this stroke.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraceDepth {
    /// Absolute chart floor of a template stroke.
    Floor,
    Edge {
        edge_z: f64,
        depth_mm: f64,
    },
    StockTop {
        stock_top_z: f64,
        depth_mm: f64,
    },
    /// Receiver heights paired with the XY guide in the operation chart.
    /// The tip runs depth_mm below them along minus the fixed tool axis.
    Surface {
        faces: Vec<u32>,
        surface_z: Vec<f64>,
        /// Extra stand-off from protected triangles, independent of the datum.
        mesh_reserve_mm: f64,
        depth_mm: f64,
    },
    /// A part-space pick overrides a relative depth.
    Point {
        part_point: Point3,
    },
}
