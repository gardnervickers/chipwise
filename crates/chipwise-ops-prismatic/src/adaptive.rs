//! Stock-aware incremental roughing on a family of chart levels.

mod entry;
mod levels;
mod raster;
mod traversal;

pub use levels::{AdaptiveSection, LevelFamily, PlanarLevels, RoughingLevel};

use std::f64::consts::PI;

use chipwise_camcore::{
    link::LinkOptions,
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_cutter::CutterShape;
use rayon::prelude::*;

use crate::facing::CutDirection;

const LEVELS_PER_BATCH: usize = 4;

/// Dimensions and cutting limits of a roughing operation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoughingParams {
    /// Programmed floor in chart millimetres, before bottom allowance.
    pub floor: f64,
    /// Maximum depth removed by a level.
    pub stepdown: f64,
    /// Maximum side step in millimetres.
    pub stepover: f64,
    /// Material reserved radially at the part.
    pub radial_allowance: f64,
    /// Material reserved axially on the floor.
    pub bottom_allowance: f64,
    /// Maximum engagement on the leading cutter semicircle, in radians.
    pub max_engagement: f64,
    /// Preferred cutting sense for a clockwise spindle.
    pub cut_direction: CutDirection,
}

/// Incremental stock-aware clearing. The level family supplies the stock
/// section, protected envelope and tool-axis lift. Sections and lifts can be
/// evaluated concurrently against the same committed stock.
pub struct Adaptive<'a> {
    /// Programmed geometry and load limits.
    pub params: RoughingParams,
    /// Source of the oriented stock sections.
    pub levels: &'a dyn LevelFamily,
    /// Cutting feed, in mm/min.
    pub feed_mm_min: f64,
    /// Ramp feed, in mm/min.
    pub entry_feed_mm_min: f64,
}

/// The pattern supplies its own fitted entries. The shared linker certifies
/// access, withdrawals, and connections between continuous passes.
pub fn link_options() -> LinkOptions {
    LinkOptions {
        entry: Vec::new(),
        stock_margin: 0.0,
        ..Default::default()
    }
}

impl Pattern for Adaptive<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let params = self.params;
        if ctx.chart.period().is_some() || !ctx.chart.uniform_metric() {
            return Err(error(
                ctx,
                PlanErrorKind::InvalidInput,
                "Roughing currently needs a planar level family.",
            ));
        }
        let cutter = ctx.cutter;
        let radius = cutter.profile().max_radius();
        if !matches!(cutter.shape(), CutterShape::Flat { .. }) {
            return Err(error(
                ctx,
                PlanErrorKind::InvalidInput,
                "Select a flat end mill for planar roughing.",
            ));
        }
        if !(params.floor.is_finite()
            && positive(params.stepdown)
            && positive(params.stepover)
            && params.stepover <= 2.0 * radius
            && params.radial_allowance.is_finite()
            && params.radial_allowance >= 0.0
            && params.bottom_allowance.is_finite()
            && params.bottom_allowance >= 0.0
            && positive(params.max_engagement)
            && params.max_engagement <= PI
            && positive(self.feed_mm_min)
            && positive(self.entry_feed_mm_min))
        {
            return Err(error(
                ctx,
                PlanErrorKind::InvalidInput,
                "Supply a finite floor, nonnegative allowances, positive feeds, stepdown and stepover, and engagement of at most 180 degrees.",
            ));
        }

        let schedule = self.levels.levels(ctx, &params)?;
        let Some(first) = schedule.first() else {
            return Err(error(
                ctx,
                PlanErrorKind::RegionEmpty,
                "No incoming stock remains above the roughing floor.",
            ));
        };
        let top = first.top;
        let mut passes = Vec::new();
        // Each level reads the same committed incoming stock and owns its
        // raster. Bound concurrent scratch and keep error and pass order
        // independent of the number of workers.
        for batch in schedule.chunks(LEVELS_PER_BATCH) {
            let results: Vec<_> = batch
                .par_iter()
                .map(|&level| self.generate_level(ctx, level, top))
                .collect();
            for result in results {
                for mut pass in result? {
                    let id = u32::try_from(passes.len()).map_err(|err| {
                        error(ctx, PlanErrorKind::ToleranceNotAchievable, err.to_string())
                    })?;
                    match &mut pass {
                        Pass::Chart { info, .. }
                        | Pass::Guide { info, .. }
                        | Pass::Poses { info, .. } => info.id = id,
                    }
                    passes.push(pass);
                }
            }
        }
        if passes.is_empty() {
            return Err(error(
                ctx,
                PlanErrorKind::RegionEmpty,
                "The incoming stock and retained part leave no usable roughing passes.",
            ));
        }
        Ok(passes)
    }
}

impl Adaptive<'_> {
    fn generate_level(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        top: f64,
    ) -> Result<Vec<Pass>, PlanError> {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        if level.top - level.depth > ctx.cutter.flute_length() + ctx.tolerance.total() {
            return Err(error(
                ctx,
                PlanErrorKind::InvalidInput,
                "A roughing level exceeds the usable flute length. Reduce the stepdown.",
            ));
        }
        let section = self.levels.section(ctx, level, &self.params)?;
        let mut passes = Vec::new();
        if !section.removable.components().is_empty() {
            traversal::clear_level(self, ctx, level, top, &section, &mut passes)?;
        }
        Ok(passes)
    }
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn error(ctx: &PatternCtx<'_>, kind: PlanErrorKind, message: impl Into<String>) -> PlanError {
    PlanError::new(ctx.op, Stage::Pattern, None, kind, message)
}
