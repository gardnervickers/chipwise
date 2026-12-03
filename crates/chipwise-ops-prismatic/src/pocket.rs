//! Pocket clearing through the same stock-aware adaptive engine.
//!
//! Pockets use the adaptive kernel because a fixed offset spacing bounds the
//! load only on straight parallel passes. Islands and rest material change
//! the actual load. The final wall trace is shared with adaptive roughing.

use chipwise_camcore::{
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::PlanError,
};

use crate::adaptive::{Adaptive, LevelFamily, RoughingParams};

/// Pocket clearing with a finishing offset, islands and open edges.
pub struct Pocket<'a> {
    /// Programmed geometry and load limits.
    pub params: RoughingParams,
    /// Source of the oriented stock sections.
    pub levels: &'a dyn LevelFamily,
    /// Cutting feed, in mm/min.
    pub feed_mm_min: f64,
    /// Ramp feed, in mm/min.
    pub entry_feed_mm_min: f64,
    /// Helix and contour ramp incline from the level plane, in radians.
    pub ramp_angle: f64,
}

impl Pattern for Pocket<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Adaptive {
            params: self.params,
            levels: self.levels,
            feed_mm_min: self.feed_mm_min,
            entry_feed_mm_min: self.entry_feed_mm_min,
            ramp_angle: self.ramp_angle,
        }
        .generate(ctx)
    }
}
