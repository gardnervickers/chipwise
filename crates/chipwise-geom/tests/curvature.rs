use chipwise_geom::{
    Bvh, FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceCurvature, SurfaceHint, TriMesh, Unit3,
    Vec3,
};

#[test]
fn analytic_principal_curvatures_follow_winding_and_axis() {
    let hint = SurfaceHint::Cylinder {
        axis_point: Point3::ZERO,
        axis: Unit3::Y,
        radius_mm: 8.0,
    };
    let point = Point3::new(8.0, -3.0, 0.0);
    for sign in [-1.0, 1.0] {
        let n = Unit3::new(sign * Vec3::X).unwrap();
        let frame = SurfaceCurvature::analytic(hint, point, n).unwrap();
        assert_eq!(frame.normal(), n);
        assert_eq!(frame.form(Vec3::Y, Vec3::Y), 0.0);
        assert_eq!(frame.form(Vec3::Z, Vec3::Z), sign / 8.0);
        assert_eq!(frame.form(Vec3::Y, Vec3::Z), 0.0);
    }
}

#[test]
fn local_mesh_fit_recovers_cylinder_curvature_and_principal_direction() {
    let radius = 12.0;
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    for i in 0..=16 {
        let angle = 0.05 * (f64::from(i) - 8.0);
        for j in 0..=8 {
            points.push(Point3::new(
                radius * angle.cos(),
                radius * angle.sin(),
                0.4 * f64::from(j),
            ));
        }
    }
    for i in 0..16 {
        for j in 0..8 {
            let a = i * 9 + j;
            triangles.extend([[a, a + 9, a + 10], [a, a + 10, a + 1]]);
        }
    }
    let face = FaceId(10);
    let mesh = TriMesh::new(
        points,
        triangles.clone(),
        vec![face; triangles.len()],
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap();
    let hit = Bvh::new(&mesh)
        .closest_point(Point3::new(radius + 0.1, 0.0, 1.6), 1.0)
        .unwrap();
    let frame = SurfaceCurvature::at_hit(&mesh, &hit, 0.001).unwrap();
    assert!(frame.normal().angle_to(&Unit3::X) < 1.0e-10);
    assert!((frame.form(Vec3::Y, Vec3::Y) - radius.recip()).abs() < 1.0e-6);
    assert!(frame.form(Vec3::Z, Vec3::Z).abs() < 1.0e-10);
    assert!(frame.form(Vec3::Y, Vec3::Z).abs() < 1.0e-10);
}
