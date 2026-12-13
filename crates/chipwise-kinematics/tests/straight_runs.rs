//! Straight runs lowered as one command where every post that can run the
//! machine writes their stations along one linear word.

use chipwise_geom::{Curve3, Point3, Unit3, Vec3};
use chipwise_kinematics::{
    Joints, LowerOptions, Lowered, LoweredItem, MachineModel, PoseClearance, Setup, lower, profiles,
};
use chipwise_toolpath::{
    Clearance, Feed, MachineEvent, Move, MoveKind, MoveTag, OpId, Pose, RepositionReason, Span,
    ToolId, Toolpath,
};

const FEED: Feed = Feed::PerMinute(600.0);
const STATIONS: [f64; 4] = [0.0, 2.0, 6.0, 11.0];

/// A machine that holds one index through the operation "rows", and the
/// pose its kinematics give the tool there.
struct Indexed {
    machine: MachineModel,
    setup: Setup,
    options: LowerOptions,
    tip: Point3,
    axis: Unit3,
}

fn indexed(profile: &str, index: Joints) -> Indexed {
    let machine = profiles::named(profile).unwrap().without_bodies();
    let setup = Setup {
        gauge_lengths: [("flat".into(), 12.0)].into(),
        ..Setup::default()
    };
    let pose = machine.kinematics(&setup).unwrap().forward(index);
    let mut options = LowerOptions::default();
    if !machine.rotaries().is_empty() {
        options.indexed_rotaries.insert("rows".into(), index);
    }
    Indexed {
        tip: Point3::from_array(pose.tip),
        axis: Unit3::new(Vec3::from_array(pose.axis)).unwrap(),
        machine,
        setup,
        options,
    }
}

impl Indexed {
    fn lower(&self, spans: Vec<Span>) -> Lowered {
        let path = Toolpath {
            op: OpId("rows".into()),
            tool: ToolId("flat".into()),
            spans,
            tolerance: Default::default(),
        };
        lower(&[path], &self.machine, &self.setup, &self.options, None).unwrap()
    }

    fn span(&self, moves: Vec<Move>) -> Span {
        Span::ConstantAxis {
            axis: self.axis,
            moves,
        }
    }

    fn plunge(&self) -> Move {
        fed(MoveKind::Plunge, self.tip + self.axis.get() * 5.0, self.tip)
    }
}

fn fed(kind: MoveKind, from: Point3, to: Point3) -> Move {
    Move {
        curve: Curve3::line(from, to).unwrap(),
        kind,
        feed: FEED,
        tag: MoveTag::default(),
    }
}

/// Moves from `start` through stations `along` a direction.
fn row(kind: MoveKind, start: Point3, direction: Vec3, along: &[f64]) -> Vec<Move> {
    along
        .windows(2)
        .map(|pair| {
            fed(
                kind,
                start + direction * pair[0],
                start + direction * pair[1],
            )
        })
        .collect()
}

fn tip([x, y, z, ..]: Joints) -> Point3 {
    Point3::new(x, y, z)
}

/// Every canonical move the lowered commands run, in order.
fn sources(lowered: &Lowered) -> Vec<(u32, u32)> {
    lowered
        .moves()
        .flat_map(|motion| motion.sources())
        .map(|source| (source.span, source.index))
        .collect()
}

/// Tables, heads and a fixed-axis machine held at materially different
/// states run a row along part X as one command: with tool-centre-point
/// control the words are the tip's wherever the rotaries hold, and behind
/// this table's pivot a row along its axis stays one word at any angle.
/// The command names every move it runs, takes the feed time of the row
/// and stops once, where the same stations in separate passes stop at each.
#[test]
fn a_held_index_runs_a_straight_row_as_one_command() {
    for (profile, index) in [
        ("xyzac-table-table", [4.0, 7.0, 32.0, -30.0, 0.0, 40.0]),
        ("xyzbc-head-table", [4.0, 7.0, 32.0, 0.0, 25.0, -50.0]),
        ("xyzbc-head-head", [4.0, 7.0, 32.0, 0.0, 25.0, -50.0]),
        ("xyza-table-tcp", [4.0, 7.0, 32.0, 30.0, 0.0, 0.0]),
        ("xyza-table", [4.0, 7.0, 32.0, 90.0, 0.0, 0.0]),
        ("xyz", [4.0, 7.0, 32.0, 0.0, 0.0, 0.0]),
    ] {
        let rig = indexed(profile, index);
        let cuts = row(MoveKind::Cut, rig.tip, Vec3::X, &STATIONS);
        let joined = rig.lower(vec![rig.span([vec![rig.plunge()], cuts.clone()].concat())]);
        let moves: Vec<_> = joined.moves().collect();
        assert_eq!(moves.len(), 2, "{profile}");
        let run = moves[1];
        assert_eq!(run.semantic, MoveKind::Cut, "{profile}");
        assert_eq!(run.stations.len(), 2, "{profile}");
        for (i, &station) in run.stations.iter().enumerate() {
            assert_eq!(run.source_at(station).index, i as u32 + 1);
            assert_eq!(run.source_at(station + 1e-9).index, i as u32 + 2);
        }
        assert_eq!(run.source_at(0.).index, 1);
        assert_eq!(run.source_at(1.), run.source);
        assert!(tip(run.from).distance(rig.tip) < 1e-12, "{profile}");
        assert!(
            tip(run.to).distance(rig.tip + Vec3::X * 11.0) < 1e-12,
            "{profile}"
        );
        assert_eq!(run.from[3..], index[3..], "{profile}");
        assert_eq!(run.to[3..], index[3..], "{profile}");
        assert_eq!(
            sources(&joined),
            [(0, 0), (0, 1), (0, 2), (0, 3)],
            "{profile}"
        );
        assert!((run.duration_s - 1.1).abs() < 1e-9, "{profile}");

        let mut separate = cuts;
        for (pass, motion) in separate.iter_mut().enumerate() {
            motion.tag.pass = Some(pass as u32);
        }
        let kept = rig.lower(vec![rig.span([vec![rig.plunge()], separate].concat())]);
        assert_eq!(kept.moves().count(), 4, "{profile}");
        assert!(kept.moves().all(|motion| motion.stations.is_empty()));
        let feed_time: f64 = kept.moves().skip(1).map(|motion| motion.duration_s).sum();
        assert!((feed_time - run.duration_s).abs() < 1e-9, "{profile}");
        assert!(
            kept.total_time_s > joined.total_time_s + 1e-6,
            "{profile}: {} {}",
            kept.total_time_s,
            joined.total_time_s
        );
    }
}

/// A table that a pivot post can run joins only what that post would also
/// write along one word. Across the table's axis at an oblique angle its
/// linear axes move in two words, so the stations stay, though the tip's
/// own words would join them, as they do on two rotaries, which only a
/// controller with tool-centre-point control runs. At a quarter turn the
/// same row is one word behind the pivot too.
#[test]
fn a_row_a_pivot_post_would_write_across_two_words_keeps_its_stations() {
    for (profile, angle, links) in [
        ("xyzac-table-table", 30.0, 1),
        ("xyza-table-tcp", 30.0, 3),
        ("xyza-table", 30.0, 3),
        ("xyza-table", 90.0, 1),
    ] {
        let rig = indexed(profile, [4.0, 7.0, 32.0, angle, 0.0, 0.0]);
        let corner = rig.tip + Vec3::X * 11.0;
        let moves = [
            vec![rig.plunge()],
            row(MoveKind::Cut, rig.tip, Vec3::X, &STATIONS),
            row(MoveKind::Link, corner, Vec3::Y, &STATIONS),
        ]
        .concat();
        let lowered = rig.lower(vec![rig.span(moves)]);
        let count = |kind| {
            lowered
                .moves()
                .filter(|motion| motion.semantic == kind)
                .count()
        };
        assert_eq!(count(MoveKind::Cut), 1, "{profile} A{angle}");
        assert_eq!(count(MoveKind::Link), links, "{profile} A{angle}");
        assert_eq!(sources(&lowered).len(), 7, "{profile} A{angle}");
    }
}

/// On a table held with the tool upright, stations that change the
/// command stay: a new feed, a machine event before the next span, a new
/// pass, a cut that turns back and a cut along the tool axis. A fed link
/// along the tool axis joins. Every canonical move is still named once, in
/// order, by the command that runs it.
#[test]
fn stations_that_change_the_command_stay_at_a_held_index() {
    let rig = indexed("xyzac-table-table", [4.0, 7.0, 32.0, 0.0, 0.0, 40.0]);
    let at = |x: f64, z: f64| rig.tip + Vec3::X * x + Vec3::Z * z;
    let cut =
        |from: (f64, f64), to: (f64, f64)| fed(MoveKind::Cut, at(from.0, from.1), at(to.0, to.1));
    let link = |from: f64, to: f64| fed(MoveKind::Link, at(22.0, from), at(22.0, to));
    let slow = |mut motion: Move| {
        motion.feed = Feed::PerMinute(300.0);
        motion
    };
    let pass = |mut motion: Move, pass: u32| {
        motion.tag.pass = Some(pass);
        motion
    };
    let spans = vec![
        rig.span(vec![
            fed(MoveKind::Plunge, at(0.0, 5.0), at(0.0, 0.0)),
            cut((0.0, 0.0), (2.0, 0.0)),
            cut((2.0, 0.0), (6.0, 0.0)),
            slow(cut((6.0, 0.0), (11.0, 0.0))),
        ]),
        Span::Event(MachineEvent::Dwell { seconds: 0.5 }),
        rig.span(vec![
            slow(cut((11.0, 0.0), (13.0, 0.0))),
            slow(cut((13.0, 0.0), (15.0, 0.0))),
        ]),
        rig.span(vec![
            pass(cut((15.0, 0.0), (17.0, 0.0)), 1),
            pass(cut((17.0, 0.0), (19.0, 0.0)), 2),
        ]),
        rig.span(vec![
            cut((19.0, 0.0), (21.0, 0.0)),
            cut((21.0, 0.0), (23.0, 0.0)),
            cut((23.0, 0.0), (22.0, 0.0)),
        ]),
        rig.span(vec![link(0.0, 1.0), link(1.0, 2.0)]),
        rig.span(vec![
            cut((22.0, 2.0), (22.0, 1.0)),
            cut((22.0, 1.0), (22.0, 0.0)),
        ]),
    ];
    let canonical: Vec<(u32, u32)> = spans
        .iter()
        .enumerate()
        .flat_map(|(span, item)| {
            let moves = match item {
                Span::ConstantAxis { moves, .. } => moves.len(),
                _ => 0,
            };
            (0..moves).map(move |index| (span as u32, index as u32))
        })
        .collect();
    let lowered = rig.lower(spans);
    let commands = |span: u32| {
        lowered
            .moves()
            .filter(|motion| motion.source.span == span)
            .map(|motion| motion.stations.len())
            .collect::<Vec<_>>()
    };
    // The plunge, the two cuts at one feed, and the slower cut.
    assert_eq!(commands(0), [0, 1, 0]);
    // The dwell stands between the slow cut and the same line carried on.
    assert_eq!(commands(2), [1]);
    assert!(matches!(
        lowered.items[3],
        LoweredItem::Event(MachineEvent::Dwell { .. })
    ));
    assert_eq!(commands(3), [0, 0]);
    assert_eq!(commands(4), [0, 0, 0]);
    assert_eq!(commands(5), [1]);
    assert_eq!(commands(6), [0, 0]);
    assert_eq!(sources(&lowered), canonical);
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
/// two, and the table winds a full turn at clearance before the third. Each
/// row is one command at the angle it is cut at, and none runs through the
/// dwell or the turn.
#[test]
fn rows_either_side_of_an_event_or_a_turn_stay_separate_commands() {
    let machine = profiles::named("xyza-table").unwrap().without_bodies();
    let setup = Setup {
        work_offset: Some([0.125, -0.625, 0.25]),
        gauge_lengths: [("flat".into(), 12.0)].into(),
        ..Setup::default()
    };
    let kin = machine.kinematics(&setup).unwrap();
    let mut options = LowerOptions {
        table_clearance_z: Some(60.0),
        exact_index_windings: true,
        ..LowerOptions::default()
    };
    let mut paths = Vec::<Toolpath>::new();
    for (name, a, x) in [("first", 28.0, 4.0), ("second", 388.0, 17.0)] {
        let joints = [x, 7.0, 32.0, a, 0.0, 0.0];
        let pose = kin.forward(joints);
        let tip = Point3::from_array(pose.tip);
        let axis = Unit3::new(Vec3::from_array(pose.axis)).unwrap();
        let cuts = |along: &[f64]| Span::ConstantAxis {
            axis,
            moves: row(MoveKind::Cut, tip, Vec3::X, along),
        };
        let spans = match paths.last() {
            None => vec![
                cuts(&[0.0, 2.0, 6.0]),
                Span::Event(MachineEvent::Dwell { seconds: 0.25 }),
                cuts(&[6.0, 8.0, 11.0]),
            ],
            Some(previous) => vec![
                Span::Reposition {
                    from: previous.end_pose().unwrap(),
                    to: Pose { tip, axis },
                    via: Clearance::Sphere {
                        center: Point3::new(0.0, 0.0, 20.0),
                        radius: 40.0,
                    },
                    reason: RepositionReason::OrientationChange,
                },
                cuts(&[0.0, 2.0, 5.0]),
            ],
        };
        paths.push(Toolpath {
            op: OpId(name.into()),
            tool: ToolId("flat".into()),
            spans,
            tolerance: Default::default(),
        });
        options.indexed_rotaries.insert(name.into(), joints);
    }
    // The rows lie on one part line: the second index is the first's
    // orientation a turn on.
    let ends = [&paths[0], &paths[1]].map(|path| path.end_pose().unwrap().tip);
    assert!((ends[1] - ends[0] - Vec3::X * 7.0).length() < 1e-12);

    let lowered = lower(&paths, &machine, &setup, &options, Some(&Above(-200.0))).unwrap();
    let cuts: Vec<_> = lowered
        .moves()
        .filter(|motion| motion.semantic == MoveKind::Cut)
        .collect();
    assert_eq!(cuts.len(), 3);
    for (cut, (angle, length)) in cuts.iter().zip([(28.0, 6.0), (28.0, 5.0), (388.0, 5.0)]) {
        assert_eq!(cut.stations.len(), 1);
        assert_eq!((cut.from[3], cut.to[3]), (angle, angle));
        assert!((tip(cut.to).distance(tip(cut.from)) - length).abs() < 1e-12);
    }
    let turned: f64 = lowered
        .moves()
        .map(|motion| motion.to[3] - motion.from[3])
        .sum();
    assert!((turned - 360.0).abs() < 1e-9, "{turned}");
    let place = |wanted: fn(&LoweredItem) -> bool| lowered.items.iter().position(wanted).unwrap();
    let first_cut =
        place(|item| matches!(item, LoweredItem::Move(motion) if motion.semantic == MoveKind::Cut));
    let dwell = place(|item| matches!(item, LoweredItem::Event(MachineEvent::Dwell { .. })));
    assert_eq!(dwell, first_cut + 1);
    assert!(matches!(
        &lowered.items[dwell + 1],
        LoweredItem::Move(motion) if motion.semantic == MoveKind::Cut
    ));
}
