//! Triangle subsets and projected mesh outlines.

mod projection;

pub(crate) use projection::union as projected_outline;

use crate::mesh::{FaceId, MeshBuildOptions, TriMesh};
use crate::{Chart, GeomError, Part, Point2, PointIn, Polyline2, Rigid, Unit3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

/// Selection of triangles from a source mesh.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeshSubset {
    /// Source triangle indices. Region queries return these in ascending order.
    pub triangles: Vec<u32>,
}

impl MeshSubset {
    /// Copies the selected triangles, their referenced vertices, and used face metadata.
    ///
    /// Source triangle and vertex order, face identifiers, and hints are preserved.
    /// Repeated indices are included once. Out-of-range indices return an error.
    pub fn materialize(&self, mesh: &TriMesh) -> Result<TriMesh, GeomError> {
        let mut indices = self.triangles.clone();
        indices.sort_unstable();
        indices.dedup();

        let mut triangles = Vec::with_capacity(indices.len().min(mesh.triangles().len()));
        let mut face_of = Vec::with_capacity(triangles.capacity());
        let mut remap = BTreeMap::new();
        for index in indices {
            let triangle = mesh
                .triangles()
                .get(index as usize)
                .ok_or(GeomError::OutOfRange {
                    what: "mesh subset triangle index",
                    value: f64::from(index),
                    min: 0.0,
                    max: mesh.triangles().len() as f64 - 1.0,
                })?;
            triangles.push(*triangle);
            face_of.push(mesh.face_of()[index as usize]);
            for &vertex in triangle {
                remap.insert(vertex, 0);
            }
        }

        let vertices = remap
            .iter_mut()
            .enumerate()
            .map(|(new_index, (&old_index, remapped))| {
                *remapped = new_index as u32;
                mesh.vertices()[old_index as usize]
            })
            .collect();
        for vertex in triangles.iter_mut().flatten() {
            *vertex = remap[vertex];
        }
        let used_faces: BTreeSet<_> = face_of.iter().copied().collect();
        let faces = mesh
            .faces()
            .iter()
            .filter(|face| used_faces.contains(&face.id))
            .copied()
            .collect();

        TriMesh::new(
            vertices,
            triangles,
            face_of,
            faces,
            MeshBuildOptions::default(),
        )
    }
}

/// Selects triangles assigned to one of the given face identifiers.
///
/// Repeated and unknown identifiers have no effect.
pub fn restrict_faces(mesh: &TriMesh, faces: &[FaceId]) -> MeshSubset {
    let mut triangles = Vec::new();
    for face in faces.iter().copied().collect::<BTreeSet<_>>() {
        for range in mesh.face_triangle_ranges(face) {
            triangles.extend(range.clone());
        }
    }
    triangles.sort_unstable();
    MeshSubset { triangles }
}

/// Selects triangles whose centroid projects inside the boundary in chart XY.
///
/// The boundary is implicitly closed and uses the even-odd rule. Centroids
/// on its edges are included. Triangles are selected whole using the centroid
/// test.
pub fn restrict_boundary(
    mesh: &TriMesh,
    boundary: &Polyline2,
    part_to_chart: &Rigid<Part, Chart>,
) -> Result<MeshSubset, GeomError> {
    let points = boundary.points();
    let Some(second) = points.iter().find(|point| **point != points[0]) else {
        return Err(degenerate_boundary());
    };
    let mut noncollinear = false;
    for &point in points {
        let turn = projection::orientation(points[0], *second, point);
        if !turn.is_finite() {
            return Err(GeomError::NonFinite {
                what: "region boundary orientation",
            });
        }
        noncollinear |= turn != 0.0;
    }
    if !noncollinear {
        return Err(degenerate_boundary());
    }

    let mut triangles = Vec::new();
    for (index, triangle) in mesh.triangles().iter().enumerate() {
        let [a, b, c] = triangle.map(|vertex| mesh.vertices()[vertex as usize]);
        let centroid = a / 3.0 + b / 3.0 + c / 3.0;
        let chart = part_to_chart
            .apply_point(PointIn::new(centroid))
            .into_inner();
        if !chart.is_finite() {
            return Err(GeomError::NonFinite {
                what: "region chart centroid",
            });
        }
        if contains(points, Point2::new(chart.x, chart.y))? {
            triangles.push(index as u32);
        }
    }
    Ok(MeshSubset { triangles })
}

fn degenerate_boundary() -> GeomError {
    GeomError::Degenerate {
        what: "region polygon with fewer than three noncollinear vertices",
        value_mm: 0.0,
    }
}

fn contains(polygon: &[Point2], point: Point2) -> Result<bool, GeomError> {
    let mut inside = false;
    for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        if point.y < a.y.min(b.y) || point.y > a.y.max(b.y) {
            continue;
        }
        let turn = projection::orientation(a, b, point);
        if !turn.is_finite() {
            return Err(GeomError::NonFinite {
                what: "region boundary orientation",
            });
        }
        if turn == 0.0 && a.x.min(b.x) <= point.x && point.x <= a.x.max(b.x) {
            return Ok(true);
        }
        if (a.y > point.y) != (b.y > point.y) && (turn > 0.0) == (b.y > a.y) {
            inside = !inside;
        }
    }
    Ok(inside)
}

/// Selects triangles whose winding normal makes an angle in `[lo, hi]`
/// radians with the direction. Degenerate triangles are skipped.
pub fn restrict_slope(
    mesh: &TriMesh,
    direction: Unit3,
    lo: f64,
    hi: f64,
) -> Result<MeshSubset, GeomError> {
    check_interval("region slope", lo, hi, 0.0, PI)?;
    let triangles = (0..mesh.triangles().len() as u32)
        .filter(|&index| {
            mesh.triangle_normal(index)
                .is_some_and(|normal| (lo..=hi).contains(&normal.angle_to(&direction)))
        })
        .collect();
    Ok(MeshSubset { triangles })
}

/// Selects triangles whose height span intersects `[lo, hi]` millimetres.
///
/// Height is the projection along `direction` from the part-frame origin.
/// Exact endpoint touches are included. Triangles are selected whole.
pub fn restrict_height(
    mesh: &TriMesh,
    direction: Unit3,
    lo: f64,
    hi: f64,
) -> Result<MeshSubset, GeomError> {
    check_interval("region height", lo, hi, -f64::MAX, f64::MAX)?;
    let heights: Vec<_> = mesh
        .vertices()
        .iter()
        .map(|point| point.dot(direction.get()))
        .collect();
    if heights.iter().any(|height| !height.is_finite()) {
        return Err(GeomError::NonFinite {
            what: "region vertex height",
        });
    }
    let triangles = mesh
        .triangles()
        .iter()
        .enumerate()
        .filter_map(|(index, triangle)| {
            let [a, b, c] = triangle.map(|vertex| heights[vertex as usize]);
            (a.min(b).min(c) <= hi && a.max(b).max(c) >= lo).then_some(index as u32)
        })
        .collect();
    Ok(MeshSubset { triangles })
}

fn check_interval(
    what: &'static str,
    lo: f64,
    hi: f64,
    min: f64,
    max: f64,
) -> Result<(), GeomError> {
    for (value, lower) in [(lo, min), (hi, lo)] {
        if !value.is_finite() {
            return Err(GeomError::NonFinite { what });
        }
        if !(lower..=max).contains(&value) {
            return Err(GeomError::OutOfRange {
                what,
                value,
                min: lower,
                max,
            });
        }
    }
    Ok(())
}

/// Closed outlines of the union of triangles projected along a direction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Silhouette {
    /// Chart with its positive Z axis along the projection direction.
    pub part_to_chart: Rigid<Part, Chart>,
    /// Boundaries in chart XY with repeated endpoints. Material lies to
    /// the left, so exterior loops are counterclockwise and holes clockwise.
    pub loops: Vec<Polyline2>,
}

/// Projects a mesh along `direction` and returns the boundary of the union.
///
/// Winding of individual triangles does not affect coverage. Degenerate
/// projections have no area and contribute no boundary. This is a faceted
/// outline. The coverage union can retain slivers where mismatched
/// tessellation seams leave gaps in the projection. The chart origin is
/// the mesh bounds center. An error is returned if the projection cannot
/// be resolved at floating-point precision.
pub fn silhouette(mesh: &TriMesh, direction: Unit3) -> Result<Silhouette, GeomError> {
    let origin = mesh.bounds().center();
    let (x, y) = direction.any_orthonormal_pair();
    // from_axes checks an orthonormal basis whose only error is roundoff.
    let part_to_chart =
        Rigid::<Chart, Part>::from_axes(origin, x, y, 8.0 * f64::EPSILON)?.inverse();
    if !part_to_chart.to_matrix().is_finite() {
        return Err(GeomError::NonFinite {
            what: "mesh silhouette chart frame",
        });
    }
    let coordinates = mesh
        .vertices()
        .iter()
        .map(|&p| {
            let delta = p - origin;
            Point2::new(x.get().dot(delta), y.get().dot(delta))
        })
        .collect::<Vec<_>>();

    let triangles = mesh
        .triangles()
        .iter()
        .enumerate()
        .filter_map(|(i, &triangle)| mesh.triangle_normal(i as u32).map(|_| triangle));
    let loops = projection::union(coordinates, triangles)?;
    Ok(Silhouette {
        part_to_chart,
        loops,
    })
}
