// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Adapted from vendored camlib src/facing.rs (d05c0df).
// See crates/chipwise-geom/src/plane2d/LICENSE.camlib.md.

//! Parallel rows at successive stock sections with certified exterior entry.
//! A programmed floor below retained geometry in the facing region is refused.
//!
//! Rows stop short of a keep-out, and a pass along that boundary clears the
//! scallops the row ends leave. At each level the rows that enter from air
//! come first, then the boundary passes, then any row that starts at a
//! keep-out, whose entry column the boundary pass has cleared.

use chipwise_camcore::{
    chart::StandardChart,
    link::LinkOptions,
    pattern::{DirectionHint, LineDirection, ParallelLines, Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_cutter::{Assembly, CutterShape};
use chipwise_geom::{
    Aabb2, Point2, Point3, PointIn, Region2, TriMesh, Unit3, Vec2,
    plane2d::{
        BooleanOp, EdgeKind, LeadEnd, LeadLine, LeadRequest, OffsetOptions, OffsetSide, Seg2,
        classify_open_edges, lead_at,
    },
};
use chipwise_stockview::{PlaneFrame, StockView};
use chipwise_toolpath::{Feed, MoveKind, PoseSample};

/// One-way cut direction with a clockwise spindle and increasing row offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CutDirection {
    /// Travel against the chart tangent with the uncut strip on the right.
    Climb,
    /// Travel along the chart tangent with the uncut strip on the left.
    Conventional,
}

/// Facing dimensions in chart coordinates and millimetres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FacingParams {
    /// Final signed chart level.
    pub floor: f64,
    /// Maximum axial removal at any level.
    pub stepdown: f64,
    /// Maximum transverse spacing between rows.
    pub stepover: f64,
    /// Pass angle from chart X toward chart Y, in radians.
    pub angle: f64,
    /// One-way or alternating scan rows.
    pub direction: LineDirection,
    /// Cutting direction for one-way rows.
    pub cut_direction: CutDirection,
    /// Transverse stock silhouette overhang.
    pub overhang: f64,
    /// Minimum distance beyond the stock along the outgoing row.
    pub lead_off: f64,
    /// Optional depth reserved for the final pass.
    pub finish_depth: Option<f64>,
    /// Cutting feed for the reserved final pass; the row feed when absent.
    pub finish_feed_mm_min: Option<f64>,
}

/// Stock-driven facing pattern. Use with a planar chart and [link_options].
///
/// Exact chart poses preserve the programmed floor through clearance checking.
/// The incoming pipeline stock takes precedence over the optional blank.
pub struct Facing<'a> {
    /// Programmed geometry.
    pub params: FacingParams,
    /// Programmed feed for the cutting rows.
    pub feed_mm_min: f64,
    /// Retained part mesh, in the same frame as the chart.
    pub part: &'a TriMesh,
    /// Fallback when there is no stock view in the planning environment.
    pub blank: Option<&'a dyn StockView>,
    /// Part-frame solids no tool may enter, such as a block guarding a datum
    /// pad. Empty when there are none.
    pub keep_outs: &'a [TriMesh],
    /// The mounted assembly. Its widest radius beside each keep-out sets the
    /// clearance there. Without it the cutter radius is used.
    pub assembly: Option<&'a Assembly>,
    /// Part-frame points on a picked face. When given, the cutter stands off
    /// part material above each level instead of refusing it, and only the
    /// stock connected to these points is faced.
    pub stand_off: &'a [Point3],
}

const AIR_GAP: f64 = 0.4;
/// Reported when keep-outs leave no facing row at any level.
pub const KEEP_OUTS_COVER: &str =
    "The keep-outs cover the whole facing region, so no facing row can run.";

/// Distance in mm the cutter keeps from a keep-out. Finishing passes that a
/// keep-out clips keep more, so they meet faced stock.
const KEEP_OUT_CLEARANCE: f64 = 0.1;
const MAX_ROWS: usize = 1_000_000;

/// Link through the row's programmed air entry, with full retracts for one-way cuts.
pub fn link_options(direction: LineDirection) -> LinkOptions {
    LinkOptions {
        entry: chipwise_camcore::link::EntryOptions {
            styles: Vec::new(),
            ..Default::default()
        },
        transfers: chipwise_camcore::link::TransferOptions {
            exterior_row_links: true,
            full_retract_between_pieces: direction == LineDirection::OneWay,
            ..Default::default()
        },
        stock: chipwise_camcore::link::StockOptions {
            // Row starts carry the air gap explicitly. Clearances for the
            // shorter exit are checked at the operation's geometric tolerance.
            margin: 0.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

impl Pattern for Facing<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let params = self.params;
        let tolerance = ctx.tolerance.total();
        let at_floor = ctx
            .chart
            .lift(Point2::ZERO, params.floor)
            .or_else(|_| ctx.chart.lift(Point2::ZERO, 0.0))
            .ok()
            .map(|p| p.point);
        let error = |kind, message| PlanError::new(ctx.op, Stage::Pattern, at_floor, kind, message);
        let invalid = |message: &str| error(PlanErrorKind::InvalidInput, message.to_owned());
        let geometry_error = |message| error(PlanErrorKind::ToleranceNotAchievable, message);
        let section_error = |(kind, message): (PlanErrorKind, String)| error(kind, message);

        let radius = ctx.cutter.profile().max_radius();
        if !matches!(ctx.cutter.shape(), CutterShape::Flat { .. }) {
            return Err(invalid(
                "Select a flat cutter to face to the programmed height.",
            ));
        }
        if !(params.floor.is_finite()
            && params.angle.is_finite()
            && params.stepdown.is_finite()
            && params.stepdown > 0.0
            && params.stepover.is_finite()
            && params.stepover > 0.0
            && params.stepover <= 2.0 * radius
            && params.overhang.is_finite()
            && params.overhang >= 0.0
            && params.lead_off.is_finite()
            && params.lead_off >= 0.0
            && params
                .finish_depth
                .is_none_or(|d| d.is_finite() && d > 0.0 && d <= params.stepdown)
            && params
                .finish_feed_mm_min
                .is_none_or(|feed| feed.is_finite() && feed > 0.0)
            && self.feed_mm_min.is_finite()
            && self.feed_mm_min > 0.0)
        {
            return Err(invalid(
                "Supply a finite floor and angle, positive stepdown and feeds, stepover at most the cutter diameter, nonnegative overhang and lead-off, and a positive finish depth at most the stepdown.",
            ));
        }
        if !ctx.chart.uniform_metric() || ctx.chart.period().is_some() {
            return Err(error(
                PlanErrorKind::UnsupportedChart,
                "Facing needs a planar stock-section chart.".into(),
            ));
        }
        let stock = ctx
            .stock
            .or(self.blank)
            .ok_or_else(|| invalid("Define the incoming stock for facing."))?;
        let frame = plane_at(ctx, 0.0).map_err(section_error)?;
        let local = frame.inverse();
        let (sin, cos) = params.angle.sin_cos();
        let tangent = Vec2::new(cos, sin);
        let mut top = f64::NEG_INFINITY;
        let mut bottom = f64::INFINITY;
        let mut along = [f64::INFINITY, f64::NEG_INFINITY];
        let extent = |direction| stock.material_extent_in(&frame, direction);
        let row =
            Unit3::new(tangent.extend(0.0)).ok_or_else(|| invalid("Invalid facing angle."))?;
        if let (Ok(depth), Ok(rows)) = (extent(Unit3::Z), extent(row)) {
            if let Some(([low, high], rows)) = depth.zip(rows) {
                (bottom, top, along) = (low, high, rows);
            }
        } else if let Some(bounds) = stock.material_bounds() {
            let mut include = |point| {
                let point = local.apply_point(PointIn::new(point)).into_inner();
                top = top.max(point.z);
                bottom = bottom.min(point.z);
                let station = tangent.dot(point.truncate());
                along = [along[0].min(station), along[1].max(station)];
            };
            // The enclosure can extend the rows or introduce empty levels.
            // Actual sections and swept clearance still use the carried stock.
            for x in [bounds.min.x, bounds.max.x] {
                for y in [bounds.min.y, bounds.max.y] {
                    for z in [bounds.min.z, bounds.max.z] {
                        include(Point3::new(x, y, z));
                    }
                }
            }
        }
        if !top.is_finite() || !bottom.is_finite() {
            return Err(error(
                PlanErrorKind::NoMaterialRemaining,
                "There is no incoming material to face.".into(),
            ));
        }
        if params.floor < bottom - tolerance {
            return Err(invalid(
                "The facing floor is below the bottom of the incoming stock.",
            ));
        }
        if top - params.floor <= tolerance {
            return Err(error(
                PlanErrorKind::NoMaterialRemaining,
                "No stock remains above the facing floor within tolerance.".into(),
            ));
        }
        let levels = levels(top, params)
            .ok_or_else(|| invalid("The stepdown generates too many facing levels."))?;
        if levels
            .iter()
            .copied()
            .scan(top, |previous, depth| {
                let engagement = *previous - depth;
                *previous = depth;
                Some(engagement)
            })
            .any(|depth| depth > ctx.cutter.flute_length() + tolerance)
        {
            return Err(invalid(
                "A facing level would exceed the cutter's usable flute length. Reduce the stepdown.",
            ));
        }

        let section_pitch = (params.stepover / 8.0).min(0.1).max(tolerance.min(0.01));
        // What a level faces is the stock standing above it. A slice of the
        // stock at the level's own depth cannot tell a floor an earlier
        // operation cut to that depth from stock (#139).
        let section = |depth| {
            stock
                .section_above(
                    &plane_at(ctx, depth).map_err(section_error)?,
                    None,
                    section_pitch,
                )
                .map_err(|e| geometry_error(e.to_string()))
        };
        let at_finish = section(params.floor)?;
        if at_finish.region.components().is_empty() {
            return Err(error(
                PlanErrorKind::RegionEmpty,
                "No incoming stock section intersects the programmed facing floor.".into(),
            ));
        }
        let floor_bounds = ctx.region.map_or_else(
            || at_finish.region.bounds().expanded(radius + params.overhang),
            |selected| selected.bounds().expanded(radius),
        );
        let triangles = |mesh: &TriMesh| {
            mesh.triangles()
                .iter()
                .map(|triangle| {
                    triangle.map(|i| {
                        local
                            .apply_point(PointIn::new(mesh.vertices()[i as usize]))
                            .into_inner()
                    })
                })
                .collect::<Vec<_>>()
        };
        let obstacles = triangles(self.part);
        let keep_outs: Vec<_> = self.keep_outs.iter().map(|mesh| triangles(mesh)).collect();
        let seeds: Vec<_> = self
            .stand_off
            .iter()
            .map(|&point| {
                local
                    .apply_point(PointIn::new(point))
                    .into_inner()
                    .truncate()
            })
            .collect();
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let coverage = match ctx.chart.standard() {
            Some(StandardChart::Plane(proof_frame))
                if ctx.region.is_none() && self.keep_outs.is_empty() && seeds.is_empty() =>
            {
                // Use the actual cutter plane. Reconstructing the axes from
                // lifted points can tilt the projection at a large origin.
                let support = |axis| stock.material_extent_in(&proof_frame, axis).ok().flatten();
                let across = Unit3::new(tangent.perp().extend(0.0)).and_then(support);
                across.and_then(|across| {
                    let along = if frame == proof_frame {
                        Some(along)
                    } else {
                        support(row)
                    };
                    along.map(|along| CoverageSupport {
                        frame: proof_frame,
                        along,
                        across,
                    })
                })
            }
            _ => None,
        };
        for points in obstacles.iter().filter(|_| seeds.is_empty()) {
            if let Some((high, projection)) = above_plane(*points, params.floor + tolerance)
                && projection.intersects(&floor_bounds)
            {
                let position = frame.apply_point(PointIn::new(high)).into_inner();
                return Err(PlanError::new(
                    ctx.op,
                    Stage::Contact,
                    Some(position),
                    PlanErrorKind::CollisionUnresolved,
                    "The part rises above the facing floor in the stock region. Raise the floor or use a strategy that avoids the raised geometry.",
                ));
            }
        }
        let mut passes = Vec::new();
        let mut guarded = false;
        for depth in levels {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let section = section(depth)?;
            if section.region.components().is_empty() {
                continue;
            }
            let level_obstacles: Vec<_> = obstacles
                .iter()
                .filter_map(|points| {
                    above_plane(*points, depth + tolerance).map(|(_, bounds)| bounds)
                })
                .collect();
            let mut guarded_by = keep_outs.clone();
            if !seeds.is_empty() {
                guarded_by.push(
                    obstacles
                        .iter()
                        .filter(|points| points.iter().any(|p| p.z > depth + tolerance))
                        .copied()
                        .collect(),
                );
            }
            let guard = self
                .guard(&guarded_by, depth, radius, tolerance)
                .map_err(|e| geometry_error(format!("Projecting the keep-outs: {e}")))?;
            guarded |= guard.is_some();
            LevelRows {
                ctx,
                params,
                depth,
                radius,
                feed_mm_min: match params.finish_feed_mm_min {
                    Some(feed) if params.finish_depth.is_some() && depth == params.floor => feed,
                    _ => self.feed_mm_min,
                },
                tangent,
                stock_along: along,
                coverage,
                obstacles: &level_obstacles,
                guard: guard.as_ref(),
                seeds: &seeds,
            }
            .append(&section.region, &mut passes)?;
        }
        if passes.is_empty() {
            return Err(if guarded {
                error(PlanErrorKind::CollisionUnresolved, KEEP_OUTS_COVER.into())
            } else {
                error(
                    PlanErrorKind::RegionEmpty,
                    "No usable stock section intersects the facing levels.".into(),
                )
            });
        }
        Ok(passes)
    }
}

impl Facing<'_> {
    /// Where cutter centres may not go at this level: each keep-out's
    /// footprint, grown by the assembly's widest radius over the keep-out's
    /// height above the tip, plus the clearance. `None` without keep-outs.
    fn guard(
        &self,
        keep_outs: &[Vec<[Point3; 3]>],
        depth: f64,
        cutter_radius: f64,
        tolerance: f64,
    ) -> Result<Option<Region2>, chipwise_geom::plane2d::Plane2dError> {
        let options = OffsetOptions {
            tolerance_mm: tolerance.clamp(1e-7, 0.01),
        };
        let bands = self.assembly.map(Assembly::bounding_cylinders);
        let mut guard: Option<Region2> = None;
        for triangles in keep_outs {
            let (low, high) = triangles
                .iter()
                .flatten()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), point| {
                    (low.min(point.z), high.max(point.z))
                });
            // Only material above the tip can meet the assembly.
            if high <= depth + tolerance {
                continue;
            }
            let reach = bands.as_ref().map_or(cutter_radius, |bands| {
                bands
                    .iter()
                    .filter(|band| band.z_high >= low - depth && band.z_low <= high - depth)
                    .map(|band| band.r_max)
                    .fold(cutter_radius, f64::max)
            });
            let projected: Vec<_> = triangles
                .iter()
                .map(|points| points.map(|point| point.truncate()))
                .filter(|[a, b, c]| (*b - *a).perp_dot(*c - *a).abs() > 1e-12)
                .collect();
            if projected.is_empty() {
                continue;
            }
            let grown = Region2::union_triangles(&projected, options)?
                .offset(reach + KEEP_OUT_CLEARANCE, options)?
                .region;
            guard = Some(match guard {
                Some(guard) => guard.boolean(&grown, BooleanOp::Union, options)?.region,
                None => grown,
            });
        }
        Ok(guard.filter(|guard| !guard.components().is_empty()))
    }
}

/// The stock-section plane at `depth`. A chart that does not lift to a
/// right-handed plane in millimetres is unsupported; a lift or frame that
/// fails on one that does cannot be achieved.
fn plane_at(ctx: &PatternCtx<'_>, depth: f64) -> Result<PlaneFrame, (PlanErrorKind, String)> {
    let failed = |message: String| (PlanErrorKind::ToleranceNotAchievable, message);
    let sample = |point| {
        ctx.chart
            .lift(point, depth)
            .map_err(|e| failed(e.to_string()))
    };
    let origin = sample(Point2::ZERO)?;
    let x = sample(Point2::X)?.point - origin.point;
    let y = sample(Point2::Y)?.point - origin.point;
    if (x.length() - 1.0).abs() > 1e-8
        || (y.length() - 1.0).abs() > 1e-8
        || x.cross(y).distance(origin.normal.get()) > 1e-8
    {
        return Err((
            PlanErrorKind::UnsupportedChart,
            "Facing needs a right-handed plane chart scaled in millimetres.".into(),
        ));
    }
    let x = Unit3::new(x).ok_or_else(|| failed("Invalid chart X direction.".into()))?;
    let y = Unit3::new(y).ok_or_else(|| failed("Invalid chart Y direction.".into()))?;
    PlaneFrame::from_axes(origin.point, x, y, 1e-8).map_err(|e| failed(e.to_string()))
}

fn levels(top: f64, params: FacingParams) -> Option<Vec<f64>> {
    let finish = params.finish_depth.unwrap_or(0.0);
    let rough_floor = (params.floor + finish).min(top);
    let count = ((top - rough_floor) / params.stepdown).ceil();
    if !count.is_finite() || count >= 1_000_000.0 {
        return None;
    }
    let mut depths = Vec::with_capacity(count as usize + usize::from(finish > 0.0));
    for i in 1..=count as usize {
        depths.push(if i == count as usize {
            rough_floor
        } else {
            top - (top - rough_floor) * i as f64 / count
        });
    }
    if depths.last() != Some(&params.floor) {
        depths.push(params.floor);
    }
    Some(depths)
}

/// Bounding projection of the portion of a triangle strictly above the plane.
fn above_plane(points: [Point3; 3], floor: f64) -> Option<(Point3, Aabb2)> {
    let high = points.into_iter().max_by(|a, b| a.z.total_cmp(&b.z))?;
    if high.z <= floor {
        return None;
    }
    let mut bounds = Aabb2 {
        min: high.truncate(),
        max: high.truncate(),
    };
    for (a, b) in points.into_iter().zip(points.into_iter().cycle().skip(1)) {
        if a.z > floor {
            bounds.include_point(a.truncate());
        }
        if (a.z > floor) != (b.z > floor) {
            bounds.include_point(a.lerp(b, (floor - a.z) / (b.z - a.z)).truncate());
        }
    }
    Some((high, bounds))
}

type ResolvedRow = (Point2, Point2, Vec<PoseSample>);

#[derive(Clone, Copy)]
struct CoverageSupport {
    frame: PlaneFrame,
    along: [f64; 2],
    across: [f64; 2],
}

struct LevelRows<'a, 'ctx> {
    ctx: &'a PatternCtx<'ctx>,
    params: FacingParams,
    depth: f64,
    radius: f64,
    feed_mm_min: f64,
    tangent: Vec2,
    stock_along: [f64; 2],
    coverage: Option<CoverageSupport>,
    obstacles: &'a [Aabb2],
    guard: Option<&'a Region2>,
    seeds: &'a [Point2],
}

impl LevelRows<'_, '_> {
    fn append(&self, stock: &Region2, passes: &mut Vec<Pass>) -> Result<(), PlanError> {
        let geom_tol = self.ctx.tolerance.total().clamp(1e-7, 0.01);
        let options = OffsetOptions {
            tolerance_mm: geom_tol,
        };
        let geom_error = |message: String| {
            self.error(Point2::ZERO, PlanErrorKind::ToleranceNotAchievable, message)
        };
        // A half-pitch dilation gets a scan row within tool reach of even
        // small islands and tips, regardless of the scan grid's alignment.
        let envelope = stock
            .offset(self.params.overhang + self.params.stepover / 2.0, options)
            .map_err(|e| geom_error(e.to_string()))?
            .region;
        let open_edges: Vec<_> = classify_open_edges(&envelope, stock, geom_tol)
            .map_err(|e| geom_error(e.to_string()))?
            .into_iter()
            .filter(|edge| edge.kind == EdgeKind::Open)
            .map(|edge| edge.subsegment(geom_tol))
            .collect::<Result<_, _>>()
            .map_err(|e| geom_error(e.to_string()))?;
        let guard = self.guard;
        let raster = match guard {
            Some(guard) => {
                envelope
                    .boolean(guard, BooleanOp::Difference, options)
                    .map_err(|e| geom_error(e.to_string()))?
                    .region
            }
            None => envelope.clone(),
        };
        let raster = if let Some(selected) = self.ctx.region {
            raster
                .boolean(selected, BooleanOp::Intersection, options)
                .map_err(|e| geom_error(e.to_string()))?
                .region
        } else {
            raster
        };
        let raster = if self.seeds.is_empty() {
            raster
        } else {
            // Face only the stock reachable from the picked face.
            let contours = raster
                .components()
                .iter()
                .filter(|component| {
                    let one = Region2::from_contours(
                        std::iter::once(component.outer.clone())
                            .chain(component.holes.iter().cloned())
                            .collect(),
                        geom_tol,
                    );
                    one.is_ok_and(|one| {
                        self.seeds
                            .iter()
                            .any(|&seed| one.signed_clearance(seed) >= -self.radius)
                    })
                })
                .flat_map(|component| {
                    std::iter::once(component.outer.clone()).chain(component.holes.iter().cloned())
                })
                .collect();
            Region2::from_contours(contours, geom_tol).map_err(|e| geom_error(e.to_string()))?
        };
        if raster.components().is_empty() {
            return Ok(());
        }
        let at_guard = |point: Point2| {
            guard.is_some_and(|guard| guard.signed_clearance(point).abs() <= 16.0 * geom_tol)
        };
        let pattern = ParallelLines {
            angle: self.params.angle,
            stepover: self.params.stepover,
            direction: self.params.direction,
            extend: 0.0,
        };
        let clipped = pattern.generate(&PatternCtx {
            region: Some(&raster),
            depth: self.depth,
            ..*self.ctx
        })?;
        if clipped.len() > MAX_ROWS - passes.len() {
            return Err(geom_error(
                "The facing operation generates too many rows.".into(),
            ));
        }
        let mut rows = Vec::new();
        for pass in clipped {
            self.ctx.cancellation.check(self.ctx.op, Stage::Pattern)?;
            let Pass::Chart { path, .. } = pass else {
                return Err(geom_error(
                    "Facing needs chart rows from the parallel pattern.".into(),
                ));
            };
            let (Some(first), Some(last)) = (path.segments.first(), path.segments.last()) else {
                return Err(geom_error(
                    "The parallel pattern produced an empty row.".into(),
                ));
            };
            let mut from = first.from();
            let mut to = last.to();
            if self.params.direction == LineDirection::OneWay
                && self.params.cut_direction == CutDirection::Climb
            {
                std::mem::swap(&mut from, &mut to);
            }
            // Every row enters from air. A row cut short by a keep-out runs
            // away from it, even against the one-way direction, and one
            // between two keep-outs has no entry at all.
            match (at_guard(from), at_guard(to)) {
                (true, true) => continue,
                (true, false) => std::mem::swap(&mut from, &mut to),
                _ => {}
            }
            // The selected region already includes cutter compensation. Its ends
            // must remain fixed rather than extending facing cuts through the boundary.
            let on_limit = |p| {
                self.ctx
                    .region
                    .is_some_and(|r| r.signed_clearance(p).abs() <= 16.0 * geom_tol)
            };
            let fixed = [on_limit(from), at_guard(to) || on_limit(to)];
            let mut endpoints = self.endpoints(from, to, fixed, &open_edges, geom_tol)?;
            if endpoints.is_none() && self.params.direction == LineDirection::Zigzag && !fixed[1] {
                endpoints = self.endpoints(to, from, [false, false], &open_edges, geom_tol)?;
            }
            let Some((start, end)) = endpoints else {
                return Err(self.error(
                    from,
                    PlanErrorKind::NoAdmissibleEntry,
                    format!(
                        "Facing row {} has no clear approach and exit. Move the fixture, change the pass angle, or use a different tool.",
                        passes.len() + rows.len() + 1
                    ),
                ));
            };
            rows.push((start, end, vec![self.sample(start)?, self.sample(end)?]));
        }
        if let Some(keep) = self.covered_prefix(&rows)? {
            rows.truncate(keep);
        }
        let mut boundaries = Vec::new();
        if let Some(guard) = guard.filter(|_| self.ctx.region.is_none()) {
            let guard_ends: Vec<_> = rows
                .iter()
                .map(|&(_, end, _)| end)
                .filter(|&end| at_guard(end))
                .collect();
            for (path, closed) in
                self.boundary_passes(guard, stock, &envelope, &guard_ends, geom_tol)?
            {
                let (Some(&start), Some(&end)) = (path.first(), path.last()) else {
                    continue;
                };
                let samples = path
                    .into_iter()
                    .map(|point| self.sample(point))
                    .collect::<Result<Vec<_>, _>>()?;
                // A loop inside the stock has no air entry of its own. It
                // continues the row that ends where it starts.
                if closed {
                    if let Some(row) = rows
                        .iter_mut()
                        .find(|(_, row_end, _)| row_end.distance(start) <= geom_tol)
                    {
                        row.2.extend(samples.into_iter().skip(1));
                    }
                    continue;
                }
                boundaries.push((start, end, samples));
            }
        }
        for (start, end, samples) in rows.into_iter().chain(boundaries) {
            self.push(passes, start, end, samples)?;
        }
        Ok(())
    }

    /// Shortest prefix whose swept cutter covers a rectangle enclosing all
    /// incoming material, with the requested stock offset on both sides.
    /// Each strip must span the rectangle's length using its actual lifted
    /// endpoints. Keep the full raster if the support or any join is uncertain.
    fn covered_prefix(&self, rows: &[ResolvedRow]) -> Result<Option<usize>, PlanError> {
        let Some(CoverageSupport {
            frame,
            along: [along_min, along_max],
            across: [across_min, across_max],
        }) = self.coverage
        else {
            return Ok(None);
        };
        if rows.len() < 2
            || self.guard.is_some()
            || !self.obstacles.is_empty()
            || (self.params.finish_depth.is_some() && self.depth == self.params.floor)
        {
            return Ok(None);
        }
        let required = [
            across_min - self.params.overhang,
            across_max + self.params.overhang,
        ];
        if ![along_min, along_max, required[0], required[1]]
            .into_iter()
            .all(f64::is_finite)
            || along_min >= along_max
            || required[0] >= required[1]
        {
            return Ok(None);
        }
        let inverse = frame.inverse();
        let origin = frame.apply_point(PointIn::new(Point3::ZERO)).into_inner();
        let tangent = self.tangent.normalize();
        let across = tangent.perp();
        let mut covered_to = required[0];
        for (index, (_, _, samples)) in rows[..rows.len() - 1].iter().enumerate() {
            self.ctx.cancellation.check(self.ctx.op, Stage::Pattern)?;
            let [start, end] = samples.as_slice() else {
                return Ok(None);
            };
            let scale = start
                .tip
                .abs()
                .max(end.tip.abs())
                .max(origin.abs())
                .max_element()
                .max(along_min.abs())
                .max(along_max.abs())
                .max(required[0].abs())
                .max(required[1].abs())
                .max(self.radius);
            let margin = self.ctx.tolerance.total() + 128.0 * f64::EPSILON * scale;
            let radius = self.radius - margin;
            let [a, b] = [start.tip, end.tip]
                .map(|p| inverse.apply_point(PointIn::new(p)).into_inner().truncate());
            let [u, v] = [tangent.dot(a), tangent.dot(b)];
            if !(radius > 0.0 && u.min(v) < along_min - margin && u.max(v) > along_max + margin) {
                return Ok(None);
            }
            let [u, v] = [across.dot(a), across.dot(b)];
            // At every longitudinal station the centre is between u and v.
            // Shrinking both strips leaves positive overlap at each join.
            let low = u.max(v) - radius;
            let high = u.min(v) + radius;
            if !(low < covered_to && high > low) {
                return Ok(None);
            }
            covered_to = covered_to.max(high);
            if covered_to > required[1] {
                return Ok(Some(index + 1));
            }
        }
        Ok(None)
    }

    fn sample(&self, q: Point2) -> Result<PoseSample, PlanError> {
        self.ctx
            .chart
            .lift(q, self.depth)
            .map(|point| PoseSample {
                tip: point.point,
                axis: point.normal,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(self.feed_mm_min),
                contact: None,
                tag: Default::default(),
            })
            .map_err(|e| self.error(q, PlanErrorKind::InvalidInput, e.to_string()))
    }

    fn push(
        &self,
        passes: &mut Vec<Pass>,
        start: Point2,
        end: Point2,
        samples: Vec<PoseSample>,
    ) -> Result<(), PlanError> {
        let row_id = u32::try_from(passes.len())
            .map_err(|e| self.error(start, PlanErrorKind::ToleranceNotAchievable, e.to_string()))?;
        let mut info = PassInfo::cut(row_id, self.depth);
        if (end - start).dot(self.tangent) < 0.0 {
            info.direction = DirectionHint::Reverse;
        }
        passes.push(Pass::Poses { info, samples });
        Ok(())
    }

    /// Cutter-centre paths along the guarded boundary, inside the row
    /// envelope, with the material on the side the cut direction needs, and
    /// whether each is a closed loop. A closed loop starts where a row ends.
    fn boundary_passes(
        &self,
        guard: &Region2,
        stock: &Region2,
        envelope: &Region2,
        guard_ends: &[Point2],
        tol: f64,
    ) -> Result<Vec<(Vec<Point2>, bool)>, PlanError> {
        let geom_error = |message: String| {
            self.error(Point2::ZERO, PlanErrorKind::ToleranceNotAchievable, message)
        };
        let chord = tol.max(1e-3);
        let mut paths = Vec::new();
        for component in guard.components() {
            for contour in std::iter::once(&component.outer).chain(&component.holes) {
                // Region boundaries keep the filled side on their left, so
                // the material beside the keep-out is on the right: climb.
                let mut points = Vec::new();
                for segment in contour.segments() {
                    points.extend(polyline(*segment, chord).into_iter().skip(1));
                }
                if let Some(&last) = points.last() {
                    points.insert(0, last);
                }
                if self.params.cut_direction == CutDirection::Conventional {
                    points.reverse();
                }
                let mut pieces: Vec<Vec<Point2>> = Vec::new();
                let mut open = false;
                for pair in points.windows(2) {
                    let [a, b] = [pair[0], pair[1]];
                    let inside = envelope
                        .segment_intervals(Seg2::Line { from: a, to: b })
                        .map_err(|e| geom_error(e.to_string()))?;
                    let mut joined = false;
                    for range in inside {
                        let [p, q] = [range.start, range.end].map(|t| a.lerp(b, t));
                        if open && range.start <= 1e-9 && !joined {
                            pieces.last_mut().expect("open piece").push(q);
                        } else {
                            pieces.push(vec![p, q]);
                        }
                        joined = true;
                        open = range.end >= 1.0 - 1e-9;
                    }
                    if !joined {
                        open = false;
                    }
                }
                let closed = pieces.len() == 1
                    && pieces[0].len() == points.len()
                    && pieces[0].first() == pieces[0].last();
                if closed {
                    let mut loop_points = pieces.pop().expect("closed loop");
                    loop_points.pop();
                    if let Some(start) = guard_ends.iter().find_map(|&end| {
                        nearest_chord(&loop_points, end).filter(|&(_, at)| at.distance(end) <= tol)
                    }) {
                        let (index, at) = start;
                        loop_points.rotate_left(index + 1);
                        loop_points.insert(0, at);
                        loop_points.push(at);
                    } else if let Some(&first) = loop_points.first() {
                        loop_points.push(first);
                    }
                    paths.push((loop_points, true));
                } else {
                    // Join a piece that wraps through the loop's start.
                    if pieces.len() > 1
                        && pieces[0].first() == points.first()
                        && pieces.last().and_then(|piece| piece.last()) == points.last()
                    {
                        let first = pieces.remove(0);
                        pieces
                            .last_mut()
                            .expect("wrapped piece")
                            .extend(first.into_iter().skip(1));
                    }
                    for mut piece in pieces {
                        let length: f64 =
                            piece.windows(2).map(|pair| pair[0].distance(pair[1])).sum();
                        if length <= tol {
                            continue;
                        }
                        // Begin where the cutter is clear of stock, as rows do.
                        if let [start, next, ..] = piece[..]
                            && let Some(lead) = self.air_lead(stock, guard, start, next)
                        {
                            piece.insert(0, lead);
                        }
                        paths.push((piece, false));
                    }
                }
            }
        }
        Ok(paths)
    }

    /// A point back along the path's start tangent where the cutter stands
    /// clear of the stock section with the row air gap, without entering the
    /// guard. `None` when the start is already clear or no such point exists.
    fn air_lead(
        &self,
        stock: &Region2,
        guard: &Region2,
        start: Point2,
        next: Point2,
    ) -> Option<Point2> {
        let clear = self.radius + 2.0 * self.ctx.tolerance.total() + AIR_GAP;
        let outside = |point: Point2| -stock.signed_clearance(point) >= clear;
        if outside(start) {
            return None;
        }
        let back = (start - next).try_normalize()?;
        let step = (self.radius / 8.0).max(0.05);
        (1..=64)
            .map(|i| start + back * (step * f64::from(i)))
            .take_while(|point| guard.signed_clearance(*point) <= 0.0)
            .find(|&point| outside(point))
    }

    /// Row ends extended into air. A `fixed` end stops at a keep-out
    /// boundary instead, where the linker certifies its vertical motion.
    fn endpoints(
        &self,
        from: Point2,
        to: Point2,
        fixed: [bool; 2],
        open_edges: &[Seg2],
        tol: f64,
    ) -> Result<Option<(Point2, Point2)>, PlanError> {
        if !fixed[0]
            && !open_edges
                .iter()
                .any(|edge| edge.closest_point(from).distance(from) <= tol)
        {
            return Ok(None);
        }
        let travel = (to - from).normalize();
        let support = if travel.dot(self.tangent) > 0.0 {
            self.stock_along
        } else {
            [-self.stock_along[1], -self.stock_along[0]]
        };
        // Use the incoming stock envelope along the row to keep the whole
        // axial approach outside material, including material above this level.
        let margin = self.radius + 2.0 * self.ctx.tolerance.total();
        let entry = travel.dot(from) - support[0] + margin + AIR_GAP;
        let exit = support[1] - travel.dot(to) + margin.max(self.params.lead_off);
        let edge = Seg2::Line { from, to };
        let extend = |q, fraction, side, length: f64| {
            if length <= tol {
                return Ok(Some(q));
            }
            lead_at(
                edge,
                fraction,
                side,
                OffsetSide::Left,
                LeadRequest::Line(LeadLine {
                    length_mm: length,
                    angle_radians: 0.0,
                }),
                &[],
                tol,
            )
            .map(|result| {
                result.lead.map(|lead| {
                    if side == LeadEnd::In {
                        lead.segment.from()
                    } else {
                        lead.segment.to()
                    }
                })
            })
            .map_err(|e| self.error(q, PlanErrorKind::ToleranceNotAchievable, e.to_string()))
        };
        let Some(start) = (if fixed[0] {
            Some(from)
        } else {
            extend(from, 0.0, LeadEnd::In, entry)?
        }) else {
            return Ok(None);
        };
        let Some(end) = (if fixed[1] {
            Some(to)
        } else {
            extend(to, 1.0, LeadEnd::Out, exit)?
        }) else {
            return Ok(None);
        };
        let blocked = |point: Point2, clearance: f64| {
            self.obstacles
                .iter()
                .any(|bounds| bounds.expanded(clearance).contains_point(point))
        };
        if (!fixed[0] && blocked(start, margin + AIR_GAP)) || (!fixed[1] && blocked(end, margin)) {
            return Ok(None);
        }
        Ok(Some((start, end)))
    }

    fn error(&self, point: Point2, kind: PlanErrorKind, message: impl Into<String>) -> PlanError {
        let location = self.ctx.chart.lift(point, self.depth).ok().map(|p| p.point);
        PlanError::new(self.ctx.op, Stage::Pattern, location, kind, message)
    }
}

/// Points along a segment, chords within `chord` mm of an arc.
fn polyline(segment: Seg2, chord: f64) -> Vec<Point2> {
    let sweep = segment.sweep().abs();
    let count = if sweep == 0.0 {
        1
    } else {
        let radius = segment.length() / sweep;
        let step = 2.0 * chipwise_trig::acos((1.0 - chord / radius).clamp(-1.0, 1.0));
        ((sweep / step.max(1e-3)).ceil() as usize).clamp(1, 4096)
    };
    (0..=count)
        .map(|i| segment.point_at(i as f64 / count as f64))
        .collect()
}

/// The chord nearest a point, with the closest point on it.
fn nearest_chord(points: &[Point2], target: Point2) -> Option<(usize, Point2)> {
    (0..points.len())
        .map(|i| {
            let line = Seg2::Line {
                from: points[i],
                to: points[(i + 1) % points.len()],
            };
            (i, line.closest_point(target))
        })
        .min_by(|a, b| a.1.distance(target).total_cmp(&b.1.distance(target)))
}
