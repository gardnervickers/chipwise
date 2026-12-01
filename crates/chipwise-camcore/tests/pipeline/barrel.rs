use super::*;
use chipwise_camcore::axis::{AxisStack, CurvatureMatched, LeadLean};
use chipwise_cutter::BarrelForm;
use chipwise_geom::{SurfaceCurvature, UnitIn};

const FALLBACK: LeadLean = LeadLean {
    lead: 0.21,
    lean: -0.08,
};

fn shape() -> CutterShape {
    CutterShape::Barrel {
        form: BarrelForm::Taper {
            tip_diameter: 4.0,
            profile_radius: 40.0,
            corner_radius: 0.25,
            half_angle: 20.0_f64.to_radians(),
        },
    }
}

#[test]
fn offset_and_controlled_witness_pass_through_the_guide_pipeline() {
    let rotation = DQuat::from_rotation_x(0.31) * DQuat::from_rotation_y(-0.29);
    let mount = Rigid::<Part, Part>::from_rotation_translation(rotation, Vec3::new(2.0, -3.0, 0.8))
        .unwrap();
    let part = flat_part().transformed(&mount).unwrap();
    let bvh = Bvh::new(&part);
    let scene = scene(&part);
    let tool = assembly(shape());
    let env = env(&bvh, &scene, &tool, &Admissible::All);
    let chart = PlaneChart::new(
        Rigid::<Chart, Part>::from_rotation_translation(
            rotation,
            mount
                .apply_point(chipwise_geom::PointIn::new(Point3::ZERO))
                .into_inner(),
        )
        .unwrap(),
    );
    let points = [-2.0, 2.0].map(|x| {
        mount
            .apply_point(chipwise_geom::PointIn::new(Point3::new(x, 0.3, 0.0)))
            .into_inner()
    });
    let normal = mount.apply_unit(UnitIn::new(Unit3::Z)).into_inner();
    let feed = mount.apply_unit(UnitIn::new(Unit3::X)).into_inner();
    let pattern = guide(&points);
    let policy = CurvatureMatched::new(0.49, FALLBACK).unwrap();
    let stack = AxisStack::new(&policy);
    let (result, stats) = chipwise_camcore::pipeline::resolve_with_stats(
        &op(&chart, &pattern, &stack),
        &env,
        &chipwise_camcore::pipeline::PlanOptions::default(),
    )
    .unwrap();
    assert!(stats.work.policy_contact_seeds > 0);
    assert!(stats.work.locate_calls > 0);
    let surface = SurfaceCurvature::new(normal, feed, [0.0; 2]).unwrap();
    let expected = policy.sample(tool.cutter(), surface, feed, None).unwrap();
    assert_eq!(result.passes.len(), 1);
    let pass = &result.passes[0];
    assert!(pass.samples.len() >= 2);
    let guide_parameters = pass.guide_parameters.as_ref().unwrap();
    for (sample, &s) in pass.samples.iter().zip(guide_parameters) {
        let contact = sample.contact.unwrap();
        let guide = points[0].lerp(points[1], s / points[0].distance(points[1]));
        assert!(contact.point.distance(guide) < 1.0e-7, "{sample:?}");
        assert!(sample.tip.distance(expected.tip(guide)) < 1.0e-7);
        assert!(sample.axis.angle_to(&expected.axis) < 1.0e-9);
        assert!(sample.axis.angle_to(&normal) > 1.0);
    }
}

#[test]
fn negative_relative_curvature_and_outside_contact_are_rejected() {
    let tool = assembly(shape());
    let make = |k| SurfaceCurvature::new(Unit3::Z, Unit3::Y, k).unwrap();
    let flat = make([0.0; 2]);
    let saddle = make([-0.06, 0.02]);
    let policy = CurvatureMatched::new(0.5, FALLBACK).unwrap();
    let pose = policy.sample(tool.cutter(), flat, Unit3::X, None).unwrap();
    assert!(
        policy
            .at_axis(tool.cutter(), saddle, Unit3::X, pose.axis)
            .is_err()
    );
    let matched = policy
        .sample(tool.cutter(), saddle, Unit3::X, None)
        .unwrap();
    assert!(matched.axis.angle_to(&pose.axis) > 0.1);
    assert!(matched.cross_curvature >= 0.06);
    assert!(matched.relative_curvature > 0.0);

    let wrong_principal = make([0.02, -0.06]);
    let mutant = policy
        .sample(tool.cutter(), wrong_principal, Unit3::X, None)
        .unwrap();
    assert!(
        policy
            .at_axis(tool.cutter(), saddle, Unit3::X, mutant.axis)
            .is_err()
    );
    assert!(
        policy
            .at_axis(tool.cutter(), flat, Unit3::Z, pose.axis)
            .is_err()
    );
    assert!(
        policy
            .at_axis(tool.cutter(), flat, Unit3::X, Unit3::Z)
            .is_err()
    );
    for fraction in [-0.01, 0.0, 1.0, 1.01, f64::NAN] {
        assert!(CurvatureMatched::new(fraction, FALLBACK).is_err());
    }
}

#[test]
fn directional_cusp_predicts_a_wider_strip_than_ball4() {
    let tool = assembly(shape());
    let policy = CurvatureMatched::new(0.5, FALLBACK).unwrap();
    let cusp = 0.025;
    for curvatures in [[0.0, 0.0], [0.0, 1.0 / 40.0], [1.0 / 40.0; 2]] {
        let surface = SurfaceCurvature::new(Unit3::Z, Unit3::X, curvatures).unwrap();
        let matched = policy
            .sample(tool.cutter(), surface, Unit3::X, None)
            .unwrap();
        let spacing = matched.stepover_mm(cusp).unwrap();
        let ball_stepover = (8.0 * cusp / (0.5 + curvatures[1])).sqrt();
        let ratio = spacing / ball_stepover;
        assert!(ratio > 2.0, "{curvatures:?}, {ratio}");
        assert!((matched.cusp_mm(spacing).unwrap() - cusp).abs() < 1.0e-13);
        assert!((matched.effective_radius_mm() - 40.0).abs() < 1.0e-10);
        if curvatures == [0.0, 1.0 / 40.0] {
            let swapped = SurfaceCurvature::new(Unit3::Z, Unit3::Y, curvatures).unwrap();
            let mutant = policy
                .sample(tool.cutter(), swapped, Unit3::X, None)
                .unwrap();
            assert!(matched.cusp_mm(mutant.stepover_mm(cusp).unwrap()).unwrap() > 1.2 * cusp);
        }
    }
}

#[test]
fn barrel_reaches_a_constrained_axis_only_within_its_contact_zone() {
    let tool = assembly(shape());
    let surface = SurfaceCurvature::new(Unit3::Z, Unit3::X, [0.0; 2]).unwrap();
    let alternate = CurvatureMatched::new(0.58, FALLBACK).unwrap();
    let target = alternate
        .sample(tool.cutter(), surface, Unit3::X, None)
        .unwrap();
    let policy = CurvatureMatched::new(0.41, FALLBACK).unwrap();
    let constrained = policy
        .sample(
            tool.cutter(),
            surface,
            Unit3::X,
            Some(&Admissible::Single(target.axis)),
        )
        .unwrap();
    assert_eq!(constrained.axis, target.axis);
    assert!((constrained.contact.r - target.contact.r).abs() < 1.0e-10);
    assert!((constrained.contact.z - target.contact.z).abs() < 1.0e-10);
    assert!(
        policy
            .sample(
                tool.cutter(),
                surface,
                Unit3::X,
                Some(&Admissible::Single(Unit3::Z)),
            )
            .is_err()
    );
}

#[test]
fn ball_and_bull_axes_match_lead_lean() {
    use chipwise_camcore::axis::{AxisCtx, PassPoint};

    let policy = CurvatureMatched::new(0.5, FALLBACK).unwrap();
    let at = PassPoint {
        guide: Point3::ZERO,
        guide_parameter: 0.0,
        pass: PassInfo::cut(0, 0.0),
        previous_axis: None,
        tip: None,
        chart_point: None,
        chart_normal: Unit3::Z,
        feed_direction: Unit3::X,
        contact_normal: Some(Unit3::new(Vec3::new(0.0, 0.2, 1.0)).unwrap()),
    };
    for shape in [
        CutterShape::Ball { diameter: 2.0 },
        CutterShape::Bull {
            diameter: 3.0,
            corner_radius: 0.5,
        },
    ] {
        let tool = assembly(shape);
        let ctx = AxisCtx {
            cutter: tool.cutter(),
            tolerance: &BUDGET,
            env: None,
        };
        assert!(!policy.controls_contact(ctx.cutter));
        assert_eq!(policy.try_axis(&at, &ctx), FALLBACK.try_axis(&at, &ctx));
    }
}
