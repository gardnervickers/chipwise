use chipwise_dexel::{
    stock::{Settings, StockShape},
    tool::{Tool, ToolKind},
};
use chipwise_kinematics::{
    Kinematics, LowerOptions, LoweredItem, Setup, lower,
    lower::{
        geometry::{
            Curve3, Point3, Unit3, Vec3,
            glam::{DQuat, EulerRot},
            tolerance::ToleranceStage,
        },
        toolpath::{
            Clearance, CoolantMode, CycleKind, Feed, HoleCycle, HoleTarget, InterpRule,
            MachineEvent, Move, MoveKind, MoveTag, OpId, Pose, PoseSample, RepositionReason, Span,
            SpindleDirection, ToolId, Toolpath,
        },
    },
    profiles,
};
use chipwise_sim::{
    lowered::joint_moves,
    motion::{Feed as ReplayFeed, Interpolation, JointMove, MoveKind as ReplayKind, MoveSemantic},
    verdict::simulate,
};

const FAMILIES: [&str; 3] = ["xyzac-table-table", "xyzbc-head-table", "xyzbc-head-head"];
const LEVER: f64 = 10.0;
const TIP_EPSILON: f64 = 1e-6;
const INTERVALS: u32 = 200;

fn direction(tilt: f64, azimuth: f64) -> Unit3 {
    let (s, c) = tilt.sin_cos();
    Unit3::new(Vec3::new(s * azimuth.cos(), s * azimuth.sin(), c)).unwrap()
}

fn sample(tip: Point3, axis: Unit3, kind: MoveKind) -> PoseSample {
    PoseSample {
        tip,
        axis,
        kind,
        feed: Feed::PerMinute(if kind == MoveKind::Lead { 450.0 } else { 900.0 }),
        contact: None,
        tag: MoveTag::default(),
    }
}

fn program() -> [Toolpath; 2] {
    let ball = ToolId("ball".into());
    let finish = ToolId("finish".into());
    let samples: Vec<_> = (0..=32)
        .map(|i| {
            let f = f64::from(i) / 32.0;
            let tilt = 0.35 + 0.08 * f;
            let azimuth = -0.65 + 1.3 * f;
            sample(
                20.0 * direction(tilt, azimuth).get(),
                direction(tilt + 0.06, azimuth + 0.03),
                if i <= 2 {
                    MoveKind::Lead
                } else {
                    MoveKind::Cut
                },
            )
        })
        .collect();
    let last = samples.last().unwrap();
    let from = Pose {
        tip: last.tip,
        axis: last.axis,
    };
    let axis = direction(0.46, 1.1);
    let (x, y) = axis.any_orthonormal_pair();
    let center = Point3::new(19.0, 10.0, 8.0);
    let arc = Curve3::arc_from_center(
        center + x.get() * 4.0,
        center + y.get() * 4.0,
        center,
        axis,
        1e-10,
    )
    .unwrap();
    let first_hole = HoleTarget {
        top: arc.end() - axis.get() * 3.8,
        depth: 7.0,
        retract: 3.8,
    };
    let second_hole = HoleTarget {
        top: first_hole.top + x.get() * 9.0 + axis.get() * 1.2,
        depth: 12.0,
        retract: 4.8,
    };
    let finish_start = second_hole.top + axis.get() * second_hole.retract;
    [
        Toolpath {
            op: OpId("hemisphere-and-pocket".into()),
            tool: ball.clone(),
            spans: vec![
                Span::Event(MachineEvent::ToolChange {
                    tool: ball,
                    number: 3,
                    length_register: 8,
                }),
                Span::Simultaneous {
                    samples,
                    rule: InterpRule::TipLinearAxisSlerp,
                },
                Span::Reposition {
                    from,
                    to: Pose {
                        tip: arc.start(),
                        axis,
                    },
                    via: Clearance::Plane {
                        point: 60.0 * Point3::Z,
                        normal: Unit3::Z,
                    },
                    reason: RepositionReason::OrientationChange,
                },
                Span::ConstantAxis {
                    axis,
                    moves: vec![Move {
                        curve: arc,
                        kind: MoveKind::Cut,
                        feed: Feed::PerMinute(700.0),
                        tag: MoveTag::default(),
                    }],
                },
                Span::Cycle {
                    axis,
                    cycle: HoleCycle {
                        kind: CycleKind::Dwell,
                        feed: Feed::PerMinute(170.0),
                        dwell_s: Some(0.25),
                        peck: None,
                        reentry: None,
                        lift: None,
                        shift: None,
                        shift_angle: None,
                        pitch: None,
                    },
                    holes: vec![first_hole, second_hole],
                },
                Span::Event(MachineEvent::Dwell { seconds: 0.3 }),
            ],
            tolerance: Default::default(),
        },
        Toolpath {
            op: OpId("finish".into()),
            tool: finish.clone(),
            spans: vec![
                Span::Event(MachineEvent::ToolChange {
                    tool: finish,
                    number: 7,
                    length_register: 9,
                }),
                Span::Event(MachineEvent::Spindle {
                    rpm: 2150.0,
                    direction: SpindleDirection::Cw,
                }),
                Span::Event(MachineEvent::Coolant(CoolantMode::Mist)),
                Span::ConstantAxis {
                    axis,
                    moves: vec![Move {
                        curve: Curve3::line(finish_start, finish_start + x.get() * 3.0).unwrap(),
                        kind: MoveKind::Cut,
                        feed: Feed::PerRevolution(0.11),
                        tag: MoveTag::default(),
                    }],
                },
                Span::Event(MachineEvent::SpindleStop),
            ],
            tolerance: Default::default(),
        },
    ]
}

fn slerp(a: Unit3, b: Unit3, f: f64) -> Unit3 {
    let angle = a.angle_to(&b);
    let perpendicular = a.get().cross(b.get()).cross(a.get());
    Unit3::new(perpendicular).map_or(a, |v| {
        Unit3::new(a.get() * (angle * f).cos() + v.get() * (angle * f).sin()).unwrap()
    })
}

fn assert_chord(
    motion: &JointMove,
    machine: &dyn Kinematics,
    from: &PoseSample,
    to: &PoseSample,
    angular_share: f64,
) -> (f64, f64) {
    let delta = to.tip - from.tip;
    let fraction = |point: Point3| (point - from.tip).dot(delta) / delta.length_squared();
    let from_f = fraction(Point3::new(motion.from[0], motion.from[1], motion.from[2]));
    let to_f = fraction(Point3::new(motion.to[0], motion.to[1], motion.to[2]));
    assert!(from_f >= -1e-12 && to_f <= 1.0 + 1e-12 && to_f > from_f);
    for i in 0..=INTERVALS {
        let f = f64::from(i) / f64::from(INTERVALS);
        let pose = motion.pose(machine, f);
        let intended = from_f + f * (to_f - from_f);
        let expected_tip = from.tip + intended * delta;
        assert!(Point3::from_array(pose.tip).distance(expected_tip) < TIP_EPSILON);
        let physical =
            machine.forward_with_gauge(motion.physical_joints(machine, f), motion.gauge_length);
        assert!(Point3::from_array(physical.tip).distance(expected_tip) < TIP_EPSILON);
        let error = Unit3::new(Vec3::from_array(pose.axis))
            .unwrap()
            .angle_to(&slerp(from.axis, to.axis, intended));
        assert!(error <= angular_share + 1e-12, "{error} > {angular_share}");
    }
    (from_f, to_f)
}

#[test]
fn mixed_program_replays_on_each_family_with_sources_events_and_timing() {
    let paths = program();
    let expected_events: Vec<_> = paths
        .iter()
        .flat_map(|path| &path.spans)
        .filter_map(|span| match span {
            Span::Event(event) => Some(event),
            _ => None,
        })
        .collect();
    let theta = 0.19_f64;
    let (s, c) = theta.sin_cos();
    let setup = Setup {
        work_from_part: [
            c, -s, 0.0, 4.0, s, c, 0.0, -2.0, 0.0, 0.0, 1.0, 3.0, 0.0, 0.0, 0.0, 1.0,
        ],
        work_offset: Some([11.0, -7.0, 21.0]),
        gauge_lengths: [("ball".into(), 56.0), ("finish".into(), 48.0)].into(),
        ..Setup::default()
    };
    let options = LowerOptions {
        axis_lever: LEVER,
        ..LowerOptions::default()
    };
    let angular_share = options.tolerance.share(ToleranceStage::Orientation) / LEVER;
    let tessellation = options.tolerance.share(ToleranceStage::Tessellation);
    for name in FAMILIES {
        let machine = profiles::named(name).unwrap();
        let path = lower(&paths, &machine, &setup, &options, None)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let kinematics = machine.kinematics(&setup).unwrap();
        let events: Vec<_> = path
            .items
            .iter()
            .filter_map(|item| match item {
                LoweredItem::Event(event) => Some(event),
                _ => None,
            })
            .collect();
        assert_eq!(events, expected_events);

        let motions = joint_moves(&path);
        let Span::Simultaneous { samples, .. } = &paths[0].spans[1] else {
            unreachable!()
        };
        let mut replayed_fraction = vec![0.0; samples.len()];
        for motion in &motions {
            assert_eq!(motion.interp, Interpolation::Tcp);
            assert!(motion.t1 > motion.t0);
            let op = motion.op.unwrap();
            assert_eq!(motion.tool, Some(op));
            assert_eq!(motion.gauge_length, [56.0, 48.0][op]);
            let fraction = 0.37;
            let physical = motion.physical_joints(kinematics.as_ref(), fraction);
            let from_fk = kinematics.forward_with_gauge(physical, motion.gauge_length);
            let from_replay = motion.pose(kinematics.as_ref(), fraction);
            assert!(Point3::from_array(from_fk.tip).distance(from_replay.tip.into()) < TIP_EPSILON);
            assert!(
                (motion.time_at(fraction) - (motion.t0 + fraction * (motion.t1 - motion.t0))).abs()
                    < 1e-10
            );
            let source = motion.source.unwrap();
            match &paths[op].spans[source.span as usize] {
                Span::Simultaneous { samples, .. } => {
                    let i = source.index as usize;
                    let from = &samples[i - 1];
                    let to = &samples[i];
                    let (start, end) =
                        assert_chord(motion, kinematics.as_ref(), from, to, angular_share);
                    assert!((start - replayed_fraction[i]).abs() < 1e-12);
                    replayed_fraction[i] = end;
                    let (semantic, feed) = if to.kind == MoveKind::Lead {
                        (MoveSemantic::Lead, 450.0)
                    } else {
                        (MoveSemantic::Cut, 900.0)
                    };
                    assert_eq!(motion.semantic, Some(semantic));
                    assert_eq!(motion.feed, Some(ReplayFeed::PerMin(feed)));
                }
                Span::Reposition { .. } => {
                    assert!(motion.is_non_cutting());
                    if motion.has_rotary_motion() {
                        assert_eq!(motion.from[..3], motion.to[..3]);
                        assert!((motion.to[2] - 60.0).abs() < TIP_EPSILON);
                    }
                }
                Span::ConstantAxis { axis, moves } => {
                    let curve = moves[source.index as usize].curve;
                    assert!(!motion.has_rotary_motion());
                    for i in 0..=INTERVALS {
                        let f = f64::from(i) / f64::from(INTERVALS);
                        let pose = motion.pose(kinematics.as_ref(), f);
                        let tip = Point3::from_array(pose.tip);
                        match curve {
                            Curve3::Arc { center, normal, .. } => {
                                let radial = tip - center;
                                assert!(radial.dot(normal.get()).abs() < TIP_EPSILON);
                                assert!((radial.length() - 4.0).abs() <= tessellation);
                            }
                            Curve3::Line { .. } => {
                                assert!(
                                    tip.distance(curve.point_at(f * curve.length())) < TIP_EPSILON
                                );
                            }
                            Curve3::Helix { .. } => unreachable!(),
                        }
                        let actual = Unit3::new(Vec3::from_array(pose.axis)).unwrap();
                        assert!(actual.angle_to(axis) < 1e-9);
                    }
                    if op == 1 {
                        assert_eq!(motion.feed, Some(ReplayFeed::PerRev(0.11)));
                        assert_eq!(motion.spindle_rpm, Some(2150.0));
                    }
                }
                Span::Cycle { axis, holes, .. } => {
                    assert!(!motion.has_rotary_motion());
                    let pose = motion.pose(kinematics.as_ref(), 0.5);
                    assert!(
                        Unit3::new(Vec3::from_array(pose.axis))
                            .unwrap()
                            .angle_to(axis)
                            < 1e-9
                    );
                    if motion.semantic == Some(MoveSemantic::Plunge) {
                        let hole = holes[source.index as usize];
                        let tip = Point3::from_array(motion.pose(kinematics.as_ref(), 1.0).tip);
                        assert!(tip.distance(hole.top - axis.get() * hole.depth) < TIP_EPSILON);
                        assert_eq!(motion.feed, Some(ReplayFeed::PerMin(170.0)));
                    }
                    let start = Point3::new(motion.from[0], motion.from[1], motion.from[2]);
                    let end = Point3::new(motion.to[0], motion.to[1], motion.to[2]);
                    if (end - start).cross(axis.get()).length() > TIP_EPSILON {
                        let level = |p: Point3| p.dot(axis.get());
                        let safe = holes
                            .iter()
                            .map(|hole| level(hole.top) + hole.retract)
                            .fold(f64::NEG_INFINITY, f64::max);
                        assert!(level(start).min(level(end)) >= safe - TIP_EPSILON);
                    }
                }
                Span::Spline { .. } => panic!("the baseline fixture contains no spline motion"),
                Span::Event(_) => panic!("a machine event emitted an unlabelled motion"),
            }
        }
        assert!(
            replayed_fraction[1..]
                .iter()
                .all(|f| (f - 1.0).abs() < 1e-12)
        );
        assert!(motions.iter().any(JointMove::has_rotary_motion));
        assert_eq!(
            motions
                .iter()
                .filter(|m| m.semantic == Some(MoveSemantic::Plunge))
                .count(),
            2
        );
        let timed_motion: f64 = motions.iter().map(|m| m.t1 - m.t0).sum();
        assert!((path.total_time_s - timed_motion - 0.8).abs() < 1e-9);
        assert_eq!(motions.last().unwrap().t1, path.total_time_s);
        assert!(motions.windows(2).all(|pair| pair[0].t1 <= pair[1].t0));
        assert!(
            motions[0]
                .samples_with_extent(kinematics.as_ref(), 0.05, LEVER)
                .unwrap()
                .len()
                >= 2
        );
    }
}

#[test]
fn dense_tcp_replay_stays_within_orientation_share_for_seeded_large_moves() {
    let mut seed = 0x59d5_f1a2_c6b0_9e78_u64;
    let mut random = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        f64::from((seed >> 32) as u32) / f64::from(u32::MAX)
    };
    let options = LowerOptions {
        axis_lever: LEVER,
        ..LowerOptions::default()
    };
    let angular_share = options.tolerance.share(ToleranceStage::Orientation) / LEVER;
    for name in FAMILIES.into_iter().chain(["xyzac-tight"]) {
        let machine = profiles::named(name).unwrap();
        for mounting in 0..4 {
            let rotation = DQuat::from_euler(
                EulerRot::XYZ,
                2.0 * random() - 1.0,
                2.0 * random() - 1.0,
                2.0 * random() - 1.0,
            );
            let x = rotation * Vec3::X;
            let y = rotation * Vec3::Y;
            let z = rotation * Vec3::Z;
            let t = Vec3::new(24.0 * random(), -30.0 * random(), 20.0 * random());
            let setup = Setup {
                work_from_part: [
                    x.x, y.x, z.x, t.x, x.y, y.y, z.y, t.y, x.z, y.z, z.z, t.z, 0.0, 0.0, 0.0, 1.0,
                ],
                gauge_lengths: [("ball".into(), 45.0)].into(),
                ..Setup::default()
            };
            let kinematics = machine.kinematics(&setup).unwrap();
            let part_direction = |tilt_deg: f64, azimuth_deg: f64| {
                let work = direction(tilt_deg.to_radians(), azimuth_deg.to_radians());
                Unit3::new(rotation.conjugate() * work.get()).unwrap()
            };
            let tight = name == "xyzac-tight";
            let mut subdivisions = 0;
            for case in 0..8 {
                let theta = -180.0 + 360.0 * random();
                let (from_tilt, to_tilt, azimuth_change) = if tight {
                    (
                        12.0 + 4.0 * random(),
                        18.0 + 11.0 * random(),
                        40.0 + 40.0 * random(),
                    )
                } else {
                    (
                        65.0 + 5.0 * random(),
                        72.0 + 8.0 * random(),
                        75.0 + 35.0 * random(),
                    )
                };
                // Work-frame spherical caps stay reachable along these
                // chords, and the bounded azimuth gap keeps them off the pole.
                let from = sample(
                    Vec3::new(2.0 * random(), -10.0 * random(), 9.0),
                    part_direction(from_tilt, theta),
                    MoveKind::Cut,
                );
                let to = sample(
                    Vec3::new(15.0 + 4.0 * random(), 7.0 * random(), 15.0),
                    part_direction(to_tilt, theta + azimuth_change),
                    MoveKind::Cut,
                );
                if !tight {
                    assert!(from.axis.angle_to(&to.axis).to_degrees() > 60.0);
                }
                let operation = Toolpath {
                    op: OpId("random-chord".into()),
                    tool: ToolId("ball".into()),
                    spans: vec![Span::Simultaneous {
                        samples: vec![from.clone(), to.clone()],
                        rule: InterpRule::TipLinearAxisSlerp,
                    }],
                    tolerance: Default::default(),
                };
                let path =
                    lower(&[operation], &machine, &setup, &options, None).unwrap_or_else(|error| {
                        panic!("{name}, mounting {mounting}, case {case}: {error}")
                    });
                let motions = joint_moves(&path);
                assert!(!motions.is_empty());
                let mut replayed_fraction = 0.0;
                for motion in &motions {
                    let (start, end) =
                        assert_chord(motion, kinematics.as_ref(), &from, &to, angular_share);
                    assert!((start - replayed_fraction).abs() < 1e-12);
                    replayed_fraction = end;
                }
                assert!((replayed_fraction - 1.0).abs() < 1e-12);
                subdivisions += motions.len() - 1;
            }
            assert!(subdivisions > 8, "{name} did not exercise subdivision");
        }
    }
}

#[test]
fn rewind_returns_to_the_cut_as_a_fed_lead_in_replay() {
    let machine = profiles::named("xyzac-tight").unwrap();
    let setup = Setup {
        start_joints: Some([0.0, 0.0, 0.0, 20.0, 0.0, 0.0]),
        ..Setup::default()
    };
    let kinematics = machine.kinematics(&setup).unwrap();
    let samples: Vec<_> = (0..=81)
        .map(|i| {
            let angle = 5.0 * f64::from(i);
            let pose = kinematics.forward([0.0, 0.0, 0.0, 20.0, 0.0, angle]);
            let mut sample = sample(
                Vec3::X * f64::from(i) * 0.2,
                Unit3::new(Vec3::from_array(pose.axis)).unwrap(),
                MoveKind::Cut,
            );
            sample.feed = Feed::PerMinute(450.0 + f64::from(i));
            sample
        })
        .collect();
    let operation = Toolpath {
        op: OpId("rewind-fed-approach".into()),
        tool: ToolId("ball".into()),
        spans: vec![Span::Simultaneous {
            samples: samples.clone(),
            rule: InterpRule::TipLinearAxisSlerp,
        }],
        tolerance: Default::default(),
    };
    let lowered = lower(
        &[operation],
        &machine,
        &setup,
        &LowerOptions::default(),
        None,
    )
    .unwrap();
    let rewinds: Vec<_> = lowered
        .items
        .iter()
        .filter_map(|item| match item {
            LoweredItem::Reposition(reposition)
                if reposition.reason == RepositionReason::Rewind =>
            {
                Some(reposition)
            }
            _ => None,
        })
        .collect();
    assert_eq!(rewinds.len(), 1);
    let approach = rewinds[0].expanded.last().unwrap();
    let moves = joint_moves(&lowered);
    let replay = moves
        .iter()
        .find(|motion| motion.t0 == approach.start_s)
        .unwrap();
    let source = replay.source.unwrap();
    let incoming = source.index as usize;
    assert!(incoming > 0 && incoming < samples.len());
    assert_eq!(replay.to[..3], samples[incoming - 1].tip.to_array());
    let Feed::PerMinute(feed) = samples[incoming].feed else {
        unreachable!()
    };
    assert_eq!(source.span, 0);
    assert_eq!(replay.kind, ReplayKind::Linear);
    assert_eq!(replay.semantic, Some(MoveSemantic::Lead));
    assert_eq!(replay.feed, Some(ReplayFeed::PerMin(feed)));
    assert!(!replay.is_non_cutting());
    assert_eq!(replay.from, approach.from);
    assert_eq!(replay.to, approach.to);
    assert!((replay.t1 - replay.t0 - approach.achievable_duration_s()).abs() < 1e-12);
    let distance = Vec3::from_slice(&replay.from).distance(Vec3::from_slice(&replay.to));
    let nominal = 60.0 * distance / feed;
    assert!((approach.duration_s - nominal).abs() < 1e-12);
    assert!(replay.t1 - replay.t0 > nominal);
}

#[test]
fn analytic_helix_and_fed_link_keep_geometry_and_semantics_in_replay() {
    let arc = Curve3::helix(
        Point3::new(4.0, 0.0, 0.0),
        Point3::new(0.0, -4.0, 3.0),
        Point3::ZERO,
        Unit3::NEG_Z,
        1,
        1e-10,
    )
    .unwrap();
    let rapid = Curve3::line(Point3::new(4.0, 0.0, 5.0), arc.start()).unwrap();
    let link = Curve3::line(arc.end(), arc.end() + Point3::Z).unwrap();
    let operation = Toolpath {
        op: OpId("helical-ramp".into()),
        tool: ToolId("ball".into()),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: [
                (rapid, MoveKind::Rapid, Feed::Rapid),
                (arc, MoveKind::Ramp, Feed::PerMinute(500.0)),
                (link, MoveKind::Link, Feed::PerMinute(600.0)),
            ]
            .into_iter()
            .map(|(curve, kind, feed)| Move {
                curve,
                kind,
                feed,
                tag: MoveTag::default(),
            })
            .collect(),
        }],
        tolerance: Default::default(),
    };
    let machine = profiles::named("xyz").unwrap();
    let setup = Setup::default();
    let path = lower(
        &[operation],
        &machine,
        &setup,
        &LowerOptions::default(),
        None,
    )
    .unwrap();
    let motions = joint_moves(&path);
    assert_eq!(motions.len(), 3);
    assert_eq!(motions[0].kind, ReplayKind::Rapid);
    assert_eq!(motions[0].semantic, Some(MoveSemantic::Rapid));
    assert_eq!(motions[0].feed, None);
    assert_eq!(motions[1].semantic, Some(MoveSemantic::Ramp));
    assert_eq!(motions[1].feed, Some(ReplayFeed::PerMin(500.0)));
    assert_eq!(
        motions[1].kind,
        ReplayKind::Arc {
            center: [0.0; 3],
            normal: [0.0, 0.0, -1.0],
            sweep: arc.sweep().unwrap(),
        }
    );
    let command = path.moves().nth(1).unwrap();
    let nominal = arc.length() * 60.0 / 500.0;
    let duration = motions[1].t1 - motions[1].t0;
    assert!((command.duration_s - nominal).abs() < 1e-10);
    assert!((duration - command.achievable_duration_s()).abs() < 1e-10);
    assert!(duration > nominal);
    assert_eq!(motions[2].kind, ReplayKind::Linear);
    assert_eq!(motions[2].feed, Some(ReplayFeed::PerMin(600.0)));
    assert_eq!(motions[2].semantic, Some(MoveSemantic::Link));
    assert!(motions[2].is_non_cutting());
    let kinematics = machine.kinematics(&setup).unwrap();
    for i in 0..=INTERVALS {
        let f = f64::from(i) / f64::from(INTERVALS);
        let pose = motions[1].pose(kinematics.as_ref(), f);
        assert!(
            Point3::from_array(pose.tip).distance(arc.point_at(f * arc.length())) < TIP_EPSILON
        );
        assert_eq!(pose.axis, [0.0, 0.0, 1.0]);
    }
    let stock = StockShape::Box {
        min: [-2.9, -2.9, -2.0],
        max: [2.9, 2.9, 2.0],
    };
    let tool = Tool {
        id: "ball".into(),
        number: 1,
        kind: ToolKind::Ball,
        diameter: 2.0,
        corner_radius: 1.0,
        flute_length: 4.0,
        stickout: 6.0,
        gauge_length: None,
        shank_diameter: 2.0,
        holder: Vec::new(),
        tip_angle: 118.0,
        tip_diameter: 0.0,
        neck_diameter: None,
        neck_length: None,
        revolved: None,
    };
    let result = simulate(
        kinematics.as_ref(),
        &motions,
        stock,
        &[tool],
        None,
        Settings {
            spacing: Some(0.25),
            ..Settings::default()
        },
    )
    .unwrap();
    assert!(result.summary.remaining_mm3 < 5.8 * 5.8 * 4.0);
}
