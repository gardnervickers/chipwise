//! Limits on a roughing level's section: a picked region that bounds
//! cutting but not travel, and setup keep-outs the tool stays off.

use chipwise_camcore::{
    pattern::PatternCtx,
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_geom::{BooleanOp, ChartPoint, OffsetOptions, Plane2dError, Point2, Region2};
use chipwise_ops_prismatic::adaptive::{
    AdaptiveSection, LevelFamily, RoughingLevel, RoughingParams,
};

/// Levels and removable stock come from the picked region. Arrivals and
/// links keep the whole level: air beyond the region and every earlier
/// sweep stay legal centres, and only uncut stock outside the region is
/// protected.
pub(super) struct RegionBound<'a> {
    pub inner: &'a dyn LevelFamily,
    pub region: &'a Region2,
    pub centre_limit: Option<&'a Region2>,
}

impl RegionBound<'_> {
    fn bounded<'a>(&'a self, ctx: &PatternCtx<'a>) -> PatternCtx<'a> {
        scoped(ctx, Some(self.region))
    }
}

/// Setup keep-outs the tool stays off at every level. Tool centres keep
/// out of `centres`; the stock under `material` is not this operation's to
/// remove and is left standing.
pub(super) struct KeepOuts<'a> {
    pub inner: &'a dyn LevelFamily,
    pub centres: &'a Region2,
    pub material: &'a Region2,
}

/// Below the top of the vise jaws the tool keeps to what the part itself
/// encloses: pockets and bores, where the jaws cannot be. Stock beside the
/// part there is left standing, and tool centres stay a radius off it.
pub(super) struct BelowJaws<'a> {
    pub inner: &'a dyn LevelFamily,
    /// Lowest tip depth beside the part, in the chart.
    pub limit: f64,
}

/// How far the part's outline is moved off the section boundaries it
/// shares before a Boolean against it.
const OUTLINE_HAIR_MM: f64 = 0.01;

impl BelowJaws<'_> {
    fn enclosed(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        section: AdaptiveSection,
    ) -> Result<AdaptiveSection, PlanError> {
        if level.depth >= self.limit - 1e-9 {
            return Ok(section);
        }
        let options = OffsetOptions {
            tolerance_mm: (ctx.tolerance.total() / 20.0).min(0.005),
        };
        let geometry = |err: Plane2dError| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                format!("Keeping the roughing section inside the part below the vise jaws: {err}"),
            )
        };
        let combine = |left: &Region2, right: &Region2, op| {
            left.boolean(right, op, options)
                .map(|result| result.region)
                .map_err(geometry)
        };
        // The part's outline at this level, with its pockets filled in.
        let mut outline = Region2::default();
        for component in section.protected.components() {
            let filled =
                Region2::from_contours(vec![component.outer.clone()], options.tolerance_mm)
                    .map_err(geometry)?;
            outline = combine(&outline, &filled, BooleanOp::Union)?;
        }
        // The outline runs along the section's own boundaries. Booleans
        // against it use a copy a hair inside or outside them.
        let hair = |by: f64| {
            outline
                .offset(by, options)
                .map(|moved| moved.region)
                .map_err(geometry)
        };
        let outside = combine(
            &section.stock,
            &hair(OUTLINE_HAIR_MM)?,
            BooleanOp::Difference,
        )?;
        let keep_out = outside
            .offset(
                ctx.cutter.profile().max_radius() + options.tolerance_mm,
                options,
            )
            .map_err(geometry)?
            .region;
        Ok(AdaptiveSection {
            removable: combine(
                &section.removable,
                &hair(-OUTLINE_HAIR_MM)?,
                BooleanOp::Intersection,
            )?,
            centre_domain: combine(&section.centre_domain, &keep_out, BooleanOp::Difference)?,
            protected: combine(&section.protected, &outside, BooleanOp::Union)?,
            wall_offset: combine(&section.wall_offset, &keep_out, BooleanOp::Union)?,
            ..section
        })
    }
}

impl LevelFamily for BelowJaws<'_> {
    fn levels(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
    ) -> Result<Vec<RoughingLevel>, PlanError> {
        self.inner.levels(ctx, params)
    }

    fn section(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        params: &RoughingParams,
    ) -> Result<AdaptiveSection, PlanError> {
        let section = self.inner.section(ctx, level, params)?;
        self.enclosed(ctx, level, section)
    }

    fn floor_sections(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
        schedule: &[RoughingLevel],
    ) -> Result<Vec<(RoughingLevel, AdaptiveSection)>, PlanError> {
        self.inner
            .floor_sections(ctx, params, schedule)?
            .into_iter()
            .map(|(level, section)| Ok((level, self.enclosed(ctx, level, section)?)))
            .collect()
    }

    fn refines_sloping_pockets(&self) -> bool {
        self.inner.refines_sloping_pockets()
    }

    fn uses_chart_lift(&self) -> bool {
        self.inner.uses_chart_lift()
    }

    fn deep_cavity_depth(
        &self,
        ctx: &PatternCtx<'_>,
        at: Point2,
        depth: f64,
    ) -> Result<Option<f64>, PlanError> {
        self.inner.deep_cavity_depth(ctx, at, depth)
    }

    fn lift(&self, ctx: &PatternCtx<'_>, at: Point2, depth: f64) -> Result<ChartPoint, PlanError> {
        self.inner.lift(ctx, at, depth)
    }
}

impl LevelFamily for KeepOuts<'_> {
    fn levels(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
    ) -> Result<Vec<RoughingLevel>, PlanError> {
        self.inner.levels(ctx, params)
    }

    fn section(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        params: &RoughingParams,
    ) -> Result<AdaptiveSection, PlanError> {
        let section = self.inner.section(ctx, level, params)?;
        let options = OffsetOptions {
            tolerance_mm: (ctx.tolerance.total() / 20.0).min(0.005),
        };
        let combine = |left: &Region2, right: &Region2, op| {
            left.boolean(right, op, options)
                .map(|result| result.region)
                .map_err(|err| {
                    PlanError::new(
                        ctx.op,
                        Stage::Pattern,
                        None,
                        PlanErrorKind::InvalidInput,
                        format!("Keeping the roughing section off the setup keep-outs: {err}"),
                    )
                })
        };
        Ok(AdaptiveSection {
            removable: combine(&section.removable, self.material, BooleanOp::Difference)?,
            centre_domain: combine(&section.centre_domain, self.centres, BooleanOp::Difference)?,
            protected: combine(&section.protected, self.material, BooleanOp::Union)?,
            wall_offset: combine(&section.wall_offset, self.centres, BooleanOp::Union)?,
            ..section
        })
    }

    fn floor_sections(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
        schedule: &[RoughingLevel],
    ) -> Result<Vec<(RoughingLevel, AdaptiveSection)>, PlanError> {
        self.inner.floor_sections(ctx, params, schedule)
    }

    fn refines_sloping_pockets(&self) -> bool {
        self.inner.refines_sloping_pockets()
    }

    fn uses_chart_lift(&self) -> bool {
        self.inner.uses_chart_lift()
    }

    fn deep_cavity_depth(
        &self,
        ctx: &PatternCtx<'_>,
        at: Point2,
        depth: f64,
    ) -> Result<Option<f64>, PlanError> {
        self.inner.deep_cavity_depth(ctx, at, depth)
    }

    fn lift(&self, ctx: &PatternCtx<'_>, at: Point2, depth: f64) -> Result<ChartPoint, PlanError> {
        self.inner.lift(ctx, at, depth)
    }
}

fn scoped<'a>(ctx: &PatternCtx<'a>, region: Option<&'a Region2>) -> PatternCtx<'a> {
    PatternCtx {
        op: ctx.op,
        chart: ctx.chart,
        region,
        cutter: ctx.cutter,
        tolerance: ctx.tolerance,
        stock: ctx.stock,
        depth: ctx.depth,
        cancellation: ctx.cancellation,
    }
}

impl LevelFamily for RegionBound<'_> {
    fn levels(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
    ) -> Result<Vec<RoughingLevel>, PlanError> {
        self.inner.levels(&self.bounded(ctx), params)
    }

    fn section(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        params: &RoughingParams,
    ) -> Result<AdaptiveSection, PlanError> {
        let bounded = self.inner.section(&self.bounded(ctx), level, params)?;
        let open = self.inner.section(&scoped(ctx, None), level, params)?;
        let options = OffsetOptions {
            tolerance_mm: (ctx.tolerance.total() / 20.0).min(0.005),
        };
        let geometry = |err: Plane2dError| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                format!("Bounding the roughing section to the picked region: {err}"),
            )
        };
        let combine = |left: &Region2, right: &Region2, op| {
            left.boolean(right, op, options)
                .map(|result| result.region)
                .map_err(geometry)
        };
        let outside = combine(&open.stock, self.region, BooleanOp::Difference)?;
        let keep_out = outside
            .offset(
                ctx.cutter.profile().max_radius() + options.tolerance_mm,
                options,
            )
            .map_err(geometry)?
            .region;
        let domain = combine(&open.centre_domain, &keep_out, BooleanOp::Difference)?;
        let (centre_domain, removable) = match self.centre_limit {
            Some(limit) => limit_centres(
                limit,
                &domain,
                &bounded.removable,
                ctx.cutter.profile().max_radius(),
                options,
            )
            .map_err(geometry)?,
            None => (domain, bounded.removable),
        };
        Ok(AdaptiveSection {
            stock: open.stock,
            approach_stock: open.approach_stock,
            removable,
            centre_domain,
            edges: bounded.edges,
            protected: combine(&open.protected, &outside, BooleanOp::Union)?,
            wall_offset: combine(&open.wall_offset, &keep_out, BooleanOp::Union)?,
        })
    }

    fn refines_sloping_pockets(&self) -> bool {
        self.inner.refines_sloping_pockets()
    }

    fn uses_chart_lift(&self) -> bool {
        self.inner.uses_chart_lift()
    }

    fn deep_cavity_depth(
        &self,
        ctx: &PatternCtx<'_>,
        at: Point2,
        depth: f64,
    ) -> Result<Option<f64>, PlanError> {
        self.inner.deep_cavity_depth(ctx, at, depth)
    }

    fn lift(&self, ctx: &PatternCtx<'_>, at: Point2, depth: f64) -> Result<ChartPoint, PlanError> {
        self.inner.lift(ctx, at, depth)
    }
}

/// The roughing pocket limits the cutter footprint at real walls. The
/// additional rectangle limits the centre, allowing one radius of overhang.
fn limit_centres(
    limit: &Region2,
    domain: &Region2,
    stock: &Region2,
    radius: f64,
    options: OffsetOptions,
) -> Result<(Region2, Region2), Plane2dError> {
    let reach = limit.offset(radius, options)?.region;
    Ok((
        domain
            .boolean(limit, BooleanOp::Intersection, options)?
            .region,
        stock
            .boolean(&reach, BooleanOp::Intersection, options)?
            .region,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangle_limits_centres_but_allows_one_radius_of_material_reach() {
        let rect = |max_x| Region2::rectangle(Point2::ZERO, Point2::new(max_x, 10.)).unwrap();
        let (domain, material) = limit_centres(
            &rect(5.),
            &rect(10.),
            &rect(10.),
            1.,
            OffsetOptions::default(),
        )
        .unwrap();
        assert!(domain.signed_clearance(Point2::new(4.9, 5.)) > 0.);
        assert!(domain.signed_clearance(Point2::new(5.1, 5.)) < 0.);
        assert!(material.signed_clearance(Point2::new(5.9, 5.)) > 0.);
        assert!(material.signed_clearance(Point2::new(6.1, 5.)) < 0.);
    }
}
