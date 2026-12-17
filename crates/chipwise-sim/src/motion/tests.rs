use chipwise_gcode::contract::{RotaryAxis as ReadbackRotary, TcpCodes};
use chipwise_kinematics::{IDENTITY, Joint, JointName, Xyz, dot, for_machine};
use chipwise_tools::{AxisMotion, LinearAxis, LinearMotion, RotarySide};

use super::*;

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-8, "{a} != {b}");
}

fn names() -> [Joint; 3] {
    [JointName::X, JointName::Y, JointName::Z].map(Joint::new)
}

#[test]
fn modal_g64_reserves_p_and_q_in_xyz_travel() {
    let mut joints = names();
    joints[1].max = Some(1.0);
    let machine = Xyz::with_joints(IDENTITY, joints).unwrap();
    let source = "G20 G90 G94\nG64 P0.001 Q0.002\nG1 X0.5 Y0.038 F10\nG61\nG1 X1\nG1 X1.5\nM2";
    let result = decode(source, &MachineConfig::default(), &machine, &[], None);
    let [blend, exit, exact] = result.moves.as_slice() else {
        panic!("unexpected moves")
    };
    near(blend.blend_mm, 0.0762);
    near(exit.blend_mm, 0.0762);
    near(exact.blend_mm, 0.0);
    assert!(
        result
            .findings
            .iter()
            .any(|f| f.code == "joint_limit" && f.line == Some(3))
    );

    let unbounded = decode(
        "G64\nG1 X10 F100\nM2",
        &MachineConfig::default(),
        &machine,
        &[],
        None,
    );
    assert!(
        unbounded
            .findings
            .iter()
            .any(|f| f.code == "unbounded_blend")
    );
}

fn pm728() -> Box<dyn Kinematics> {
    let machines = chipwise_tools::bundled_machines().unwrap();
    let machine = machines
        .iter()
        .find(|profile| profile.name == "pm728vt")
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
    // The exact-stop ramps bring the 120 mm/min block's mean down to 10 mm in 5.5 s.
    near(feed.mean_feed(), 600.0 / 5.5);
    near(inverse.t0, feed.t1);
    near(inverse.t1 - inverse.t0, 6.0);
    near(inverse.time_at(0.5), inverse.t0 + 3.0);
    assert!(inverse.time_at(0.02) > inverse.t0 + 0.12);
    assert_eq!(result.tools, [2]);
    assert_eq!(feed.tool, Some(0));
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
    assert_eq!(result.winding_turns(), 2.0);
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
fn spline_decode_samples_the_interior_and_checks_joint_extrema() {
    let mut joints = names();
    joints[1].max = Some(4.0);
    let machine = Xyz::with_joints(IDENTITY, joints).unwrap();
    let result = decode(
        "G21 G17 G90 G94\nG5 X10 Y0 I0 J8 P0 Q8 F300\nM2",
        &MachineConfig::default(),
        &machine,
        &[],
        None,
    );
    let [motion] = result.moves.as_slice() else {
        panic!("expected a spline: {:?}", result.findings)
    };
    assert!(matches!(motion.kind, MoveKind::Spline(_)));
    assert!(!motion.is_constant_axis_linear());
    assert_eq!(motion.pose(&machine, 0.5).tip, [5.0, 6.0, 0.0]);
    let violation = result
        .findings
        .iter()
        .find(|f| f.code == "joint_limit")
        .unwrap();
    assert_eq!(violation.location, Some([5.0, 6.0, 0.0]));

    let tolerance = 0.001;
    let samples = motion
        .samples_with_chord_tolerance(&machine, 4.0, tolerance)
        .unwrap();
    for [a, b] in samples.array_windows() {
        let exact = motion.pose(&machine, a.f.midpoint(b.f)).tip;
        let line = scale(add(a.pose.tip, b.pose.tip), 0.5);
        assert!(norm(sub(exact, line)) <= tolerance);
        assert!(a.time < b.time);
    }
    let playback =
        crate::playback::segments(&result.moves, &[JointName::X, JointName::Y, JointName::Z]);
    let json = serde_json::to_value(playback).unwrap();
    assert_eq!(json["spline"]["index"], serde_json::json!([0]));
    assert_eq!(
        json["spline"]["controls"],
        serde_json::json!([0.0, 0.0, 0.0, 0.0, 8.0, 0.0, 10.0, 8.0, 0.0, 10.0, 0.0, 0.0])
    );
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
fn inverse_time_can_exceed_planned_feed_even_when_its_mean_is_lower() {
    let machine = Xyz::with_joints(
        IDENTITY,
        names().map(|joint| Joint {
            max_acceleration: Some(4.0),
            ..joint
        }),
    )
    .unwrap();
    let range = OperationLines {
        first: 2,
        last: 2,
        op: 3,
        planned_feed: Some(80.),
    };
    // 1 mm in 1.025 s, with a = 4 mm/s², peaks at 1.6 mm/s.
    let result = decode(
        "G21 G90 G93\nG1 X1 F58.53658536585366\nM2",
        &MachineConfig::default(),
        &machine,
        &[range],
        None,
    );
    near(result.max_tip_feed_ratio, 1.2);
    assert_eq!(result.findings[0].code, "tip_feed");
    assert_eq!(result.findings[0].line, Some(2));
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

#[test]
fn tcp_switches_frames_at_the_same_pose_and_holds_unspecified_axes() {
    let machine = pm728();
    let config = MachineConfig {
        tcp: Some(TcpCodes::default()),
        initial_machine_xyz: [0.0, 0.0, 10.0],
        rotary_a: Some(ReadbackRotary::default()),
        ..MachineConfig::default()
    };
    let result = decode(
        "G21 G90 G94\nG0 A90\nG43.4\nG1 X10 A180 F600\nG49\nG0 X20\nM2",
        &config,
        machine.as_ref(),
        &[],
        None,
    );
    assert!(result.findings.is_empty(), "{:?}", result.findings);
    let [entry, linear, exit] = result.moves.as_slice() else {
        panic!("unexpected moves")
    };
    assert_eq!(linear.interp, Interpolation::Tcp);
    assert_eq!(entry.interp, Interpolation::Joint);
    assert_eq!(exit.interp, Interpolation::Joint);
    let held_tip = [5.0, 10.0, 0.0];
    for i in 0..3 {
        near(entry.pose(machine.as_ref(), 1.0).tip[i], linear.from[i]);
        near(linear.pose(machine.as_ref(), 0.5).tip[i], held_tip[i]);
        near(linear.to[i], exit.pose(machine.as_ref(), 0.0).tip[i]);
    }
    let translated = linear.physical_joints(machine.as_ref(), 0.5);
    near(translated[0], 5.0);
    near(translated[1], -10.0 / 2_f64.sqrt());
    near(translated[2], 10.0 / 2_f64.sqrt());
    near(translated[3], 135.0);
    let samples = linear.samples(machine.as_ref(), 0.2).unwrap();
    assert!(samples.windows(2).all(|pair| {
        dot(pair[0].pose.axis, pair[1].pose.axis) >= ANGLE_TOLERANCE.cos() - EPSILON
    }));
    assert!(
        samples
            .iter()
            .all(|sample| (sample.pose.tip[1] - 10.0).abs() < EPSILON)
    );
}

#[test]
fn tcp_checks_interior_inverse_travel_velocity_and_singularity_on_the_posted_line() {
    let mut profile = chipwise_tools::bundled_machines()
        .unwrap()
        .into_iter()
        .find(|profile| profile.name == "pm728vt")
        .unwrap();
    let a = profile.rotary_axes()[0].clone();
    let mut c = a.clone();
    c.name = "C".into();
    c.parallel_to = Some(LinearAxis::Z);
    profile.rotary = None;
    profile.axes = ["X", "Y", "Z", "A", "C"].map(String::from).to_vec();
    profile.rotaries = vec![a, c];
    profile.linear_motion = Some(LinearMotion {
        x: AxisMotion {
            max: Some(9.),
            max_velocity: Some(4.),
            ..AxisMotion::default()
        },
        ..LinearMotion::default()
    });
    let machine = for_machine(&profile, IDENTITY).unwrap();
    let config = MachineConfig {
        tcp: Some(TcpCodes::default()),
        initial_machine_xyz: [0., -10., 0.],
        rotary_a: Some(ReadbackRotary::default()),
        rotary_c: Some(ReadbackRotary {
            initial_deg: -90.,
            ..ReadbackRotary::default()
        }),
        ..MachineConfig::default()
    };
    let result = decode(
        "G21 G90 G93\nG43.5\nG1 C90 F60\nM2",
        &config,
        machine.as_ref(),
        &[],
        None,
    );
    let motion = &result.moves[0];
    assert_eq!(motion.interp, Interpolation::Tcp);
    assert!(motion.t1 > 1.0);
    near(motion.physical_joints(machine.as_ref(), 0.0)[0], 0.0);
    near(motion.physical_joints(machine.as_ref(), 1.0)[0], 0.0);
    near(motion.physical_joints(machine.as_ref(), 0.5)[0], 10.0);
    for code in [
        "tcp_singularity",
        "tcp_joint_velocity",
        "joint_limit",
        "inverse_time_unachievable",
    ] {
        assert!(
            result
                .findings
                .iter()
                .any(|finding| finding.line == Some(3) && finding.code == code),
            "{code}: {:?}",
            result.findings
        );
    }
    assert_eq!(result.winding_turns_by_axis["c"], 0.25);
}

#[test]
fn tcp_arcs_keep_their_plane_and_rise_attached_to_the_part() {
    let machine = pm728();
    let config = MachineConfig {
        tcp: Some(TcpCodes::default()),
        initial_machine_xyz: [5.0, 0.0, 0.0],
        rotary_a: Some(ReadbackRotary::default()),
        ..MachineConfig::default()
    };
    let result = decode(
        "G21 G17 G90 G93\nG43.4\nG3 X0 Y5 Z-2 I-5 J0 A90 F6\nM2",
        &config,
        machine.as_ref(),
        &[],
        None,
    );
    assert!(result.findings.is_empty(), "{:?}", result.findings);
    let motion = result.moves[0];
    assert_eq!(motion.interp, Interpolation::Tcp);
    let pose = motion.pose(machine.as_ref(), 0.5);
    near(pose.tip[0], 5.0 / 2_f64.sqrt());
    near(pose.tip[1], 5.0 / 2_f64.sqrt());
    near(pose.tip[2], -1.);
    assert_eq!(motion.joints_at(0.5)[3], 45.);
}

#[test]
fn head_pivot_uses_gauge_in_joint_mode_and_tcp_compensates_translation() {
    let mut profile = chipwise_tools::bundled_machines()
        .unwrap()
        .into_iter()
        .find(|profile| profile.name == "pm728vt")
        .unwrap();
    let mut head = profile.rotary_axes()[0].clone();
    head.moves = RotarySide::Head;
    profile.rotary = None;
    profile.rotaries = vec![head];
    let machine = for_machine(&profile, IDENTITY).unwrap();
    let from = [0.; 6];
    let to = [0., 0., 0., 90., 0., 0.];
    let mut joint = JointMove::new(MoveKind::Linear, from, to, 0., 1.);
    joint.gauge_length = 20.;
    let mut tcp = JointMove::new_tcp(MoveKind::Linear, from, to, 0., 1.);
    tcp.gauge_length = 20.;
    let joint_pose = joint.pose(machine.as_ref(), 1.);
    let tcp_pose = tcp.pose(machine.as_ref(), 1.);
    near(joint_pose.tip[1], 20.);
    near(joint_pose.tip[2], 20.);
    assert_eq!(tcp_pose.tip, [0.0; 3]);
    assert_eq!(tcp_pose.axis, joint_pose.axis);
    let physical = tcp.physical_joints(machine.as_ref(), 1.);
    near(physical[1], -20.);
    near(physical[2], -20.);
}

#[test]
fn per_revolution_timing_uses_active_speed_and_indexes_tools() {
    let result = decode(
        "G21 G90 G95\nT7 M6\nS1000 M3\nG1 X10 F0.2\nT3 M6\nS500 M4\nG1 X20\nM5\nG1 X30\nM2",
        &MachineConfig::default(),
        &Xyz::default(),
        &[],
        None,
    );
    let [first, second, fallback] = result.moves.as_slice() else {
        panic!("unexpected moves")
    };
    assert_eq!(result.tools, [3, 7]);
    assert_eq!(first.tool, Some(1));
    assert_eq!(second.tool, Some(0));
    assert_eq!(fallback.tool, Some(0));
    assert!(
        result
            .moves
            .iter()
            .all(|motion| motion.feed == Some(Feed::PerRev(0.2)))
    );
    assert!(result.moves.iter().all(|motion| motion.source.is_none()));
    assert_eq!(first.spindle_rpm, Some(1000.0));
    assert_eq!(second.spindle_rpm, Some(500.0));
    assert_eq!(fallback.spindle_rpm, None);
    near(first.t1 - first.t0, 3.0);
    near(second.t1 - second.t0, 6.0);
    near(fallback.t1 - fallback.t0, 0.2);
    assert_eq!(result.findings.len(), 1, "{:?}", result.findings);
    assert_eq!(result.findings[0].code, PER_REV_SPINDLE_UNKNOWN);
    assert_eq!(result.findings[0].line, Some(9));
}

#[test]
fn tool_axis_uses_rotary_work_offsets_when_resolving_winding() {
    let mut profile = chipwise_tools::bundled_machines()
        .unwrap()
        .into_iter()
        .find(|profile| profile.name == "pm728vt")
        .unwrap();
    let mut axis = profile.rotary_axes()[0].clone();
    axis.min = 350.0;
    axis.max = 465.0;
    profile.rotary = Some(axis);
    profile.rotaries.clear();
    let machine = for_machine(&profile, IDENTITY).unwrap();
    let config = MachineConfig {
        tcp: Some(TcpCodes::default()),
        rotary_a: Some(ReadbackRotary {
            initial_deg: 390.0,
            work_offsets: BTreeMap::from([("G54".into(), 350.0)]),
            ..ReadbackRotary::default()
        }),
        ..MachineConfig::default()
    };
    let result = decode(
        "G21 G90 G94\nG43.5\nG1 X10 I0 J2 K0 F60\nM2",
        &config,
        machine.as_ref(),
        &[],
        None,
    );
    assert!(result.findings.is_empty(), "{:?}", result.findings);
    let motion = result.moves[0];
    near(motion.from[3], 40.0);
    near(motion.to[3], 90.0);
    near(motion.pose(machine.as_ref(), 1.0).axis[1], 1.0);
    near(result.winding_turns(), 440.0 / 360.0);
}

/// The pm728vt with continuous table rotaries named `names`, each about
/// the linear axis it is named after.
pub(super) fn table_rotaries(names: &[&str]) -> Box<dyn Kinematics> {
    let mut profile = chipwise_tools::bundled_machines()
        .unwrap()
        .into_iter()
        .find(|profile| profile.name == "pm728vt")
        .unwrap();
    let a = profile.rotary_axes()[0].clone();
    profile.rotary = None;
    profile.rotaries = names
        .iter()
        .map(|&name| chipwise_tools::RotaryAxis {
            name: name.into(),
            parallel_to: Some(match name {
                "A" => LinearAxis::X,
                "B" => LinearAxis::Y,
                _ => LinearAxis::Z,
            }),
            ..a.clone()
        })
        .collect();
    profile.axes = ["X", "Y", "Z"]
        .into_iter()
        .chain(names.iter().copied())
        .map(String::from)
        .collect();
    for_machine(&profile, IDENTITY).unwrap()
}

/// Readback rotary with a G54 offset, in degrees.
pub(super) fn offset_rotary(offset: f64) -> Option<ReadbackRotary> {
    Some(ReadbackRotary {
        work_offsets: BTreeMap::from([("G54".into(), offset)]),
        ..ReadbackRotary::default()
    })
}

#[test]
fn winding_summary_is_the_largest_machine_winding_over_every_configured_rotary() {
    let config = |[a, b, c]: [Option<f64>; 3]| MachineConfig {
        tcp: Some(TcpCodes::default()),
        rotary_a: a.and_then(offset_rotary),
        rotary_b: b.and_then(offset_rotary),
        rotary_c: c.and_then(offset_rotary),
        ..MachineConfig::default()
    };
    // Machine angles are work angles plus the G54 offset: C ends at
    // -620 - 100 = -720, two turns, where its work angle is under two.
    let mut summaries = Vec::new();
    let mut largest = Vec::new();
    for (names, offsets, source, expected) in [
        (
            &["B"][..],
            [None, Some(0.), None],
            "G1 B-450 F3600\nG1 B30",
            &[("b", 1.25)][..],
        ),
        (
            &["C"][..],
            [None, None, Some(-100.)],
            "G1 C-620 F3600\nG1 C0",
            &[("c", 2.)][..],
        ),
        (
            &["A", "C"][..],
            [Some(30.), None, Some(0.)],
            "G1 A60 C-540 F3600",
            &[("a", 0.25), ("c", 1.5)][..],
        ),
        (&[][..], [None; 3], "G1 X10 F100", &[][..]),
    ] {
        let machine: Box<dyn Kinematics> = if names.is_empty() {
            Box::new(Xyz::default())
        } else {
            table_rotaries(names)
        };
        let source = format!("G21 G90 G94\n{source}\nM2");
        let result = decode(&source, &config(offsets), machine.as_ref(), &[], None);
        assert!(
            result.findings.is_empty(),
            "{names:?}: {:?}",
            result.findings
        );
        assert!(!result.moves.is_empty(), "{names:?}");
        assert_eq!(
            result.winding_turns_by_axis,
            expected.iter().copied().collect::<BTreeMap<_, _>>(),
            "{names:?}"
        );
        summaries.push((names, result.winding_turns()));
        largest.push((
            names,
            expected.iter().map(|(_, turns)| *turns).fold(0., f64::max),
        ));
    }

    // Rotary machine angles are affine in progress in a TCP block too, so
    // its traced interior stays within the larger endpoint.
    let machine = table_rotaries(&["A", "C"]);
    let result = decode(
        "G21 G90 G93\nG43.4\nG1 X5 A-200 C500 F6\nM2",
        &config([Some(30.), None, Some(-100.)]),
        machine.as_ref(),
        &[],
        None,
    );
    let [motion] = result.moves.as_slice() else {
        panic!("unexpected moves: {:?}", result.findings)
    };
    assert_eq!(motion.interp, Interpolation::Tcp);
    near(result.winding_turns_by_axis["a"], 170. / 360.);
    near(result.winding_turns_by_axis["c"], 400. / 360.);
    summaries.push((&["TCP"][..], result.winding_turns()));
    largest.push((&["TCP"][..], result.winding_turns_by_axis["c"]));
    assert_eq!(summaries, largest);
    let offsets = [0., 0., 0., 30., 0., -100.];
    let machine_at = |joints: Joints| -> Joints { std::array::from_fn(|i| joints[i] + offsets[i]) };
    let trace = motion
        .tcp_trace(
            machine.as_ref(),
            machine_at(motion.from),
            machine_at(motion.to),
            &NEVER_CANCELED,
        )
        .unwrap();
    for (i, turns) in [(3, 170. / 360.), (5, 400. / 360.)] {
        let (low, high) = trace.ranges[i];
        near(low.0.abs().max(high.0.abs()) / 360., turns);
    }
}

#[test]
fn tool_axis_chooses_a_branch_inside_carriage_travel() {
    let mut profile = chipwise_tools::bundled_machines()
        .unwrap()
        .into_iter()
        .find(|profile| profile.name == "pm728vt")
        .unwrap();
    let a = profile.rotary_axes()[0].clone();
    let mut c = a.clone();
    c.name = "C".into();
    c.parallel_to = Some(LinearAxis::Z);
    profile.rotary = None;
    profile.axes = ["X", "Y", "Z", "A", "C"].map(String::from).to_vec();
    profile.rotaries = vec![c, a];
    profile.linear_motion = Some(LinearMotion {
        x: AxisMotion {
            max: Some(4.0),
            ..AxisMotion::default()
        },
        ..LinearMotion::default()
    });
    let machine = for_machine(&profile, IDENTITY).unwrap();
    let config = MachineConfig {
        tcp: Some(TcpCodes::default()),
        work_offsets: BTreeMap::from([("G54".into(), [2.0, 0.0, 0.0])]),
        rotary_a: Some(ReadbackRotary::default()),
        rotary_c: Some(ReadbackRotary::default()),
        ..MachineConfig::default()
    };
    let result = decode(
        "G21 G90 G94\nG43.5\nG1 X5 I0 J0.5 K0.8660254037844386 F60\nM2",
        &config,
        machine.as_ref(),
        &[],
        None,
    );
    assert!(
        result
            .findings
            .iter()
            .all(|finding| finding.severity != Severity::Error),
        "{:?}",
        result.findings
    );
    let motion = result.moves[0];
    // A+30 C0 would require machine X+7. This branch ends at machine X-3.
    near(motion.to[3], -30.0);
    near(motion.to[5].abs(), 180.0);
    near(motion.physical_joints(machine.as_ref(), 1.0)[0] + 2.0, -3.0);
}

#[test]
fn motion_findings_keep_known_physical_and_canonical_locations() {
    let mut motion = JointMove::new(MoveKind::Linear, [0.0; 6], [1.0; 6], 0.0, 1.0);
    motion.source = Some(MoveSource { span: 3, index: 8 });
    motion.line = 13;
    motion.semantic = Some(MoveSemantic::Link);
    assert!(motion.is_non_cutting());
    let finding = motion.finding(
        &Xyz::default(),
        0.5,
        "test",
        "message".into(),
        Severity::Error,
    );
    assert_eq!(finding.line, Some(13));
    assert_eq!(finding.source, motion.source);
}

#[test]
fn operation_indices_follow_exact_post_ranges_or_comment_order() {
    let source = "G21 G90 G94\r(OP 8: Approach)\r\nG0 X1\nG1 X2 F60 (MOVE: Link)\r(OP 3: Trim)\rG1 X3 (MOVE: Cut)\nM2";
    let config = MachineConfig::default();
    let machine = Xyz::default();
    let table = comment_operations(source);
    assert_eq!(
        table
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["Approach", "Trim"]
    );
    let fallback = decode(source, &config, &machine, &[], None);
    let moves = fallback
        .moves
        .iter()
        .map(|m| (m.line, m.op, m.semantic))
        .collect::<Vec<_>>();
    assert_eq!(
        moves,
        [
            (3, Some(0), None),
            (4, Some(0), Some(MoveSemantic::Link)),
            (6, Some(1), Some(MoveSemantic::Cut))
        ]
    );
    let ranges = [OperationLines {
        first: 4,
        last: 4,
        op: 9,
        planned_feed: None,
    }];
    let explicit = decode(source, &config, &machine, &ranges, None);
    let indices = explicit.moves.iter().map(|m| m.op).collect::<Vec<_>>();
    assert_eq!(indices, [None, Some(9), None]);
}

#[test]
fn diagnostic_lines_follow_subroutine_execution_without_reordering_moves() {
    let source = "O<step> sub\nG91 G95 G1 X1 F0.2\nO<step> endsub\nG90 G94 G0 X5\nO<step> call\nG90 G94 G0 X20\nO<step> call\nM2";
    let result = decode(
        source,
        &MachineConfig::default(),
        &Xyz::default(),
        &[],
        None,
    );
    assert_eq!(
        result
            .moves
            .iter()
            .map(|motion| motion.line)
            .collect::<Vec<_>>(),
        [4, 2, 6, 2]
    );
    let first_call = result.moves[1].t0;
    near(result.time_at_line(2), first_call);
    near(result.time_at_line(3), result.moves[0].t0);
    near(result.time_at_line(5), result.moves[2].t0);
    near(result.time_at_line(8), result.total);
    let findings: Vec<_> = result
        .findings
        .iter()
        .filter(|finding| finding.code == PER_REV_SPINDLE_UNKNOWN)
        .collect();
    assert!(!findings.is_empty(), "{:?}", result.findings);
    assert!(
        findings
            .iter()
            .all(|finding| finding.line == Some(2) && finding.t == first_call)
    );
}

#[test]
fn playback_segments_carry_move_type_feed_and_spindle_speed() {
    let machine = Xyz::with_joints(IDENTITY, names()).unwrap();
    let source = "G21 G90 G94 S8000 M3\nG0 Z5\n(CAM move: plunge)\nG1 Z0 F300\n\
                  G95 G1 X10 F0.05 (CAM move: cut)\nG94 G1 Z5 F1000\nM2";
    let result = decode(source, &MachineConfig::default(), &machine, &[], None);
    let json = serde_json::to_value(crate::playback::segments(
        &result.moves,
        &names().map(|j| j.name),
    ))
    .unwrap();
    let moves = json["moves"].as_array().unwrap();
    let names: Vec<_> = json["move"]
        .as_array()
        .unwrap()
        .iter()
        .map(|code| {
            usize::try_from(code.as_i64().unwrap())
                .ok()
                .map(|k| moves[k].as_str().unwrap())
        })
        .collect();
    assert_eq!(names, [Some("rapid"), Some("plunge"), Some("cut"), None]);
    assert_eq!(json["feed"], serde_json::json!([0.0, 300.0, 400.0, 1000.0]));
    assert_eq!(
        json["rpm"],
        serde_json::json!([8000.0, 8000.0, 8000.0, 8000.0])
    );
}

#[test]
fn tcp_blend_bounds_both_legs_but_never_a_turn_or_a_rapid() {
    let machine = pm728();
    let config = MachineConfig {
        tcp: Some(TcpCodes::default()),
        rotary_a: Some(ReadbackRotary::default()),
        ..MachineConfig::default()
    };
    let run = |last: &str| {
        decode(
            &format!("G21 G90 G94\nG43.4\nG64 P0.015 Q0\nG1 X1 F100\nG61\n{last}\nM2"),
            &config,
            machine.as_ref(),
            &[],
            None,
        )
    };
    let locked = run("G1 Y1");
    assert_eq!(locked.moves.len(), 2, "{:?}", locked.findings);
    for leg in &locked.moves {
        assert_eq!(leg.interp, Interpolation::Tcp);
        near(leg.blend_mm, 0.015);
    }
    // G61 takes effect at the next corner. Its incoming leg still
    // carries the preceding allowance.
    for last in ["G1 Y1 A15", "G1 Y1 A360", "G0 Y1"] {
        let result = run(last);
        assert!(
            result.findings.iter().any(|f| f.code == "unbounded_blend"),
            "{last}: {:?}",
            result.findings
        );
    }
}
