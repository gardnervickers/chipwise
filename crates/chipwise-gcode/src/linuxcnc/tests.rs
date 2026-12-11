use super::*;

#[test]
fn vertical_rigid_tapping_returns_to_the_entry_with_synchronized_feed() {
    let program = interpret(
        "G20 G90 G97\nM3 S500\nG0 X1 Y2 Z0.1\nG33.1 Z-0.4 K0.05\nG0 Z0.2\nM2",
        &MachineConfig::default(),
    );
    assert!(program.program_ended, "{:?}", program.diagnostics);
    let moves: Vec<_> = program.segments.iter().filter(|s| s.is_feed()).collect();
    assert_eq!(moves.len(), 2);
    assert_eq!(moves[0].cycle.as_deref(), Some("G33.1"));
    assert_eq!(moves[0].spindle_direction, SpindleDirection::Cw);
    assert_eq!(moves[1].spindle_direction, SpindleDirection::Ccw);
    assert_eq!(moves[0].end_work, moves[1].start_work);
    assert_eq!(moves[0].start_work, moves[1].end_work);
    assert!((moves[0].feed_mm_min.unwrap() - 635.0).abs() < 1e-10);
    assert_eq!(moves[0].feed_mm_min, moves[1].feed_mm_min);
    assert_eq!(program.diagnostics[0].code, "tapping_reversal_overtravel");
    for invalid in [
        "G33.1 Z-2",
        "G33.1 Z1 K1",
        "G33.1 X2 Z-1 K1",
        "G33.1 Z-1 K0",
    ] {
        let program = interpret(&format!("M3 S500\n{invalid}"), &MachineConfig::default());
        assert!(program.segments.is_empty(), "{invalid}");
        assert_eq!(
            program.diagnostics[0].severity,
            Severity::Error,
            "{invalid}"
        );
    }
}
use std::f64::consts::{FRAC_PI_2, TAU};

fn program(source: &str) -> InterpretedProgram {
    let report = interpret(source, &MachineConfig::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    report
}

fn near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
}

#[test]
fn g5_cubic_preserves_commanded_geometry_and_continuation() {
    let report = program(
        "G17 G90 G90.1 G94\nM3 S1000\nG0 X2 Y3 Z5\nG5 X8 Y3 I0 J4 P0 Q4 F60\nG5 X14 Y3 P-2 Q0\nM2",
    );
    let [_, first, second] = report.segments.as_slice() else {
        panic!("Expected a rapid and two cubic feeds");
    };
    let spline = first.spline.unwrap();
    assert_eq!(
        spline.controls_work,
        [
            [2.0, 3.0, 5.0],
            [2.0, 7.0, 5.0],
            [8.0, 7.0, 5.0],
            [8.0, 3.0, 5.0]
        ]
    );
    assert_eq!(spline.point(0.5), [5.0, 6.0, 5.0]);
    assert_eq!(spline.range(1).1, (6.0, 0.5));
    assert!(spline.length() > 6.0);
    assert_eq!(second.spline.unwrap().controls_work[1], [8.0, -1.0, 5.0]);
    assert!(report.totals.estimated_seconds > 12.0);

    let findings = crate::check::check(
        &report,
        &Limits {
            travel_max: Some([20.0, 5.5, 10.0]),
            ..Limits::default()
        },
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding.line == Some(4) && finding.xyz == Some([5.0, 6.0, 5.0]))
    );
}

#[test]
fn g5_rejects_unsupported_modal_context_or_missing_words() {
    for block in [
        "G18 G5 X8 I0 J4 P0 Q4",
        "G5 X8 I0 J4 P0 Q4 Z0",
        "G5 X8 I0 J4 Q4",
        "G5 X8 I0 P0 Q4",
        "G5 X8 P0 Q4",
        "G95 G5 X8 I0 J4 P0 Q4",
        "G64 G5 X8 I0 J4 P0 Q4",
        "G5.2 X8",
    ] {
        let report = interpret(
            &format!("G17 G90 G94 F60\n{block}"),
            &MachineConfig::default(),
        );
        assert!(report.segments.is_empty(), "{block}");
        assert_eq!(report.diagnostics[0].severity, Severity::Error, "{block}");
    }
}

#[test]
fn units_and_feed_follow_linuxcnc_block_order() {
    let report = program("N10 G20 G0 X1 Z.25 F10\n N20 g1 y - . 5\nN30 F 1 0 X 2\n G21 G1 Y0\nM30");
    assert_eq!(report.segments[0].end_machine, [25.4, 0.0, 6.35]);
    assert_eq!(report.segments[1].end_work, [25.4, -12.7, 6.35]);
    assert_eq!(report.segments[1].feed_mm_min, Some(10.0));
    assert_eq!(report.segments[2].feed_mm_min, Some(254.0));
    assert_eq!(report.segments[3].feed_mm_min, Some(254.0));
    assert_eq!(report.segments[3].line, 4);
    assert!(report.program_ended);
}

#[test]
fn checks_the_linuxcnc_preamble_and_matches_assumed_m6_reset_points() {
    let source = "G92.1\nG97\nT1 M6\nG43 H1\nG0 X1 Z5\nT2 M6\nG43 H2\nG0 X3 Z4\nM2\n";
    let mut machine = MachineConfig {
        tool_change_xyz_by_line: BTreeMap::from([(3, [0.0, 0.0, 5.0]), (6, [-5.0, 0.0, 4.0])]),
        ..MachineConfig::default()
    };
    let planned: PlannedProgram = serde_json::from_value(serde_json::json!({
        "schema":PLANNED_SCHEMA,
        "tool_changes":[
            {"before_motion":0,"tool":1,"position_after_work":[0,0,5]},
            {"before_motion":1,"tool":2,"position_after_work":[-5,0,4]},
        ],
        "motions":[
            {"kind":"rapid","end":[1,0,5],"tool":1},
            {"kind":"rapid","end":[3,0,4],"tool":2},
        ],
    }))
    .unwrap();
    let report = crate::verify(
        source,
        &machine,
        &Limits::default(),
        Some(&planned),
        &Tolerances::default(),
    );
    assert!(report.findings.unwrap().is_empty());
    assert_eq!(report.program.segments[1].start_work, [-5.0, 0.0, 4.0]);
    assert!(report.comparison.unwrap().matches);

    machine.tool_change_xyz_by_line.remove(&6);
    let report = crate::verify(
        source,
        &machine,
        &Limits::default(),
        Some(&planned),
        &Tolerances::default(),
    );
    assert!(!report.comparison.unwrap().matches);
}

#[test]
fn tool_change_retract_checks_incremental_z_and_keeps_the_m6_endpoint() {
    let source = "G91 G28 Z0\nG90\nT1\nM6\nG43 H1\nG0 X1 Z5\nM2\n";
    let mut machine = MachineConfig {
        initial_machine_xyz: [0., 0., 5.],
        g28: [19., 20., 25.],
        tool_change_xyz_by_line: BTreeMap::from([(4, [0., 0., 5.])]),
        tool_change_retract_lines: [1].into(),
        ..MachineConfig::default()
    };
    let nominal = interpret(source, &machine);
    assert!(nominal.diagnostics.is_empty());
    assert_eq!(nominal.segments.len(), 1);
    assert_eq!(nominal.segments[0].start_machine, [0., 0., 5.]);
    assert_eq!(nominal.segments[0].end_machine, [1., 0., 5.]);

    let invalid = interpret(&source.replace("G28 Z0", "G28 X0"), &machine);
    assert_eq!(invalid.diagnostics[0].code, "invalid_block");
    assert_eq!(invalid.diagnostics[0].line, Some(1));

    machine.tool_change_retract_lines.clear();
    let physical = interpret(source, &machine);
    assert!(physical.diagnostics.is_empty());
    assert_eq!(physical.segments.len(), 2);
    assert_eq!(physical.segments[0].end_machine, [0., 0., 25.]);
}

#[test]
fn inverse_time_uses_helical_length_and_requires_f_on_each_feed() {
    let report = interpret(
        "G0 X5 Z2\nG93 G3 I-5 J0 Z-3 P2 F2\nG1 Z-4\nM30",
        &MachineConfig::default(),
    );
    let segment = &report.segments[1];
    let arc = segment.arc.as_ref().unwrap();
    assert_eq!(arc.center_work, [0.0, 0.0, 2.0]);
    assert_eq!(arc.turns, 2);
    near(arc.sweep_radians, 2.0 * TAU);
    near(
        segment.feed_mm_min.unwrap(),
        2.0 * chipwise_trig::hypot(2.0 * TAU * 5.0, 5.0),
    );
    near(
        report.totals.estimated_seconds,
        30.0 + 60.0 * chipwise_trig::hypot(5.0_f64, 2.0) / 3000.0,
    );
    assert_eq!(report.diagnostics[0].line, Some(3));
    assert!(!report.program_ended);
}

#[test]
fn arcs_use_active_plane_and_center_mode() {
    let report = program(concat!(
        "G18 G90.1 G0 X0 Y1 Z5\n",
        "G3 X5 Y3 Z0 I0 K0 F100\n",
        "G19 G91.1 G0 X0 Y5 Z0\n",
        "G3 Y0 Z5 J-5\n",
        "G17 G0 X5 Y0\n",
        "G2 X0 Y5 R-5\nM2",
    ));
    let arcs: Vec<_> = report
        .segments
        .iter()
        .filter_map(|segment| segment.arc.as_ref())
        .collect();
    assert_eq!(arcs[0].plane, Plane::Zx);
    assert_eq!(arcs[0].center_work, [0.0, 1.0, 0.0]);
    near(arcs[0].sweep_radians, FRAC_PI_2);
    assert_eq!(arcs[1].plane, Plane::Yz);
    near(arcs[1].sweep_radians, FRAC_PI_2);
    near(arcs[2].sweep_radians, -3.0 * FRAC_PI_2);
}

#[test]
fn work_z_range_of_xy_helix() {
    let report = program("G17 G0 X5 Z8\nG2 X0 Y5 Z-3 I-5 P2 F100\nM2");
    assert_eq!(report.segments[1].work_z_range(), (-3.0, 8.0));
}

#[test]
fn work_z_range_of_zx_and_yz_arcs_in_both_directions() {
    // Both radii are 5 mm, with the circle centered at work Z10. The short
    // sweeps within one quadrant reach neither Z extreme. The long sweeps
    // reaching the opposite side of the circle pass both Z extremes.
    for (plane, axis, center, forward) in [("G18", 'X', "I20", "G3"), ("G19", 'Y', "J20", "G2")] {
        let reverse = if forward == "G2" { "G3" } else { "G2" };
        for (motion, start, end, expected) in [
            (forward, (23, 14), (24, 13), (13.0, 14.0)),
            (reverse, (24, 13), (23, 14), (13.0, 14.0)),
            (reverse, (23, 14), (24, 13), (5.0, 15.0)),
            (forward, (24, 13), (23, 14), (5.0, 15.0)),
            (reverse, (23, 14), (17, 14), (14.0, 15.0)),
            (forward, (23, 14), (17, 14), (5.0, 14.0)),
        ] {
            let (start_axis, start_z) = start;
            let (end_axis, end_z) = end;
            let source = format!(
                "{plane} G90.1 G0 {axis}{start_axis} Z{start_z}\n\
                 {motion} {axis}{end_axis} Z{end_z} {center} K10 F100\nM2"
            );
            let range = program(&source).segments[1].work_z_range();
            assert_eq!(range, expected, "{source}");
        }
    }
}

#[test]
fn work_z_range_of_full_circle_and_multi_turn_non_xy_helix() {
    let circle = program("G18 G90.1 G0 X23 Z14\nG2 I20 K10 F100\nM2");
    assert_eq!(circle.segments[1].work_z_range(), (5.0, 15.0));

    let helix = program("G19 G90.1 G0 X7 Y23 Z14\nG3 X-3 Y24 Z13 J20 K10 P2 F100\nM2");
    assert_eq!(helix.segments[1].work_z_range(), (5.0, 15.0));
}

#[test]
fn work_z_range_of_cubic_includes_the_interior_extreme() {
    let mut report = program("G17 G0 Z1\nG5 X1 I0 J1 P0 Q1 F100\nM2");
    let segment = &mut report.segments[1];
    let controls = &mut segment.spline.as_mut().unwrap().controls_work;
    controls[1][2] = 5.0;
    controls[2][2] = 5.0;
    assert_eq!(segment.work_z_range(), (1.0, 4.0));
}

#[test]
fn pecks_return_to_r_then_use_selected_final_clearance() {
    let report = program(concat!(
        "G0 Z12\n",
        "G98 G83 X3 Z-6 R2 Q3 F100\n",
        "G99 X4\n",
        "G98 X5\n",
        "G80\nM30",
    ));
    let first: Vec<_> = report
        .segments
        .iter()
        .filter(|segment| segment.line == 2)
        .collect();
    assert_eq!(
        first
            .iter()
            .filter(|segment| segment.is_feed())
            .map(|segment| segment.end_work[2])
            .collect::<Vec<_>>(),
        [-1.0, -4.0, -6.0]
    );
    assert_eq!(first[3].end_work[2], 2.0);
    near(first[4].end_work[2], -0.746);
    assert_eq!(first.last().unwrap().end_work, [3.0, 0.0, 12.0]);
    assert_eq!(
        report
            .segments
            .iter()
            .rev()
            .find(|segment| segment.line == 3)
            .unwrap()
            .end_work,
        [4.0, 0.0, 2.0]
    );
    assert_eq!(
        report
            .segments
            .iter()
            .find(|segment| segment.line == 4)
            .unwrap()
            .end_work,
        [5.0, 0.0, 12.0]
    );
}

#[test]
fn incremental_cycle_repeats_and_sticky_depth_use_the_initial_plane() {
    let report = program("G0 Z12\nG91 G99 G81 X3 Z-6 R-2 L2 F100\nX3\nG80 M30");
    let feeds: Vec<_> = report
        .segments
        .iter()
        .filter(|segment| segment.is_feed())
        .map(|segment| segment.end_work)
        .collect();
    assert_eq!(feeds, [[3.0, 0.0, 4.0], [6.0, 0.0, 4.0], [9.0, 0.0, 4.0]]);
    assert_eq!(report.segments.last().unwrap().end_work, [9.0, 0.0, 10.0]);
}

#[test]
fn tapping_boring_and_chip_break_emit_distinct_motions() {
    let report = program(concat!(
        "S400 M3\nG0 Z12\n",
        "G98 G84 X2 Z-5 R2 P.25 F100\n",
        "G85 X4 Z-5 R2\n",
        "G89 X6 Z-5 R2 P.125\n",
        "G73 X8 Z-5 R2 Q3\nG80\nM30",
    ));
    let line = |number: usize| {
        report
            .segments
            .iter()
            .filter(move |segment| segment.line == number)
    };
    let tap: Vec<_> = line(3).filter(|segment| segment.is_feed()).collect();
    assert_eq!(tap[0].spindle_direction, SpindleDirection::Cw);
    assert_eq!(tap[1].spindle_direction, SpindleDirection::Ccw);
    assert_eq!(tap[1].end_work, [2.0, 0.0, 12.0]);
    assert_eq!(
        line(3).find_map(|segment| segment.dwell_seconds),
        Some(0.25)
    );
    let tap_transitions: Vec<_> = report
        .events
        .iter()
        .filter(|event| event.line == 3)
        .filter_map(|event| event.spindle_direction)
        .collect();
    assert_eq!(
        tap_transitions,
        [
            SpindleDirection::Off,
            SpindleDirection::Ccw,
            SpindleDirection::Off,
            SpindleDirection::Cw,
        ]
    );
    assert_eq!(
        line(4).rfind(|segment| segment.is_feed()).unwrap().end_work[2],
        2.0
    );
    assert_eq!(
        line(5).rfind(|segment| segment.is_feed()).unwrap().end_work[2],
        12.0
    );
    assert_eq!(
        line(5).find_map(|segment| segment.dwell_seconds),
        Some(0.125)
    );
    near(line(6).nth(3).unwrap().end_work[2], -0.746);
}

#[test]
fn work_and_tool_offsets_preserve_physical_position_and_home_axes() {
    let machine = MachineConfig {
        g28: [9.0, 8.0, 90.0],
        work_offsets: BTreeMap::from([("G54".into(), [100.0, 50.0, -20.0])]),
        tools: BTreeMap::from([
            (
                1,
                Tool {
                    length_mm: 12.0,
                    diameter_mm: 4.0,
                },
            ),
            (
                2,
                Tool {
                    length_mm: 30.0,
                    diameter_mm: 2.0,
                },
            ),
        ]),
        ..MachineConfig::default()
    };
    let report = interpret(
        concat!(
            "G0 Z8 X0 Y0 G43 H1 M3 S200 M6 T1\n",
            "G53 Z40\n",
            "G91 G28 Z0\n",
            "T2 M6 G0 Z-1\n",
            "G43 G90 G0 Z0\n",
            "G49 G0 Z0\nM30",
        ),
        &machine,
    );
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    assert_eq!(report.segments[0].end_machine, [100.0, 50.0, 0.0]);
    assert_eq!(report.segments[0].spindle_direction, SpindleDirection::Cw);
    assert_eq!(report.segments[1].end_machine, [100.0, 50.0, 40.0]);
    assert_eq!(report.segments[1].end_work, [0.0, 0.0, 48.0]);
    assert_eq!(report.segments[2].end_machine, [100.0, 50.0, 90.0]);
    assert_eq!(report.segments[3].tool, Some(2));
    assert_eq!(report.segments[3].tool_length_offset.unwrap().h, 1);
    assert_eq!(report.segments[3].spindle_direction, SpindleDirection::Off);
    assert_eq!(report.segments[4].tool_length_offset.unwrap().h, 2);
    assert_eq!(report.segments[4].end_machine, [100.0, 50.0, 10.0]);
    assert_eq!(report.segments[5].end_machine, [100.0, 50.0, -20.0]);
}

#[test]
fn local_subroutines_preserve_executed_order_and_source_lines() {
    let report = program(
        "%\r\nO<Pass> sub\r G91 G0 X1 (MSG, In sub)\nO<pass> endsub\r\n /O<pass> CALL\n O<pass> call\n %\n garbage ignored",
    );
    assert_eq!(report.segments.len(), 2);
    assert_eq!(report.segments[0].line, 3);
    assert_eq!(report.segments[1].line, 3);
    assert_eq!(report.segments[1].end_work[0], 2.0);
    assert_eq!(report.events[0].message.as_deref(), Some("In sub"));
    assert!(!report.program_ended);
}

#[test]
fn malformed_block_leaves_only_previously_executed_motion() {
    let report = interpret(
        "G0 X2\nM3 S300 G2 X20 I2 F100 (MSG, rejected)\nG0 X100\nM30",
        &MachineConfig::default(),
    );
    assert_eq!(report.segments.len(), 1);
    assert!(report.events.is_empty());
    assert_eq!(report.diagnostics[0].code, "arc_radius_mismatch");
    assert_eq!(report.diagnostics[0].xyz, Some([2.0, 0.0, 0.0]));
    assert_eq!(report.diagnostics[0].line, Some(2));
    assert!(!report.program_ended);
}

#[test]
fn oversized_cycle_and_coordinate_are_reported() {
    let oversized_cycle = interpret(
        "G83 X2 Z-100 R0 Q.00000000001 F100\nM30",
        &MachineConfig::default(),
    );
    assert_eq!(oversized_cycle.diagnostics[0].code, "expansion_limit");
    let source = format!("G20\nG0 X1{}\nM30", "0".repeat(308));
    let overflow = interpret(&source, &MachineConfig::default());
    assert_eq!(overflow.diagnostics[0].code, "numeric_out_of_range");
}
#[test]
fn xyza_preserves_multi_turn_commands_and_rotary_arc_feed() {
    let machine = MachineConfig {
        rotary_a: Some(RotaryAxis {
            rapid_rate_deg_min: 720.0,
            ..Default::default()
        }),
        ..Default::default()
    };
    let program = interpret(
        "G20 G90 G17\nT7 M6\nG43 H7\nG0 A360\nG1 A720 F180\nG1 X1 A900 F2\nG93 G3 X0 Y1 Z1 I-1 A1440 F30\nG1 A1800 F60\nG91 G94 G0 A-360\nM30",
        &machine,
    );
    assert!(program.diagnostics.is_empty(), "{:?}", program.diagnostics);
    let segments = &program.segments;
    assert_eq!(segments.len(), 6);
    assert_eq!((segments[0].start_a, segments[0].end_a), (0.0, 360.0));
    assert_eq!(segments[1].feed_deg_min, Some(180.0));
    assert_eq!(segments[1].feed_mm_min, None);
    assert_eq!(segments[2].feed_mm_min, Some(50.8));
    assert_eq!(segments[2].feed_deg_min, None);
    assert_eq!(segments[3].line, 7);
    assert_eq!(segments[3].tool, Some(7));
    assert_eq!(segments[3].inverse_time, Some(30.0));
    assert_eq!(
        segments[3].arc.as_ref().unwrap().sweep_radians,
        std::f64::consts::FRAC_PI_2
    );
    assert_eq!((segments[3].start_a, segments[3].end_a), (900.0, 1440.0));
    assert_eq!(segments[4].inverse_time, Some(60.0));
    assert_eq!((segments[5].start_a, segments[5].end_a), (1800.0, 1440.0));
    assert_eq!(program.totals.estimated_seconds, 213.0);
    let rotary = program.totals.rotary_a.unwrap();
    assert_eq!(rotary.net_turns, 4.0);
    assert_eq!(rotary.travel_deg, 2160.0);
}

#[test]
fn rotary_motion_reports_invalid_blocks_and_checks_machine_a_limits() {
    let machine = MachineConfig {
        rotary_a: Some(RotaryAxis {
            initial_deg: 100.0,
            work_offsets: [("G54".into(), 100.0)].into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let limits = Limits {
        a_max_deg: Some(450.0),
        ..Default::default()
    };
    let report = crate::verify(
        "G0 A360\nM30",
        &machine,
        &limits,
        None,
        &Tolerances::default(),
    );
    let segment = &report.program.segments[0];
    assert_eq!((segment.start_a, segment.end_a), (0.0, 360.0));
    assert_eq!(
        (segment.start_machine_a, segment.end_machine_a),
        (100.0, 460.0)
    );
    let findings = report.findings.unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].code, "a_travel_exceeded");
    assert_eq!(findings[0].line, Some(1));

    for (block, code) in [
        ("G93 G1 A10", "invalid_block"),
        ("G93 G1 A10 F0", "feed_zero"),
        ("G81 A10 Z-5 R0", "invalid_block"),
        ("G0 B10", "unsupported_word"),
    ] {
        let program = interpret(&format!("G0 A360\n{block}\nM30"), &machine);
        assert_eq!(program.segments.len(), 1);
        assert_eq!(program.diagnostics[0].line, Some(2));
        assert_eq!(program.diagnostics[0].code, code, "{block}");
    }
}

#[test]
fn tcp_reframes_the_tool_tip_before_modal_lines_and_arcs() {
    let machine = MachineConfig {
        rotary_a: Some(RotaryAxis::default()),
        rotary_c: Some(RotaryAxis::default()),
        tcp: Some(TcpCodes::default()),
        ..Default::default()
    };
    let source = "G21 G90 G17\nT7 M6\nG0 X2 Y3 Z10 A30 C90\n\
        G43.4 H7 G1 X9 F100\nG91 G93 G1 Y2 C180 F30\n\
        G90 G94 G3 X8 Y16 I-1 C450 F40\nG43.5\n\
        G1 X10 F100\nG49 G1 Y0\nM30";
    let program = interpret_with_tcp_frames(source, &machine, |xyz, abc, entering, tool| {
        assert_eq!(abc[0], 30.);
        assert_eq!(abc[1], 0.);
        assert_eq!(abc[2], if entering { 90. } else { 450. });
        assert_eq!(tool, Some(7));
        let sign = if entering { 1. } else { -1. };
        Ok([xyz[0] + 5. * sign, xyz[1] + 10. * sign, xyz[2]])
    });
    assert!(program.diagnostics.is_empty(), "{:?}", program.diagnostics);
    let moves = &program.segments;
    assert_eq!(moves.len(), 6);
    assert_eq!(moves[0].interpolation, Interpolation::Joint);
    assert_eq!(moves[1].interpolation, Interpolation::Tcp);
    assert_eq!(moves[1].start_work, [7., 13., 10.]);
    assert_eq!(moves[1].end_work, [9., 13., 10.]);
    assert_eq!(moves[2].end_work, [9., 15., 10.]);
    assert_eq!(moves[2].end_rotary(), [30., 0., 270.]);
    assert_eq!(moves[2].inverse_time, Some(30.));
    let arc = moves[3].arc.as_ref().unwrap();
    assert_eq!(arc.center_work, [8., 15., 10.]);
    assert_eq!(arc.sweep_radians, std::f64::consts::FRAC_PI_2);
    assert_eq!(moves[3].end_rotary(), [30., 0., 450.]);
    assert_eq!(moves[4].interpolation, Interpolation::Tcp);
    assert_eq!(moves[4].start_work, [8., 16., 10.]);
    assert_eq!(moves[5].interpolation, Interpolation::Joint);
    assert_eq!(moves[5].start_work, [5., 6., 10.]);
    assert_eq!(moves[5].end_work, [5., 0., 10.]);

    let nominal = interpret(source, &machine);
    assert_eq!(nominal.segments.len(), 1);
    assert_eq!(nominal.diagnostics[0].line, Some(4));
    assert_eq!(nominal.diagnostics[0].code, "tcp_requires_kinematics");
    let bounds = Limits {
        travel_min: Some([0.; 3]),
        c_max_deg: Some(400.),
        ..Default::default()
    };
    let findings = crate::check::check(&program, &bounds);
    assert!(
        findings
            .iter()
            .any(|finding| finding.code == "tcp_xyz_limits_require_ik")
    );
    assert!(
        findings
            .iter()
            .any(|finding| { finding.code == "c_travel_exceeded" && finding.line == Some(6) })
    );
}

#[test]
fn configurable_tcp_codes_and_bc_offsets_are_independent() {
    let machine = MachineConfig {
        rotary_b: Some(RotaryAxis {
            initial_deg: 100.,
            work_offsets: [("G54".into(), 100.)].into(),
            ..Default::default()
        }),
        rotary_c: Some(RotaryAxis::default()),
        tcp: Some(TcpCodes {
            on: vec![435],
            off: vec![491],
        }),
        ..Default::default()
    };
    let source = "G90 G94\nG43.5\nG1 B30 C40 F50\nG49.1\nG0 C450\nM30";
    let program = interpret_with_tcp_frames(source, &machine, |xyz, _, _, _| Ok(xyz));
    assert!(program.diagnostics.is_empty(), "{:?}", program.diagnostics);
    let moves = &program.segments;
    assert_eq!(moves[0].interpolation, Interpolation::Tcp);
    assert_eq!(moves[0].end_rotary(), [0., 30., 40.]);
    assert_eq!(moves[0].end_machine_rotary(), [0., 130., 40.]);
    assert_eq!(moves[0].feed_deg_min, Some(50.));
    assert_eq!(moves[1].interpolation, Interpolation::Joint);
    assert_eq!(moves[1].end_rotary(), [0., 30., 450.]);
    assert_eq!(program.totals.rotary_b.unwrap().travel_deg, 30.);
    assert_eq!(program.totals.rotary_c.unwrap().travel_deg, 450.);
    let seconds = 60. + 60. * 410. / 360.;
    assert!((program.totals.estimated_seconds - seconds).abs() < 1e-12);

    let mut wrapped = machine.clone();
    wrapped.rotary_c.as_mut().unwrap().wrapped = true;
    // A wrapped address turns the way its sign and the shorter way agree,
    // and the interpreter keeps the unwrapped angle.
    let result = interpret("G90 G0 C-10\nG0 C20\nG0 C-350\nM30", &wrapped);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    let ends: Vec<f64> = result.segments.iter().map(|s| s.end_rotary()[2]).collect();
    assert_eq!(ends, [-10., 20., 10.]);
    // C350 from zero is ten degrees back the shorter way but forward by its
    // sign: the controllers disagree, so it is refused.
    let result = interpret("G90 G0 C350\nM30", &wrapped);
    assert_eq!(result.diagnostics[0].code, "ambiguous_wrapped_rotary");
    assert!(result.segments.is_empty());

    let mut bad = machine;
    bad.tcp.as_mut().unwrap().off = vec![10];
    let result = interpret("G1 X1 F100", &bad);
    assert_eq!(result.diagnostics[0].code, "invalid_machine_config");
    assert!(result.segments.is_empty());
}

#[test]
fn g435_vectors_are_normalized_and_seed_following_rotary_targets() {
    let machine = MachineConfig {
        work_offsets: [("G54".into(), [3., 4., 5.])].into(),
        tools: [(
            4,
            Tool {
                length_mm: 41.,
                diameter_mm: 6.,
            },
        )]
        .into(),
        rotary_a: Some(RotaryAxis {
            initial_deg: 10.,
            work_offsets: [("G54".into(), 10.)].into(),
            ..Default::default()
        }),
        tcp: Some(TcpCodes::default()),
        ..Default::default()
    };
    let program = interpret_with_tcp_kinematics(
        "G21 G90\nT4 M6\nG0 X1 Y2 Z20 A350\n\
         G43.5 G1 X5 I0 J3 K4 F100\nG1 X7\nG91 J4 K3\n\
         G90 G43.4 G1 X8 A400\nG43.5 G1 X9 A410\nG49 G0 X10\nM30",
        &machine,
        |xyz, _, _, _| Ok(xyz),
        |tip, axis, near, offsets, carriage_offsets, tool| {
            assert_eq!(tool, Some(4));
            assert_eq!(offsets, [10., 0., 0.]);
            assert_eq!(carriage_offsets, [3., 4., 46.]);
            assert_eq!(tip[1..], [2., 20.]);
            let (expected_axis, expected_near, chosen) = if tip[0] == 5. {
                ([0., 0.6, 0.8], 350., 370.)
            } else {
                assert_eq!(tip[0], 7.);
                ([0., 0.8, 0.6], 370., 400.)
            };
            for (actual, expected) in axis.into_iter().zip(expected_axis) {
                assert!((actual - expected).abs() < 1e-14);
            }
            assert_eq!(near, [expected_near, 0., 0.]);
            Ok([chosen, 0., 0.])
        },
    );
    assert!(program.diagnostics.is_empty(), "{:?}", program.diagnostics);
    let moves = &program.segments;
    assert_eq!(moves.len(), 7);
    assert_eq!(moves[1].interpolation, Interpolation::Tcp);
    assert_eq!(moves[1].tool_axis, Some([0., 0.6, 0.8]));
    assert_eq!(moves[1].start_rotary(), [350., 0., 0.]);
    assert_eq!(moves[1].end_machine_rotary(), [380., 0., 0.]);
    assert_eq!(moves[2].end_rotary(), [370., 0., 0.]);
    assert_eq!(moves[2].tool_axis, None);
    assert_eq!(moves[3].start_work, moves[3].end_work);
    assert_eq!(moves[3].end_rotary(), [400., 0., 0.]);
    assert_eq!(moves[5].end_rotary(), [410., 0., 0.]);
    assert_eq!(moves[6].start_rotary(), [410., 0., 0.]);
    assert_eq!(moves[6].interpolation, Interpolation::Joint);
}

#[test]
fn g435_rejects_zero_conflicting_and_unresolved_vectors() {
    let machine = MachineConfig {
        rotary_c: Some(RotaryAxis::default()),
        tcp: Some(TcpCodes::default()),
        ..Default::default()
    };
    for (line, code) in [
        ("G43.5 G0 X5 I0 J0", "invalid_tool_axis"),
        ("G43.5 G0 X5 I1 C20", "invalid_block"),
        ("G43.5 G0 X5 I1", "tcp_axis_unreachable"),
        ("G43.4 G0 X5 I1", "invalid_block"),
    ] {
        let program = interpret_with_tcp_kinematics(
            &format!("G0 Z10\n{line}\nM30"),
            &machine,
            |xyz, _, _, _| Ok(xyz),
            |_, _, _, _, _, _| Err("out of orientation workspace".into()),
        );
        assert_eq!(program.segments.len(), 1);
        assert_eq!(program.diagnostics[0].line, Some(2));
        assert_eq!(program.diagnostics[0].code, code, "{line}");
    }
    let no_solver = interpret_with_tcp_frames("G43.5 G0 I1\nM30", &machine, |xyz, _, _, _| Ok(xyz));
    assert_eq!(no_solver.diagnostics[0].code, "tcp_orientation_requires_ik");
}

#[test]
fn g95_uses_current_spindle_rpm_and_preserves_feed_without_it() {
    let program = interpret(
        "G20 G90\nT7 M6\nG95 M3 S1200 G1 X1 F.005\nS600 X2\n\
         G95 G1 X3 F.005 M5\nG94 G1 X4 F10\nM30",
        &MachineConfig::default(),
    );
    assert!(program.program_ended);
    assert_eq!(program.segments.len(), 4);
    assert_eq!(program.segments[0].spindle_rpm, 1200.);
    assert_eq!(program.segments[0].feed_per_rev, Some(0.127));
    assert_eq!(program.segments[0].feed_mm_min, Some(152.4));
    assert_eq!(program.segments[1].spindle_rpm, 600.);
    assert_eq!(program.segments[1].feed_mm_min, Some(76.2));
    assert_eq!(program.segments[2].spindle_direction, SpindleDirection::Off);
    assert_eq!(program.segments[2].spindle_rpm, 600.);
    assert_eq!(program.segments[2].feed_per_rev, Some(0.127));
    assert_eq!(program.segments[2].feed_mm_min, None);
    assert_eq!(program.diagnostics.len(), 1);
    assert_eq!(program.diagnostics[0].severity, Severity::Warning);
    assert_eq!(program.diagnostics[0].code, "feed_per_rev_missing_spindle");
    assert_eq!(program.diagnostics[0].line, Some(5));
    assert_eq!(program.segments[3].feed_per_rev, None);
    assert_eq!(program.segments[3].feed_mm_min, Some(254.));

    let cycle = interpret(
        "M3 S600\nG95 F.2\nG0 Z3\nG81 Z-2 R1\nM30",
        &MachineConfig::default(),
    );
    let cut = cycle
        .segments
        .iter()
        .find(|segment| segment.is_feed())
        .unwrap();
    assert_eq!(cut.feed_per_rev, Some(0.2));
    assert_eq!(cut.feed_mm_min, Some(120.0));
}

#[test]
fn exact_move_comment_tags_are_one_shot_and_preserve_active_messages() {
    let program = interpret(
        "(CAM MOVE Lead-in)\r\nG0 X1 (MSG, approaching)\r\
         G1 X2 F100 ; semantic=cut\n(OP 1: Ramp)\r\nG1 X3\r\
         (Plunge)\rM8\rG1 X4\rG0 X5 (Move Type=Retract) (ordinary text)\rM30",
        &MachineConfig::default(),
    );
    assert!(program.diagnostics.is_empty(), "{:?}", program.diagnostics);
    assert_eq!(
        program
            .segments
            .iter()
            .map(|segment| (segment.line, segment.semantic))
            .collect::<Vec<_>>(),
        [
            (2, Some(MoveSemantic::Lead)),
            (3, Some(MoveSemantic::Cut)),
            (5, None),
            (8, None),
            (9, Some(MoveSemantic::Retract))
        ]
    );
    assert_eq!(program.events[0].message.as_deref(), Some("approaching"));
}

fn checked_wear_source(source: &str) -> String {
    let (before, entry) = source.split_once("G41 D7").unwrap();
    let line = before.lines().count() + 2;
    let guard = wear_guard_blocks(7, line, false, 0.2).join("\n");
    format!("T7 M6\n{before}{guard}\nG41 D7{entry}")
}

#[test]
fn wear_preserves_nominal_replay_at_zero_and_offsets_lines_arcs_and_leads() {
    let source = checked_wear_source(
        "G21 G17 G90 G40\nG0 Y-1\nG41 D7 G1 Y0 F100\nG1 X2\n\
                  G3 X3 Y1 I0 J1\nG2 X4 Y2 I1 J0\nG1 X6\nG40 G1 X7\nM2",
    );
    let nominal = MachineConfig {
        tools: [(
            7,
            Tool {
                length_mm: 20.0,
                diameter_mm: 8.0,
            },
        )]
        .into(),
        ..Default::default()
    };
    let mut zero = interpret(&source, &nominal);
    assert!(zero.diagnostics.is_empty(), "{:?}", zero.diagnostics);
    assert_eq!(
        zero.segments[1].compensation.take(),
        Some(CutterCompensation::Left { register: 7 })
    );
    assert_eq!(
        zero.segments[6].compensation.take(),
        Some(CutterCompensation::Off)
    );
    let guard = wear_guard_blocks(7, 4, false, 0.2);
    let computer = source
        .replace(&guard.join("\n"), &"\n".repeat(guard.len() - 1))
        .replace("G41 D7 ", "")
        .replace("G40 G1", "G1");
    assert_eq!(zero, interpret(&computer, &nominal));

    let machine = MachineConfig {
        wear_diameters_mm: [(7, 0.10)].into(),
        work_offsets: [("G54".into(), [8.0, -4.0, 2.0])].into(),
        initial_machine_xyz: [8.0, -4.0, 2.0],
        ..nominal
    };
    let adjusted = interpret(&source, &machine);
    assert!(
        adjusted.diagnostics.is_empty(),
        "{:?}",
        adjusted.diagnostics
    );
    let [_, entry, roll, wall, concave, convex, final_wall, exit] = adjusted.segments.as_slice()
    else {
        panic!("unexpected adjusted path");
    };
    let near = |actual: Xyz, expected: Xyz| {
        assert!(
            distance(actual, expected) < 1e-10,
            "{actual:?} != {expected:?}"
        );
    };
    near(entry.start_work, [0.0, -1.0, 0.0]);
    near(entry.end_work, [-0.05, 0.0, 0.0]);
    assert_eq!(roll.kind, SegmentKind::ArcCw);
    assert_eq!(roll.line, wall.line);
    near(roll.arc.as_ref().unwrap().center_work, [0.0; 3]);
    near(wall.start_work, [0.0, 0.05, 0.0]);
    near(wall.end_work, [2.0, 0.05, 0.0]);
    near(concave.end_work, [2.95, 1.0, 0.0]);
    near(convex.end_work, [4.0, 2.05, 0.0]);
    near(final_wall.end_work, [6.0, 2.05, 0.0]);
    near(exit.end_work, [7.0, 2.0, 0.0]);
    near(exit.start_machine, [14.0, -1.95, 2.0]);
    for pair in adjusted.segments.windows(2) {
        near(pair[0].end_work, pair[1].start_work);
        near(pair[0].end_machine, pair[1].start_machine);
    }

    let right = interpret(&source.replace("G41 D7", "G42 D7"), &machine);
    assert!(right.diagnostics.is_empty(), "{:?}", right.diagnostics);
    near(right.segments[1].end_work, [0.05, -0.05, 0.0]);
    near(right.segments[2].end_work, [2.0, -0.05, 0.0]);
    let signed = interpret(
        &source,
        &MachineConfig {
            wear_diameters_mm: [(7, -0.10)].into(),
            ..machine
        },
    );
    assert_eq!(right.segments.len(), signed.segments.len());
    for (right, signed) in right.segments.iter().zip(&signed.segments) {
        near(right.start_work, signed.start_work);
        near(right.end_work, signed.end_work);
    }
}

#[test]
fn wear_rejects_unsafe_modal_lifetimes_and_lead_geometry() {
    let machine = MachineConfig {
        wear_diameters_mm: [(7, 0.10)].into(),
        rotary_a: Some(Default::default()),
        ..Default::default()
    };
    let entry = "G0 X-1\nG41 D7 G1 X0 F100";
    let invalid = [
        (format!("{entry}\nG1 X1\nM2"), 4),
        (format!("{entry}\nG1 X1"), 3),
        (format!("{entry}\nG1 X1 A90"), 3),
        (format!("{entry}\nG1 X1 ; CAM move: link"), 3),
        (format!("{entry}\nG0 Z1"), 3),
        (format!("{entry}\nT7 M6"), 3),
        (format!("{entry}\nG40 G2 X1 I.5"), 3),
        (format!("{entry}\nG40 G1 X.09"), 3),
        ("G0 X-.04\nG41 D7 G1 X0 F100".into(), 2),
        ("G18 G0 X-1\nG41 D7 G1 X0 F100".into(), 2),
        (format!("{entry}\nG3 X.02 Y.02 J.02\nG40 G1 X1\nM2"), 3),
    ];
    for (source, line) in invalid {
        let source = checked_wear_source(&source);
        let line = line + 1 + wear_guard_blocks(7, 1, false, 0.2).len();
        let report = interpret(&source, &machine);
        assert_eq!(
            report.diagnostics.len(),
            1,
            "{source}\n{:?}",
            report.diagnostics
        );
        assert_eq!(report.diagnostics[0].line, Some(line), "{source}");
        assert_eq!(
            report.diagnostics[0].code, "invalid_cutter_compensation",
            "{source}"
        );
        assert!(
            report
                .segments
                .iter()
                .all(|segment| segment.compensation.is_none()),
            "{source}"
        );
    }
    let tcp = MachineConfig {
        tcp: Some(TcpCodes::default()),
        ..machine
    };
    let report = interpret_with_tcp_frames(
        &checked_wear_source("G43.4 H7\nG0 X-1\nG41 D7 G1 X0 F100\nG40 G1 X1\nM2"),
        &tcp,
        |xyz, _, _, _| Ok(xyz),
    );
    assert_eq!(
        report.diagnostics[0].line,
        Some(4 + wear_guard_blocks(7, 4, false, 0.2).len())
    );
    assert_eq!(report.diagnostics[0].code, "invalid_cutter_compensation");
}

// Evaluate the arithmetic and Boolean operators actually printed by the post.
// Every subexpression is bracketed. Only the final ORs share a bracket pair.
fn eval_wear_expression(expression: &str, parameters: &[(&str, f64)]) -> f64 {
    let mut expression = expression.to_string();
    for (name, value) in parameters {
        expression = expression.replace(name, &value.to_string());
    }
    while let Some(open) = expression.rfind('[') {
        let close = open + expression[open..].find(']').unwrap();
        let mut words = expression[open + 1..close].split_ascii_whitespace();
        let mut value: f64 = words.next().unwrap().parse().unwrap();
        while let Some(op) = words.next() {
            let rhs: f64 = words.next().unwrap().parse().unwrap();
            value = match op {
                "-" => value - rhs,
                "*" => value * rhs,
                "/" => value / rhs,
                "NE" => f64::from(value != rhs),
                "LT" => f64::from(value < rhs),
                "LE" => f64::from(value <= rhs),
                "GT" => f64::from(value > rhs),
                "OR" => f64::from(value != 0.0 || rhs != 0.0),
                _ => panic!("Unexpected operator {op}"),
            };
        }
        expression.replace_range(open..=close, &value.to_string());
    }
    expression.parse().unwrap()
}

#[test]
fn wear_guard_tests_the_loaded_diameter_in_active_units() {
    for inches in [false, true] {
        let [assignment, condition, abort, _] = wear_guard_blocks(7, 4, inches, 0.2);
        let expression = assignment.strip_prefix("#<chipwise_wear> = ").unwrap();
        let condition = condition.strip_prefix("o<chipwise_wear_4> if ").unwrap();
        assert!(abort.starts_with("(ABORT, T7 D7"));
        assert!(abort.contains("#<chipwise_wear>"));
        for mm_per_machine_unit in [1.0_f64, 25.4] {
            let scale = (
                "#<_hal[halui.machine.units-per-mm]>",
                1.0 / mm_per_machine_unit,
            );
            let limit = 0.2 / mm_per_machine_unit;
            for (diameter, tool, must_stop) in [
                (0.0, 7.0, false),
                (0.5 * limit, 7.0, false),
                (-limit, 7.0, false),
                (limit, 7.0, false),
                ((-limit).next_down(), 7.0, true),
                (limit.next_up(), 7.0, true),
                (8.0 / mm_per_machine_unit, 7.0, true),
                (0.0, 8.0, true),
            ] {
                let wear = eval_wear_expression(expression, &[("#5410", diameter), scale]);
                let stop = eval_wear_expression(
                    condition,
                    &[("#5400", tool), ("#<chipwise_wear>", wear), scale],
                );
                assert_eq!(
                    stop != 0.0,
                    must_stop,
                    "G20={inches}, mm per machine unit={mm_per_machine_unit}, T{tool}, diameter={diameter}"
                );
                if diameter.abs() == limit {
                    let active_limit = if inches { 0.2 / 25.4 } else { 0.2 };
                    assert_eq!(wear.abs(), active_limit);
                }
            }
        }
    }
}

#[test]
fn readback_requires_the_exact_guard_at_the_first_wear_entry_after_m6() {
    for (inches, units) in [(false, "G21"), (true, "G20")] {
        let guard = wear_guard_blocks(7, 4, inches, 0.2).join("\n");
        let source =
            format!("{units}\nT7 M6\nG0 X-2\n{guard}\nG41 D7 G1 X0 F100\nG1 X1\nG40 G1 X2\nM2");
        for diameter in [
            -0.2_f64,
            0.0,
            0.2,
            (-0.2_f64).next_down(),
            0.2_f64.next_up(),
            8.0,
        ] {
            let machine = MachineConfig {
                wear_diameters_mm: [(7, diameter)].into(),
                ..Default::default()
            };
            let report = interpret(&source, &machine);
            if diameter.abs() <= 0.2 {
                assert!(
                    report.program_ended && report.diagnostics.is_empty(),
                    "{report:?}"
                );
            } else {
                assert_eq!(report.diagnostics[0].line, Some(6));
                assert_eq!(report.segments.len(), 1);
                assert!(report.segments[0].compensation.is_none());
            }
        }
        for altered in [
            source.replace(&guard, ""),
            source.replace(" GT ", " GE "),
            source.replace("#5410", "#5411"),
            source.replace("(ABORT,", "(MSG,"),
            source.replace("allowed", "outside"),
            source.replace("D7 G1", "D8 G1"),
            source.replace("T7 M6", "(T7 M6)"),
            source.replace("\nG41", "\nG0 Z2\nG41"),
            source.replace("G41 D7 G1", "G1"),
        ] {
            let report = interpret(
                &altered,
                &MachineConfig {
                    initial_tool: Some(7),
                    ..Default::default()
                },
            );
            assert!(
                !report.program_ended && !report.diagnostics.is_empty(),
                "{altered}"
            );
            assert!(
                report
                    .segments
                    .iter()
                    .all(|segment| segment.compensation.is_none())
            );
        }
    }
}
