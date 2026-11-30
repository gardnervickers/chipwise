//! Chart-space raster finishing with adaptive contact in the camcore pipeline.

mod slope;

use std::f64::consts::FRAC_PI_2;

use chipwise_camcore::{
    pattern::{DirectionHint, LineDirection, ParallelLines, Pass, Pattern, PatternCtx},
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_geom::{Bvh, Polyline2};

/// Travel direction relative to the next row on a right-handed chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CuttingDirection {
    /// Travel with the next row on the right, for a clockwise spindle.
    Climb,
    /// Travel with the next row on the left, for a clockwise spindle.
    Conventional,
    /// Alternate travel on successive rows.
    Zigzag,
}

/// Inclusive contact slope, measured from the chart's nominal tool axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlopeRange {
    /// Minimum slope in radians, with zero for a level surface.
    pub min: f64,
    /// Maximum slope in radians, with π/2 for a vertical surface.
    pub max: f64,
}

/// Raster finishing pattern for an [operation input](chipwise_camcore::pipeline::OpInput).
///
/// Supply a chart with a uniform metric at the guide depth and a region or
/// chart domain. The input depth is the search floor, below the desired
/// contacts. The pattern emits chart guides. Camcore places the cutter,
/// certifies the cutting chords, applies the operation's axis policy and
/// links the passes. Use the linker's as-given ordering to preserve row order.
pub struct ParallelFinish<'a> {
    /// Raster angle from the first chart coordinate toward the second, in radians.
    pub angle: f64,
    /// Row separation, in part-frame mm at the guide depth.
    pub stepover: f64,
    /// Travel direction relative to the next row.
    pub direction: CuttingDirection,
    /// Optional slope selection using sampled contact at the chart's nominal axis.
    ///
    /// Changing the axis in the pipeline can change the contact witness.
    pub slope: Option<SlopeRange>,
    /// The part BVH, required for slope selection.
    pub part: Option<&'a Bvh<'a>>,
    /// Radial stock to leave in mm. Use the same allowance as the operation.
    pub allowance: f64,
}

impl Pattern for ParallelFinish<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let invalid = |message| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                message,
            )
        };
        if !self.allowance.is_finite() || self.allowance < 0.0 {
            return Err(invalid("Supply a finite nonnegative machining allowance."));
        }
        let passes = ParallelLines {
            angle: self.angle,
            stepover: self.stepover,
            direction: if self.direction == CuttingDirection::Zigzag {
                LineDirection::Zigzag
            } else {
                LineDirection::OneWay
            },
            extend: 0.0,
        }
        .generate(ctx)?;

        let passes = if let Some(range) = self.slope {
            if !(0.0 <= range.min && range.min <= range.max && range.max <= FRAC_PI_2) {
                return Err(invalid(
                    "Supply an ordered slope range between 0 and 90 degrees.",
                ));
            }
            let part = self
                .part
                .ok_or_else(|| invalid("Slope selection requires the part BVH."))?;
            slope::clip(ctx, part, self.stepover, self.allowance, range, passes)?
        } else {
            passes
        };
        if self.direction != CuttingDirection::Climb {
            return Ok(passes);
        }
        passes
            .into_iter()
            .map(|pass| {
                let Pass::Chart { mut info, path } = pass else {
                    return Ok(pass);
                };
                info.direction = DirectionHint::Reverse;
                let path = Polyline2::new(path.points().iter().rev().copied().collect()).map_err(
                    |error| {
                        PlanError::new(
                            ctx.op,
                            Stage::Pattern,
                            None,
                            PlanErrorKind::InvalidInput,
                            error.to_string(),
                        )
                    },
                )?;
                Ok(Pass::Chart { info, path })
            })
            .collect()
    }
}
