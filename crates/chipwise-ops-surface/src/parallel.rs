//! Chart-space raster finishing with adaptive contact in the camcore pipeline.

use chipwise_camcore::select::Selection;
use chipwise_camcore::{
    pattern::{
        DirectionHint, GuideFootprint, LineDirection, ParallelLines, Pass, Pattern, PatternCtx,
        SchedulingConstraints,
    },
    pipeline::{OpInput, PlanEnv, PlanError, PlanErrorKind, Stage},
};
use chipwise_geom::{TriMesh, Unit2, plane2d::Region2};

use crate::crest::{Crest, Family};

/// Travel direction relative to the next row, viewed from the spindle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CuttingDirection {
    /// Travel with the next row on the right, for a clockwise spindle.
    Climb,
    /// Travel with the next row on the left, for a clockwise spindle.
    Conventional,
    /// Alternate travel on successive rows.
    Zigzag,
}

/// Raster finishing pattern for an [operation input](chipwise_camcore::pipeline::OpInput).
///
/// Supply a chart with a uniform metric at the guide depth and a region or
/// chart domain. The input depth is the search floor, below the desired
/// contacts. The pattern emits chart guides. Camcore places the cutter,
/// certifies the cutting chords, applies the operation's axis policy and
/// links the passes. Attach an operation Selection to limit the resolved
/// contact by face, slope, or height. Use chart-normal projection to keep the search
/// lines fixed as the tool tilts, and as-given linking to preserve row order.
pub struct ParallelFinish {
    /// Raster angle from the first chart coordinate toward the second, in radians.
    pub angle: f64,
    /// Row separation, in part-frame mm at the guide depth.
    pub stepover: f64,
    /// Travel direction relative to the next row.
    pub direction: CuttingDirection,
}

impl Pattern for ParallelFinish {
    fn contact_domain(&self) -> Option<&chipwise_camcore::select::ContactDomain> {
        Some(chipwise_camcore::select::ContactDomain::mesh())
    }

    fn guide_footprint(&self) -> GuideFootprint {
        GuideFootprint::Contact
    }

    fn requires_containment_overlap(&self) -> bool {
        true
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.rows(ctx, None, None)
    }
}

struct CrestRows<'a> {
    raster: &'a ParallelFinish,
    crest: Crest<'a>,
}

impl Pattern for CrestRows<'_> {
    fn generate_on(
        &self,
        ctx: &PatternCtx<'_>,
        _: &[chipwise_geom::plane2d::Contour2],
    ) -> Result<Vec<Pass>, PlanError> {
        Err(crate::crest::boundary_only(ctx))
    }

    fn generate_scene_poses(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        _env: &PlanEnv<'_>,
        _scheduling: Option<SchedulingConstraints>,
    ) -> Option<Result<Vec<Pass>, PlanError>> {
        crate::crest::check_job(ctx, job, self.crest.allowance_mm)
            .err()
            .map(Err)
    }

    fn contact_domain(&self) -> Option<&chipwise_camcore::select::ContactDomain> {
        self.raster.contact_domain()
    }

    fn guide_footprint(&self) -> GuideFootprint {
        self.raster.guide_footprint()
    }

    fn requires_containment_overlap(&self) -> bool {
        self.raster.requires_containment_overlap()
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.raster.rows(ctx, Some(&self.crest), None)
    }

    fn generate_selected(
        &self,
        ctx: &PatternCtx<'_>,
        selection: &Selection,
        _region: Option<&Region2>,
    ) -> Result<Vec<Pass>, PlanError> {
        self.raster.rows(ctx, Some(&self.crest), Some(selection))
    }
}

impl ParallelFinish {
    /// Adapt the pitch of fixed-axis ball passes to a geometric crest target
    /// in mm. Supply the contact mesh and normal allowance used by the locator,
    /// and a fixed tool axis normal to the plane chart. Stepover remains a cap.
    /// This predicts spacing. Use [`crate::ridge::RidgeProbe::survey_crest`]
    /// on the linked cuts for sampled evidence of the remaining crest.
    pub fn with_crest<'a>(
        &'a self,
        mesh: &'a TriMesh,
        allowance_mm: f64,
        target_mm: f64,
    ) -> impl Pattern + 'a {
        CrestRows {
            raster: self,
            crest: Crest {
                mesh,
                allowance_mm,
                target_mm,
            },
        }
    }

    fn rows(
        &self,
        ctx: &PatternCtx<'_>,
        crest: Option<&Crest<'_>>,
        selection: Option<&Selection>,
    ) -> Result<Vec<Pass>, PlanError> {
        let invalid = |message| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                message,
            )
        };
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
        .generate_rows(ctx, |origin, across, width| {
            crest
                .map(|goal| {
                    goal.schedule(
                        ctx,
                        selection,
                        Family::Rows { origin, across },
                        [-0.5 * width, 0.5 * width],
                        self.stepover,
                    )
                })
                .transpose()
        })?;

        if self.direction == CuttingDirection::Zigzag {
            return Ok(passes);
        }
        passes
            .into_iter()
            .map(|pass| {
                let Pass::Chart {
                    mut info,
                    mut path,
                    projection,
                } = pass
                else {
                    return Ok(pass);
                };
                let chart_error = |error: chipwise_geom::GeomError| {
                    PlanError::new(
                        ctx.op,
                        Stage::Chart,
                        None,
                        PlanErrorKind::InvalidInput,
                        error.to_string(),
                    )
                };
                let q = path.segments[0]
                    .from()
                    .midpoint(path.segments[path.segments.len() - 1].to());
                let u = ctx
                    .chart
                    .lift_tangent(q, info.depth, Unit2::X)
                    .map_err(chart_error)?;
                let v = ctx
                    .chart
                    .lift_tangent(q, info.depth, Unit2::Y)
                    .map_err(chart_error)?;
                let axis = ctx.chart.nominal_axis(q, info.depth).map_err(chart_error)?;
                let orientation = u.get().cross(v.get()).dot(axis.get());
                if !orientation.is_finite() || orientation.abs() <= 1e-12 {
                    return Err(invalid(
                        "The chart tangents must define a travel plane around the tool axis.",
                    ));
                }
                let reverse = (self.direction == CuttingDirection::Climb) == (orientation > 0.0);
                if reverse {
                    info.direction = DirectionHint::Reverse;
                    path.segments.reverse();
                    for segment in &mut path.segments {
                        *segment = segment.reversed();
                    }
                }
                Ok(Pass::Chart {
                    info,
                    path,
                    projection,
                })
            })
            .collect()
    }
}
