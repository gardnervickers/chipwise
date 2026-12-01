//! Chart-oriented waterline finishing using the contact engine's level sets.

mod flats;
mod guide;
mod levels;

use std::ops::RangeInclusive;

use chipwise_camcore::{
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{PlanError, PlanErrorKind, Projection, Stage},
};
use chipwise_contact::{
    ContactError, LocateContact, LocateQuery, Locator,
    level::{LevelContact, LevelOptions, PlanarLevel, build_level_stack},
};
use chipwise_geom::{
    Aabb2, Bvh, Chart, Part, Point2, Point3, PointIn, Polyline3, Rigid, Unit2, Unit3,
    tolerance::ToleranceStage,
};
use chipwise_toolpath::{Feed, MoveKind, PoseSample};

/// Waterline pattern with an independent tool-axis policy supplied through
/// [`chipwise_camcore::pipeline::OpInput`]. The caller's chart defines the
/// origin and reference normal for the level family. Level geometry is
/// solved against the reference axis. With an independent axis policy, the
/// pipeline locates the cutter along the reference contact normals on the
/// loops and along the level axis on flat cleanup rows.
///
/// Set the operation's depth to the lowest allowed level. Select the standard
/// linker's `OrderingMode::ByRegion` for region-first, top-down ordering.
/// Use [`Self::fixed`] when the tool follows the reference axis exactly.
pub struct Waterline<'a> {
    /// Finished-part acceleration structure, shared across all levels.
    pub part: &'a Bvh<'a>,
    /// Stock to leave in mm, matching the operation's allowance.
    pub allowance: f64,
    /// Maximum axial spacing between regularly scheduled levels in mm.
    pub stepdown: f64,
    /// Detect upward-facing flat regions and finish them at their exact heights.
    pub detect_flats: bool,
    /// Largest normal deviation from the reference axis for flat detection, in radians.
    pub flat_angle_tolerance: f64,
    /// Maximum raster spacing for detected flats in mm.
    pub stepover: f64,
    /// Optional scallop height in mm. An analytic sphere with a ball cutter
    /// uses its meridional cusp envelope. Other surfaces use a local planar
    /// estimate from tessellated slopes and the cutter's rounded portion.
    pub max_scallop: Option<f64>,
    /// Optional included surface slopes relative to the reference axis, in radians.
    pub slope: Option<RangeInclusive<f64>>,
}

impl<'a> Waterline<'a> {
    /// Preserve the cutter locations returned by the level solver for a fixed
    /// tool axis aligned with the chart's reference normal. The standard
    /// framework checks clearance and performs all linking for these poses.
    /// Pass the matching fixed policy and cut feed through the operation input.
    pub fn fixed(&self, axis: Unit3, cut_feed: f64) -> FixedWaterline<'_, 'a> {
        FixedWaterline {
            waterline: self,
            axis,
            cut_feed,
            pass_limit: None,
        }
    }
}

/// Exact-height form of [`Waterline`] for a fixed reference-aligned tool axis.
pub struct FixedWaterline<'p, 'a> {
    waterline: &'p Waterline<'a>,
    axis: Unit3,
    cut_feed: f64,
    pass_limit: Option<usize>,
}

impl FixedWaterline<'_, '_> {
    /// Limit generation to an initial prefix for a planning probe.
    pub fn prefix(mut self, passes: usize) -> Self {
        self.pass_limit = Some(passes);
        self
    }
}

impl Pattern for Waterline<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.generate_passes(ctx, None)
    }
}

impl Pattern for FixedWaterline<'_, '_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.waterline.generate_passes(ctx, Some(self))
    }
}

impl Waterline<'_> {
    fn generate_passes(
        &self,
        ctx: &PatternCtx<'_>,
        fixed: Option<&FixedWaterline<'_, '_>>,
    ) -> Result<Vec<Pass>, PlanError> {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        self.validate(ctx)?;
        let mesh = self.part.mesh();
        let frame = LevelFrame::new(ctx, mesh.bounds().center())?;
        if let Some(fixed) = fixed
            && (fixed.axis.angle_to(&frame.axis) > 1e-10
                || !fixed.cut_feed.is_finite()
                || fixed.cut_feed <= 0.0)
        {
            return Err(invalid(
                ctx,
                "Supply a positive cut feed and a fixed axis aligned with the waterline reference normal.",
            ));
        }
        let budget = ctx.tolerance;
        let contact_tolerance = budget.share(ToleranceStage::Contact);
        let local: Vec<_> = mesh.vertices().iter().map(|&p| frame.local(p)).collect();
        let radius = ctx.cutter.profile().max_radius() + self.allowance;
        let domain = Aabb2::from_points(local.iter().map(|p| p.truncate()))
            .expanded(radius + 4.0 * contact_tolerance);
        let top = local.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max) + self.allowance;
        let bottom = ctx
            .depth
            .max(local.iter().map(|p| p.z).fold(f64::INFINITY, f64::min));
        let feature = radius.max(8.0 * contact_tolerance);
        let options = LevelOptions {
            initial_spacing: 0.5 * feature,
            min_feature: feature,
        };
        let flats =
            if self.detect_flats && self.slope.as_ref().is_none_or(|range| range.contains(&0.0)) {
                flats::detect(self, ctx, &frame, &local, bottom)?
            } else {
                Vec::new()
            };
        let schedule = levels::schedule(self, ctx, &frame, &flats, [bottom, top])?;
        // Small level loops can meet a positional budget with corners too
        // broad for a continuously varying lead/lean tangent. Reserve most
        // of that budget for the subsequent pose-by-pose contact solve.
        let level_budget = if fixed.is_some() {
            *budget
        } else {
            budget
                .scaled_to(budget.total() / 16.0)
                .map_err(|error| invalid(ctx, error.to_string()))?
        };
        let contact = LevelContact::new(self.part, ctx.cutter, self.allowance, &level_budget)
            .map_err(|error| contact_error(ctx, None, error))?;
        let locator = (fixed.is_none() || self.slope.is_some())
            .then(|| Locator::new(self.part, ctx.cutter, self.allowance, budget))
            .transpose()
            .map_err(|error| contact_error(ctx, None, error))?;
        let mut passes = Vec::new();
        let pass_limit = fixed.and_then(|fixed| fixed.pass_limit);
        // Check cancellation between small batches, retaining level order.
        for batch in schedule.chunks(8) {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let charts = batch
                .iter()
                .map(|level| PlanarLevel::new(&contact, frame.chart_to_part, level.height))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| contact_error(ctx, None, error))?;
            for (level, result) in
                batch
                    .iter()
                    .zip(build_level_stack(&charts, domain, &options, &level_budget))
            {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                let result = result.map_err(|error| contact_error(ctx, None, error))?;
                if let Some(spot) = result.unresolved.first() {
                    return Err(PlanError::new(
                        ctx.op,
                        Stage::Contact,
                        Some(frame.point(spot.bounds.center(), level.height)),
                        PlanErrorKind::ToleranceNotAchievable,
                        format!(
                            "Could not certify the waterline boundary at {:.6} mm ({:?}).",
                            level.height, spot.reason
                        ),
                    ));
                }
                for boundary in result.loops {
                    let tips = boundary.tips.points();
                    let witnesses = locator
                        .as_ref()
                        .map(|locator| contacts(ctx, locator, &frame, tips))
                        .transpose()?;
                    let selected = |i: usize| {
                        self.slope.as_ref().is_none_or(|range| {
                            witnesses
                                .as_ref()
                                .and_then(|points| points[i].cc_normal)
                                .is_some_and(|normal| range.contains(&normal.angle_to(&frame.axis)))
                        })
                    };
                    let direction = |i: usize| {
                        witnesses
                            .as_ref()
                            .and_then(|points| points[i].cc_normal)
                            .unwrap_or(frame.axis)
                    };
                    append_passes(
                        ctx,
                        &mut passes,
                        level.height,
                        tips,
                        direction,
                        fixed,
                        selected,
                    )?;
                }
                for &index in &level.flats {
                    let Some(free) = &result.free else {
                        continue;
                    };
                    let clipped_ctx = PatternCtx {
                        region: None,
                        ..*ctx
                    };
                    for row in flats::rows(self, ctx, &frame, level.height, &flats[index], free)? {
                        let guides = [row.from(), row.to()]
                            .into_iter()
                            .map(|p| frame.point(p, level.height))
                            .collect::<Vec<_>>();
                        append_passes(
                            &clipped_ctx,
                            &mut passes,
                            level.height,
                            &guides,
                            |_| frame.axis,
                            fixed,
                            |_| true,
                        )?;
                    }
                }
                if let Some(limit) = pass_limit
                    && passes.len() >= limit
                {
                    passes.truncate(limit);
                    return Ok(passes);
                }
            }
        }
        Ok(passes)
    }

    fn validate(&self, ctx: &PatternCtx<'_>) -> Result<(), PlanError> {
        let positive = |value: f64| value.is_finite() && value > 0.0;
        if self.part.mesh().triangles().is_empty()
            || !ctx.depth.is_finite()
            || !self.allowance.is_finite()
            || self.allowance < 0.0
            || !positive(self.stepdown)
            || !positive(self.stepover)
            || !(0.0..std::f64::consts::FRAC_PI_2).contains(&self.flat_angle_tolerance)
            || self.max_scallop.is_some_and(|value| !positive(value))
            || self.slope.as_ref().is_some_and(|range| {
                range.is_empty() || *range.start() < 0.0 || *range.end() > std::f64::consts::PI
            })
        {
            return Err(invalid(
                ctx,
                "Supply a nonempty part, finite bottom and allowance, positive waterline spacing, and valid slope and flat angles.",
            ));
        }
        Ok(())
    }
}

struct LevelFrame {
    chart_to_part: Rigid<Chart, Part>,
    part_to_chart: Rigid<Part, Chart>,
    axis: Unit3,
}

impl LevelFrame {
    fn new(ctx: &PatternCtx<'_>, center: Point3) -> Result<Self, PlanError> {
        let chart_error = |error: chipwise_geom::GeomError| {
            PlanError::new(
                ctx.op,
                Stage::Chart,
                Some(center),
                PlanErrorKind::InvalidInput,
                error.to_string(),
            )
        };
        let q = ctx
            .chart
            .domain()
            .map(|bounds| bounds.center())
            .map_or_else(|| ctx.chart.to_chart(center), Ok)
            .map_err(chart_error)?;
        let sample = ctx.chart.lift(q, 0.0).map_err(chart_error)?;
        let u = ctx
            .chart
            .lift_tangent(q, 0.0, Unit2::X)
            .map_err(chart_error)?;
        let z = sample.normal.get();
        let y = Unit3::new(z.cross(u.get())).ok_or_else(|| {
            invalid(
                ctx,
                "The waterline reference tangent and axis must be independent.",
            )
        })?;
        let x = Unit3::new(y.get().cross(z)).ok_or_else(|| {
            invalid(
                ctx,
                "The waterline reference tangent and axis must be independent.",
            )
        })?;
        let chart_to_part = Rigid::from_axes(sample.point, x, y, 1e-12).map_err(chart_error)?;
        Ok(Self {
            chart_to_part,
            part_to_chart: chart_to_part.inverse(),
            axis: sample.normal,
        })
    }

    fn point(&self, q: Point2, height: f64) -> Point3 {
        self.chart_to_part
            .apply_point(PointIn::new(q.extend(height)))
            .into_inner()
    }

    fn local(&self, point: Point3) -> Point3 {
        self.part_to_chart
            .apply_point(PointIn::new(point))
            .into_inner()
    }
}

fn contacts(
    ctx: &PatternCtx<'_>,
    locator: &Locator<'_>,
    frame: &LevelFrame,
    tips: &[Point3],
) -> Result<Vec<LocateContact>, PlanError> {
    let probe = 2.0 * ctx.tolerance.share(ToleranceStage::Contact);
    let unique = &tips[..tips.len() - 1];
    let n = unique.len();
    let queries = unique
        .iter()
        .enumerate()
        .map(|(i, &tip)| {
            let next = unique[(i + 1) % n];
            let prior = unique[(i + n - 1) % n];
            let direction = Unit3::new((next - prior).cross(frame.axis.get()))
                .or_else(|| Unit3::new((next - tip).cross(frame.axis.get())))
                .ok_or_else(|| {
                    invalid(ctx, "Waterline boundary contains a zero-length tangent.")
                })?;
            Ok(LocateQuery {
                guide: tip,
                axis: frame.axis,
                direction,
                t_min: -probe,
                t_max: probe,
            })
        })
        .collect::<Result<Vec<_>, PlanError>>()?;
    let mut points = locator
        .locate_batch(&queries)
        .into_iter()
        .zip(queries)
        .map(|(result, query)| result.map_err(|error| contact_error(ctx, Some(query.guide), error)))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(first) = points.first().copied() {
        points.push(first);
    }
    Ok(points)
}

// TODO(WP-14d): Move slope and containment restrictions to shared selection
// and clip guide segments at the exact selection boundaries.
fn append_passes(
    ctx: &PatternCtx<'_>,
    passes: &mut Vec<Pass>,
    height: f64,
    points: &[Point3],
    direction: impl Fn(usize) -> Unit3,
    fixed: Option<&FixedWaterline<'_, '_>>,
    selected: impl Fn(usize) -> bool,
) -> Result<(), PlanError> {
    let contained = |p: Point3| {
        ctx.region.is_none_or(|region| {
            ctx.chart
                .to_chart(p)
                .is_ok_and(|q| region.signed_clearance(q) >= 0.0)
        })
    };
    let mut start = None;
    for i in 1..=points.len() {
        let next_is_selected = i < points.len()
            && selected(i - 1)
            && selected(i)
            && contained(points[i - 1])
            && contained(points[i])
            && contained(points[i - 1].midpoint(points[i]));
        if next_is_selected {
            start.get_or_insert(i - 1);
        } else if let Some(start) = start.take() {
            let info = PassInfo::cut(
                u32::try_from(passes.len())
                    .map_err(|_| invalid(ctx, "Too many waterline passes."))?,
                height,
            );
            passes.push(if let Some(fixed) = fixed {
                Pass::Poses {
                    info,
                    samples: points[start..i]
                        .iter()
                        .map(|&tip| PoseSample {
                            tip,
                            axis: fixed.axis,
                            kind: MoveKind::Cut,
                            feed: Feed::PerMinute(fixed.cut_feed),
                            contact: None,
                            tag: Default::default(),
                        })
                        .collect(),
                }
            } else {
                // Every locate starts at a nonnegative parameter. Back up from
                // the reference tip so tilting can move the tip in either
                // direction along the projection ray.
                let inset = ctx.cutter.profile().max_radius()
                    + 2.0 * ctx.tolerance.share(ToleranceStage::Contact);
                let vertices = points[start..i]
                    .iter()
                    .zip((start..i).map(&direction))
                    .map(|(&tip, axis)| (tip - inset * axis.get(), axis))
                    .collect();
                let (points, directions): (Vec<_>, Vec<_>) =
                    guide::smooth(vertices, ctx.tolerance.share(ToleranceStage::Fitting))
                        .into_iter()
                        .unzip();
                let path =
                    Polyline3::new(points).map_err(|error| invalid(ctx, error.to_string()))?;
                if path.points().len() != directions.len() {
                    return Err(invalid(ctx, "A projected waterline guide lost a vertex."));
                }
                Pass::Guide {
                    info,
                    path,
                    projection: Some(if directions.iter().all(|axis| *axis == directions[0]) {
                        Projection::Fixed(directions[0])
                    } else {
                        Projection::PerVertex(directions)
                    }),
                }
            });
        }
    }
    Ok(())
}

fn invalid(ctx: &PatternCtx<'_>, message: impl Into<String>) -> PlanError {
    PlanError::new(
        ctx.op,
        Stage::Pattern,
        None,
        PlanErrorKind::InvalidInput,
        message,
    )
}

fn contact_error(ctx: &PatternCtx<'_>, fallback: Option<Point3>, error: ContactError) -> PlanError {
    let location = match &error {
        ContactError::NonFinite { location, .. }
        | ContactError::InvalidPushDirection { location } => *location,
        ContactError::ZeroDirection { location, .. }
        | ContactError::InvalidInterval { location, .. }
        | ContactError::InvalidGrid { location, .. }
        | ContactError::InvalidGuide { location, .. }
        | ContactError::Unsupported { location, .. }
        | ContactError::StartInCollision { location, .. }
        | ContactError::Precision { location }
        | ContactError::Clearance { location, .. } => Some(*location),
        _ => None,
    };
    let message = error.to_string();
    PlanError::new(
        ctx.op,
        Stage::Contact,
        location.or(fallback),
        PlanErrorKind::Contact(Box::new(error)),
        message,
    )
}
