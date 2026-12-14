#[path = "mesh_queries/coupons.rs"]
mod coupons;
#[path = "mesh_queries/oracle.rs"]
mod oracle;
#[path = "mesh_queries/winding.rs"]
mod winding;

use chipwise_geom::{
    Aabb3, Bvh, FaceId, FaceInfo, MeshBuildOptions, Point3, PointIn, SectionLoop, SurfaceHint,
    TriMesh, TriangleFeature, Unit3, UnitIn, Vec3,
};
use proptest::{prelude::*, test_runner::RngSeed};
use rayon::ThreadPoolBuilder;
use std::sync::LazyLock;

fn near(actual: f64, expected: f64, tol: f64) {
    assert!(
        (actual - expected).abs() <= tol,
        "wanted {expected} ± {tol}, got {actual}"
    );
}

#[test]
fn rays_through_box_faces_edges_and_from_inside() {
    let cube = coupons::cube();
    let tree = Bvh::new(&cube);
    let face_hit = tree
        .ray_cast(Point3::new(0.1, -0.4, 5.0), Unit3::NEG_Z, 5.0)
        .unwrap();
    assert_eq!(face_hit.t, 4.0);
    assert_eq!(face_hit.normal, Unit3::Z);
    assert_eq!(face_hit.point, Point3::new(0.1, -0.4, 1.0));
    assert_eq!(face_hit.face, cube.face_of()[face_hit.triangle as usize]);
    let triangle = cube.triangle(face_hit.triangle).unwrap();
    let reconstructed: Point3 = triangle
        .into_iter()
        .zip(face_hit.barycentric)
        .map(|(point, weight)| point * weight)
        .sum();
    assert!(reconstructed.distance(face_hit.point) < 1e-14);
    near(face_hit.barycentric.into_iter().sum(), 1.0, 1e-14);

    let ray_along_edge = Point3::new(-4.0, 1.0, 1.0);
    assert_eq!(
        tree.ray_cast(ray_along_edge, Unit3::X, 3.0).unwrap().point,
        Point3::new(-1.0, 1.0, 1.0)
    );
    assert!(tree.ray_cast(ray_along_edge, Unit3::X, 2.99).is_none());

    let inside = tree.ray_cast(Point3::ZERO, Unit3::Y, 2.0).unwrap();
    assert_eq!(inside.t, 1.0);
    assert_eq!(inside.normal, Unit3::Y);

    let origin = 5.0 * Point3::Z;
    let hit = tree.ray_cast(origin, Unit3::NEG_Z, 10.0).unwrap();
    // Both top triangles share the diagonal through the ray.
    assert_eq!((hit.t, hit.triangle), (4.0, 2));
    let hits = tree.ray_cast_all(origin, Unit3::NEG_Z, 10.0);
    assert_eq!(
        hits.iter()
            .map(|hit| (hit.t, hit.triangle))
            .collect::<Vec<_>>(),
        vec![(4.0, 2), (4.0, 3), (6.0, 0), (6.0, 1)]
    );
}

#[test]
fn ray_parameters_agree_with_sphere_and_tilted_box() {
    let r = 5.0;
    let sphere = coupons::uv_sphere(r, 32, 64);
    let tree = Bvh::new(&sphere);
    let origin = Point3::new(1.2, 0.7, 8.0);
    let hit = tree.ray_cast(origin, Unit3::NEG_Z, 10.0).unwrap();
    let expected = origin.z - (r * r - origin.x * origin.x - origin.y * origin.y).sqrt();
    // Two angular differences per triangle bound the sphere's chord error.
    assert!(hit.t >= expected);
    near(hit.t, expected, 0.02);

    let tilted_cube = coupons::tilted_cube();
    let transform = coupons::tilted_cube_transform();
    let origin = transform
        .apply_point(PointIn::new(Point3::new(-0.1, 0.4, 7.0)))
        .into_inner();
    let direction = transform.apply_unit(UnitIn::new(Unit3::NEG_Z)).into_inner();
    let hit = Bvh::new(&tilted_cube)
        .ray_cast(origin, direction, 10.0)
        .unwrap();
    near(hit.t, 6.0, 1e-13);
    assert!(hit.normal.angle_to(&-direction) < 1e-13);
}

#[test]
fn shared_edge_parameter_and_tie_are_independent_of_opposite_vertices() {
    let id = FaceId(7);
    let mesh = TriMesh::new(
        vec![
            Point3::new(1.0, 0.0, 1.0),
            Point3::new(-2.0, 0.0, 1.1),
            Point3::new(0.0, -0.3, 1.0),
            Point3::new(0.0, 0.1, 1.0),
        ],
        vec![[0, 1, 2], [1, 0, 3]],
        vec![id; 2],
        vec![FaceInfo {
            id,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap();
    // Different vertices opposite the edge must give exactly the same t.
    // The inclusive common hit must still be found across separate leaves.
    let bvh = Bvh::with_leaf_size(&mesh, 1).unwrap();
    let hits = bvh.ray_cast_all(Point3::ZERO, Unit3::Z, 2.0);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].t.to_bits(), hits[1].t.to_bits());
    assert_eq!([hits[0].triangle, hits[1].triangle], [0, 1]);
    near(hits[0].t, 1.0 + 0.1 / 3.0, 1e-15);
    let nearest = bvh.ray_cast(Point3::ZERO, Unit3::Z, hits[0].t).unwrap();
    assert_eq!(nearest.triangle, 0);
}

#[test]
fn closest_point_reports_local_feature_and_winding_normal() {
    let face = FaceId(99);
    let triangle = TriMesh::new(
        vec![Point3::ZERO, 2.0 * Point3::X, 2.0 * Point3::Y],
        vec![[0, 1, 2]],
        vec![face],
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap();
    let tree = Bvh::new(&triangle);
    for (query, expected, feature) in [
        (
            Point3::new(-0.2, -0.1, 0.3),
            Point3::ZERO,
            TriangleFeature::Vertex(0),
        ),
        (
            Point3::new(1.0, -0.2, -0.3),
            Point3::X,
            TriangleFeature::Edge(0),
        ),
        (
            Point3::new(1.1, 1.1, 0.3),
            Point3::new(1.0, 1.0, 0.0),
            TriangleFeature::Edge(1),
        ),
        (
            Point3::new(-0.2, 1.0, 0.3),
            Point3::Y,
            TriangleFeature::Edge(2),
        ),
        (
            Point3::new(0.5, 0.75, -0.3),
            Point3::new(0.5, 0.75, 0.0),
            TriangleFeature::Face,
        ),
    ] {
        let hit = tree.closest_point(query, 1.0).unwrap();
        assert_eq!(tree.closest_point_on_triangle(query, 0), Some(hit));
        assert!(tree.closest_point_on_triangle(query, 1).is_none());
        assert_eq!(hit.feature, feature);
        assert_eq!(hit.face, face);
        assert_eq!(hit.triangle, 0);
        assert_eq!(hit.normal, Unit3::Z);
        assert!(hit.point.distance(expected) < 1e-14);
        near(hit.distance, query.distance(expected), 1e-14);
        assert!(tree.closest_point(query, hit.distance * 0.99).is_none());
    }
}

#[test]
fn closest_feature_pseudonormals_follow_adjacent_faces() {
    let cube = coupons::cube();
    let bvh = Bvh::new(&cube);
    let corner = bvh.closest_point(Point3::new(1.3, 1.4, 1.5), 1.0).unwrap();
    assert!(matches!(corner.feature, TriangleFeature::Vertex(_)));
    let outward = Unit3::new(Vec3::ONE).unwrap();
    assert!(corner.pseudo_normal(&cube).unwrap().angle_to(&outward) < 1e-14);

    let edge = bvh.closest_point(Point3::new(1.3, 1.4, 0.2), 1.0).unwrap();
    assert!(matches!(edge.feature, TriangleFeature::Edge(_)));
    let outward = Unit3::new(Vec3::X + Vec3::Y).unwrap();
    assert!(edge.pseudo_normal(&cube).unwrap().angle_to(&outward) < 1e-14);

    let face = bvh.closest_point(Point3::new(1.3, -0.5, 0.2), 1.0).unwrap();
    assert_eq!(face.feature, TriangleFeature::Face);
    assert_eq!(face.pseudo_normal(&cube), Some(face.normal));
}

#[test]
fn candidate_queries_include_boundaries_and_zero_length_segments() {
    let cube = coupons::cube();
    let bvh = Bvh::new(&cube);
    let bounds = Aabb3::from_points([Point3::splat(-1.0), Point3::splat(1.0)]);
    let mut candidates = vec![u32::MAX];
    bvh.triangles_in_aabb(&bounds, &mut candidates).unwrap();
    assert_eq!(candidates, (0..12).collect::<Vec<_>>());
    let face_p = Point3::new(1.25, -0.1, 0.2);
    bvh.triangles_near_segment_cylinder(face_p, face_p, 0.25, &mut candidates)
        .unwrap();
    assert!(!candidates.contains(&u32::MAX));
    assert!(candidates.contains(&bvh.closest_point(face_p, 0.25).unwrap().triangle));
    let far = Point3::splat(9.0);
    bvh.triangles_near_segment_cylinder(far, far, 0.25, &mut candidates)
        .unwrap();
    assert!(candidates.is_empty());
}

fn section_area(section: &SectionLoop, normal: Unit3) -> f64 {
    assert!(section.closed);
    let points = section.polyline.points();
    assert_eq!(points.first(), points.last());
    assert_eq!(section.faces.len(), points.len() - 1);
    let anchor = points[0];
    0.5 * points
        .windows(2)
        .map(|pair| (pair[0] - anchor).cross(pair[1] - anchor).dot(normal.get()))
        .sum::<f64>()
}

#[test]
fn sphere_section_has_tessellated_radius_and_outward_orientation() {
    let r = 5.0;
    let h = 0.25;
    let (rings, slices) = (64, 128);
    let mesh = coupons::uv_sphere(r, rings, slices);
    let sections = Bvh::new(&mesh)
        .section_plane(h * Point3::Z, Unit3::Z, 1e-10)
        .unwrap();
    assert_eq!(sections.len(), 1);
    let section = &sections[0];
    assert!(section_area(section, Unit3::Z) > 0.0);
    assert!(section.faces.iter().all(|&face| face == mesh.faces()[0].id));
    let radius = (r * r - h * h).sqrt();
    // From each patch's angular midpoint, great-circle distance to any
    // vertex is bounded by the chart half-diagonal. The patch lies outside
    // the corresponding inner sphere, including convex combinations of its
    // vertices, which gives an inner radius for the horizontal cut.
    let latitude_span = std::f64::consts::PI / rings as f64;
    let longitude_span = std::f64::consts::TAU / slices as f64;
    let sagitta = r * (1.0 - (latitude_span.hypot(longitude_span) / 2.0).cos());
    let section_bound = radius - ((r - sagitta).powi(2) - h * h).sqrt();
    for point in section.polyline.points() {
        near(point.z, h, 1e-12);
        let projected_radius = point.x.hypot(point.y);
        assert!(projected_radius <= radius + 1e-12);
        near(projected_radius, radius, section_bound);
    }
}

#[test]
fn section_preserves_hole_and_boundary_orientations() {
    let mesh = coupons::box_with_hole();
    let sections = Bvh::new(&mesh)
        .section_plane(Point3::ZERO, Unit3::Z, 0.0)
        .unwrap();
    assert_eq!(sections.len(), 2);
    // The outer wall has the first contributing triangle in the fixture.
    near(section_area(&sections[0], Unit3::Z), 16.0, 1e-13);
    near(section_area(&sections[1], Unit3::Z), -4.0, 1e-13);
    assert_eq!(
        sections[0]
            .faces
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        4
    );
    assert_eq!(
        sections[1]
            .faces
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        4
    );
}

#[test]
fn section_through_vertices_edges_and_tangent_vertex() {
    let cube = coupons::cube();
    let bvh = Bvh::new(&cube);
    let vertex_normal = Unit3::new(Vec3::ONE).unwrap();
    let sections = bvh.section_plane(Point3::Z, vertex_normal, 0.0).unwrap();
    assert_eq!(sections.len(), 1);
    near(
        section_area(&sections[0], vertex_normal),
        2.0 * 3.0_f64.sqrt(),
        1e-13,
    );
    let edge_normal = Unit3::new(Vec3::new(1.0, 1.0, 0.0)).unwrap();
    let sections = bvh.section_plane(Point3::ZERO, edge_normal, 0.0).unwrap();
    assert_eq!(sections.len(), 1);
    near(
        section_area(&sections[0], edge_normal),
        4.0 * 2.0_f64.sqrt(),
        1e-13,
    );
    assert!(
        bvh.section_plane(Point3::ONE, vertex_normal, 0.0)
            .unwrap()
            .is_empty()
    );

    let top = bvh.section_plane(Point3::Z, Unit3::Z, 0.0).unwrap();
    assert_eq!(top.len(), 1);
    near(section_area(&top[0], Unit3::Z), 4.0, 1e-13);
    assert!(
        bvh.section_plane(Point3::NEG_Z, Unit3::Z, 0.0)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn open_mesh_sections_return_open_paths_and_fractional_winding() {
    let cube = coupons::cube();
    let kept = [0usize, 1, 4, 5, 6, 7, 8, 9, 10, 11];
    let mesh = TriMesh::new(
        cube.vertices().to_vec(),
        kept.map(|i| cube.triangles()[i]).to_vec(),
        kept.map(|i| cube.face_of()[i]).to_vec(),
        cube.faces()
            .iter()
            .copied()
            .filter(|face| face.id != cube.face_of()[2])
            .collect(),
        MeshBuildOptions::default(),
    )
    .unwrap();
    assert!(!mesh.is_closed());
    let bvh = Bvh::new(&mesh);
    let sections = bvh.section_plane(Point3::ZERO, Unit3::X, 0.0).unwrap();
    assert_eq!(sections.len(), 1);
    let path = &sections[0];
    assert!(!path.closed);
    assert_ne!(
        path.polyline.points().first(),
        path.polyline.points().last()
    );
    assert_eq!(path.polyline.points().first().unwrap().z, 1.0);
    assert_eq!(path.polyline.points().last().unwrap().z, 1.0);
    assert_eq!(path.faces.len(), path.polyline.points().len() - 1);

    near(bvh.winding_number_exact(Point3::ZERO), 5.0 / 6.0, 1e-14);
    assert!(bvh.is_inside(Point3::ZERO));
    let above_hole = 1.01 * Point3::Z;
    assert!((0.49..0.5).contains(&bvh.winding_number_exact(above_hole)));
    assert!(!bvh.is_inside(above_hole));
    assert!(bvh.signed_distance(above_hole, 5.0).unwrap() > 0.0);

    // The missing cap crosses the winding threshold continuously through its
    // opening. Probe both sides well within the approximation margin.
    let below = (1.0 - 1e-8) * Point3::Z;
    let above = (1.0 + 1e-8) * Point3::Z;
    assert!(bvh.winding_number_exact(below) > 0.5);
    assert!(bvh.winding_number_exact(above) < 0.5);
    winding::assert_matches_exact(
        &bvh,
        [
            Point3::ZERO,
            above_hole,
            below,
            Point3::Z,
            above,
            Point3::new(1e5, 1e6, 1e7),
        ]
        .into_iter()
        .chain(winding::surface_probes(&mesh, 5)),
    );
}

#[test]
fn closed_coupons_have_integer_winding_away_from_boundary() {
    for (mesh, inside, outside) in [
        (coupons::cube(), Point3::ZERO, 1.1 * Point3::X),
        (
            coupons::tilted_cube(),
            Point3::new(1.4, -2.2, 1.6),
            Point3::ZERO,
        ),
        (
            coupons::uv_sphere(2.0, 16, 32),
            Point3::ZERO,
            2.1 * Point3::Z,
        ),
        (coupons::icosphere(2.0, 2), Point3::ZERO, 2.1 * Point3::Z),
        (
            coupons::cylinder(2.0, 1.0, 32),
            Point3::ZERO,
            1.1 * Point3::Z,
        ),
        (coupons::cone(2.0, 3.0, 32), Point3::Z, -0.1 * Point3::Z),
        (
            coupons::torus(3.0, 1.0, 32, 16),
            3.0 * Point3::X,
            Point3::ZERO,
        ),
        (coupons::box_with_hole(), 1.5 * Point3::X, Point3::ZERO),
    ] {
        assert!(mesh.is_closed());
        let bvh = Bvh::new(&mesh);
        near(bvh.winding_number_exact(inside), 1.0, 1e-13);
        near(bvh.winding_number_exact(outside), 0.0, 1e-13);
        near(bvh.winding_number(inside), 1.0, Bvh::DEFAULT_WINDING_ERROR);
        near(bvh.winding_number(outside), 0.0, Bvh::DEFAULT_WINDING_ERROR);
        winding::assert_matches_exact(
            &bvh,
            [inside, outside, Point3::new(-1e4, 1e5, 1e6)]
                .into_iter()
                .chain(winding::surface_probes(&mesh, 8)),
        );
    }
}

#[test]
fn signed_crossings_keep_multiplicity_orientation_and_cavities() {
    let cube = coupons::cube();
    let center = Point3::new(0.17, -0.33, 0.12);
    let shell = Point3::new(0.64, -0.23, 0.54);
    let outside = Point3::new(0.17, -0.33, -1.25);
    for (outer, inner, expected) in [
        (1, 1, [2., 1., 0.]),
        (1, -1, [0., 1., 0.]),
        (-1, -1, [-2., -1., 0.]),
        (-1, 1, [0., -1., 0.]),
    ] {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        for (scale, orientation) in [(1.0, outer), (0.5, inner)] {
            let offset = vertices.len() as u32;
            vertices.extend(cube.vertices().iter().map(|v| *v * scale));
            for indices in cube.triangles() {
                let mut t = indices.map(|i| i + offset);
                if orientation < 0 {
                    t.swap(1, 2);
                }
                triangles.push(t);
            }
        }
        let face = FaceId(0);
        let mesh = TriMesh::new(
            vertices,
            triangles,
            vec![face; 2 * cube.triangles().len()],
            vec![FaceInfo {
                id: face,
                hint: SurfaceHint::Freeform,
            }],
            MeshBuildOptions::default(),
        )
        .unwrap();
        let bvh = Bvh::new(&mesh);
        assert!(bvh.oriented_boundary_edges().is_empty());
        for (p, n) in [center, shell, outside].into_iter().zip(expected) {
            near(bvh.winding_number_exact(p), n, 1e-13);
            assert_eq!(bvh.is_inside(p), n >= 0.5);
        }
    }
}

#[test]
fn ambiguous_rays_and_tilted_surface_probes_match_solid_angles() {
    for mesh in [coupons::cube(), coupons::tilted_cube()] {
        let bvh = Bvh::new(&mesh);
        let mut points = Vec::new();
        for i in 0..mesh.triangles().len() as u32 {
            let [a, b, c] = mesh.triangle(i).unwrap();
            for q in [a, (a + b) / 2., (a + b + c) / 3.] {
                for dz in [-3., -0.25, -1e-11, 0., 1e-11] {
                    points.push(q + dz * Point3::Z);
                }
            }
        }
        for point in points {
            assert_eq!(
                bvh.is_inside(point),
                bvh.winding_number_exact(point) >= 0.5,
                "{point:?}"
            );
        }
    }
}

#[test]
fn winding_accuracy_can_be_tightened_to_the_exact_sum() {
    let mesh = coupons::torus(3.0, 1.0, 48, 24);
    let bvh = Bvh::new(&mesh);
    for point in [
        Point3::new(4.0, 0.01, 0.001),
        Point3::new(0.3, 1.7, 2.1),
        Point3::new(3.0, 0.1, 0.1),
        Point3::new(123.0, 45.0, 67.0),
    ] {
        let exact = bvh.winding_number_exact(point);
        assert_eq!(bvh.winding_number_with_accuracy(point, 0.0).unwrap(), exact);
        for max_error in [1e-6, 5e-4, Bvh::DEFAULT_WINDING_ERROR, 0.1] {
            near(
                bvh.winding_number_with_accuracy(point, max_error).unwrap(),
                exact,
                max_error,
            );
        }
    }
}

static RANDOM_COUPONS: LazyLock<[TriMesh; 3]> = LazyLock::new(|| {
    [
        coupons::tilted_cube(),
        coupons::icosphere(2.0, 2),
        coupons::torus(3.0, 1.0, 20, 12),
    ]
});
static RANDOM_TREES: LazyLock<[Bvh<'static>; 3]> =
    LazyLock::new(|| std::array::from_fn(|i| Bvh::new(&RANDOM_COUPONS[i])));
static CUBE: LazyLock<TriMesh> = LazyLock::new(coupons::cube);

fn point(range: std::ops::Range<f64>) -> impl Strategy<Value = Point3> {
    (range.clone(), range.clone(), range).prop_map(|(x, y, z)| Point3::new(x, y, z))
}

fn triangles(mesh: &TriMesh) -> impl Iterator<Item = (u32, [Point3; 3])> + '_ {
    (0..mesh.triangles().len() as u32).map(|index| (index, mesh.triangle(index).unwrap()))
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 128,
        rng_seed: RngSeed::Fixed(0x010b_2c30),
        ..ProptestConfig::default()
    })]

    #[test]
    fn ray_cast_matches_brute_force(
        coupon in 0..3usize,
        origin in point(-6.0..6.0),
        target in point(-2.5..2.5),
        length in 1.0..18.0f64,
    ) {
        let bvh = &RANDOM_TREES[coupon];
        let mesh = bvh.mesh();
        let direction = Unit3::new(target - origin);
        prop_assume!(direction.is_some());
        let direction = direction.unwrap();
        let mut expected: Vec<_> = triangles(mesh)
            .filter_map(|(index, triangle)| {
                let t = oracle::ray_parameter(origin, direction.get(), triangle)?;
                (t <= length).then_some((t, index))
            })
            .collect();
        expected.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let actual = bvh.ray_cast_all(origin, direction, length);
        prop_assert_eq!(actual.len(), expected.len());
        for (actual, (expected_t, expected_index)) in actual.iter().zip(expected) {
            prop_assert_eq!(actual.triangle, expected_index);
            prop_assert!((actual.t - expected_t).abs() < 1e-10);
        }
        let nearest = bvh.ray_cast(origin, direction, length);
        prop_assert_eq!(nearest.map(|hit| (hit.t, hit.triangle)), actual.first().map(|hit| (hit.t, hit.triangle)));
    }

    #[test]
    fn closest_point_matches_brute_force(
        coupon in 0..3usize,
        query in point(-6.0..6.0),
        max_distance in 0.01..10.0f64,
    ) {
        let bvh = &RANDOM_TREES[coupon];
        let mesh = bvh.mesh();
        let expected = triangles(mesh)
            .map(|(_, triangle)| query.distance(oracle::closest_on_triangle(query, triangle)))
            .fold(f64::INFINITY, f64::min);
        let actual = bvh.closest_point(query, max_distance);
        if expected <= max_distance {
            prop_assert!(actual.is_some());
            let actual = actual.unwrap();
            prop_assert!((actual.distance - expected).abs() < 1e-11);
            let triangle = mesh.triangle(actual.triangle).unwrap();
            prop_assert!(actual.point.distance(oracle::closest_on_triangle(query, triangle)) < 1e-11);
            prop_assert_eq!(actual.face, mesh.face_of()[actual.triangle as usize]);
        } else {
            prop_assert!(actual.is_none());
        }
    }

    #[test]
    fn arbitrary_segment_candidates_cover_the_brute_force_capsule(
        coupon in 0..3usize,
        a in point(-5.0..5.0),
        b in point(-5.0..5.0),
        radius in 0.0..2.0f64,
    ) {
        let bvh = &RANDOM_TREES[coupon];
        let mesh = bvh.mesh();
        let mut actual = Vec::new();
        bvh.triangles_near_segment_cylinder(a, b, radius, &mut actual).unwrap();
        prop_assert!(actual.windows(2).all(|pair| pair[0] < pair[1]));
        for (index, triangle) in triangles(mesh) {
            if oracle::segment_triangle_distance(a, b, triangle) <= radius {
                prop_assert!(actual.binary_search(&index).is_ok(), "missed triangle {}", index);
            }
        }
    }

    #[test]
    fn signed_distance_matches_closed_form_for_box(query in point(-3.0..3.0)) {
        let offset = query.abs() - Vec3::ONE;
        let expected = offset.max(Vec3::ZERO).length() + offset.max_element().min(0.0);
        let actual = Bvh::new(&CUBE).signed_distance(query, 10.0).unwrap();
        prop_assert!((actual - expected).abs() < 1e-12);
    }
}

#[test]
fn batched_query_bytes_are_identical_at_one_and_four_threads() {
    let mesh = coupons::box_with_hole();
    let bvh = Bvh::new(&mesh);
    let points: Vec<_> = (0..33)
        .map(|i| Point3::new(f64::from(i) * 0.125 - 2.0, 0.9, 0.2))
        .collect();
    let rays: Vec<_> = points
        .iter()
        .map(|&p| (p + 4.0 * Point3::Z, Unit3::NEG_Z, 8.0))
        .collect();
    let distance: Vec<_> = points.iter().map(|&p| (p, 10.0)).collect();
    let bounds: Vec<_> = points
        .iter()
        .map(|&p| Aabb3::from_points([p]).expanded(0.5))
        .collect();
    let segments: Vec<_> = points
        .iter()
        .map(|&p| (p, -p + 0.1 * Point3::Y, 0.35))
        .collect();
    let planes: Vec<_> = points
        .iter()
        .map(|p| (p.x * 0.75 * Point3::Z, Unit3::Z, 1e-9))
        .collect();

    let run = |threads| {
        ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let ray_hits = bvh.ray_cast_batch(&rays);
                let all_ray_hits = bvh.ray_cast_all_batch(&rays);
                let closest = bvh.closest_point_batch(&distance);
                let boxes = bvh.triangles_in_aabb_batch(&bounds);
                let cylinders = bvh.triangles_near_segment_cylinder_batch(&segments);
                let sections = bvh.section_plane_batch(&planes);
                let winding = bvh.winding_number_batch(&points);
                let inside = bvh.is_inside_batch(&points);
                let signed = bvh.signed_distance_batch(&distance);
                for ((hit, &(point, axis, max_t)), (section, &(origin, normal, tol))) in
                    ray_hits.iter().zip(&rays).zip(sections.iter().zip(&planes))
                {
                    assert_eq!(
                        hit.as_ref().map(|hit| (hit.t, hit.triangle)),
                        bvh.ray_cast(point, axis, max_t)
                            .map(|hit| (hit.t, hit.triangle))
                    );
                    assert_eq!(
                        section.as_ref().unwrap(),
                        &bvh.section_plane(origin, normal, tol).unwrap()
                    );
                }
                serde_json::to_vec(&(
                    ray_hits,
                    all_ray_hits,
                    closest,
                    boxes,
                    cylinders,
                    sections,
                    winding,
                    inside,
                    signed,
                ))
                .unwrap()
            })
    };
    assert_eq!(run(1), run(4));
}
