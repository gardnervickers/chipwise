//! Conforming edge subdivision on the original mesh facets.

use std::collections::HashMap;

use super::{MeshBuildOptions, TriMesh, checked_range, norm};
use crate::{GeomError, Point3};

/// Splits edges longer than `max_edge_mm` without moving the original vertices.
///
/// Children inherit the parent's winding and source face. Every use of a shared
/// indexed edge takes the same midpoint, including across source face
/// boundaries. Unconnected edges remain unconnected. The triangle limit bounds
/// intermediate and final work for excessively fine or unrepresentable requests.
pub fn subdivide(
    mesh: &TriMesh,
    max_edge_mm: f64,
    max_triangles: usize,
) -> Result<TriMesh, GeomError> {
    checked_range(
        "subdivision maximum edge length",
        max_edge_mm,
        f64::from_bits(1),
        f64::MAX,
    )?;
    let max_triangles = max_triangles.min(u32::MAX as usize);
    let too_many = |count| GeomError::OutOfRange {
        what: "subdivision triangle count",
        value: count as f64,
        min: 0.0,
        max: max_triangles as f64,
    };
    if mesh.triangles().len() > max_triangles {
        return Err(too_many(mesh.triangles().len()));
    }

    let mut vertices = mesh.vertices().to_vec();
    let mut triangles = mesh.triangles().to_vec();
    let mut faces = mesh.face_of().to_vec();
    loop {
        // Triangle order assigns each new vertex deterministically. The map is
        // only queried by key and never used as an output ordering.
        let mut midpoints = HashMap::new();
        let mut next_triangles = Vec::with_capacity(triangles.len());
        let mut next_faces = Vec::with_capacity(faces.len());
        for (&[a, b, c], &face) in triangles.iter().zip(&faces) {
            let mut midpoint =
                |u: u32, v: u32| split_edge(u, v, &mut vertices, &mut midpoints, max_edge_mm);
            let ab = midpoint(a, b)?;
            let bc = midpoint(b, c)?;
            let ca = midpoint(c, a)?;
            let mut emit = |triangle| {
                next_triangles.push(triangle);
                next_faces.push(face);
            };
            match [ab, bc, ca] {
                [None, None, None] => emit([a, b, c]),
                [Some(ab), None, None] => split_one(a, b, c, ab, emit),
                [None, Some(bc), None] => split_one(b, c, a, bc, emit),
                [None, None, Some(ca)] => split_one(c, a, b, ca, emit),
                [Some(ab), Some(bc), None] => split_two(a, b, c, ab, bc, &vertices, emit),
                [None, Some(bc), Some(ca)] => split_two(b, c, a, bc, ca, &vertices, emit),
                [Some(ab), None, Some(ca)] => split_two(c, a, b, ca, ab, &vertices, emit),
                [Some(ab), Some(bc), Some(ca)] => {
                    emit([a, ab, ca]);
                    emit([ab, b, bc]);
                    emit([ca, bc, c]);
                    emit([ab, bc, ca]);
                }
            }
            if next_triangles.len() > max_triangles {
                return Err(too_many(next_triangles.len()));
            }
        }
        if midpoints.is_empty() {
            return TriMesh::new(
                vertices,
                triangles,
                faces,
                mesh.faces().to_vec(),
                MeshBuildOptions::default(),
            );
        }
        triangles = next_triangles;
        faces = next_faces;
    }
}

fn split_edge(
    u: u32,
    v: u32,
    vertices: &mut Vec<Point3>,
    midpoints: &mut HashMap<[u32; 2], u32>,
    max_edge_mm: f64,
) -> Result<Option<u32>, GeomError> {
    let a = vertices[u as usize];
    let b = vertices[v as usize];
    let edge_vector = b - a;
    // Fast comparison for ordinary CAD coordinates, with scaled length for
    // magnitudes at which squaring would overflow or underflow.
    let squared_limit = max_edge_mm * max_edge_mm;
    let squared_length = edge_vector.length_squared();
    let exceeds = if squared_limit.is_normal() && squared_length.is_normal() {
        squared_length > squared_limit
    } else {
        norm(edge_vector) > max_edge_mm
    };
    if !exceeds {
        return Ok(None);
    }

    let edge = [u.min(v), u.max(v)];
    let entry = match midpoints.entry(edge) {
        std::collections::hash_map::Entry::Occupied(entry) => return Ok(Some(*entry.get())),
        std::collections::hash_map::Entry::Vacant(entry) => entry,
    };
    let point = Point3::from_array(std::array::from_fn(|axis| a[axis].midpoint(b[axis])));
    if point == a || point == b {
        return Err(GeomError::Degenerate {
            what: "subdivision midpoint at the requested maximum edge length",
            value_mm: max_edge_mm,
        });
    }
    let id = vertices.len() as u32;
    if id == u32::MAX {
        return Err(GeomError::OutOfRange {
            what: "subdivision vertex count",
            value: vertices.len() as f64 + 1.0,
            min: 0.0,
            max: u32::MAX as f64,
        });
    }
    vertices.push(point);
    Ok(Some(*entry.insert(id)))
}

fn split_one(a: u32, b: u32, c: u32, ab: u32, mut emit: impl FnMut([u32; 3])) {
    emit([a, ab, c]);
    emit([ab, b, c]);
}

fn split_two(
    a: u32,
    b: u32,
    c: u32,
    ab: u32,
    bc: u32,
    points: &[Point3],
    mut emit: impl FnMut([u32; 3]),
) {
    emit([ab, b, bc]);
    let point = |id| points[id as usize];
    // The shorter of the two possible diagonals reduces the work next round
    // and avoids manufacturing unnecessarily long thin child triangles.
    if point(a).distance_squared(point(bc)) <= point(ab).distance_squared(point(c)) {
        emit([a, ab, bc]);
        emit([a, bc, c]);
    } else {
        emit([a, ab, c]);
        emit([ab, bc, c]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FaceId, FaceInfo, SurfaceHint};

    fn mesh(points: &[[f64; 3]], triangles: &[[u32; 3]]) -> TriMesh {
        let faces: Vec<_> = (0..triangles.len() as u32).map(FaceId).collect();
        TriMesh::new(
            points.iter().copied().map(Point3::from_array).collect(),
            triangles.to_vec(),
            faces.clone(),
            faces
                .iter()
                .map(|&id| FaceInfo {
                    id,
                    hint: SurfaceHint::Freeform,
                })
                .collect(),
            MeshBuildOptions::default(),
        )
        .unwrap()
    }

    #[test]
    fn conforms_at_cross_face_edges_without_moving_facets() {
        let original = mesh(
            &[[0., 0., 0.], [2., 0., 0.], [2., 1., 0.], [0., 1., 1.]],
            &[[0, 1, 2], [0, 2, 3]],
        );
        let refined = subdivide(&original, 0.6, 100).unwrap();
        assert_eq!(
            &refined.vertices()[..original.vertices().len()],
            original.vertices()
        );
        assert_eq!(refined.faces(), original.faces());
        let mut face_areas = [0.0; 2];
        for (i, face) in refined.face_of().iter().enumerate() {
            let index = face.0;
            let normal = original.triangle_normal(index).unwrap().get();
            let base = original.triangle(index).unwrap()[0];
            let points = refined.triangle(i as u32).unwrap();
            assert!(
                points
                    .iter()
                    .all(|&point| (point - base).dot(normal).abs() < 1e-12)
            );
            assert!(refined.triangle_normal(i as u32).unwrap().get().dot(normal) > 1.0 - 1e-12);
            face_areas[index as usize] += refined.triangle_area(i as u32).unwrap();
        }
        for (index, area) in face_areas.into_iter().enumerate() {
            assert!((area - original.triangle_area(index as u32).unwrap()).abs() < 1e-12);
        }
        let original_diagonal = original.vertices()[2];
        let mut diagonal_edges = 0;
        for edge in refined.edge_adjacency() {
            let [a, b] = edge.vertices.map(|v| refined.vertices()[v as usize]);
            assert!(a.distance(b) <= 0.6);
            if [a, b]
                .iter()
                .all(|point| point.cross(original_diagonal).length() < 1e-12)
            {
                assert_eq!(edge.uses.len(), 2);
                let [first, second] = [edge.uses[0], edge.uses[1]];
                assert_ne!(
                    refined.face_of()[first.triangle as usize],
                    refined.face_of()[second.triangle as usize],
                );
                assert_ne!(first.forward, second.forward);
                diagonal_edges += 1;
            }
        }
        assert_eq!(diagonal_edges, 4);
    }

    #[test]
    fn keeps_short_edges_and_triangles_on_a_strip() {
        let original = mesh(
            &[
                [0., 0., 0.],
                [10., 0., 0.],
                [0., 0.1, 0.],
                [0., -0.1, 0.],
                [-0.2, 0., 0.],
            ],
            &[[0, 1, 2], [0, 4, 3]],
        );
        let refined = subdivide(&original, 0.6, 300).unwrap();
        assert_eq!(refined.face_triangle_ranges(FaceId(1)).len(), 1);
        let range = &refined.face_triangle_ranges(FaceId(1))[0];
        assert_eq!(range.end - range.start, 1);
        assert_eq!(refined.triangles()[range.start as usize], [0, 4, 3]);
        // Five uniform rounds would produce 2,048 triangles.
        assert!(refined.triangles().len() < 300);
        assert!(refined.boundary_edges().contains(&[0, 2]));
        assert_eq!(subdivide(&refined, 0.6, 300).unwrap(), refined);
    }

    #[test]
    fn refuses_invalid_caps_and_bounded_work() {
        let original = mesh(&[[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]], &[[0, 1, 2]]);
        assert!(subdivide(&original, 0.0, 50).is_err());
        assert!(subdivide(&original, f64::NAN, 50).is_err());
        assert!(subdivide(&original, 0.1, 2).is_err());
        assert_eq!(subdivide(&original, 2.0, 1).unwrap(), original);
    }
}
