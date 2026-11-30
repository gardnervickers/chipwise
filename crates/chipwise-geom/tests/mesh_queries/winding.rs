use chipwise_geom::{Bvh, Point3, TriMesh};

pub(super) fn surface_probes(mesh: &TriMesh, samples: usize) -> Vec<Point3> {
    let count = mesh.triangles().len();
    let mut probes = Vec::new();
    for triangle in (0..count).step_by(count.div_ceil(samples).max(1)) {
        let i = triangle as u32;
        let Some(normal) = mesh.triangle_normal(i) else {
            continue;
        };
        let [a, b, c] = mesh.triangle(i).unwrap();
        let center = a + 0.27 * (b - a) + 0.31 * (c - a);
        for offset in [-1e-7, -1e-10, 1e-10, 1e-7] {
            probes.push(center + offset * normal.get());
        }
    }
    probes
}

pub(super) fn assert_matches_exact(bvh: &Bvh<'_>, points: impl IntoIterator<Item = Point3>) {
    for point in points {
        let exact = bvh.winding_number_exact(point);
        let approx = bvh.winding_number(point);
        assert!(
            (approx - exact).abs() <= Bvh::DEFAULT_WINDING_ERROR,
            "default winding bound at {point}: exact {exact}, approximate {approx}"
        );
        let inside = exact >= 0.5;
        assert_eq!(bvh.is_inside(point), inside, "winding {exact} at {point}");
        let unsigned = bvh.closest_point(point, f64::INFINITY).unwrap().distance;
        let signed = bvh.signed_distance(point, f64::INFINITY).unwrap();
        assert_eq!(signed.abs(), unsigned, "distance magnitude at {point}");
        if unsigned > 0.0 {
            assert_eq!(
                signed.is_sign_negative(),
                inside,
                "signed distance {signed} at {point}, winding {exact}"
            );
        }
    }
}
