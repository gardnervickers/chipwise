use chipwise_geom::Point2;
use chipwise_geom::plane2d::{
    BooleanOp, Containment, Contour2, OffsetOptions, OffsetSide, Region2, Seg2,
};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use std::f64::consts::{FRAC_PI_4, PI, TAU};

const EPS: f64 = 1e-9;

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() < tolerance,
        "expected {expected}, got {actual}, tolerance {tolerance}"
    );
}

fn polygon(points: &[(f64, f64)]) -> Region2 {
    let bulges: Vec<_> = points.iter().map(|&(x, y)| [x, y, 0.0]).collect();
    let outer = Contour2::from_bulges(&bulges, true, EPS).unwrap();
    Region2::from_contours(vec![outer], EPS).unwrap()
}

fn perimeter(region: &Region2) -> f64 {
    loops(region).map(Contour2::length).sum()
}

fn loops(region: &Region2) -> impl Iterator<Item = &Contour2> {
    region
        .components()
        .iter()
        .flat_map(|c| std::iter::once(&c.outer).chain(&c.holes))
}

#[test]
fn rounded_rectangle_dilation_keeps_analytic_corners() {
    let width = 10.0;
    let height = 6.0;
    let radius = 1.25;
    let rectangle = Region2::rectangle(Point2::ZERO, Point2::new(width, height)).unwrap();
    let output = rectangle.offset(radius, OffsetOptions::default()).unwrap();
    close(output.approximation.chord_error_mm, 0.0, EPS);
    close(output.approximation.quantization_grid_mm, 0.0, EPS);
    assert_eq!(output.region.components().len(), 1);
    let rounded = &output.region.components()[0].outer;
    let corners: Vec<_> = rounded
        .segments()
        .iter()
        .filter_map(|segment| match segment {
            Seg2::Arc {
                from,
                to,
                center,
                ccw,
            } => {
                assert!(*ccw);
                close(from.distance(*center), radius, EPS);
                close(to.distance(*center), radius, EPS);
                Some(*center)
            }
            Seg2::Line { .. } => None,
        })
        .collect();
    assert_eq!(corners.len(), 4);
    for point in [
        Point2::ZERO,
        Point2::new(width, 0.0),
        Point2::new(width, height),
        Point2::new(0.0, height),
    ] {
        assert!(corners.iter().any(|corner| corner.distance(point) < EPS));
    }
    assert_eq!(rounded.segments().len(), 8);
    close(rounded.length(), 2.0 * (width + height) + TAU * radius, EPS);
    close(
        rounded.signed_area(),
        width * height + 2.0 * (width + height) * radius + PI * radius * radius,
        EPS,
    );
    close(
        output.region.bounds().min.distance(Point2::splat(-radius)),
        0.0,
        EPS,
    );
    close(
        output
            .region
            .bounds()
            .max
            .distance(Point2::new(width + radius, height + radius)),
        0.0,
        EPS,
    );
    let replay = rectangle.offset(radius, OffsetOptions::default()).unwrap();
    assert_eq!(
        serde_json::to_vec(&output).unwrap(),
        serde_json::to_vec(&replay).unwrap()
    );
}

#[test]
fn erosion_can_vanish_split_or_merge_holes() {
    let narrow = Region2::rectangle(Point2::ZERO, Point2::new(4.0, 10.0)).unwrap();
    assert!(
        narrow
            .offset(-2.01, OffsetOptions::default())
            .unwrap()
            .region
            .components()
            .is_empty()
    );

    let neck = polygon(&[
        (0.0, 0.0),
        (4.0, 0.0),
        (4.0, 1.5),
        (8.0, 1.5),
        (8.0, 0.0),
        (12.0, 0.0),
        (12.0, 4.0),
        (8.0, 4.0),
        (8.0, 2.5),
        (4.0, 2.5),
        (4.0, 4.0),
        (0.0, 4.0),
    ]);
    let split = neck.offset(-0.6, OffsetOptions::default()).unwrap().region;
    assert_eq!(split.components().len(), 2);
    assert_eq!(
        split.contains(Point2::new(2.0, 2.0), EPS),
        Containment::Inside
    );
    assert_eq!(
        split.contains(Point2::new(10.0, 2.0), EPS),
        Containment::Inside
    );
    assert_eq!(
        split.contains(Point2::new(6.0, 2.0), EPS),
        Containment::Outside
    );

    let outer = Region2::rectangle(Point2::ZERO, Point2::splat(20.0)).unwrap();
    let hole_a = Region2::circle(Point2::new(8.0, 10.0), 1.0).unwrap();
    let hole_b = Region2::circle(Point2::new(12.0, 10.0), 1.0).unwrap();
    let source = Region2::from_contours(
        [&outer, &hole_a, &hole_b]
            .into_iter()
            .map(|r| r.components()[0].outer.clone())
            .collect(),
        EPS,
    )
    .unwrap();
    let grown = source
        .offset(-1.25, OffsetOptions::default())
        .unwrap()
        .region;
    assert_eq!(grown.components().len(), 1);
    assert_eq!(grown.components()[0].holes.len(), 1);
    assert_eq!(
        grown.contains(Point2::splat(10.0), EPS),
        Containment::Outside
    );
    assert_eq!(
        grown.contains(Point2::new(10.0, 13.0), EPS),
        Containment::Inside
    );
}

#[test]
fn circle_offsets_maintain_radius_and_inward_l_preserves_reentrant_fillet() {
    let center = Point2::new(13.0, -7.0);
    let radius = 4.0;
    let circle = Region2::circle(center, radius).unwrap();
    for delta in [-1.5, 2.75] {
        let output = circle.offset(delta, OffsetOptions::default()).unwrap();
        let r = radius + delta;
        close(output.region.area(), PI * r * r, EPS);
        close(output.region.signed_clearance(center), r, EPS);
        close(perimeter(&output.region), TAU * r, EPS);
        assert!(
            output.region.components()[0]
                .outer
                .segments()
                .iter()
                .all(|s| {
                    matches!(s, Seg2::Arc { center: actual, .. } if actual.distance(center) < EPS)
                })
        );
    }

    let l = polygon(&[
        (0.0, 0.0),
        (6.0, 0.0),
        (6.0, 2.0),
        (2.0, 2.0),
        (2.0, 6.0),
        (0.0, 6.0),
    ]);
    let eroded = l.offset(-0.5, OffsetOptions::default()).unwrap().region;
    let arcs: Vec<_> = loops(&eroded)
        .flat_map(Contour2::segments)
        .filter(|s| matches!(s, Seg2::Arc { .. }))
        .collect();
    let [
        Seg2::Arc {
            center,
            from,
            to,
            ccw,
        },
    ] = arcs.as_slice()
    else {
        panic!("expected a single concave arc, got {arcs:?}");
    };
    assert!(!ccw);
    close(center.distance(Point2::splat(2.0)), 0.0, EPS);
    close(from.distance(*center), 0.5, EPS);
    close(to.distance(*center), 0.5, EPS);
    let near_corner = Point2::splat(2.0 - 0.5 * FRAC_PI_4.cos());
    close(eroded.signed_clearance(near_corner), 0.0, EPS);
}

#[test]
fn short_input_edge_uses_bounded_integer_offset_fallback() {
    let input = polygon(&[
        (0.0, 0.0),
        (2e-7, 0.0),
        (10.0, 0.0),
        (10.0, 6.0),
        (0.0, 6.0),
    ]);
    let delta = 1.25;
    let output = input.offset(delta, OffsetOptions::default()).unwrap();
    assert_eq!(output.region.components().len(), 1);
    assert!(output.approximation.quantization_grid_mm > 0.0);
    assert!(output.approximation.chord_error_mm > 0.0);
    let boundary = &output.region.components()[0].outer;
    let bound = output.approximation.total_error_mm() + 1e-6;
    for segment in boundary.segments() {
        for t in [0.0, 0.5, 1.0] {
            let point = segment.point_at(t);
            close(input.signed_clearance(point), -delta, bound);
        }
    }
}

#[test]
fn cutter_region_includes_stock_allowance_and_construction_reserve() {
    let region = Region2::circle(Point2::ZERO, 8.0).unwrap();
    let options = OffsetOptions::default();
    let cutter = region.cutter_region(2.0, 0.5, options).unwrap();
    close(
        cutter.region.signed_clearance(Point2::ZERO),
        8.0 - 2.0 - 0.5 - options.tolerance_mm,
        EPS,
    );
    assert!(region.cutter_region(-2.0, 0.0, options).is_err());
}

#[test]
fn open_offset_chooses_side_without_closing_ends() {
    let path = Contour2::from_bulges(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]], false, EPS).unwrap();
    for (side, y) in [(OffsetSide::Left, 2.0), (OffsetSide::Right, -2.0)] {
        let output = path.offset_open(2.0, side).unwrap();
        assert_eq!(output.len(), 1);
        let open = &output[0];
        assert!(!open.is_closed());
        close(open.point_at(0.0).distance(Point2::new(0.0, y)), 0.0, EPS);
        close(
            open.point_at(open.length()).distance(Point2::new(10.0, y)),
            0.0,
            EPS,
        );
    }
}

#[test]
fn overlapping_circle_boolean_areas_and_arc_retention_match_closed_forms() {
    let radius: f64 = 2.0;
    let separation: f64 = 2.0;
    let a = Region2::circle(Point2::ZERO, radius).unwrap();
    let b = Region2::circle(Point2::X * separation, radius).unwrap();
    let overlap = 2.0 * radius.powi(2) * (separation / (2.0 * radius)).acos()
        - 0.5 * separation * (4.0 * radius.powi(2) - separation.powi(2)).sqrt();
    let disk = PI * radius * radius;
    for (op, expected, n) in [
        (BooleanOp::Union, 2.0 * disk - overlap, 1),
        (BooleanOp::Intersection, overlap, 1),
        (BooleanOp::Difference, disk - overlap, 1),
        (BooleanOp::Xor, 2.0 * (disk - overlap), 2),
    ] {
        let result = a.boolean(&b, op, OffsetOptions::default()).unwrap();
        let replay = a.boolean(&b, op, OffsetOptions::default()).unwrap();
        close(result.region.area(), expected, EPS);
        assert_eq!(result.region.components().len(), n);
        close(result.approximation.chord_error_mm, 0.0, EPS);
        assert!(
            loops(&result.region)
                .flat_map(Contour2::segments)
                .all(|s| matches!(s, Seg2::Arc { .. }))
        );
        assert_eq!(
            serde_json::to_vec(&result).unwrap(),
            serde_json::to_vec(&replay).unwrap()
        );
    }
}

#[test]
fn rectangle_minus_circle_and_disjoint_union_preserve_nesting() {
    let rectangle = Region2::rectangle(Point2::ZERO, Point2::new(12.0, 8.0)).unwrap();
    let disk = Region2::circle(Point2::new(6.0, 4.0), 3.0).unwrap();
    let difference = rectangle
        .boolean(&disk, BooleanOp::Difference, OffsetOptions::default())
        .unwrap();
    close(difference.region.area(), 96.0 - 9.0 * PI, EPS);
    assert_eq!(difference.region.components().len(), 1);
    assert_eq!(difference.region.components()[0].holes.len(), 1);
    let inner = Region2::circle(Point2::new(6.0, 4.0), 1.0).unwrap();
    let disjoint = difference
        .region
        .boolean(&inner, BooleanOp::Union, OffsetOptions::default())
        .unwrap();
    assert_eq!(disjoint.region.components().len(), 2);
    assert_eq!(disjoint.region.components()[0].holes.len(), 1);
    // General topology may chord the circles. Convert the reported length
    // bound into an area bound using the boundary bands of the three loops.
    let error = disjoint.approximation.total_error_mm();
    let area_error = 2.0 * perimeter(&disjoint.region) * error + 12.0 * PI * error * error;
    close(disjoint.region.area(), 96.0 - 8.0 * PI, EPS + area_error);
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 96,
        rng_seed: RngSeed::Fixed(0x019d_01c0),
        ..ProptestConfig::default()
    })]

    #[test]
    fn each_offset_boundary_sample_lies_at_the_requested_clearance(
        radii in prop::collection::vec(5.0f64..10.0, 5..12),
        delta in 0.1f64..1.0,
    ) {
        let points: Vec<_> = radii
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let angle = TAU * i as f64 / radii.len() as f64;
                (r * angle.cos(), r * angle.sin())
            })
            .collect();
        let input = polygon(&points);
        for delta in [delta, -delta] {
            let output = input.offset(delta, OffsetOptions::default()).unwrap();
            prop_assert!(!output.region.components().is_empty());
            let bound = output.approximation.total_error_mm() + 1e-6;
            for loop_ in loops(&output.region) {
                for segment in loop_.segments() {
                    for sample in 0..=16 {
                        let at = segment.point_at(f64::from(sample) / 16.0);
                        let error = (input.signed_clearance(at) + delta).abs();
                        prop_assert!(
                            error <= bound,
                            "boundary at {:?}: deviation {} above {} for delta {}",
                            at, error, bound, delta
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn linear_boolean_union_intersection_satisfy_area_identity(
        half_width_a in 1.0f64..15.0,
        half_height_a in 1.0f64..15.0,
        half_width_b in 1.0f64..15.0,
        half_height_b in 1.0f64..15.0,
        angle in -1.0f64..1.0,
        x in -10.0f64..10.0,
        y in -10.0f64..10.0,
    ) {
        let a = Region2::rectangle(
            Point2::new(-half_width_a, -half_height_a),
            Point2::new(half_width_a, half_height_a),
        )
        .unwrap();
        let b = polygon(
            &[(-half_width_b, -half_height_b), (half_width_b, -half_height_b),
              (half_width_b, half_height_b), (-half_width_b, half_height_b)]
                .map(|(u, v)| (x + u * angle.cos() - v * angle.sin(), y + u * angle.sin() + v * angle.cos())),
        );
        let union = a.boolean(&b, BooleanOp::Union, OffsetOptions::default()).unwrap();
        let intersection = a.boolean(&b, BooleanOp::Intersection, OffsetOptions::default()).unwrap();
        let max_error = union
            .approximation
            .total_error_mm()
            .max(intersection.approximation.total_error_mm());
        let area_error = 2.0 * (perimeter(&a) + perimeter(&b)) * max_error
            + 8.0 * PI * max_error * max_error;
        let error = (union.region.area() + intersection.region.area() - a.area() - b.area()).abs();
        prop_assert!(
            error < area_error + EPS,
            "area identity deviation {} exceeds {} with positional budget {}",
            error, area_error, max_error
        );
    }
}

#[test]
fn rounded_off_coincidence_spends_boolean_tolerance() {
    let a = Region2::circle(Point2::ZERO, 1.0).unwrap();
    let b = Region2::circle(Point2::new(1e-7, 0.0), 1.0).unwrap();
    let xor = a
        .boolean(&b, BooleanOp::Xor, OffsetOptions::default())
        .unwrap();
    assert!(xor.approximation.total_error_mm() >= 1e-7);
    let exact = a
        .boolean(&a, BooleanOp::Xor, OffsetOptions::default())
        .unwrap();
    assert!(exact.region.components().is_empty());
    assert_eq!(exact.approximation.total_error_mm(), 0.0);
}
