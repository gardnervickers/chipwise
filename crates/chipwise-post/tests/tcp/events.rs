//! Multi-tool sequencing and readback failures for authored modal events.

use chipwise_gcode::contract::{EventKind, Severity};
use chipwise_geom::{Curve3, Point3, Unit3};
use chipwise_kinematics::{LoweredTool, LoweringError, PoseClearance, Setup, TcpMotion, lower};
use chipwise_sim::motion::{decode_with_tools, interpret_with_kinematics};
use chipwise_toolpath::{
    CoolantMode, Feed, MachineEvent, Move, MoveKind, Span, SpindleDirection, Toolpath,
};

use super::{
    ErrorKind, Job, LoweredItem, OpId, Options, ToolAssignment, ToolId, WorkOffset, movement,
    mutate,
};

#[test]
fn xyz_readback_requires_a_certificate_for_low_lateral_rapid() {
    // Smoke bracket setup 1, line 16422. The preceding Z lift is fed.
    let from = [-4.365, 9.7804, 0.0797, 0.0, 0.0, 0.0];
    let to = [-4.3688, 9.9998, 0.0797, 0.0, 0.0, 0.0];
    let mut job = Job::new(
        "xyz",
        vec![
            super::line([from[0], from[1], -19.8, 0.0, 0.0, 0.0], from),
            LoweredItem::Move(movement(TcpMotion::Rapid, from, to)),
        ],
    );
    let options = Options::default();
    let historical = job.post("linuxcnc-tcp", &options);
    let line = historical
        .text
        .lines()
        .position(|block| block == "G0 X-4.3688 Y9.9998 Z0.0797")
        .unwrap()
        + 1;
    job.options
        .xyz_rapid_clearance_by_op
        .insert("fixture-op".into(), 15.0);
    let error = job.verify("linuxcnc-tcp", &options, &historical.text);
    assert_eq!(error.kind, ErrorKind::Readback);
    assert_eq!(error.line, Some(line));
    assert!(error.message.contains("has no clearance certificate"));

    let LoweredItem::Move(rapid) = &mut job.lowered.items[1] else {
        unreachable!();
    };
    rapid.tag = Some(chipwise_toolpath::MoveTag {
        rapid_clearance_certified: true,
        ..Default::default()
    });
    assert_eq!(job.post("linuxcnc-tcp", &options).text, historical.text);
}

#[test]
fn xyz_tool_change_entry_rounds_up_to_keep_fractional_clearance() {
    let floor = 15.00004;
    let mut job = Job::new(
        "xyz",
        vec![
            super::line(
                [1.0, 2.0, floor, 0.0, 0.0, 0.0],
                [1.0, 2.0, -1.0, 0.0, 0.0, 0.0],
            ),
            LoweredItem::Move(movement(
                TcpMotion::Rapid,
                [1.0, 2.0, -1.0, 0.0, 0.0, 0.0],
                [1.0, 2.0, floor, 0.0, 0.0, 0.0],
            )),
        ],
    );
    job.options.xyz_entry_clearance_z = Some(floor);
    job.options
        .xyz_rapid_clearance_by_op
        .insert("fixture-op".into(), floor);
    let options = Options {
        linear_decimals: Some(4),
        ..Options::default()
    };
    let post = job.post("linuxcnc-tcp", &options);
    assert_eq!(
        post.operation_heights[0].safe_z_after_tool_change_mm,
        Some(15.0001)
    );
    assert!(post.text.contains("G0 Z15.0001\nG0 X1 Y2\n"));
    assert!(post.text.contains("G0 X1 Y2 Z15.0001\n"));
    let low = post.text.replace("G0 X1 Y2 Z15.0001", "G0 X1 Y2 Z15");
    let failure = job.verify("linuxcnc-tcp", &options, &low);
    assert_eq!(failure.kind, ErrorKind::Readback);
    assert!(failure.message.contains("below setup clearance"));
}

fn program() -> Job {
    let first = movement(
        TcpMotion::Linear,
        [1.0, 2.0, 3.0, 0.0, 10.0, 12.0],
        [5.0, 4.0, 6.0, 0.0, 15.0, 14.0],
    );
    let mut second = movement(
        TcpMotion::Linear,
        first.to,
        [8.0, 9.0, 4.0, 0.0, 19.0, 16.0],
    );
    second.tool = 1;
    second.op = 1;
    second.spindle_rpm = Some(923.7654321);
    let mut first = first;
    first.spindle_rpm = Some(1200.1234567);
    let event = LoweredItem::Event;
    let mut job = Job::new(
        "xyzbc-head-head",
        vec![
            event(MachineEvent::ToolChange {
                tool: ToolId("tool".into()),
                number: 3,
                length_register: 7,
            }),
            event(MachineEvent::Spindle {
                rpm: 1200.1234567,
                direction: SpindleDirection::Cw,
            }),
            event(MachineEvent::Coolant(CoolantMode::Flood)),
            event(MachineEvent::Dwell { seconds: 0.3123456 }),
            event(MachineEvent::Stop { optional: true }),
            LoweredItem::Move(first),
            event(MachineEvent::ToolChange {
                tool: ToolId("tool-b".into()),
                number: 8,
                length_register: 13,
            }),
            event(MachineEvent::Spindle {
                rpm: 923.7654321,
                direction: SpindleDirection::Ccw,
            }),
            event(MachineEvent::Coolant(CoolantMode::Mist)),
            event(MachineEvent::Coolant(CoolantMode::Off)),
            event(MachineEvent::Stop { optional: false }),
            LoweredItem::Move(second),
            event(MachineEvent::SpindleStop),
        ],
    );
    job.work_offset = WorkOffset::G54;
    job.setup.work_offset = Some([10.0, -5.0, 17.0]);
    job.setup.start_joints = Some([1.0, 2.0, 3.0, 0.0, 10.0, 12.0]);
    job.setup.gauge_lengths.insert("tool-b".into(), 27.0);
    job.lowered.tools.push(LoweredTool {
        id: ToolId("tool-b".into()),
        gauge_length: Some(27.0),
    });
    job.lowered.ops.push(OpId("finish".into()));
    job.names.insert("finish".into(), "Finish operation".into());
    job.tools.insert(
        "tool-b".into(),
        ToolAssignment {
            number: 8,
            length_register: 13,
            comment: Some("Finish tool".into()),
        },
    );
    job
}

fn options() -> Options {
    Options {
        g28: true,
        ..Options::default()
    }
}

struct EntryClearance(f64);

impl PoseClearance for EntryClearance {
    fn pose_margin(&self, tip: Point3, _: Unit3) -> f64 {
        tip.z - self.0
    }

    fn path_clear(&self, poses: &[(Point3, Unit3)], _: &[f64]) -> Result<(), usize> {
        poses
            .iter()
            .position(|(tip, _)| tip.z < self.0)
            .map_or(Ok(()), Err)
    }
}

#[test]
fn xyz_posts_a_z_only_rapid_then_xy_at_clearance_after_every_m6() {
    let path = |op, tool: &str, x, y, explicit_m6| {
        let mut spans = Vec::new();
        if explicit_m6 {
            spans.push(Span::Event(MachineEvent::ToolChange {
                tool: ToolId(tool.into()),
                number: 8,
                length_register: 13,
            }));
        }
        spans.extend([
            Span::Event(MachineEvent::Spindle {
                rpm: 1200.0,
                direction: SpindleDirection::Cw,
            }),
            Span::Event(MachineEvent::Coolant(CoolantMode::Flood)),
            Span::ConstantAxis {
                axis: Unit3::Z,
                moves: [
                    (3.0, -1.0, MoveKind::Plunge),
                    (-1.0, 3.0, MoveKind::Retract),
                ]
                .into_iter()
                .map(|(from, to, kind)| Move {
                    curve: Curve3::line(Point3::new(x, y, from), Point3::new(x, y, to)).unwrap(),
                    kind,
                    feed: Feed::PerMinute(120.0),
                    tag: Default::default(),
                })
                .collect(),
            },
        ]);
        Toolpath {
            op: OpId(op),
            tool: ToolId(tool.into()),
            spans,
            tolerance: Default::default(),
        }
    };
    let paths = [
        path("face".into(), "tool", 1.0, 2.0, false),
        path("contour".into(), "tool-b", 5.0, 6.0, false),
        path("reload".into(), "tool-b", 9.0, 10.0, true),
        path("same-tool".into(), "tool-b", 12.0, 14.0, false),
    ];
    let mut job = Job::new("xyz", Vec::new());
    job.tools.extend(program().tools);
    job.setup.work_offset = Some([0.1, 0.2, 0.3]);
    job.setup.gauge_lengths.insert("tool-b".into(), 27.0);
    job.options.xyz_entry_clearance_z = Some(8.0);
    let lower_with = |min_z| {
        lower(
            &paths,
            &job.machine,
            &job.setup,
            &job.options,
            Some(&EntryClearance(min_z)),
        )
    };
    assert!(matches!(
        lower_with(4.0),
        Err(LoweringError::RepositionBlocked { .. })
    ));
    job.lowered = lower_with(2.0).unwrap();
    let options = Options::default();
    let post = job.post("linuxcnc-tcp", &options);
    assert_eq!(post.tool_changes.len(), 3);
    for heights in &post.operation_heights[..3] {
        assert_eq!(heights.safe_z_after_tool_change_mm, Some(8.0));
        assert_eq!(heights.clearance_z_mm, None);
        assert_eq!(heights.retract_z_mm, Some(3.0));
    }
    let same_tool = &post.operation_heights[3];
    assert_eq!(same_tool.safe_z_after_tool_change_mm, None);
    assert_eq!(same_tool.clearance_z_mm, Some(13.0));
    assert_eq!(same_tool.retract_z_mm, Some(3.0));
    let blocks: Vec<_> = post.text.lines().collect();
    let mut machine = post.machine_config.clone();
    for arrival in machine.tool_change_xyz_by_line.values_mut() {
        arrival[0] += 11.0;
        arrival[1] += 13.0;
        arrival[2] -= 4.0;
    }
    let decoded = chipwise_gcode::linuxcnc::interpret(&post.text, &machine);
    assert!(decoded.diagnostics.is_empty(), "{:?}", decoded.diagnostics);
    for (change, (xy, descend)) in post.tool_changes.iter().zip([
        ("G0 X1 Y2", "G0 X1 Y2 Z3"),
        ("G0 X5 Y6", "G0 X5 Y6 Z3"),
        ("G0 X9 Y10", "G0 X9 Y10 Z3"),
    ]) {
        let start = change.length_line;
        assert_eq!(
            &blocks[start..start + 5],
            &["S1200 M3", "M8", "G0 Z8", xy, descend]
        );
        let mut moves = decoded
            .segments
            .iter()
            .filter(|segment| segment.line > start);
        let lift = moves.next().unwrap();
        let traverse = moves.next().unwrap();
        let descend = moves.next().unwrap();
        assert!(lift.is_rapid() && traverse.is_rapid() && descend.is_rapid());
        assert_eq!(lift.start_work[..2], lift.end_work[..2]);
        assert!(lift.start_work[2] < lift.end_work[2]);
        assert!((traverse.start_work[2] - 8.0).abs() < 1e-9);
        assert_eq!(traverse.start_work[2], traverse.end_work[2]);
        assert_ne!(traverse.start_work[..2], traverse.end_work[..2]);
        assert_eq!(descend.start_work[..2], descend.end_work[..2]);
        assert!((descend.end_work[2] - 3.0).abs() < 1e-9);
    }
    let last = decoded.segments.last().unwrap();
    assert!(last.is_rapid());
    assert_eq!(last.start_work[..2], last.end_work[..2]);
    assert!((last.end_work[2] - 8.).abs() < 1e-9);
    let missing = mutate(&post.text, last.line, |_| "(omitted shutdown lift)".into());
    assert_eq!(
        job.verify("linuxcnc-tcp", &options, &missing).kind,
        ErrorKind::Readback
    );
    let first_lift = post.tool_changes[0].length_line + 3;
    let missing = mutate(&post.text, first_lift, |_| "(omitted lift)".into());
    let error = job.verify("linuxcnc-tcp", &options, &missing);
    assert_eq!(error.kind, ErrorKind::Readback);
    assert_eq!(error.line, Some(first_lift));
}

#[test]
fn both_dialects_preserve_two_tool_modal_sequence_ranges_and_decode() {
    let mut job = program();
    job.names.insert("fixture-op".into(), "Machine 1 × Ø22 mm".into());
    for dialect in ["iso-tcp", "linuxcnc-tcp"] {
        let post = job.post(dialect, &options());
        let linux = dialect == "linuxcnc-tcp";
        let mut expected = vec![
            "(TOOL T3 H7 Test tool)",
            "(TOOL T8 H13 Finish tool)",
            "G21 G90 G94 G17 G91.1 G40 G80 G97",
            "G54",
        ];
        let mut item_ranges = Vec::new();
        for sequence in [
            (
                "(OP 1: Machine 1   D22 mm)",
                "T3 M6",
                "G0 B10 C12",
                "G43 H7",
                "G43.4 H7",
                &[
                    "S1200 M3",
                    "M8",
                    "G4 P0.312346",
                    "M1",
                    "G1 X5 Y4 Z6 B15 C14 G94 F120",
                ][..],
            ),
            (
                "(OP 2: Finish operation)",
                "T8 M6",
                "G0 B15 C14",
                "G43 H13",
                "G43.4 H13",
                &["S924 M4", "M7", "M9", "M0", "G1 X8 Y9 Z4 B19 C16 G94 F120"][..],
            ),
        ] {
            let start = expected.len() + 1;
            expected.push(sequence.0);
            if linux {
                expected.push("M429");
            }
            // The rotaries turn to the first move with the tool retracted,
            // before length compensation or TCP comes on.
            expected.extend([
                "G49",
                "G91 G28 Z0",
                "G90",
                sequence.1,
                sequence.2,
                if linux { sequence.3 } else { sequence.4 },
            ]);
            if linux {
                expected.push("M428");
            }
            item_ranges.push((start, expected.len()));
            for block in sequence.5 {
                expected.push(block);
                item_ranges.push((expected.len(), expected.len()));
            }
        }
        expected.push("M5");
        item_ranges.push((expected.len(), expected.len()));
        expected.push("M5 M9");
        if linux {
            expected.push("M429");
        }
        expected.extend(["G49", "M2"]);
        assert_eq!(post.text.lines().collect::<Vec<_>>(), expected, "{dialect}");
        assert_eq!(
            post.item_lines
                .iter()
                .map(|r| (r.unwrap().first, r.unwrap().last))
                .collect::<Vec<_>>(),
            item_ranges
        );
        for (i, (change, item)) in post.tool_changes.iter().zip([0, 6]).enumerate() {
            let tool_range = post.item_lines[item].unwrap();
            assert!(tool_range.contains(change.line));
            assert_eq!(
                expected[change.line - 1],
                if i == 0 { "T3 M6" } else { "T8 M6" }
            );
            assert_eq!(expected[change.retract_line.unwrap() - 1], "G91 G28 Z0");
            // The rotaries are positioned between the M6 and the length.
            assert_eq!(change.length_line, change.line + 2);
            let warning = post
                .warnings
                .iter()
                .find(|w| w.starts_with(&format!("Line {}:", change.line)))
                .unwrap();
            assert!(warning.contains("unchecked controller-managed M6"));
            assert!(warning.contains("G28 retract is unchecked"));
        }
        assert_eq!(post.tool_changes.len(), 2);
        for (i, (map, item)) in post.move_lines.iter().zip([5, 11]).enumerate() {
            assert_eq!(map.item, item);
            assert_eq!(map.operation, i);
            assert_eq!(map.lines, post.item_lines[item]);
        }
        let kin = job.machine.kinematics(&Setup::default()).unwrap();
        let sim = decode_with_tools(
            &post.text,
            &post.machine_config,
            kin.as_ref(),
            &[],
            None,
            &post.gauge_lengths,
        );
        assert!(
            sim.findings.iter().all(|f| f.severity != Severity::Error),
            "{:?}",
            sim.findings
        );
        assert_eq!(sim.tools, [3, 8]);
        assert_eq!(sim.moves.len(), 2);
        let second = sim.moves[1];
        assert_eq!(second.tool, Some(1));
        assert_eq!(second.gauge_length, 27.0);
        assert_eq!(second.op, Some(1));
        for (actual, expected) in second
            .from
            .into_iter()
            .zip([5.0, 4.0, 6.0, 0.0, 15.0, 14.0])
        {
            assert!(
                (actual - expected).abs() < 1e-9,
                "{dialect}: second tool entry {actual} vs {expected}"
            );
        }
        let parsed = interpret_with_kinematics(
            &post.text,
            &post.machine_config,
            kin.as_ref(),
            &post.gauge_lengths,
        );
        let active = parsed
            .segments
            .iter()
            .filter(|s| !s.is_dwell())
            .nth(1)
            .unwrap()
            .tool_length_offset
            .unwrap();
        assert_eq!((active.h, active.length_mm), (13, 27.0));
        assert_eq!(
            parsed
                .events
                .iter()
                .filter(|event| event.kind == EventKind::ProgramStop)
                .count(),
            2
        );
    }
}

#[test]
fn each_operation_reports_only_the_spindle_speeds_its_own_feed_moves_run_at() {
    let job = program();
    for dialect in ["iso-tcp", "linuxcnc-tcp"] {
        let post = job.post(dialect, &options());
        assert_eq!(post.spindle_speeds_rpm.len(), 2, "{dialect}");
        // The speeds come from the actual rounded spindle commands.
        for (speeds, commanded) in post.spindle_speeds_rpm.iter().zip([1200., 924.]) {
            assert_eq!(speeds.len(), 1, "{dialect}: {speeds:?}");
            assert!(
                (speeds[0] - commanded).abs() < 1e-6,
                "{dialect}: {speeds:?}"
            );
        }
    }
}

#[test]
fn modal_readback_rejects_event_feed_offset_and_tcp_mutations_at_the_source_line() {
    let job = program();
    for dialect in ["iso-tcp", "linuxcnc-tcp"] {
        let post = job.post(dialect, &options());
        let find = |prefix: &str| {
            post.text
                .lines()
                .position(|line| line.starts_with(prefix))
                .unwrap()
                + 1
        };
        let m6_off = post.item_lines[6].unwrap().first + 1;
        let mut edits = vec![
            (find("S1200"), "S1200 M4", 1),
            (find("S924"), "S923 M4", 7),
            (find("M8"), "(missing flood)", 2),
            (find("M8"), "M7", 2),
            (find("M1"), "(missing optional stop)", 4),
            (find("M1"), "M0", 4),
            (find("M0"), "(missing mandatory stop)", 10),
            (find("M9"), "(missing coolant off)", 9),
            (find("G54"), "G55", 5),
            (find("G4 P"), "G4 P0.5", 3),
            (find("G1 X5"), "G1 X5 Y4 Z6 B15 C14 G94 F121", 5),
            (m6_off, "(missing TCP cancellation before M6)", 6),
        ];
        if dialect == "iso-tcp" {
            edits.push((find("G43.4 H7"), "G43 H7", 0));
        }
        for (line, replacement, item) in edits {
            let edit = mutate(&post.text, line, |_| replacement.into());
            let error = job.verify(dialect, &options(), &edit);
            assert_eq!(
                error.kind,
                ErrorKind::Readback,
                "{dialect}/{replacement}: {error}"
            );
            assert_eq!(error.line, Some(line), "{dialect}/{replacement}: {error}");
            assert_eq!(error.item, Some(item), "{dialect}/{replacement}: {error}");
            assert_eq!(
                error.operation.as_deref(),
                Some(if item < 6 { "fixture-op" } else { "finish" }),
                "{error}"
            );
        }
    }
}

#[test]
fn table_indexes_at_clearance_and_approaches_the_new_tools_own_start() {
    use chipwise_toolpath::{Clearance, Pose, RepositionReason};
    for (profile, dialect, index, home) in [
        ("xyza-table", "linuxcnc-pivot", "G0 A28", "G0 A0"),
        ("xyzac-table-table", "linuxcnc-tcp", "G0 C0 A28", "G0 C0 A0"),
        ("xyzac-table-table", "iso-tcp", "G0 C0 A28", "G0 C0 A0"),
    ] {
        let mut job = Job::new(profile, Vec::new());
        job.machine = job.machine.without_bodies();
        job.tools.extend(program().tools);
        job.setup.work_offset = Some([0.1, 0.2, 0.3]);
        job.setup.gauge_lengths.insert("tool-b".into(), 48.);
        job.options.table_clearance_z = Some(60.);
        let kin = job.machine.kinematics(&job.setup).unwrap();
        let mut paths = Vec::<Toolpath>::new();
        for (name, tool, a, x) in [
            ("first", "tool", 0., 3.),
            ("bore", "tool-b", 28., 8.),
            ("last", "tool-b", 47., 13.),
        ] {
            let joints = [x, 7., 32., a, 0., 0.];
            let start = kin.forward(joints);
            let axis = Unit3::new(Point3::from_array(start.axis)).unwrap();
            let tip = Point3::from_array(start.tip);
            let mut spans = vec![Span::Event(MachineEvent::Spindle {
                rpm: 1200.,
                direction: SpindleDirection::Cw,
            })];
            if let Some(previous) = paths.last() {
                spans.push(Span::Reposition {
                    from: previous.end_pose().unwrap(),
                    to: Pose { tip, axis },
                    via: Clearance::Sphere {
                        center: Point3::new(0., 0., 20.),
                        radius: 20.,
                    },
                    reason: RepositionReason::OrientationChange,
                });
            }
            spans.push(Span::ConstantAxis {
                axis,
                moves: vec![Move {
                    curve: Curve3::line(tip, tip - axis.get()).unwrap(),
                    kind: MoveKind::Plunge,
                    feed: Feed::PerMinute(120.),
                    tag: Default::default(),
                }],
            });
            paths.push(Toolpath {
                op: OpId(name.into()),
                tool: ToolId(tool.into()),
                spans,
                tolerance: Default::default(),
            });
            job.options
                .indexed_rotaries
                .insert(name.into(), [0., 0., 0., a, 0., 0.]);
        }
        job.lowered = lower(
            &paths,
            &job.machine,
            &job.setup,
            &job.options,
            Some(&EntryClearance(-200.)),
        )
        .unwrap();
        let mut turns = 0;
        for motion in job.lowered.moves().filter(|m| m.from[3] != m.to[3]) {
            // The new tool arrives at A28. Only the same-tool index
            // from 28 to 47 turns in the lowered path.
            assert_eq!(motion.op, 2);
            let projected = |j: [f64; 6]| kin.joints_for_tip([j[0], j[1], j[2]], j, 48.);
            let from = projected(motion.from);
            let to = projected(motion.to);
            assert!(from[2] >= 60. - 1e-8);
            assert!((0..3).all(|i| (from[i] - to[i]).abs() < 1e-8));
            turns += 1;
        }
        assert!(turns > 0);
        let exit = job.lowered.moves().last().unwrap().to;
        assert!((kin.joints_for_tip([exit[0], exit[1], exit[2]], exit, 48.)[2] - 60.).abs() < 1e-8);
        let posted = job.post(dialect, &options());
        let blocks: Vec<_> = posted.text.lines().collect();
        assert_eq!(posted.tool_changes.len(), 2);
        let mut grouped = posted.decoded_moves.iter().filter(|m| m.index_steps > 1);
        if dialect == "linuxcnc-pivot" {
            let turn = grouped.next().expect("one joint-mode index");
            assert_eq!(blocks[turn.line - 1], "G0 A47");
            assert_eq!(turn.index_steps, turns);
            assert!(turns > 1);
            for entry in &posted.move_lines[turn.move_index..turn.move_index + turns] {
                let lines = entry.lines.unwrap();
                assert_eq!((lines.first, lines.last), (turn.line, turn.line));
                assert_eq!(entry.operation, 2);
            }
            let altered = mutate(&posted.text, turn.line, |_| "G0 A48".into());
            assert_eq!(
                job.verify(dialect, &options(), &altered).kind,
                ErrorKind::Readback
            );
        }
        assert!(
            grouped.next().is_none(),
            "TCP must keep its part-frame chords"
        );
        for change in &posted.tool_changes {
            let line = change.line;
            assert_eq!(&blocks[line - 3..line - 1], &["G91 G28 Z0", "G90"]);
            assert_eq!(blocks[line + 2], "G0 Z60");
            if change.number == 8 {
                assert_eq!(blocks[line], index);
                assert_eq!(blocks[line + 3], "G0 X8 Y7");
                if dialect == "linuxcnc-tcp" {
                    assert_eq!(blocks[line + 4], "M428");
                }
            }
        }
        let return_line = *posted.rotary_position_lines.last().unwrap();
        assert_eq!(blocks[return_line - 1], home);
        let simulation = decode_with_tools(
            &posted.text,
            &posted.machine_config,
            kin.as_ref(),
            &[],
            None,
            &posted.gauge_lengths,
        );
        assert!(
            simulation
                .findings
                .iter()
                .all(|f| f.severity != Severity::Error),
            "{:?}",
            simulation.findings
        );
        let returned = simulation.move_at_line(return_line).unwrap();
        assert!(
            (returned.from[2] - 60.).abs() < 0.001,
            "{dialect} {:?}",
            returned.from
        );
        assert_eq!(returned.from[..3], returned.to[..3]);
        assert_eq!(returned.to[3], 0.);
        let changed = mutate(&posted.text, return_line, |_| "G0 A1".into());
        assert_eq!(
            job.verify(dialect, &options(), &changed).kind,
            ErrorKind::Readback
        );
        // Independent posting must reject a lowered program missing its
        // final withdrawal even if the preceding tool changes all parked.
        job.lowered.items.pop().unwrap();
        let bad = chipwise_post::tcp::post(
            &job.request(),
            chipwise_post::tcp::lookup(dialect).unwrap().as_ref(),
            &options(),
        )
        .unwrap_err();
        assert!(
            bad.message.contains("Retract above table clearance"),
            "{bad}"
        );
    }
}

#[test]
fn ordinary_feeds_are_rounded_modal_and_read_back_at_the_commanded_speed() {
    let point = |x| [x, 0., 0., 0., 0., 0.];
    let mut moves = vec![LoweredItem::Event(MachineEvent::Spindle {
        rpm: 3565.070725,
        direction: SpindleDirection::Cw,
    })];
    for (i, feed) in [178.253536, 178.253536, 200.7, 0.125]
        .into_iter()
        .enumerate()
    {
        let mut m = movement(TcpMotion::Linear, point(i as f64), point(i as f64 + 1.));
        m.feed = Feed::PerMinute(feed);
        m.spindle_rpm = Some(3565.070725);
        moves.push(LoweredItem::Move(m));
    }
    let job = Job::new("xyz", moves);
    for dialect in ["iso-tcp", "linuxcnc-tcp"] {
        let posted = job.post(dialect, &Options::default());
        assert!(posted.text.contains("S3565 M3"));
        assert!(
            posted.text.contains(
                "G1 X1 Y0 Z0 G94 F178\nG1 X2 Y0 Z0\nG1 X3 Y0 Z0 F201\nG1 X4 Y0 Z0 F0.125\n"
            ),
            "{}",
            posted.text
        );
        let changed = posted.text.replace("G1 X2 Y0 Z0", "G1 X2 Y0 Z0 F179");
        let error = job.verify(dialect, &Options::default(), &changed);
        assert_eq!(error.kind, ErrorKind::Readback);
        assert_eq!(error.line, Some(posted.move_lines[1].lines.unwrap().first));
    }
}
