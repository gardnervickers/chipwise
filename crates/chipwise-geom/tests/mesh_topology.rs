use chipwise_geom::{
    Bvh, FaceId, FaceInfo, MeshBuildOptions, Part, Point3, Rigid, SurfaceHint, TriMesh, Unit3,
    Vec3, glam::DQuat,
};

const FREE: FaceInfo = FaceInfo {
    id: FaceId(10),
    hint: SurfaceHint::Freeform,
};
const PLANE: FaceInfo = FaceInfo {
    id: FaceId(90),
    hint: SurfaceHint::Plane {
        normal: Unit3::Z,
        offset_mm: 0.0,
    },
};

#[test]
fn face_runs_stay_ordered_without_reordering_triangles() {
    let mesh = TriMesh::new(
        vec![Point3::ZERO, Point3::X, Point3::Y],
        vec![[0, 1, 2]; 4],
        vec![FREE.id, PLANE.id, FREE.id, FREE.id],
        vec![PLANE, FREE],
        MeshBuildOptions::default(),
    )
    .unwrap();
    assert_eq!(mesh.face_triangle_ranges(FREE.id), &[0..1, 2..4]);
    assert_eq!(
        mesh.face_triangle_ranges(PLANE.id),
        std::slice::from_ref(&(1..2))
    );
    assert!(mesh.face_triangle_ranges(FaceId(999)).is_empty());
    assert_eq!(mesh.triangle_area(0), Some(0.5));
    assert_eq!(mesh.triangle_normal(0), Some(Unit3::Z));

    let transform = Rigid::<Part, Part>::from_rotation_translation(
        DQuat::from_rotation_y(std::f64::consts::FRAC_PI_2),
        Vec3::new(3.0, 2.0, 1.0),
    )
    .unwrap();
    let moved = mesh.transformed(&transform).unwrap();
    assert_eq!(moved.face_of(), mesh.face_of());
    assert_eq!(
        moved.vertices()[0],
        transform
            .apply_point(chipwise_geom::PointIn::new(Point3::ZERO))
            .into_inner()
    );
    let SurfaceHint::Plane { normal, offset_mm } = moved.faces()[0].hint else {
        panic!("plane hint expected");
    };
    for &p in moved.vertices() {
        assert!((normal.get().dot(p) - offset_mm).abs() < 1e-14);
    }
    assert!((moved.triangle_area(0).unwrap() - 0.5).abs() < 1e-14);
}

#[test]
fn validation_and_degenerate_cleanup_are_explicit() {
    let vertices = vec![
        Point3::ZERO,
        Point3::X,
        Point3::Y,
        Point3::new(1.0, 3.0, 5.0),
        Point3::new(3.0, 9.0, 15.0),
    ];
    let build = |triangles: Vec<[u32; 3]>, face_of, faces, drop_degenerate| {
        TriMesh::new(
            vertices.clone(),
            triangles,
            face_of,
            faces,
            MeshBuildOptions {
                drop_degenerate,
                weld_tolerance_mm: None,
            },
        )
    };
    assert!(build(vec![[0, 1, 99]], vec![FREE.id], vec![FREE], false).is_err());
    assert!(build(vec![[0, 1, 2]], vec![], vec![FREE], false).is_err());
    assert!(build(vec![[0, 1, 2]], vec![PLANE.id], vec![FREE], false).is_err());
    assert!(build(vec![[0, 1, 2]], vec![FREE.id], vec![FREE, FREE], false).is_err());
    let indices = vec![[0, 0, 2], [0, 3, 4], [0, 1, 2]];
    let retained = build(indices.clone(), vec![FREE.id; 3], vec![FREE], false).unwrap();
    assert_eq!(retained.triangles(), indices);
    assert_eq!(retained.triangle_normal(0), None);
    assert_eq!(retained.triangle_normal(1), None);
    assert_eq!(retained.triangle_area(1), Some(0.0));
    let all_edges = retained.edge_adjacency();
    for vertex in [0, 1, 2, 3, 4, u32::MAX] {
        let mut expected = all_edges.clone();
        expected.retain(|edge| edge.vertices.contains(&vertex));
        assert_eq!(retained.incident_edges(vertex), expected);
    }
    let dropped = build(indices, vec![FREE.id; 3], vec![FREE], true).unwrap();
    assert_eq!(dropped.triangles(), &[[0, 1, 2]]);
}

#[test]
fn weld_uses_earliest_representative_within_radius() {
    let mesh = TriMesh::new(
        vec![
            Point3::new(-0.09, 0.0, 0.0),
            Point3::new(0.09, 0.0, 0.0),
            Point3::ZERO,
            Point3::Y,
            Point3::Z,
        ],
        vec![[2, 3, 4], [1, 3, 4]],
        vec![FREE.id; 2],
        vec![FREE],
        MeshBuildOptions {
            drop_degenerate: false,
            weld_tolerance_mm: Some(0.10),
        },
    )
    .unwrap();
    assert_eq!(mesh.vertices().len(), 4);
    assert_eq!(mesh.triangles(), &[[0, 2, 3], [1, 2, 3]]);
    let edges = mesh.edge_adjacency();
    assert!(
        edges
            .windows(2)
            .all(|pair| pair[0].vertices < pair[1].vertices)
    );
    assert_eq!(mesh.boundary_edges(), vec![[0, 2], [0, 3], [1, 2], [1, 3]]);
    assert!(!mesh.is_closed());
}

#[test]
fn exact_weld_closes_a_tetrahedron_and_exposes_feature_normals() {
    let vertices = [Point3::ZERO, Point3::X, Point3::Y, Point3::Z];
    let triangles = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    let mesh = TriMesh::new(
        triangles
            .into_iter()
            .flatten()
            .map(|i| vertices[i])
            .collect(),
        vec![[0, 1, 2], [3, 4, 5], [6, 7, 8], [9, 10, 11]],
        vec![FREE.id; 4],
        vec![FREE],
        MeshBuildOptions {
            drop_degenerate: false,
            weld_tolerance_mm: Some(0.0),
        },
    )
    .unwrap();
    assert!(mesh.is_closed());
    assert!(mesh.boundary_edges().is_empty());
    let bvh = Bvh::new(&mesh);
    let hit = bvh
        .closest_point(Point3::splat(-1.0), f64::INFINITY)
        .unwrap();
    let expected = Vec3::splat(-1.0).normalize();
    assert!((hit.pseudo_normal(&mesh).unwrap().get() - expected).length() < 1e-14);
    let hit = bvh
        .closest_point(Point3::new(0.5, -1.0, -1.0), f64::INFINITY)
        .unwrap();
    let expected = Vec3::new(0.0, -1.0, -1.0).normalize();
    assert!((hit.pseudo_normal(&mesh).unwrap().get() - expected).length() < 1e-14);
}
