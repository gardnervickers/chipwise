use chipwise_camcore::pattern::PassInfo;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use chipwise_camcore::axis::{
    Admissible, AdmissibleAxes, AxisCtx, AxisFreedom, AxisPolicy, AxisPriority, ChartNormal, Fixed,
    PassPoint,
};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Point2, Point3, Unit3, Vec3, tolerance::ToleranceBudget};
use proptest::prelude::*;

fn spherical(tilt: f64, azimuth: f64) -> Unit3 {
    let (t_sin, t_cos) = tilt.sin_cos();
    let (a_sin, a_cos) = azimuth.sin_cos();
    Unit3::new(Vec3::new(t_sin * a_cos, t_sin * a_sin, t_cos)).unwrap()
}

fn cone(min_tilt: f64, max_tilt: f64, window: Option<(f64, f64)>) -> Admissible {
    Admissible::Cone {
        axis: Unit3::Z,
        min_tilt,
        max_tilt,
        azimuth: window.map(|(min, max)| (Unit3::X, min, max)),
    }
}

fn grid(min_tilt: f64, max_tilt: f64, min: f64, max: f64) -> impl Iterator<Item = Unit3> {
    (0..=40).flat_map(move |i| {
        let tilt = min_tilt + (max_tilt - min_tilt) * f64::from(i) / 40.0;
        (0..=128).map(move |j| spherical(tilt, min + (max - min) * f64::from(j) / 128.0))
    })
}

fn check_projection(
    set: &dyn AdmissibleAxes,
    desired: Unit3,
    probes: impl Iterator<Item = Unit3>,
) -> Result<(), TestCaseError> {
    let projected = set.project(desired);
    let a = desired.get();
    let b = projected.axis.get();
    let angle = a.cross(b).length().atan2(a.dot(b));
    prop_assert!((projected.error_rad - angle).abs() < 1e-12);
    prop_assert!(set.contains(projected.axis, 1e-10));
    let again = set.project(projected.axis);
    prop_assert!(again.error_rad < 1e-10);
    prop_assert!(again.axis.angle_to(&projected.axis) < 1e-10);
    for admissible in probes {
        prop_assert!(
            projected.error_rad <= desired.angle_to(&admissible) + 1e-12,
            "projection {projected:?} for {desired:?} exceeded distance to {admissible:?}",
        );
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(100))]

    #[test]
    fn projection_matches_dense_spherical_oracles(
        requested_tilt in 0.0..PI,
        requested_azimuth in -TAU..TAU,
        tilt_a in 0.0..PI,
        tilt_b in 0.0..PI,
        azimuth_min in -TAU..TAU,
        azimuth_width in 0.0..TAU,
    ) {
        let desired = spherical(requested_tilt, requested_azimuth);
        let min_tilt = tilt_a.min(tilt_b);
        let max_tilt = tilt_a.max(tilt_b);
        let azimuth_max = azimuth_min + azimuth_width;
        let limited = cone(min_tilt, max_tilt, Some((azimuth_min, azimuth_max)));
        let unlimited = cone(min_tilt, max_tilt, None);
        let circle = Admissible::GreatCircle { normal: Unit3::Z };
        check_projection(&limited, desired, grid(min_tilt, max_tilt, azimuth_min, azimuth_max))?;
        check_projection(&unlimited, desired, grid(min_tilt, max_tilt, 0.0, TAU))?;
        check_projection(&circle, desired, (0..=512).map(|j|
            spherical(FRAC_PI_2, f64::from(j) * TAU / 512.0)))?;
    }
}

#[test]
fn exact_ties_have_stable_directions() {
    let circle = Admissible::GreatCircle { normal: Unit3::X };
    let expected = Unit3::X.any_orthonormal_pair().0;
    for desired in [Unit3::X, Unit3::NEG_X] {
        let actual = circle.project(desired);
        assert_eq!(actual.axis, expected);
        assert_eq!(actual.error_rad, FRAC_PI_2);
    }

    let min = 0.3;
    let max = 1.2;
    let azimuth = 5.9;
    let set = cone(min, max, Some((azimuth, 6.5)));
    for (desired, expected_tilt) in [(Unit3::Z, min), (Unit3::NEG_Z, max)] {
        let projected = set.project(desired);
        assert!(projected.axis.angle_to(&spherical(expected_tilt, azimuth)) < 1e-12);
    }

    let unrestricted = cone(min, max, None);
    let expected = Unit3::Z.get() * min.cos() + Unit3::Z.any_orthonormal_pair().0.get() * min.sin();
    assert!(unrestricted.project(Unit3::Z).axis.get().distance(expected) < 1e-12);

    let union = Admissible::Union(vec![
        Admissible::Single(Unit3::Y),
        Admissible::Single(Unit3::X),
    ]);
    assert_eq!(union.project(Unit3::Z).axis, Unit3::Y);
}

#[test]
fn distinct_near_pole_requests_keep_their_nearest_azimuth() {
    let desired = Unit3::new(Vec3::new(5e-14, 0.0, 1.0)).unwrap();
    let circle = Admissible::GreatCircle { normal: Unit3::Z };
    assert!(circle.project(desired).axis.angle_to(&Unit3::X) < 1e-12);
    let band = cone(0.4, 1.0, None);
    assert!(band.project(desired).axis.angle_to(&spherical(0.4, 0.0)) < 1e-12);
}

#[test]
fn narrow_and_wrapped_azimuth_windows_include_their_boundaries() {
    let wrapped = cone(0.25, 1.25, Some((TAU - 0.3, TAU + 0.4)));
    for point in [
        spherical(0.5, -0.3),
        spherical(0.7, 0.4),
        spherical(1.25, 0.2),
    ] {
        assert!(wrapped.contains(point, 1e-12), "{point:?}");
    }
    assert!(!wrapped.contains(spherical(0.5, 0.5), 0.001));
    assert!(!wrapped.contains(spherical(0.5, -0.4), 0.001));

    let along_meridian = cone(0.25, 1.25, Some((0.7, 0.7)));
    check_projection(
        &along_meridian,
        spherical(1.05, -0.8),
        grid(0.25, 1.25, 0.7, 0.7),
    )
    .unwrap();
    let desired = spherical(0.5, 0.5);
    let unrestricted = cone(0.0, PI, Some((0.0, TAU)));
    assert!(unrestricted.contains(desired, 1e-12));

    let point_set = cone(0.75, 0.75, Some((0.5, 0.5)));
    assert!(
        point_set
            .project(Unit3::Y)
            .axis
            .angle_to(&spherical(0.75, 0.5))
            < 1e-12
    );

    let north = cone(0.0, 0.5, Some((0.1, 0.2)));
    assert!(north.contains(Unit3::Z, 0.0));
    assert_eq!(north.project(Unit3::Z).axis, Unit3::Z);
}

#[test]
fn all_single_and_union_and_invalid_set_semantics() {
    let desired = spherical(0.6, 3.6);
    assert_eq!(Admissible::All.project(desired).axis, desired);
    let single = Admissible::Single(Unit3::X);
    let circle = Admissible::GreatCircle { normal: Unit3::Z };
    let union = Admissible::Union(vec![single.clone(), circle.clone()]);
    assert_eq!(union.project(desired), circle.project(desired));
    assert_eq!(single.project(desired).axis, Unit3::X);
    assert_eq!(
        single.project(desired).error_rad,
        desired.angle_to(&Unit3::X)
    );
    assert!(!single.contains(Unit3::X, f64::NAN));
    assert!(!single.contains(Unit3::X, -1.0));
    for empty in [
        Admissible::Union(Vec::new()),
        cone(0.5, 0.1, None),
        cone(0.1, 0.5, Some((0.1, 7.0))),
        cone(f64::NAN, 0.5, None),
    ] {
        assert_eq!(empty.project(desired).error_rad, f64::INFINITY);
        assert!(!empty.contains(desired, 0.0));
    }
}

#[test]
fn both_axis_policies_are_shared_trait_objects() {
    let cutter = Cutter::new(CutterShape::Ball { diameter: 2.0 }, 4.0).unwrap();
    let ctx = AxisCtx {
        cutter: &cutter,
        tolerance: &ToleranceBudget::finishing(),
        env: None,
    };
    let at = PassPoint {
        guide: Point3::ZERO,
        guide_parameter: 0.0,
        pass: PassInfo::cut(0, 0.0),
        previous_axis: None,
        tip: None,
        chart_point: Some(Point2::ZERO),
        chart_normal: Unit3::X,
        feed_direction: Unit3::Y,
        contact_normal: Some(Unit3::Z),
    };
    let fixed = Fixed(Unit3::NEG_Y);
    let policies: [&dyn AxisPolicy; 2] = [&fixed, &ChartNormal];
    let fixed = policies[0].axis(&at, &ctx);
    assert_eq!(fixed.desired, Unit3::NEG_Y);
    assert_eq!(fixed.freedom, AxisFreedom::Exact);
    assert_eq!(fixed.priority, AxisPriority::Primary);
    let normal = policies[1].axis(&at, &ctx);
    assert_eq!(normal.desired, at.chart_normal);
    assert_eq!(normal.freedom, AxisFreedom::Flexible);
    assert_eq!(normal.priority, AxisPriority::Primary);
}
