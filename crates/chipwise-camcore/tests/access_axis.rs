use chipwise_camcore::axis::{
    AccessGuideSample, AccessRefusalReason, Accessible, AccessibleOptions, Admissible,
    AdmissibleAxes, AxisFreedom, AxisRequest, Fixed, MachineAdmissible, intersect_access_map,
};
use chipwise_contact::{
    ClearanceScene,
    clearance::{AccessPoint, MapOptions, accessibility_map},
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{Point3, Unit3};
use chipwise_kinematics::{Pose, Setup, profiles};

fn assembly() -> Assembly {
    Assembly::new(
        Cutter::new(CutterShape::Ball { diameter: 1.0 }, 2.0).unwrap(),
        AssemblyGeometry {
            stickout: 5.0,
            shank_diameter: 1.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

#[test]
fn exact_reachable_samples_on_all_generic_profiles() {
    let points = [AccessPoint {
        point: Point3::ZERO,
        normal: Unit3::X,
        tip_offset: None,
    }];
    let maps = accessibility_map(
        &ClearanceScene::new(),
        &assembly(),
        &points,
        &MapOptions::default(),
    )
    .unwrap();
    // A quarter-turn mount makes the fixed spindle reachable along part X.
    let setup = Setup {
        work_from_part: [
            0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        ..Setup::default()
    };
    for name in [
        "xyz",
        "xyza-table",
        "xyzac-table-table",
        "xyzbc-head-table",
        "xyzbc-head-head",
        "xyzac-tight",
    ] {
        let model = profiles::named(name).unwrap();
        let admissible = MachineAdmissible {
            model: &model,
            setup: &setup,
        };
        let candidates = intersect_access_map(&maps[0], &admissible);
        assert!(!candidates.is_empty(), "{name}");
        if name == "xyz" {
            assert_eq!(candidates.len(), 1);
            assert_eq!(candidates[0].axis, Unit3::X);
        }
        for candidate in candidates {
            assert!(admissible.contains(candidate.axis, 1e-12), "{name}");
            assert!(maps[0].certified_margin(candidate.axis).is_some(), "{name}");
            assert!(
                model
                    .inverse(
                        &setup,
                        Pose {
                            tip: [0.0; 3],
                            axis: candidate.axis.get().to_array(),
                        },
                        [0.0; 6],
                        0.0
                    )
                    .is_ok(),
                "{name}: {candidate:?}"
            );
        }
    }
}

#[test]
fn graph_keeps_the_primary_field_and_reports_a_located_rate_split() {
    let primary = Fixed(Unit3::Z);
    let points = [Unit3::Z, Unit3::X, Unit3::X]
        .map(|normal| AccessPoint {
            point: Point3::ZERO,
            normal,
            tip_offset: None,
        })
        .into_iter()
        .enumerate()
        .map(|(i, mut point)| {
            point.point.x = i as f64;
            point
        })
        .collect::<Vec<_>>();
    let maps = accessibility_map(
        &ClearanceScene::new(),
        &assembly(),
        &points,
        &MapOptions {
            max_angle: 0.3,
            ..MapOptions::default()
        },
    )
    .unwrap();
    let samples = points
        .iter()
        .map(|point| AccessGuideSample {
            guide: point.point,
            guide_parameter: point.point.x,
            request: AxisRequest::new(point.normal, AxisFreedom::Exact),
        })
        .collect::<Vec<_>>();
    let options = AccessibleOptions {
        max_turn_per_mm: 2.0,
        ..AccessibleOptions::default()
    };
    let wrapper = Accessible {
        primary: &primary,
        options,
    };
    let result = wrapper.solve(&samples, &maps, &Admissible::All).unwrap();
    assert_eq!(result.pieces[0].axes, [Unit3::Z, Unit3::X, Unit3::X]);
    assert!(result.refusals.is_empty());

    let wrapper = Accessible {
        primary: &primary,
        options: AccessibleOptions {
            max_turn_per_mm: 0.1,
            ..options
        },
    };
    let result = wrapper.solve(&samples, &maps, &Admissible::All).unwrap();
    assert_eq!(
        result
            .pieces
            .iter()
            .map(|piece| piece.samples.clone())
            .collect::<Vec<_>>(),
        [0..1, 1..3]
    );
    assert_eq!(result.refusals.len(), 1);
    let refusal = &result.refusals[0];
    assert!(refusal.incoming);
    assert_eq!(refusal.reason, AccessRefusalReason::RateLimit);
    assert_eq!(refusal.sample, 1);
    assert_eq!(refusal.location, Point3::X);

    let result = wrapper
        .solve(&samples, &maps, &Admissible::Single(Unit3::Z))
        .unwrap();
    assert_eq!(result.refusals.len(), 2);
    assert!(result.refusals.iter().all(|refusal| {
        refusal.reason == AccessRefusalReason::NoAdmissible && !refusal.incoming
    }));
}
