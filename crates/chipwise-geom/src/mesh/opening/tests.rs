use super::*;
use crate::{FaceInfo, MeshBuildOptions, SurfaceHint};

/// A frame split into two groups with a rectangular rim. The other side
/// can be a pocket, a raised pad or just a coplanar face.
fn frame(step: f64, slot: bool, discontinuity: bool) -> TriMesh {
    let mut points = vec![];
    let mut facets = vec![];
    let mut ids = vec![];
    for (x, y, z) in [(9., 6., 0.), (5., 2., 0.), (4., 1., step)] {
        for (u, v) in [(-x, -y), (x, -y), (x, y), (-x, y)] {
            // Use an oblique face so there is no part Z convention.
            points.push(Point3::new(u, 0.6 * v - 0.8 * z, 0.8 * v + 0.6 * z) + Point3::splat(7.));
        }
    }
    for i in 0..4 {
        if slot && i == 0 {
            continue;
        }
        let j = (i + 1) % 4;
        facets.extend([[i, j, i + 4], [j, j + 4, i + 4]]);
        ids.extend([FaceId(i / 2); 2]);
        if !discontinuity || i != 3 {
            facets.extend([[i + 4, j + 4, i + 8], [j + 4, j + 8, i + 8]]);
            ids.extend([FaceId(2); 2]);
        }
    }
    let faces = (0..3)
        .map(|id| FaceInfo {
            id: FaceId(id),
            hint: SurfaceHint::Freeform,
        })
        .collect();
    TriMesh::new(points, facets, ids, faces, MeshBuildOptions::default()).unwrap()
}

#[test]
fn only_complete_groups_bridge_shared_rims() {
    let mesh = frame(-2., false, false);
    assert!(mesh.opening_rims(&[FaceId(0)]).is_empty());
    assert!(mesh.opening_rims(&[FaceId(1)]).is_empty());
    let rims = mesh.opening_rims(&[FaceId(1), FaceId(0)]);
    assert_eq!(rims.len(), 1);
    assert_eq!(rims[0].vertices.len(), 4);
    assert!(rims[0].planar);
    assert!(rims[0].normal.get().distance(Point3::new(0., -0.8, 0.6)) < 1e-12);
    assert_eq!(rims[0].owners, [FaceId(0), FaceId(0), FaceId(1), FaceId(1)]);
}

#[test]
fn no_inferred_cover_for_open_slots_broken_edges_bosses_or_face_boundaries() {
    for mesh in [
        frame(-2., true, false),
        frame(-2., false, true),
        frame(2., false, false),
        frame(0., false, false),
    ] {
        assert!(mesh.opening_rims(&[FaceId(0), FaceId(1)]).is_empty());
    }
}
