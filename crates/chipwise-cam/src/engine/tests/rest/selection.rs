//! Generated fixed-axis and keep-out checks through independent posted replay.

use chipwise_camcheck::{
    Fixture, L4Options, NamedTransform, cases,
    gate::{Comparison, Expected, Location, Measurement},
    posted::post_case,
};
use chipwise_camcore::select::{Avoid, AvoidGeometry, Boundary, BoundaryGeometry, ToolContainment};
use chipwise_geom::{Point3, PointIn, Rigid, glam::DQuat, plane2d::Contour2};
use chipwise_toolpath::MoveKind;

use super::{RestSource, checked_replay, coupon_replay, coupon_selection, plan_coupon};

const POCKET: &str = "coupon/rest-pocket/flat0.4";
const CHANNEL: &str = "coupon/rest-channel/ball0.5";
const PENCIL: &str = "coupon/pencil-channel/ball1.4";
const PROTECTED_STOCK: &str = "selection/protected-stock";

#[test]
fn generated_rest_roughing_matches_z_up_after_compound_tilt() {
    compare_tilt(POCKET, "rest_rough", &["rest/retained-floor-allowance"]);
}

#[test]
fn generated_rest_finishing_matches_z_up_after_compound_tilt() {
    compare_tilt(CHANNEL, "rest", &["rest/left-floor", "rest/right-floor"]);
}

fn compare_tilt(id: &str, kind: &str, expected_surfaces: &[&str]) {
    let mut case = cases().into_iter().find(|case| case.id == id).unwrap();
    let selected = coupon_selection(kind);
    case.operations[1].path = plan_coupon(&case, kind, RestSource::InProcess, &selected);
    let upright = checked_replay(&case, L4Options::new("xyz"));

    // The coupons use the part's own coordinates throughout generation.
    // Mount that generated program at the physical compound machine angle,
    // without replacing the canonical path or either stock operation.
    let rotation = DQuat::from_rotation_z(40.0_f64.to_radians())
        * DQuat::from_rotation_x(25.0_f64.to_radians());
    case.transforms.push(NamedTransform {
        name: "compound-mount".into(),
        rigid: Rigid::from_rotation_translation(rotation, Point3::ZERO).unwrap(),
    });
    let options = L4Options {
        setup: Some("compound-mount"),
        ..L4Options::new("xyzbc-head-head")
    };
    let lowered = post_case(&case, options).unwrap().lowered;
    assert!(lowered.moves().any(|motion| {
        motion.op == 1
            && motion.semantic == MoveKind::Cut
            && motion.to[4].abs() > 20.0
            && motion.to[5].abs() > 30.0
    }));

    let mounted = checked_replay(&case, options);
    assert_eq!(upright.gouge_max_mm, 0.0, "{id}");
    assert_eq!(mounted.gouge_max_mm, 0.0, "{id}");
    for &name in expected_surfaces {
        let a = upright.expectations[name].value;
        let b = mounted.expectations[name].value;
        assert!(
            (a - b).abs() <= case.tolerance_mm,
            "{id}/{name}: Z-up {a:.6} mm, mounted {b:.6} mm"
        );
    }
}

fn pocket_bound() -> Boundary {
    Boundary {
        geometry: BoundaryGeometry::Chart(
            Contour2::from_bulges(
                &[
                    [-3.0, -3.0, 0.0],
                    [3.0, -3.0, 0.0],
                    [3.0, 3.0, 0.0],
                    [-3.0, 3.0, 0.0],
                ],
                true,
                1e-9,
            )
            .unwrap(),
        ),
        tool: ToolContainment::Center,
        offset: 0.0,
    }
}

#[test]
fn generated_rest_roughing_leaves_protected_corner_stock() {
    check_avoid(
        POCKET,
        "rest_rough",
        Point3::new(-2.65, 2.42, 0.28),
        Point3::new(-2.42, 2.65, 0.42),
    );
}

#[test]
fn generated_rest_finishing_leaves_protected_floor_stock() {
    check_avoid(
        CHANNEL,
        "rest",
        Point3::new(-0.5, -2.30, 0.06),
        Point3::new(0.5, -2.10, 0.28),
    );
}

#[test]
fn generated_pencil_leaves_protected_fillet_stock() {
    check_avoid(
        PENCIL,
        "pencil",
        Point3::new(-0.5, -2.38, 0.06),
        Point3::new(0.5, -2.22, 0.28),
    );
}

fn check_avoid(id: &str, kind: &str, min: Point3, max: Point3) {
    let mut case = cases().into_iter().find(|case| case.id == id).unwrap();
    let obstacle = Fixture::box_from_bounds("protected residual stock", min, max).unwrap();
    let probe = min.midpoint(max);
    // The protected witness intentionally remains unmachined. The untouched
    // side's analytic tolerance checks and all shared safety gates still apply.
    case.operations[1].target_faces.clear();
    case.expectations
        .retain(|expected| expected.name != "rest/left-floor");
    case.expectations.push(Expected::custom(
        PROTECTED_STOCK,
        None,
        1.0,
        Comparison::AtLeast,
        move |_, _, sweep, frame| {
            let point = frame.apply_point(PointIn::new(probe)).into_inner();
            Ok(Measurement {
                value: f64::from(sweep.simulation.contains(point.to_array(), f64::INFINITY)),
                location: Some(Location::at(point)),
            })
        },
    ));
    let mut selected = coupon_selection(kind);
    if id == POCKET {
        // An area gives the shared selector a pocket domain from which to
        // subtract the projected solid keep-out before generating rings.
        selected.containment.push(pocket_bound());
    }
    let unguarded = plan_coupon(&case, kind, RestSource::InProcess, &selected);
    if id == POCKET {
        // This corner needs a clear strip around the physical keep-out for
        // entry ramps to reach the adjacent rings.
        selected.avoid.push(Avoid {
            name: "protected corner approach".into(),
            geometry: AvoidGeometry::Boundary {
                contour: Contour2::from_bulges(
                    &[
                        [-3.5, 1.45, 0.0],
                        [-1.45, 1.45, 0.0],
                        [-1.45, 3.5, 0.0],
                        [-3.5, 3.5, 0.0],
                    ],
                    true,
                    1e-9,
                )
                .unwrap(),
                tool: ToolContainment::Outside,
            },
            clearance: 0.02,
        });
    }
    selected.avoid.push(Avoid {
        name: obstacle.name.clone(),
        geometry: AvoidGeometry::Volume(obstacle.mesh.clone()),
        clearance: 0.02,
    });
    case.operations[1].path = plan_coupon(&case, kind, RestSource::InProcess, &selected);
    // Treat the same volume as a fixture in the posted sweep, independent
    // of the planner's keep-out implementation.
    case.fixtures.push(obstacle);
    let metrics = checked_replay(&case, L4Options::new("xyz"));
    assert_eq!(metrics.gouge_max_mm, 0.0, "{id}");

    case.operations[1].path = unguarded;
    let report = coupon_replay(&case, L4Options::new("xyz"));
    for name in ["collisions", PROTECTED_STOCK] {
        assert!(
            report
                .gates
                .iter()
                .any(|gate| gate.name == name && !gate.pass),
            "{id}: removing the avoid selection must fail {name}"
        );
    }
}
