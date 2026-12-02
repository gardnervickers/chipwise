// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Adapted from vendored camlib src/facing.rs (d05c0df).
// See crates/chipwise-geom/src/plane2d/LICENSE.camlib.md.

//! Parallel rows at successive stock sections with certified exterior entry.
//! A programmed floor below retained geometry in the facing region is refused.

use chipwise_camcore::{
    link::LinkOptions,
    pattern::{DirectionHint, LineDirection, ParallelLines, Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_contact::DistanceSource;
use chipwise_cutter::CutterShape;
use chipwise_geom::{
    Aabb2, Point2, Point3, PointIn, Region2, TriMesh, Unit3, Vec2,
    plane2d::{
        EdgeKind, LeadEnd, LeadLine, LeadRequest, OffsetOptions, OffsetSide, Seg2,
        classify_open_edges, lead_at,
    },
};
use chipwise_stockview::{PlaneFrame, StockView};
use chipwise_toolpath::{Feed, MoveKind, PoseSample};

/// One-way cut direction with a clockwise spindle and increasing row offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
}

const AIR_GAP: f64 = 0.4;
const MAX_ROWS: usize = 1_000_000;

/// Link through the row's programmed air entry, with full retracts for one-way cuts.
pub fn link_options(direction: LineDirection) -> LinkOptions {
    LinkOptions {
        entry: Vec::new(),
        max_stay_down_distance: 0.0,
        direct_link_max_length: 0.0,
        full_retract_between_pieces: direction == LineDirection::OneWay,
        // Row starts carry the air gap explicitly. Clearances for the
        // shorter exit are checked at the operation's geometric tolerance.
        stock_margin: 0.0,
        ..LinkOptions::default()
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
            && self.feed_mm_min.is_finite()
            && self.feed_mm_min > 0.0)
        {
            return Err(invalid(
                "Supply a finite floor and angle, positive stepdown and feed, stepover at most the cutter diameter, nonnegative overhang and lead-off, and a positive finish depth at most the stepdown.",
            ));
        }
        if !ctx.chart.uniform_metric() || ctx.chart.period().is_some() {
            return Err(invalid("Facing needs a planar stock-section chart."));
        }
        let stock = ctx
            .stock
            .or(self.blank)
            .ok_or_else(|| invalid("Define the incoming stock for facing."))?;
        let frame = plane_at(ctx, 0.0).map_err(geometry_error)?;
        let local = frame.inverse();
        let (sin, cos) = params.angle.sin_cos();
        let tangent = Vec2::new(cos, sin);
        let mut top = f64::NEG_INFINITY;
        let mut bottom = f64::INFINITY;
        let mut along = [f64::INFINITY, f64::NEG_INFINITY];
        let mut include = |point| {
            let point = local.apply_point(PointIn::new(point)).into_inner();
            top = top.max(point.z);
            bottom = bottom.min(point.z);
            let station = tangent.dot(point.truncate());
            along = [along[0].min(station), along[1].max(station)];
        };
        if let Ok(distance) = stock.distance_source() {
            if let Some(bounds) = distance.bounds() {
                distance
                    .boundary_candidates(&bounds, &mut |triangle| {
                        triangle.vertices.into_iter().for_each(&mut include);
                    })
                    .map_err(|e| geometry_error(e.to_string()))?;
            }
        } else if let Some(bounds) = stock
            .conservative_bounds()
            .map_err(|e| geometry_error(e.to_string()))?
        {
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
        let section = |depth| {
            stock
                .section(
                    &plane_at(ctx, depth).map_err(geometry_error)?,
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
        let floor_bounds = at_finish.region.bounds().expanded(radius + params.overhang);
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
        for points in &obstacles {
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
            LevelRows {
                ctx,
                params,
                depth,
                radius,
                feed_mm_min: self.feed_mm_min,
                tangent,
                stock_along: along,
                obstacles: &level_obstacles,
            }
            .append(&section.region, &mut passes)?;
        }
        if passes.is_empty() {
            return Err(error(
                PlanErrorKind::RegionEmpty,
                "No usable stock section intersects the facing levels.".into(),
            ));
        }
        Ok(passes)
    }
}

fn plane_at(ctx: &PatternCtx<'_>, depth: f64) -> Result<PlaneFrame, String> {
    let sample = |point| ctx.chart.lift(point, depth).map_err(|e| e.to_string());
    let origin = sample(Point2::ZERO)?;
    let x = sample(Point2::X)?.point - origin.point;
    let y = sample(Point2::Y)?.point - origin.point;
    if (x.length() - 1.0).abs() > 1e-8
        || (y.length() - 1.0).abs() > 1e-8
        || x.cross(y).distance(origin.normal.get()) > 1e-8
    {
        return Err("Facing needs a right-handed plane chart scaled in millimetres.".into());
    }
    let x = Unit3::new(x).ok_or("Invalid chart X direction.")?;
    let y = Unit3::new(y).ok_or("Invalid chart Y direction.")?;
    PlaneFrame::from_axes(origin.point, x, y, 1e-8).map_err(|e| e.to_string())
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

struct LevelRows<'a, 'ctx> {
    ctx: &'a PatternCtx<'ctx>,
    params: FacingParams,
    depth: f64,
    radius: f64,
    feed_mm_min: f64,
    tangent: Vec2,
    stock_along: [f64; 2],
    obstacles: &'a [Aabb2],
}

impl LevelRows<'_, '_> {
    fn append(&self, stock: &Region2, passes: &mut Vec<Pass>) -> Result<(), PlanError> {
        let geom_tol = self.ctx.tolerance.total().clamp(1e-7, 0.01);
        let geom_error = |message: String| {
            self.error(Point2::ZERO, PlanErrorKind::ToleranceNotAchievable, message)
        };
        // A half-pitch dilation gets a scan row within tool reach of even
        // small islands and tips, regardless of the scan grid's alignment.
        let raster = stock
            .offset(
                self.params.overhang + self.params.stepover / 2.0,
                OffsetOptions {
                    tolerance_mm: geom_tol,
                },
            )
            .map_err(|e| geom_error(e.to_string()))?
            .region;
        let open_edges: Vec<_> = classify_open_edges(&raster, stock, geom_tol)
            .map_err(|e| geom_error(e.to_string()))?
            .into_iter()
            .filter(|edge| edge.kind == EdgeKind::Open)
            .map(|edge| edge.subsegment(geom_tol))
            .collect::<Result<_, _>>()
            .map_err(|e| geom_error(e.to_string()))?;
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
        for pass in clipped {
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
            let row_id = u32::try_from(passes.len()).map_err(|e| geom_error(e.to_string()))?;
            let mut endpoints = self.endpoints(from, to, &open_edges, geom_tol)?;
            if endpoints.is_none() && self.params.direction == LineDirection::Zigzag {
                endpoints = self.endpoints(to, from, &open_edges, geom_tol)?;
            }
            let Some((start, end)) = endpoints else {
                return Err(self.error(
                    from,
                    PlanErrorKind::NoAdmissibleEntry,
                    format!(
                        "Facing row {} has no clear approach and exit. Move the fixture, change the pass angle, or use a different tool.",
                        u64::from(row_id) + 1
                    ),
                ));
            };
            let mut info = PassInfo::cut(row_id, self.depth);
            if (end - start).dot(self.tangent) < 0.0 {
                info.direction = DirectionHint::Reverse;
            }
            let sample = |q| {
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
            };
            passes.push(Pass::Poses {
                info,
                samples: vec![sample(start)?, sample(end)?],
            });
        }
        Ok(())
    }

    fn endpoints(
        &self,
        from: Point2,
        to: Point2,
        open_edges: &[Seg2],
        tol: f64,
    ) -> Result<Option<(Point2, Point2)>, PlanError> {
        if !open_edges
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
        let Some(start) = extend(from, 0.0, LeadEnd::In, entry)? else {
            return Ok(None);
        };
        let Some(end) = extend(to, 1.0, LeadEnd::Out, exit)? else {
            return Ok(None);
        };
        let blocked = |point: Point2, clearance: f64| {
            self.obstacles
                .iter()
                .any(|bounds| bounds.expanded(clearance).contains_point(point))
        };
        if blocked(start, margin + AIR_GAP) || blocked(end, margin) {
            return Ok(None);
        }
        Ok(Some((start, end)))
    }

    fn error(&self, point: Point2, kind: PlanErrorKind, message: impl Into<String>) -> PlanError {
        let location = self.ctx.chart.lift(point, self.depth).ok().map(|p| p.point);
        PlanError::new(self.ctx.op, Stage::Pattern, location, kind, message)
    }
}
