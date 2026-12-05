//! A picked roughing region that bounds cutting but not travel.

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
}

impl RegionBound<'_> {
    fn bounded<'a>(&'a self, ctx: &PatternCtx<'a>) -> PatternCtx<'a> {
        scoped(ctx, Some(self.region))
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
        Ok(AdaptiveSection {
            stock: open.stock,
            approach_stock: open.approach_stock,
            removable: bounded.removable,
            centre_domain: combine(&open.centre_domain, &keep_out, BooleanOp::Difference)?,
            edges: bounded.edges,
            protected: combine(&open.protected, &outside, BooleanOp::Union)?,
            wall_offset: combine(&open.wall_offset, &keep_out, BooleanOp::Union)?,
        })
    }

    fn floor_sections(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
        schedule: &[RoughingLevel],
    ) -> Result<Vec<(RoughingLevel, AdaptiveSection)>, PlanError> {
        self.inner
            .floor_sections(&self.bounded(ctx), params, schedule)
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
