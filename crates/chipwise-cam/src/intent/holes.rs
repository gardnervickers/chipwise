//! Hole locations, selected depth references and final cutting dimensions.

use crate::engine::OperationFrame;
use chipwise_geom::FaceId;
pub use chipwise_ops_prismatic::holes::{HoleKind, ResolvedHole, ResolvedHoles};
use serde::{Deserialize, Serialize};

/// The geometry and depth rule bound to a selected group. A counterbore
/// uses the enlargement's mouth and seat even if it shares a pilot ID.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleIntent {
    /// Coordinates of all signed heights below. Mouths and axes are in the part.
    pub frame: OperationFrame,
    pub cuts: std::sync::Arc<ResolvedHoles>,
    pub(crate) references: Vec<HoleReference>,
}

impl HoleIntent {
    /// Preserve selection order regardless of cycle ordering or skipped sites.
    pub fn sites(&self) -> impl ExactSizeIterator<Item = (&HoleReference, &ResolvedHole)> {
        self.references.iter().zip(&self.cuts.sites)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleReference {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection_site: Option<crate::AxialSite>,
    pub feature: Option<String>,
    pub faces: Vec<FaceId>,
    pub mouth_z: f64,
    /// End of this modeled stage, before height overrides. A spot may lack a floor.
    pub modeled_floor_z: Option<f64>,
    /// The selected reference, before point, breakthrough or leave adjustments.
    pub bottom_z: Option<f64>,
    pub stop: HoleStop,
    /// Far side measured over the swept disk for a backed through opening.
    /// Absent if no such measurement was needed.
    pub stock_exit_z: Option<f64>,
}

/// What the height request controls. The final travel, including clearance
/// limits, backing and offsets, is in [ResolvedHole].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoleStop {
    Feature,
    SelectedFloor,
    Tip { level_z: f64 },
    TipAtBottom,
    FullDiameter { extra_mm: f64 },
    BoreThrough { extra_mm: f64 },
    Chamfer { diameter_mm: f64, offset_mm: f64 },
}
