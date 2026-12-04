//! Stock-aware incremental roughing on a family of chart levels.

mod entry;
mod levels;
mod raster;
mod refinement;
mod traversal;

pub use entry::DEFAULT_RAMP_ANGLE;
pub use levels::{
    AdaptiveSection, LevelFamily, PlanarBore, PlanarFloor, PlanarLevels, RoughingLevel,
};

use std::{
    f64::consts::{FRAC_PI_2, PI},
    sync::OnceLock,
};

use chipwise_camcore::{
    link::LinkOptions,
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_cutter::CutterShape;
use rayon::prelude::*;

use crate::facing::CutDirection;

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
    /// Required side-cutting sense for a clockwise spindle.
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
    /// Helix and contour ramp incline from the level plane, in radians.
    pub ramp_angle: f64,
}

/// The pattern supplies its own fitted entries. The shared linker certifies
/// access, withdrawals, and connections between continuous passes. Clearing
/// never withdraws periodically to clear chips.
pub fn link_options() -> LinkOptions {
    LinkOptions {
        entry: Vec::new(),
        stock_margin: 0.0,
        // Local lifts transfer clear of the stock top, which can be a
        // finished face when no top allowance remains (#53).
        min_lift_stock_gap: 1.0,
        rapid_air_links: true,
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
            && positive(self.entry_feed_mm_min)
            && positive(self.ramp_angle)
            && self.ramp_angle < FRAC_PI_2)
        {
            return Err(error(
                ctx,
                PlanErrorKind::InvalidInput,
                "Supply a finite floor, nonnegative allowances, positive feeds, stepdown and stepover, engagement of at most 180 degrees, and a ramp angle below 90 degrees.",
            ));
        }

        let schedule = self.levels.levels(ctx, &params)?;
        let Some(first) = schedule.first() else {
            return Err(error(
                ctx,
                PlanErrorKind::NoMaterialRemaining,
                "No incoming stock remains above the roughing floor.",
            ));
        };
        let top = first.top;
        let generate_additional = |levels: Vec<(RoughingLevel, AdaptiveSection)>| {
            levels
                .par_iter()
                .map(|(level, section)| {
                    (
                        level.depth,
                        self.generate_level(ctx, *level, top, section, true),
                    )
                })
                .collect::<Vec<_>>()
        };
        let mut base_results: Vec<_> = schedule.iter().map(|_| None).collect();
        let base_sections: Vec<_> = schedule.iter().map(|_| OnceLock::new()).collect();
        // Start each base kernel as soon as its section is ready. Only the
        // cavity refinement needs the complete set of base sections.
        let (base, shelves) = rayon::join(
            || {
                rayon::scope_fifo(|scope| {
                    let sections: Vec<_> = schedule
                        .par_iter()
                        .zip(&base_sections)
                        .zip(&mut base_results)
                        .map(|((&level, slot), result)| {
                            let section = slot
                                .get_or_init(|| self.levels.section(ctx, level, &params))
                                .as_ref()
                                .map_err(Clone::clone)?;
                            scope.spawn_fifo(move |_| {
                                *result =
                                    Some(self.generate_level(ctx, level, top, section, false));
                            });
                            Ok(section)
                        })
                        .collect();
                    let sections: Vec<_> =
                        sections.into_iter().collect::<Result<_, PlanError>>()?;
                    let refined = if self.levels.refines_sloping_pockets() {
                        refinement::levels(ctx, self, &schedule, &sections).map(generate_additional)
                    } else {
                        Ok(Vec::new())
                    };
                    Ok::<_, PlanError>((refined, sections))
                })
            },
            || {
                self.levels
                    .floor_sections(ctx, &params, &schedule)
                    .map(generate_additional)
            },
        );
        let (refined, sections) = base?;
        // Restore depth order before consuming results and assigning pass IDs.
        let mut results: Vec<_> = schedule
            .iter()
            .zip(base_results)
            .map(|(level, result)| (level.depth, result.unwrap()))
            .collect();
        results.extend(shelves?);
        results.extend(refined?);
        results.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut passes = Vec::new();
        for (_, result) in results {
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
        if passes.is_empty() {
            if sections
                .iter()
                .all(|section| section.removable.components().is_empty())
            {
                return Err(error(
                    ctx,
                    PlanErrorKind::NoMaterialRemaining,
                    "No material remains in the roughing region at the programmed allowances.",
                ));
            }
            return Err(error(
                ctx,
                PlanErrorKind::RegionEmpty,
                if ctx.region.is_some() {
                    "No toolpath can remove remaining material in the picked roughing region with this tool and these allowances."
                } else {
                    "The incoming stock and retained part leave no usable roughing passes."
                },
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
        section: &AdaptiveSection,
        local: bool,
    ) -> Result<Vec<Pass>, PlanError> {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        if level.top - level.depth > ctx.cutter.flute_length() + ctx.tolerance.total() {
            return Err(error(
                ctx,
                PlanErrorKind::InvalidInput,
                "A roughing level exceeds the usable flute length. Reduce the stepdown.",
            ));
        }
        let mut passes = Vec::new();
        if !section.removable.components().is_empty()
            && (!local || !section.centre_domain.components().is_empty())
        {
            traversal::clear_level(self, ctx, level, top, section, local, &mut passes)?;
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
