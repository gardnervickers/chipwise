use camlib::motion::{
    Coolant, Curve, DrillCycle, Event, Motion, MoveKind, Plane, SpindleDirection,
};
use chipwise_post::{Machine, OperationRange, PostOptions, Program, TappingMode, lookup, registry};
use serde_json::json;

fn facing() -> Program {
    let start = [0., 0., 5.];
    let at_depth = [0., 0., -0.5];
    let cut_end = [10., 0., -0.5];
    let end = [10., 0., 5.];
    let motion = |id, kind, start, end, feed_mm_min| Event::Motion {
        motion: Motion {
            id,
            kind,
            curve: Curve::Line { start, end },
            operation: "face-top".into(),
            tool: "flat-6".into(),
            feed_mm_min,
        },
    };
    Program {
        initial_position_mm: start,
        machine: Machine::default(),
        force_limited: Default::default(),
        force_stock_prefix: false,
        header_comments: Vec::new(),
        tool_comments: Default::default(),
        operation_names: Default::default(),
        notes: Vec::new(),
        operations: vec![OperationRange {
            id: "face-top".into(),
            start: 0,
            end: 3,
        }],
        events: vec![
            Event::WorkOffset { number: 1 },
            Event::ToolChange {
                tool: "flat-6".into(),
                number: 4,
                length_register: 4,
                position_after_mm: start,
            },
            Event::Spindle {
                rpm: 16000.,
                direction: SpindleDirection::Cw,
            },
            Event::Coolant {
                mode: Coolant::Flood,
            },
            motion(1, MoveKind::Plunge, start, at_depth, Some(120.)),
            motion(2, MoveKind::Cut, at_depth, cut_end, Some(800.)),
            motion(3, MoveKind::Rapid, cut_end, end, None),
        ],
    }
}

#[test]
fn registry_advertises_the_linuxcnc_post_and_its_options() {
    let posts = registry();
    assert_eq!(posts.len(), 1);
    let post = lookup("linuxcnc").unwrap();
    assert_eq!(post.id(), posts[0].id());
    assert_eq!(post.file_extension(), "ngc");
    assert_eq!(
        post.options_schema()["properties"]["units"]["enum"],
        json!(["mm", "inch"])
    );
    assert_eq!(
        post.tapping_mode(&Machine::default()),
        Some(TappingMode::FloatingHolder)
    );
    assert!(lookup("missing").is_none());
}

#[test]
fn linuxcnc_facing_snapshot() {
    let options = serde_json::from_value(json!({
        "program_number":5, "program_name":"First pass",
        "work_offset":"G59.3", "safe_z_mm":5, "coolant":"mist",
        "line_numbers":true
    }))
    .unwrap();
    let output = lookup("linuxcnc")
        .unwrap()
        .post(&facing(), &options)
        .unwrap();
    assert_eq!(output.text, include_str!("facing.ngc"));
    assert_eq!(output.checks.readback_blocks, 3);
    assert_eq!(output.checks.verified_segments, 3);
    assert_eq!(output.checks.nominal_span_mm, [10., 0., 5.5]);
    let lines = output.text.lines().collect::<Vec<_>>();
    assert_eq!(output.tool_changes[0].before_motion, 0);
    assert!(lines[output.tool_changes[0].line - 1].ends_with(" M6"));
    let commands = ["G1 Z-0.5 F120", "G1 X10 Y0 Z-0.5 F800", "G0 Z5"];
    for (range, command) in output.motion_lines.iter().zip(commands) {
        assert_eq!(range.first, range.last);
        assert!(!range.stationary);
        assert!(lines[range.first - 1].ends_with(command));
    }
}

#[test]
fn force_schedule_uses_exact_path_until_the_next_operation_or_footer() {
    let mut program = facing();
    for (i, event) in program.events[4..].iter_mut().enumerate() {
        let Event::Motion { motion } = event else {
            unreachable!()
        };
        motion.operation = if i == 2 { "finish" } else { "rough" }.into();
    }
    program.operations = vec![
        OperationRange {
            id: "rough".into(),
            start: 0,
            end: 2,
        },
        OperationRange {
            id: "finish".into(),
            start: 2,
            end: 3,
        },
    ];
    let processor = lookup("linuxcnc").unwrap();
    for (mode, normal) in [("exact", "G61.1"), ("blend", "G64")] {
        let options = serde_json::from_value(json!({"comments":false,"pathMode":mode})).unwrap();
        for (prefix, tagged, expected) in [
            (false, vec![], [normal, normal, normal]),
            (true, vec![], ["G61.1"; 3]),
            (false, vec!["rough"], ["G61", "G61", normal]),
            (false, vec!["finish"], ["G61.1", "G61.1", "G61"]),
        ] {
            program.force_stock_prefix = prefix;
            program.force_limited = tagged.into_iter().map(str::to_owned).collect();
            let posted = processor.post(&program, &options).unwrap();
            let modes: Vec<_> = posted.text.lines().enumerate().filter_map(|(i,line)| {
                let code = line.split_whitespace().next()?;
                matches!(code, "G61" | "G61.1" | "G64").then_some((i+1, code))
            }).collect();
            assert_eq!(modes.last().unwrap().1, normal);
            for (range, expected) in posted.motion_lines.iter().zip(expected) {
                let (_, effective) = modes.iter().rfind(|(line,_)| *line <= range.first).unwrap();
                assert_eq!(*effective, expected);
                assert!(modes.iter().all(|(line, _)| *line < range.first || *line > range.last));
            }
        }
    }
}

#[test]
fn linuxcnc_path_mode_accepts_bounded_blending_or_exact_stop() {
    let post = lookup("linuxcnc").unwrap();
    let options = serde_json::from_value(json!({
        "pathMode": "blend", "blendTolerance": 0.005, "naiveCamTolerance": 0.0
    }))
    .unwrap();
    let blended = post.post(&facing(), &options).unwrap();
    assert!(blended.text.contains("\nG64 P0.005 Q0\n"));
    assert!(!blended.text.contains("G61"));

    let options = serde_json::from_value(json!({"pathMode": "exact"})).unwrap();
    let exact = post.post(&facing(), &options).unwrap();
    assert!(exact.text.contains("\nG61.1\n"));
    assert!(!exact.text.contains("G64"));

    let options = serde_json::from_value(json!({"blendTolerance": 0})).unwrap();
    assert!(
        post.post(&facing(), &options)
            .unwrap_err()
            .message
            .contains("blendTolerance")
    );
}

fn append_facing(program: &mut Program, id: &str, number: u32, rpm: f64, mode: Coolant) {
    let Event::Motion { motion } = program.events.last().unwrap() else {
        panic!("expected a motion before the next operation");
    };
    let start = motion.curve.end();
    let mut motion_id = motion.id;
    let tool = if number == 4 { "flat-6" } else { "flat-8" };
    program.events.extend([
        Event::Coolant { mode: Coolant::Off },
        Event::Spindle {
            rpm: 0.,
            direction: SpindleDirection::Cw,
        },
        Event::WorkOffset { number: 1 },
        Event::ToolChange {
            tool: tool.into(),
            number,
            length_register: number,
            position_after_mm: start,
        },
        Event::Spindle {
            rpm,
            direction: SpindleDirection::Cw,
        },
        Event::Coolant { mode },
    ]);
    let start_id = motion_id;
    for event in facing().events.into_iter().skip(4) {
        let Event::Motion { mut motion } = event else {
            unreachable!();
        };
        motion_id += 1;
        motion.id = motion_id;
        motion.operation = id.into();
        motion.tool = tool.into();
        let Curve::Line { start: from, end } = &mut motion.curve else {
            unreachable!();
        };
        from[0] += start[0];
        end[0] += start[0];
        program.events.push(Event::Motion { motion });
    }
    program.operations.push(OperationRange {
        id: id.into(),
        start: start_id,
        end: motion_id,
    });
}

#[test]
fn consecutive_operations_keep_the_same_tool_running() {
    let mut program = facing();
    append_facing(&mut program, "face-next", 4, 16000., Coolant::Flood);
    append_facing(&mut program, "face-final", 4, 14000., Coolant::Mist);
    let posted = lookup("linuxcnc")
        .unwrap()
        .post(&program, &PostOptions::default())
        .unwrap();
    let lines: Vec<_> = posted.text.lines().collect();
    let after_first = posted.motion_lines[2].last;
    let after_second = posted.motion_lines[5].last;
    assert_eq!(
        &lines[after_first..posted.motion_lines[3].first - 1],
        ["(OP 2)"]
    );
    assert_eq!(
        &lines[after_second..posted.motion_lines[6].first - 1],
        ["S14000", "M9", "M7", "(OP 3)"]
    );
    assert_eq!(posted.tool_changes.len(), 1);
    assert_eq!(posted.checks.verified_segments, 9);

    // An operator stop between the shutdown and startup must retain both.
    program.events.insert(9, Event::Stop { optional: false });
    let interrupted = lookup("linuxcnc")
        .unwrap()
        .post(&program, &PostOptions::default())
        .unwrap();
    assert!(interrupted.text.contains("\nM9\nM5\nM0\nM3 S16000\nM8\n"));
    assert_eq!(interrupted.tool_changes.len(), 1);
}

#[test]
fn g28_retract_precedes_each_m6_and_can_be_disabled() {
    let mut program = facing();
    append_facing(&mut program, "face-next", 5, 16000., Coolant::Flood);
    let post = lookup("linuxcnc").unwrap();
    assert_eq!(post.options_schema()["properties"]["g28"]["default"], true);
    let posted = post.post(&program, &PostOptions::default()).unwrap();
    let lines: Vec<_> = posted.text.lines().collect();
    assert_eq!(posted.tool_changes.len(), 2);
    for change in &posted.tool_changes {
        let line = change.retract_line.unwrap();
        assert_eq!(&lines[line - 1..line + 1], ["G91 G28 Z0", "G90"]);
        assert_eq!(change.line, line + 3);
        assert_eq!(lines[change.line - 1], "M6");
    }
    assert_eq!(posted.checks.verified_segments, 6);
    assert!(
        posted
            .warnings
            .iter()
            .any(|warning| warning.contains("stored LinuxCNC G28 Z"))
    );

    let options = serde_json::from_value(json!({"g28": false})).unwrap();
    let without = post.post(&program, &options).unwrap();
    assert!(!without.text.contains("G28"));
    assert_eq!(without.tool_changes.len(), 2);
    assert_eq!(without.checks.verified_segments, 6);
}

#[test]
fn posted_words_round_inward_at_machine_limits_in_both_units() {
    let mut program = facing();
    program.machine.decimals = 7;
    program.machine.min_spindle_rpm = 300.2;
    program.machine.max_spindle_rpm = 8091.9;
    program.machine.max_feed_mm_min = 1527.9;
    program.events[2] = Event::Spindle {
        rpm: 8091.81,
        direction: SpindleDirection::Cw,
    };
    let Event::Motion { motion: plunge } = &mut program.events[4] else {
        unreachable!();
    };
    plunge.feed_mm_min = Some(254.6479);
    let Event::Motion { motion: cut } = &mut program.events[5] else {
        unreachable!();
    };
    cut.feed_mm_min = Some(1527.8875);
    let Curve::Line { end, .. } = &mut cut.curve else {
        unreachable!();
    };
    end[0] = 10.1234567;
    let Event::Motion { motion: retract } = &mut program.events[6] else {
        unreachable!();
    };
    let Curve::Line { start, end } = &mut retract.curve else {
        unreachable!();
    };
    start[0] = 10.1234567;
    end[0] = 10.1234567;
    program.events.push(Event::Spindle {
        rpm: 300.21,
        direction: SpindleDirection::Cw,
    });
    let post = lookup("linuxcnc").unwrap();
    for (units, units_word, plunge, cut) in [
        ("mm", "G21", "G1 Z-0.5 F255", "G1 X10.1235 Y0 Z-0.5 F1527"),
        (
            "inch",
            "G20",
            "G1 Z-0.0197 F10",
            "G1 X0.3986 Y0 Z-0.0197 F60.1",
        ),
    ] {
        let options = PostOptions {
            units: units.into(),
            ..PostOptions::default()
        };
        let output = post.post(&program, &options).unwrap();
        let lines: Vec<_> = output.text.lines().collect();
        for command in [units_word, "M3 S8091", "S301", plunge, cut] {
            assert!(
                lines.contains(&command),
                "missing {command:?} in {}",
                output.text
            );
        }
        assert_eq!(output.checks.verified_segments, 3);
    }
}

#[test]
fn line_map_marks_stationary_rounding_only_when_the_formatted_position_is_constant() {
    let mut program = facing();
    let Event::Motion { motion: cut } = &mut program.events[5] else {
        panic!("expected cut");
    };
    cut.curve = Curve::Line {
        start: [0., 0., -0.5],
        end: [0.00004, 0., -0.5],
    };
    let Event::Motion { motion: retract } = &mut program.events[6] else {
        panic!("expected retract");
    };
    retract.curve = Curve::Line {
        start: [0.00004, 0., -0.5],
        end: [0.00004, 0., 5.],
    };

    let posted = lookup("linuxcnc")
        .unwrap()
        .post(&program, &PostOptions::default())
        .unwrap();
    assert!(!posted.motion_lines[0].stationary);
    assert!(posted.motion_lines[1].stationary);
    assert!(!posted.motion_lines[2].stationary);
}

fn tapping() -> Program {
    let mut program = facing();
    program
        .tool_comments
        .insert(4, "T4 D=5 - M5 x 0.8 tap".into());
    program.notes.push("Confirm tapping depth".into());
    program.events[2] = Event::Spindle {
        rpm: 500.,
        direction: SpindleDirection::Cw,
    };
    let entry = program.initial_position_mm;
    let depth = [0., 0., -5.];
    for (index, start, end) in [(4, entry, depth), (5, depth, entry)] {
        let Event::Motion { motion } = &mut program.events[index] else {
            panic!("expected motion");
        };
        motion.kind = MoveKind::Tap;
        motion.curve = Curve::Line { start, end };
        motion.feed_mm_min = Some(400.);
    }
    let Event::Motion { motion } = &mut program.events[6] else {
        panic!("expected motion");
    };
    motion.curve = Curve::Line {
        start: entry,
        end: [10., 0., 5.],
    };
    program
}

#[test]
fn rigid_tap_posts_a_single_checked_reversing_cycle() {
    let mut program = tapping();
    program.machine.rigid_tapping = true;
    let entry = program.initial_position_mm;
    let depth = [0., 0., -5.];

    let post = lookup("linuxcnc").unwrap();
    let options = PostOptions {
        line_numbers: true,
        ..PostOptions::default()
    };
    let output = post.post(&program, &options).unwrap();
    assert_eq!(output.text.matches("G33.1 Z-5 K0.8").count(), 1);
    assert!(output.text.contains("(T4 D=5 - M5 x 0.8 tap)"));
    assert!(output.text.contains("(Confirm tapping depth)"));
    assert_eq!(output.checks.motions, 3);
    assert_eq!(output.checks.readback_blocks, 2);
    assert_eq!(output.checks.nominal_span_mm, [10., 0., 10.]);
    assert_eq!(output.motion_lines.len(), 3);
    assert_eq!(output.motion_lines[0].first, output.motion_lines[1].first);
    let cycle_line = output.motion_lines[0].first;
    assert!(
        output
            .text
            .lines()
            .nth(cycle_line - 1)
            .unwrap()
            .contains("G33.1")
    );
    assert!(output.motion_lines[2].first > cycle_line);
    let decoded = chipwise_gcode::linuxcnc::interpret(
        &output.text,
        &chipwise_gcode::contract::MachineConfig {
            initial_machine_xyz: entry,
            g28: entry,
            ..Default::default()
        },
    );
    assert!(decoded.program_ended, "{:?}", decoded.diagnostics);
    assert_eq!(decoded.segments.len(), 3);
    assert_eq!(decoded.segments[0].end_work, depth);
    assert_eq!(decoded.segments[0].feed_mm_min, Some(400.));
    assert_eq!(
        decoded.segments[1].spindle_direction,
        chipwise_gcode::contract::SpindleDirection::Ccw
    );
    assert_eq!(decoded.segments[1].end_work, entry);

    let mut no_sync = program.clone();
    no_sync.machine.rigid_tapping = false;
    no_sync.machine.floating_tapping = false;
    assert!(
        post.post(&no_sync, &options)
            .unwrap_err()
            .message
            .contains("neither rigid G33.1 nor floating-holder G84")
    );
    program.events.remove(5);
    assert!(
        post.post(&program, &options)
            .unwrap_err()
            .message
            .contains("return")
    );
}

#[test]
fn floating_tap_posts_an_explicit_feed_and_cancels_the_cycle() {
    use chipwise_gcode::contract::{MachineConfig, SpindleDirection as DecodedDirection};

    let program = tapping();
    let post = lookup("linuxcnc").unwrap();
    let output = post
        .post(
            &program,
            &PostOptions {
                line_numbers: true,
                ..PostOptions::default()
            },
        )
        .unwrap();
    let lines: Vec<_> = output.text.lines().collect();
    let cycle = lines
        .iter()
        .position(|line| line.contains("G84 Z-5 R5 P0 F400"))
        .unwrap();
    assert!(lines[cycle - 1].ends_with("G99"));
    assert!(lines[cycle + 1].ends_with("G80"));
    assert!(lines[cycle + 2].ends_with("G64 P0.01 Q0.01"));
    assert!(
        output
            .warnings
            .iter()
            .any(|note| note.contains("tension-compression"))
    );
    assert_eq!(output.checks.motions, 3);
    assert_eq!(output.checks.readback_blocks, 2);

    let decoded = chipwise_gcode::linuxcnc::interpret(
        &output.text,
        &MachineConfig {
            initial_machine_xyz: program.initial_position_mm,
            ..MachineConfig::default()
        },
    );
    assert!(decoded.program_ended, "{:?}", decoded.diagnostics);
    let feeds: Vec<_> = decoded
        .segments
        .iter()
        .filter(|segment| segment.is_feed())
        .collect();
    assert_eq!(feeds.len(), 2);
    assert_eq!(feeds[0].end_work, [0., 0., -5.]);
    assert_eq!(feeds[0].spindle_direction, DecodedDirection::Cw);
    assert_eq!(feeds[1].end_work, program.initial_position_mm);
    assert_eq!(feeds[1].spindle_direction, DecodedDirection::Ccw);
    assert!(
        feeds
            .iter()
            .all(|segment| segment.feed_mm_min == Some(400.))
    );
    let after = decoded.segments.last().unwrap();
    assert_eq!(after.end_work, [10., 0., 5.]);
    assert_eq!(after.spindle_direction, DecodedDirection::Cw);
    assert!(after.cycle.is_none());
}

#[test]
fn tapping_uses_rounded_rpm_and_the_selected_units() {
    let mut program = tapping();
    program.events[2] = Event::Spindle {
        rpm: 500.7,
        direction: SpindleDirection::Cw,
    };
    for index in [4, 5] {
        let Event::Motion { motion } = &mut program.events[index] else {
            unreachable!();
        };
        motion.feed_mm_min = Some(500.7 * 0.8);
    }
    let post = lookup("linuxcnc").unwrap();
    for (rigid, units, cycle) in [
        (false, "mm", "G84 Z-5 R5 P0 F400.8"),
        (false, "inch", "G84 Z-0.1969 R0.1969 P0 F15.779528"),
        (true, "mm", "G33.1 Z-5 K0.8"),
        (true, "inch", "G33.1 Z-0.1969 K0.0315"),
    ] {
        program.machine.rigid_tapping = rigid;
        let options = PostOptions {
            units: units.into(),
            ..PostOptions::default()
        };
        let output = post.post(&program, &options).unwrap();
        assert!(output.text.lines().any(|line| line == "M3 S501"));
        assert!(output.text.lines().any(|line| line == cycle));
    }
}

#[test]
fn setup_header_comments_are_passive_numbered_and_optional() {
    let mut program = facing();
    program.header_comments = vec![
        "Facing removes 3 mm top; contour clears 5 mm sides".into(),
        "DEBUG,custom)\nM0 (".into(),
    ];
    let post = lookup("linuxcnc").unwrap();
    let mut options = PostOptions {
        line_numbers: true,
        ..PostOptions::default()
    };
    let output = post.post(&program, &options).unwrap();
    assert!(output.text.starts_with(concat!(
        "N1 (Facing removes 3 mm top; contour clears 5 mm sides)\n",
        "N2 (CAM DEBUG,custom M0)\n",
        "N3 G21\n",
    )));
    assert_eq!(output.checks.verified_segments, 3);
    options.comments = false;
    let output = post.post(&program, &options).unwrap();
    assert!(output.text.starts_with("N1 G21\n"));
    assert!(!output.text.contains('('));
}

#[test]
fn drill_cycle_is_compacted_only_when_its_expansion_matches_the_checked_motion() {
    let mut program = facing();
    program.events.truncate(4);
    program.events.push(Event::Cycle {
        cycle: DrillCycle::Drill,
        center_mm: [2., 3.],
        z_mm: -5.,
        r_mm: 1.,
        initial_z_mm: 5.,
        feed_mm_min: 120.3,
        peck_mm: None,
        dwell_s: None,
        reentry_mm: None,
        lift_mm: None,
        shift_mm: None,
        covers: 4,
        return_to_r: false,
    });
    let path = [
        [0., 0., 5.],
        [2., 3., 5.],
        [2., 3., 1.],
        [2., 3., -5.],
        [2., 3., 5.],
    ];
    for (index, points) in path.windows(2).enumerate() {
        program.events.push(Event::Motion {
            motion: Motion {
                id: index as u64 + 1,
                tool: "flat-6".into(),
                operation: "drill".into(),
                kind: if index == 2 {
                    MoveKind::Plunge
                } else {
                    MoveKind::Rapid
                },
                feed_mm_min: (index == 2).then_some(120.3),
                curve: Curve::Line {
                    start: points[0],
                    end: points[1],
                },
            },
        });
    }
    program.operations = vec![OperationRange {
        id: "drill".into(),
        start: 0,
        end: 4,
    }];
    let post = lookup("linuxcnc").unwrap();
    let output = post.post(&program, &PostOptions::default()).unwrap();
    assert!(output.text.contains("G98 G81 X2 Y3 Z-5 R1 F120\nG80\n"));
    assert_eq!(output.checks.motions, 4);
    assert_eq!(output.checks.readback_blocks, 1);
    assert_eq!(output.checks.verified_segments, 4);
    assert_eq!(output.checks.nominal_span_mm, [2., 3., 10.]);
    let cycle_line = output
        .text
        .lines()
        .position(|line| line.contains("G81"))
        .unwrap()
        + 1;
    assert_eq!(output.motion_lines.len(), 4);
    assert!(output.motion_lines.iter().all(|range| {
        range.first == cycle_line && range.last == cycle_line && !range.stationary
    }));
    assert!(output.operation_lines["drill"] < cycle_line);

    let inch = post
        .post(
            &program,
            &PostOptions {
                units: "inch".into(),
                ..PostOptions::default()
            },
        )
        .unwrap();
    assert!(
        inch.text
            .contains("G98 G81 X0.0787 Y0.1181 Z-0.1969 R0.0394 F4.7\nG80\n")
    );
    assert_eq!(inch.checks.verified_segments, 4);

    let Event::Cycle { z_mm, .. } = &mut program.events[4] else {
        unreachable!()
    };
    *z_mm = -5.05;
    let output = post.post(&program, &PostOptions::default()).unwrap();
    assert!(!output.text.contains("G81"));
    assert!(output.text.contains("G1 Z-5 F120"));
    assert_eq!(output.checks.verified_segments, 4);

    // A G99 cycle ends at the R plane. Its machine geometry and mapped
    // source movements must agree before the post compacts the hole.
    let Event::Cycle {
        z_mm, return_to_r, ..
    } = &mut program.events[4]
    else {
        unreachable!()
    };
    *z_mm = -5.;
    *return_to_r = true;
    let Event::Motion { motion: retract } = &mut program.events[8] else {
        unreachable!()
    };
    retract.curve = Curve::Line {
        start: [2., 3., -5.],
        end: [2., 3., 1.],
    };
    let output = post.post(&program, &PostOptions::default()).unwrap();
    assert!(output.text.contains("G99 G81 X2 Y3 Z-5 R1 F120\nG80\n"));
    assert_eq!(output.checks.readback_blocks, 1);
    assert_eq!(output.checks.verified_segments, 4);
}

#[test]
fn post_readback_keeps_feed_controlled_clearance_traverses() {
    let mut program = facing();
    let start = program.initial_position_mm;
    let end = [-2., 0., 5.];
    program.events.insert(
        2,
        Event::Motion {
            motion: Motion {
                id: 0,
                tool: "flat-6".into(),
                operation: "face-top".into(),
                kind: MoveKind::Rapid,
                feed_mm_min: Some(120.),
                curve: Curve::Line { start, end },
            },
        },
    );
    program.events.insert(
        3,
        Event::Motion {
            motion: Motion {
                id: 1,
                tool: "flat-6".into(),
                operation: "face-top".into(),
                kind: MoveKind::Rapid,
                feed_mm_min: None,
                curve: Curve::Line {
                    start: end,
                    end: start,
                },
            },
        },
    );
    let mut motion_count = 0;
    for event in &mut program.events {
        if let Event::Motion { motion } = event {
            motion_count += 1;
            motion.id = motion_count;
        }
    }
    program.operations[0].end = motion_count;
    let output = lookup("linuxcnc")
        .unwrap()
        .post(&program, &PostOptions::default())
        .unwrap();
    assert!(output.text.contains("G1 X-2 Y0 Z5 F120"));
    assert_eq!(output.checks.verified_segments, 5);
}

#[test]
fn air_and_preloaded_tool_use_explicit_machine_assignments() {
    let options: PostOptions = serde_json::from_value(json!({
        "tool_change_policy":"preloaded", "coolant":"air", "air_output":2,
        "comments":false
    }))
    .unwrap();
    let post = lookup("linuxcnc").unwrap();
    let mut program = facing();
    program.machine.tool_changes = false;
    let output = post.post(&program, &options).unwrap();
    assert!(output.text.contains("\nG43 H4\n"));
    assert!(output.tool_changes.is_empty());
    let [assignment] = output.tool_assignments.as_slice() else {
        panic!("expected one preloaded cutter assignment");
    };
    assert_eq!((assignment.number, assignment.length_register), (4, 4));
    assert!(!assignment.changes_tool);
    assert!(output.text.contains("\nM64 P2\n"));
    assert_eq!(output.text.matches("M65 P2").count(), 2);
    assert!(
        !output
            .text
            .lines()
            .any(|line| matches!(line, "T4" | "M6" | "M7" | "M8" | "G91 G28 Z0"))
    );
    assert!(!output.text.contains('('));

    let mut relay = options;
    relay.air_via_m7 = true;
    assert!(
        post.post(&program, &relay)
            .unwrap_err()
            .message
            .contains("select only one air mapping")
    );
    relay.air_output = None;
    let output = post.post(&program, &relay).unwrap();
    assert!(output.text.contains("\nM7\n"));
    assert_eq!(output.text.matches("M9\n").count(), 2);
    assert!(!output.text.contains("M64"));

    relay.air_via_m7 = false;
    assert!(
        post.post(&program, &relay)
            .unwrap_err()
            .message
            .contains("air_output")
    );
}

#[test]
fn circular_checks_use_path_interior_and_can_lower_to_checked_chords() {
    let mut program = facing();
    let Event::Motion { motion } = &mut program.events[5] else {
        panic!("expected cut");
    };
    motion.curve = Curve::Arc {
        start: [0., 0., -0.5],
        end: [10., 0., -0.5],
        center: [5., 0., -0.5],
        plane: Plane::Xy,
        sweep_rad: std::f64::consts::PI,
    };
    let post = lookup("linuxcnc").unwrap();
    let options = PostOptions::default();
    let arc = post.post(&program, &options).unwrap();
    assert!(arc.text.contains("G3 X10 Y0 I5 J0 F800"));
    assert_eq!(arc.checks.nominal_span_mm, [10., 5., 5.5]);
    program.machine.arcs = false;
    let lowered = post.post(&program, &options).unwrap();
    assert_eq!(lowered.checks.linearized_arcs, 1);
    assert!(lowered.checks.readback_blocks > arc.checks.readback_blocks);
    assert!(!lowered.text.contains("G3 X"));
    let (first, last) = (lowered.motion_lines[1].first, lowered.motion_lines[1].last);
    assert!(last > first);
    assert!(
        lowered
            .text
            .lines()
            .skip(first - 1)
            .take(last - first + 1)
            .all(|line| line.starts_with("G1 "))
    );
    program.machine.travel_mm = Some([11., 4., 6.]);
    assert!(
        post.post(&program, &options)
            .unwrap_err()
            .message
            .contains("span on Y")
    );
}

#[test]
fn tiny_arcs_lower_when_their_formatted_center_falls_below_linuxcnc_limits() {
    let post = lookup("linuxcnc").unwrap();
    for (start, end, center, sweep, stationary) in [
        (
            [0., 0., -0.5],
            [0.002, 0., -0.5],
            [0.001, 0., -0.5],
            std::f64::consts::PI,
            false,
        ),
        (
            [93.44174871546045, 70.05941231878896, -7.],
            [93.4417097568064, 70.05941352227286, -7.],
            [93.44078742188043, 70.02892492188049, -7.],
            0.001277835557215113,
            true,
        ),
    ] {
        let mut program = facing();
        let position = program.initial_position_mm;
        let Event::Motion { motion } = &mut program.events[4] else {
            unreachable!()
        };
        motion.curve = Curve::Line {
            start: position,
            end: start,
        };
        let Event::Motion { motion } = &mut program.events[5] else {
            unreachable!()
        };
        motion.curve = Curve::Arc {
            start,
            end,
            center,
            plane: Plane::Xy,
            sweep_rad: sweep,
        };
        let Event::Motion { motion } = &mut program.events[6] else {
            unreachable!()
        };
        motion.curve = Curve::Line {
            start: end,
            end: [end[0], end[1], position[2]],
        };
        let posted = post.post(&program, &PostOptions::default()).unwrap();
        assert_eq!(posted.checks.linearized_arcs, 1);
        assert_eq!(posted.motion_lines[1].stationary, stationary);
        assert!(posted.text.lines().all(|line| !line.starts_with("G3 ")));
    }
}

#[test]
fn linuxcnc_keeps_setup_identification_and_labels_operation_lines() {
    let mut options = PostOptions::default();
    options
        .setup_comments
        .push("Z0 = stock top, X0 Y0 = front-left corner of stock".into());
    options.setup_comments.push("D E B U G, G0 Z-50".into());
    options.operation_comments.insert(
        "face-top".into(),
        "OP 1: Face stock - T1 25 mm face mill".into(),
    );
    let post = lookup("linuxcnc").unwrap();
    let program = facing();
    let annotated = post.post(&program, &options).unwrap();
    let label_line = annotated.operation_lines["face-top"];
    assert_eq!(
        annotated.text.lines().nth(label_line - 1),
        Some("(OP 1: Face stock - T1 25 mm face mill)")
    );
    assert!(
        annotated
            .text
            .starts_with("(Z0 = stock top, X0 Y0 = front-left corner of stock)\n")
    );
    assert!(label_line < annotated.motion_lines[0].first);
    assert!(annotated.text.contains("(CAM D E B U G, G0 Z-50)"));

    options.comments = false;
    let minimal = post.post(&program, &options).unwrap();
    assert!(
        minimal
            .text
            .starts_with("(Z0 = stock top, X0 Y0 = front-left corner of stock)\n")
    );
    assert!(minimal.operation_lines.is_empty());
    assert!(!minimal.text.contains("OP 1"));
}
