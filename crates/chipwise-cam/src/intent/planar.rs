//! Planar work in the operation chart. The setup stock top is a datum.
//! Where a strategy cuts from the incoming surface, its generator measures
//! that surface on the carried stock to schedule layers and clear entries.

use crate::{GeometryChain, engine::OperationFrame};
use chipwise_camcore::select::Selection;
use chipwise_geom::{FaceId, Point3};
pub use chipwise_ops_prismatic::floor::{FloorOpeningMode, FloorPlane};
use chipwise_ops_prismatic::{facing::CutDirection, floor::FloorDirection, slot::Slot};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Directed STEP picks supporting the objective. A complete face wire
/// identifies a source without imposing an extra lateral cutter limit.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanarSources {
    /// Guides or trimming wires, including open ends and traversal.
    pub resolved_chains: Vec<GeometryChain>,
    /// Stock outlines when the author supplies a separate outer boundary.
    pub resolved_stock_chains: Vec<GeometryChain>,
}

/// Face incoming stock down to one level. Higher part material is protected.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FacingIntent {
    /// Maps chart coordinates to the part.
    pub frame: OperationFrame,
    /// Source chains, separate from the resolved cutting footprint.
    pub sources: PlanarSources,
    /// Setup blank top, before preceding cuts.
    pub stock_top_z: f64,
    /// Modeled level when supplied by a face or the facing template.
    pub nominal_floor_z: Option<f64>,
    /// Minimum axial stock requested over the face.
    pub floor_allowance_mm: f64,
    /// Effective stop, already including allowance and any shallower depth limit.
    pub cut_z: f64,
    /// Picked faces supplying seeds. Their edges do not by themselves trim rows.
    pub faces: Vec<FaceId>,
    /// Part-space points selecting connected stock beside raised material.
    pub stand_off: Vec<Point3>,
    /// Optional explicit footprint including cutter containment and exclusions.
    pub selection: Option<Selection>,
    /// Sense on one-way rows and guard boundaries.
    pub direction: CutDirection,
}

pub use crate::region::Span as TrimUse;

/// A width decision for an unobstructed floor aperture. References are
/// local to the bound placed model. The source contour is in the floor
/// chart, prior to any separate tool containment or clearance tests.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpeningWidth {
    pub rim: Vec<TrimUse>,
    pub contour: chipwise_geom::Contour2,
    pub maximum_mm: f64,
    pub diameter_bounds_mm: [f64; 2],
}

impl OpeningWidth {
    pub fn qualifies(&self) -> bool {
        self.diameter_bounds_mm[1] <= self.maximum_mm
    }
}

/// Finish selected horizontal surfaces, with an independent offset at walls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloorIntent {
    /// Maps chart coordinates to the part.
    pub frame: OperationFrame,
    /// Source chains, separate from the resolved cutting footprint.
    pub sources: PlanarSources,
    /// Source faces, lateral containment, exclusions and inclusive tip height limits.
    pub selection: Selection,
    /// For detection by height, the requested level before snapping to a flat.
    pub detect_z: Option<f64>,
    /// Matching planes before the selection's tip height filter, highest first.
    pub planes: Arc<[FloorPlane]>,
    /// Assumed thickness to remove, capped by the finishing stepdown. The
    /// chain checks actual stock independently.
    pub incoming_skin_mm: f64,
    /// Stock left on the modeled floor.
    pub floor_allowance_mm: f64,
    /// Stock left against walls and islands.
    pub wall_allowance_mm: f64,
    /// The operation's policy for qualifying enclosed openings.
    #[serde(default)]
    pub opening_mode: FloorOpeningMode,
    /// Real bottom faces added by the opening policy. The authored picks
    /// remain separate in the operation input.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opening_floor_faces: Vec<FaceId>,
    /// Native width decisions, including rejected mouths.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opening_widths: Vec<OpeningWidth>,
    /// Request boundary coverage in addition to interior strokes.
    pub boundary_cleanup: bool,
    /// Direction relative to retained material.
    pub direction: FloorDirection,
}

/// Constant-width slots in source order, each with its own rim and bottom.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlotIntent {
    /// Maps chart coordinates to the part.
    pub frame: OperationFrame,
    /// Source chains, separate from the resolved cutting footprint.
    pub sources: PlanarSources,
    /// Setup blank top, before preceding cuts.
    pub stock_top_z: f64,
    /// Common depth limit before applying each slot's own bottom.
    pub requested_floor_z: Option<f64>,
    /// Only an authored limit may extend past a known through exit.
    pub explicit_bottom: bool,
    /// Material reserved temporarily for cleanup on each layer.
    pub rough_wall_allowance_mm: f64,
    /// Final stock on walls and closed ends, excluding mesh reserve.
    pub wall_allowance_mm: f64,
    /// Final stock above each selected bottom.
    pub floor_allowance_mm: f64,
    /// Resolved slots to open.
    pub slots: Vec<SlotRegionIntent>,
}

/// One continuous slot. All dimensions are in the operation chart.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlotRegionIntent {
    /// Source feature identifiers when supplied.
    pub features: Vec<String>,
    /// Supporting face picks in source order.
    pub faces: Vec<FaceId>,
    /// Endpoints, end conditions, width, local rim and selected lower
    /// surface (after applying the limit, before floor allowance).
    pub slot: Slot,
    /// Directed slot axis, including seam and orientation. Absent for straight keyways.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide: Option<chipwise_geom::plane2d::Contour2>,
    /// Local modeled bottom or exit, before applying the limit.
    pub nominal_floor_z: f64,
    /// Whether the modeled bottom is known to be a through exit.
    pub through: bool,
    /// Additional radial protection for tessellated walls.
    pub mesh_reserve_mm: f64,
}

impl SlotIntent {
    /// Programmed tip height, including final floor stock.
    pub fn cut_z(&self, region: &SlotRegionIntent) -> f64 {
        region.slot.floor + self.floor_allowance_mm
    }
}

/// Closed section behind a lip, in operation XY. A rail uses both sides,
/// an internal groove runs outwards from the bore.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrooveAccess {
    /// The two ends are both open. Half widths are measured from the centre line.
    Rail {
        start: chipwise_geom::Point2,
        end: chipwise_geom::Point2,
        half_width: f64,
        throat: f64,
    },
    /// The head enters and exits along the centre of the known opening.
    Bore {
        center: chipwise_geom::Point2,
        radius: f64,
        aperture: f64,
    },
}

/// Prismatic side groove with independent allowances for the three cut surfaces.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GrooveIntent {
    pub frame: OperationFrame,
    pub faces: Vec<u64>,
    pub access: GrooveAccess,
    pub floor_z: f64,
    pub roof_z: f64,
    pub wall_allowance_mm: f64,
    pub floor_allowance_mm: f64,
    pub roof_allowance_mm: f64,
}
