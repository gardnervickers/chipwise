#![forbid(unsafe_code)]

use std::{
    collections::BTreeMap,
    f64::consts::{FRAC_PI_2, TAU},
};

use chipwise_geom::{Curve3, Point3, Unit3, Vec3};
use chipwise_kinematics::{
    Joints, LowerOptions, Lowered, LoweredItem, LoweredTool, MachineModel, Setup, Source,
    TcpMotion, TcpMove, lower, profiles,
};
use chipwise_post::{
    WorkOffset,
    tcp::{self, ErrorKind, Options, Orientation, Posted, Request, ToolAssignment},
};
use chipwise_sim::motion::{
    Interpolation, MoveKind as SimMove, decode_with_tools, interpret_with_kinematics,
};
use chipwise_toolpath::{
    CoolantMode, CycleKind, Feed, HoleCycle, HoleTarget, MachineEvent, Move, MoveKind, OpId, Span,
    SpindleDirection, ToolId, Toolpath,
};

#[path = "tcp/block_traces.rs"]
mod block_traces;
#[path = "tcp/cycles.rs"]
mod cycles;
#[path = "tcp/events.rs"]
mod events;
#[path = "tcp/pivot.rs"]
mod pivot;
#[path = "tcp/simultaneous.rs"]
mod simultaneous;
#[path = "tcp/spline.rs"]
mod spline;
#[path = "tcp/straight.rs"]
mod straight;
#[path = "tcp/stretches.rs"]
mod stretches;
#[path = "tcp/timing.rs"]
mod timing;
#[path = "tcp/wear.rs"]
mod wear;

struct Job {
    machine: MachineModel,
    setup: Setup,
    lowered: Lowered,
    tools: BTreeMap<String, ToolAssignment>,
    names: BTreeMap<String, String>,
    options: LowerOptions,
    work_offset: WorkOffset,
}

impl Job {
    fn new(profile: &str, items: Vec<LoweredItem>) -> Self {
        Self {
            machine: profiles::named(profile).unwrap(),
            setup: Setup {
                work_offset: Some([0.; 3]),
                gauge_lengths: [("tool".into(), 12.0)].into(),
                ..Setup::default()
            },
            lowered: Lowered {
                items,
                tools: vec![LoweredTool {
                    id: ToolId("tool".into()),
                    gauge_length: Some(12.0),
                }],
                ops: vec![OpId("fixture-op".into())],
                ..Lowered::default()
            },
            tools: [(
                "tool".into(),
                ToolAssignment {
                    number: 3,
                    length_register: 7,
                    comment: Some("Test tool".into()),
                },
            )]
            .into(),
            names: [("fixture-op".into(), "Fixture operation".into())].into(),
            work_offset: WorkOffset::G59_3,
            options: LowerOptions {
                axis_lever: 50.0,
                ..LowerOptions::default()
            },
        }
    }

    fn request(&self) -> Request<'_> {
        Request {
            lowered: &self.lowered,
            machine: &self.machine,
            setup: &self.setup,
            tools: &self.tools,
            operation_names: &self.names,
            work_offset: self.work_offset,
            header_comments: &[],
            lowering_options: Some(&self.options),
        }
    }

    fn post(&self, id: &str, options: &Options) -> Posted {
        tcp::post(&self.request(), tcp::lookup(id).unwrap().as_ref(), options).unwrap()
    }

    fn verify(&self, id: &str, options: &Options, text: &str) -> tcp::Error {
        tcp::verify_text(
            &self.request(),
            tcp::lookup(id).unwrap().as_ref(),
            options,
            text,
        )
        .unwrap_err()
    }
}

fn movement(motion: TcpMotion, from: Joints, to: Joints) -> TcpMove {
    let rapid = motion == TcpMotion::Rapid;
    TcpMove {
        motion,
        semantic: if rapid {
            MoveKind::Rapid
        } else {
            MoveKind::Cut
        },
        from,
        to,
        feed: if rapid {
            Feed::Rapid
        } else {
            Feed::PerMinute(120.0)
        },
        spindle_rpm: None,
        start_s: 0.0,
        duration_s: 2.0,
        achievable_duration_s: None,
        tool: 0,
        op: 0,
        stations: Box::default(),
        source: Source { span: 2, index: 4 },
        tag: None,
        flags: Default::default(),
    }
}

fn line(from: Joints, to: Joints) -> LoweredItem {
    LoweredItem::Move(movement(TcpMotion::Linear, from, to))
}

fn mount_rx(theta: f64, translation: [f64; 3]) -> [f64; 16] {
    let [x, y, z] = translation;
    let (s, c) = theta.sin_cos();
    [1., 0., 0., x, 0., c, -s, y, 0., s, c, z, 0., 0., 0., 1.]
}

fn mutate(text: &str, line: usize, edit: impl FnOnce(&str) -> String) -> String {
    let mut lines: Vec<_> = text.lines().map(str::to_owned).collect();
    lines[line - 1] = edit(&lines[line - 1]);
    lines.join("\n") + "\n"
}

fn at(error: tcp::Error, kind: ErrorKind, line: Option<usize>, item: usize) {
    assert_eq!(error.kind, kind, "{error}");
    assert_eq!(error.operation.as_deref(), Some("fixture-op"), "{error}");
    assert_eq!(error.line, line, "{error}");
    assert_eq!(error.item, Some(item), "{error}");
    assert!(error.location.is_some(), "{error}");
}

#[test]
fn linuxcnc_xyz_canonical_facing_snapshot() {
    let top = Point3::new(0.0, 0.0, 5.0);
    let depth = Point3::new(0.0, 0.0, -0.5);
    let cut_end = Point3::new(10.0, 0.0, -0.5);
    let exit = Point3::new(10.0, 0.0, 5.0);
    let movement = |from, to, kind, feed| Move {
        curve: Curve3::line(from, to).unwrap(),
        kind,
        feed,
        tag: Default::default(),
    };
    let path = Toolpath {
        op: OpId("face-top".into()),
        tool: ToolId("flat-6".into()),
        spans: vec![
            Span::Event(MachineEvent::ToolChange {
                tool: ToolId("flat-6".into()),
                number: 4,
                length_register: 4,
            }),
            Span::Event(MachineEvent::Spindle {
                rpm: 16_000.0,
                direction: SpindleDirection::Cw,
            }),
            Span::Event(MachineEvent::Coolant(CoolantMode::Flood)),
            Span::ConstantAxis {
                axis: Unit3::new(Vec3::new(0.0, 0.0, 1.0)).unwrap(),
                moves: vec![
                    movement(top, depth, MoveKind::Plunge, Feed::PerMinute(120.0)),
                    movement(depth, cut_end, MoveKind::Cut, Feed::PerMinute(800.0)),
                    movement(cut_end, exit, MoveKind::Rapid, Feed::Rapid),
                ],
            },
        ],
        tolerance: Default::default(),
    };
    let machine = profiles::named("xyz").unwrap();
    let setup = Setup {
        work_offset: Some([0.0; 3]),
        start_joints: Some([0.0, 0.0, 5.0, 0.0, 0.0, 0.0]),
        gauge_lengths: [("flat-6".into(), 12.0)].into(),
        ..Setup::default()
    };
    let options = LowerOptions::default();
    let lowered = lower(&[path], &machine, &setup, &options, None).unwrap();
    let request = Request {
        lowered: &lowered,
        machine: &machine,
        setup: &setup,
        tools: &[(
            "flat-6".into(),
            ToolAssignment {
                number: 4,
                length_register: 4,
                comment: Some("6 mm flat end mill".into()),
            },
        )]
        .into(),
        operation_names: &[("face-top".into(), "Face top".into())].into(),
        work_offset: WorkOffset::G54,
        header_comments: &["Facing coupon".into()],
        lowering_options: Some(&options),
    };
    let dialect = tcp::lookup("linuxcnc-tcp").unwrap();
    let output = tcp::post(&request, dialect.as_ref(), &Options::default()).unwrap();

    assert_eq!(output.text, include_str!("fixtures/tcp/xyz-facing.ngc"));
    assert_eq!(output.decoded_moves.len(), 3);
    assert!(output.checks.max_tip_error_mm < 1e-8);
}

#[test]
fn xyz_uses_plain_length_and_preserves_xy_helix() {
    let item = LoweredItem::Move(movement(
        TcpMotion::Arc {
            center: [0., 0., 1.],
            normal: [0., 0., 1.],
            sweep: TAU + FRAC_PI_2,
        },
        [3., 0., 1., 0., 0., 0.],
        [0., 3., 4., 0., 0., 0.],
    ));
    let job = Job::new("xyz", vec![item]);
    for dialect in ["iso-tcp", "linuxcnc-tcp"] {
        let post = job.post(dialect, &Options::default());
        assert!(post.text.contains("G43 H7"));
        for block in post.text.lines().filter(|line| !line.starts_with('(')) {
            assert!(
                !block
                    .split_ascii_whitespace()
                    .any(|w| w.starts_with(['A', 'B', 'C'])
                        || matches!(w, "G43.4" | "G43.5" | "M428" | "M429"))
            );
        }
        assert!(post.text.contains("G17 G3 X0 Y3 Z4 I-3 J0 P2"));
        assert_eq!(post.checks.arcs, 1);
        assert!(post.checks.max_tip_error_mm < 1e-8);
        let kin = job.machine.kinematics(&Setup::default()).unwrap();
        let sim = decode_with_tools(
            &post.text,
            &post.machine_config,
            kin.as_ref(),
            &[],
            None,
            &post.gauge_lengths,
        );
        assert_eq!(sim.moves.len(), 1);
        assert_eq!(sim.moves[0].interp, Interpolation::Joint);
        assert!(
            matches!(sim.moves[0].kind, SimMove::Arc { sweep, .. } if (sweep - TAU - FRAC_PI_2).abs() < 1e-10)
        );
        assert_eq!(sim.moves[0].to[2] - sim.moves[0].from[2], 3.0);
    }
}

#[test]
fn both_angle_dialects_and_iso_vector_use_configured_transitions() {
    let job = Job::new(
        "xyza-table-tcp",
        vec![line([0.; 6], [4., 3., 2., 20., 0., 0.])],
    );
    let linux = Options {
        tcp_on_m: Some(151),
        tcp_off_m: Some(152),
        g28: true,
        ..Options::default()
    };
    for (dialect, options, expected) in [
        ("iso-tcp", Options::default(), "G43.4 H7"),
        (
            "iso-tcp",
            Options {
                orientation: Orientation::Vector,
                ..Options::default()
            },
            "G43.5 H7",
        ),
        ("linuxcnc-tcp", linux, "G43 H7\nM151"),
    ] {
        let post = job.post(dialect, &options);
        assert!(post.text.contains(expected), "{}", post.text);
        let kin = job.machine.kinematics(&Setup::default()).unwrap();
        let sim = decode_with_tools(
            &post.text,
            &post.machine_config,
            kin.as_ref(),
            &[],
            None,
            &post.gauge_lengths,
        );
        assert_eq!(sim.moves.len(), 1, "{:?}", sim.findings);
        assert_eq!(sim.moves[0].interp, Interpolation::Tcp);
        assert!((sim.moves[0].to[3] - 20.0).abs() < 1e-6);
        if dialect == "linuxcnc-tcp" {
            assert_eq!(post.machine_config.tcp_m, Some([151, 152]));
            assert!(post.text.contains("M152\nG49\nG91 G28 Z0"));
            assert!(post.tool_changes[0].retract_line.is_some());
        }
    }
}

fn tilted_arc(theta: f64) -> Job {
    let item = LoweredItem::Move(movement(
        TcpMotion::Arc {
            center: [0., 0., 0.],
            normal: [0., 0., 1.],
            sweep: FRAC_PI_2,
        },
        [5., 0., 0., 90., 0., 0.],
        [0., 5., 3., 90., 0., 0.],
    ));
    let mut job = Job::new("xyza-table-tcp", vec![item]);
    job.setup.work_from_part = mount_rx(theta, [1.0, -2.0, 3.0]);
    job
}

#[test]
fn arc_planes_are_selected_in_the_tilted_work_frame_and_oblique_arcs_are_chorded() {
    let options = Options::default();
    let aligned = tilted_arc(FRAC_PI_2);
    let post = aligned.post("iso-tcp", &options);
    let line = post.move_lines[0].lines.unwrap().first;
    assert!(
        post.text
            .lines()
            .nth(line - 1)
            .unwrap()
            .starts_with("G18 G2 X1 Y-5 Z8")
    );
    assert_eq!(post.checks.arcs, 1);
    let wrong = mutate(&post.text, line, |block| block.replace("G18", "G17"));
    at(
        aligned.verify("iso-tcp", &options, &wrong),
        ErrorKind::Readback,
        Some(line),
        0,
    );

    let oblique = tilted_arc(0.21).post("iso-tcp", &options);
    assert_eq!(oblique.checks.linearized_arcs, 1);
    assert!(oblique.decoded_moves.len() > 1);
    assert!(oblique.checks.max_tip_error_mm <= 0.001);
}

fn drilling(tilt: f64, rotary: f64) -> Job {
    let mut job = Job::new("xyzac-table-table", vec![]);
    job.setup.work_from_part = mount_rx(tilt, [3., 4., 5.]);
    let axis = Unit3::new(Vec3::from_array(
        job.machine
            .kinematics(&job.setup)
            .unwrap()
            .forward([0., 0., 0., rotary, 0., 0.])
            .axis,
    ))
    .unwrap();
    let cycle = HoleCycle {
        kind: CycleKind::Drill,
        feed: Feed::PerMinute(120.),
        dwell_s: None,
        peck: None,
        reentry: None,
        lift: None,
        shift: None,
        shift_angle: None,
        pitch: None,
    };
    let path = Toolpath {
        op: OpId("fixture-op".into()),
        tool: ToolId("tool".into()),
        spans: vec![Span::Cycle {
            axis,
            cycle,
            holes: vec![HoleTarget {
                top: Point3::new(2., 4., 6.),
                depth: 2.,
                retract: 1.,
            }],
        }],
        tolerance: Default::default(),
    };
    job.lowered = lower(&[path], &job.machine, &job.setup, &job.options, None).unwrap();
    job
}

#[test]
fn tilted_part_axis_cans_only_if_the_program_plane_and_stationary_rotaries_agree() {
    let options = Options::default();
    // A nonzero part tilt can map the part-frame hole axis to work +Z.
    let aligned = drilling(0.3, 0.0);
    let post = aligned.post("iso-tcp", &options);
    assert_eq!(post.checks.cycles, 1, "{}", post.text);
    let line = post.move_lines[0].lines.unwrap().first;
    let moving_canned = mutate(&post.text, line, |block| format!("{block} A1"));
    at(
        aligned.verify("iso-tcp", &options, &moving_canned),
        ErrorKind::Readback,
        Some(line),
        0,
    );
    let indexed = drilling(0.3, 90.0);
    assert!(
        indexed
            .lowered
            .moves()
            .all(|m| m.from[3] != 0.0 && m.from[3..] == m.to[3..])
    );
    let indexed_post = indexed.post("linuxcnc-tcp", &options);
    assert_eq!(indexed_post.checks.cycles, 1, "{}", indexed_post.text);
    assert!(indexed_post.text.contains("G18 G98 G81"));
    let oblique = drilling(0.3, 30.0);
    let LoweredItem::Cycle(data) = &oblique.lowered.items[0] else {
        unreachable!()
    };
    assert!(data.expanded.iter().all(|m| m.from[3..] == m.to[3..]));
    let expanded = oblique.post("iso-tcp", &options);
    assert_eq!(expanded.checks.expanded_cycles, 1);
    assert!(!expanded.text.contains("G81"));
}

#[test]
fn rotary_feed_time_and_unwrapped_word_mutations() {
    let options = Options::default();
    let job = Job::new(
        "xyza-table-tcp",
        vec![
            LoweredItem::Move(TcpMove {
                duration_s: 8.1,
                ..movement(TcpMotion::Linear, [0.; 6], [0., 0., 0., 405., 0., 0.])
            }),
            line([0., 0., 0., 405., 0., 0.], [3., 0., 0., 410., 0., 0.]),
        ],
    );
    let post = job.post("iso-tcp", &options);
    let first = post.move_lines[0].lines.unwrap().first;
    assert!(post.text.contains("G1 A405 G94 F3000"));
    assert!(post.checks.max_rotary_time_error_s <= 1e-5);
    assert_eq!(post.checks.max_rotary_error_deg, 0.0);
    for wrong in ["A-405", "A45"] {
        let text = mutate(&post.text, first, |s| s.replace("A405", wrong));
        let error = job.verify("iso-tcp", &options, &text);
        at(error, ErrorKind::Readback, Some(first), 0);
    }
}

#[test]
fn tcp_length_and_work_frame_mutations_report_physical_lines() {
    let options = Options::default();
    let mut job = Job::new(
        "xyza-table-tcp",
        vec![line([0.; 6], [5., 6., 7., 20., 0., 0.])],
    );
    job.setup.work_from_part = mount_rx(0.2, [10., 2., 4.]);
    let post = job.post("linuxcnc-tcp", &options);
    let h = post.tool_changes[0].length_line;
    let motion = post.move_lines[0].lines.unwrap().first;
    for (line, replacement, witness) in [
        (h, "G43 H3", h),
        (h + 1, "(omitted TCP engagement)", h + 1),
        (motion, "G1 X5 Y6 Z7 A20 G94 F120", motion),
    ] {
        let text = mutate(&post.text, line, |_| replacement.into());
        at(
            job.verify("linuxcnc-tcp", &options, &text),
            ErrorKind::Readback,
            Some(witness),
            0,
        );
    }
}

/// A program lowered at A-30 from its first move turns the table there at
/// its tool change, before the tool engages, so it never assumes where the
/// rotaries stood. The positioning block is required: without its rotary
/// words the machine, read from home by the controller model alone, would
/// cut 30° from the planned axis, and readback refuses the program at that
/// block. The same holds on one rotary and on a post without TCP.
#[test]
fn every_dialect_commands_its_entry_index_and_refuses_a_program_without_it() {
    let tilted = |y: f64, z: f64| [0., y, z, -30., 0., 0.];
    let items = vec![
        line(tilted(0., 5.), tilted(0., 1.)),
        line(tilted(0., 1.), tilted(4., -6.)),
    ];
    let mut job = Job::new("xyzac-table-table", items.clone());
    for (profile, dialect) in [
        ("xyzac-table-table", "iso-tcp"),
        ("xyzac-table-table", "linuxcnc-tcp"),
        ("xyza-table-tcp", "linuxcnc-tcp"),
        ("xyza-table", "linuxcnc-pivot"),
    ] {
        let job = Job::new(profile, items.clone());
        let post = job.post(dialect, &Options::default());
        // Read from home as well, the program holds the planned axis.
        assert!(
            post.checks
                .axis_departure
                .is_none_or(|departure| departure.degrees == 0.0),
            "{dialect}: {:?}",
            post.checks.axis_departure
        );
        assert!(post.checks.holds_planned_axis(), "{dialect}");
        // The block after the tool change names every rotary at the
        // first move's angle.
        let change = post.tool_changes[0].line;
        let index = post.text.lines().nth(change).unwrap();
        let rotaries = job.machine.rotaries();
        assert!(index.starts_with("G0 "), "{dialect}: {index}");
        for axis in rotaries {
            let letter = axis.name.as_str().to_ascii_uppercase();
            let angle = index
                .split_ascii_whitespace()
                .find_map(|word| word.strip_prefix(letter.as_str())?.parse::<f64>().ok());
            assert_eq!(
                angle,
                Some(tilted(0., 5.)[axis.name.index()]),
                "{dialect}: {index}"
            );
        }
        let rotary = |word: &str| word.starts_with(['A', 'B', 'C']);
        let stripped = mutate(&post.text, change + 1, |block| {
            block
                .split_ascii_whitespace()
                .filter(|word| !rotary(word))
                .collect::<Vec<_>>()
                .join(" ")
        });
        let error = job.verify(dialect, &Options::default(), &stripped);
        assert!(
            error
                .message
                .contains("Expected clearance positioning block"),
            "{dialect}: {error}"
        );
        at(error, ErrorKind::Readback, Some(change + 1), 0);
        // What the refusal prevents: read from home, the first cut runs
        // at A0 where the plan tilts the tool 30°.
        let kin = job.machine.kinematics(&job.setup).unwrap();
        let config = tcp::commanded_config(&post.machine_config, None);
        let read = interpret_with_kinematics(&stripped, &config, kin.as_ref(), &post.gauge_lengths);
        let first = post.move_lines[0].lines.unwrap().first;
        let cut = read
            .segments
            .iter()
            .find(|segment| segment.line == first)
            .unwrap();
        let mut actual = [0.; 6];
        actual[3] = cut.start_a;
        actual[4..].copy_from_slice(&cut.start_bc);
        let departure = chipwise_kinematics::axis_departure_deg(
            kin.as_ref(),
            tilted(0., 5.),
            tilted(0., 1.),
            actual,
        );
        assert!((departure - 30.0).abs() < 1e-6, "{dialect}: {departure}");
    }
    // The same program declared to start at its index assumes nothing.
    job.setup.start_joints = Some(tilted(0., 5.));
    let post = job.post("linuxcnc-tcp", &Options::default());
    assert_eq!(post.checks.axis_departure, None);
    assert!(post.checks.holds_planned_axis());
    // A program that starts at home and turns to its index commands it.
    job.setup.start_joints = None;
    job.lowered
        .items
        .insert(0, line([0., 0., 5., 0., 0., 0.], tilted(0., 5.)));
    let post = job.post("linuxcnc-tcp", &Options::default());
    assert!(post.text.contains("A-30"), "{}", post.text);
    assert_eq!(post.checks.axis_departure, None);
}

#[test]
fn vector_winding_and_solution_flip_are_rejected() {
    let options = Options {
        orientation: Orientation::Vector,
        ..Options::default()
    };
    for (profile, target) in [
        ("xyza-table-tcp", [5., 0., 0., 380., 0., 0.]),
        ("xyzac-table-table", [5., 0., 0., -20., 0., 180.]),
    ] {
        let job = Job::new(profile, vec![line([0.; 6], target)]);
        let original = job.post("iso-tcp", &Options::default());
        let line = original.move_lines[0].lines.unwrap().first;
        let err = tcp::post(
            &job.request(),
            tcp::lookup("iso-tcp").unwrap().as_ref(),
            &options,
        )
        .unwrap_err();
        assert!(err.message.contains("Unwrapped rotary solution"), "{err}");
        at(err, ErrorKind::Readback, Some(line), 0);
    }
}

#[test]
fn wrapped_rotary_capacity_and_travel_have_typed_locations() {
    use chipwise_post::tcp::{Descriptor, Dialect, Switch};
    struct Small;
    impl Dialect for Small {
        fn id(&self) -> &'static str {
            "small"
        }
        fn display_name(&self) -> &'static str {
            "One axis"
        }
        fn options_schema(&self) -> serde_json::Value {
            serde_json::json!({})
        }
        fn descriptor(&self) -> Descriptor {
            Descriptor {
                max_rotaries: 1,
                ..tcp::lookup("iso-tcp").unwrap().descriptor()
            }
        }
        fn switch(&self, machine: &MachineModel, options: &Options) -> Result<Switch, String> {
            tcp::lookup("iso-tcp").unwrap().switch(machine, options)
        }
    }
    let options = Options::default();
    let mut job = Job::new(
        "xyzac-table-table",
        vec![line([0.; 6], [700., 0., 0., 20., 0., 10.])],
    );
    at(
        tcp::post(&job.request(), &Small, &options).unwrap_err(),
        ErrorKind::UnsupportedMachine,
        None,
        0,
    );
    let linux = tcp::lookup("linuxcnc-tcp").unwrap();
    let err = tcp::post(&job.request(), linux.as_ref(), &options).unwrap_err();
    assert!(err.line.is_some());
    at(err.clone(), ErrorKind::TravelExceeded, err.line, 0);
    let mut wrapped = job.machine.machine().clone();
    wrapped.rotaries[0].wrapped = true;
    job.machine = MachineModel::from_machine(&wrapped).unwrap();
    at(
        tcp::post(&job.request(), linux.as_ref(), &options).unwrap_err(),
        ErrorKind::WrappedRotary,
        None,
        0,
    );
}

#[test]
fn g95_and_converted_revolution_feed_decode_to_the_same_tip_speed() {
    use chipwise_post::tcp::{Descriptor, Dialect, Switch};
    struct G94Only;
    impl Dialect for G94Only {
        fn id(&self) -> &'static str {
            "g94"
        }
        fn display_name(&self) -> &'static str {
            "G94"
        }
        fn options_schema(&self) -> serde_json::Value {
            serde_json::json!({})
        }
        fn descriptor(&self) -> Descriptor {
            Descriptor {
                per_rev: false,
                ..tcp::lookup("iso-tcp").unwrap().descriptor()
            }
        }
        fn switch(&self, machine: &MachineModel, options: &Options) -> Result<Switch, String> {
            tcp::lookup("iso-tcp").unwrap().switch(machine, options)
        }
    }
    let mut motion = movement(TcpMotion::Linear, [0.; 6], [4., 2., 1., 8., 0., 0.]);
    motion.feed = Feed::PerRevolution(0.125);
    motion.spindle_rpm = Some(1920.);
    let next = TcpMove {
        from: motion.to,
        to: [5., 2., 1., 10., 0., 0.],
        ..motion.clone()
    };
    let finish = TcpMove {
        from: next.to,
        to: [6., 2., 1., 12., 0., 0.],
        op: 1,
        ..motion.clone()
    };
    let mut job = Job::new(
        "xyza-table-tcp",
        vec![
            LoweredItem::Event(chipwise_toolpath::MachineEvent::Spindle {
                rpm: 1920.,
                direction: chipwise_toolpath::SpindleDirection::Cw,
            }),
            LoweredItem::Move(motion),
            LoweredItem::Move(next),
            LoweredItem::Move(finish),
        ],
    );
    job.lowered.ops.push(OpId("finish".into()));
    let options = Options::default();
    assert!(job.post("iso-tcp", &options).text.contains("G95 F0.125"));
    let converted = tcp::post(&job.request(), &G94Only, &options).unwrap();
    assert!(converted.text.contains("G94 F240"));
    let warnings: Vec<_> = converted
        .warnings
        .iter()
        .filter(|w| w.contains("converted feed"))
        .collect();
    assert_eq!(warnings.len(), 2);
    assert!(warnings[0].contains("fixture-op") && warnings[0].contains("2 blocks"));
    assert!(warnings[1].contains("finish") && warnings[1].contains("1 block"));
}

#[test]
fn rounded_tiny_arc_falls_back_to_chords_inside_the_post_share() {
    let radius = 0.0009;
    let job = Job::new(
        "xyz",
        vec![LoweredItem::Move(movement(
            TcpMotion::Arc {
                center: [0.; 3],
                normal: [0., 0., 1.],
                sweep: FRAC_PI_2,
            },
            [radius, 0., 0., 0., 0., 0.],
            [0., radius, 0., 0., 0., 0.],
        ))],
    );
    let post = job.post("iso-tcp", &Options::default());
    assert_eq!(post.checks.arcs, 0);
    assert_eq!(post.checks.linearized_arcs, 1);
    assert!(post.text.contains("G1"));
    assert!(post.checks.max_tip_error_mm <= 0.001);
}

#[test]
fn linear_travel_is_checked_inside_the_arc() {
    let job = Job::new(
        "xyz",
        vec![LoweredItem::Move(movement(
            TcpMotion::Arc {
                center: [499., 0., 0.],
                normal: [0., 0., 1.],
                sweep: std::f64::consts::PI,
            },
            [499., -2., 0., 0., 0., 0.],
            [499., 2., 0., 0., 0., 0.],
        ))],
    );
    let error = tcp::post(
        &job.request(),
        tcp::lookup("iso-tcp").unwrap().as_ref(),
        &Options::default(),
    )
    .unwrap_err();
    assert!(error.location.is_some_and(|p| p.x > 500.0));
    at(error.clone(), ErrorKind::TravelExceeded, error.line, 0);
}

#[test]
fn chorded_leads_survive_quantization_as_turns() {
    let mut job = tilted_arc(0.33);
    let LoweredItem::Move(motion) = &mut job.lowered.items[0] else {
        unreachable!()
    };
    motion.semantic = MoveKind::Lead;
    motion.from[0] = 0.035;
    motion.to[1] = 0.035;
    motion.to[2] = 0.;
    let post = job.post("iso-tcp", &Options::default());
    assert_eq!(post.checks.linearized_arcs, 1);
    // Coordinates in the program already include the mount transform.
    let kin = job.machine.kinematics(&Setup::default()).unwrap();
    let sim = decode_with_tools(
        &post.text,
        &post.machine_config,
        kin.as_ref(),
        &[],
        None,
        &post.gauge_lengths,
    );
    let directions: Vec<_> = sim
        .moves
        .iter()
        .map(|m| {
            Unit3::new(Vec3::from_array(std::array::from_fn(|i| {
                m.to[i] - m.from[i]
            })))
            .unwrap()
        })
        .collect();
    assert!(directions.len() >= 6);
    for pair in directions.windows(2) {
        // The actual G-code gets a little extra for rounded endpoints.
        let angle = pair[0].angle_to(&pair[1]).to_degrees();
        assert!(angle < 18., "{angle}");
    }
    assert!(post.checks.max_tip_error_mm <= 0.001);
}
