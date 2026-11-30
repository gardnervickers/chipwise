use chipwise_geom::plane2d::medial::{MedialAxis, medial_axis};
use chipwise_geom::{Contour2, Point2, Region2};
use std::collections::BTreeSet;

fn axis_twice(region: &Region2, tol: f64) -> MedialAxis {
    let axis = medial_axis(region, tol).unwrap();
    assert_eq!(
        serde_json::to_vec(&axis).unwrap(),
        serde_json::to_vec(&medial_axis(region, tol).unwrap()).unwrap()
    );
    assert!(axis.sample_spacing_mm <= 2.0 * tol);
    axis
}

fn box_clearance(p: Point2, width: f64, height: f64) -> f64 {
    p.x.min(width - p.x).min(p.y).min(height - p.y)
}

fn check_clearance(axis: &MedialAxis, tol: f64, clearance: impl Fn(Point2) -> f64) {
    assert!(!axis.vertices.is_empty());
    for vertex in &axis.vertices {
        let expected = clearance(vertex.point);
        assert!(expected > 0.0, "outside vertex {vertex:?}");
        assert!(
            (vertex.radius_mm - expected).abs() <= 2.0 * tol,
            "{vertex:?}, expected {expected}"
        );
    }
    for edge in &axis.edges {
        assert!(edge.vertex_indices.len() >= 2);
        for pair in edge.vertex_indices.windows(2) {
            let a = axis.vertices[pair[0]].point;
            let b = axis.vertices[pair[1]].point;
            assert_ne!(pair[0], pair[1]);
            for j in 1..10 {
                assert!(clearance(a.lerp(b, f64::from(j) / 10.0)) > 0.0);
            }
        }
    }
}

fn ends(axis: &MedialAxis) -> BTreeSet<usize> {
    let mut degree = vec![0; axis.vertices.len()];
    for edge in &axis.edges {
        degree[edge.vertex_indices[0]] += 1;
        degree[*edge.vertex_indices.last().unwrap()] += 1;
    }
    (0..degree.len()).filter(|&i| degree[i] == 1).collect()
}

#[test]
fn rectangle_has_a_spine_and_four_end_branches() {
    let tol = 0.025;
    let width = 12.0;
    let height = 4.0;
    let region = Region2::rectangle(Point2::ZERO, Point2::new(width, height)).unwrap();
    let axis = axis_twice(&region, tol);
    check_clearance(&axis, tol, |p| box_clearance(p, width, height));
    assert!((axis.max_inscribed_circle().unwrap().radius_mm - 2.0).abs() < 1e-10);
    let branches = axis.branch_points();
    assert_eq!(branches.len(), 2, "{branches:?}");
    assert!(branches[0].point.distance(Point2::new(2.0, 2.0)) <= 2.0 * tol);
    assert!(branches[1].point.distance(Point2::new(10.0, 2.0)) <= 2.0 * tol);
    let tips = ends(&axis);
    assert_eq!(tips.len(), 4);
    for corner in [
        Point2::ZERO,
        Point2::new(0.0, height),
        Point2::new(width, 0.0),
        Point2::new(width, height),
    ] {
        assert!(
            tips.iter()
                .any(|&index| axis.vertices[index].point.distance(corner) <= 3.0 * tol)
        );
    }
}

#[test]
fn circle_is_exact_even_when_supplied_as_two_semicircles() {
    let center = Point2::new(3.0, -7.0);
    let radius = 4.0;
    let direct = Region2::circle(center, radius).unwrap();
    let semicircles =
        Contour2::from_bulges(&[[-1.0, -7.0, 1.0], [7.0, -7.0, 1.0]], true, 0.0).unwrap();
    let split = Region2::from_contours(vec![semicircles], 0.0).unwrap();
    for region in [direct, split] {
        let axis = axis_twice(&region, 0.01);
        assert_eq!(axis.vertices.len(), 1);
        assert!(axis.edges.is_empty());
        assert!(axis.branch_points().is_empty());
        let circle = axis.max_inscribed_circle().unwrap();
        assert_eq!(circle.point, center);
        assert_eq!(circle.radius_mm, radius);
        assert_eq!(axis.sample_spacing_mm, 0.0);
        assert_eq!(axis.approximation.max_error_mm(), 0.0);
    }
}

#[test]
fn l_shape_finds_the_reflex_corner_and_stays_inside() {
    let corners = [
        [0.0, 0.0, 0.0],
        [6.0, 0.0, 0.0],
        [6.0, 2.0, 0.0],
        [2.0, 2.0, 0.0],
        [2.0, 6.0, 0.0],
        [0.0, 6.0, 0.0],
    ];
    let contour = Contour2::from_bulges(&corners, true, 0.0).unwrap();
    let region = Region2::from_contours(vec![contour], 0.0).unwrap();
    let tol = 0.04;
    let axis = axis_twice(&region, tol);
    check_clearance(&axis, tol, |p| {
        box_clearance(p, 6.0, 6.0).min(if p.x > 2.0 && p.y > 2.0 {
            -((p.x - 2.0).min(p.y - 2.0))
        } else {
            (p.x - 2.0).min(0.0).hypot((p.y - 2.0).min(0.0))
        })
    });
    assert!(!axis.edges.is_empty());
    let corners = axis.corners_below_radius(1.0);
    assert_eq!(corners.len(), 1);
    assert_eq!(corners[0].point, Point2::new(2.0, 2.0));
    assert_eq!(corners[0].radius_mm, 0.0);
    assert!(axis.corners_below_radius(0.0).is_empty());
}

#[test]
fn concave_fillet_reports_its_tool_radius_threshold() {
    let bulge = -(std::f64::consts::FRAC_PI_8).tan();
    let contour = Contour2::from_bulges(
        &[
            [0.0, 0.0, 0.0],
            [6.0, 0.0, 0.0],
            [6.0, 2.0, 0.0],
            [3.0, 2.0, bulge],
            [2.0, 3.0, 0.0],
            [2.0, 6.0, 0.0],
            [0.0, 6.0, 0.0],
        ],
        true,
        1e-10,
    )
    .unwrap();
    let region = Region2::from_contours(vec![contour], 1e-10).unwrap();
    let axis = axis_twice(&region, 0.04);
    assert!(axis.corners_below_radius(0.9).is_empty());
    let corners = axis.corners_below_radius(1.1);
    assert_eq!(corners.len(), 1);
    assert!((corners[0].radius_mm - 1.0).abs() <= 1e-12);
    let midpoint = Point2::splat(3.0 - std::f64::consts::FRAC_1_SQRT_2);
    assert!(corners[0].point.distance(midpoint) <= 1e-12);
}

#[test]
fn rectangular_ring_has_an_interior_cycle_and_analytic_radii() {
    let (width, height) = (12.0, 10.0);
    let center = Point2::new(6.0, 5.0);
    let radius = 1.5;
    let shell = Region2::rectangle(Point2::ZERO, Point2::new(width, height)).unwrap();
    let hole = Region2::circle(center, radius).unwrap();
    let ring = Region2::from_contours(
        vec![
            shell.components()[0].outer.clone(),
            hole.components()[0].outer.clone(),
        ],
        1e-8,
    )
    .unwrap();
    let tol = 0.04;
    let axis = axis_twice(&ring, tol);
    check_clearance(&axis, tol, |p| {
        box_clearance(p, width, height).min(p.distance(center) - radius)
    });
    assert!(axis.approximation.chord_error_mm > 0.0);
    assert!(
        contains_cycle(&axis),
        "hole's medial ring is disconnected at this sampling resolution"
    );
    assert!(axis.max_inscribed_circle().unwrap().radius_mm >= 2.1);
}

fn contains_cycle(axis: &MedialAxis) -> bool {
    let mut labels: Vec<_> = (0..axis.vertices.len()).collect();
    for edge in &axis.edges {
        let a = labels[edge.vertex_indices[0]];
        let b = labels[*edge.vertex_indices.last().unwrap()];
        if a == b {
            return true;
        }
        for label in &mut labels {
            if *label == b {
                *label = a;
            }
        }
    }
    false
}

#[test]
fn invalid_or_unrepresentable_sampling_requests_return_errors() {
    let region = Region2::rectangle(Point2::ZERO, Point2::ONE).unwrap();
    for tol in [0.0, -0.01, f64::INFINITY, f64::NAN, 1e-12] {
        assert!(medial_axis(&region, tol).is_err());
    }
}

#[test]
fn holes_touching_at_one_vertex_share_a_triangulation_site() {
    let rectangle = |min, max| {
        Region2::rectangle(Point2::splat(min), Point2::splat(max))
            .unwrap()
            .components()[0]
            .outer
            .clone()
    };
    let region = Region2::from_contours(
        vec![
            rectangle(0.0, 12.0),
            rectangle(3.0, 6.0),
            rectangle(6.0, 9.0),
        ],
        0.0,
    )
    .unwrap();
    let axis = axis_twice(&region, 0.04);
    check_clearance(&axis, 0.04, |p| {
        let distance_outside = |min: f64, max: f64| {
            let d = (Point2::splat(min) - p).max(p - Point2::splat(max));
            if d.max_element() < 0.0 {
                d.max_element()
            } else {
                d.max(Point2::ZERO).length()
            }
        };
        box_clearance(p, 12.0, 12.0)
            .min(distance_outside(3.0, 6.0))
            .min(distance_outside(6.0, 9.0))
    });
}
