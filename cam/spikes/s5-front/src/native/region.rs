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
    pub centre_limit: Option<&'a Region2>,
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
    use crate::native::inputs::polylines;
    use crate::{ClearedColumns, Level, LevelPlanner, PolygonFlow, PostedModel, Section};

    #[test]
    fn half_l_pocket_limits_cut_centres_and_preserves_island() {
        let rect =
            |x0, y0, x1, y1| Region2::rectangle(Point2::new(x0, y0), Point2::new(x1, y1)).unwrap();
        let opt = OffsetOptions {
            tolerance_mm: 0.005,
        };
        let radius = 1.0;
        let blank = rect(0., 0., 50., 40.);
        let island = rect(11., 15., 15., 19.);
        let lower = rect(3., 3., 47., 19.);
        let upper = rect(3., 3., 21., 37.);
        let floor = lower
            .boolean(&upper, BooleanOp::Union, opt)
            .unwrap()
            .region
            .boolean(&island, BooleanOp::Difference, opt)
            .unwrap()
            .region;
        let clear = floor.offset(-radius - 0.01, opt).unwrap().region;
        let limit = rect(3., 3., 25., 37.);
        let (domain, material) = limit_centres(&limit, &clear, &floor, radius, opt).unwrap();
        // The cutter sweeps across the artificial split, up to its radius.
        assert!(material.signed_clearance(Point2::new(25.5, 9.)) > 0.);
        assert!(material.signed_clearance(Point2::new(26.5, 9.)) < 0.);
        let protected = blank
            .boolean(&floor, BooleanOp::Difference, opt)
            .unwrap()
            .region;
        let level = Level {
            top: 0.,
            depth: -0.5,
            level: 0,
            stepover: 0.4,
            tool_radius: radius,
            max_engagement_rad: 1.1,
            section: Section {
                stock_polylines: polylines(&blank).unwrap(),
                removable_polylines: polylines(&material).unwrap(),
                centre_domain_polylines: polylines(&domain).unwrap(),
                protected_polylines: polylines(&protected).unwrap(),
                wall_offset_polylines: polylines(
                    &protected
                        .offset(radius + opt.tolerance_mm, opt)
                        .unwrap()
                        .region,
                )
                .unwrap(),
            },
        };
        let mut incoming = ClearedColumns::new(
            &level,
            PostedModel {
                cut_feed_mm_min: 900.,
                entry_feed_mm_min: 200.,
                flute_length_mm: 12.,
                blank_min: [0., 0., -8.],
                blank_max: [50., 40., 0.],
            },
        )
        .unwrap();
        let plan = PolygonFlow.plan(&level, &incoming).unwrap();
        let emitted = plan.certify(&level, &mut incoming, 2.).unwrap();
        let mut near_limit = false;
        let mut upper_arm = false;
        for chord in emitted
            .path
            .windows(2)
            .filter(|chord| chord[1].kind.is_cut_pass() || chord[1].kind.is_entry())
        {
            for i in 0..=10 {
                let t = f64::from(i) / 10.;
                let x = chord[0].x + t * (chord[1].x - chord[0].x);
                let y = chord[0].y + t * (chord[1].y - chord[0].y);
                assert!(x <= 25.001, "centre exceeded rectangle at {x},{y}");
                assert!(
                    island.signed_clearance(Point2::new(x, y)) <= -radius + 0.01,
                    "tool overlapped island at {x},{y}"
                );
                near_limit |= x > 23.;
                upper_arm |= y > 30.;
            }
        }
        assert!(
            near_limit && upper_arm,
            "no cutting near split or in upper arm"
        );
    }
}
