//! Stock sections and roughing levels on a family of chart levels.

mod levels;
mod refinement;

pub use levels::{
    AdaptiveSection, LevelFamily, PlanarBore, PlanarFloor, PlanarLevels, RoughingLevel, air_margin,
    standing_above, stock_section,
};
pub use refinement::{RefinedSection, RefinementKind, refined_sections};

use std::f64::consts::PI;

use chipwise_camcore::{
    link::LinkOptions,
    pattern::PatternCtx,
    pipeline::{PlanError, PlanErrorKind, Stage},
};

use crate::facing::CutDirection;

/// Inclusive axial level limit for one operation, including floors,
/// cavity refinements and fine step-ups.
pub const MAX_LEVELS: usize = 10_000;

/// Default helix and contour ramp incline, 3 degrees.
pub const DEFAULT_RAMP_ANGLE: f64 = PI / 60.0;

/// A floor-specific lack of cutter access. Upper roughing levels may still run.
pub const UNREACHABLE_PICKED_FLOOR: &str = "The selected tool cannot reach the picked roughing floor with the programmed allowances. Select a smaller tool or adjust the allowances.";

/// Dimensions and cutting limits of a roughing operation.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RoughingParams {
    /// Programmed floor in chart millimetres, before bottom allowance.
    pub floor: f64,
    /// Maximum depth removed by a level.
    pub stepdown: f64,
    /// Maximum side step in millimetres.
    pub stepover: f64,
    /// Material reserved radially at the part.
    pub radial_allowance: f64,
    /// Programmed axial stock allowance.
    pub bottom_allowance: f64,
    /// Clearance required over a modeled shelf. A depth limit in an
    /// opening has no surface for the cutter to stay clear of.
    pub min_floor_clearance: f64,
    /// Maximum engagement on the leading cutter semicircle, in radians.
    pub max_engagement: f64,
    /// Required side-cutting sense for a clockwise spindle.
    pub cut_direction: CutDirection,
}

impl RoughingParams {
    /// Material reserved above an actual planar face in the cutting chart.
    pub fn floor_allowance(&self) -> f64 {
        self.bottom_allowance.max(self.min_floor_clearance)
    }

    /// A shallower operation limit keeps its own programmed allowance.
    pub fn floor_stop(&self, face_z: f64) -> f64 {
        (face_z + self.floor_allowance()).max(self.floor + self.bottom_allowance)
    }
}

/// The pattern supplies its own fitted entries. The shared linker certifies
/// access, withdrawals, and connections between continuous passes. Clearing
/// never withdraws periodically to clear chips.
pub fn link_options() -> LinkOptions {
    LinkOptions {
        entry: chipwise_camcore::link::EntryOptions {
            styles: Vec::new(),
            ..Default::default()
        },
        stock: chipwise_camcore::link::StockOptions {
            margin: 0.0,
            ..Default::default()
        },
        transfers: chipwise_camcore::link::TransferOptions {
            // Local lifts transfer clear of the stock top, which can be a
            // finished face when no top allowance remains (#53).
            min_lift_stock_gap: 1.0,
            rapid_air_links: true,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn error(ctx: &PatternCtx<'_>, kind: PlanErrorKind, message: impl Into<String>) -> PlanError {
    PlanError::new(ctx.op, Stage::Pattern, None, kind, message)
}
