#[path = "mesh_queries/coupons.rs"]
mod coupons;

use chipwise_geom::region::{
    restrict_boundary, restrict_faces, restrict_height, restrict_slope, silhouette,
};
use chipwise_geom::{
    Chart, FaceId, FaceInfo, MeshBuildOptions, MeshSubset, Part, Point2, Point3, PointIn,
    Polyline2, Rigid, SurfaceHint, TriMesh, Unit3, UnitIn, Vec3, glam::DQuat,
};
use std::f64::consts::PI;

fn signed_area(ring: &Polyline2) -> f64 {
    assert_eq!(ring.points().first(), ring.points().last());
    ring.points()
        .windows(2)
        .map(|points| points[0].perp_dot(points[1]))
        .sum::<f64>()
        * 0.5
}

#[test]
fn region_selection_preserves_faces_and_compacts_vertices() {
    let cube = coupons::cube();
    let face = cube.faces()[1];
    let subset = restrict_faces(&cube, &[face.id, FaceId(u32::MAX), face.id]);
    assert_eq!(subset.triangles, vec![2, 3]);
    let materialized = subset.materialize(&cube).unwrap();
    assert_eq!(materialized.vertices().len(), 4);
    assert_eq!(materialized.faces(), &[face]);
    assert_eq!(materialized.face_of(), &[face.id; 2]);
    for (index, original) in subset.triangles.into_iter().enumerate() {
        assert_eq!(materialized.triangle(index as u32), cube.triangle(original));
    }
    assert!(
        MeshSubset {
            triangles: vec![99],
        }
        .materialize(&cube)
        .is_err()
    );

    let chart =
        Rigid::<Part, Chart>::from_rotation_translation(DQuat::IDENTITY, Vec3::X * 2.0).unwrap();
    let window = Polyline2::new(vec![
        Point2::new(1.0, -1.0),
        Point2::new(3.0, -1.0),
        Point2::new(3.0, 0.0),
        Point2::new(1.0, 0.0),
    ])
    .unwrap();
    let selection = restrict_boundary(&cube, &window, &chart).unwrap();
    assert_eq!(selection.triangles, vec![1, 2, 4, 5, 7, 10]);
    assert!(
        restrict_boundary(
            &cube,
            &Polyline2::new(vec![Point2::ZERO, Point2::ONE]).unwrap(),
            &chart
        )
        .is_err()
    );
}

#[test]
fn slope_band_selects_a_spherical_cap_and_height_band_intersects_cylinder_walls() {
    let sphere = coupons::uv_sphere(2.0, 32, 64);
    let cap = restrict_slope(&sphere, Unit3::Z, 0.0, PI / 4.0).unwrap();
    assert_eq!(cap.triangles.len(), 64 + 7 * 2 * 64);
    for index in cap.triangles {
        let vertices = sphere.triangle(index).unwrap();
        assert!(
            vertices
                .iter()
                .all(|point| point.z >= 2.0 / 2.0_f64.sqrt() - 1e-12)
        );
    }
    assert!(restrict_slope(&sphere, Unit3::Z, 0.6, 0.2).is_err());

    let cylinder = coupons::cylinder(1.0, 3.0, 36);
    let middle = restrict_height(&cylinder, Unit3::Z, -0.4, -0.2).unwrap();
    assert_eq!(middle.triangles, (0..72).collect::<Vec<_>>());
    let top_touch = restrict_height(&cylinder, Unit3::Z, 3.0, 3.0).unwrap();
    assert_eq!(top_touch.triangles.len(), 72 + 36);
    assert!(restrict_height(&cylinder, Unit3::Z, f64::NAN, 0.0).is_err());
}

#[test]
fn sphere_outline_matches_its_radius_within_surface_faceting() {
    let radius = 3.0;
    let sphere = coupons::icosphere(radius, 3);
    for direction in [
        Unit3::Z,
        Unit3::X,
        Unit3::new(Vec3::new(1.0, -2.0, 3.0)).unwrap(),
        Unit3::new(Vec3::new(0.04, 0.5, -0.004)).unwrap(),
    ] {
        let outline = silhouette(&sphere, direction).unwrap();
        assert_eq!(outline.loops.len(), 1);
        assert!(signed_area(&outline.loops[0]) > 0.0);
        for points in outline.loops[0].points().windows(2) {
            for point in [points[0], (points[0] + points[1]) * 0.5] {
                assert!(point.length() <= radius + 1e-12);
                assert!(radius - point.length() < 0.017);
            }
        }
    }
}

#[test]
fn box_projection_gives_analytic_rectangle_and_tilted_hexagon() {
    let normal = Unit3::Z;
    let aligned = silhouette(&coupons::cube(), normal).unwrap();
    assert_eq!(aligned.loops.len(), 1);
    assert_eq!(aligned.loops[0].points().len(), 5);
    assert!((signed_area(&aligned.loops[0]) - 4.0).abs() < 1e-12);

    let cube = coupons::tilted_cube();
    let tilted = silhouette(&cube, normal).unwrap();
    assert_eq!(tilted.loops.len(), 1);
    assert_eq!(tilted.loops[0].points().len(), 7);
    let transform = coupons::tilted_cube_transform();
    let expected_area = 4.0
        * [Unit3::X, Unit3::Y, Unit3::Z]
            .into_iter()
            .map(|u| {
                transform
                    .apply_unit(UnitIn::new(u))
                    .into_inner()
                    .get()
                    .z
                    .abs()
            })
            .sum::<f64>();
    assert!((signed_area(&tilted.loops[0]) - expected_area).abs() < 1e-12);
    for point in &tilted.loops[0].points()[..6] {
        assert!(cube.vertices().iter().any(|&vertex| {
            let chart = tilted
                .part_to_chart
                .apply_point(PointIn::new(vertex))
                .into_inner();
            chart.truncate().distance(*point) < 1e-12
        }));
    }
}

#[test]
fn projected_through_hole_remains_clockwise() {
    let outline = silhouette(&coupons::box_with_hole(), Unit3::Z).unwrap();
    let mut areas: Vec<_> = outline.loops.iter().map(signed_area).collect();
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas, vec![-4.0, 16.0]);
}

fn panels(rectangles: &[[f64; 4]]) -> TriMesh {
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for (i, &[left, bottom, right, top]) in rectangles.iter().enumerate() {
        let first = vertices.len() as u32;
        let z = i as f64;
        vertices.extend([
            Point3::new(left, bottom, z),
            Point3::new(right, bottom, z),
            Point3::new(right, top, z),
            Point3::new(left, top, z),
        ]);
        triangles.push([first, first + 1, first + 2]);
        triangles.push([first, first + 2, first + 3]);
        if i % 2 == 1 {
            let start = triangles.len() - 2;
            for triangle in &mut triangles[start..] {
                triangle.swap(1, 2);
            }
        }
    }
    freeform_mesh(vertices, triangles)
}

fn freeform_mesh(vertices: Vec<Point3>, triangles: Vec<[u32; 3]>) -> TriMesh {
    let id = FaceId(42);
    let assignments = vec![id; triangles.len()];
    TriMesh::new(
        vertices,
        triangles,
        assignments,
        vec![FaceInfo {
            id,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}

#[test]
fn silhouette_unions_overlapping_layers_and_keeps_point_touching_islands() {
    let mesh = panels(&[
        [0.0, 0.0, 4.0, 2.0],
        [2.0, 0.0, 6.0, 2.0],  // Coincident exposed sides over a subsegment.
        [3.0, -1.0, 5.0, 3.0], // Crosses and hides portions of those sides.
        [0.5, 0.5, 1.5, 1.5],  // Entirely covered.
        [6.0, 2.0, 7.0, 3.0],  // Touches at a point only.
        [8.0, 0.0, 9.0, 1.0],  // Separate island.
    ]);
    let outline = silhouette(&mesh, Unit3::Z).unwrap();
    let mut areas = outline.loops.iter().map(signed_area).collect::<Vec<_>>();
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas, vec![1.0, 1.0, 16.0]);
}

#[test]
fn silhouette_joins_a_rational_crossing_on_two_collinear_edges() {
    let points = [
        (0.0, 2.0),
        (14.0, 12.0),
        (11.0, 2.0),
        (16.0, 2.0),
        (3.0, 2.0),
        (11.0, 4.0),
        (6.0, 0.0),
        (11.0, 3.0),
        (16.0, 3.0),
    ];
    let vertices = points
        .into_iter()
        .enumerate()
        .map(|(i, (x, y))| Point3::new(x, y, (i / 3) as f64))
        .collect();
    let mesh = freeform_mesh(vertices, vec![[0, 1, 2], [3, 4, 5], [6, 7, 8]]);
    let outline = silhouette(&mesh, Unit3::Z).unwrap();
    assert_eq!(outline.loops.len(), 1);
    let ring = &outline.loops[0];
    assert!((signed_area(ring) - 190.0 / 3.0).abs() < 1e-12);
    // Two horizontal segments meet the same slant at (28/3, 2) in part XY.
    // The intersection must have one identity even though it is rounded
    // when represented as a Point2.
    let crossing = Point2::new(-4.0, -4.0 / 3.0);
    assert_eq!(
        ring.points()
            .iter()
            .filter(|p| p.distance(crossing) < 1e-12)
            .count(),
        1
    );
}
