use chipwise_geom::plane2d::fit::{fit_arcs, fit_arcs_3d, fit_arcs_3d_reported};
use chipwise_geom::plane2d::{Contour2, Seg2};
use chipwise_geom::tolerance::{ToleranceStage, ToleranceUse};
use chipwise_geom::{Curve3, Point2, Point3, Polyline2, Polyline3, Unit3};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

fn polar(angle: f64, radius: f64) -> Point2 {
    Point2::new(angle.cos(), angle.sin()) * radius
}

fn sample_circle(center: Point2, radius: f64, n: usize) -> Vec<Point2> {
    (0..n)
        .map(|i| center + polar(TAU * i as f64 / n as f64, radius))
        .collect()
}

fn assert_two_way(points: &[Point2], fit: &Contour2, tol: f64) {
    let mut closed = points.to_vec();
    if fit.is_closed() && points.first() != points.last() {
        closed.push(points[0]);
    }
    let source = Polyline2::new(closed).unwrap();
    let bound = fit.approximation().normalization_error_mm;
    assert!(bound <= tol);
    for pair in source.points().windows(2) {
        for i in 0..=48 {
            let p = pair[0].lerp(pair[1], f64::from(i) / 48.0);
            assert!(p.distance(fit.closest_point(p)) <= bound + 1e-10);
        }
    }
    for segment in fit.segments() {
        for i in 0..=128 {
            let p = segment.point_at(f64::from(i) / 128.0);
            assert!(source.closest_point(p).2 <= bound + 1e-10);
        }
    }
}

#[test]
fn sampled_circle_fits_whole_and_reports_the_chord_deviation() {
    let center = Point2::new(5.0, 8.0);
    let radius = 2.0;
    let points = sample_circle(center, radius, 96);
    let tol = 0.002;
    let fit = fit_arcs(&points, true, tol).unwrap();
    let [
        Seg2::Arc {
            center: fitted,
            ccw: true,
            from,
            to,
        },
    ] = fit.segments()
    else {
        panic!("expected a single full circle, got {:?}", fit.segments());
    };
    assert_eq!(from, to);
    assert!(fitted.distance(center) < 1e-12);
    assert!((fit.length() - TAU * radius).abs() < 1e-12);
    assert_two_way(&points, &fit, tol);
    let expected = radius * (1.0 - (PI / 96.0).cos());
    let mut usage = ToleranceUse::default();
    fit.approximation()
        .record(&mut usage, ToleranceStage::Fitting)
        .unwrap();
    assert!((usage.used(ToleranceStage::Fitting) - expected).abs() < 1e-10);
    assert_eq!(
        serde_json::to_vec(&fit).unwrap(),
        serde_json::to_vec(&fit_arcs(&points, true, tol).unwrap()).unwrap(),
    );
}

#[test]
fn sampled_rounded_rectangle_retains_four_lines_and_four_tangent_arcs() {
    let corners = [
        (Point2::new(3.0, -2.0), Point2::NEG_Y, Point2::X),
        (Point2::new(3.0, 2.0), Point2::X, Point2::Y),
        (Point2::new(-3.0, 2.0), Point2::Y, Point2::NEG_X),
        (Point2::new(-3.0, -2.0), Point2::NEG_X, Point2::NEG_Y),
    ];
    let mut points = vec![corners[3].0 + corners[3].2];
    for (center, start, end) in corners {
        let previous = *points.last().unwrap();
        points.extend((1..=4).map(|i| previous.lerp(center + start, f64::from(i) / 4.0)));
        let angle = start.y.atan2(start.x);
        points
            .extend((1..16).map(|i| center + polar(angle + FRAC_PI_2 * f64::from(i) / 16.0, 1.0)));
        points.push(center + end);
    }
    let tol = 0.002;
    let fit = fit_arcs(&points, true, tol).unwrap();
    assert_eq!(fit.segments().len(), 8, "{:?}", fit.segments());
    for (i, segment) in fit.segments().iter().enumerate() {
        assert_eq!(matches!(segment, Seg2::Line { .. }), i % 2 == 0);
        let after = fit.segments()[(i + 1) % 8];
        let a = segment.tangent_at(1.0).unwrap();
        let b = after.tangent_at(0.0).unwrap();
        assert!(a.angle_to(&b) < 1e-11);
    }
    assert_two_way(&points, &fit, tol);
}

#[test]
fn sparse_circle_samples_do_not_bypass_reverse_check() {
    let points = sample_circle(Point2::ZERO, 5.0, 6);
    let fit = fit_arcs(&points, true, 0.01).unwrap();
    assert_eq!(fit.segments().len(), 6);
    assert!(
        fit.segments()
            .iter()
            .all(|s| matches!(s, Seg2::Line { .. }))
    );
    assert_two_way(&points, &fit, 0.01);
}

#[test]
fn noisy_circle_and_line_cleanup_remain_within_the_certified_bound() {
    let circle = (0..128)
        .map(|i| {
            polar(
                TAU * f64::from(i) / 128.0,
                5.0 + 0.001 * f64::from(i % 5 - 2),
            )
        })
        .collect::<Vec<_>>();
    let fit = fit_arcs(&circle, true, 0.012).unwrap();
    assert_eq!(fit.segments().len(), 1);
    assert_two_way(&circle, &fit, 0.012);

    let line = [
        Point2::ZERO,
        Point2::X,
        Point2::new(0.75, 1.0),
        Point2::new(4.0, 0.0),
    ];
    assert!(fit_arcs(&line, false, 0.0).unwrap().segments().len() == 3);
    let collinear = [Point2::ZERO, Point2::X, Point2::X * 2.0];
    let fit = fit_arcs(&collinear, false, 0.0).unwrap();
    assert_eq!(fit.segments().len(), 1);
    assert_eq!(fit.approximation().normalization_error_mm, 0.0);
}

#[test]
fn tilted_circle_and_two_planar_runs_are_fitted_in_the_original_coordinates() {
    let normal = Unit3::new(Point3::new(1.0, -2.0, 5.0)).unwrap();
    let center = Point3::new(4.0, 9.0, -2.0);
    let (x, y) = normal.any_orthonormal_pair();
    let circle = sample_circle(Point2::ZERO, 3.0, 128);
    let mut points = circle
        .iter()
        .map(|p| center + x.get() * p.x + y.get() * p.y)
        .collect::<Vec<_>>();
    points.push(points[0]);
    let source = Polyline3::new(points).unwrap();
    let fit = fit_arcs_3d_reported(&source, 1e-10, 0.002).unwrap();
    assert_eq!(fit.curves.len(), 1);
    let [
        Curve3::Arc {
            center: fitted,
            normal: axis,
            ..
        },
    ] = &fit.curves[..]
    else {
        panic!("expected a tilted arc");
    };
    assert!(fitted.distance(center) < 1e-10);
    assert!(axis.angle_to(&normal) < 1e-12);
    assert_eq!(fit.curves[0].start(), source.points()[0]);
    assert_eq!(fit.curves[0].end(), source.points()[0]);
    assert!(fit.approximation.normalization_error_mm < 0.002);
    assert_eq!(fit_arcs_3d(&source, 1e-10, 0.002).unwrap(), fit.curves);

    let first = (0..=24).map(|i| polar(FRAC_PI_2 * f64::from(i) / 24.0, 2.0).extend(0.0));
    let second = (1..=24).map(|i| {
        let p = polar(FRAC_PI_2 * f64::from(i) / 24.0, 2.0);
        Point3::new(0.0, p.x, p.y)
    });
    let mut points = first.collect::<Vec<_>>();
    points[24] = Point3::Y * 2.0;
    points.extend(second);
    let source = Polyline3::new(points).unwrap();
    let fit = fit_arcs_3d_reported(&source, 1e-10, 0.003).unwrap();
    assert_eq!(fit.curves.len(), 2, "{:?}", fit.curves);
    assert!(fit.curves.iter().all(|s| matches!(s, Curve3::Arc { .. })));
    assert_eq!(fit.curves[0].end(), fit.curves[1].start());
    for curve in fit.curves {
        curve.validate(1e-10).unwrap();
        for i in 0..=100 {
            let p = curve.point_at(curve.length() * f64::from(i) / 100.0);
            assert!(source.closest_point(p).2 <= fit.approximation.normalization_error_mm + 1e-10);
        }
    }
}

#[test]
fn invalid_inputs_are_typed_errors_and_nonplanar_sharp_spans_fall_back() {
    assert!(fit_arcs(&[], false, 0.1).is_err());
    assert!(fit_arcs(&[Point2::ZERO, Point2::NAN], false, 0.1).is_err());
    assert!(fit_arcs(&[Point2::ZERO, Point2::X], false, -1.0).is_err());
    let points = vec![Point3::ZERO, Point3::X, Point3::X + Point3::Y, Point3::ONE];
    let source = Polyline3::new(points.clone()).unwrap();
    assert!(fit_arcs_3d(&source, f64::NAN, 0.004).is_err());
    let curves = fit_arcs_3d(&source, 1e-10, 0.004).unwrap();
    assert_eq!(
        curves,
        points
            .windows(2)
            .map(|w| Curve3::line(w[0], w[1]).unwrap())
            .collect::<Vec<_>>()
    );
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 64,
        rng_seed: RngSeed::Fixed(0xf178_2ac3),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn noisy_arc_fits_enclose_the_source_in_both_directions(
        radius in 0.25..12.0,
        span in 0.2..6.2,
        start in -3.0..3.0,
        offsets in prop::collection::vec(-0.002..0.002, 5..40),
        tolerance in 0.0001..0.03,
    ) {
        let points = offsets.iter().enumerate().map(|(i, d)| {
            Point2::new(-8.0, 9.0) + polar(start + span * i as f64 / (offsets.len() - 1) as f64, radius + d)
        }).collect::<Vec<_>>();
        let fit = fit_arcs(&points, false, tolerance).unwrap();
        assert_two_way(&points, &fit, tolerance);
        prop_assert_eq!(fit.segments()[0].from(), points[0]);
        prop_assert_eq!(fit.segments().last().unwrap().to(), *points.last().unwrap());
    }
}

#[test]
#[ignore = "release performance fixture"]
fn large_paths_keep_fitting_bounded() {
    use std::time::{Duration, Instant};

    let path = |case| {
        (0..10_000)
            .map(|i| {
                let s = f64::from(i) * 0.1;
                match case {
                    "zigzag" => Point3::new(f64::from(i), f64::from(i % 2), 0.0),
                    "wiggle" => Point3::new(s, 3.0 * (0.3 * s).sin() + 0.5 * (1.7 * s).cos(), 0.0),
                    "conical helix" => {
                        let radius = 1.0 + s * 0.003;
                        Point3::new(radius * s.cos(), radius * s.sin(), s * 0.1)
                    }
                    _ => unreachable!("fixture name"),
                }
            })
            .collect::<Vec<_>>()
    };
    for case in ["zigzag", "wiggle", "conical helix"] {
        let points3 = path(case);
        let points2 = points3.iter().map(|p| p.truncate()).collect::<Vec<_>>();
        let source3 = Polyline3::new(points3).unwrap();
        let start = Instant::now();
        assert!(
            !fit_arcs(&points2, false, 0.005)
                .unwrap()
                .segments()
                .is_empty()
        );
        let time2 = start.elapsed();
        let start = Instant::now();
        assert!(!fit_arcs_3d(&source3, 0.005, 0.005).unwrap().is_empty());
        let time3 = start.elapsed();
        eprintln!("{case} (10,000 points): 2D {time2:?}, 3D {time3:?}");
        // Five seconds allows for contended runners. The release target is two.
        assert!(time2 < Duration::from_secs(2));
        assert!(time3 < Duration::from_secs(2));
    }
}
