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
use rayon::prelude::*;

/// Levels and removable stock come from the picked region. Arrivals and
/// links keep the whole level: air beyond the region and every earlier
/// sweep stay legal centres, and only uncut stock outside the region is
/// protected.
pub(super) struct RegionBound<'a> {
    pub inner: &'a dyn LevelFamily,
    pub region: &'a Region2,
    pub centre_limit: Option<&'a Region2>,
    /// A rest roughing, which cuts nothing outside its region.
    pub rest: bool,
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
        let bounded = self.bounded_section(ctx, level, params)?;
        self.complete(ctx, level, params, bounded)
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

impl RegionBound<'_> {
    /// The level's section inside the region alone: what it could remove.
    pub(super) fn bounded_section(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        params: &RoughingParams,
    ) -> Result<AdaptiveSection, PlanError> {
        self.inner.section(&self.bounded(ctx), level, params)
    }

    /// A rest roughing's base sections, each with the depth of the level
    /// above when it repeats that level's removable region. Each level's
    /// region is sectioned first. A repeat keeps only that, since it cannot
    /// do other than the level above unless that level cuts; the others are
    /// completed.
    pub(super) fn rest_sections(
        &self,
        ctx: &PatternCtx<'_>,
        base: &[RoughingLevel],
        params: &RoughingParams,
    ) -> Result<Vec<(RoughingLevel, AdaptiveSection, Option<f64>)>, PlanError> {
        let sections = base
            .par_iter()
            .map(|&level| self.bounded_section(ctx, level, params))
            .collect::<Result<Vec<_>, _>>()?;
        let tolerance = ctx.tolerance.total();
        let repeats: Vec<Option<f64>> = (0..base.len())
            .map(|at| {
                let repeats = at > 0
                    && same_region(&sections[at - 1].removable, &sections[at].removable, tolerance);
                repeats.then(|| base[at - 1].depth)
            })
            .collect();
        base.iter()
            .copied()
            .zip(sections)
            .zip(repeats)
            .collect::<Vec<_>>()
            .into_par_iter()
            .map(|((level, section), repeats)| {
                let section = match repeats {
                    Some(_) => section,
                    None => self.complete(ctx, level, params, section)?,
                };
                Ok((level, section, repeats))
            })
            .collect()
    }

    /// The level's whole section from its [Self::bounded_section].
    pub(super) fn complete(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        params: &RoughingParams,
        bounded: AdaptiveSection,
    ) -> Result<AdaptiveSection, PlanError> {
        // A rest level with nothing to remove in its region, or only
        // fragments no pass needs to remove, cuts nothing, so it does not
        // need the whole part's section, the costly half: most of a rest
        // roughing's levels are such levels.
        if self.rest && bounded.removable.area() < super::FRAGMENT_REMOVAL_MM2 {
            return Ok(AdaptiveSection {
                removable: Region2::default(),
                centre_domain: Region2::default(),
                ..bounded
            });
        }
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
}

/// Whether two removable regions are the same within the tolerance: each
/// lies in the other grown by it. Empty regions are not repeats, since an
/// empty level is already cheap.
fn same_region(a: &Region2, b: &Region2, tolerance: f64) -> bool {
    if a.components().is_empty() || b.components().is_empty() {
        return false;
    }
    let options = OffsetOptions {
        tolerance_mm: (tolerance / 20.0).min(0.005),
    };
    let inside = |inner: &Region2, outer: &Region2| {
        outer
            .offset(tolerance, options)
            .and_then(|grown| inner.boolean(&grown.region, BooleanOp::Difference, options))
            .is_ok_and(|left| left.region.components().is_empty())
    };
    inside(a, b) && inside(b, a)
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
    use std::sync::atomic::{AtomicUsize, Ordering};

    use chipwise_camcore::{chart::PlaneChart, pipeline::CancellationToken};
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::{Point3, Rigid, Unit3, tolerance::ToleranceBudget};
    use chipwise_ops_prismatic::facing::CutDirection;
    use chipwise_toolpath::OpId;

    use super::*;

    /// A level family whose bounded sections hold stock only below 5 mm
    /// deep, counting the whole-part sections it is asked for.
    struct Pocket {
        open: AtomicUsize,
    }

    impl LevelFamily for Pocket {
        fn levels(
            &self,
            _: &PatternCtx<'_>,
            _: &RoughingParams,
        ) -> Result<Vec<RoughingLevel>, PlanError> {
            Ok(Vec::new())
        }

        fn section(
            &self,
            ctx: &PatternCtx<'_>,
            level: RoughingLevel,
            _: &RoughingParams,
        ) -> Result<AdaptiveSection, PlanError> {
            if ctx.region.is_none() {
                self.open.fetch_add(1, Ordering::Relaxed);
            }
            let square = Region2::rectangle(Point2::ZERO, Point2::new(10., 10.)).unwrap();
            // A sliver of a quarter square millimetre between 3 and 5 mm.
            let removable = if level.depth < -5. {
                square.clone()
            } else if level.depth < -3. {
                Region2::rectangle(Point2::ZERO, Point2::new(0.5, 0.5)).unwrap()
            } else {
                Region2::default()
            };
            Ok(AdaptiveSection {
                stock: square.clone(),
                approach_stock: None,
                removable,
                centre_domain: square,
                edges: Vec::new(),
                protected: Region2::default(),
                wall_offset: Region2::default(),
            })
        }
    }

    /// Rest levels that repeat the removable region of the level above are
    /// marked as repeats and left at their region's section; only the
    /// first level of the run takes the whole part's section.
    #[test]
    fn rest_levels_repeating_the_level_above_are_left_for_its_verdict() {
        let chart =
            PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 0.0).unwrap());
        let cutter = Cutter::new(CutterShape::Flat { diameter: 2. }, 6.).unwrap();
        let tolerance = ToleranceBudget::roughing();
        let (op, cancellation) = (OpId("rest".into()), CancellationToken::default());
        let ctx = PatternCtx {
            op: &op,
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &tolerance,
            stock: None,
            depth: 0.,
            cancellation: &cancellation,
        };
        let params = RoughingParams {
            floor: 0.,
            stepdown: 1.,
            stepover: 0.5,
            radial_allowance: 0.,
            bottom_allowance: 0.,
            max_engagement: std::f64::consts::FRAC_PI_4,
            cut_direction: CutDirection::Climb,
        };
        let region = Region2::rectangle(Point2::new(2., 2.), Point2::new(8., 8.)).unwrap();
        let pocket = Pocket {
            open: AtomicUsize::new(0),
        };
        let bound = RegionBound {
            inner: &pocket,
            region: &region,
            centre_limit: None,
            rest: true,
        };
        let base: Vec<_> = [-2., -6., -7., -8.]
            .map(|depth| RoughingLevel { top: depth + 1., depth })
            .to_vec();
        let sections = bound.rest_sections(&ctx, &base, &params).unwrap();
        let repeats: Vec<_> = sections.iter().map(|(_, _, repeats)| *repeats).collect();
        assert_eq!(repeats, [None, None, Some(-6.), Some(-7.)]);
        assert_eq!(pocket.open.load(Ordering::Relaxed), 1);
    }

    /// A rest roughing's level with nothing to remove in its region, or
    /// only a fragment, skips the whole part's section and removes nothing;
    /// one with stock to remove, or any level of another bounded roughing,
    /// still takes it.
    #[test]
    fn a_rest_level_with_nothing_to_remove_skips_the_whole_part_section() {
        let chart =
            PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 0.0).unwrap());
        let cutter = Cutter::new(CutterShape::Flat { diameter: 2. }, 6.).unwrap();
        let tolerance = ToleranceBudget::roughing();
        let (op, cancellation) = (OpId("rest".into()), CancellationToken::default());
        let ctx = PatternCtx {
            op: &op,
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &tolerance,
            stock: None,
            depth: 0.,
            cancellation: &cancellation,
        };
        let params = RoughingParams {
            floor: 0.,
            stepdown: 1.,
            stepover: 0.5,
            radial_allowance: 0.,
            bottom_allowance: 0.,
            max_engagement: std::f64::consts::FRAC_PI_4,
            cut_direction: CutDirection::Climb,
        };
        let region = Region2::rectangle(Point2::new(2., 2.), Point2::new(8., 8.)).unwrap();
        let level = |depth: f64| RoughingLevel { top: 0., depth };
        for (rest, depth, whole_part) in [
            (true, -2., 0),
            (true, -4., 0),
            (true, -6., 1),
            (false, -2., 1),
        ] {
            let pocket = Pocket {
                open: AtomicUsize::new(0),
            };
            let bound = RegionBound {
                inner: &pocket,
                region: &region,
                centre_limit: None,
                rest,
            };
            let section = bound.section(&ctx, level(depth), &params).unwrap();
            assert_eq!(pocket.open.load(Ordering::Relaxed), whole_part, "{rest} {depth}");
            let removes = depth < -5. || !rest && depth < -3.;
            assert_eq!(!section.removable.components().is_empty(), removes);
        }
    }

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
