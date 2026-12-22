//! Straight runs lowered as one command, posted and read back.

use chipwise_gcode::contract::Severity;
use chipwise_kinematics::{Joints, PoseClearance, Setup, lower};
use chipwise_sim::motion::{MotionProgram, decode_with_tools};
use chipwise_toolpath::{Clearance, Pose, RepositionReason};

use super::{
    Curve3, Feed, Job, MachineEvent, Move, MoveKind, OpId, Options, Point3, Posted, Span,
    SpindleDirection, ToolId, Toolpath, Unit3, Vec3,
};

const FEED: Feed = Feed::PerMinute(240.0);

/// Moves from `start` through stations `along` a direction.
fn row(kind: MoveKind, start: Point3, direction: Vec3, along: &[f64]) -> Vec<Move> {
    along
        .windows(2)
        .map(|pair| Move {
            curve: Curve3::line(start + direction * pair[0], start + direction * pair[1]).unwrap(),
            kind,
            feed: FEED,
            tag: Default::default(),
        })
        .collect()
}

fn spindle() -> Span {
    Span::Event(MachineEvent::Spindle {
        rpm: 3000.,
        direction: SpindleDirection::Cw,
    })
}

/// The part-frame pose the machine's kinematics give the tool at `joints`.
fn pose_at(job: &Job, joints: Joints) -> (Point3, Unit3) {
    let pose = job.machine.kinematics(&job.setup).unwrap().forward(joints);
    (
        Point3::from_array(pose.tip),
        Unit3::new(Vec3::from_array(pose.axis)).unwrap(),
    )
}

/// The X, Y and Z words of a block.
fn linear_words(block: &str) -> [Option<f64>; 3] {
    ['X', 'Y', 'Z'].map(|letter| {
        block
            .split_ascii_whitespace()
            .find_map(|word| word.strip_prefix(letter)?.parse().ok())
    })
}

/// The one line of a lowered move's block.
fn line_of(posted: &Posted, motion: usize) -> usize {
    let lines = posted.move_lines[motion].lines.unwrap();
    assert_eq!(lines.first, lines.last);
    lines.first
}

/// The program as the simulator decodes it, without errors.
fn replay(job: &Job, posted: &Posted) -> MotionProgram {
    let work = job.machine.kinematics(&Setup::default()).unwrap();
    let replay = decode_with_tools(
        &posted.text,
        &posted.machine_config,
        work.as_ref(),
        &[],
        None,
        &posted.gauge_lengths,
    );
    assert!(
        replay
            .findings
            .iter()
            .all(|finding| finding.severity != Severity::Error),
        "{:?}",
        replay.findings
    );
    replay
}

/// How far the block the simulator decoded on `line` passes from `point`,
/// in the part frame of a job mounted at the work frame.
fn miss(job: &Job, replay: &MotionProgram, line: usize, point: Point3) -> f64 {
    let work = job.machine.kinematics(&Setup::default()).unwrap();
    let block = replay
        .moves
        .iter()
        .find(|motion| motion.line == line)
        .unwrap();
    let [from, to] = [0., 1.].map(|f| Point3::from_array(block.pose(work.as_ref(), f).tip));
    let along = ((point - from).dot(to - from) / (to - from).length_squared()).clamp(0., 1.);
    point.distance(from.lerp(to, along))
}

/// A table or a head held at an index, a table behind a pivot post and a
/// fixed-axis machine: the row lowers to one command, the post writes it as
/// one block that moves one word, and the program read back still passes
/// through every station of the row.
#[test]
fn a_held_index_posts_a_straight_row_as_one_block() {
    const STATIONS: [f64; 4] = [0., 2., 6., 11.];
    for (profile, dialect, index) in [
        (
            "xyzac-table-table",
            "linuxcnc-tcp",
            [4., 7., 32., -30., 0., 40.],
        ),
        ("xyzac-table-table", "iso-tcp", [4., 7., 32., -30., 0., 40.]),
        ("xyzbc-head-table", "iso-tcp", [4., 7., 32., 0., 25., -50.]),
        ("xyzbc-head-head", "iso-tcp", [4., 7., 32., 0., 25., -50.]),
        ("xyza-table-tcp", "linuxcnc-tcp", [4., 7., 32., 90., 0., 0.]),
        ("xyza-table", "linuxcnc-pivot", [4., 7., 32., 90., 0., 0.]),
        ("xyza-table", "iso-pivot", [4., 7., 32., 30., 0., 0.]),
        ("xyz", "linuxcnc-tcp", [4., 7., 32., 0., 0., 0.]),
    ] {
        let context = format!("{profile} {dialect}");
        let mut job = Job::new(profile, vec![]);
        job.machine = job.machine.without_bodies();
        let (tip, axis) = pose_at(&job, index);
        let mut moves = vec![Move {
            curve: Curve3::line(tip + axis.get() * 5., tip).unwrap(),
            kind: MoveKind::Plunge,
            feed: FEED,
            tag: Default::default(),
        }];
        moves.extend(row(MoveKind::Cut, tip, Vec3::X, &STATIONS));
        let path = Toolpath {
            op: OpId("fixture-op".into()),
            tool: ToolId("tool".into()),
            spans: vec![spindle(), Span::ConstantAxis { axis, moves }],
            tolerance: Default::default(),
        };
        if !job.machine.rotaries().is_empty() {
            job.options
                .indexed_rotaries
                .insert(path.op.0.clone(), index);
        }
        job.lowered = lower(&[path], &job.machine, &job.setup, &job.options, None)
            .unwrap_or_else(|error| panic!("{context}: {error}"));
        let cuts: Vec<_> = job
            .lowered
            .moves()
            .enumerate()
            .filter(|(_, motion)| motion.semantic == MoveKind::Cut)
            .collect();
        assert_eq!(cuts.len(), 1, "{context}");
        let (cut, run) = cuts[0];
        assert_eq!(run.stations.len(), 2, "{context}");
        // A retimed command still reaches each source endpoint at the same
        // fraction. These cuts are 2, 4 and 5 mm, not three equal pieces.
        for duration in [11., 22.] {
            let pieces: Vec<_> =
                chipwise_sim::lowered::timed_source_moves(&job.lowered, run, 7., duration)
                    .collect();
            assert_eq!(pieces.len(), 3);
            for (i, piece) in pieces.iter().enumerate() {
                let source = piece.source.unwrap();
                assert_eq!((source.span, source.index), (1, i as u32 + 1));
                for (time, point, x) in [
                    (piece.t0, piece.from, STATIONS[i]),
                    (piece.t1, piece.to, STATIONS[i + 1]),
                ] {
                    assert!((time - 7. - duration * x / 11.).abs() < 1e-10, "{context}");
                    assert!((point[0] - tip.x - x).abs() < 1e-10, "{context}");
                    assert_eq!(point[3..], index[3..]);
                }
            }
        }
        assert_eq!(run.from[3..], index[3..], "{context}");
        assert_eq!(run.to[3..], index[3..], "{context}");

        let posted = job.post(dialect, &Options::default());
        assert!(posted.checks.max_tip_error_mm < 0.01, "{context}");
        let blocks: Vec<_> = posted.text.lines().collect();
        let entry = blocks[line_of(&posted, cut - 1) - 1];
        let block = blocks[line_of(&posted, cut) - 1];
        let (before, after) = (linear_words(entry), linear_words(block));
        assert!(after.iter().all(Option::is_some), "{context}: {block}");
        let moved = (0..3).filter(|&word| before[word] != after[word]).count();
        assert_eq!(moved, 1, "{context}: {entry} then {block}");

        let replay = replay(&job, &posted);
        for station in STATIONS {
            let miss = miss(
                &job,
                &replay,
                line_of(&posted, cut),
                tip + Vec3::X * station,
            );
            assert!(miss <= posted.checks.rounding_mm, "{context}: {miss}");
        }
    }
}

/// Across its axis at an oblique index a table's pivot post moves two words
/// for each station, so lowering keeps the stations on a machine that post
/// can run, even where the program goes to a controller that is told the
/// tip and would move one.
#[test]
fn a_row_a_pivot_post_writes_across_two_words_keeps_its_stations() {
    const STATIONS: [f64; 4] = [0., 2., 6., 11.];
    let index = [4., 7., 32., 30., 0., 0.];
    for (profile, dialect, words) in [
        ("xyza-table", "linuxcnc-pivot", 2),
        ("xyza-table-tcp", "linuxcnc-tcp", 1),
    ] {
        let mut job = Job::new(profile, vec![]);
        job.machine = job.machine.without_bodies();
        let (tip, axis) = pose_at(&job, index);
        let mut moves = vec![Move {
            curve: Curve3::line(tip + axis.get() * 5., tip).unwrap(),
            kind: MoveKind::Plunge,
            feed: FEED,
            tag: Default::default(),
        }];
        moves.extend(row(MoveKind::Link, tip, Vec3::Y, &STATIONS));
        let path = Toolpath {
            op: OpId("fixture-op".into()),
            tool: ToolId("tool".into()),
            spans: vec![spindle(), Span::ConstantAxis { axis, moves }],
            tolerance: Default::default(),
        };
        job.options
            .indexed_rotaries
            .insert(path.op.0.clone(), index);
        job.lowered = lower(&[path], &job.machine, &job.setup, &job.options, None).unwrap();
        assert_eq!(job.lowered.moves().count(), 4, "{dialect}");
        assert!(job.lowered.moves().all(|motion| motion.stations.is_empty()));
        let posted = job.post(dialect, &Options::default());
        let blocks: Vec<_> = posted.text.lines().collect();
        for link in 1..4 {
            let before = linear_words(blocks[line_of(&posted, link - 1) - 1]);
            let after = linear_words(blocks[line_of(&posted, link) - 1]);
            let moved = (0..3).filter(|&word| before[word] != after[word]).count();
            assert_eq!(
                moved,
                words,
                "{dialect}: {}",
                blocks[line_of(&posted, link) - 1]
            );
        }
    }
}

/// Lowering joins a run on two rotaries by the tip's words alone, and adds
/// the linear axes behind the pivot on one. That rests on which machines a
/// post may run by pivot math: none with two rotaries.
#[test]
fn only_a_single_rotary_posts_by_pivot_math() {
    use chipwise_post::tcp::{Dialect, Switch, registry};
    for name in chipwise_kinematics::profiles::NAMES {
        let machine = chipwise_kinematics::profiles::named(name).unwrap();
        for dialect in registry() {
            let dialect: &dyn Dialect = dialect.as_ref();
            let pivot = dialect.switch(&machine, &Options::default()) == Ok(Switch::Pivot);
            assert!(
                !pivot || machine.rotaries().len() <= 1,
                "{name} {}",
                dialect.id()
            );
        }
    }
}

/// Clear wherever the tip is above a part-frame height.
struct Above(f64);

impl PoseClearance for Above {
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

/// Three rows on one part line at one tool axis. A dwell parts the first
/// two, and the table winds a full turn at clearance before the third, which
/// a fed link then retraces to a station inside it. Each row is one block at
/// the angle it is cut at. Read back, each block passes through every
/// station of its row, and the link ends on the third row's own line where
/// the omitted station was cut.
#[test]
fn rows_parted_by_a_dwell_and_a_full_turn_post_one_block_each() {
    for (profile, dialect) in [
        ("xyza-table-tcp", "linuxcnc-tcp"),
        ("xyza-table-tcp", "iso-tcp"),
        ("xyza-table", "linuxcnc-pivot"),
    ] {
        let context = format!("{profile} {dialect}");
        let mut job = Job::new(profile, vec![]);
        job.machine = job.machine.without_bodies();
        job.setup.work_offset = Some([0.125, -0.625, 0.25]);
        job.options.table_clearance_z = Some(60.);
        job.options.exact_index_windings = true;
        let mut paths = Vec::<Toolpath>::new();
        // Where each row starts and the stations along X it runs through.
        let mut rows: Vec<(Point3, [f64; 3])> = Vec::new();
        for (name, a, x) in [("fixture-op", 28., 4.), ("second", 388., 17.)] {
            let joints = [x, 7., 32., a, 0., 0.];
            let (tip, axis) = pose_at(&job, joints);
            let cuts = |along: &[f64]| row(MoveKind::Cut, tip, Vec3::X, along);
            let mut spans = vec![spindle()];
            match paths.last() {
                None => {
                    rows.extend([(tip, [0., 2., 6.]), (tip, [6., 8., 11.])]);
                    spans.extend([
                        Span::ConstantAxis {
                            axis,
                            moves: cuts(&[0., 2., 6.]),
                        },
                        Span::Event(MachineEvent::Dwell { seconds: 0.25 }),
                        Span::ConstantAxis {
                            axis,
                            moves: cuts(&[6., 8., 11.]),
                        },
                    ]);
                }
                Some(previous) => {
                    rows.push((tip, [0., 2., 5.]));
                    let mut moves = cuts(&[0., 2., 5.]);
                    moves.extend(row(MoveKind::Link, tip, Vec3::X, &[5., 2.]));
                    spans.extend([
                        Span::Reposition {
                            from: previous.end_pose().unwrap(),
                            to: Pose { tip, axis },
                            via: Clearance::Sphere {
                                center: Point3::new(0., 0., 20.),
                                radius: 40.,
                            },
                            reason: RepositionReason::OrientationChange,
                        },
                        Span::ConstantAxis { axis, moves },
                    ]);
                }
            }
            paths.push(Toolpath {
                op: OpId(name.into()),
                tool: ToolId("tool".into()),
                spans,
                tolerance: Default::default(),
            });
            job.options.indexed_rotaries.insert(name.into(), joints);
        }
        job.lowered = lower(
            &paths,
            &job.machine,
            &job.setup,
            &job.options,
            Some(&Above(-200.)),
        )
        .unwrap_or_else(|error| panic!("{context}: {error}"));
        let fed = |kind: MoveKind| {
            job.lowered
                .moves()
                .enumerate()
                .filter(|(_, motion)| motion.semantic == kind)
                .collect::<Vec<_>>()
        };
        let cuts = fed(MoveKind::Cut);
        assert_eq!(cuts.len(), 3, "{context}");
        for ((_, cut), angle) in cuts.iter().zip([28., 28., 388.]) {
            assert_eq!(cut.stations.len(), 1, "{context}");
            assert_eq!((cut.from[3], cut.to[3]), (angle, angle), "{context}");
        }
        let turned: f64 = job
            .lowered
            .moves()
            .map(|motion| motion.to[3] - motion.from[3])
            .sum();
        assert!((turned - 360.).abs() < 1e-9, "{context}: {turned}");

        let posted = job.post(dialect, &Options::default());
        assert!(posted.checks.max_tip_error_mm < 0.01, "{context}");
        assert!(posted.text.contains("A388"), "{context}");
        let blocks: Vec<_> = posted.text.lines().collect();
        let lines: Vec<_> = cuts
            .iter()
            .map(|&(motion, _)| line_of(&posted, motion))
            .collect();
        let dwell = 1 + blocks
            .iter()
            .position(|block| block.starts_with("G4 "))
            .unwrap();
        assert!(lines[0] < dwell && dwell < lines[1], "{context}");
        assert!(lines[1] < lines[2], "{context}");

        let replay = replay(&job, &posted);
        let rounding = posted.checks.rounding_mm;
        for (&line, (start, stations)) in lines.iter().zip(&rows) {
            for station in stations {
                let miss = miss(&job, &replay, line, *start + Vec3::X * *station);
                assert!(miss <= rounding, "{context}: line {line}: {miss}");
            }
        }
        // The link back stops where the third row cut its middle station:
        // three millimetres back along the row's one word.
        let links = fed(MoveKind::Link);
        let (back, _) = *links.last().unwrap();
        let link = line_of(&posted, back);
        assert!(lines[2] < link, "{context}");
        let (start, _) = rows[2];
        let station = start + Vec3::X * 2.;
        assert!(
            miss(&job, &replay, lines[2], station) <= rounding,
            "{context}"
        );
        let landed = replay
            .moves
            .iter()
            .find(|motion| motion.line == link)
            .unwrap();
        let work = job.machine.kinematics(&Setup::default()).unwrap();
        let landed = Point3::from_array(landed.pose(work.as_ref(), 1.).tip);
        assert!(landed.distance(station) <= rounding, "{context}");
        let cut_words = linear_words(blocks[lines[2] - 1]);
        let link_words = linear_words(blocks[link - 1]);
        assert_eq!(cut_words[1..], link_words[1..], "{context}");
        let back = cut_words[0].unwrap() - link_words[0].unwrap();
        assert!((back - 3.).abs() < 1e-9, "{context}: {back}");
    }
}

/// The lowerer does not control which post grid the host will request.
/// A finishing row can straddle a rounding tie on a coarser grid.
#[test]
fn a_reposted_row_still_visits_its_middle_word() {
    use chipwise_geom::tolerance::ToleranceBudget;
    let whole = ToleranceBudget::new(5., [0.25, 0.25, 0.25, 0.25, 4.]).unwrap();
    for (tie, digits, budget, expected) in [
        (0.0005, 3, ToleranceBudget::roughing(), [0., 0.001, 0.]),
        (
            -0.0005,
            3,
            ToleranceBudget::roughing(),
            [-0.001, 0., -0.001],
        ),
        (-1.5, 0, whole, [-2., -1., -2.]),
    ] {
        let mut job = Job::new("xyz", vec![]);
        job.options.tolerance = ToleranceBudget::finishing();
        let low = tie - 1e-12;
        let high = tie + 1e-12;
        let points = [
            Point3::new(0., low, 2.),
            Point3::new(0., low, 0.),
            Point3::new(2., high, 0.),
            Point3::new(6., low, 0.),
        ];
        let moves = points
            .windows(2)
            .enumerate()
            .map(|(i, pair)| Move {
                curve: Curve3::line(pair[0], pair[1]).unwrap(),
                kind: if i == 0 {
                    MoveKind::Plunge
                } else {
                    MoveKind::Cut
                },
                feed: FEED,
                tag: Default::default(),
            })
            .collect();
        let path = Toolpath {
            op: OpId("fixture-op".into()),
            tool: ToolId("tool".into()),
            spans: vec![
                spindle(),
                Span::ConstantAxis {
                    axis: Unit3::Z,
                    moves,
                },
            ],
            tolerance: Default::default(),
        };
        job.lowered = lower(&[path], &job.machine, &job.setup, &job.options, None).unwrap();
        assert_eq!(job.lowered.moves().count(), 3);
        job.options.tolerance = budget;
        let posted = job.post(
            "linuxcnc-tcp",
            &Options {
                linear_decimals: Some(digits),
                ..Default::default()
            },
        );
        let blocks: Vec<_> = posted.text.lines().collect();
        let y = [0, 1, 2].map(|i| linear_words(blocks[line_of(&posted, i) - 1])[1].unwrap());
        assert_eq!(y, expected);
    }
}

/// The first index has legal representatives at 120 and -240 degrees.
/// The next cut runs 180 degrees forward. The first representative would
/// run it through the +270 stop, even though the two directions coincide.
#[test]
fn the_continuation_survives_post_and_signed_readback() {
    use chipwise_toolpath::{InterpRule, PoseSample};
    for (profile, dialect) in [
        ("xyza-table-tcp", "linuxcnc-tcp"),
        ("xyza-table", "linuxcnc-pivot"),
    ] {
        let mut job = Job::new(profile, vec![]);
        let mut record = job.machine.machine().clone();
        record.rotaries[0].winding_limit_deg = Some(270.);
        job.machine = super::MachineModel::from_machine(&record)
            .unwrap()
            .without_bodies();
        job.options.table_clearance_z = Some(65.);
        job.options.allow_rewind = false;
        job.options
            .indexed_rotaries
            .insert("fixture-op".into(), [0., 0., 0., 120., 0., 0.]);
        let axis = |angle| pose_at(&job, [0., 0., 0., angle, 0., 0.]).1;
        let start = Point3::new(3., 0., 20.);
        let first = Toolpath {
            op: OpId("fixture-op".into()),
            tool: ToolId("tool".into()),
            spans: vec![
                spindle(),
                Span::ConstantAxis {
                    axis: axis(120.),
                    moves: row(MoveKind::Cut, start, Vec3::X, &[0., 1., 2.]),
                },
            ],
            tolerance: Default::default(),
        };
        let second = Toolpath {
            op: OpId("turn".into()),
            tool: first.tool.clone(),
            spans: vec![Span::Simultaneous {
                samples: (0..=18)
                    .map(|i| PoseSample {
                        tip: start + Vec3::X * (2. + f64::from(i)),
                        axis: axis(120. + 10. * f64::from(i)),
                        kind: MoveKind::Cut,
                        feed: FEED,
                        tag: Default::default(),
                        contact: None,
                    })
                    .collect(),
                rule: InterpRule::TipLinearAxisSlerp,
            }],
            tolerance: Default::default(),
        };
        job.lowered = lower(
            &[first, second],
            &job.machine,
            &job.setup,
            &job.options,
            Some(&Above(-200.)),
        )
        .unwrap();
        assert!(job.lowered.continuation.changed);
        let options = Options::default();
        let posted = job.post(dialect, &options);
        let replay = replay(&job, &posted);
        let mut checked = 0;
        for (i, motion) in job
            .lowered
            .moves()
            .enumerate()
            .filter(|(_, m)| m.semantic == MoveKind::Cut)
        {
            let lines = posted.move_lines[i].lines.unwrap();
            let mut segments = replay
                .moves
                .iter()
                .filter(|s| (lines.first..=lines.last).contains(&s.line));
            let start = segments.next().unwrap();
            let end = segments.last().unwrap_or(start);
            assert!((start.from[3] - motion.from[3]).abs() < 1e-5);
            assert!((end.to[3] - motion.to[3]).abs() < 1e-5);
            checked += 1;
        }
        assert!(checked >= 19);
        assert!(posted.text.contains("A-240"));
        let wrong = posted.text.replace("A-240", "A120");
        let error = job.verify(dialect, &options, &wrong);
        assert!(error.line.is_some(), "{error}");
    }
}
