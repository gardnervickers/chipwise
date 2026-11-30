//! Conforming edge subdivision on existing facets. Original vertices stay fixed.

use super::{MeshBuildOptions, TriMesh, edge_key};
use chipwise_geom::Vec3;
use std::collections::{BTreeSet, HashMap};

type Edge = [u32; 2];

pub(super) fn subdivide(
    mesh: &TriMesh,
    target: f64,
    mut source_edges: Option<BTreeSet<Edge>>,
) -> Result<(TriMesh, Option<Vec<Edge>>, usize), String> {
    if !(target.is_finite() && target > 0.0) {
        return Err("subdivision target must be positive and finite".into());
    }
    const MAX_TRIANGLES: usize = 1_500_000;
    let mut points = mesh.vertices().to_vec();
    let mut triangles = mesh.triangles().to_vec();
    let mut faces = mesh.face_of().to_vec();
    let limit_squared = target * target * (1. + 1e-12);
    for iteration in 0..32 {
        // First use in triangle order assigns the shared midpoint. The hash
        // table serves lookups only, so random hashing cannot alter output.
        let mut edge_midpoints = HashMap::new();
        let mut replacement = Vec::with_capacity(triangles.len());
        let mut face_replacement = Vec::with_capacity(triangles.len());
        for (&triangle, &face) in triangles.iter().zip(&faces) {
            let [a, b, c] = triangle;
            let mut midpoint = |u: u32, v: u32| {
                let p = points[u as usize];
                let q = points[v as usize];
                (p.distance_squared(q) > limit_squared).then(|| {
                    let edge = edge_key(u, v);
                    *edge_midpoints.entry(edge).or_insert_with(|| {
                        let id = points.len() as u32;
                        points.push(p.midpoint(q));
                        if let Some(edges) = &mut source_edges
                            && edges.remove(&edge)
                        {
                            edges.insert(edge_key(u, id));
                            edges.insert(edge_key(id, v));
                        }
                        id
                    })
                })
            };
            let mids = [midpoint(a, b), midpoint(b, c), midpoint(c, a)];
            let mut emit = |tri| {
                replacement.push(tri);
                face_replacement.push(face);
            };
            match mids {
                [None, None, None] => emit(triangle),
                [Some(ab), Some(bc), Some(ca)] => {
                    emit([a, ab, ca]);
                    emit([ab, b, bc]);
                    emit([ca, bc, c]);
                    emit([ab, bc, ca]);
                }
                [Some(ab), Some(bc), None] => two_edge(a, b, c, ab, bc, &points, emit),
                [None, Some(bc), Some(ca)] => two_edge(b, c, a, bc, ca, &points, emit),
                [Some(ab), None, Some(ca)] => two_edge(c, a, b, ca, ab, &points, emit),
                [Some(ab), None, None] => {
                    emit([a, ab, c]);
                    emit([ab, b, c]);
                }
                [None, Some(bc), None] => {
                    emit([b, bc, a]);
                    emit([bc, c, a]);
                }
                [None, None, Some(ca)] => {
                    emit([c, ca, b]);
                    emit([ca, a, b]);
                }
            }
            if replacement.len() > MAX_TRIANGLES {
                return Err(format!(
                    "working subdivision at {target:.6} mm exceeded {MAX_TRIANGLES} triangles"
                ));
            }
        }
        if edge_midpoints.is_empty() {
            let mesh = TriMesh::new(
                points,
                triangles,
                faces,
                mesh.faces().to_vec(),
                MeshBuildOptions::default(),
            )
            .map_err(|err| err.to_string())?;
            return Ok((
                mesh,
                source_edges.map(|edges| edges.into_iter().collect()),
                iteration,
            ));
        }
        triangles = replacement;
        faces = face_replacement;
    }
    Err(format!(
        "working subdivision at {target:.6} mm reached iteration bound"
    ))
}

fn two_edge(
    a: u32,
    b: u32,
    c: u32,
    ab: u32,
    bc: u32,
    points: &[Vec3],
    mut emit: impl FnMut([u32; 3]),
) {
    emit([ab, b, bc]);
    let p = |id| points[id as usize];
    if p(a).distance_squared(p(bc)) <= p(ab).distance_squared(p(c)) {
        emit([a, ab, bc]);
        emit([a, bc, c]);
    } else {
        emit([a, ab, c]);
        emit([ab, bc, c]);
    }
}

#[cfg(test)]
mod tests {
    use super::super::subdivision_test_mesh;
    use super::*;

    #[test]
    fn propagates_shared_splits_and_keeps_source_intervals_and_facets() {
        let mesh = subdivision_test_mesh(
            &[[0., 0., 0.], [2., 0., 0.], [2., 1., 0.], [0., 1., 1.]],
            &[[0, 1, 2], [0, 2, 3]],
        );
        let (refined, source, _) = subdivide(&mesh, 0.6, Some([[0, 1]].into())).unwrap();
        assert_eq!(&refined.vertices()[..4], mesh.vertices());
        let area = |m: &TriMesh| {
            (0..m.triangles().len() as u32)
                .map(|i| m.triangle_area(i).unwrap())
                .sum::<f64>()
        };
        assert!((area(&mesh) - area(&refined)).abs() < 1e-12);
        let adjacency = refined.edge_adjacency();
        let original_diagonal = Vec3::new(2., 1., 0.);
        for e in adjacency {
            let [a, b] = e.vertices.map(|v| refined.vertices()[v as usize]);
            assert!(a.distance(b) <= 0.6 * (1. + 1e-12));
            if a.cross(original_diagonal)
                .length()
                .max(b.cross(original_diagonal).length())
                < 1e-10
            {
                assert_eq!(e.uses.len(), 2);
            }
        }
        assert_eq!(source.unwrap().len(), 4);
    }
}
