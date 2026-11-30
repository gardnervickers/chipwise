use super::*;

fn rotary() -> RotaryAxis {
    RotaryAxis {
        name: "A".into(),
        axis: [1.0, 0.0, 0.0],
        center: [0.0; 3],
        sign: 1.0,
        wrapped: false,
        min: -720.0,
        max: 1_080.0,
        max_velocity: Some(180.0),
        max_acceleration: Some(600.0),
    }
}

fn close<const N: usize>(a: [f64; N], b: [f64; N]) {
    assert!(
        a.into_iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-8),
        "{a:?} != {b:?}"
    );
}

#[test]
fn xyz_applies_the_inverse_setup_frame_to_the_tip_and_axis() {
    #[rustfmt::skip]
    let transform = [
        1.0, 0.0, 0.0, 4.0,
        0.0, 0.0, -1.0, 2.0,
        0.0, 1.0, 0.0, -3.0,
        0.0, 0.0, 0.0, 1.0,
    ];
    let machine = Xyz::new(transform).unwrap();
    let joints = [6.0, -1.0, 0.0, 0.0, 0.0, 0.0];
    let pose = machine.forward(joints);
    close(pose.tip, [2.0, 3.0, 3.0]);
    close(pose.axis, [0.0, 1.0, 0.0]);
    assert_eq!(machine.inverse(pose, [0.0; 6]).unwrap().best, joints);
    assert_eq!(machine.joints().len(), 3);
    assert!(machine.rotary().is_empty());
}

#[test]
fn xyza_respects_rotation_order_pivot_and_sign() {
    let mut transform = IDENTITY;
    transform[3] = 5.0;
    transform[7] = -1.0;
    let axis = RotaryAxis {
        axis: [2.0, 0.0, 0.0],
        center: [0.0, 1.0, 3.0],
        sign: -1.0,
        ..rotary()
    };
    let machine = XyzA::new(transform, axis).unwrap();
    let joints = [6.0, 1.0, 9.0, 90.0, 0.0, 0.0];
    let pose = machine.forward(joints);
    close(pose.tip, [1.0, -4.0, 3.0]);
    close(pose.axis, [0.0, -1.0, 0.0]);
    close(machine.inverse(pose, [0.0; 6]).unwrap().best, joints);
}

#[test]
fn xyza_preserves_winding_and_right_handed_physical_rotation() {
    let machine = XyzA::new(IDENTITY, rotary()).unwrap();
    let pose = machine.forward([6.0, 0.0, 9.0, 810.0, 0.0, 0.0]);
    close(pose.tip, [6.0, 9.0, 0.0]);
    close(pose.axis, [0.0, 1.0, 0.0]);
    let solutions = machine
        .inverse(pose, [0.0, 0.0, 0.0, 790.0, 0.0, 0.0])
        .unwrap();
    assert!(!solutions.continuous);
    close(solutions.best, [6.0, 0.0, 9.0, 810.0, 0.0, 0.0]);
    let turns: Vec<_> = solutions.candidates().map(|joints| joints[3]).collect();
    assert_eq!(turns, [-630.0, -270.0, 90.0, 450.0, 810.0]);
}

#[test]
fn inverse_rejects_unreachable_orientation_and_rotary_travel() {
    let machine = XyzA::new(
        IDENTITY,
        RotaryAxis {
            min: -20.0,
            max: 20.0,
            ..rotary()
        },
    )
    .unwrap();
    let pose = Pose {
        tip: [0.0; 3],
        axis: [1.0, 0.0, 0.0],
    };
    assert_eq!(
        machine.inverse(pose, [0.0; 6]).unwrap_err(),
        Error::UnreachableOrientation
    );
    let pose = machine.forward([0.0, 0.0, 0.0, 90.0, 0.0, 0.0]);
    assert_eq!(
        machine.inverse(pose, [0.0; 6]).unwrap_err(),
        Error::UnreachablePosition
    );
}

#[test]
fn parallel_axis_inverse_finds_the_nearest_angle_within_linear_travel() {
    let mut linear = XYZ.map(Joint::new);
    linear[0].max = Some(0.5);
    let machine = XyzA::with_joints(
        IDENTITY,
        linear,
        RotaryAxis {
            axis: SPINDLE_AXIS,
            min: -100.0,
            max: 100.0,
            ..rotary()
        },
    )
    .unwrap();
    let pose = Pose {
        tip: [1.0, 0.0, 0.0],
        axis: SPINDLE_AXIS,
    };
    let result = machine.inverse(pose, [0.0; 6]).unwrap();
    assert!(result.continuous);
    close(
        result.best,
        [0.5, -3.0_f64.sqrt() / 2.0, 0.0, -60.0, 0.0, 0.0],
    );
    assert_eq!(result.candidates().count(), 2);
}

#[test]
fn parallel_axis_inverse_joins_continuous_travel_across_zero() {
    let mut linear = XYZ.map(Joint::new);
    linear[0].min = Some(0.0);
    let machine = XyzA::with_joints(
        IDENTITY,
        linear,
        RotaryAxis {
            axis: SPINDLE_AXIS,
            min: -100.0,
            max: 100.0,
            ..rotary()
        },
    )
    .unwrap();
    let pose = Pose {
        tip: [1.0, 0.0, 0.0],
        axis: SPINDLE_AXIS,
    };
    let result = machine.inverse(pose, [0.0; 6]).unwrap();
    assert!(result.continuous);
    assert_eq!(result.best, [1.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    assert_eq!(result.candidates().count(), 1);
}

#[test]
fn bundled_pm728_profile_configures_an_unwrapped_a_joint() {
    let profile = chipwise_tools::bundled_machines()
        .unwrap()
        .into_iter()
        .find(|machine| machine.name == "pm728vt")
        .unwrap();
    let machine = for_machine(&profile, IDENTITY).unwrap();
    assert_eq!(machine.kind(), "xyza");
    let rotary = &machine.rotary()[0];
    assert_eq!(rotary.axis, [1.0, 0.0, 0.0]);
    assert_eq!(rotary.center, [0.0; 3]);
    let a = machine.joints()[3];
    assert!(a.name.is_rotary());
    assert!(!a.wrapped);
    assert_eq!(a.min, Some(-999_999.0));
    assert_eq!(a.max, Some(999_999.0));
    assert_eq!(a.max_velocity, Some(180.0));
    assert_eq!(a.max_acceleration, Some(600.0));
}
