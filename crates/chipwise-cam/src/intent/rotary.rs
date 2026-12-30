//! Cylindrical charts use continuous (axial, arc) coordinates in millimetres.
//! Arc length always uses the reference radius. A level is a signed radial
//! distance from that cylinder, positive outwards.

use crate::GeometryChain;
use chipwise_geom::{FaceId, Point3, Polyline2, Unit3, plane2d::Region2};
use chipwise_ops_rotary::wrapped::{WrapError, WrapFrame, pocket::SlotEnds};
use serde::{Deserialize, Serialize};

/// The operation's cylinder in part coordinates, independent of machine motion.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RotaryFrame {
    pub origin: Point3,
    pub axis: Unit3,
    /// Its projection perpendicular to the axis defines arc zero. Positive arc
    /// turns about the positive axis by the right-hand rule.
    pub seam: Unit3,
    pub radius_mm: f64,
}

impl RotaryFrame {
    pub(crate) fn resolved(frame: &WrapFrame, seam: Unit3) -> Self {
        Self {
            origin: frame.origin(),
            axis: frame.axis(),
            seam,
            radius_mm: frame.radius(),
        }
    }

    /// Recreate the chart without a machine, setup or stock lookup.
    pub fn wrap(&self) -> Result<WrapFrame, WrapError> {
        WrapFrame::on_cylinder(self.origin, self.axis, self.radius_mm, self.seam)
    }
}

/// The selected surfaces and the limits of the accessible band.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RotaryBandIntent {
    pub faces: Vec<FaceId>,
    pub across_axis: Vec<FaceId>,
    pub unreached: Vec<FaceId>,
    /// After offsets, before removing unreachable faces and clearing fixtures.
    pub requested_axial_mm: [f64; 2],
    /// Effective interval after reach and fixture limits.
    pub axial_mm: [f64; 2],
    /// Nearest and farthest radius of the retained faces.
    pub radial_mm: [f64; 2],
    /// Start and sweep from the seam for retained faces. None covers a turn.
    pub face_sector_rad: Option<[f64; 2]>,
    pub boundary: Option<RotaryBoundary>,
}

/// One chart branch of a machining boundary before adding periodic copies.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RotaryBoundary {
    pub chains: Vec<GeometryChain>,
    pub region: Region2,
    pub around: bool,
}

/// Rough a full turn down to the selected inner radius, protecting the
/// entire part and its allowance even where the picks span only a sector.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RotaryRoughIntent {
    pub frame: RotaryFrame,
    pub band: RotaryBandIntent,
    pub allowance_mm: f64,
}

/// Directed range of surface contact angles about the operation's rotary axis.
/// Zero points towards the spindle at setup home. A full turn is a different
/// extent. Sweep is nonzero and strictly less than one turn in magnitude.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RotarySector {
    pub start_rad: f64,
    pub sweep_rad: f64,
}

impl RotarySector {
    /// The same interval in increasing chart millimetres on a single branch.
    pub(crate) fn increasing(self, radius: f64) -> [f64; 2] {
        let start = self.start_rad + self.sweep_rad.min(0.);
        [
            start.rem_euclid(std::f64::consts::TAU) * radius,
            self.sweep_rad.abs() * radius,
        ]
    }
}

/// Finish a band of the part defined by the selected surfaces. Axial
/// zig-zag passes can also restrict cutting contact to those surfaces and
/// follow an independent boundary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RotaryFinishIntent {
    pub frame: RotaryFrame,
    pub band: RotaryBandIntent,
    /// A full turn was selected independently of the picked faces' span.
    pub full_turn_requested: bool,
    /// Independent of the face span and zigzag linking. Tangency is bounded,
    /// while the cutter body may overhang either angular edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_sector: Option<RotarySector>,
    /// Start and sweep in chart mm, excluding run-off. None is one turn.
    /// The projected boundary and the selected faces keep their own identity.
    pub sector_mm: Option<[f64; 2]>,
    /// Signed displacement of the tool axis from the rotary axis.
    pub contact_offset_mm: f64,
    pub ridge_mm: f64,
}

/// Floors share a rotary datum and cutting settings. Each owns its trims,
/// continuous branch around the seam, and level at the bottom of the cut.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WrappedPocketIntent {
    pub frame: RotaryFrame,
    pub wrap_face: Option<FaceId>,
    pub top_level_mm: f64,
    pub wall_allowance_mm: f64,
    /// Outward stock along each floor normal, including tangent end pads.
    /// Geometry in `floors` keeps its nominal levels.
    pub floor_allowance_mm: f64,
    pub floors: Vec<WrappedFloorIntent>,
}

/// How the wrapped floor was delimited. Surface trims retain their
/// own identity even when an independent limit follows the same wire.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WrappedScope {
    /// An authored area in the rotary chart.
    Chart,
    /// Selected supports. Enclosed openings may be spanned.
    Faces,
    /// The selected loops define the footprint, including holes.
    Trims,
    /// The support and an independent cutter footprint boundary.
    /// Both are before extension, intersection or cutter compensation.
    Limited {
        support: RotaryBoundary,
        limit: RotaryBoundary,
    },
    /// The separate paths lack a source binding. Keep every exclusion.
    UnresolvedTrimRole,
}

/// The effective footprint includes islands and any intersection between
/// picked floor trims and an authored boundary. Rounded ends belong to
/// the same floor as the groove they close.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WrappedFloorIntent {
    pub scope: WrappedScope,
    pub faces: Vec<FaceId>,
    pub boundary: RotaryBoundary,
    pub floor_level_mm: f64,
    pub slot_ends: Option<SlotEnds>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WrappedTraceIntent {
    pub frame: RotaryFrame,
    pub strokes: Vec<WrappedStroke>,
}

/// Each stroke starts at the reference cylinder and ends at its own level.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WrappedStroke {
    pub source: WrappedStrokeSource,
    /// Continuous arc preserves winding and direction, including seam crossings.
    pub guide: Polyline2,
    /// Radius of the authored chart or picked edge before engraving deeper.
    pub datum_radius_mm: f64,
    pub cut_level_mm: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WrappedStrokeSource {
    Chart,
    /// Directed STEP chain, including an independently picked single edge.
    Chain(GeometryChain),
}
