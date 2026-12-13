//! Level preparation for stock-driven roughing.

use chipwise_camcore::{
    pattern::PatternCtx,
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_geom::{
    Aabb2, BooleanOp, ChartPoint, FaceId, OffsetOptions, Point2, Point3, PointIn, Region2, TriMesh,
    Unit3,
    plane2d::{ClassifiedEdge2, Contour2, Plane2dError, Seg2, classify_open_edges},
    tolerance::ToleranceStage,
};
use chipwise_stockview::{PlaneFrame, StockError};
use rayon::prelude::*;
use serde::Deserialize;

use super::{MAX_LEVELS, RoughingParams};

/// One interval in the level schedule, in signed chart millimetres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoughingLevel {
    /// Tool tip level at the end of the axial step.
    pub depth: f64,
    /// Top of the axial step, starting at the incoming stock surface.
    pub top: f64,
}

/// Planar region data consumed by the chart-space clearing kernel.
#[derive(Debug, Clone)]
pub struct AdaptiveSection {
    /// Committed incoming material at the level, before subtracting the part.
    pub stock: Region2,
    /// Incoming stock enclosure projected onto this level, for selecting axial approaches.
    pub approach_stock: Option<Region2>,
    /// Stock minus retained geometry and allowances.
    pub removable: Region2,
    /// Legal centre region with an air-side approach margin.
    pub centre_domain: Region2,
    /// Open or closed classification of the removable boundary spans.
    pub edges: Vec<ClassifiedEdge2>,
    /// Retained part shadow expanded by the radial allowance and geometry reserve.
    pub protected: Region2,
    /// Keep-out for the cutter centre, before clipping it to the stock envelope.
    pub wall_offset: Region2,
}

/// Supplies the schedule, section and chart lift for a family of roughing levels.
pub trait LevelFamily: Sync {
    /// Return ordered axial or radial steps from incoming material to the programmed floor.
    fn levels(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
    ) -> Result<Vec<RoughingLevel>, PlanError>;

    /// Prepare the incoming material and legal centre regions for one step.
    fn section(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        params: &RoughingParams,
    ) -> Result<AdaptiveSection, PlanError>;

    /// Additional cuts that clear a level only over the floor that terminates there.
    fn floor_sections(
        &self,
        _ctx: &PatternCtx<'_>,
        _params: &RoughingParams,
        _schedule: &[RoughingLevel],
    ) -> Result<Vec<(RoughingLevel, AdaptiveSection)>, PlanError> {
        Ok(Vec::new())
    }

    /// Whether the family can insert extra depths for narrowing enclosed pockets.
    fn refines_sloping_pockets(&self) -> bool {
        false
    }

    /// Whether lifting is identical to the supplied chart, so the planner
    /// can also emit analytic curves directly in that chart.
    fn uses_chart_lift(&self) -> bool {
        false
    }

    /// Depth below the closed rim at a cutter station, when greater than 2.5 diameters.
    fn deep_cavity_depth(
        &self,
        _ctx: &PatternCtx<'_>,
        _at: Point2,
        _depth: f64,
    ) -> Result<Option<f64>, PlanError> {
        Ok(None)
    }

    /// Lift an unwrapped chart coordinate to a part-frame position and tool axis.
    fn lift(&self, ctx: &PatternCtx<'_>, at: Point2, depth: f64) -> Result<ChartPoint, PlanError> {
        ctx.chart.lift(at, depth).map_err(|err| {
            PlanError::new(
                ctx.op,
                Stage::Chart,
                None,
                PlanErrorKind::InvalidInput,
                err.to_string(),
            )
        })
    }
}

/// Stock sections normal to one fixed tool axis. The chart can have any
/// part-frame orientation. The part shadow protects geometry above the tip,
/// including overhangs that are absent from a horizontal slice of the part.
pub struct PlanarLevels<'a> {
    /// Retained tessellated part, in part coordinates.
    pub part: &'a TriMesh,
}

/// A cylindrical bore section to leave for the dedicated hole operation.
///
/// The bore keeps material for its hole operation only where its own wall
/// encloses it: at a level, the part of its disc inside the wall that stands
/// above the tool tip. Where the wall stops below `top`, as on a sloped
/// entry or where a pocket or step cuts into the rim, the stock over that
/// side is ordinary stock. Without wall faces the whole disc is kept from
/// `bottom` to `top`.
#[derive(Debug, Clone)]
pub struct PlanarBore {
    /// Centre in chart millimetres.
    pub centre: Point2,
    /// Finished radius in millimetres.
    pub radius: f64,
    /// Nominal upper end in the chart.
    pub top: f64,
    /// Nominal lower end in the chart.
    pub bottom: f64,
    /// The hole's wall faces in the retained part mesh. They may include the
    /// walls of the hole's other diameters; only those between `bottom` and
    /// `top` bound this one.
    pub walls: Vec<FaceId>,
}

/// Upward-facing horizontal shelf in the setup.
#[derive(Debug, Deserialize)]
pub struct PlanarFloor {
    /// Nominal floor elevation before stock allowance.
    pub z: f64,
    /// Retained mesh faces at this elevation.
    pub faces: Vec<FaceId>,
}

struct WithFeatures<'a> {
    planar: &'a PlanarLevels<'a>,
    bores: &'a [PlanarBore],
    floors: &'a [PlanarFloor],
    picked_floor: Option<&'a Region2>,
}

impl PlanarLevels<'_> {
    /// Keep stock within dedicated cylindrical bore regions.
    pub fn reserving_bores<'a>(&'a self, bores: &'a [PlanarBore]) -> impl LevelFamily + 'a {
        self.with_features(bores, &[], None)
    }

    /// Reserve dedicated bore stock and land at the bottom allowance above
    /// each intermediate flat floor, given in the operation chart. A picked
    /// floor bounds cutter fit when the operation region also includes air access.
    pub fn with_features<'a>(
        &'a self,
        bores: &'a [PlanarBore],
        floors: &'a [PlanarFloor],
        picked_floor: Option<&'a Region2>,
    ) -> impl LevelFamily + 'a {
        WithFeatures {
            planar: self,
            bores,
            floors,
            picked_floor,
        }
    }
}

impl LevelFamily for WithFeatures<'_> {
    fn deep_cavity_depth(
        &self,
        ctx: &PatternCtx<'_>,
        at: Point2,
        depth: f64,
    ) -> Result<Option<f64>, PlanError> {
        self.planar.deep_cavity_depth(ctx, at, depth)
    }

    fn refines_sloping_pockets(&self) -> bool {
        self.planar.refines_sloping_pockets()
    }

    fn uses_chart_lift(&self) -> bool {
        self.planar.uses_chart_lift()
    }

    fn levels(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
    ) -> Result<Vec<RoughingLevel>, PlanError> {
        self.planar.levels(ctx, params)
    }

    fn floor_sections(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
        schedule: &[RoughingLevel],
    ) -> Result<Vec<(RoughingLevel, AdaptiveSection)>, PlanError> {
        let tolerance = ctx.tolerance.total();
        let axial_epsilon = (tolerance / 5.0).min(params.bottom_allowance / 4.0);
        let work: Vec<_> = self
            .floors
            .iter()
            .filter_map(|floor| {
                let depth = floor.z + params.bottom_allowance;
                let index = schedule.partition_point(|level| level.depth >= depth - 1e-8);
                let preceding = schedule.get(index)?;
                (depth < preceding.top - axial_epsilon).then_some((
                    RoughingLevel {
                        depth,
                        top: preceding.top,
                    },
                    floor,
                ))
            })
            .collect();
        if schedule.len() + work.len() > MAX_LEVELS {
            return Err(geometry_error(
                ctx,
                params.floor,
                "Intermediate shelf cuts exceed the axial level budget.",
            ));
        }
        work.par_iter()
            .map(|&(level, floor)| {
                let options = OffsetOptions {
                    tolerance_mm: (tolerance / 20.0).min(0.005),
                };
                let geometry = |err| geometry_error(ctx, level.depth, err);
                let frame = plane_frame(ctx, level.depth)?.inverse();
                let mesh = self.planar.part;
                let triangles = floor
                    .faces
                    .iter()
                    .flat_map(|&face| {
                        mesh.face_triangle_ranges(face)
                            .iter()
                            .cloned()
                            .flatten()
                            .map(|i| {
                                mesh.triangles()[i as usize].map(|index| {
                                    frame
                                        .apply_point(PointIn::new(mesh.vertices()[index as usize]))
                                        .into_inner()
                                        .truncate()
                                })
                            })
                    })
                    .collect::<Vec<_>>();
                let shelf = Region2::union_triangles(&triangles, options).map_err(|err| {
                    geometry(format!("Building the floor roughing extent: {err}"))
                })?;
                let mut section = self.planar.section_with_features(
                    ctx,
                    level,
                    params,
                    self.bores,
                    self.floors,
                    None,
                )?;
                let radius = ctx.cutter.profile().max_radius();
                let extent = shelf
                    .offset(radius + tolerance, options)
                    .map_err(|err| geometry(format!("Offsetting the floor extent: {err}")))?
                    .region;
                let stock_bounds = section.stock.bounds();
                let mut contours = Vec::new();
                for component in section.centre_domain.components() {
                    let bounds = component.outer.bounds();
                    if !bounds.intersects(&shelf.bounds()) {
                        continue;
                    }
                    let paths = || {
                        std::iter::once(component.outer.clone())
                            .chain(component.holes.iter().cloned())
                    };
                    let region = Region2::from_contours(paths().collect(), options.tolerance_mm)
                        .map_err(|err| geometry(format!("Building a floor approach: {err}")))?;
                    let overlap = region
                        .boolean(&shelf, BooleanOp::Intersection, options)
                        .map_err(|err| geometry(format!("Finding the floor approaches: {err}")))?;
                    if overlap.region.components().is_empty() {
                        continue;
                    }
                    if floor.faces.len() > 1
                        || !stock_bounds.contains_point(bounds.min)
                        || !stock_bounds.contains_point(bounds.max)
                    {
                        // Retain air-side access and access around separate
                        // coplanar faces sharing this clearing component.
                        contours.extend(paths());
                    } else {
                        let clipped = region
                            .boolean(&extent, BooleanOp::Intersection, options)
                            .map_err(|err| {
                                geometry(format!("Limiting the floor approaches: {err}"))
                            })?;
                        contours.extend(clipped.region.components().iter().flat_map(|component| {
                            std::iter::once(component.outer.clone())
                                .chain(component.holes.iter().cloned())
                        }));
                    }
                }
                section.centre_domain = Region2::from_contours(contours, options.tolerance_mm)
                    .map_err(|err| geometry(format!("Combining floor approaches: {err}")))?;
                section.removable = section
                    .removable
                    .boolean(&shelf, BooleanOp::Intersection, options)
                    .map_err(|err| {
                        geometry(format!("Limiting the floor roughing material: {err}"))
                    })?
                    .region;
                Ok((level, section))
            })
            .collect()
    }

    fn section(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        params: &RoughingParams,
    ) -> Result<AdaptiveSection, PlanError> {
        self.planar.section_with_features(
            ctx,
            level,
            params,
            self.bores,
            self.floors,
            self.picked_floor,
        )
    }
}

impl LevelFamily for PlanarLevels<'_> {
    fn deep_cavity_depth(
        &self,
        ctx: &PatternCtx<'_>,
        at: Point2,
        depth: f64,
    ) -> Result<Option<f64>, PlanError> {
        let mut low = depth + 5.0 * ctx.cutter.profile().max_radius();
        let inverse = plane_frame(ctx, 0.0)?.inverse();
        let mut high = self
            .part
            .vertices()
            .iter()
            .map(|&point| inverse.apply_point(PointIn::new(point)).into_inner().z)
            .fold(f64::NEG_INFINITY, f64::max);
        if high <= low {
            return Ok(None);
        }
        let tolerance_mm = (ctx.tolerance.share(ToleranceStage::Contact) / 8.0).min(0.005);
        let enclosed = |z| {
            let shadow = projected_shadow(
                self.part,
                plane_frame(ctx, z)?,
                &[],
                z,
                0.0,
                OffsetOptions { tolerance_mm },
            )
            .map_err(|error| geometry_error(ctx, z, error.to_string()))?;
            Ok::<_, PlanError>(
                shadow.signed_clearance(at) < -tolerance_mm
                    && shadow
                        .components()
                        .iter()
                        .flat_map(|component| &component.holes)
                        .any(|hole| hole.winding_number(at) != 0),
            )
        };
        // Use actual retaining geometry. The incoming blank and a picked
        // containment boundary can both make an open cut appear enclosed.
        if !enclosed(low)? {
            return Ok(None);
        }
        // Projected shadows are nested as the section rises. The cavity rim
        // is where the station first connects to the exterior.
        while high - low > 0.05 {
            let mid = low.midpoint(high);
            if enclosed(mid)? {
                low = mid;
            } else {
                high = mid;
            }
        }
        Ok(Some(low - depth))
    }

    fn refines_sloping_pockets(&self) -> bool {
        true
    }

    fn uses_chart_lift(&self) -> bool {
        true
    }

    fn levels(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
    ) -> Result<Vec<RoughingLevel>, PlanError> {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let stock = ctx.stock.ok_or_else(|| missing_stock(ctx))?;
        let frame = plane_frame(ctx, 0.0)?;
        let floor = params.floor + params.bottom_allowance;
        if !floor.is_finite()
            || !params.stepdown.is_finite()
            || params.stepdown <= 0.0
            || !params.bottom_allowance.is_finite()
            || params.bottom_allowance < 0.0
        {
            return Err(error(
                ctx,
                Stage::Pattern,
                PlanErrorKind::InvalidInput,
                params.floor,
                "Roughing needs a finite floor, nonnegative bottom allowance and positive stepdown.",
            ));
        }
        // A picked region still schedules from the incoming material.
        // Its local sections decide where to cut at each scheduled level.
        let [bottom, top] = if ctx.region.is_some() {
            let origin = frame.apply_point(PointIn::new(Point3::ZERO)).into_inner();
            let axis = frame
                .apply_unit(chipwise_geom::UnitIn::new(Unit3::Z))
                .into_inner();
            crate::stock_extent(stock, origin, axis)
        } else {
            stock.material_extent_in(&frame, Unit3::Z)
        }
        .map_err(|err| geometry_error(ctx, floor, format!("Reading the roughing stock: {err}")))?
        .ok_or_else(|| empty_stock(ctx, floor))?;
        if !top.is_finite() || !bottom.is_finite() {
            return Err(geometry_error(
                ctx,
                floor,
                "Cannot read the depth range of the incoming stock.",
            ));
        }
        if floor < bottom - ctx.tolerance.total() {
            return Err(error(
                ctx,
                Stage::Pattern,
                PlanErrorKind::InvalidInput,
                floor,
                "The roughing floor is below the bottom of the incoming stock.",
            ));
        }
        if top <= floor {
            return Err(empty_stock(ctx, floor));
        }
        let requested = (top - floor) / params.stepdown;
        if !requested.is_finite() || requested.ceil() > MAX_LEVELS as f64 {
            return Err(error(
                ctx,
                Stage::Pattern,
                PlanErrorKind::InvalidInput,
                floor,
                "The roughing stepdown generates more than 10,000 levels. Increase stepdown or split the operation.",
            ));
        }
        let mut levels = Vec::with_capacity(requested.ceil() as usize);
        let mut previous = top;
        let axial_roundoff = 16.0 * f64::EPSILON * top.abs().max(floor.abs()).max(1.0);
        for i in 1..=(requested.ceil() as usize).max(1) {
            let next = top - params.stepdown * i as f64;
            let depth = if next <= floor + axial_roundoff {
                floor
            } else {
                next
            };
            if depth >= previous {
                return Err(geometry_error(
                    ctx,
                    depth,
                    "Stepdown is below chart-coordinate resolution.",
                ));
            }
            levels.push(RoughingLevel {
                depth,
                top: previous,
            });
            previous = depth;
            if depth == floor {
                break;
            }
        }
        Ok(levels)
    }

    fn section(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        params: &RoughingParams,
    ) -> Result<AdaptiveSection, PlanError> {
        self.section_with_features(ctx, level, params, &[], &[], None)
    }
}

impl PlanarLevels<'_> {
    fn section_with_features(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        params: &RoughingParams,
        bores: &[PlanarBore],
        floors: &[PlanarFloor],
        picked_floor: Option<&Region2>,
    ) -> Result<AdaptiveSection, PlanError> {
        let started = std::time::Instant::now();
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let incoming = ctx.stock.ok_or_else(|| missing_stock(ctx))?;
        let frame = plane_frame(ctx, level.depth)?;
        let radius = ctx.cutter.profile().max_radius();
        if !params.radial_allowance.is_finite() || params.radial_allowance < 0.0 {
            return Err(error(
                ctx,
                Stage::Pattern,
                PlanErrorKind::InvalidInput,
                level.depth,
                "Roughing needs a finite nonnegative radial allowance.",
            ));
        }
        let geometry = |detail| geometry_error(ctx, level.depth, detail);
        let pitch = ctx.tolerance.total().min(0.1);
        let air_margin = air_margin(radius, pitch);
        let stock = stock_section(ctx, incoming, level.depth)?;
        let stock_time = started.elapsed();

        if stock.components().is_empty() {
            return Ok(AdaptiveSection {
                stock,
                approach_stock: None,
                removable: Region2::default(),
                centre_domain: Region2::default(),
                edges: Vec::new(),
                protected: Region2::default(),
                wall_offset: Region2::default(),
            });
        }
        let options = OffsetOptions {
            tolerance_mm: (ctx.tolerance.share(ToleranceStage::Contact) / 8.0).min(0.005),
        };
        let tol = options.tolerance_mm;
        let shadow = projected_shadow(
            self.part,
            frame,
            floors,
            level.depth,
            params.bottom_allowance,
            options,
        )
        .map_err(|err| geometry(format!("Building the retained part shadow: {err}")))?;
        let shadow_time = started.elapsed() - stock_time;
        // Keep construction of the protected boundary conservative relative
        // to the projected facets and to the operation's tessellation share.
        let reserve = ctx.tolerance.share(ToleranceStage::Tessellation)
            + shadow.approximation().total_error_mm()
            + tol;
        let expand = |region: &Region2, distance| {
            region
                .offset(distance, options)
                .map(|result| result.region)
                .map_err(|err| geometry(format!("Offsetting a roughing boundary: {err}")))
        };
        let combine = |left: &Region2, right: &Region2, op| {
            // A boundary can nearly coincide with the stock or part. Try
            // finer results before refusing the section on a quantized
            // short edge.
            let mut result = left.boolean(right, op, options);
            for finer in [8.0, 64.0] {
                if !matches!(
                    result,
                    Err(Plane2dError::Topology(_) | Plane2dError::Resolution(_))
                ) {
                    break;
                }
                result = left.boolean(
                    right,
                    op,
                    OffsetOptions {
                        tolerance_mm: tol / finer,
                    },
                );
            }
            result
                .map(|result| result.region)
                .map_err(|err| geometry(format!("Combining roughing sections ({op:?}): {err}")))
        };
        let extents = bore_extents(
            bores,
            self.part,
            frame,
            level.depth,
            ctx.cutter.flute_length(),
            tol,
        );
        let reserve_bores = |region, radius| {
            reserve_bores(region, &extents, radius, options)
                .map_err(|err| geometry(format!("Reserving stock for the bore operations: {err}")))
        };
        let part_reserved =
            reserve_bores(expand(&shadow, params.radial_allowance + reserve)?, 0.0)?;
        let cutter_keep_out = reserve_bores(
            expand(&shadow, radius + params.radial_allowance + reserve)?,
            radius,
        )?;
        // At the floor, a pick the tool cannot get into is refused. One the
        // part fills at this depth holds nothing to reach: a boundary picked
        // on a rim, whose own floor lies above the operation's, ends there.
        if let Some(extent) = picked_floor.or(ctx.region)
            && level.depth == params.floor + params.bottom_allowance
            && combine(extent, &cutter_keep_out, BooleanOp::Difference)?
                .components()
                .is_empty()
            && !combine(
                &combine(&stock, extent, BooleanOp::Intersection)?,
                &part_reserved,
                BooleanOp::Difference,
            )?
            .components()
            .is_empty()
        {
            return Err(error(
                ctx,
                Stage::Pattern,
                PlanErrorKind::PickedRoughingFloorUnreachable,
                level.depth,
                super::UNREACHABLE_PICKED_FLOOR,
            ));
        }
        let approach_stock = if ctx.region.is_some()
            && let Some(bounds) = incoming.material_bounds()
        {
            let inverse = frame.inverse().to_matrix();
            let half = bounds.extent() * 0.5;
            let reach = (inverse.x_axis.truncate().abs() * half.x
                + inverse.y_axis.truncate().abs() * half.y
                + inverse.z_axis.truncate().abs() * half.z)
                .truncate();
            let center = inverse.transform_point3(bounds.center()).truncate();
            Some(
                Region2::rectangle(center - reach, center + reach)
                    .map_err(|err| geometry(err.to_string()))?,
            )
        } else {
            None
        };
        let (protected, wall_offset) = if let Some(extent) = ctx.region {
            // The section measures cutting load at the tip plane. Above it,
            // a flipped or rough-cut blank may still have uncut overhangs.
            // Reserve the enclosure beyond the pick over the entire flute.
            let enclosure = approach_stock.as_ref().unwrap_or(&stock);
            let outside = combine(enclosure, extent, BooleanOp::Difference)?;
            (
                combine(&part_reserved, &outside, BooleanOp::Union)?,
                combine(
                    &cutter_keep_out,
                    &expand(&outside, radius + tol)?,
                    BooleanOp::Union,
                )?,
            )
        } else {
            (part_reserved.clone(), cutter_keep_out)
        };
        let removable = match ctx.region {
            // The same set as stock minus protected. Subtracting the part from
            // the clipped stock avoids a difference against boundaries that
            // coincide with the stock's own.
            Some(extent) => combine(
                &combine(&stock, extent, BooleanOp::Intersection)?,
                &part_reserved,
                BooleanOp::Difference,
            )?,
            None => combine(&stock, &protected, BooleanOp::Difference)?,
        };
        let edges = classify_open_edges(
            &removable,
            &stock,
            tol + removable.approximation().total_error_mm(),
        )
        .map_err(|err| geometry(format!("Classifying open roughing edges: {err}")))?;
        let mut air_envelope = expand(&stock, air_margin)?;
        if let Some(extent) = ctx.region {
            // A selected region also bounds air travel, so approaches and
            // links stay beside it instead of circling the whole stock.
            air_envelope = combine(
                &air_envelope,
                &expand(extent, air_margin)?,
                BooleanOp::Intersection,
            )?;
        }
        let centre_domain = combine(&air_envelope, &wall_offset, BooleanOp::Difference)?;
        if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
            let offsets_time = started.elapsed() - stock_time - shadow_time;
            eprintln!(
                "roughing {} depth {:.3} mm sections: stock {:.3} ms, shadow {:.3} ms, offsets and edges {:.3} ms",
                ctx.op.0,
                level.depth,
                stock_time.as_secs_f64() * 1_000.0,
                shadow_time.as_secs_f64() * 1_000.0,
                offsets_time.as_secs_f64() * 1_000.0,
            );
        }
        Ok(AdaptiveSection {
            stock,
            approach_stock,
            removable,
            centre_domain,
            edges,
            protected,
            wall_offset,
        })
    }
}

/// Where stock may stand above the plane at `depth` (#483): what the stock
/// reads as standing more than its sampling error above the plane, and
/// every column whose surface the samples put within that error of the
/// plane, above or below it.
///
/// A sampled stock reads a surface only on its rays. A surface that is not
/// flat, such as the cusps an earlier cut on another axis leaves, can rise
/// above the plane between the rays while every ray reads it below, and a
/// tool at this depth then meets it. So within the error of the plane only
/// a column the stock's cutting history proves empty counts as clear: a
/// floor cut by a flat end mill on this axis at or below the plane, or a
/// cell an earlier cut on any axis swept from the plane up through the
/// error and a further error (#522). Equal samples are not that proof.
pub fn standing_above(
    ctx: &PatternCtx<'_>,
    stock: &dyn chipwise_stockview::StockView,
    depth: f64,
    clip: Option<Aabb2>,
    pitch: f64,
) -> Result<Region2, PlanError> {
    let read = |error: StockError| {
        geometry_error(ctx, depth, format!("Reading the stock above a level: {error}"))
    };
    let band = stock.sampling_error();
    let above = stock
        .section_above(&plane_frame(ctx, depth + band)?, clip, pitch)
        .map_err(read)?
        .region
        .clone();
    if band <= 0.0 {
        return Ok(above);
    }
    let near = stock
        .section_near(&plane_frame(ctx, depth)?, clip, pitch, band)
        .map_err(read)?
        .region
        .clone();
    union(ctx, depth, &above, &near)
}

/// The union of the stock read above a level and the stock read near it.
/// Both come from samples on the same lattice, so their boundaries can run
/// together; a finer tolerance, then `near` grown by a hair more, separates
/// them. Growing `near` only adds stock.
fn union(
    ctx: &PatternCtx<'_>,
    depth: f64,
    above: &Region2,
    near: &Region2,
) -> Result<Region2, PlanError> {
    if above.components().is_empty() {
        return Ok(near.clone());
    }
    if near.components().is_empty() {
        return Ok(above.clone());
    }
    let tolerance = (ctx.tolerance.share(ToleranceStage::Contact) / 8.0).min(0.005);
    let join = |near: &Region2| {
        [1.0, 8.0, 64.0].into_iter().find_map(|finer| {
            let options = OffsetOptions {
                tolerance_mm: tolerance / finer,
            };
            above
                .boolean(near, BooleanOp::Union, options)
                .ok()
                .map(|result| result.region)
        })
    };
    if let Some(joined) = join(near) {
        return Ok(joined);
    }
    let options = OffsetOptions {
        tolerance_mm: tolerance,
    };
    near.offset(4.0 * tolerance, options)
        .ok()
        .and_then(|grown| join(&grown.region))
        .ok_or_else(|| {
            geometry_error(
                ctx,
                depth,
                "Joining stock sections: their boundaries could not be separated".to_owned(),
            )
        })
}

/// How far (mm) a tool centre of `radius` may stand off a level's stock
/// section: its reach, then air as wide as the narrowest strip the kernel
/// enters (#569). Beside an open edge of the stock the free width is the
/// stock's width there plus this air, so it is never under the minimum
/// clearing width however thin that stock is, and open stock is not left
/// as if it stood in a slot. At least four sampling pitches of air.
pub fn air_margin(radius: f64, pitch: f64) -> f64 {
    let room =
        chipwise_adaptive::min_strip_room(radius, chipwise_adaptive::min_clearing_width(radius));
    radius + room.max(4.0 * pitch)
}

/// The planar section of `stock` at a roughing level's depth, within the
/// window a picked operation plans in. Levels are sectioned from the
/// operation's incoming stock when they are scheduled and from the stock as
/// it then stands when each is cut.
pub fn stock_section(
    ctx: &PatternCtx<'_>,
    stock: &dyn chipwise_stockview::StockView,
    depth: f64,
) -> Result<Region2, PlanError> {
    let frame = plane_frame(ctx, depth)?;
    let radius = ctx.cutter.profile().max_radius();
    let pitch = ctx.tolerance.total().min(0.1);
    let air_margin = air_margin(radius, pitch);
    // Centres in a picked operation stay inside the footprint plus
    // air_margin. Include the reach of their full cutter so the window
    // cannot create a false opening or hide material at a cut.
    let window = ctx
        .region
        .map(|extent| extent.bounds().expanded(air_margin + radius + pitch));
    let read_error = |err: StockError, what: &str| match err {
        StockError::LimitExceeded(reason) => {
            let location = ctx.region.map_or(Point2::ZERO, |region| region.bounds().center());
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                ctx.chart.lift(location, depth).ok().map(|point| point.point),
                PlanErrorKind::StockSectionLimit,
                format!("{reason} at {pitch:.6} mm pitch. Split the floor selection into smaller operations, or increase the job tolerance if the drawing allows it."),
            )
        }
        _ => geometry_error(ctx, depth, format!("Reading the {what}: {err}")),
    };
    let planar = stock
        .section(&frame, window, pitch)
        .map_err(|err| read_error(err, "planar stock section"))?
        .region
        .clone();
    let options = OffsetOptions {
        tolerance_mm: (ctx.tolerance.share(ToleranceStage::Contact) / 8.0).min(0.005),
    };
    // Sideways a footprint is sampled, good to a cell. Grown by one it
    // cannot take real stock off the section; at the edge of a cut it
    // leaves a rim of air that thin.
    let grown = |region: &Region2| region.offset(pitch, options).map(|grown| grown.region);
    // Where the samples put the stock's surface within their error of the
    // plane, it may stand above the plane between them, unless a flat cut
    // on this axis proves the column a floor (see [standing_above]). That
    // holds whether or not the plane itself reads as stock.
    let band = stock.sampling_error();
    let near = if band > 0.0 {
        let near = stock
            .section_near(&frame, window.map(|w| w.expanded(pitch)), pitch, band)
            .map_err(|err| read_error(err, "stock near a level"))?
            .region
            .clone();
        if near.components().is_empty() {
            near
        } else {
            grown(&near).map_err(|err| {
                geometry_error(ctx, depth, format!("Growing the stock near a level: {err}"))
            })?
        }
    } else {
        Region2::default()
    };
    if planar.components().is_empty() {
        return Ok(near);
    }
    // A cut made at this depth, by this operation or an earlier one, leaves
    // the stock's surface in the plane itself, where the planar section
    // still reads it as stock. What stands more than the sampling error
    // above the plane is material for a tip at this depth; nearer the plane,
    // `near` decides.
    let clip = window.unwrap_or(planar.bounds()).expanded(pitch);
    let above_frame = plane_frame(ctx, depth + band)?;
    let visible = match stock.section_above(&above_frame, Some(clip), pitch) {
        Ok(above) => match grown(&above.region) {
            Ok(above) => [1.0, 8.0, 64.0]
                .into_iter()
                .find_map(|finer| {
                    let options = OffsetOptions {
                        tolerance_mm: options.tolerance_mm / finer,
                    };
                    planar
                        .boolean(&above, BooleanOp::Intersection, options)
                        .ok()
                        .map(|result| result.region)
                })
                // The cut floor then counts as stock: a pass through air,
                // never a missed one.
                .unwrap_or_else(|| planar.clone()),
            Err(_) => planar.clone(),
        },
        Err(_) => planar.clone(),
    };
    union(ctx, depth, &visible, &near)
}

/// How much of a bore's disc holds material for its hole operation at one
/// level.
#[derive(Debug, Clone, PartialEq)]
enum BoreExtent {
    /// The whole disc.
    Whole,
    /// The part of the disc within its wall above the tip: the hull of
    /// these arcs of its rim, in radians counterclockwise from +X, each
    /// `(start, end)` with `start < end`, in order, disjoint and spanning
    /// less than a turn.
    Within(Vec<(f64, f64)>),
}

/// The bores the cutter must keep out of with its tip at `depth`, and how
/// much of each.
///
/// The flutes reach up from the tip, so a bore counts when it overlaps that
/// reach axially. Within it, a hole's material is what its wall encloses
/// above the tip: where the wall stands above the tip all round, the whole
/// disc; where only part of it does, the hull of that part of the rim, so a
/// cutter at this depth can clear the stock that stands over the open side
/// of a sloped or broken-out mouth; with no wall above the tip, nothing. A
/// bore with no wall faces between its ends keeps its whole disc.
fn bore_extents<'a>(
    bores: &'a [PlanarBore],
    part: &TriMesh,
    frame: PlaneFrame,
    depth: f64,
    flute_length: f64,
    tol: f64,
) -> Vec<(&'a PlanarBore, BoreExtent)> {
    const TURN: f64 = std::f64::consts::TAU;
    let inverse = frame.inverse();
    let scale = part.bounds().extent().length().max(depth.abs()).max(1.0);
    // Points within roundoff of the tip plane are on it, as for the shadow.
    let on_plane = 16.0 * f64::EPSILON * scale;
    // Ends of another diameter's wall touch this one's span only at a shared
    // shoulder.
    let shoulder = 1e-4_f64.max(on_plane);
    bores
        .iter()
        .filter(|bore| depth < bore.top && depth + flute_length > bore.bottom)
        .filter_map(|bore| {
            let mut walled = false;
            let mut arcs = Vec::new();
            for &face in &bore.walls {
                for index in part.face_triangle_ranges(face).iter().cloned().flatten() {
                    let points = part.triangles()[index as usize].map(|vertex| {
                        inverse
                            .apply_point(PointIn::new(part.vertices()[vertex as usize]))
                            .into_inner()
                    });
                    let (low, high) = points
                        .iter()
                        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), p| {
                            (low.min(p.z + depth), high.max(p.z + depth))
                        });
                    if high <= bore.bottom + shoulder || low >= bore.top - shoulder {
                        continue;
                    }
                    walled = true;
                    // The triangle's part above the tip, seen from the axis.
                    let mut above = Vec::with_capacity(4);
                    for (a, b) in points.into_iter().zip(points.into_iter().cycle().skip(1)) {
                        let (over_a, over_b) = (a.z > on_plane, b.z > on_plane);
                        if over_a {
                            above.push(a.truncate());
                        }
                        if over_a != over_b {
                            let (lo, hi) = if over_a { (b, a) } else { (a, b) };
                            above.push(
                                lo.truncate()
                                    .lerp(hi.truncate(), (on_plane - lo.z) / (hi.z - lo.z)),
                            );
                        }
                    }
                    let mut angles = above.iter().filter_map(|&point| {
                        let offset = point - bore.centre;
                        (offset.length() > tol).then(|| offset.y.atan2(offset.x))
                    });
                    let Some(first) = angles.next() else {
                        continue;
                    };
                    // A facet spans far less than half a turn about its axis.
                    let (low, high) = angles.fold((0.0_f64, 0.0_f64), |(low, high), angle| {
                        let turn = (angle - first + TURN / 2.0).rem_euclid(TURN) - TURN / 2.0;
                        (low.min(turn), high.max(turn))
                    });
                    let start = (first + low).rem_euclid(TURN);
                    arcs.push((start, start + (high - low)));
                }
            }
            if !walled || bore.walls.is_empty() {
                return Some((bore, BoreExtent::Whole));
            }
            // Gaps narrower than the tolerance are seams between facets.
            let gap = (tol / bore.radius.max(tol)).max(1e-9);
            arcs.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut merged: Vec<(f64, f64)> = Vec::new();
            for (start, end) in arcs {
                match merged.last_mut() {
                    Some(last) if start <= last.1 + gap => last.1 = last.1.max(end),
                    _ => merged.push((start, end)),
                }
            }
            // An arc that runs past a full turn closes onto the first ones.
            while merged.len() > 1 {
                let wrapped = merged[merged.len() - 1].1 - TURN;
                if merged[0].0 > wrapped + gap {
                    break;
                }
                let first = merged.remove(0);
                let last = merged.last_mut().expect("two or more arcs");
                last.1 = last.1.max(first.1 + TURN);
            }
            // An arc shorter than the tolerance holds no material.
            merged.retain(|(start, end)| (end - start) * bore.radius > tol);
            match merged.as_slice() {
                [] => None,
                [(start, end)] if end - start >= TURN - gap => Some((bore, BoreExtent::Whole)),
                _ => Some((bore, BoreExtent::Within(merged))),
            }
        })
        .collect()
}

/// `protected` with the cutter's keep-out from every bore in `extents`:
/// each extent grown by `tool_radius` and the tolerance.
fn reserve_bores(
    mut protected: Region2,
    extents: &[(&PlanarBore, BoreExtent)],
    tool_radius: f64,
    options: OffsetOptions,
) -> Result<Region2, Plane2dError> {
    // Where the wall stands above the tip all round, reserve the complete
    // cylindrical footprint, even where the tessellated wall is inscribed
    // in it or a neighbouring pocket interrupts the rim higher up.
    let tol = options.tolerance_mm;
    let mut discs: Vec<_> = extents
        .iter()
        .filter(|(_, extent)| *extent == BoreExtent::Whole)
        // Dilating a union is equivalent to unioning the dilations. Build
        // the discs after the part offset so any tiny openings between an
        // inscribed mesh and the analytic cylinder are already closed.
        .map(|(bore, _)| (bore.centre, bore.radius + tool_radius + tol))
        .collect();
    discs.sort_by(|(a, ar), (b, br)| {
        a.x.total_cmp(&b.x)
            .then(a.y.total_cmp(&b.y))
            .then(br.total_cmp(ar))
    });
    discs.dedup_by_key(|(centre, _)| *centre);
    discs.retain(|&(centre, radius)| {
        protected.signed_clearance_within(centre, radius + tol) < radius + tol
    });
    for (bore, extent) in extents {
        let BoreExtent::Within(arcs) = extent else {
            continue;
        };
        let partial = partial_bore(bore.centre, bore.radius + tol, arcs)?;
        let partial = if tool_radius > 0.0 {
            partial.offset(tool_radius, options)?.region
        } else {
            partial
        };
        protected = protected
            .boolean(&partial, BooleanOp::Union, options)?
            .region;
    }
    if discs.is_empty() {
        return Ok(protected);
    }
    // Batch disjoint circles. Cutters wider than the gap between nearby
    // bores can overlap the enlarged masks, which still need a union.
    let mut disjoint: Vec<(Point2, f64)> = Vec::new();
    let mut overlapping = Vec::new();
    for (centre, radius) in discs {
        if disjoint
            .iter()
            .any(|&(other, r)| centre.distance(other) <= radius + r + tol)
        {
            overlapping.push((centre, radius));
        } else {
            disjoint.push((centre, radius));
        }
    }
    let contours = disjoint
        .into_iter()
        .map(|(centre, radius)| {
            Ok(Region2::circle(centre, radius)?.components()[0]
                .outer
                .clone())
        })
        .collect::<Result<_, Plane2dError>>()?;
    let mask = Region2::from_contours(contours, 0.0)?;
    protected = protected.boolean(&mask, BooleanOp::Union, options)?.region;
    for (centre, radius) in overlapping {
        let disc = Region2::circle(centre, radius)?;
        protected = protected.boolean(&disc, BooleanOp::Union, options)?.region;
    }
    Ok(protected)
}

/// The hull of `arcs` of the circle about `centre`: the arcs joined by the
/// chords across the gaps between them.
fn partial_bore(centre: Point2, radius: f64, arcs: &[(f64, f64)]) -> Result<Region2, Plane2dError> {
    let at = |angle: f64| centre + radius * Point2::new(angle.cos(), angle.sin());
    let mut segments = Vec::new();
    for (index, &(start, end)) in arcs.iter().enumerate() {
        // Quarter turns at most, so no arc's predicates are near-degenerate.
        let pieces = ((end - start) / std::f64::consts::FRAC_PI_2)
            .ceil()
            .max(1.0) as usize;
        let points: Vec<_> = (0..=pieces)
            .map(|piece| at(start + (end - start) * piece as f64 / pieces as f64))
            .collect();
        segments.extend(points.windows(2).map(|pair| Seg2::Arc {
            from: pair[0],
            to: pair[1],
            center: centre,
            ccw: true,
        }));
        segments.push(Seg2::Line {
            from: points[pieces],
            to: at(arcs[(index + 1) % arcs.len()].0),
        });
    }
    Region2::from_contours(vec![Contour2::new(segments, true, 0.0)?], 0.0)
}

fn plane_frame(ctx: &PatternCtx<'_>, depth: f64) -> Result<PlaneFrame, PlanError> {
    let invalid = |message| {
        error(
            ctx,
            Stage::Chart,
            PlanErrorKind::InvalidInput,
            depth,
            message,
        )
    };
    let lift = |at| {
        ctx.chart
            .lift(at, depth)
            .map_err(|err| invalid(err.to_string()))
    };
    if !ctx.chart.uniform_metric() || ctx.chart.period().is_some() {
        return Err(invalid(
            "Planar roughing requires a planar level chart.".into(),
        ));
    }
    let centre = lift(Point2::ZERO)?;
    let x = lift(Point2::X)?.point - centre.point;
    let y = lift(Point2::Y)?.point - centre.point;
    if (x.length() - 1.0).abs() > 1e-8
        || (y.length() - 1.0).abs() > 1e-8
        || x.cross(y).distance(centre.normal.get()) > 1e-8
    {
        return Err(invalid(
            "The level chart must be right-handed and scaled in millimetres.".into(),
        ));
    }
    let x = Unit3::new(x).ok_or_else(|| invalid("Invalid roughing chart X axis.".into()))?;
    let y = Unit3::new(y).ok_or_else(|| invalid("Invalid roughing chart Y axis.".into()))?;
    PlaneFrame::from_axes(centre.point, x, y, 1e-8).map_err(|err| invalid(err.to_string()))
}

fn projected_shadow(
    mesh: &TriMesh,
    frame: PlaneFrame,
    floors: &[PlanarFloor],
    depth: f64,
    bottom_allowance: f64,
    options: OffsetOptions,
) -> Result<Region2, Plane2dError> {
    let inverse = frame.inverse();
    let local: Vec<_> = mesh
        .vertices()
        .iter()
        .map(|&point| inverse.apply_point(PointIn::new(point)).into_inner())
        .collect();
    let mut triangles = Vec::new();
    let mut clip = Vec::with_capacity(4);
    let origin = frame.apply_point(PointIn::new(Point3::ZERO)).into_inner();
    let axial_roundoff = 16.0
        * f64::EPSILON
        * origin
            .abs()
            .max_element()
            .max(mesh.bounds().extent().length())
            .max(1.0);
    let protected_floors: Vec<_> = floors
        .iter()
        .filter(|floor| {
            floor.z <= depth + axial_roundoff && depth < floor.z + bottom_allowance - 1e-8
        })
        .flat_map(|floor| floor.faces.iter().copied())
        .collect();
    for (triangle, face) in mesh.triangles().iter().zip(mesh.face_of()) {
        let points = triangle.map(|index| local[index as usize]);
        if protected_floors.contains(face) {
            triangles.push(points.map(|p| p.truncate()));
            continue;
        }
        // Intersect only the sloping facets with the plane. A horizontal
        // face at tool-tip level has no positive-height protected material.
        clip.clear();
        for (a, b) in points.into_iter().zip(points.into_iter().cycle().skip(1)) {
            let above_a = a.z > axial_roundoff;
            let above_b = b.z > axial_roundoff;
            if above_a {
                clip.push(a.truncate());
            }
            if above_a != above_b {
                // Use the same ordering on both incident triangles so their
                // intersections agree along every shared mesh edge.
                let (lo, hi) = if above_a { (b, a) } else { (a, b) };
                clip.push(
                    lo.truncate()
                        .lerp(hi.truncate(), (axial_roundoff - lo.z) / (hi.z - lo.z)),
                );
            }
        }
        if let [first, rest @ ..] = clip.as_slice() {
            triangles.extend(rest.windows(2).map(|pair| [*first, pair[0], pair[1]]));
        }
    }
    Region2::union_triangles(&triangles, options)
}

fn error(
    ctx: &PatternCtx<'_>,
    stage: Stage,
    kind: PlanErrorKind,
    depth: f64,
    detail: impl Into<String>,
) -> PlanError {
    let location = ctx
        .chart
        .lift(Point2::ZERO, depth)
        .ok()
        .map(|point| point.point);
    PlanError::new(ctx.op, stage, location, kind, detail)
}

fn geometry_error(ctx: &PatternCtx<'_>, depth: f64, detail: impl Into<String>) -> PlanError {
    error(
        ctx,
        Stage::Pattern,
        PlanErrorKind::ToleranceNotAchievable,
        depth,
        detail,
    )
}

fn missing_stock(ctx: &PatternCtx<'_>) -> PlanError {
    error(
        ctx,
        Stage::Pattern,
        PlanErrorKind::InvalidInput,
        ctx.depth,
        "Define the committed incoming stock for roughing.",
    )
}

fn empty_stock(ctx: &PatternCtx<'_>, depth: f64) -> PlanError {
    error(
        ctx,
        Stage::Pattern,
        PlanErrorKind::NoMaterialRemaining,
        depth,
        "No incoming material remains above the roughing floor and bottom allowance.",
    )
}

#[cfg(test)]
mod tests;
