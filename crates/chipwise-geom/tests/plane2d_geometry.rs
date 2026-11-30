use chipwise_geom::glam::DQuat;
use chipwise_geom::plane2d::{Containment, Contour2, Region2, Seg2};
use chipwise_geom::{Chart, Curve3, Part, Point2, Point3, PointIn, Rigid, Vec3};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const EPS: f64 = 1e-9;

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < EPS,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn full_circle_has_exact_area_length_bounds_and_winding() {
    let center = Point2::new(4.0, -2.0);
    let r = 3.0;
    let start = center + Point2::X * r;
    let contour = Contour2::new(
        vec![Seg2::Arc {
            from: start,
            to: start,
            center,
            ccw: true,
        }],
        true,
        0.0,
    )
    .unwrap();
    close(contour.length(), TAU * r);
    close(contour.signed_area(), PI * r * r);
    assert!(contour.is_ccw());
    assert_eq!(contour.bounds().min, center - Point2::splat(r));
    assert_eq!(contour.bounds().max, center + Point2::splat(r));
    assert_eq!(contour.winding_number(center), 1);
    assert_eq!(contour.winding_number(center + Point2::new(-10.0, 0.0)), 0);

    let reversed = contour.reversed();
    assert!(!reversed.is_ccw());
    assert_eq!(reversed.winding_number(center), -1);
    close(reversed.signed_area(), -PI * r * r);
    close(reversed.length(), contour.length());

    let half = contour.length() * 0.5;
    close(contour.point_at(half).distance(center - Point2::X * r), 0.0);
    close(
        contour.tangent_at(half).unwrap().get().distance(-Point2::Y),
        0.0,
    );
    assert_eq!(
        contour.closest_point(center + Point2::Y * 2.0),
        center + Point2::Y * r
    );

    let roundtrip = Contour2::from_bulges(&contour.to_bulges(), true, EPS).unwrap();
    close(roundtrip.signed_area(), contour.signed_area());
    close(roundtrip.length(), contour.length());
    let encoded = serde_json::to_value(contour.segments()[0]).unwrap();
    assert_eq!(encoded["arc"]["ccw"], true);
}

#[test]
fn circular_sector_preserves_sagitta_under_flattening() {
    let r = 2.0;
    let corner = Point2::ZERO;
    let from = Point2::X * r;
    let to = Point2::Y * r;
    let sector = Contour2::new(
        vec![
            Seg2::Arc {
                from,
                to,
                center: corner,
                ccw: true,
            },
            Seg2::Line {
                from: to,
                to: corner,
            },
            Seg2::Line {
                from: corner,
                to: from,
            },
        ],
        true,
        EPS,
    )
    .unwrap();
    close(sector.length(), r * (FRAC_PI_2 + 2.0));
    close(sector.signed_area(), r * r * PI * 0.25);
    assert_eq!(sector.winding_number(Point2::splat(0.5)), 1);
    assert_eq!(sector.winding_number(Point2::splat(1.5)), 0);
    let circle = Region2::circle(corner, r).unwrap();
    let error = 0.002;
    let flattened = circle.components()[0]
        .outer
        .flatten_reported(error)
        .unwrap();
    assert!(flattened.approximation.chord_error_mm > 0.0);
    assert!(flattened.approximation.chord_error_mm <= error);
    let points = flattened.polyline.points();
    for pair in points.windows(2) {
        let sagitta = r - pair[0].lerp(pair[1], 0.5).length();
        assert!(sagitta <= error + EPS);
    }
}

#[test]
fn nested_loops_canonicalize_with_sibling_hole_and_component_order() {
    let outer = Region2::rectangle(Point2::ZERO, Point2::splat(20.0)).unwrap();
    let hole = Region2::rectangle(Point2::splat(2.0), Point2::splat(12.0)).unwrap();
    let island = Region2::rectangle(Point2::splat(4.0), Point2::splat(6.0)).unwrap();
    let second_hole = Region2::rectangle(Point2::new(14.0, 2.0), Point2::new(18.0, 6.0)).unwrap();
    let disjoint = Region2::rectangle(Point2::new(24.0, 1.0), Point2::new(28.0, 3.0)).unwrap();
    let contours: Vec<_> = [&outer, &hole, &island, &second_hole, &disjoint]
        .into_iter()
        .map(|region| region.components()[0].outer.clone())
        .collect();
    let region = Region2::from_contours(contours.clone(), EPS).unwrap();
    let permuted: Vec<_> = contours
        .iter()
        .rev()
        .map(|contour| {
            let mut segments = contour.reversed().segments().to_vec();
            segments.rotate_left(2);
            Contour2::new(segments, true, EPS).unwrap()
        })
        .collect();
    let other = Region2::from_contours(permuted, EPS).unwrap();
    assert_eq!(
        serde_json::to_vec(&region).unwrap(),
        serde_json::to_vec(&other).unwrap()
    );

    close(region.area(), 400.0 - 100.0 - 16.0 + 4.0 + 8.0);
    close(outer.components()[0].outer.length(), 80.0);
    assert_eq!(region.components().len(), 3);
    assert_eq!(
        region
            .components()
            .iter()
            .map(|c| c.holes.len())
            .sum::<usize>(),
        2
    );
    for component in region.components() {
        assert!(component.outer.is_ccw());
        assert!(component.holes.iter().all(|hole| !hole.is_ccw()));
    }
    assert_eq!(
        region.contains(Point2::splat(5.0), EPS),
        Containment::Inside
    );
    assert_eq!(
        region.contains(Point2::splat(3.0), EPS),
        Containment::Outside
    );
    assert_eq!(
        region.contains(Point2::new(2.0 - 0.0005, 5.0), 0.001),
        Containment::OnBoundary
    );
    assert_eq!(
        region.contains(Point2::new(2.0 - 0.0005, 5.0), 0.0001),
        Containment::Inside
    );
    assert_eq!(region.interior_component(Point2::splat(5.0), EPS), Some(1));
    assert_eq!(region.interior_component(Point2::splat(3.0), EPS), None);
    assert_eq!(region.interior_component(Point2::splat(5.0), 1.0), None);
    close(region.signed_clearance(Point2::splat(5.0)), 1.0);
    close(region.signed_clearance(Point2::new(8.0, 6.0)), -2.0);
    close(region.signed_clearance(Point2::new(2.0, 5.0)), 0.0);
    assert_eq!(region.bounds().min, Point2::ZERO);
    assert_eq!(region.bounds().max, Point2::new(28.0, 20.0));
}

#[test]
fn invalid_geometry_is_rejected_before_region_operations() {
    let point = Point2::new(1.0, 1.0);
    let invalid = [
        Seg2::Line {
            from: point,
            to: point,
        },
        Seg2::Line {
            from: point,
            to: Point2::splat(f64::INFINITY),
        },
        Seg2::Arc {
            from: Point2::X,
            to: Point2::Y * 2.0,
            center: Point2::ZERO,
            ccw: true,
        },
    ];
    for segment in invalid {
        assert!(Contour2::new(vec![segment], false, EPS).is_err());
    }
    assert!(
        Contour2::new(
            vec![Seg2::Line {
                from: point,
                to: Point2::ZERO
            }],
            true,
            EPS
        )
        .is_err()
    );

    for scale in [1.0, 1e-95] {
        let crossing = Contour2::from_bulges(
            &[
                [0.0, 0.0, 0.0],
                [4.0 * scale, 4.0 * scale, 0.0],
                [0.0, 4.0 * scale, 0.0],
                [3.0 * scale, 0.0, 0.0],
            ],
            true,
            0.0,
        )
        .unwrap();
        assert!(Region2::from_contours(vec![crossing], 0.0).is_err());
    }

    let a = Region2::rectangle(Point2::ZERO, Point2::splat(10.0)).unwrap();
    let b = Region2::rectangle(Point2::splat(8.0), Point2::splat(12.0)).unwrap();
    let loops = vec![
        a.components()[0].outer.clone(),
        b.components()[0].outer.clone(),
    ];
    assert!(Region2::from_contours(loops, EPS).is_err());
}

#[test]
fn chart_lifting_preserves_major_arc_and_orientation() {
    let r = 4.0;
    let contour = Contour2::new(
        vec![Seg2::Arc {
            from: Point2::X * r,
            to: Point2::Y * r,
            center: Point2::ZERO,
            ccw: false,
        }],
        false,
        EPS,
    )
    .unwrap();
    let chart = Rigid::<Chart, Part>::from_rotation_translation(
        DQuat::from_rotation_y(0.8) * DQuat::from_rotation_x(-0.3),
        Vec3::new(11.0, -5.0, 9.0),
    )
    .unwrap();
    let curves = contour.to_curves3(&chart, -2.0);
    let [arc @ Curve3::Arc { .. }] = curves.as_slice() else {
        panic!("expected one lifted arc, got {curves:?}");
    };
    arc.validate(EPS).unwrap();
    close(arc.radius().unwrap(), r);
    close(arc.length(), contour.length());
    close(arc.sweep().unwrap(), 3.0 * FRAC_PI_2);
    for fraction in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let s = fraction * contour.length();
        let local = contour.point_at(s);
        let world = chart
            .apply_point(PointIn::new(Point3::new(local.x, local.y, -2.0)))
            .into_inner();
        close(arc.point_at(s).distance(world), 0.0);
    }
}

#[test]
fn approximation_records_the_largest_contribution_in_the_requested_stage() {
    use chipwise_geom::plane2d::Approximation;
    use chipwise_geom::tolerance::{ToleranceStage, ToleranceUse};

    let mut usage = ToleranceUse::default();
    let approximation = Approximation {
        chord_error_mm: 2e-5,
        quantization_grid_mm: 1e-6,
        normalization_error_mm: 3e-5,
    };
    approximation
        .record(&mut usage, ToleranceStage::Fitting)
        .unwrap();
    assert_eq!(usage.used(ToleranceStage::Fitting), 3e-5);
    assert_eq!(usage.used(ToleranceStage::Tessellation), 0.0);
    Approximation::default()
        .record(&mut usage, ToleranceStage::Fitting)
        .unwrap();
    assert_eq!(usage.used(ToleranceStage::Fitting), 3e-5);
}

#[test]
fn tolerated_arc_radii_reconcile_without_moving_the_join() {
    let to = Point2::new(0.0, 1.01);
    let from = Point2::X;
    let input = Seg2::Arc {
        from,
        to,
        center: Point2::ZERO,
        ccw: true,
    };
    assert_eq!(input.closest_point(to), to);
    let contour = Contour2::new(vec![input], false, 0.02).unwrap();
    let Seg2::Arc { center, .. } = contour.segments()[0] else {
        panic!("expected arc");
    };
    assert_eq!(contour.closest_point(to), to);
    close(from.distance(center), to.distance(center));
    assert!(contour.approximation().normalization_error_mm > 0.0);
    let length = contour.length();
    assert!(contour.point_at(length - 1e-8).distance(to) < 2e-8);
}

#[test]
fn shallow_arc_keeps_its_bow_and_region_refuses_unresolved_topology() {
    let contour = Contour2::from_bulges(
        &[
            [0.0, 0.0, -9e-9],
            [10_000.0, 0.0, 0.0],
            [10_000.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ],
        true,
        1e-5,
    )
    .unwrap();
    close(contour.segments()[0].point_at(0.5).y, 4.5e-5);
    assert_eq!(contour.winding_number(Point2::new(5_000.0, 2e-5)), 0);
    assert_eq!(contour.winding_number(Point2::new(5_000.0, 6e-5)), 1);
    assert!(matches!(
        Region2::from_contours(vec![contour], 1e-5),
        Err(chipwise_geom::Plane2dError::Resolution(_))
    ));
}
