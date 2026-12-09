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

/// Setup keep-outs in an operation's chart: each triangle with its highest
/// point along the tool axis, and how far the footprint is grown for tool
/// centres and for the stock left under it.
pub(super) struct KeepOutShape {
    pub triangles: Vec<([Point2; 3], f64)>,
    pub centres: f64,
    pub material: f64,
    /// Room kept above a keep-out, mm.
    pub clearance: f64,
}

impl KeepOutShape {
    /// Where tool centres may not go at a tip depth, and the stock left
    /// standing there: the footprint of the keep-outs a tip at `depth`
    /// comes down to. A keep-out wholly below the tip is out of its way.
    fn at(&self, depth: f64) -> Result<Option<(Region2, Region2)>, Plane2dError> {
        let footprint: Vec<[Point2; 3]> = self
            .triangles
            .iter()
            .filter(|(_, top)| *top > depth - self.clearance)
            .map(|(triangle, _)| *triangle)
            .collect();
        if footprint.is_empty() {
            return Ok(None);
        }
        let options = OffsetOptions {
            tolerance_mm: 0.005,
        };
        let shadow = Region2::union_triangles(&footprint, options)?;
        let grow = |by: f64| shadow.offset(by, options).map(|grown| grown.region);
        Ok(Some((grow(self.centres)?, grow(self.material)?)))
    }
}

/// Setup keep-outs the tool stays off at every level that comes down to
/// them. Tool centres keep out of the footprint grown by the tool's reach;
/// the stock under it is not this operation's to remove and is left.
pub(super) struct KeepOuts<'a> {
    pub inner: &'a dyn LevelFamily,
    pub shape: &'a KeepOutShape,
}

/// Below the top of the vise jaws the tool keeps inside the part's
/// silhouette: pockets, bores and slots, open to a side or not, where the
/// jaws cannot be. Where such a cut opens to the side of the part, the
/// stock in front of its mouth goes too, away from the jaws. Other stock
/// beside the part there is left standing, and tool centres stay a radius
/// off it.
pub(super) struct BelowJaws<'a> {
    pub inner: &'a dyn LevelFamily,
    /// Lowest tip depth beside the part, in the chart.
    pub limit: f64,
    /// The whole part's outline seen along the tool axis, holes filled in.
    pub silhouette: &'a Region2,
    /// The vise jaws seen along the tool axis, grown by the clearance the
    /// tool keeps from them.
    pub jaws: &'a Region2,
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
        // The silhouette runs along the section's own boundaries. Booleans
        // against it use a copy a hair inside or outside them.
        let hair = |by: f64| {
            self.silhouette
                .offset(by, options)
                .map(|moved| moved.region)
                .map_err(geometry)
        };
        let radius = ctx.cutter.profile().max_radius();
        let grow = |region: &Region2, by: f64| {
            region
                .offset(by, options)
                .map(|grown| grown.region)
                .map_err(geometry)
        };
        // A cut inside the silhouette that runs out to its edge, an open
        // slot, has stock in front of its mouth out to the blank's edge.
        // That stock is within this far of the cut.
        let blank = section.stock.bounds();
        let outline = self.silhouette.bounds();
        let margin = (outline.min - blank.min)
            .max(blank.max - outline.max)
            .max_element()
            .max(0.0);
        let inside = combine(
            &section.removable,
            &hair(-OUTLINE_HAIR_MM)?,
            BooleanOp::Intersection,
        )?;
        let mouths = combine(
            &grow(&inside, margin + radius)?,
            &grow(self.jaws, radius)?,
            BooleanOp::Difference,
        )?;
        let allowed = combine(&hair(OUTLINE_HAIR_MM)?, &mouths, BooleanOp::Union)?;
        let outside = combine(&section.stock, &allowed, BooleanOp::Difference)?;
        let keep_out = combine(
            &grow(&outside, radius + options.tolerance_mm)?,
            &grow(self.jaws, radius + options.tolerance_mm)?,
            BooleanOp::Union,
        )?;
        Ok(AdaptiveSection {
            removable: combine(
                &section.removable,
                &grow(&allowed, -OUTLINE_HAIR_MM)?,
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
        let invalid = |err: Plane2dError| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                format!("Keeping the roughing section off the setup keep-outs: {err}"),
            )
        };
        let Some((centres, material)) = self.shape.at(level.depth).map_err(invalid)? else {
            return Ok(section);
        };
        let (centres, material) = (&centres, &material);
        let combine = |left: &Region2, right: &Region2, op| {
            left.boolean(right, op, options)
                .map(|result| result.region)
                .map_err(invalid)
        };
        Ok(AdaptiveSection {
            removable: combine(&section.removable, material, BooleanOp::Difference)?,
            centre_domain: combine(&section.centre_domain, centres, BooleanOp::Difference)?,
            protected: combine(&section.protected, material, BooleanOp::Union)?,
            wall_offset: combine(&section.wall_offset, centres, BooleanOp::Union)?,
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
