use chipwise_geom::{Aabb3, Bvh, FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh};

#[test]
fn inspection_window_moves_independently_of_scene_crop() {
    // Survey panels lie in YZ planes and share the same footprint. The scene
    // crop stays fixed while the rectangular inspection window moves along X.
    let panel_x = [5.0, 3.75, 4.0, 7.0, 8.25];
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for x in panel_x {
        let first = vertices.len() as u32;
        vertices.extend([
            Point3::new(x, 0.25, 0.25),
            Point3::new(x, 0.75, 0.25),
            Point3::new(x, 0.25, 0.75),
        ]);
        triangles.push([first, first + 1, first + 2]);
    }
    let face = FaceId(0);
    let mesh = TriMesh::new(
        vertices,
        triangles,
        vec![face; panel_x.len()],
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap();
    let bvh = Bvh::with_leaf_size(&mesh, 1).unwrap();
    let crop = Aabb3::from_points([Point3::new(4.0, 0.0, 0.0), Point3::new(8.0, 1.0, 1.0)]);
    let window = |right| {
        Aabb3::from_points([
            Point3::new(right - 2.0, 0.0, 0.0),
            Point3::new(right, 1.0, 1.0),
        ])
    };
    let mut candidates = vec![u32::MAX];

    // An invalid sensor tolerance leaves the inspection unresolved.
    assert!(
        bvh.triangles_near_box_in_aabb(&window(3.0), f64::NAN, &crop, &mut candidates)
            .is_err()
    );

    for (right, tolerance, expected) in [
        (3.0, 1.0, &[2][..]),
        (4.0, 1.0, &[0, 2][..]),
        // Squaring this tolerance underflows. A conservative crop fallback
        // still has to retain the panel touching the inspection window.
        (4.0, f64::MIN_POSITIVE, &[2][..]),
    ] {
        let core = window(right);
        bvh.triangles_near_box_in_aabb(&core, tolerance, &crop, &mut candidates)
            .unwrap();
        assert!(candidates.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(
            candidates
                .iter()
                .all(|&id| (4.0..=8.0).contains(&panel_x[id as usize]))
        );

        // Both rectangles cover a panel's entire YZ footprint, so X alone
        // gives its exact distance. The inspection resolves broad-phase
        // candidates with this independent check.
        let detected: Vec<_> = candidates
            .iter()
            .copied()
            .filter(|&id| {
                let x = panel_x[id as usize];
                (core.min.x - x).max(x - core.max.x).max(0.0) <= tolerance
            })
            .collect();
        assert_eq!(detected, expected);
    }
}
