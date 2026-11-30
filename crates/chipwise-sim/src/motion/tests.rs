use chipwise_gcode::contract::RotaryAxis as ReadbackRotary;
use chipwise_kinematics::{IDENTITY, Joint, JointName, Xyz, for_machine};

use super::*;

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-8, "{a} != {b}");
}

fn names() -> [Joint; 3] {
    [JointName::X, JointName::Y, JointName::Z].map(Joint::new)
}

fn pm728() -> Box<dyn Kinematics> {
    let machines = chipwise_tools::bundled_machines().unwrap();
    let machine = machines
        .iter()
        .find(|profile| profile.rotary.is_some())
        .unwrap();
    for_machine(machine, IDENTITY).unwrap()
}

#[test]
fn timings_are_contiguous_with_explicit_dwell_and_tool_change_gaps() {
    let joints = names().map(|joint| Joint {
        max_velocity: Some(4.0),
        max_acceleration: Some(4.0),
        ..joint
    });
    let machine = Xyz::with_joints(IDENTITY, joints).unwrap();
    let source = "G21 G90 G94\nG0 X10\nG4 P2\nT2 M6\nG1 X20 F120\nG93\nG1 X30 F10\nM2";
    let result = decode(source, &MachineConfig::default(), &machine, &[], Some(1.0));
    assert_eq!(result.timing, Timing::Trapezoid);
    assert!(result.findings.is_empty(), "{:?}", result.findings);
    let [rapid, feed, inverse] = result.moves.as_slice() else {
        panic!("unexpected moves")
    };
    near(rapid.t1, 3.5);
    near(feed.t0, 6.5);
    near(feed.t1 - feed.t0, 5.5);
    near(inverse.t0, feed.t1);
    near(inverse.t1 - inverse.t0, 6.0);
    near(inverse.time_at(0.5), inverse.t0 + 3.0);
    assert!(inverse.time_at(0.02) > inverse.t0 + 0.12);
    assert_eq!(feed.tool, Some(2));
    assert_eq!(inverse.feed, Some(Feed::InverseTime(10.0)));
}

#[test]
fn rotary_readback_preserves_turns_and_controller_feed_modes() {
    let config = MachineConfig {
        rotary_a: Some(ReadbackRotary::default()),
        ..MachineConfig::default()
    };
    let machine = pm728();
    let source = "G21 G90 G94\nG0 Z14\n(OP 1: Wrap)\nG1 X40 A720 F240\nG93\nG1 X0 A0 F6\nM2";
    let result = decode(source, &config, machine.as_ref(), &[], None);
    assert!(result.findings.is_empty(), "{:?}", result.findings);
    assert_eq!(result.winding_turns, 2.0);
    let g94 = result.moves[1];
    assert_eq!(g94.op, Some(0));
    assert_eq!(g94.feed, Some(Feed::PerMin(240.0)));
    assert!(g94.t1 - g94.t0 >= 10.0);
    near(result.moves[2].t1 - result.moves[2].t0, 10.0);
    let samples = g94.samples(machine.as_ref(), 0.2).unwrap();
    assert!(samples.len() > 1440);
    assert_eq!(samples[0].pose.tip, [0.0, 0.0, 14.0]);
    for window in samples.windows(2) {
        assert!(norm(sub(window[0].pose.tip, window[1].pose.tip)) <= 0.1 + EPSILON);
        let cosine = dot(window[0].pose.axis, window[1].pose.axis);
        assert!(cosine + EPSILON >= ANGLE_TOLERANCE.cos());
        assert!(window[0].time < window[1].time);
    }
}

#[test]
fn helix_rotates_xyz_in_plane_and_a_interpolates_in_degrees() {
    let config = MachineConfig {
        initial_machine_xyz: [5.0, 0.0, 0.0],
        rotary_a: Some(ReadbackRotary::default()),
        ..MachineConfig::default()
    };
    let machine = pm728();
    let result = decode(
        "G21 G17 G90 G93\nG3 X5 Y0 Z-2 I-5 J0 A360 F6\nM2",
        &config,
        machine.as_ref(),
        &[],
        None,
    );
    assert!(result.findings.is_empty(), "{:?}", result.findings);
    let motion = result.moves[0];
    let [x, y, z, a, ..] = motion.joints_at(0.25);
    near(x, 0.0);
    near(y, 5.0);
    near(z, -0.5);
    near(a, 90.0);
    let part = motion.pose(machine.as_ref(), 0.25);
    near(part.tip[1], -0.5);
    near(part.tip[2], -5.0);
}

#[test]
fn catches_inverse_time_and_travel_failures_on_physical_lines() {
    let config = MachineConfig {
        rotary_a: Some(ReadbackRotary::default()),
        ..MachineConfig::default()
    };
    let machine = pm728();
    let result = decode(
        "G21 G90 G93\nG1 A720 F600\nG0 A1000000\nG1 A0\nM2",
        &config,
        machine.as_ref(),
        &[],
        None,
    );
    assert_eq!(result.findings.len(), 3, "{:?}", result.findings);
    assert_eq!(result.findings[0].code, "inverse_time_unachievable");
    assert_eq!(result.findings[0].line, Some(2));
    assert_eq!(result.findings[1].code, "joint_limit");
    assert_eq!(result.findings[1].line, Some(3));
    assert_eq!(result.findings[2].line, Some(4));
    assert!(result.findings[2].message.contains("G93"));
}

#[test]
fn feed_fallback_paces_three_axis_and_checks_interior_arc_limits() {
    let mut joints = names();
    joints[1].max = Some(4.0);
    let machine = Xyz::with_joints(IDENTITY, joints).unwrap();
    let result = decode(
        "G21 G90 G94\nG0 X5\nG3 X-5 I-5 J0 F60\nM2",
        &MachineConfig::default(),
        &machine,
        &[],
        None,
    );
    assert_eq!(result.timing, Timing::Feed);
    near(
        result.moves[1].t1 - result.moves[1].t0,
        std::f64::consts::PI * 5.0,
    );
    assert_eq!(result.findings[0].code, "joint_limit");
    assert_eq!(result.findings[0].line, Some(3));
}

#[test]
fn compares_coupled_tip_speed_with_planned_feed() {
    let machine = pm728();
    let config = MachineConfig {
        initial_machine_xyz: [0.0, 0.0, 10.0],
        rotary_a: Some(ReadbackRotary::default()),
        ..MachineConfig::default()
    };
    let range = OperationLines {
        first: 2,
        last: 2,
        op: 4,
        planned_feed: Some(100.0),
    };
    let result = decode(
        "G21 G90 G94\nG1 A90 F900\nM2",
        &config,
        machine.as_ref(),
        &[range],
        None,
    );
    // The servo's requested cruise speed is 15 deg/s at radius 10 mm.
    near(result.max_tip_feed_ratio, 1.5 * std::f64::consts::PI / 3.0);
    assert_eq!(result.findings[0].code, "tip_feed");
    assert_eq!(result.findings[0].op, Some(4));
    assert_eq!(result.findings[0].line, Some(2));
}

#[test]
fn stops_at_a_move_when_kinematics_has_no_rotary_axis() {
    let config = MachineConfig {
        rotary_a: Some(ReadbackRotary::default()),
        ..MachineConfig::default()
    };
    let result = decode(
        "G21 G90 G94\nG0 A90\nM2",
        &config,
        &Xyz::default(),
        &[],
        None,
    );
    assert!(result.moves.is_empty());
    assert_eq!(result.findings[0].code, "unsupported_rotary");
    assert_eq!(result.findings[0].line, Some(2));
}
