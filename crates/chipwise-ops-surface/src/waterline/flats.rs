use std::collections::BTreeMap;

use chipwise_camcore::{
    chart::PlaneChart,
    pattern::{LineDirection, ParallelLines, Pass, Pattern, PatternCtx},
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_geom::{
    Point2, Point3, PointIn, Polyline2, SurfaceHint,
    plane2d::{BooleanOp, Contour2, OffsetOptions, Region2, Seg2},
    region::{MeshSubset, silhouette},
    tolerance::ToleranceStage,
};

use super::{LevelFrame, Waterline, invalid};

pub(super) struct Flat {
    pub(super) height: f64,
    triangles: Vec<u32>,
}

pub(super) fn detect(
    waterline: &Waterline<'_>,
    ctx: &PatternCtx<'_>,
    frame: &LevelFrame,
    local: &[Point3],
    bottom: f64,
) -> Result<Vec<Flat>, PlanError> {
    let mesh = waterline.part.mesh();
    let hints: BTreeMap<_, _> = mesh
        .faces()
        .iter()
        .map(|face| (face.id, face.hint))
        .collect();
    let height_share = ctx.tolerance.share(ToleranceStage::Tessellation);
    let height_epsilon = 128.0
        * f64::EPSILON
        * (1.0
            + mesh
                .bounds()
                .min
                .abs()
                .max(mesh.bounds().max.abs())
                .max_element());
    let mut plane_heights = BTreeMap::new();
    let mut faces = Vec::new();
    for (i, vertices) in mesh.triangles().iter().enumerate() {
        if i % 4096 == 0 {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        }
        let id = i as u32;
        if mesh
            .triangle_normal(id)
            .is_none_or(|normal| normal.angle_to(&frame.axis) > waterline.flat_angle_tolerance)
        {
            continue;
        }
        let [a, b, c] = vertices.map(|vertex| local[vertex as usize].z);
        if a.max(b).max(c) - a.min(b).min(c) > height_share {
            continue;
        }
        let face = mesh.face_of()[i];
        let height = match hints.get(&face) {
            Some(SurfaceHint::Plane { normal, offset_mm }) => {
                let projection = normal.get().dot(frame.axis.get());
                if projection.abs() < waterline.flat_angle_tolerance.cos() {
                    continue;
                }
                let height = plane_heights.entry(face).or_insert_with(|| {
                    // Individual finely tessellated triangles can look level
                    // even when their source face has a substantial grade.
                    let [low, high] = mesh
                        .face_triangle_ranges(face)
                        .iter()
                        .flat_map(|range| range.clone())
                        .flat_map(|triangle| mesh.triangles()[triangle as usize])
                        .map(|index| {
                            let index = index as usize;
                            let vertex = mesh.vertices()[index];
                            local[index].z + (offset_mm - normal.get().dot(vertex)) / projection
                        })
                        .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], z| {
                            [low.min(z), high.max(z)]
                        });
                    (high - low <= height_share).then(|| low.midpoint(high))
                });
                let Some(height) = *height else { continue };
                height
            }
            None | Some(SurfaceHint::Freeform) => (a + b + c) / 3.0,
            _ => continue,
        } + waterline.allowance;
        if height >= bottom - height_epsilon {
            faces.push((height, id));
        }
    }
    faces.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut flats: Vec<Flat> = Vec::new();
    for (height, triangle) in faces {
        if let Some(last) = flats.last_mut()
            && (last.height - height).abs() <= height_epsilon
        {
            last.triangles.push(triangle);
        } else {
            flats.push(Flat {
                height,
                triangles: vec![triangle],
            });
        }
    }
    Ok(flats)
}

pub(super) fn rows(
    waterline: &Waterline<'_>,
    ctx: &PatternCtx<'_>,
    frame: &LevelFrame,
    height: f64,
    flat: &Flat,
    free: &Region2,
) -> Result<Vec<Polyline2>, PlanError> {
    let mesh = MeshSubset {
        triangles: flat.triangles.clone(),
    }
    .materialize(waterline.part.mesh())
    .map_err(|error| invalid(ctx, error.to_string()))?;
    let outline = silhouette(&mesh, frame.axis).map_err(|error| invalid(ctx, error.to_string()))?;
    let to_local = |p: Point3| {
        frame
            .local(
                outline
                    .part_to_chart
                    .inverse()
                    .apply_point(PointIn::new(p))
                    .into_inner(),
            )
            .truncate()
    };
    let error = |error: chipwise_geom::plane2d::Plane2dError| invalid(ctx, error.to_string());
    let contours = outline
        .loops
        .iter()
        .map(|line| {
            let points: Vec<_> = line
                .points()
                .iter()
                .map(|p| to_local(p.extend(0.0)))
                .collect();
            ring(&points)
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(error)?;
    let flat = Region2::from_contours(contours, 0.0).map_err(error)?;
    let tolerance = (0.125 * ctx.tolerance.share(ToleranceStage::Contact)).min(1e-4);
    let options = OffsetOptions {
        tolerance_mm: tolerance,
    };
    let mut target = flat
        .boolean(free, BooleanOp::Intersection, options)
        .map_err(error)?
        .region;
    if let Some(region) = ctx.region {
        // TODO(WP-14d): Share selection clipping with level loops.
        let mut boundary = Vec::new();
        for component in region.components() {
            for contour in std::iter::once(&component.outer).chain(&component.holes) {
                let line = contour.flatten(tolerance).map_err(error)?;
                let lifted = ctx
                    .chart
                    .lift_polyline(&line, height, tolerance)
                    .map_err(|error| invalid(ctx, error.to_string()))?;
                let points: Vec<_> = lifted
                    .vertices
                    .iter()
                    .map(|(_, sample)| frame.local(sample.point).truncate())
                    .collect();
                boundary.push(ring(&points).map_err(error)?);
            }
        }
        let region = Region2::from_contours(boundary, 0.0).map_err(error)?;
        target = target
            .boolean(&region, BooleanOp::Intersection, options)
            .map_err(error)?
            .region;
    }
    let chart = PlaneChart::new(frame.chart_to_part);
    let mut paths = Vec::new();
    for component in target.components() {
        let region = Region2::from_contours(
            std::iter::once(component.outer.clone())
                .chain(component.holes.iter().cloned())
                .collect(),
            0.0,
        )
        .map_err(error)?;
        let pattern = ParallelLines {
            angle: 0.0,
            stepover: waterline.stepover,
            direction: LineDirection::Zigzag,
            extend: 0.0,
        };
        let result = pattern.generate(&PatternCtx {
            chart: &chart,
            region: Some(&region),
            depth: height,
            ..*ctx
        });
        match result {
            Ok(rows) => paths.extend(rows.into_iter().filter_map(|pass| match pass {
                Pass::Chart { path, .. } => Some(path),
                _ => None,
            })),
            Err(error) if error.kind == PlanErrorKind::RegionEmpty => {}
            Err(error) => return Err(error),
        }
    }
    Ok(paths)
}

fn ring(points: &[Point2]) -> chipwise_geom::plane2d::Result<Contour2> {
    Contour2::new(
        points
            .windows(2)
            .map(|end| Seg2::Line {
                from: end[0],
                to: end[1],
            })
            .collect(),
        true,
        0.0,
    )
}
