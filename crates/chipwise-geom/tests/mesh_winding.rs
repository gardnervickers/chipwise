use chipwise_geom::{Bvh, FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh};
use std::f64::consts::PI;

fn triangle(scale: f64) -> TriMesh {
    let face = FaceId(0);
    TriMesh::new(
        vec![
            Point3::new(-1.0, -1.0, 0.0),
            Point3::new(1.0, -1.0, 0.0),
            Point3::new(0.0, 2.0, 0.0),
        ]
        .into_iter()
        .map(|p| scale * p)
        .collect(),
        vec![[0, 1, 2]],
        vec![face],
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}

#[test]
fn far_triangle_includes_the_integrated_quadratic_moment() {
    let mesh = triangle(1.0);
    let bvh = Bvh::new(&mesh);
    let p = 8.0 * Point3::Z;
    let exact = bvh.winding_number_exact(p);
    let approximation = bvh.winding_number(p);
    // The triangle has area 3, centroid at zero and E[x²+y²] = 2/3.
    // The linear moment vanishes, isolating the quadratic correction.
    let dipole = -3.0 / (4.0 * PI * p.z.powi(2));
    let quadratic = 3.0 / (4.0 * PI * p.z.powi(4));
    assert!((approximation - (dipole + quadratic)).abs() < 1e-16);
    assert!((approximation - exact).abs() < (dipole - exact).abs() / 20.0);
}

#[test]
fn winding_falls_back_when_moment_scale_underflows() {
    let scale = 1e-90;
    let mesh = triangle(scale);
    let bvh = Bvh::new(&mesh);
    let p = (8.0 * scale) * Point3::Z;
    let exact = bvh.winding_number_exact(p);
    assert!(exact < -0.003);
    assert_eq!(bvh.winding_number(p), exact);
}
