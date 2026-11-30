use chipwise_camcore::pattern::PassInfo;
use std::f64::consts::FRAC_PI_2;

use chipwise_camcore::axis::{
    Admissible, AdmissibleAxes, AxisCtx, AxisFreedom, AxisPolicy, AxisStack, FromCurve, FromPoint,
    Interpolated, LeadLean, MachineAdmissible, NormalToAxis, PassPoint, Ruled, RulingSource,
    TowardCurve, TowardPoint,
};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Point3, Polyline3, Unit3, Vec3, tolerance::ToleranceBudget};
use chipwise_kinematics::{MachineModel, Setup, profiles};

const TOL: f64 = 1.0e-12;

fn unit(v: Vec3) -> Unit3 {
    Unit3::new(v).unwrap()
}

fn pass_point() -> PassPoint {
    PassPoint {
        guide: Point3::ZERO,
        guide_parameter: 0.0,
        pass: PassInfo::cut(0, 0.0),
        previous_axis: None,
        tip: None,
        chart_point: None,
        chart_normal: Unit3::Z,
        feed_direction: Unit3::X,
        contact_normal: None,
    }
}

fn evaluate(policy: &dyn AxisPolicy, point: &PassPoint) -> Unit3 {
    policy.try_axis(point, &context()).unwrap().desired
}

fn context() -> AxisCtx<'static> {
    use std::sync::LazyLock;
    static CUTTER: LazyLock<Cutter> =
        LazyLock::new(|| Cutter::new(CutterShape::Ball { diameter: 2.0 }, 8.0).unwrap());
    static BUDGET: LazyLock<ToleranceBudget> = LazyLock::new(ToleranceBudget::finishing);
    AxisCtx {
        cutter: &CUTTER,
        tolerance: &BUDGET,
        env: None,
    }
}

fn assert_axis(actual: Unit3, expected: Unit3) {
    assert!(
        actual.angle_to(&expected) <= TOL,
        "expected {expected:?}, got {actual:?}"
    );
}

#[test]
fn lead_and_lean_have_the_same_signs_and_angles_on_flat_and_tilted_planes() {
    let lead = 0.25_f64;
    let lean = -0.38_f64;
    let policy = LeadLean { lead, lean };
    assert!(policy.needs_contact_normal());
    for (n, forward) in [
        (Unit3::Z, Unit3::X),
        (
            unit(Vec3::new(1.0, -2.0, 4.0)),
            unit(Vec3::new(2.0, 1.0, 0.0)),
        ),
    ] {
        let side = unit(n.get().cross(forward.get()));
        let at = PassPoint {
            contact_normal: Some(n),
            chart_normal: -n,
            feed_direction: unit(forward.get() + n.get() * 0.3),
            ..pass_point()
        };
        let axis = evaluate(&policy, &at).get();
        let normal_component = axis.dot(n.get());
        let forward_component = axis.dot(forward.get());
        let sideways_component = axis.dot(side.get());

        assert!((forward_component.asin() - lead).abs() < TOL);
        assert!(((-sideways_component).atan2(normal_component) - lean).abs() < TOL);
        assert!((evaluate(&LeadLean { lead, lean: 0.0 }, &at).angle_to(&n) - lead).abs() < TOL);

        let degenerate = PassPoint {
            feed_direction: n,
            ..at
        };
        assert_axis(evaluate(&policy, &degenerate), n);
    }
    assert!(
        LeadLean {
            lead: f64::INFINITY,
            lean
        }
        .try_axis(&pass_point(), &context())
        .is_err()
    );
}

#[test]
fn point_policies_use_the_located_tip_and_chart_fallback_at_coincidence() {
    let tip = Point3::new(1.0, 3.0, 6.0);
    let target = Point3::new(1.0, 5.0, 6.0);
    let at = PassPoint {
        tip: Some(tip),
        ..pass_point()
    };

    assert_axis(evaluate(&TowardPoint(target), &at), Unit3::Y);
    assert_axis(evaluate(&FromPoint(target), &at), Unit3::NEG_Y);
    assert_axis(evaluate(&TowardPoint(tip), &at), at.chart_normal);
    assert_axis(evaluate(&FromPoint(tip), &at), at.chart_normal);
    assert_axis(evaluate(&TowardPoint(target), &pass_point()), unit(target));
    assert!(
        TowardPoint(Point3::splat(f64::NAN))
            .try_axis(&at, &context())
            .is_err()
    );
}

#[test]
fn curve_policies_use_segment_interiors_and_break_ties_by_path_order() {
    let curve = Polyline3::new(vec![
        Point3::new(-2.0, -1.0, 0.0),
        Point3::new(-2.0, 4.0, 0.0),
        Point3::new(2.0, 4.0, 0.0),
        Point3::new(2.0, -1.0, 0.0),
    ])
    .unwrap();
    let toward = TowardCurve(curve.clone());
    let away = FromCurve(curve);
    let at = PassPoint {
        guide: Point3::X,
        tip: Some(Point3::ZERO),
        ..pass_point()
    };
    assert_axis(evaluate(&toward, &at), Unit3::NEG_X);
    assert_axis(evaluate(&away, &at), Unit3::X);

    let at = PassPoint {
        tip: Some(Point3::new(0.5, -2.0, 1.0)),
        ..at
    };
    let endpoint = Point3::new(2.0, -1.0, 0.0);
    let expected = unit(endpoint - at.tip.unwrap());
    assert_axis(evaluate(&toward, &at), expected);
    assert_axis(evaluate(&away, &at), -expected);
}

#[test]
fn projected_normals_preserve_the_cylinder_radial_component_on_an_off_axis_lobe() {
    let rotary = unit(Vec3::new(2.0, 4.0, 1.0));
    let policy = NormalToAxis { axis: rotary };
    let (x, y) = rotary.any_orthonormal_pair();
    let radial = unit(2.0 * x.get() - y.get());
    let lobe = unit(radial.get() + 0.35 * rotary.get());
    let at = PassPoint {
        chart_normal: x,
        ..pass_point()
    };
    for normal in [radial, lobe] {
        let at = PassPoint {
            contact_normal: Some(normal),
            ..at
        };
        let axis = evaluate(&policy, &at);
        assert_axis(axis, radial);
        assert!(axis.get().dot(rotary.get()).abs() < TOL);
    }
    for normal in [None, Some(rotary), Some(-rotary)] {
        assert_axis(
            evaluate(
                &policy,
                &PassPoint {
                    contact_normal: normal,
                    ..at
                },
            ),
            x,
        );
    }
    assert_axis(
        evaluate(
            &policy,
            &PassPoint {
                chart_normal: rotary,
                ..at
            },
        ),
        x,
    );
}

#[test]
fn keyed_slerp_is_constant_rate_and_hits_all_keys_exactly() {
    let keys = vec![(0.3, Unit3::Z), (2.7, Unit3::X), (7.1, Unit3::Y)];
    let policy = Interpolated::new(keys.clone()).unwrap();
    assert_eq!(policy.keys(), keys);
    assert_eq!(AxisStack::new(&policy).guide_keys(), keys);
    let sample = |guide_parameter| {
        evaluate(
            &policy,
            &PassPoint {
                guide_parameter,
                ..pass_point()
            },
        )
    };
    for &(s, axis) in &keys {
        assert_eq!(sample(s), axis);
    }
    assert_eq!(sample(0.0), Unit3::Z);
    assert_eq!(sample(10.0), Unit3::Y);

    for pair in keys.windows(2) {
        let (s0, a) = pair[0];
        let (s1, b) = pair[1];
        let mut previous = a;
        for i in 1..=16 {
            let t = f64::from(i) / 16.0;
            let theta = t * FRAC_PI_2;
            let actual = sample(s0 + t * (s1 - s0));
            assert_axis(actual, unit(a.get() * theta.cos() + b.get() * theta.sin()));
            assert!((previous.angle_to(&actual) - FRAC_PI_2 / 16.0).abs() < TOL);
            previous = actual;
        }
    }

    let antipodal = Interpolated::new(vec![(0.0, Unit3::Z), (2.0, Unit3::NEG_Z)]).unwrap_err();
    assert!(antipodal.to_string().contains("Antipodal"));
    assert!(Interpolated::new(vec![(0.0, Unit3::Z), (0.0, Unit3::X)]).is_err());
    assert!(Interpolated::new(Vec::new()).is_err());
}

#[test]
fn ruled_requests_are_exact_and_preserve_given_orientations() {
    struct Swarf;
    impl RulingSource for Swarf {
        fn ruling(&self, s: f64) -> Unit3 {
            unit(Vec3::new(s, 1.0, 0.5))
        }
    }
    let policy = Ruled { source: &Swarf };
    let stack = AxisStack::new(&policy)
        .max_tilt_from(Unit3::Z, 0.3)
        .unwrap();
    for guide_parameter in [0.0, 0.4, 3.0] {
        let point = PassPoint {
            guide_parameter,
            ..pass_point()
        };
        let request = stack.try_axis(&point, &context()).unwrap();
        assert_eq!(request.freedom, AxisFreedom::Exact);
        assert_eq!(request.desired, Swarf.ruling(guide_parameter));
    }
    let limit = stack.tilt_limit().unwrap();
    assert!((limit.project(Unit3::X).axis.angle_to(&Unit3::Z) - 0.3).abs() < TOL);
    assert!(
        AxisStack::new(&policy)
            .max_tilt_from(Unit3::Z, f64::NAN)
            .is_err()
    );
}

#[test]
fn exact_machine_adapter_excludes_unreachable_axes_in_the_containing_band() {
    let source = profiles::named("xyzac-tight").unwrap();
    let mut machine = source.machine().clone();
    machine.rotaries[0].axis = [0.25, 0.1, 1.0];
    machine.rotaries[0].min = -30.0;
    machine.rotaries[0].max = 50.0;
    machine.rotaries[1].axis = [1.0, 0.25, 0.45];
    machine.rotaries[1].min = -40.0;
    machine.rotaries[1].max = 70.0;
    let model = MachineModel::from_machine(&machine).unwrap();
    let setup = Setup::default();
    let adapter = MachineAdmissible {
        model: &model,
        setup: &setup,
    };
    let containing = Admissible::for_machine(&model, &setup);
    let request = (0..16)
        .map(|i| {
            let theta = FRAC_PI_2 * f64::from(i) / 4.0;
            unit(Vec3::new(theta.cos(), theta.sin(), 1.0))
        })
        .filter(|axis| containing.contains(*axis, TOL))
        .find(|axis| adapter.project(*axis).error_rad > 0.1)
        .expect("limited skew chain has a direction in the band outside travel");
    let p = adapter.project(request);
    assert_eq!(p, Admissible::project_for_machine(&model, &setup, request));
    assert!(adapter.contains(p.axis, 1.0e-9));
    assert!(std::ptr::eq(adapter.machine().unwrap().model, &model));
}
