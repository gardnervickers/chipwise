//! The requested residue is a predicate over the selected surface and stock.
//! Its connected components and accessible strokes are generation results.

use chipwise_camcore::select::Selection;
use chipwise_geom::Aabb2;
pub use chipwise_ops_surface::rest::{FinishPattern, ReferenceTool, RestSettings, RestSource};
use serde::{Deserialize, Serialize};

use crate::engine::OperationFrame;

/// A bounded operation in the fixed tool chart, before residual sampling.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RestIntent {
    pub frame: OperationFrame,
    pub domain: Aabb2,
    pub selection: Selection,
    pub floor_z: f64,
    /// The source, excess threshold, final allowance, volume and overlap are
    /// distinct. A reference envelope is still intersected with live stock.
    pub settings: RestSettings,
    pub stepover_mm: f64,
    pub mode: RestMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestMode {
    Rough {
        stepdown_mm: f64,
    },
    Finish {
        pattern: FinishPattern,
        stepdown_mm: f64,
        angle_rad: f64,
    },
    Pencil {
        offset_passes: u32,
    },
}
