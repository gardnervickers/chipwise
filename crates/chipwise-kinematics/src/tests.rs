use super::*;

fn rotary() -> RotaryAxis {
    RotaryAxis {
        name: "A".into(),
        axis: [1.0, 0.0, 0.0],
        parallel_to: None,
        moves: RotarySide::Table,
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

fn stage(
    name: &str,
    direction: chipwise_tools::LinearAxis,
    side: RotarySide,
    center: Point,
) -> RotaryAxis {
    RotaryAxis {
        name: name.into(),
        parallel_to: Some(direction),
        moves: side,
        center,
        ..rotary()
    }
}

#[test]
fn generic_profile_declares_joint_and_chain_orders_independently() {
    let profile = Machine::from_yaml(
        r#"
name: generic-trunnion
min_rpm: 100
max_rpm: 20000
peak_torque_rpm: 6000
max_feed_mm_min: 5000
spindle_power_kw: 6
axes: [X, Y, Z, B, C]
rotaries:
  - {name: C, parallel_to: z, moves: table, min: -720, max: 720, wrapped: false}
  - {name: B, parallelTo: Y, moves: table, min: -110, max: 110, max_velocity: 90}
tcp: {}
"#,
    )
    .unwrap();
    assert_eq!(profile.axis_names(), ["X", "Y", "Z", "B", "C"]);
    assert_eq!(
        profile.tcp.as_ref().unwrap().block_codes().unwrap(),
        (vec![434, 435], vec![490])
    );
    let machine = for_machine(&profile, IDENTITY).unwrap();
    assert_eq!(machine.kind(), "table_table");
    assert_eq!(
        machine
            .joints()
            .iter()
            .map(|joint| joint.name)
            .collect::<Vec<_>>(),
        [
            JointName::X,
            JointName::Y,
            JointName::Z,
            JointName::B,
            JointName::C
        ]
    );
    assert_eq!(machine.rotary()[0].name, "C");
    assert_eq!(machine.rotary()[0].axis, [0., 0., 1.]);
    assert_eq!(machine.rotary()[1].axis, [0., 1., 0.]);
    assert_eq!(machine.joints()[3].max_velocity, Some(90.));

    let mut malformed = profile.clone();
    malformed.axes[3] = "A".into();
    assert!(matches!(
        for_machine(&malformed, IDENTITY),
        Err(Error::InvalidLayout(_))
    ));
    let mut malformed = profile.clone();
    malformed.rotaries[0].moves = RotarySide::Head;
    assert!(matches!(
        for_machine(&malformed, IDENTITY),
        Err(Error::InvalidLayout(_))
    ));
    let mut malformed = profile;
    malformed.tcp.as_mut().unwrap().off = vec!["G43.40".into()];
    assert!(matches!(
        for_machine(&malformed, IDENTITY),
        Err(Error::InvalidLayout(_))
    ));
}

#[test]
fn single_rotary_uses_its_declared_direction_and_address() {
    use chipwise_tools::LinearAxis;
    let table = RotaryChain::new(
        IDENTITY,
        XYZ.map(Joint::new),
        vec![stage("C", LinearAxis::Y, RotarySide::Table, [0.; 3])],
    )
    .unwrap();
    let joints = [4., 5., 8., 0., 0., 90.];
    let pose = table.forward(joints);
    close(pose.tip, [-8., 5., 4.]);
    close(pose.axis, [-1., 0., 0.]);
    close(table.inverse(pose, joints).unwrap().best, joints);
    close(table.joints_for_tip(pose.tip, joints, 25.), joints);

    let head = RotaryChain::new(
        IDENTITY,
        XYZ.map(Joint::new),
        vec![stage("B", LinearAxis::Y, RotarySide::Head, [0., 0., 12.])],
    )
    .unwrap();
    let joints = [10., 20., 30., 0., 90., 0.];
    let pose = head.forward_with_gauge(joints, 30.);
    close(pose.tip, [-32., 20., 72.]);
    close(pose.axis, [1., 0., 0.]);
    close(
        head.inverse_with_gauge(pose, joints, 30.).unwrap().best,
        joints,
    );
    close(head.joints_for_tip(pose.tip, joints, 30.), joints);
}

#[test]
fn ac_table_chain_inverts_pivots_and_preserves_two_rotary_windings() {
    use chipwise_tools::LinearAxis;
    let table = RotaryChain::new(
        IDENTITY,
        XYZ.map(Joint::new),
        vec![
            stage("C", LinearAxis::Z, RotarySide::Table, [1., 2., 3.]),
            stage("A", LinearAxis::X, RotarySide::Table, [0., 2., 1.]),
        ],
    )
    .unwrap();
    let joints = [4., 7., 13., 450., 0., 810.];
    let pose = table.forward(joints);
    close(pose.tip, [13., -1., -4.]);
    close(pose.axis, [1., 0., 0.]);
    let solutions = table.inverse(pose, [0., 0., 0., 451., 0., 790.]).unwrap();
    close(solutions.best, joints);
    assert!(
        solutions
            .candidates()
            .any(|angles| angles[3] == -270. && angles[5] == 90.)
    );
    assert!(!table.rotary_singular(joints));
    close(table.joints_for_tip(pose.tip, joints, 20.), joints);

    let singular_joints = [4., 7., 13., 0., 0., 15.];
    assert!(table.rotary_singular(singular_joints));
    let singular = table.forward(singular_joints);
    let result = table.inverse(singular, singular_joints).unwrap();
    assert!(result.continuous);
    close(result.best, singular_joints);
}

#[test]
fn bc_table_chain_respects_sign_and_rotary_limits_in_inverse() {
    use chipwise_tools::LinearAxis;
    let table = RotaryChain::new(
        IDENTITY,
        XYZ.map(Joint::new),
        vec![
            stage("C", LinearAxis::Z, RotarySide::Table, [0.; 3]),
            RotaryAxis {
                sign: -1.,
                min: -95.,
                max: -85.,
                ..stage("B", LinearAxis::Y, RotarySide::Table, [0.; 3])
            },
        ],
    )
    .unwrap();
    let joints = [4., 7., 13., 0., -90., 90.];
    let pose = table.forward(joints);
    close(pose.tip, [7., 13., 4.]);
    close(pose.axis, [0., 1., 0.]);
    close(table.inverse(pose, joints).unwrap().best, joints);
    let unreachable = table.forward([4., 7., 13., 0., -25., 90.]);
    assert_eq!(
        table.inverse(unreachable, joints).unwrap_err(),
        Error::UnreachablePosition
    );
}

#[test]
fn head_table_and_head_head_support_pose_and_explicit_angle_inverse() {
    use chipwise_tools::LinearAxis;
    let table = stage("C", LinearAxis::Z, RotarySide::Table, [1., 0., 0.]);
    let head = stage("B", LinearAxis::Y, RotarySide::Head, [0., 0., 12.]);
    let mixed = RotaryChain::new(IDENTITY, XYZ.map(Joint::new), vec![table, head.clone()]).unwrap();
    let coords = [10., 20., 30., 0., 90., 90.];
    let pose = mixed.forward_with_gauge(coords, 30.);
    assert_eq!(mixed.kind(), "head_table");
    close(pose.tip, [21., 33., 72.]);
    close(pose.axis, [0., -1., 0.]);
    close(mixed.joints_for_tip(pose.tip, coords, 30.), coords);
    close(
        mixed.inverse_with_gauge(pose, coords, 30.).unwrap().best,
        coords,
    );

    let heads = RotaryChain::new(
        IDENTITY,
        XYZ.map(Joint::new),
        vec![
            stage("A", LinearAxis::X, RotarySide::Head, [3., 0., 6.]),
            head,
        ],
    )
    .unwrap();
    let coords = [10., 20., 30., 30., 40., 0.];
    let pose = heads.forward_with_gauge(coords, 30.);
    let direction = rotate(
        rotate(SPINDLE_AXIS, [1., 0., 0.], 30_f64.to_radians()),
        [0., 1., 0.],
        40_f64.to_radians(),
    );
    assert_eq!(heads.kind(), "head_head");
    close(pose.axis, direction);
    close(heads.joints_for_tip(pose.tip, coords, 30.), coords);
    close(
        heads.inverse_with_gauge(pose, coords, 30.).unwrap().best,
        coords,
    );
}

#[test]
fn coincident_rotary_directions_choose_the_nearest_continuous_solution() {
    use chipwise_tools::LinearAxis;
    let table = RotaryChain::new(
        IDENTITY,
        XYZ.map(Joint::new),
        vec![
            RotaryAxis {
                min: -90.,
                max: 90.,
                ..stage("A", LinearAxis::X, RotarySide::Table, [0.; 3])
            },
            RotaryAxis {
                min: -90.,
                max: 90.,
                ..stage("B", LinearAxis::X, RotarySide::Head, [0.; 3])
            },
        ],
    )
    .unwrap();
    let target = table.forward([4., 7., 13., 15., 75., 0.]);
    let inverse = table.inverse(target, [0., 0., 0., 100., 100., 0.]).unwrap();
    assert!(inverse.continuous);
    close(inverse.best[3..5].try_into().unwrap(), [30., 90.]);
    assert!(table.rotary_singular(inverse.best));
    close(table.forward(inverse.best).tip, target.tip);
    close(table.forward(inverse.best).axis, target.axis);
}
