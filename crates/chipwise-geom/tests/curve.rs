use chipwise_geom::glam::{DQuat, EulerRot};
use chipwise_geom::{Curve3, GeomError, Part, Point3, PointIn, Rigid, Unit3, Vec3};
use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

fn quarter_arc() -> Curve3 {
    Curve3::arc_from_center(Point3::X, Point3::Y, Point3::ZERO, Unit3::Z, 0.0).unwrap()
}

#[test]
fn length_sweep_endpoints_and_tangents_match_closed_forms() {
    let r = 4.0;
    let start = Point3::X * r;
    let end = Point3::Y * r;
    let rise = -3.0;
    let turns = 2;
    let cases = [
        (
            Curve3::line(Point3::ZERO, Vec3::Z * 5.0).unwrap(),
            5.0,
            None,
        ),
        (
            Curve3::arc_from_center(start, end, Point3::ZERO, Unit3::Z, 0.0).unwrap(),
            r * FRAC_PI_2,
            Some(FRAC_PI_2),
        ),
        (
            Curve3::helix(
                start,
                end + Vec3::Z * rise,
                Point3::ZERO,
                Unit3::Z,
                turns,
                0.0,
            )
            .unwrap(),
            (r * (FRAC_PI_2 + TAU * f64::from(turns))).hypot(rise),
            Some(FRAC_PI_2 + TAU * f64::from(turns)),
        ),
    ];
    for (curve, length, sweep) in cases {
        assert!((curve.length() - length).abs() < 1e-12);
        assert_eq!(curve.sweep(), sweep);
        assert_eq!(curve.radius(), sweep.map(|_| r));
        assert_eq!(curve.point_at(0.0), curve.start());
        assert_eq!(curve.point_at(length), curve.end());
        assert_eq!(curve.point_at(f64::NAN), curve.start());
        assert_eq!(curve.point_at(-1.0), curve.start());
        assert_eq!(curve.point_at(length + 1.0), curve.end());
        let reverse = curve.reversed();
        assert!((reverse.length() - length).abs() < 1e-12);
        for fraction in [0.2, 0.4, 0.6, 0.8] {
            let s = fraction * length;
            let ds = 1e-5;
            let measured = Unit3::new(curve.point_at(s + ds) - curve.point_at(s - ds)).unwrap();
            let tangent = curve.tangent_at(s);
            assert!((tangent.get().length() - 1.0).abs() < 1e-12);
            assert!(tangent.angle_to(&measured) < 1e-8);
            assert!(reverse.point_at(length - s).distance(curve.point_at(s)) < 1e-11);
            assert!((-reverse.tangent_at(length - s)).angle_to(&tangent) < 1e-10);
        }
    }
}

#[test]
fn tilted_arc_through_recovers_center_and_traverses_the_middle() {
    let normal = Unit3::new(Vec3::new(1.0, -2.0, 3.0)).unwrap();
    let (x, y) = normal.any_orthonormal_pair();
    let center = Point3::new(7.0, -13.0, 41.0);
    let r = 2.5;
    let from = center + r * x.get();
    let mid = center + r * y.get();
    let end = center - r * x.get();
    let arc = Curve3::arc_through(from, mid, end, 1e-10).unwrap();
    let Curve3::Arc {
        center: fitted,
        normal: fitted_normal,
        ..
    } = arc
    else {
        panic!("expected an arc");
    };
    assert!(fitted.distance(center) < 1e-12);
    assert!(fitted_normal.angle_to(&normal) < 1e-12);
    assert!((arc.radius().unwrap() - r).abs() < 1e-12);
    assert!((arc.sweep().unwrap() - PI).abs() < 1e-12);
    assert!(arc.point_at(arc.length() * 0.5).distance(mid) < 1e-12);
    let bounds = arc.bounds().expanded(1e-12);
    for i in 0..=2000 {
        assert!(bounds.contains_point(arc.point_at(arc.length() * (f64::from(i) / 2000.0))));
    }
    let arc = quarter_arc();
    assert_eq!(arc.bounds().min, Point3::ZERO);
    assert_eq!(arc.bounds().max, Point3::new(1.0, 1.0, 0.0));
    for i in 0..=2000 {
        assert!(
            arc.bounds()
                .contains_point(arc.point_at(arc.length() * (f64::from(i) / 2000.0)))
        );
    }
}

#[test]
fn full_circles_and_axial_helices_keep_their_turns() {
    let arc = Curve3::arc_from_center(
        Point3::X,
        Point3::new(1.0, 0.0001, 0.0),
        Point3::ZERO,
        Unit3::Z,
        0.001,
    )
    .unwrap();
    assert_eq!(arc.start(), arc.end());
    assert_eq!(arc.sweep(), Some(TAU));
    assert!(arc.point_at(PI).distance(-Point3::X) < 1e-12);
    assert_eq!(arc.bounds().min, Point3::new(-1.0, -1.0, 0.0));
    assert_eq!(arc.bounds().max, Point3::new(1.0, 1.0, 0.0));

    let helix = Curve3::helix(
        Point3::X,
        Point3::X + 5.0 * Point3::Z,
        Point3::ZERO,
        Unit3::Z,
        2,
        0.0,
    )
    .unwrap();
    let rotation = DQuat::from_rotation_y(0.6) * DQuat::from_rotation_x(0.3);
    let rigid =
        Rigid::<Part, Part>::from_rotation_translation(rotation, Vec3::splat(20.0)).unwrap();
    let tilted = helix.transformed(&rigid);
    let reverse = tilted.reversed();
    assert_eq!(tilted.sweep(), Some(3.0 * TAU));
    assert_eq!(reverse.sweep(), Some(3.0 * TAU));
    assert!(reverse.validate(1e-12).is_ok());
    let bounds = tilted.bounds().expanded(1e-12);
    for i in 0..=200 {
        let fraction = f64::from(i) / 200.0;
        let point = tilted.point_at(tilted.length() * fraction);
        let original = helix.point_at(helix.length() * fraction);
        let expected = rigid.apply_point(PointIn::new(original)).into_inner();
        assert!(point.distance(expected) < 1e-11);
        assert!(point.distance(reverse.point_at(reverse.length() * (1.0 - fraction))) < 1e-11);
        assert!(bounds.contains_point(point));
    }
    let points = tilted.flatten(0.003);
    assert_sagitta(&tilted, &points, 0.003);
}

#[test]
fn axial_full_turn_survives_a_large_translation_and_its_removal() {
    let start = Point3::X * 10.0;
    let helix =
        Curve3::helix(start, start - Vec3::Z * 5.0, Point3::ZERO, Unit3::Z, 0, 0.0).unwrap();
    let offset = Vec3::new(1000.0, -700.0, 300.0);
    let return_to_origin =
        Rigid::<Part, Part>::from_rotation_translation(DQuat::IDENTITY, -offset).unwrap();
    for i in 0..2000 {
        let a = f64::from(i);
        let rotation = DQuat::from_euler(EulerRot::XYZ, a * 0.013, a * 0.021, a * 0.031);
        let relocate = Rigid::<Part, Part>::from_rotation_translation(rotation, offset).unwrap();
        let shifted = helix.transformed(&relocate);
        let returned = shifted.transformed(&return_to_origin);
        for curve in [shifted, shifted.reversed(), returned, returned.reversed()] {
            assert_eq!(curve.sweep(), Some(TAU), "case {i}");
            assert!((curve.length() - (10.0 * TAU).hypot(5.0)).abs() < 1e-9);
            assert!(curve.validate(1e-6).is_ok());
        }
    }
}

#[test]
fn a_distant_center_does_not_turn_a_near_axial_helix_into_a_full_turn() {
    let helix = Curve3::Helix {
        from: Point3::ZERO,
        to: Point3::new(-1e-4, 0.0, -5.0),
        center: Point3::new(0.0, -1e12, 0.0),
        normal: Unit3::Z,
        turns: 0,
    };
    assert!(helix.validate(1e-8).is_ok());
    assert!(helix.sweep().unwrap() < 1e-12);
    assert!((helix.length() - 5.0).abs() < 1e-7);
}

#[test]
fn circular_endpoint_correction_is_continuous_and_keeps_small_chord_tolerances() {
    let validation_tol = 0.003;
    let start = 10.0 * Point3::X;
    let cases = [
        (
            Curve3::arc_from_center(
                start,
                Point3::new(0.0, 10.002, 0.0),
                Point3::ZERO,
                Unit3::Z,
                validation_tol,
            )
            .unwrap(),
            10.0 * FRAC_PI_2,
            0.002,
        ),
        (
            Curve3::arc_from_center(
                start,
                Point3::new(0.0, 10.002, -0.001),
                Point3::ZERO,
                Unit3::Z,
                validation_tol,
            )
            .unwrap(),
            10.0 * FRAC_PI_2,
            0.002_f64.hypot(0.001),
        ),
        (
            Curve3::helix(
                start,
                Point3::new(0.0, 10.002, -5.0),
                Point3::ZERO,
                Unit3::Z,
                1,
                validation_tol,
            )
            .unwrap(),
            (10.0 * (TAU + FRAC_PI_2)).hypot(5.0),
            0.002,
        ),
    ];
    for (curve, length, endpoint_error) in cases {
        assert!((curve.length() - length).abs() < 1e-12);
        assert_eq!(curve.point_at(0.0), start);
        assert_eq!(curve.point_at(length), curve.end());
        assert!(curve.point_at(length.next_down()).distance(curve.end()) <= 1e-10);

        for tol in [0.002, 0.001, 1e-6] {
            let points = curve.flatten(tol);
            assert!(points.len() >= 2);
            assert_sagitta(&curve, &points, tol);
            assert!(
                points
                    .iter()
                    .all(|&point| curve.bounds().contains_point(point))
            );
        }

        let reversed = curve.reversed();
        assert!(reversed.validate(validation_tol).is_ok());
        assert!((reversed.length() - length).abs() <= 1e-12);
        let bounds = curve.bounds();
        let mut previous = start;
        let mut sampled_length = 0.0;
        for i in 1..=10_000 {
            let fraction = f64::from(i) / 10_000.0;
            let point = curve.point_at(fraction * length);
            assert!(bounds.contains_point(point));
            assert!(point.distance(reversed.point_at((1.0 - fraction) * length)) < 1e-10);
            sampled_length += previous.distance(point);
            previous = point;
        }
        assert!((sampled_length - length).abs() <= endpoint_error);

        // A one-sided difference at the endpoint includes the affine term.
        let ds = 1e-5;
        let measured = Unit3::new(curve.end() - curve.point_at(length - ds)).unwrap();
        assert!(measured.angle_to(&curve.tangent_at(length)) < 1e-6);
    }
}

#[test]
fn reversing_a_major_arc_keeps_the_same_corrected_path() {
    let sweep = TAU - 0.01;
    let from = Point3::X * 10.002;
    let to = Point3::new(sweep.cos(), sweep.sin(), 0.0) * 10.0;
    let arc = Curve3::arc_from_center(from, to, Point3::ZERO, Unit3::Z, 0.003).unwrap();
    let reversed = arc.reversed();
    for i in 0..=100 {
        let fraction = f64::from(i) / 100.0;
        let point = arc.point_at(fraction * arc.length());
        let opposite = reversed.point_at((1.0 - fraction) * reversed.length());
        assert!(point.distance(opposite) < 1e-12);
    }
}

#[test]
fn validation_rejects_bad_geometry_and_tolerances() {
    assert!(matches!(
        Curve3::line(Point3::ZERO, Point3::ZERO),
        Err(GeomError::Degenerate { .. })
    ));
    assert!(matches!(
        Curve3::arc_from_center(
            Point3::X,
            Point3::Y + Point3::Z * 0.02,
            Point3::ZERO,
            Unit3::Z,
            0.001
        ),
        Err(GeomError::OffPlane {
            distance_mm: 0.02,
            ..
        })
    ));
    assert!(matches!(
        Curve3::arc_from_center(Point3::X, Point3::Y * 2.0, Point3::ZERO, Unit3::Z, 0.001),
        Err(GeomError::RadiusMismatch { .. })
    ));
    assert!(matches!(
        Curve3::arc_through(Point3::ZERO, Point3::X, 2.0 * Point3::X, 1e-9),
        Err(GeomError::Parallel { .. })
    ));
    assert!(matches!(
        Curve3::helix(
            Point3::X + Point3::Z,
            Point3::Y,
            Point3::ZERO,
            Unit3::Z,
            0,
            0.01
        ),
        Err(GeomError::OffPlane { .. })
    ));
    assert!(quarter_arc().validate(-0.001).is_err());
    assert!(quarter_arc().flatten(f64::NAN).is_empty());
    assert_eq!(quarter_arc().segments_for_chord_error(0.0), 0);
}

#[test]
fn curve_json_and_repeatability() {
    let arc = quarter_arc();
    let golden = r#"{"arc":{"from":[1.0,0.0,0.0],"to":[0.0,1.0,0.0],"center":[0.0,0.0,0.0],"normal":[0.0,0.0,1.0]}}"#;
    assert_eq!(serde_json::to_string(&arc).unwrap(), golden);
    for curve in [
        arc,
        Curve3::line(Point3::ZERO, Point3::X).unwrap(),
        Curve3::helix(
            Point3::X,
            Point3::Y + Point3::Z,
            Point3::ZERO,
            Unit3::Z,
            3,
            0.0,
        )
        .unwrap(),
    ] {
        let json = serde_json::to_string(&curve).unwrap();
        assert_eq!(serde_json::from_str::<Curve3>(&json).unwrap(), curve);
    }
    let compute = || serde_json::to_vec(&quarter_arc().flatten(0.004)).unwrap();
    assert_eq!(compute(), compute());
}

fn assert_sagitta(curve: &Curve3, points: &[Point3], tol: f64) {
    assert_eq!(points.len(), curve.segments_for_chord_error(tol) + 1);
    assert_eq!(points.first(), Some(&curve.start()));
    assert_eq!(points.last(), Some(&curve.end()));
    let segments = points.len() - 1;
    for (i, pair) in points.windows(2).enumerate() {
        let s = curve.length() * ((i as f64 + 0.5) / segments as f64);
        let midpoint = (pair[0] + pair[1]) * 0.5;
        assert!(curve.point_at(s).distance(midpoint) <= tol + 1e-12);
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 128,
        rng_seed: RngSeed::Fixed(0x0a4c),
        .. ProptestConfig::default()
    })]

    #[test]
    fn axial_full_turn_survives_chained_transforms_and_reversals(
        transformations in prop::collection::vec(
            (
                prop::array::uniform3(-PI..PI),
                prop::array::uniform3(-2000.0..2000.0),
            ),
            4..10
        )
    ) {
        let start = 10.0 * Point3::X;
        let mut curve =
            Curve3::helix(start, start - 5.0 * Vec3::Z, Point3::ZERO, Unit3::Z, 0, 0.0).unwrap();
        for ([x, y, z], translation) in transformations {
            let rotation = DQuat::from_euler(EulerRot::XYZ, x, y, z);
            let translate = Rigid::<Part, Part>::from_rotation_translation(
                rotation, Vec3::from_array(translation),
            ).unwrap();
            let recenter = Rigid::<Part, Part>::from_rotation_translation(
                DQuat::IDENTITY, -Vec3::from_array(translation),
            ).unwrap();
            for rigid in [translate, recenter] {
                curve = curve.transformed(&rigid);
                prop_assert_eq!(curve.sweep(), Some(TAU));
                curve = curve.reversed();
                prop_assert_eq!(curve.sweep(), Some(TAU));
                prop_assert!(curve.validate(1e-6).is_ok());
            }
        }
    }

    #[test]
    fn flatten_respects_sagitta_on_random_arcs(
        radius in 0.125..1000.0f64,
        sweep in 0.001..TAU,
        relative_tol in 1e-7..0.1f64,
    ) {
        let end = radius * Point3::new(sweep.cos(), sweep.sin(), 0.0);
        let arc = Curve3::arc_from_center(radius * Point3::X, end, Point3::ZERO, Unit3::Z, 1e-10)
            .unwrap();
        let tol = radius * relative_tol;
        let points = arc.flatten(tol);
        let step = sweep / (points.len() - 1) as f64;
        let sagitta = 2.0 * radius * (step * 0.25).sin().powi(2);
        prop_assert!(sagitta <= tol * (1.0 + 4.0 * f64::EPSILON));
        assert_sagitta(&arc, &points, tol);
    }
}
