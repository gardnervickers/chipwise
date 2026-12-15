//! Materialize the surface on which the geodesic front travels.

use std::collections::{BTreeSet, HashMap};

use chipwise_camcore::{
    pattern::PatternCtx,
    select::{AvoidGeometry, Selection, Target},
};
use chipwise_geom::{MeshBuildOptions, Point3, TriMesh, plane2d::Region2, region::MeshSubset};

pub(super) fn select(
    mesh: &TriMesh,
    ctx: &PatternCtx<'_>,
    selection: &Selection,
) -> Result<TriMesh, String> {
    let faces = match &selection.target {
        Target::WholePart => None,
        Target::Faces(faces) => Some(faces.iter().copied().collect::<BTreeSet<_>>()),
    };
    let excluded: BTreeSet<_> = selection
        .avoid
        .iter()
        .filter_map(|zone| match &zone.geometry {
            AvoidGeometry::Faces(faces)
            | AvoidGeometry::ProtectedFaces(faces)
            | AvoidGeometry::ProtectedFlat { faces, .. } => Some(faces),
            _ => None,
        })
        .flatten()
        .copied()
        .collect();
    let mut subset = MeshSubset::default();
    for (i, &face) in mesh.face_of().iter().enumerate() {
        if i % 1024 == 0 && ctx.cancellation.is_cancelled() {
            return Err("Scallop planning was cancelled.".into());
        }
        if faces.as_ref().is_some_and(|faces| !faces.contains(&face)) || excluded.contains(&face) {
            continue;
        }
        if let Some((min, max)) = selection.slope {
            let points = mesh.triangle(i as u32).unwrap();
            let center = (points[0] + points[1] + points[2]) / 3.0;
            let (_, surface) = chart_surface(ctx, center)?;
            let Some(normal) = mesh.triangle_normal(i as u32) else {
                continue;
            };
            let slope = normal
                .get()
                .dot(surface.normal.get())
                .clamp(-1.0, 1.0)
                .acos();
            if slope < min || slope > max {
                continue;
            }
        }
        subset.triangles.push(i as u32);
    }
    if subset.triangles.is_empty() {
        return Err("No surface triangles satisfy the scallop face and slope selection.".into());
    }
    subset.materialize(mesh).map_err(|error| error.to_string())
}

fn chart_surface(
    ctx: &PatternCtx<'_>,
    point: Point3,
) -> Result<(chipwise_geom::Point2, chipwise_camcore::chart::ChartPoint), String> {
    let q = ctx
        .chart
        .to_chart(point)
        .map_err(|error| error.to_string())?;
    let surface = ctx.chart.lift(q, 0.0).map_err(|error| error.to_string())?;
    Ok((q, surface))
}

pub(super) fn height(
    mesh: TriMesh,
    ctx: &PatternCtx<'_>,
    limits: Option<(f64, f64)>,
) -> Result<TriMesh, String> {
    let Some((min, max)) = limits else {
        return Ok(mesh);
    };
    let depths = mesh
        .vertices()
        .iter()
        .map(|&point| {
            let (_, chart) = chart_surface(ctx, point)?;
            Ok((point - chart.point).dot(chart.normal.get()))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let lower = depths.iter().map(|depth| depth - min).collect();
    let (mesh, depths) = clip(mesh, lower, Some(depths))?;
    let upper = depths
        .unwrap()
        .into_iter()
        .map(|depth| max - depth)
        .collect();
    clip(mesh, upper, None).map(|(mesh, _)| mesh)
}

pub(super) fn chart_region(
    mesh: TriMesh,
    ctx: &PatternCtx<'_>,
    region: Option<&Region2>,
) -> Result<TriMesh, String> {
    let Some(region) = region else {
        return Ok(mesh);
    };
    let center = region.bounds().center();
    let clearance = mesh
        .vertices()
        .iter()
        .map(|&point| {
            let q = ctx
                .chart
                .to_chart(point)
                .map_err(|error| error.to_string())?;
            let q = ctx.chart.unwrap_near(q, center);
            Ok(region.signed_clearance(q))
        })
        .collect::<Result<_, String>>()?;
    clip(mesh, clearance, None).map(|(mesh, _)| mesh)
}

// Interpolate a signed constraint over a facet. Both incident facets share
// the vertex on a crossing edge, so clipping preserves surface connectivity.
fn clip(
    mesh: TriMesh,
    signed: Vec<f64>,
    mut values: Option<Vec<f64>>,
) -> Result<(TriMesh, Option<Vec<f64>>), String> {
    if signed.iter().all(|&d| d >= 0.0) {
        return Ok((mesh, values));
    }
    let mut vertices = mesh.vertices().to_vec();
    let mut triangles = Vec::new();
    let mut face_of = Vec::new();
    let mut intersections = HashMap::new();
    for (&triangle, &face) in mesh.triangles().iter().zip(mesh.face_of()) {
        let mut polygon = [0; 4];
        let mut count = 0;
        for (a, b) in triangle
            .into_iter()
            .zip(triangle.into_iter().cycle().skip(1))
        {
            let sa = signed[a as usize];
            let sb = signed[b as usize];
            if sa >= 0.0 {
                polygon[count] = a;
                count += 1;
            }
            if (sa > 0.0 && sb < 0.0) || (sa < 0.0 && sb > 0.0) {
                let key = [a.min(b), a.max(b)];
                polygon[count] = *intersections.entry(key).or_insert_with(|| {
                    let t = sa / (sa - sb);
                    let index = vertices.len() as u32;
                    vertices.push(vertices[a as usize].lerp(vertices[b as usize], t));
                    if let Some(values) = &mut values {
                        values.push(values[a as usize] * (1.0 - t) + values[b as usize] * t);
                    }
                    index
                });
                count += 1;
            }
        }
        for i in 2..count {
            triangles.push([polygon[0], polygon[i - 1], polygon[i]]);
            face_of.push(face);
        }
    }
    if triangles.is_empty() {
        return Err("The selected scallop surface is empty after clipping to its limits.".into());
    }
    let mesh = TriMesh::new(
        vertices,
        triangles,
        face_of,
        mesh.faces().to_vec(),
        MeshBuildOptions {
            drop_degenerate: true,
            ..MeshBuildOptions::default()
        },
    )
    .map_err(|error| error.to_string())?;
    Ok((mesh, values))
}
