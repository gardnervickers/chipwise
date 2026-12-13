//! Multi-tool sequencing and readback failures for authored modal events.

use chipwise_gcode::contract::{EventKind, Severity};
use chipwise_geom::{Aabb3, Curve3, Point3, Unit3, Vec3};
use chipwise_kinematics::{
    IDENTITY, Joints, LoweredReposition, LoweredTool, LoweringError, PoseClearance, Setup,
    TcpMotion, lower,
    lower::{Floor, SetupEnvelope},
};
use chipwise_sim::motion::{decode_with_tools, interpret_with_kinematics};
use chipwise_toolpath::{
    Clearance, CoolantMode, Feed, MachineEvent, Move, MoveKind, MoveTag, RepositionReason, Span,
    SpindleDirection, Toolpath,
};

use super::{
    ErrorKind, Job, LoweredItem, OpId, Options, ToolAssignment, ToolId, WorkOffset, mount_rx,
    movement, mutate,
};

/// A table with one rotary, through TCP in both dialects and through the
/// pivot post.
const TABLES: [(&str, &str); 3] = [
    ("xyza-table-tcp", "linuxcnc-tcp"),
    ("xyza-table-tcp", "iso-tcp"),
    ("xyza-table", "linuxcnc-pivot"),
];

/// Hold the fixture operation's rapids to a part-frame plane.
fn hold(job: &mut Job, normal: Unit3, height: f64) {
    job.options
        .rapid_clearance_by_op
        .insert("fixture-op".into(), Some(Floor { normal, height }));
}

/// Mark a lowered rapid as checked by the linker.
fn certify(job: &mut Job, item: usize) {
    let LoweredItem::Move(rapid) = &mut job.lowered.items[item] else {
        unreachable!();
    };
    rapid.tag = Some(MoveTag {
        rapid_clearance_certified: true,
        ..Default::default()
    });
}

/// The readback's refusal of the program the post writes for `job`.
fn refused(job: &Job, dialect: &str) -> chipwise_post::tcp::Error {
    chipwise_post::tcp::post(
        &job.request(),
        chipwise_post::tcp::lookup(dialect).unwrap().as_ref(),
        &Options::default(),
    )
    .unwrap_err()
}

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
    hold(&mut job, Unit3::Z, 15.0);
    let error = job.verify("linuxcnc-tcp", &options, &historical.text);
    assert_eq!(error.kind, ErrorKind::Readback);
    assert_eq!(error.line, Some(line));
    assert!(error.message.contains("has no clearance certificate"));

    certify(&mut job, 1);
    assert_eq!(job.post("linuxcnc-tcp", &options).text, historical.text);
}

/// The same low rapid across the tool axis with a table locked at its
/// zero index, where the tool moves over the part as on a fixed-axis
/// machine: with TCP on, and through the pivot post.
#[test]
fn locked_rotary_readback_requires_a_certificate_for_low_lateral_rapid() {
    let from = [-4.365, 9.7804, 0.0797, 0.0, 0.0, 0.0];
    let to = [-4.3688, 9.9998, 0.0797, 0.0, 0.0, 0.0];
    for (profile, dialect) in TABLES {
        let mut job = Job::new(
            profile,
            vec![
                super::line([from[0], from[1], -19.8, 0.0, 0.0, 0.0], from),
                LoweredItem::Move(movement(TcpMotion::Rapid, from, to)),
            ],
        );
        let options = Options::default();
        let historical = job.post(dialect, &options);
        let line = historical.move_lines[1].lines.unwrap().first;
        hold(&mut job, Unit3::Z, 15.0);
        let error = job.verify(dialect, &options, &historical.text);
        assert_eq!(error.kind, ErrorKind::Readback, "{profile} {dialect}");
        assert_eq!(error.line, Some(line), "{profile} {dialect}");
        assert!(
            error.message.contains("has no clearance certificate"),
            "{profile} {dialect}: {error}"
        );
        // Held to a clearance with no level and no setup bounds, nothing
        // says where the rapid is clear: it is refused, not passed.
        job.options
            .rapid_clearance_by_op
            .insert("fixture-op".into(), None);
        let error = job.verify(dialect, &options, &historical.text);
        assert_eq!(error.line, Some(line), "{profile} {dialect}");
        assert!(
            error.message.contains("does not bound"),
            "{profile} {dialect}: {error}"
        );

        hold(&mut job, Unit3::Z, 15.0);
        certify(&mut job, 1);
        assert_eq!(job.post(dialect, &options).text, historical.text);
    }
}

/// A 40 x 20 x 20 mm block about the part origin, and a jaw at its end
/// that tools keep 2 mm from.
fn block_and_jaw() -> SetupEnvelope {
    SetupEnvelope {
        stock: Aabb3 {
            min: Point3::new(-20., -10., -10.),
            max: Point3::new(20., 10., 10.),
        },
        bar: None,
        obstacles: vec![(
            Aabb3 {
                min: Point3::new(-26., -14., -12.),
                max: Point3::new(-20., 14., 6.),
            }
            .into(),
            2.,
        )],
    }
}

/// The greatest height along `axis` of every corner of the stock and point
/// of the jaw's hull, with the distance kept from the jaw.
fn highest_corner(envelope: &SetupEnvelope, axis: Unit3) -> f64 {
    let corners = |bounds: Aabb3| {
        (0..8).map(move |corner| {
            let pick = |bit: usize, low: f64, high: f64| {
                if corner & (1 << bit) == 0 { low } else { high }
            };
            axis.get().dot(Point3::new(
                pick(0, bounds.min.x, bounds.max.x),
                pick(1, bounds.min.y, bounds.max.y),
                pick(2, bounds.min.z, bounds.max.z),
            ))
        })
    };
    envelope
        .obstacles
        .iter()
        .flat_map(|(hull, margin)| {
            hull.points()
                .iter()
                .map(move |&point| axis.get().dot(point) + margin)
        })
        .chain(corners(envelope.stock))
        .fold(f64::NEG_INFINITY, f64::max)
}

/// Feed down the tool axis to 6 mm under `floor`, cross the axis there,
/// rise along the axis to the floor and cross back on it. Heights are
/// along `axis` from the part origin.
fn crossings(axis: Unit3, rotary: [f64; 3], floor: f64) -> Vec<LoweredItem> {
    let across = axis.any_orthonormal_pair().0.get();
    let at = |along: f64, height: f64| -> Joints {
        let tip = across * along + axis.get() * height;
        [tip.x, tip.y, tip.z, rotary[0], rotary[1], rotary[2]]
    };
    let rapid = |from, to| LoweredItem::Move(movement(TcpMotion::Rapid, from, to));
    vec![
        super::line(at(-5., floor + 2.), at(-5., floor - 6.)),
        rapid(at(-5., floor - 6.), at(5., floor - 6.)),
        rapid(at(5., floor - 6.), at(5., floor)),
        rapid(at(5., floor), at(-5., floor)),
    ]
}

/// The same four moves over the same block: with a table locked at an
/// index, under an upright and a tilted mounting, and on a fixed-axis
/// machine mounted so that its Z is that index's tool axis. Every post
/// states them in its own words, and every readback holds them to the same
/// part-frame planes: the crossing 6 mm under the setup's clearance needs
/// the linker's certificate, the rapid along the axis and the crossing on
/// the clearance need none, and a level the operation asks for 5 mm
/// higher takes the second crossing too.
#[test]
fn indexed_and_fixed_axis_readbacks_hold_a_rapid_to_the_same_clearance() {
    let envelope = block_and_jaw();
    let tilted = mount_rx(0.2, [3., -2., 4.]);
    for (profile, dialect) in TABLES {
        for (mounting, angle) in [
            (IDENTITY, 28.),
            (IDENTITY, 90.),
            (IDENTITY, 200.),
            (tilted, 28.),
            (tilted, 90.),
        ] {
            let mut indexed = Job::new(profile, Vec::new());
            indexed.setup.work_from_part = mounting;
            let kin = indexed.machine.kinematics(&indexed.setup).unwrap();
            let axis = kin.forward([0., 0., 0., angle, 0., 0.]).axis;
            let axis = Unit3::new(Vec3::from_array(axis)).unwrap();
            let top = highest_corner(&envelope, axis);
            assert!((envelope.top(axis) - top).abs() < 1e-12);
            // The withdrawal distance of the default lowering options.
            let floor = top + 10.;
            indexed.lowered.items = crossings(axis, [angle, 0., 0.], floor);
            let (x, y) = axis.any_orthonormal_pair();
            let [x, y, z] = [x, y, axis].map(|row| row.get().to_array());
            let mut fixed = Job::new("xyz", crossings(axis, [0.; 3], floor));
            fixed.setup.work_from_part = [
                x[0], x[1], x[2], 7., y[0], y[1], y[2], -3., z[0], z[1], z[2], 5., 0., 0., 0., 1.,
            ];
            for (name, mut job, dialect) in [
                ("indexed", indexed, dialect),
                ("fixed", fixed, "linuxcnc-tcp"),
            ] {
                let context = format!("{name} {profile} {dialect} A{angle}");
                let options = Options::default();
                job.options.setup_envelope = Some(envelope.clone());
                let free = job.post(dialect, &options);
                let [low, level] = [1, 3].map(|i| free.move_lines[i].lines.unwrap().first);
                job.options
                    .rapid_clearance_by_op
                    .insert("fixture-op".into(), None);
                let error = refused(&job, dialect);
                assert_eq!(
                    (error.kind, error.line, error.item),
                    (ErrorKind::Readback, Some(low), Some(1)),
                    "{context}: {error}"
                );
                assert!(
                    error.message.contains("has no clearance certificate"),
                    "{context}: {error}"
                );
                certify(&mut job, 1);
                assert_eq!(job.post(dialect, &options).text, free.text, "{context}");

                hold(&mut job, axis, floor + 5.);
                let error = refused(&job, dialect);
                assert_eq!(
                    (error.kind, error.line, error.item),
                    (ErrorKind::Readback, Some(level), Some(3)),
                    "{context}: {error}"
                );
                certify(&mut job, 3);
                assert_eq!(job.post(dialect, &options).text, free.text, "{context}");
            }
        }
    }
}

/// One operation crosses low at A0, turns the table to A90 with the tool
/// down, and crosses again there. Each crossing is held to the setup's top
/// along the tool axis of its own index: 10 mm up at A0 and 30 mm out at
/// A90, whatever its work Z. The turn between them is not fixed-axis
/// motion and is not held to either.
#[test]
fn mixed_locked_and_turning_rapids_are_held_at_each_index_and_not_through_the_turn() {
    let envelope = SetupEnvelope {
        stock: Aabb3 {
            min: Point3::new(-20., -30., -10.),
            max: Point3::new(20., 30., 10.),
        },
        bar: None,
        obstacles: Vec::new(),
    };
    for (profile, dialect) in TABLES {
        let mut job = Job::new(profile, Vec::new());
        let kin = job.machine.kinematics(&job.setup).unwrap();
        let axis = |angle: f64| Vec3::from_array(kin.forward([0., 0., 0., angle, 0., 0.]).axis);
        let (up, side) = (axis(0.), axis(90.));
        assert_eq!(envelope.top(Unit3::new(up).unwrap()), 10.);
        assert!((envelope.top(Unit3::new(side).unwrap()) - 30.).abs() < 1e-12);
        let pose = |tip: Vec3, angle: f64| -> Joints { [tip.x, tip.y, tip.z, angle, 0., 0.] };
        let upright = |along: f64, height: f64| pose(Vec3::X * along + up * height, 0.);
        let turned = |along: f64, height: f64, z: f64| {
            pose(Vec3::X * along + side * height + Vec3::Z * z, 90.)
        };
        let rapid = |from, to| movement(TcpMotion::Rapid, from, to);
        job.lowered.items = vec![
            super::line(upright(-5., 25.), upright(-5., 15.)),
            // 5 mm under the clearance at A0.
            LoweredItem::Move(rapid(upright(-5., 15.), upright(5., 15.))),
            LoweredItem::Reposition(LoweredReposition {
                reason: RepositionReason::OrientationChange,
                via: Clearance::Sphere {
                    center: Point3::ZERO,
                    radius: 60.,
                },
                expanded: vec![rapid(upright(5., 15.), turned(5., 35., 50.))],
            }),
            // 5 mm under the clearance at A90, at work Z50.
            LoweredItem::Move(rapid(turned(5., 35., 50.), turned(-5., 35., 50.))),
            LoweredItem::Move(rapid(turned(-5., 35., 50.), turned(-5., 45., 50.))),
            // 5 mm over the clearance at A90, down to work Z-8.
            LoweredItem::Move(rapid(turned(-5., 45., 50.), turned(5., 45., -8.))),
        ];
        let options = Options::default();
        let free = job.post(dialect, &options);
        let lines = |index: usize| free.move_lines[index].lines.unwrap();
        let turn = free.text.lines().nth(lines(2).last - 1).unwrap();
        assert!(turn.starts_with("G0 ") && turn.contains("A90"), "{turn}");

        job.options.setup_envelope = Some(envelope.clone());
        job.options
            .rapid_clearance_by_op
            .insert("fixture-op".into(), None);
        for crossing in [1, 3] {
            let error = refused(&job, dialect);
            assert_eq!(
                (error.kind, error.line, error.item),
                (
                    ErrorKind::Readback,
                    Some(lines(crossing).first),
                    Some(crossing)
                ),
                "{profile} {dialect}: {error}"
            );
            assert!(
                error.message.contains("has no clearance certificate"),
                "{profile} {dialect}: {error}"
            );
            certify(&mut job, crossing);
        }
        assert_eq!(job.post(dialect, &options).text, free.text);
    }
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
    hold(&mut job, Unit3::Z, floor);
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
    use chipwise_toolpath::Pose;
    for (profile, dialect, index) in [
        ("xyza-table", "linuxcnc-pivot", "G0 A28"),
        ("xyzac-table-table", "linuxcnc-tcp", "G0 C0 A28"),
        ("xyzac-table-table", "iso-tcp", "G0 C0 A28"),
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
        assert_eq!(
            posted.rotary_position_lines.len(),
            posted.tool_changes.len()
        );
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
        assert_eq!(simulation.moves.last().unwrap().to[3], 47.);
        let changed = posted.text.replace("M5 M9", "M5 M9\nG0 A0");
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
    // The same moves and a feed per revolution, which the speed scales.
    let mut per_rev = movement(TcpMotion::Linear, point(4.), point(5.));
    per_rev.feed = Feed::PerRevolution(0.05);
    per_rev.spindle_rpm = Some(3565.070725);
    let mut synchronized = moves.clone();
    synchronized.push(LoweredItem::Move(per_rev));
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
        // Read back, the cuts run at the commanded speed and feeds, the
        // block without F at the feed in force.
        assert_eq!(posted.spindle_speeds_rpm, [vec![3565.]]);
        assert_eq!(posted.cut_feeds[0].listed, [178., 201., 0.125]);
        let changed = posted.text.replace("G1 X2 Y0 Z0", "G1 X2 Y0 Z0 F179");
        let error = job.verify(dialect, &Options::default(), &changed);
        assert_eq!(error.kind, ErrorKind::Readback);
        assert_eq!(error.line, Some(posted.move_lines[1].lines.unwrap().first));
        let changed = posted.text.replace("S3565 M3", "S3566 M3");
        let error = job.verify(dialect, &Options::default(), &changed);
        assert_eq!(error.kind, ErrorKind::Readback);
    }
    let job = Job::new("xyz", synchronized);
    for dialect in ["iso-tcp", "linuxcnc-tcp"] {
        let posted = job.post(dialect, &Options::default());
        assert!(posted.text.contains("S3565.070725 M3"), "{}", posted.text);
        assert!(
            posted.text.contains("G1 X1 Y0 Z0 G94 F178\n"),
            "{}",
            posted.text
        );
        assert!(posted.text.contains("G95 F0.05"), "{}", posted.text);
        assert_eq!(posted.spindle_speeds_rpm, [vec![3565.070725]]);
    }
}

/// The table rotates about X. At a held, nonzero index both TCP and pivot
/// words therefore describe the same distances along X. A change of feed or
/// direction still needs its own station, even on that same straight line.
#[test]
fn locked_index_preserves_feed_and_reversal_stations_through_readback() {
    for (profile, dialect) in TABLES {
        let mut job = Job::new(profile, vec![]);
        job.machine = job.machine.without_bodies();
        job.setup.work_offset = Some([0.125, -0.625, 0.25]);
        job.options.table_clearance_z = Some(60.);
        let joints = [4., 7., 32., 28., 0., 0.];
        let pose = job.machine.kinematics(&job.setup).unwrap().forward(joints);
        let tip = Point3::from_array(pose.tip);
        let axis = Unit3::new(Vec3::from_array(pose.axis)).unwrap();
        let points = [0., 2., 6., 11., 9.];
        let moves = points
            .windows(2)
            .zip([240., 240., 180., 180.])
            .map(|(x, feed)| Move {
                curve: Curve3::line(tip + x[0] * Vec3::X, tip + x[1] * Vec3::X).unwrap(),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(feed),
                tag: Default::default(),
            })
            .collect();
        let path = Toolpath {
            op: OpId("fixture-op".into()),
            tool: ToolId("tool".into()),
            spans: vec![
                Span::Event(MachineEvent::Spindle {
                    rpm: 3000.,
                    direction: SpindleDirection::Cw,
                }),
                Span::ConstantAxis { axis, moves },
            ],
            tolerance: Default::default(),
        };
        job.options
            .indexed_rotaries
            .insert(path.op.0.clone(), joints);
        job.lowered = lower(
            &[path],
            &job.machine,
            &job.setup,
            &job.options,
            Some(&EntryClearance(-200.)),
        )
        .unwrap();
        let posted = job.post(dialect, &Options::default());
        assert!(posted.checks.max_tip_error_mm < 0.01, "{dialect}");
        let cuts: Vec<_> = job
            .lowered
            .moves()
            .filter(|m| m.semantic == MoveKind::Cut)
            .collect();
        assert_eq!(cuts.len(), 3, "{dialect}");
        assert_eq!(
            cuts[0].sources().map(|s| s.index).collect::<Vec<_>>(),
            [0, 1]
        );
        for (station, feed) in [(6., 240.), (11., 180.), (9., 180.)] {
            assert!(
                cuts.iter().any(|m| (m.to[0] - tip.x - station).abs() < 1e-8
                    && m.feed == Feed::PerMinute(feed)
                    && m.from[3] == 28.
                    && m.to[3] == 28.),
                "{dialect}: {cuts:?}"
            );
        }
    }
}
