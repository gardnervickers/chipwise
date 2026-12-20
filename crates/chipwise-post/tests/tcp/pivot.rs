//! Posting for controllers without tool-centre-point control.

use chipwise_kinematics::{
    LoweredItem, LoweredReposition, MachineModel, TcpMotion, TcpMove, norm, sub,
};
use chipwise_sim::motion::interpret_with_kinematics;

use super::{ErrorKind, Job, Options, at, line, movement, mutate};

const PIVOT: &str = "linuxcnc-pivot";

#[test]
fn inverse_time_recovers_the_tip_feed_on_slow_and_acceleration_limited_cuts() {
    use chipwise_sim::motion::{OperationLines, decode_with_tools};
    use chipwise_toolpath::Feed;

    // A quarter-degree turn at R20 with the tool directly over the table axis.
    // With no axial motion the 400 deg/s² limit gives a 0.05 s minimum
    // stop-to-stop time. The requested 150 mm/min is between its mean
    // and peak speeds. Adding 2.5 mm of axial motion makes feed dominate.
    for x in [0.0, 2.5] {
        let turn = 0.25_f64.to_radians();
        let radius = 20.0;
        let from = [0., 0., 40., 0., 0., 0.];
        let to = [
            x,
            radius * turn.sin(),
            20. + radius * turn.cos(),
            0.25,
            0.,
            0.,
        ];
        let feed = 150.;
        let mut cut = movement(TcpMotion::Linear, from, to);
        cut.feed = Feed::PerMinute(feed);
        cut.duration_s = x.hypot(2. * radius * (turn / 2.).sin()) * 60. / feed;
        let job = Job::new("xyza-table", vec![LoweredItem::Move(cut)]);
        let post = job.post(PIVOT, &Options::default());
        let lines = post.move_lines[0].lines.unwrap();
        assert_eq!(lines.first, lines.last);
        let block = post.text.lines().nth(lines.first - 1).unwrap();
        assert!(block.contains("G93"), "{block}");
        // Independent exact-stop time: travel at feed plus the time lost
        // on the two ramps. Use surface travel, not a change in XYZ words.
        let distance = x.hypot(radius * turn);
        let cruise = feed / (60. * distance);
        let acceleration = 1600_f64.min(1000. / x);
        let seconds = cruise.recip() + cruise / acceleration;
        let actual = 60. / words(block, 'F').unwrap();
        assert!(
            (actual - seconds).abs() < 1e-7,
            "{block}: {actual} vs {seconds}"
        );
        let kin = job.machine.kinematics(&job.setup).unwrap();
        let replay = decode_with_tools(
            &post.text,
            &post.machine_config,
            kin.as_ref(),
            &[OperationLines {
                first: lines.first,
                last: lines.last,
                op: 0,
                planned_feed: Some(feed),
            }],
            None,
            &post.gauge_lengths,
        );
        assert!(
            (replay.max_tip_feed_ratio - 1.).abs() < 1e-6,
            "{block}: {:?}",
            replay.findings
        );
    }
}

/// The tip stays at one point of the part while the table turns a quarter
/// turn, then cuts along the axis with the table still.
fn quarter_turn() -> Job {
    Job::new(
        "xyza-table",
        vec![
            line([10., 5., 30., 0., 0., 0.], [10., 5., 30., 90., 0., 0.]),
            line([10., 5., 30., 90., 0., 0.], [20., 5., 30., 90., 0., 0.]),
        ],
    )
}

fn words(block: &str, letter: char) -> Option<f64> {
    block
        .split_ascii_whitespace()
        .find_map(|word| word.strip_prefix(letter)?.parse().ok())
}

#[test]
fn turning_blocks_follow_the_pivot_in_inverse_time() {
    let job = quarter_turn();
    let options = Options::default();
    let post = job.post(PIVOT, &options);
    assert_eq!(post.text, job.post(PIVOT, &options).text);
    // Tool length only. Nothing switches TCP.
    assert!(post.text.contains("G43 H7"));
    for absent in ["G43.4", "G43.5", "M428", "M429"] {
        assert!(!post.text.contains(absent), "{absent}\n{}", post.text);
    }
    let turning = post.move_lines[0].lines.unwrap();
    let blocks: Vec<_> = post
        .text
        .lines()
        .skip(turning.first - 1)
        .take(turning.last - turning.first + 1)
        .collect();
    assert!(blocks.len() > 4, "one block cannot follow a quarter turn");
    // The table pivot of this profile is 20 mm above the work origin on the
    // X axis. The tip keeps its distance from that axis and its X position.
    let radius = 5.0_f64.hypot(30.0 - 20.0);
    let mut angle = 0.0;
    let mut seconds = 0.0;
    for block in &blocks {
        assert!(block.starts_with("G1 ") && block.contains("G93"), "{block}");
        let (y, z) = (words(block, 'Y').unwrap(), words(block, 'Z').unwrap());
        assert!((y.hypot(z - 20.0) - radius).abs() < 1e-3, "{block}");
        assert!(words(block, 'X').is_none_or(|x| (x - 10.0).abs() < 1e-9));
        let a = words(block, 'A').unwrap();
        assert!(a > angle, "A must advance unwrapped: {block}");
        angle = a;
        seconds += 60.0 / words(block, 'F').unwrap();
    }
    assert_eq!(angle, 90.0);
    // The blocks take at least the lowered two seconds between them. Each
    // starts and ends at rest, so they may take longer.
    assert!(seconds >= 2.0 - 1e-6, "{seconds}");
    // The post reports what the stops add to the plan's time (#361).
    assert!(post.checks.pivot_stop_s > 0.0);
    assert!(post.checks.pivot_stop_s < seconds);
    // With the table still the programmed path has the tip's own length,
    // so the cut along the axis is an ordinary feed-per-minute block.
    let still = post.move_lines[1].lines.unwrap();
    assert_eq!(still.first, still.last);
    let block = post.text.lines().nth(still.first - 1).unwrap();
    assert!(
        block.contains("X20") && block.contains("G94 F120"),
        "{block}"
    );
    assert!(words(block, 'A').is_none());
    assert!(post.checks.max_tip_error_mm <= post.checks.rounding_mm + post.checks.linearization_mm);
}

/// A program whose first move is at an index the table does not stand at:
/// the tool change turns the table there with the tool retracted, and the
/// program reads back. Readback once took that turn for a planned move and
/// refused the program as out of order.
#[test]
fn a_program_that_starts_at_an_index_turns_there_at_the_tool_change() {
    let job = Job::new(
        "xyza-table",
        vec![line(
            [10., 5., 30., 90., 0., 0.],
            [20., 5., 30., 90., 0., 0.],
        )],
    );
    let post = job.post(PIVOT, &Options::default());
    let blocks: Vec<_> = post.text.lines().collect();
    let change = blocks
        .iter()
        .position(|block| block.ends_with("M6"))
        .unwrap();
    let turn = blocks[change + 1];
    assert!(turn.starts_with("G0 "), "{turn}");
    assert_eq!(words(turn, 'A'), Some(90.0), "{turn}");
    assert!(
        ['X', 'Y', 'Z']
            .iter()
            .all(|&axis| words(turn, axis).is_none()),
        "{turn}"
    );
    // The cut along the axis then turns nothing.
    let cut = post.move_lines[0].lines.unwrap();
    assert!(cut.first > change + 2, "{}", post.text);
    let block = blocks[cut.last - 1];
    assert!(block.contains("X20"), "{block}");
    assert!(words(block, 'A').is_none(), "{block}");
}

#[test]
fn edited_pivot_blocks_fail_readback_at_their_line() {
    let job = quarter_turn();
    let options = Options::default();
    let post = job.post(PIVOT, &options);
    let turning = post.move_lines[0].lines.unwrap();
    let middle = (turning.first + turning.last) / 2;
    let block = post.text.lines().nth(middle - 1).unwrap().to_owned();
    let replace = |letter: char, with: String| {
        let old = block
            .split_ascii_whitespace()
            .find(|word| word.starts_with(letter))
            .unwrap()
            .to_owned();
        mutate(&post.text, middle, |s| s.replace(&old, &with))
    };
    let y = words(&block, 'Y').unwrap();
    let a = words(&block, 'A').unwrap();
    let f = words(&block, 'F').unwrap();
    for text in [
        // A linear axis off its pivoted position.
        replace('Y', format!("Y{:.4}", y + 0.05)),
        // The right orientation reached the other way round.
        replace('A', format!("A{:.4}", a - 360.0)),
        // A block that would run at twice the speed.
        replace('F', format!("F{:.6}", 2.0 * f)),
        // Feed per minute on a turning block.
        mutate(&post.text, middle, |s| s.replace("G93", "G94")),
    ] {
        at(
            job.verify(PIVOT, &options, &text),
            ErrorKind::Readback,
            Some(middle),
            0,
        );
    }
}

#[test]
fn a_profile_without_tcp_posts_with_pivot_math_only() {
    // The generic fourth axis is a plain table without TCP, like a
    // LinuxCNC trivkins XYZA machine.
    let job = quarter_turn();
    assert!(!job.machine.has_tcp());
    let options = Options::default();
    let with_tcp = Job {
        machine: chipwise_kinematics::profiles::named("xyza-table-tcp").unwrap(),
        ..quarter_turn()
    };
    assert!(with_tcp.machine.has_tcp());
    // A TCP post refuses the machine, and each names its controller's
    // pivot post to run instead, which posts and reads back.
    for (dialect, pivot) in [("iso-tcp", "iso-pivot"), ("linuxcnc-tcp", PIVOT)] {
        let chosen = super::tcp::lookup(dialect).unwrap();
        let error = super::tcp::post(&job.request(), chosen.as_ref(), &options).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Input, "{error}");
        let instead = super::tcp::pivot_for(chosen.as_ref(), &job.machine).unwrap();
        assert_eq!(instead.id(), pivot);
        let posted = job.post(pivot, &options);
        assert!(posted.text.contains("G93") && !posted.text.contains("G43.4"));
        // The TCP post's own options, such as the workbench's defaults for
        // its TCP switch, don't stop its pivot post.
        let tcp_defaults = Options {
            tcp_on_m: Some(428),
            tcp_off_m: Some(429),
            ..options.clone()
        };
        let swapped = super::tcp::pivot_options(&tcp_defaults);
        assert_eq!(job.post(pivot, &swapped).text, posted.text);
        // With TCP declared, the TCP post stays.
        assert!(super::tcp::pivot_for(chosen.as_ref(), &with_tcp.machine).is_none());
    }
    // A pivot post has nothing to fall back to.
    let pivot = super::tcp::lookup(PIVOT).unwrap();
    assert!(super::tcp::pivot_for(pivot.as_ref(), &job.machine).is_none());
}

/// Five-axis work posts with TCP only. The pivot posts refuse a machine
/// with two rotaries, and a profile of one that declares no TCP has no
/// pivot post to fall back to.
#[test]
fn two_rotaries_post_with_tcp_only() {
    let turn = || {
        vec![line(
            [10., 5., 30., 0., 0., 0.],
            [10., 5., 30., 20., 0., 30.],
        )]
    };
    let options = Options::default();
    for profile in chipwise_kinematics::profiles::NAMES {
        let mut job = Job::new(profile, turn());
        if job.machine.rotaries().len() < 2 {
            continue;
        }
        for pivot in ["iso-pivot", PIVOT] {
            let dialect = super::tcp::lookup(pivot).unwrap();
            let error = super::tcp::post(&job.request(), dialect.as_ref(), &options).unwrap_err();
            assert_eq!(error.kind, ErrorKind::Input, "{profile}/{pivot}: {error}");
            assert!(error.message.contains("only with TCP"), "{error}");
        }
        let mut record = job.machine.machine().clone();
        record.tcp = None;
        job.machine = MachineModel::from_machine(&record).unwrap();
        for tcp in ["iso-tcp", "linuxcnc-tcp"] {
            let dialect = super::tcp::lookup(tcp).unwrap();
            assert!(super::tcp::pivot_for(dialect.as_ref(), &job.machine).is_none());
            let error = super::tcp::post(&job.request(), dialect.as_ref(), &options).unwrap_err();
            assert_eq!(error.kind, ErrorKind::Input, "{profile}/{tcp}: {error}");
            assert!(error.message.contains("only with TCP"), "{error}");
        }
    }
}

/// A controller whose TCP switch is another tool-length word, such as
/// Haas's G234, posts with that word and reads back; G43.4 alone is not
/// assumed. A profile without a plain-angle word refuses ISO TCP.
#[test]
fn the_profile_names_the_iso_tcp_word() {
    let with_codes = |on: &[&str]| {
        let mut record = chipwise_kinematics::profiles::named("xyza-table")
            .unwrap()
            .machine()
            .clone();
        record.tcp = Some(chipwise_tools::TcpCodes {
            on: on.iter().map(|word| word.to_string()).collect(),
            off: vec!["G49".into()],
        });
        let mut job = quarter_turn();
        job.machine = MachineModel::from_machine(&record).unwrap();
        job
    };
    let options = Options::default();
    let haas = with_codes(&["G234"]).post("iso-tcp", &options);
    assert!(
        haas.text.lines().any(|line| line.starts_with("G234 H7")),
        "{}",
        haas.text
    );
    assert!(!haas.text.contains("G43.4") && haas.text.contains("G49"));
    let fanuc = with_codes(&["G43.4", "G43.5"]).post("iso-tcp", &options);
    assert!(fanuc.text.lines().any(|line| line.starts_with("G43.4 H7")));
    let error = super::tcp::post(
        &with_codes(&["G43.5"]).request(),
        super::tcp::lookup("iso-tcp").unwrap().as_ref(),
        &options,
    )
    .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Input, "{error}");
}

#[test]
fn turning_rapids_and_oblique_arcs_follow_their_chord_budgets() {
    let arc = |angle: f64| TcpMove {
        motion: TcpMotion::Arc {
            center: [10., 0., 30.],
            normal: [0., 0., 1.],
            sweep: std::f64::consts::FRAC_PI_2,
        },
        ..movement(
            TcpMotion::Linear,
            [15., 0., 30., angle, 0., 0.],
            [10., 5., 30., angle, 0., 0.],
        )
    };
    let job = Job::new(
        "xyza-table",
        vec![
            LoweredItem::Move(arc(0.0)),
            LoweredItem::Move(movement(
                TcpMotion::Rapid,
                [10., 5., 30., 0., 0., 0.],
                [10., 5., 30., 40., 0., 0.],
            )),
            line([10., 5., 30., 40., 0., 0.], [15., 0., 30., 40., 0., 0.]),
            LoweredItem::Move(arc(40.0)),
        ],
    );
    let post = job.post(PIVOT, &Options::default());
    let count = |index: usize| {
        let lines = post.move_lines[index].lines.unwrap();
        lines.last - lines.first + 1
    };
    // Flat on the table the arc is an arc.
    assert_eq!(count(0), 1);
    assert_eq!(post.checks.arcs, 1);
    // A rapid follows its path to a looser bound than a cut would.
    let rapid = count(1);
    assert!((2..=12).contains(&rapid), "{rapid} blocks");
    let lines = post.move_lines[1].lines.unwrap();
    for block in post.text.lines().skip(lines.first - 1).take(rapid) {
        assert!(block.starts_with("G0 ") && !block.contains('F'), "{block}");
    }
    // Turned 40 degrees the same arc leaves the principal planes and is chorded.
    assert!(count(3) > 1);
    assert_eq!(post.checks.linearized_arcs, 1);
    let iso = job.post("iso-pivot", &Options::default());
    assert_eq!(iso.checks.arcs, 1);
    assert_eq!(iso.checks.linearized_arcs, 1);
    let lines = post.move_lines[3].lines.unwrap();
    let kin = job
        .machine
        .kinematics(&chipwise_kinematics::Setup::default())
        .unwrap();
    // The first arc set G94 F120 and the rapids changed neither, so the
    // chords run at it without repeating it. Read back, every chord is a
    // G94 feed at the planned 120 mm/min.
    let fed_at = |post: &chipwise_post::tcp::Posted| {
        let lines = post.move_lines[3].lines.unwrap();
        interpret_with_kinematics(
            &post.text,
            &post.machine_config,
            kin.as_ref(),
            &post.gauge_lengths,
        )
        .segments
        .into_iter()
        .filter(|segment| (lines.first..=lines.last).contains(&segment.line))
        .map(|segment| {
            assert!(segment.is_feed(), "line {}", segment.line);
            assert!(
                segment.inverse_time.is_none() && segment.feed_per_rev.is_none(),
                "line {}",
                segment.line
            );
            segment.feed_mm_min.unwrap()
        })
        .collect::<Vec<_>>()
    };
    assert_eq!(fed_at(&post), vec![120.0; count(3)]);
    let first = post.text.lines().nth(lines.first - 1).unwrap();
    assert!(
        first.starts_with("G1 ") && words(first, 'F').is_none(),
        "{first}"
    );
    // A feed word on the first chord is a change the readback finds there.
    let refed = mutate(&post.text, lines.first, |block| format!("{block} F100"));
    at(
        job.verify(PIVOT, &Options::default(), &refed),
        ErrorKind::Readback,
        Some(lines.first),
        3,
    );
    // An arc planned at another feed commands it on its first chord.
    let mut slower = Job::new("xyza-table", job.lowered.items.clone());
    let LoweredItem::Move(arc) = &mut slower.lowered.items[3] else {
        unreachable!()
    };
    arc.feed = chipwise_toolpath::Feed::PerMinute(90.0);
    let slow = slower.post(PIVOT, &Options::default());
    let first = slow.move_lines[3].lines.unwrap().first;
    let first = slow.text.lines().nth(first - 1).unwrap();
    assert_eq!(words(first, 'F'), Some(90.0), "{first}");
    assert_eq!(fed_at(&slow), vec![90.0; count(3)]);
    // The chorded arc ends where the pivot puts the arc's end.
    let last = post.text.lines().nth(lines.last - 1).unwrap();
    let end = kin.joints_for_tip([10., 5., 30.], [0., 0., 0., 40., 0., 0.], 12.0);
    let programmed = ['X', 'Y', 'Z'].map(|letter| words(last, letter).unwrap());
    assert!(
        norm(sub(programmed, [end[0], end[1], end[2]])) < 1e-3,
        "{last}"
    );
}

fn indexed_table_arc(rise: f64) -> Job {
    // Both endpoints of the level arc and its centre lie on the A table's
    // X axis at Z20. Its midpoint still has to turn with the table.
    Job::new(
        "xyza-table",
        vec![LoweredItem::Move(movement(
            TcpMotion::Arc {
                center: [10., 0., 20.],
                normal: [0., 0., 1.],
                sweep: std::f64::consts::PI,
            },
            [15., 0., 20., 90., 0., 0.],
            [5., 0., 20. + rise, 90., 0., 0.],
        ))],
    )
}

fn indexed_head_helix() -> Job {
    let mut job = Job::new(
        "xyza-table",
        vec![LoweredItem::Move(movement(
            TcpMotion::Arc {
                center: [10., 0., 5.],
                normal: [0., 0., 1.],
                sweep: std::f64::consts::FRAC_PI_2,
            },
            [15., 0., 5., 90., 0., 0.],
            [10., 5., 8., 90., 0., 0.],
        ))],
    );
    let mut machine = job.machine.machine().clone();
    machine.rotaries[0].moves = chipwise_tools::RotarySide::Head;
    machine.rotaries[0].center = [0., 0., -4.];
    job.machine = MachineModel::from_machine(&machine).unwrap();
    job.setup.work_from_part = super::mount_rx(std::f64::consts::PI, [4., -3., 20.]);
    job
}

#[test]
fn pivot_retains_indexed_curves_in_carriage_coordinates() {
    use chipwise_gcode::contract::Plane;
    use chipwise_sim::motion::{OperationLines, decode_with_tools};
    use std::f64::consts::PI;

    let diagonal = 5. / 2.0_f64.sqrt();
    for (job, plane, sweep, rise, center, midpoint) in [
        (
            indexed_table_arc(0.),
            Plane::Zx,
            PI,
            0.,
            [10., 0., 20.],
            [10., 0., 25.],
        ),
        (
            indexed_table_arc(2.),
            Plane::Zx,
            PI,
            2.,
            [10., 0., 20.],
            [10., -1., 25.],
        ),
        (
            indexed_head_helix(),
            Plane::Xy,
            PI / 2.,
            3.,
            [14., -11., 7.],
            [14. + diagonal, -11. - diagonal, 5.5],
        ),
    ] {
        let LoweredItem::Move(planned) = &job.lowered.items[0] else {
            unreachable!()
        };
        let TcpMotion::Arc {
            center: tip_center, ..
        } = planned.motion
        else {
            unreachable!()
        };
        let kin = job.machine.kinematics(&job.setup).unwrap();
        for dialect in [PIVOT, "iso-pivot"] {
            let post = job.post(dialect, &Options::default());
            assert_eq!(post.checks.arcs, 1, "{dialect}");
            assert_eq!(post.checks.linearized_arcs, 0, "{dialect}");
            let mapped = &post.move_lines[0];
            assert_eq!(
                (mapped.item, mapped.operation, mapped.source),
                (0, 0, planned.source)
            );
            let lines = mapped.lines.unwrap();
            assert_eq!(lines.first, lines.last);
            let [decoded] = post.decoded_moves.as_slice() else {
                panic!("Expected one decoded cut, got {:?}", post.decoded_moves)
            };
            assert_eq!(decoded.line, lines.first);
            assert_eq!(
                (
                    decoded.move_index,
                    decoded.start_fraction,
                    decoded.end_fraction
                ),
                (0, 0., 1.)
            );

            let config = super::tcp::commanded_config(&post.machine_config, job.setup.start_joints);
            let program =
                interpret_with_kinematics(&post.text, &config, kin.as_ref(), &post.gauge_lengths);
            let segment = program
                .segments
                .iter()
                .find(|s| s.line == lines.first)
                .unwrap();
            let arc = segment.arc.as_ref().unwrap();
            assert_eq!(arc.plane, plane);
            assert!((arc.sweep_radians + sweep).abs() < 1e-10);
            assert!(norm(sub(arc.center_work, center)) < 1e-10);
            assert_eq!(segment.start_rotary(), [90., 0., 0.]);
            assert_eq!(segment.end_rotary(), [90., 0., 0.]);

            let replay = decode_with_tools(
                &post.text,
                &config,
                kin.as_ref(),
                &[OperationLines {
                    first: lines.first,
                    last: lines.last,
                    op: 0,
                    planned_feed: Some(120.),
                }],
                None,
                &post.gauge_lengths,
            );
            let cut = replay
                .moves
                .iter()
                .find(|cut| cut.line == lines.first)
                .unwrap();
            let [x, y, z, ..] = cut.joints_at(0.5);
            assert!(norm(sub([x, y, z], midpoint)) < 1e-10);
            for f in [0., 0.23, 0.5, 0.81, 1.] {
                let (sin, cos) = (sweep * f).sin_cos();
                let tip = [
                    tip_center[0] + 5. * cos,
                    tip_center[1] + 5. * sin,
                    tip_center[2] + rise * f,
                ];
                assert!(norm(sub(cut.pose(kin.as_ref(), f).tip, tip)) < 1e-10);
            }
            assert_eq!(segment.feed_mm_min, Some(120.));
            assert!(segment.inverse_time.is_none() && segment.feed_per_rev.is_none());
            assert!((replay.max_tip_feed_ratio - 1.).abs() < 1e-10);
            let feed_time = (5. * sweep).hypot(rise) * 60. / 120.;
            let duration = cut.t1 - cut.t0;
            assert!(
                duration >= feed_time - 1e-10 && duration < feed_time + 0.01,
                "{dialect}: {duration} s at 120 mm/min, cruise takes {feed_time} s"
            );
        }
    }
}

#[test]
fn altered_indexed_helix_direction_center_rise_and_feed_fail_readback() {
    let job = indexed_table_arc(2.);
    for dialect in [PIVOT, "iso-pivot"] {
        let post = job.post(dialect, &Options::default());
        let line = post.move_lines[0].lines.unwrap().first;
        for (word, edited, reason) in [
            ("G2", "G3", "Arc direction"),
            ("K0", "K0.02", "Tip or curve geometry"),
            ("Y-2", "Y-2.02", "Tip or curve geometry"),
            ("F120", "F121", "Decoded feed"),
        ] {
            let changed = mutate(&post.text, line, |block| {
                assert!(
                    block.split_whitespace().any(|value| value == word),
                    "{block}"
                );
                block
                    .split_whitespace()
                    .map(|value| if value == word { edited } else { value })
                    .collect::<Vec<_>>()
                    .join(" ")
            });
            let error = job.verify(dialect, &Options::default(), &changed);
            assert!(error.to_string().contains(reason), "{edited}: {error}");
            at(error, ErrorKind::Readback, Some(line), 0);
        }
    }
}

#[test]
fn pivot_still_refuses_an_analytic_arc_with_turning_rotaries() {
    let mut job = indexed_table_arc(2.);
    let LoweredItem::Move(arc) = &mut job.lowered.items[0] else {
        unreachable!()
    };
    arc.to[3] = 91.;
    for dialect in [PIVOT, "iso-pivot"] {
        let error = super::tcp::post(
            &job.request(),
            super::tcp::lookup(dialect).unwrap().as_ref(),
            &Options::default(),
        )
        .unwrap_err();
        assert!(error.to_string().contains("stationary rotaries"), "{error}");
        at(error, ErrorKind::Input, None, 0);
    }
}

#[test]
fn pivot_arc_checks_interior_travel_on_a_retained_helix() {
    // At 90° this YZ helix commands carriage Z=0 at the start and Z=-5
    // at the end. Z peaks at +5 a third of the way through the sweep.
    let mut job = Job::new(
        "xyza-table",
        vec![LoweredItem::Move(movement(
            TcpMotion::Arc {
                center: [10., -20., 20.],
                normal: [1., 0., 0.],
                sweep: 3. * std::f64::consts::FRAC_PI_2,
            },
            [10., -20., 15., 90., 0., 0.],
            [12., -25., 20., 90., 0., 0.],
        ))],
    );
    for dialect in [PIVOT, "iso-pivot"] {
        // 482 work offset + 12 gauge + 5 radius = 499, just inside Z500.
        job.setup.work_offset = Some([0., 0., 482.]);
        let post = job.post(dialect, &Options::default());
        assert_eq!(post.checks.arcs, 1);
        let lines = post.move_lines[0].lines.unwrap();
        job.setup.work_offset = Some([0., 0., 484.]);
        let error = job.verify(dialect, &Options::default(), &post.text);
        assert!(error.location.is_some_and(|p| p.y > -16.), "{error}");
        at(error, ErrorKind::TravelExceeded, Some(lines.first), 0);
    }
}

/// On a wrapped table the A words are angles modulo 360, negative while the
/// table turns negative, so a controller that turns by the word's sign and
/// one that turns the shorter way both follow the plan. The program reads
/// back to the same unwrapped turns.
#[test]
fn a_wrapped_table_posts_angles_modulo_a_turn_signed_by_their_direction() {
    let mut job = Job::new(
        "xyza-table",
        vec![
            line([10., 5., 30., 0., 0., 0.], [10., 5., 30., -400., 0., 0.]),
            line([10., 5., 30., -400., 0., 0.], [10., 5., 30., -380., 0., 0.]),
        ],
    );
    let mut wrapped = job.machine.machine().clone();
    wrapped.rotaries[0].wrapped = true;
    job.machine = MachineModel::from_machine(&wrapped).unwrap();
    let post = job.post(PIVOT, &Options::default());
    let turns = |index: usize| {
        let lines = post.move_lines[index].lines.unwrap();
        post.text
            .lines()
            .skip(lines.first - 1)
            .take(lines.last - lines.first + 1)
            .filter_map(|block| words(block, 'A'))
            .collect::<Vec<_>>()
    };
    let back = turns(0);
    assert!(back.len() > 4);
    assert!(back.iter().all(|a| (-360.0..0.0).contains(a)), "{back:?}");
    // 400 degrees back ends at 320 modulo a turn, written negative.
    assert_eq!(back.last(), Some(&-40.0));
    let forward = turns(1);
    assert!(
        forward.iter().all(|a| (0.0..360.0).contains(a)),
        "{forward:?}"
    );
    assert_eq!(forward.last(), Some(&340.0));
}

/// A half turn of the table in 72 equal 2.5° link rapids with the carriage
/// parked at `carriage`: the tip on the part follows the turn, and each
/// rapid's lowered path is the chord of a 2.5° arc.
fn parked_half_turn(carriage: [f64; 3]) -> Job {
    use chipwise_toolpath::{Clearance, MoveKind, RepositionReason};
    let mut job = Job::new("xyza-table", Vec::new());
    let kin = job.machine.kinematics(&job.setup).unwrap();
    let [x, y, z] = carriage;
    let at = |step: usize| {
        let a = 2.5 * step as f64;
        let [tx, ty, tz] = kin.forward([x, y, z, a, 0., 0.]).tip;
        [tx, ty, tz, a, 0., 0.]
    };
    let expanded = (0..72)
        .map(|step| TcpMove {
            semantic: MoveKind::Link,
            ..movement(TcpMotion::Rapid, at(step), at(step + 1))
        })
        .collect();
    job.lowered.items = vec![LoweredItem::Reposition(LoweredReposition {
        reason: RepositionReason::OrientationChange,
        via: Clearance::Sphere {
            center: chipwise_geom::Point3::new(0., 0., 20.),
            radius: 20.,
        },
        expanded,
    })];
    job
}

/// The programmed blocks of each lowered move.
fn blocks_of(post: &super::Posted, index: usize) -> Vec<&str> {
    let lines = post.move_lines[index].lines.unwrap();
    post.text
        .lines()
        .skip(lines.first - 1)
        .take(lines.last - lines.first + 1)
        .collect()
}

/// #474: a parked carriage 78.9 mm from the axis. The table bound measures
/// how far the tip leaves each chord, a sagitta of 78.9 (1 - cos 1.25°) =
/// 0.019 mm, against the 0.05 mm rapid chord, so the half turn is one index
/// with the carriage still. The general bound, 0.056 mm, split each step in
/// two and moved Y and Z in and out 144 times.
#[test]
fn a_table_turning_under_a_parked_carriage_is_one_index() {
    let job = parked_half_turn([-8.4312, 9.3274, 98.3883]);
    let post = job.post(PIVOT, &Options::default());
    assert_eq!(post.checks.rapid_chord_mm, 0.05);
    assert_eq!(post.move_lines.len(), 72);
    let first = post.move_lines[0].lines.unwrap();
    for (index, lines) in post.move_lines.iter().enumerate() {
        let lines = lines.lines.unwrap();
        assert_eq!(
            [lines.first, lines.last],
            [first.first, first.first],
            "{index}"
        );
    }
    let [block] = blocks_of(&post, 0)[..] else {
        unreachable!()
    };
    assert!(block.starts_with("G0 "), "{block}");
    assert_eq!(words(block, 'A'), Some(180.0), "{block}");
    assert!(
        ['X', 'Y', 'Z']
            .iter()
            .all(|&axis| words(block, axis).is_none()),
        "{block}"
    );
}

/// Parked 302.7 mm from the axis each 2.5° chord is 302.7 (1 - cos 1.25°) =
/// 0.072 mm from the turn, beyond the rapid chord, so each step must split.
#[test]
fn a_table_turning_under_a_far_parked_carriage_splits_each_step_in_two() {
    let job = parked_half_turn([-8.4312, 40.0, 320.0]);
    let post = job.post(PIVOT, &Options::default());
    assert_eq!(post.checks.rapid_chord_mm, 0.05);
    assert_eq!(post.move_lines.len(), 72);
    let radius = 40.0_f64.hypot(300.0);
    for index in 0..72 {
        let blocks = blocks_of(&post, index);
        let [middle, end] = blocks[..] else {
            panic!("{index}: {blocks:?}")
        };
        for block in [middle, end] {
            assert!(block.starts_with("G0 "), "{block}");
            assert!(words(block, 'X').is_none_or(|x| x == -8.4312), "{block}");
        }
        // Halfway the carriage holds the tip on the chord, inside the turn,
        // and the step ends back at the parked carriage.
        let (y, z) = (words(middle, 'Y').unwrap(), words(middle, 'Z').unwrap());
        assert!(y.hypot(z - 20.0) < radius - 0.05, "{middle}");
        assert_eq!(words(end, 'Y'), Some(40.0), "{end}");
        assert_eq!(words(end, 'Z'), Some(320.0), "{end}");
        assert_eq!(words(end, 'A'), Some(2.5 * (index + 1) as f64), "{end}");
    }
}

#[test]
fn six_turns_then_a_quarter_turn_preserve_winding_in_both_address_modes() {
    let at = |a| [10., 5., 30., a, 0., 0.];
    let mut job = Job::new(
        "xyza-table",
        vec![line(at(0.), at(-2160.)), line(at(-2160.), at(-2070.))],
    );
    for wrapped in [false, true] {
        let mut record = job.machine.machine().clone();
        record.rotaries[0].wrapped = wrapped;
        job.machine = MachineModel::from_machine(&record).unwrap();
        let posted = job.post(PIVOT, &Options::default());
        let angles = |index: usize| {
            let lines = posted.move_lines[index].lines.unwrap();
            posted
                .text
                .lines()
                .skip(lines.first - 1)
                .take(lines.last - lines.first + 1)
                .filter_map(|line| words(line, 'A'))
                .collect::<Vec<_>>()
        };
        let (back, next) = (angles(0), angles(1));
        if wrapped {
            assert!(back.iter().all(|a| (-360.0..0.0).contains(a)));
            assert_eq!(back.last(), Some(&-360.));
            assert_eq!(next.last(), Some(&90.));
        } else {
            assert_eq!(back.last(), Some(&-2160.));
            assert_eq!(next.last(), Some(&-2070.));
        }
    }
}

#[test]
fn table_shutdown_holds_the_last_index_and_winding() {
    let at = |a| [10., 0., 40., a, 0., 0.];
    for angle in [-12600., 300.] {
        for wrapped in [false, true] {
            let mut job = Job::new("xyza-table", vec![line(at(0.), at(angle))]);
            let mut record = job.machine.machine().clone();
            record.rotaries[0].min = -14400.;
            record.rotaries[0].wrapped = wrapped;
            job.machine = MachineModel::from_machine(&record).unwrap();
            job.options.table_clearance_z = Some(25.);
            let posted = job.post(PIVOT, &Options::default());
            assert!(posted.text.ends_with("M5 M9\nG49\nM2\n"));
            let last = posted.text.lines().filter_map(|s| words(s, 'A')).last();
            let expected = if wrapped && angle < 0. { -360. } else { angle };
            assert_eq!(last, Some(expected));
        }
    }
}

#[test]
fn same_mounted_helix_lowers_once_for_two_command_spaces() {
    use super::{
        Curve3, Feed, Move, MoveKind, OpId, Point3, Setup, Span, ToolId, Toolpath, Unit3,
        decode_with_tools, lower, mount_rx, tcp,
    };

    // The index cancels the mounting tilt. The larger cut is offset from
    // the table axis and needs more rotary digits to meet the same budget.
    for (index, radius, offset) in [(30.0_f64, 5., 0.), (17.234449, 125., 210.)] {
        let (si, co) = index.to_radians().sin_cos();
        let mut job = Job::new("xyza-table-tcp", vec![]);
        job.setup.work_from_part = mount_rx(-index.to_radians(), [10., offset, 20.]);
        let curve = Curve3::helix(
            Point3::new(radius, 0., 0.),
            Point3::new(0., radius, -1.5),
            Point3::ZERO,
            Unit3::Z,
            1,
            1e-9,
        )
        .unwrap();
        let path = Toolpath {
            op: OpId("fixture-op".into()),
            tool: ToolId("tool".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![Move {
                    curve,
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(120.),
                    tag: Default::default(),
                }],
            }],
            tolerance: Default::default(),
        };
        job.lowered = lower(&[path], &job.machine, &job.setup, &job.options, None).unwrap();
        assert_eq!(job.lowered.moves().count(), 1);
        let kin = job.machine.kinematics(&Setup::default()).unwrap();
        for (id, native) in [(PIVOT, true), ("linuxcnc-tcp", false)] {
            let options = if native {
                Options::default()
            } else {
                Options {
                    tcp_on_m: Some(151),
                    tcp_off_m: Some(152),
                    ..Options::default()
                }
            };
            let post = job.post(id, &options);
            assert_eq!(post.checks.arcs, usize::from(native));
            assert_eq!(post.checks.linearized_arcs, usize::from(!native));
            assert_eq!(post.decoded_moves.len() == 1, native);
            let config = tcp::commanded_config(&post.machine_config, job.setup.start_joints);
            let replay = decode_with_tools(
                &post.text,
                &config,
                kin.as_ref(),
                &[],
                None,
                &post.gauge_lengths,
            );
            assert!(
                post.checks.max_tip_error_mm
                    <= post.checks.rounding_mm + post.checks.linearization_mm
            );
            let mut cuts = replay.moves.iter();
            let mut next = 0.;
            for piece in &post.decoded_moves {
                assert_eq!(piece.move_index, 0);
                assert_eq!(piece.start_fraction, next);
                next = piece.end_fraction;
                let cut = cuts.find(|m| m.line == piece.line).unwrap();
                for f in [0., 0.25, 0.5, 0.75, 1.] {
                    let t = piece.start_fraction + f * (piece.end_fraction - piece.start_fraction);
                    let (sin, cos) = (2.5 * std::f64::consts::PI * t).sin_cos();
                    let y = radius * sin;
                    let z = -1.5 * t;
                    let expected = [
                        10. + radius * cos,
                        offset + y * co + z * si,
                        20. - y * si + z * co,
                    ];
                    let error = norm(sub(cut.pose(kin.as_ref(), f).tip, expected));
                    assert!(
                        error <= post.checks.max_tip_error_mm + 1e-9,
                        "{id} at {t}: {error}"
                    );
                }
            }
            assert_eq!(next, 1.);
        }
    }
}

// In joint coordinates the cutter advances 0.025 mm per half degree
// at constant Z40 on a table centred at Z20. The lowered tip runs on
// short straight chords of the corresponding helix.
fn helix_point(step: i32) -> [f64; 6] {
    let a = f64::from(step) / 2.;
    let (s, c) = a.to_radians().sin_cos();
    [0.05 * a, 20. * s, 20. + 20. * c, a, 0., 0.]
}

fn helix_cut(a: i32, b: i32, feed: f64) -> LoweredItem {
    let mut m = movement(TcpMotion::Linear, helix_point(a), helix_point(b));
    m.feed = chipwise_toolpath::Feed::PerMinute(feed);
    m.duration_s = 60. * norm(std::array::from_fn(|i| m.to[i] - m.from[i])) / feed;
    m.source.index = a.unsigned_abs();
    LoweredItem::Move(m)
}

fn exact() -> Options {
    Options {
        path_mode: Some(chipwise_post::PathMode::Exact),
        ..Options::default()
    }
}

#[test]
fn exact_path_helix_runs_through_the_original_grid_points() {
    use chipwise_sim::motion::{OperationLines, decode_with_tools};
    let job = Job::new(
        "xyza-table",
        (0..40).map(|s| helix_cut(s, s + 1, 600.)).collect(),
    );
    let unjoined = job.post(PIVOT, &Options::default());
    assert_eq!(unjoined.text.matches(" G93 ").count(), 40);
    let post = job.post(PIVOT, &exact());
    assert!(post.text.contains("\nG61\n"));
    assert_eq!(post.text.matches(" G93 ").count(), 1);
    let line = post.move_lines[0].lines.unwrap().first;
    assert!(post.move_lines.iter().enumerate().all(|(i, m)| m.item == i && m.lines.is_some_and(|l| l.first == line && l.last == line)));
    assert_eq!(
        post.decoded_moves
            .iter()
            .find(|p| p.line == line)
            .unwrap()
            .index_steps,
        40
    );
    let kin = job.machine.kinematics(&job.setup).unwrap();
    let replay = decode_with_tools(
        &post.text,
        &post.machine_config,
        kin.as_ref(),
        &[OperationLines {
            first: line,
            last: line,
            op: 0,
            planned_feed: Some(600.),
        }],
        None,
        &post.gauge_lengths,
    );
    let m = replay.move_at_line(line).unwrap();
    let distance = 1_f64.hypot(20. * 20_f64.to_radians());
    let seconds = distance / 10. + (20. * 10. / distance) / 400.;
    assert!((m.t1 - m.t0 - seconds).abs() < 1e-6);
    assert!(
        (replay.max_tip_feed_ratio - 1.).abs() < 1e-6,
        "{:?}",
        replay.findings
    );
    for step in 0..40 {
        let a = helix_point(step);
        let b = helix_point(step + 1);
        for sample in 0..=16 {
            let u = f64::from(sample) / 16.;
            let pose = m.pose(kin.as_ref(), (f64::from(step) + u) / 40.);
            let intended = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * u);
            assert!(norm(sub(pose.tip, intended)) < 0.0002);
        }
    }
    for edited in [
        mutate(&post.text, line, |s| s.replace("X1 ", "X1.02 ")),
        mutate(&post.text, line, |s| s.replace("A20 ", "A21 ")),
        mutate(&post.text, line, |s| {
            format!("{}F900", s.split_once('F').unwrap().0)
        }),
    ] {
        assert_eq!(
            job.verify(PIVOT, &exact(), &edited).kind,
            ErrorKind::Readback
        );
    }
}

#[test]
fn continuous_rotary_stops_at_dwell_feed_change_and_reversal() {
    let job = Job::new(
        "xyza-table",
        vec![
            helix_cut(0, 1, 600.),
            helix_cut(1, 2, 600.),
            LoweredItem::Event(chipwise_toolpath::MachineEvent::Dwell { seconds: 2. }),
            helix_cut(2, 3, 600.),
            helix_cut(3, 4, 600.),
            helix_cut(4, 5, 60.),
            helix_cut(5, 6, 60.),
            helix_cut(6, 5, 60.),
            helix_cut(5, 4, 60.),
        ],
    );
    let post = job.post(PIVOT, &exact());
    let blocks = post
        .text
        .lines()
        .filter(|s| s.contains(" G93 "))
        .collect::<Vec<_>>();
    assert_eq!(blocks.len(), 4, "{}", post.text);
    assert_eq!(
        blocks
            .iter()
            .map(|s| words(s, 'A').unwrap())
            .collect::<Vec<_>>(),
        [1., 2., 3., 2.]
    );
    assert!(
        post.text
            .contains(&format!("{}\nG4 P2\n{}", blocks[0], blocks[1]))
    );
    assert!(words(blocks[2], 'F').unwrap() < words(blocks[1], 'F').unwrap());
    assert!(blocks.iter().all(|s| 60. / words(s, 'F').unwrap() >= 0.1));
}

#[test]
fn rotary_grid_kinks_and_singular_holds_keep_both_stops() {
    // A is monotone but even one tick of X breaks the progression.
    for kink in [Some(0.0001), Some(-0.05), None] {
        let mut second = helix_cut(1, 2, 600.);
        let LoweredItem::Move(m) = &mut second else {
            unreachable!()
        };
        if let Some(dx) = kink {
            m.to[0] += dx;
        } else {
            m.flags.singular_hold = true;
        }
        let job = Job::new("xyza-table", vec![helix_cut(0, 1, 600.), second]);
        let reference = job.post(PIVOT, &Options::default());
        let post = job.post(PIVOT, &exact());
        let turns = |text: &str| {
            text.lines()
                .filter(|s| s.contains(" G93 "))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(turns(&post.text).len(), 2);
        assert_eq!(turns(&post.text), turns(&reference.text));
    }
}

#[test]
fn merged_rate_respects_the_slowest_lowered_leg() {
    let mut second = helix_cut(1, 2, 600.);
    let LoweredItem::Move(m) = &mut second else {
        unreachable!()
    };
    m.duration_s = 0.25;
    let job = Job::new("xyza-table", vec![helix_cut(0, 1, 600.), second]);
    let post = job.post(PIVOT, &exact());
    let block = post.text.lines().find(|s| s.contains(" G93 ")).unwrap();
    assert_eq!(post.text.matches(" G93 ").count(), 1);
    // One degree total at most two degrees/second, plus two equal ramps.
    assert!((60. / words(block, 'F').unwrap() - (0.5 + 2. / 400.)).abs() < 1e-6);
}
