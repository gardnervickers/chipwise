//! Profile boundaries, bevels and tip strokes in the operation chart.

use std::collections::BTreeMap;

use chipwise_camcore::select::Selection;
use chipwise_geom::{Point2, Point3, Polyline2};
use chipwise_ops_prismatic::{
    chamfer::Edge,
    contour::{Boundary, Compensation, Direction, Tabs},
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

/// Nominal guides, before cutter compensation, seam choice or pass scheduling.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProfileIntent {
    /// Per-guide axial limits and clearance when the selected contours follow model walls.
    /// The scalar depths below summarize the deepest cut across these bands.
    pub walls: Option<super::WallIntent>,
    pub frame: OperationFrame,
    pub sources: CurveSources,
    /// Connected runs in source order. Inside is left on an open guide.
    /// Signed chain offsets are already present in these boundaries.
    pub boundaries: Vec<Boundary>,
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
    /// Width and height at the blank bottom, before compensating for
    /// breakthrough. Seam clearance comes from the generated leads.
    pub tabs: Option<Tabs>,
    /// Tangent distances before and after each open guide, in pick order.
    pub start_extension_mm: f64,
    pub end_extension_mm: f64,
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

/// Planar engraving at tip depth, with independent, ordered strokes.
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
    /// A part-space pick overrides a relative depth.
    Point {
        part_point: Point3,
    },
}
