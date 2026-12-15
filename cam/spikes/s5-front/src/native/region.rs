//! Limits on a roughing level's section: a picked region that bounds
//! cutting but not travel, and setup keep-outs the tool stays off.

use chipwise_cam::engine::roughing_picks::PickedLevels;
use chipwise_camcore::{
    pattern::PatternCtx,
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_geom::{BooleanOp, ChartPoint, OffsetOptions, Plane2dError, Point2, Region2};
use chipwise_ops_prismatic::adaptive::{
    AdaptiveSection, LevelFamily, RoughingLevel, RoughingParams, air_margin,
};

/// Levels and removable stock come from the picked region. Arrivals and
/// links keep the whole level: air beyond the region and every earlier
/// sweep stay legal centres, and only uncut stock outside the region is
/// protected.
pub(super) struct RegionBound<'a> {
    pub inner: &'a dyn LevelFamily,
    pub region: Option<&'a Region2>,
    pub picks: Option<&'a PickedLevels>,
    pub centre_limit: Option<&'a Region2>,
    /// A rest roughing, which cuts nothing outside its region.
    pub rest: bool,
}

impl RegionBound<'_> {
    fn bounded<'a>(&'a self, ctx: &PatternCtx<'a>) -> PatternCtx<'a> {
        scoped(ctx, self.region)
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
    pub shapes: &'a [KeepOutShape],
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

impl KeepOuts<'_> {
    fn restrict(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        mut section: AdaptiveSection,
    ) -> Result<AdaptiveSection, PlanError> {
        let options = OffsetOptions {
            tolerance_mm: (ctx.tolerance.total() / 20.0).min(0.005),
        };
        let invalid = |err: Plane2dError| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                format!("Keeping the roughing section off avoid zones: {err}"),
            )
        };
        let combine = |left: &Region2, right: &Region2, op| {
            left.boolean(right, op, options)
                .map(|result| result.region)
                .map_err(invalid)
        };
        for shape in self.shapes {
            let Some((centres, material)) = shape.at(level.depth).map_err(invalid)? else {
                continue;
            };
            section.removable = combine(&section.removable, &material, BooleanOp::Difference)?;
            section.centre_domain =
                combine(&section.centre_domain, &centres, BooleanOp::Difference)?;
            section.protected = combine(&section.protected, &material, BooleanOp::Union)?;
            section.wall_offset = combine(&section.wall_offset, &centres, BooleanOp::Union)?;
        }
        Ok(section)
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
        self.restrict(ctx, level, self.inner.section(ctx, level, params)?)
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
            .map(|(level, section)| Ok((level, self.restrict(ctx, level, section)?)))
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
        let region = match self.picks {
            Some(picks) => picks.region_at(level.depth),
            None => self.region,
        };
        let bounded = self.inner.section(&scoped(ctx, region), level, params)?;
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
        let geometry = |err: Plane2dError| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                format!("Bounding the roughing section to the picked region: {err}"),
            )
        };
        let options = OffsetOptions {
            tolerance_mm: (ctx.tolerance.total() / 20.0).min(0.005),
        };
        let radius = ctx.cutter.profile().max_radius();
        let Some(region) = region else {
            let limit = self.centre_limit.expect("a region or a centre limit");
            let (centre_domain, removable) = limit_centres(
                limit,
                &bounded.centre_domain,
                &bounded.removable,
                radius,
                options,
            )
            .map_err(geometry)?;
            return Ok(AdaptiveSection {
                centre_domain,
                removable,
                ..bounded
            });
        };
        // A rest roughing's centres and travel stay beside its region, so
        // the part's section is read only that far around it: the region's
        // bounds grown by the air margin, a cutter radius and a pitch.
        let window = if self.rest {
            let pitch = ctx.tolerance.total().min(0.1);
            let margin = air_margin(radius, pitch);
            let bounds = region.bounds().expanded(margin + radius + pitch);
            Some(Region2::rectangle(bounds.min, bounds.max).map_err(geometry)?)
        } else {
            None
        };
        let open = self
            .inner
            .section(&scoped(ctx, window.as_ref()), level, params)?;
        let combine = |left: &Region2, right: &Region2, op| {
            left.boolean(right, op, options)
                .map(|result| result.region)
                .map_err(geometry)
        };
        let outside = combine(&open.stock, region, BooleanOp::Difference)?;
        let keep_out = outside
            .offset(
                ctx.cutter.profile().max_radius() + options.tolerance_mm,
                options,
            )
            .map_err(geometry)?
            .region;
        let domain = combine(&open.centre_domain, &keep_out, BooleanOp::Difference)?;
        let (centre_domain, removable) = match self.centre_limit {
            Some(limit) => limit_centres(limit, &domain, &bounded.removable, radius, options)
                .map_err(geometry)?,
            None => (domain, bounded.removable),
        };
        Ok(AdaptiveSection {
            stock: open.stock,
            approach_stock: open.approach_stock,
            removable,
            centre_domain,
            edges: bounded.edges,
            // Travel uses the actual stock at this plane. Material added
            // later from the slab above it must still respect the pick over
            // the entire flute, even where the tip is below the blank.
            protected: bounded.protected,
            wall_offset: bounded.wall_offset,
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
    use std::sync::atomic::{AtomicUsize, Ordering};

    use chipwise_camcore::{chart::PlaneChart, pipeline::CancellationToken};
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::{Point3, Rigid, Unit3, tolerance::ToleranceBudget};
    use chipwise_ops_prismatic::facing::CutDirection;
    use chipwise_toolpath::OpId;

    use super::*;

    /// Two square through openings under one continuous blank. At breakthrough
    /// the empty tip plane contributes no boundary. A fresh slab read must
    /// still exclude the wall allowance and the separate opening at X13.
    #[test]
    fn breakthrough_keeps_the_walls_and_only_the_picked_opening() {
        use chipwise_geom::{Aabb3, FaceId, FaceInfo, SurfaceHint, TriMesh};
        use chipwise_ops_prismatic::adaptive::PlanarLevels;
        use chipwise_stockview::{AnalyticStock, StockBlank};

        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        for (x0, x1, y0, y1) in [
            (0., 18., 0., 2.),
            (0., 18., 8., 10.),
            (0., 2., 2., 8.),
            (8., 10., 2., 8.),
            (16., 18., 2., 8.),
        ] {
            let i = vertices.len() as u32;
            vertices.extend(
                [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Point3::new(x, y, 2.)),
            );
            triangles.extend([[i, i + 1, i + 2], [i, i + 2, i + 3]]);
        }
        let part = TriMesh::new(
            vertices,
            triangles,
            vec![FaceId(1); 10],
            vec![FaceInfo {
                id: FaceId(1),
                hint: SurfaceHint::Freeform,
            }],
            Default::default(),
        )
        .unwrap();
        let stock = AnalyticStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::ZERO,
                max: Point3::new(18., 10., 2.),
            }),
            0.001,
        )
        .unwrap();
        let region = Region2::rectangle(Point2::ONE, Point2::new(9., 9.)).unwrap();
        let chart =
            PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 0.).unwrap());
        let ctx = PatternCtx {
            op: &OpId("through".into()),
            chart: &chart,
            region: None,
            cutter: &Cutter::new(CutterShape::Flat { diameter: 2. }, 6.).unwrap(),
            tolerance: &ToleranceBudget::roughing(),
            stock: Some(&stock),
            depth: 0.,
            cancellation: &CancellationToken::default(),
        };
        let params = RoughingParams {
            floor: -0.1,
            stepdown: 1.,
            stepover: 0.4,
            radial_allowance: 0.25,
            bottom_allowance: 0.,
            min_floor_clearance: 0.,
            max_engagement: std::f64::consts::FRAC_PI_4,
            cut_direction: CutDirection::Climb,
        };
        let planar = PlanarLevels { part: &part };
        let bound = RegionBound {
            inner: &planar,
            picks: None,
            region: Some(&region),
            centre_limit: None,
            rest: false,
        };
        let level = RoughingLevel {
            depth: -0.1,
            top: 0.8,
        };
        let open = planar.section(&ctx, level, &params).unwrap();
        let picked = bound.section(&ctx, level, &params).unwrap();
        assert!(picked.stock.components().is_empty());
        let inside = |guard: &Region2, x| guard.signed_clearance(Point2::new(x, 5.)) > 0.;
        for section in [&open, &picked] {
            assert!(inside(&section.protected, 2.15));
            assert!(!inside(&section.protected, 2.4));
            assert!(inside(&section.wall_offset, 3.15));
            assert!(!inside(&section.wall_offset, 3.4));
        }
        for guard in [&open.protected, &open.wall_offset] {
            assert!(!inside(guard, 13.));
        }
        for guard in [&picked.protected, &picked.wall_offset] {
            assert!(inside(guard, 13.));
            assert!(!inside(guard, 5.));
        }
    }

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
            // A read beyond the 6 mm square region is of the part's section,
            // windowed around the region for a rest roughing.
            if ctx.region.is_none_or(|region| region.area() > 36.0 + 1e-6) {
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
            min_floor_clearance: 0.,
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
                picks: None,
                region: Some(&region),
                centre_limit: None,
                rest,
            };
            let section = bound.section(&ctx, level(depth), &params).unwrap();
            assert_eq!(
                pocket.open.load(Ordering::Relaxed),
                whole_part,
                "{rest} {depth}"
            );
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
