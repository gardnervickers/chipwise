use chipwise_camcore::{
    axis::{AccessRefusalReason, Accessible, AccessibleOptions},
    pipeline::{PlanOptions, resolve_with_stats},
};
use chipwise_contact::clearance::MapOptions;

use super::*;

#[test]
fn graph_relocates_for_the_holder_on_rotary_profiles_and_preserves_the_open_pass() {
    let coupon = Coupon::new(DQuat::IDENTITY);
    let wall = [Coupon::wall(12.0, DQuat::IDENTITY)];
    let bvh = Bvh::new(&coupon.floor);
    let open = coupon.scene(&[]);
    let cavity = coupon.scene(&wall);
    let primary = normal_policy();
    let accessible = Accessible {
        primary: &primary,
        options: AccessibleOptions {
            map: MapOptions {
                max_angle: 30.0_f64.to_radians(),
                resolution: 3.0_f64.to_radians(),
                ..MapOptions::default()
            },
            max_turn_per_mm: 0.12,
            ..AccessibleOptions::default()
        },
    };
    let plain = coupon.job(&primary, CollisionResponse::Fail);
    let wrapped = coupon.job(&accessible, CollisionResponse::Fail);
    for name in ["xyzac-table-table", "xyzbc-head-head"] {
        let model = profiles::named(name).unwrap();
        let setup = Setup::default();
        let machine = MachineAdmissible {
            model: &model,
            setup: &setup,
        };
        let open_env = coupon.env(&bvh, &open, &machine);
        assert_eq!(
            resolve(&plain, &open_env).unwrap(),
            resolve(&wrapped, &open_env).unwrap(),
            "{name}"
        );

        let cavity_env = coupon.env(&bvh, &cavity, &machine);
        let error = resolve(&plain, &cavity_env).unwrap_err();
        assert_eq!(error.kind, PlanErrorKind::CollisionUnresolved, "{name}");
        let (result, stats) =
            resolve_with_stats(&wrapped, &cavity_env, &PlanOptions::default()).unwrap();
        assert_eq!(result.passes.len(), 1, "{name}: {result:?}");
        assert!(result.access_refusals.is_empty());
        assert!(stats.work.access_cells_tested > 0);
        assert!(stats.work.access_cells_refined > 0);
        assert!(stats.work.access_cells_pruned > 0);
        let samples = &result.passes[0].samples;
        assert!(samples.iter().all(|sample| {
            machine.contains(sample.axis, 1e-12) && sample.axis.angle_to(&Unit3::Z) > 0.1
        }));
        assert!(samples.windows(2).all(|pair| {
            pair[0].axis.angle_to(&pair[1].axis)
                <= accessible.options.max_turn_per_mm * pair[0].tip.distance(pair[1].tip) + 1e-12
        }));
        coupon.assert_clear(&result, &cavity);
        println!(
            "{name}: {:?} map/search ms={:.3}",
            stats.work, stats.timings.accessibility_ms
        );
    }

    let model = profiles::named("xyz").unwrap();
    let setup = Setup::default();
    let machine = MachineAdmissible {
        model: &model,
        setup: &setup,
    };
    let env = coupon.env(&bvh, &cavity, &machine);
    let error = resolve(&wrapped, &env).unwrap_err();
    assert!(matches!(error.kind, PlanErrorKind::AccessiblePath(refusal)
        if refusal.reason == AccessRefusalReason::NoAdmissible && refusal.pass == Some(0)));
    assert!(error.location.is_some());
}

#[test]
fn unavailable_guide_samples_split_the_pass_with_locations() {
    let mut coupon = Coupon::new(DQuat::IDENTITY);
    coupon.pattern = TraceCurve::new(
        Polyline2::new(vec![Point2::new(-4.5, 0.0), Point2::new(4.5, 0.0)]).unwrap(),
        DEPTH,
    );
    let fixture = [box_mesh(
        Point3::new(-0.1, -0.2, 5.5),
        Point3::new(0.1, 0.2, 9.0),
        DQuat::IDENTITY,
    )];
    let bvh = Bvh::new(&coupon.floor);
    let scene = coupon.scene(&fixture);
    let env = coupon.env(&bvh, &scene, &Admissible::All);
    let primary = normal_policy();
    let accessible = Accessible {
        primary: &primary,
        options: AccessibleOptions {
            map: MapOptions {
                max_angle: 0.0,
                ..MapOptions::default()
            },
            ..AccessibleOptions::default()
        },
    };
    let job = coupon.job(&accessible, CollisionResponse::Fail);
    let result = resolve(&job, &env).unwrap();
    let reason = AccessRefusalReason::NoAccess;
    assert_eq!(result.passes.len(), 2, "{result:?}");
    assert_eq!(
        result.passes[0].split_after,
        Some(SplitReason::Accessibility { reason })
    );
    assert_eq!(
        result.passes[1].split_before,
        Some(SplitReason::Accessibility { reason })
    );
    assert!(!result.access_refusals.is_empty());
    assert!(result.access_refusals.iter().all(|refusal| {
        refusal.reason == reason
            && refusal.pass == Some(0)
            && (0.0..9.0).contains(&refusal.guide_parameter)
    }));
    coupon.assert_clear(&result, &scene);
}
