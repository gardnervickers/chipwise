//! Level preparation for stock-driven roughing.

use chipwise_camcore::{
    pattern::PatternCtx,
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_contact::DistanceSource;
use chipwise_geom::{
    BooleanOp, ChartPoint, Contour2, FaceId, FaceInfo, MeshBuildOptions, OffsetOptions, Point2,
    Point3, PointIn, Region2, SurfaceHint, TriMesh, Unit3,
    plane2d::{ClassifiedEdge2, classify_open_edges},
    region::silhouette,
    tolerance::ToleranceStage,
};
use chipwise_stockview::PlaneFrame;

use super::RoughingParams;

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

const MAX_LEVELS: f64 = 10_000.0;

impl LevelFamily for PlanarLevels<'_> {
    fn levels(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
    ) -> Result<Vec<RoughingLevel>, PlanError> {
        let stock = ctx.stock.ok_or_else(|| missing_stock(ctx))?;
        let frame = plane_frame(ctx, 0.0)?.inverse();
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
        let source = stock.distance_source().map_err(|err| {
            geometry_error(ctx, floor, format!("Reading the roughing stock: {err}"))
        })?;
        let Some(bounds) = source.bounds() else {
            return Err(empty_stock(ctx, floor));
        };
        let mut top = f64::NEG_INFINITY;
        let mut bottom = f64::INFINITY;
        // Use actual boundary triangles. The authored stock AABB can still
        // cover empty space after facing and is loose for a tilted chart.
        source
            .boundary_candidates(&bounds, &mut |triangle| {
                for point in triangle.vertices {
                    let z = frame.apply_point(PointIn::new(point)).into_inner().z;
                    top = top.max(z);
                    bottom = bottom.min(z);
                }
            })
            .map_err(|err| geometry_error(ctx, floor, err.to_string()))?;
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
        if !requested.is_finite() || requested.ceil() > MAX_LEVELS {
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
        let started = std::time::Instant::now();
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let stock = ctx.stock.ok_or_else(|| missing_stock(ctx))?;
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
        let stock = stock
            .section(&frame, None, pitch)
            .map_err(|err| geometry(format!("Reading the planar stock section: {err}")))?
            .region
            .clone();
        let stock_time = started.elapsed();

        if stock.components().is_empty() {
            return Ok(AdaptiveSection {
                stock,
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
        let shadow = projected_shadow(self.part, frame, tol / 128.0)
            .map_err(|err| geometry(format!("Building the retained part shadow: {err}")))?;
        let shadow_time = started.elapsed() - stock_time;
        // Charge the snap lattice and the outward-construction error to the
        // contact reserve. Charge tessellation separately against its share.
        let reserve = ctx.tolerance.share(ToleranceStage::Tessellation) + tol;
        let expand = |region: &Region2, distance| {
            region
                .offset(distance, options)
                .map(|result| result.region)
                .map_err(|err| geometry(format!("Offsetting a roughing boundary: {err}")))
        };
        let combine = |left: &Region2, right: &Region2, op| {
            left.boolean(right, op, options)
                .map(|result| result.region)
                .map_err(|err| geometry(format!("Combining roughing sections: {err}")))
        };
        let part_reserved = expand(&shadow, params.radial_allowance + reserve)?;
        let (protected, wall_offset) = if let Some(extent) = ctx.region {
            let outside = combine(&stock, extent, BooleanOp::Difference)?;
            (
                combine(&part_reserved, &outside, BooleanOp::Union)?,
                combine(
                    &expand(&shadow, radius + params.radial_allowance + reserve)?,
                    &expand(&outside, radius + tol)?,
                    BooleanOp::Union,
                )?,
            )
        } else {
            (
                part_reserved,
                expand(&shadow, radius + params.radial_allowance + reserve)?,
            )
        };
        let removable = combine(&stock, &protected, BooleanOp::Difference)?;
        let edges = classify_open_edges(
            &removable,
            &stock,
            tol + removable.approximation().total_error_mm(),
        )
        .map_err(|err| geometry(format!("Classifying open roughing edges: {err}")))?;
        let air_envelope = expand(&stock, radius + (radius * 0.5).max(4.0 * pitch))?;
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
            removable,
            centre_domain,
            edges,
            protected,
            wall_offset,
        })
    }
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

fn projected_shadow(mesh: &TriMesh, frame: PlaneFrame, snap: f64) -> Result<Region2, String> {
    let inverse = frame.inverse();
    let local: Vec<_> = mesh
        .vertices()
        .iter()
        .map(|&point| inverse.apply_point(PointIn::new(point)).into_inner())
        .collect();
    let mut vertices = Vec::new();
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
    for triangle in mesh.triangles() {
        let points = triangle.map(|index| local[index as usize]);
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
        if clip.len() < 3 {
            continue;
        }
        let base = u32::try_from(vertices.len()).map_err(|_| "Too many projected vertices")?;
        if base > u32::MAX - 4 {
            return Err("Too many projected vertices".into());
        }
        vertices.extend(
            clip.iter()
                .map(|point| ((point / snap).round() * snap).extend(0.0)),
        );
        triangles.push([base, base + 1, base + 2]);
        if clip.len() == 4 {
            triangles.push([base, base + 2, base + 3]);
        }
    }

    if triangles.is_empty() {
        return Ok(Region2::default());
    }
    let face_of = vec![FaceId(0); triangles.len()];
    let mesh = TriMesh::new(
        vertices,
        triangles,
        face_of,
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions {
            drop_degenerate: true,
            ..Default::default()
        },
    )
    .map_err(|err| err.to_string())?;
    let outline = silhouette(&mesh, Unit3::Z).map_err(|err| err.to_string())?;
    let to_local = outline.part_to_chart.inverse();
    let rings = outline
        .loops
        .into_iter()
        .map(|ring| {
            let points: Vec<_> = ring
                .points()
                .iter()
                .map(|point| {
                    let local: Point3 = to_local
                        .apply_point(PointIn::new(point.extend(0.0)))
                        .into_inner();
                    [local.x, local.y, 0.0]
                })
                .collect();
            let vertices = points.strip_suffix(&points[..1]).unwrap_or(&points);
            Contour2::from_bulges(vertices, true, snap / 8.0).map_err(|err| err.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    Region2::from_contours(rings, snap / 8.0).map_err(|err| err.to_string())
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
        PlanErrorKind::RegionEmpty,
        depth,
        "No incoming material remains above the roughing floor and bottom allowance.",
    )
}

#[cfg(test)]
mod tests;
