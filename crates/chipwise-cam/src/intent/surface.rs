//! Surface and flank contact objectives. Selections keep face identity, chart
//! boundaries, part-frame keep-outs and any slope and height limits together.

use chipwise_camcore::select::Selection;
use chipwise_geom::Aabb2;
use chipwise_ops_multiaxis::swarf::{SwarfInput, SwarfOptions};
use chipwise_ops_surface::{parallel::CuttingDirection, scallop::Source, steep_shallow::Bands};
use serde::{Deserialize, Serialize};

use crate::engine::OperationFrame;

/// A fixed-axis finish on a potentially nonplanar surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SurfaceIntent {
    pub frame: OperationFrame,
    /// Projected part bounds for searching for contacts, before containment.
    pub domain: Aabb2,
    /// Chart Z search floor. Contact height limits live in the selection.
    pub floor_z: f64,
    /// Stock requested along the surface normal.
    pub normal_offset_mm: f64,
    pub finish_tolerance_mm: f64,
    pub finish: SurfaceFinish,
}

/// Selected contacts and spacing objectives before sampling, trimming or linking.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceFinish {
    Parallel {
        selection: Selection,
        rows: ParallelRows,
    },
    Waterline {
        selection: Selection,
        levels: WaterlineLevels,
    },
    SteepShallow {
        /// Already intersected with the selected slope range. An empty band
        /// has no spacing objective and requires no settings for that pass.
        bands: Box<Bands<Selection>>,
        steep: Option<WaterlineLevels>,
        shallow: Option<ParallelRows>,
    },
    Scallop {
        selection: Selection,
        /// Nominal requested crest height. Trials may adjust guide spacing.
        cusp_mm: f64,
        /// Inside-out seeds are in the part frame.
        source: Source,
        spiral: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParallelRows {
    pub angle_rad: f64,
    pub stepover_mm: f64,
    pub direction: CuttingDirection,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaterlineLevels {
    pub stepdown_mm: f64,
    pub flat_stepover_mm: f64,
}

/// Flank contact between part-frame guides or on selected ruled faces.
/// The setup axis orients the rulings. Tool poses may vary along them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SwarfIntent {
    pub frame: OperationFrame,
    pub selection: Selection,
    pub source: SwarfInput,
    pub radial_offset_mm: f64,
    /// Includes the axial stop relative to each lower edge, ruling tolerance,
    /// maximum fanning and tilt and the cutting direction.
    pub options: SwarfOptions,
}
