use camlib::motion::{Coolant, Curve, Event, Motion, MoveKind, Plane, SpindleDirection};
use chipwise_post::{Machine, OperationRange, PostOptions, Program, lookup, registry};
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
        json!(["mm"])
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
    assert!(output.text.contains("\nM64 P2\n"));
    assert_eq!(output.text.matches("M65 P2").count(), 2);
    assert!(
        !output
            .text
            .lines()
            .any(|line| matches!(line, "T4" | "M6" | "M7" | "M8"))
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
