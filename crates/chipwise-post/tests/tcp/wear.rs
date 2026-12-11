use super::*;
use chipwise_toolpath::{CompensationChange, MoveTag};

fn point(x: f64, y: f64) -> Joints {
    [x, y, 0.0, 0.0, 0.0, 0.0]
}

fn lead(change: CompensationChange, from: Joints, to: Joints) -> LoweredItem {
    let mut motion = movement(TcpMotion::Linear, from, to);
    motion.semantic = MoveKind::Lead;
    motion.tag = Some(MoveTag {
        wear: Some(change),
        ..MoveTag::default()
    });
    LoweredItem::Move(motion)
}

fn contour(tool: usize, start: f64, dx: f64, side: CompensationChange) -> [LoweredItem; 3] {
    let [a, b, c, d] = [0., 1., 2., 3.].map(|i| point(start + i * dx, 0.));
    let mut items = [
        lead(side, a, b),
        line(b, c),
        lead(CompensationChange::Off, c, d),
    ];
    for item in &mut items {
        let LoweredItem::Move(motion) = item else {
            unreachable!()
        };
        motion.tool = tool;
    }
    items
}

fn wear_job(profile: &str) -> Job {
    Job::new(profile, contour(0, 0., 1., CompensationChange::Left).into())
}

const LINUXCNC: &str = "linuxcnc-tcp";

#[test]
fn posts_wear_leads_and_verifies_the_side_register_and_cancellation() {
    let job = wear_job("xyz");
    let options = Options::default();
    let posted = job.post(LINUXCNC, &options);
    let entry = posted.move_lines[0].lines.unwrap().first;
    let exit = posted.move_lines[2].lines.unwrap().first;
    let blocks: Vec<_> = posted.text.lines().collect();
    assert_eq!(posted.wear_registers, [3]);
    assert!(blocks[entry - 1].starts_with("G1 G17 G41 D3 "));
    assert!(blocks[exit - 1].starts_with("G1 G40 "));
    assert!(blocks.contains(&"G43 H7"));
    for (line, word, replacement) in [
        (entry, "G41 ", "G42 "),
        (entry, "D3 ", "D7 "),
        (exit, "G40 ", ""),
    ] {
        let edited = mutate(&posted.text, line, |block| block.replace(word, replacement));
        let error = job.verify(LINUXCNC, &options, &edited);
        assert_eq!(error.kind, ErrorKind::Readback, "{error}");
        assert_eq!(error.source.unwrap().span, 2);
    }

    // Blank, change or reorder guard lines while preserving every motion line.
    let first_guard = posted.tool_changes[0].length_line + 1;
    for line in first_guard..entry {
        let missing = mutate(&posted.text, line, |_| String::new());
        assert_eq!(
            job.verify(LINUXCNC, &options, &missing).kind,
            ErrorKind::Readback
        );
    }
    let altered = posted.text.replace("#5410", "#5409");
    assert_ne!(posted.text, altered);
    assert_eq!(
        job.verify(LINUXCNC, &options, &altered).kind,
        ErrorKind::Readback
    );
    let mut misplaced = blocks;
    misplaced[(first_guard - 2)..(entry - 1)].rotate_left(1);
    assert_eq!(
        job.verify(LINUXCNC, &options, &misplaced.join("\n")).kind,
        ErrorKind::Readback,
    );
}

#[test]
fn checks_once_per_loaded_tool_including_a_reload_and_mirrored_contour() {
    let mut job = wear_job("xyz");
    job.lowered.tools.push(LoweredTool {
        id: ToolId("tool-b".into()),
        gauge_length: Some(12.0),
    });
    job.tools.insert(
        "tool-b".into(),
        ToolAssignment {
            number: 8,
            length_register: 13,
            comment: None,
        },
    );
    job.lowered
        .items
        .extend(contour(0, 3., -1., CompensationChange::Right));
    job.lowered
        .items
        .extend(contour(1, 0., 1., CompensationChange::Left));
    job.lowered
        .items
        .extend(contour(0, 0., 1., CompensationChange::Left));
    let posted = job.post(LINUXCNC, &Options::default());
    let blocks: Vec<_> = posted.text.lines().collect();
    assert_eq!(posted.wear_registers, [3, 8]);
    assert_eq!(posted.tool_changes.len(), 3);
    for (change, first_move, tool) in [(0, 0, 3), (1, 6, 8), (2, 9, 3)] {
        let change = &posted.tool_changes[change];
        let entry = posted.move_lines[first_move].lines.unwrap().first;
        assert_eq!(change.number, tool);
        assert!(change.line < change.length_line && change.length_line < entry);
        assert!(
            blocks[change.length_line..entry - 1]
                .join(" ")
                .contains("#5410")
        );
        assert!(blocks[entry - 1].starts_with(&format!("G1 G17 G41 D{tool} ")));
        assert_eq!(posted.decoded_moves[first_move].line, entry);
    }
    let second_entry = posted.move_lines[3].lines.unwrap().first;
    assert!(blocks[second_entry - 1].starts_with("G1 G17 G42 D3 "));
    assert_eq!(second_entry, posted.move_lines[2].lines.unwrap().last + 1);
}

fn refuses(job: &Job, item: usize, message: &str) {
    let dialect = tcp::lookup("linuxcnc-tcp").unwrap();
    let error = tcp::post(&job.request(), dialect.as_ref(), &Options::default()).unwrap_err();
    assert!(error.message.contains(message), "{error}");
    assert_eq!(error.source.unwrap().span, 2);
    at(error, ErrorKind::WearCompensation, None, item);
}

#[test]
fn refuses_wear_in_tcp_and_on_short_leads_or_small_arcs() {
    refuses(&wear_job("xyza-table-tcp"), 0, "TCP off");

    let mut job = wear_job("xyz");
    job.lowered.items[0] = lead(
        CompensationChange::Left,
        point(0.899_96, 0.0),
        point(1.0, 0.0),
    );
    refuses(&job, 0, "entry needs a rounded XY lead");

    let mut job = wear_job("xyz");
    job.lowered.items[2] = lead(CompensationChange::Off, point(2.0, 0.0), point(2.2, 0.0));
    refuses(&job, 2, "exit needs a rounded XY lead");

    let mut job = wear_job("xyz");
    job.lowered.items[1] = LoweredItem::Move(movement(
        TcpMotion::Arc {
            center: [1.0, 0.05, 0.0],
            normal: [0.0, 0.0, 1.0],
            sweep: FRAC_PI_2,
        },
        point(1.0, 0.0),
        point(1.05, 0.05),
    ));
    job.lowered.items[2] = lead(CompensationChange::Off, point(1.05, 0.05), point(1.05, 1.0));
    refuses(&job, 1, "Arc radius must exceed");
}

#[test]
fn accepts_a_compensated_tab_ramp_with_xy_travel() {
    let mut job = wear_job("xyz");
    let mut top = point(2.0, 0.0);
    top[2] = 0.5;
    let mut ramp = movement(TcpMotion::Linear, point(1.0, 0.0), top);
    ramp.semantic = MoveKind::Ramp;
    job.lowered.items[1] = LoweredItem::Move(ramp);
    job.lowered.items[2] = lead(CompensationChange::Off, top, point(3.0, 0.0));
    job.post("linuxcnc-tcp", &Options::default());

    let LoweredItem::Move(ramp) = &mut job.lowered.items[1] else {
        unreachable!()
    };
    ramp.to[0] = ramp.from[0];
    refuses(&job, 1, "requires XY motion");
}

#[test]
fn dialects_must_opt_into_tool_table_wear() {
    struct NoWear(Box<dyn tcp::Dialect>);

    impl tcp::Dialect for NoWear {
        fn id(&self) -> &'static str {
            self.0.id()
        }
        fn display_name(&self) -> &'static str {
            self.0.display_name()
        }
        fn options_schema(&self) -> serde_json::Value {
            self.0.options_schema()
        }
        fn descriptor(&self) -> tcp::Descriptor {
            self.0.descriptor()
        }
        fn switch(&self, machine: &MachineModel, options: &Options) -> Result<tcp::Switch, String> {
            self.0.switch(machine, options)
        }
    }

    let job = wear_job("xyz");
    let dialect = NoWear(tcp::lookup("linuxcnc-tcp").unwrap());
    let iso = tcp::lookup("iso-tcp").unwrap();
    for dialect in [&dialect as &dyn tcp::Dialect, iso.as_ref()] {
        let error = tcp::post(&job.request(), dialect, &Options::default()).unwrap_err();
        assert!(
            error.message.contains("dialect does not support"),
            "{error}"
        );
        at(error, ErrorKind::WearCompensation, None, 0);
    }
}
