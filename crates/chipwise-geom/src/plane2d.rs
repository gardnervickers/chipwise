//! Line and circular-arc geometry in an oriented Euclidean chart.

use crate::GeomError;
use crate::tolerance::{ToleranceInputError, ToleranceStage, ToleranceUse};
use serde::{Deserialize, Serialize};

mod boolean;
mod constructed;
mod contour;
mod edges;
mod envelope;
pub mod fit;
mod index;
pub use index::BoundsIndex;
mod kernel;
mod leads;
pub mod medial;
mod offset;
mod path;
mod profile;
mod region;
mod section;
mod tabs;
mod triangulate;
pub use triangulate::{triangulate_polygon, triangulate_with_interior};

pub use boolean::{Boolean2, BooleanOp};
pub use contour::{Contour2, Flattened2, Seg2};
pub use edges::{
    ClassifiedEdge2, ContourClassifier, EdgeKind, StockBandWidth, classify_open_contour,
    classify_open_edges, stock_band_width,
};
pub use leads::{
    LeadBoundarySide, LeadCandidate, LeadConstraint, LeadEnd, LeadGeometry, LeadLine,
    LeadRejection, LeadRejectionReason, LeadRequest, LeadResult, lead_at,
};
pub use offset::{Offset2, OffsetOptions, OffsetSide};
pub use profile::{
    ProfileBoundary, ProfileOffset, ProfileOffsetRequest, ProfileSide, ProfileTopology,
};
pub use region::{Component2, Containment, Region2};
pub use section::{SectionOptions, region_from_section, section_region};
pub use tabs::{
    TabDepthKnot, TabDepthProfile, TabInterval, TabOptions, TabPlacement, TabPlan, TabShape,
    plan_tabs, tab_positions_on_path,
};

/// A 2D geometry input or construction failure.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Plane2dError {
    /// An invalid geometric quantity.
    Geometry(GeomError),
    /// Contours have invalid or ambiguous topology.
    Topology(&'static str),
    /// A backend could not produce a valid result.
    Kernel(&'static str),
    /// Geometry falls below numerical resolution or exceeds supported limits.
    Resolution(&'static str),
    /// A particular tab site could not be placed.
    TabSite {
        /// One-based number in the requested placement order.
        number: usize,
        /// Position in the input plane, if available.
        point: Option<crate::Point2>,
        /// Reason the site cannot be used.
        reason: String,
    },
}

impl From<GeomError> for Plane2dError {
    fn from(error: GeomError) -> Self {
        Self::Geometry(error)
    }
}

impl std::fmt::Display for Plane2dError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Geometry(error) => error.fmt(f),
            Self::Topology(detail) => write!(f, "invalid planar topology: {detail}"),
            Self::Kernel(detail) => write!(f, "planar construction failed: {detail}"),
            Self::Resolution(detail) => write!(f, "planar resolution: {detail}"),
            Self::TabSite { number, reason, .. } => write!(f, "Tab {number}: {reason}"),
        }
    }
}

impl std::error::Error for Plane2dError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Geometry(error) => Some(error),
            _ => None,
        }
    }
}

/// Result of a planar geometry operation.
pub type Result<T> = std::result::Result<T, Plane2dError>;

/// Engineering error accounting in millimetres for planar constructions.
///
/// Fields accumulate across sequential operations. Topology near the resolution
/// limit can change even when all three values are small.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approximation {
    /// Curve tessellation, including rounded joins when polygonal.
    pub chord_error_mm: f64,
    /// The integer kernel grid spacing.
    pub quantization_grid_mm: f64,
    /// Displacement from fitting, cleanup, or endpoint reconciliation.
    pub normalization_error_mm: f64,
}

impl Approximation {
    /// The largest contribution, for recording in a single stage.
    pub fn max_error_mm(self) -> f64 {
        self.chord_error_mm
            .max(self.quantization_grid_mm)
            .max(self.normalization_error_mm)
    }

    /// Sum of contributions for geometric comparisons. Four grid steps
    /// reserve for rounding on both sides of integer clipping and offsetting.
    pub fn total_error_mm(self) -> f64 {
        self.chord_error_mm + 4.0 * self.quantization_grid_mm + self.normalization_error_mm
    }

    /// Records the largest contribution in the caller's selected stage.
    pub fn record(
        self,
        usage: &mut ToleranceUse,
        stage: ToleranceStage,
    ) -> std::result::Result<(), ToleranceInputError> {
        for deviation in [
            self.chord_error_mm,
            self.quantization_grid_mm,
            self.normalization_error_mm,
        ] {
            if !deviation.is_finite() || deviation < 0.0 {
                return Err(ToleranceInputError::InvalidDeviation(stage, deviation));
            }
        }
        usage.record(stage, self.max_error_mm())
    }

    fn valid(self) -> bool {
        [
            self.chord_error_mm,
            self.quantization_grid_mm,
            self.normalization_error_mm,
        ]
        .into_iter()
        .all(|v| v.is_finite() && v >= 0.0)
            && self.total_error_mm().is_finite()
    }

    fn max(self, other: Self) -> Self {
        Self {
            chord_error_mm: self.chord_error_mm.max(other.chord_error_mm),
            quantization_grid_mm: self.quantization_grid_mm.max(other.quantization_grid_mm),
            normalization_error_mm: self
                .normalization_error_mm
                .max(other.normalization_error_mm),
        }
    }
}

fn check_tolerance(tol: f64) -> Result<()> {
    if tol.is_finite() && tol >= 0.0 {
        Ok(())
    } else {
        Err(GeomError::OutOfRange {
            what: "planar tolerance",
            value: tol,
            min: 0.0,
            max: f64::MAX,
        }
        .into())
    }
}

// Transient bulge representation for the ported construction guards.
#[derive(Clone, Debug, PartialEq)]
struct Boundary {
    vertices: Vec<[f64; 3]>,
}

#[derive(Clone, Debug, PartialEq)]
struct Component {
    outer: Boundary,
    holes: Vec<Boundary>,
}
