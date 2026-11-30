use chipwise_geom::{Point3, Unit3, Vec3};
use chipwise_kinematics::{
    JointName, Joints, Kinematics, LowerOptions, LoweredItem, LoweredReposition, RotaryTravel,
    Setup, TcpMotion, TcpMove, lower, profiles,
};
use chipwise_toolpath::{
    Feed, InterpRule, MoveKind, OpId, PoseSample, RepositionReason, Span, ToolId, Toolpath,
};

const A: usize = JointName::A.index();
const C: usize = JointName::C.index();
const EPS: f64 = 1e-8;

fn setup() -> Setup {
    Setup {
        start_joints: Some([0., 0., 0., 20., 0., 0.]),
        work_offset: Some([0.; 3]),
        gauge_lengths: [("ball".to_owned(), 0.)].into(),
        ..Setup::default()
    }
}

fn tool_axis(kin: &dyn Kinematics, joints: Joints) -> Unit3 {
    Unit3::new(Vec3::from_array(kin.forward(joints).axis)).unwrap()
}

fn tip([x, y, z, ..]: Joints) -> Point3 {
    Point3::new(x, y, z)
}

fn precession(kin: &dyn Kinematics, total: u32, rapid: bool) -> Vec<PoseSample> {
    (0..=total / 5)
        .map(|i| {
            let axis = tool_axis(kin, [0., 0., 0., 20., 0., f64::from(i * 5)]);
            let (kind, feed) = if rapid {
                (MoveKind::Rapid, Feed::Rapid)
            } else {
                (MoveKind::Cut, Feed::PerMinute(481. + f64::from(i)))
            };
            PoseSample {
                tip: Point3::new(f64::from(i) / 5., 0., 0.),
                axis,
                kind,
                feed,
                contact: None,
                tag: Default::default(),
            }
        })
        .collect()
}

fn path(samples: Vec<PoseSample>) -> Toolpath {
    Toolpath {
        op: OpId("precession".into()),
        tool: ToolId("ball".into()),
        spans: vec![Span::Simultaneous {
            samples,
            rule: InterpRule::TipLinearAxisSlerp,
        }],
        tolerance: Default::default(),
    }
}

fn check_approach(approach: &TcpMove, interrupted: &PoseSample, rapid_rate: f64) {
    assert_eq!(approach.feed, interrupted.feed);
    let speed = match interrupted.feed {
        Feed::Rapid => {
            assert_eq!(approach.motion, TcpMotion::Rapid);
            assert_eq!(approach.semantic, MoveKind::Rapid);
            rapid_rate
        }
        Feed::PerMinute(speed) => {
            assert_eq!(approach.motion, TcpMotion::Linear);
            assert_eq!(approach.semantic, MoveKind::Lead);
            speed
        }
        Feed::PerRevolution(_) => unreachable!("fixture uses feed per minute"),
    };
    let nominal = tip(approach.from).distance(tip(approach.to)) * 60. / speed;
    assert!((approach.duration_s - nominal).abs() < EPS);
}

fn check_rewind(
    kin: &dyn Kinematics,
    rewind: &LoweredReposition,
    samples: &[PoseSample],
    rapid_rate: f64,
) {
    assert_eq!(rewind.reason, RepositionReason::Rewind);
    let [retract, unwind, transfers @ .., approach] = &rewind.expanded[..] else {
        panic!("rewind must retract, unwind and approach")
    };
    let sample_index = approach.source.index as usize;
    assert!(sample_index > 0);
    let anchor = &samples[sample_index - 1];
    assert!((tip(retract.from) - anchor.tip).length() < EPS);
    assert!((tip(approach.to) - anchor.tip).length() < EPS);
    assert!(rewind.expanded.iter().all(|m| m.flags.rewind));
    for pair in rewind.expanded.windows(2) {
        assert_eq!(pair[0].to, pair[1].from);
    }
    for m in [retract, unwind].into_iter().chain(transfers) {
        assert_eq!(m.motion, TcpMotion::Rapid);
        assert_eq!(m.feed, Feed::Rapid);
    }

    assert_eq!(retract.semantic, MoveKind::Retract);
    assert_eq!(retract.from[3..], retract.to[3..]);
    let withdrawal = tip(retract.to) - tip(retract.from);
    assert!(withdrawal.length() > 0.);
    assert!(
        withdrawal
            .normalize()
            .distance(tool_axis(kin, retract.from).get())
            < EPS
    );

    assert_eq!(unwind.semantic, MoveKind::Link);
    assert_eq!(unwind.from[..3], unwind.to[..3]);
    assert!((unwind.from[C] - unwind.to[C]).abs() >= 180. - EPS);
    for transfer in transfers {
        assert_eq!(transfer.semantic, MoveKind::Link);
        assert_eq!(transfer.from[3..], transfer.to[3..]);
    }

    assert_eq!(approach.from[3..], approach.to[3..]);
    let withdrawal = tip(approach.from) - tip(approach.to);
    assert!(withdrawal.length() > 0.);
    assert!(
        withdrawal
            .normalize()
            .distance(tool_axis(kin, approach.to).get())
            < EPS
    );
    check_approach(approach, &samples[sample_index], rapid_rate);
}

#[test]
fn rewind_for_a_rapid_sample_keeps_the_approach_rapid() {
    let machine = profiles::named("xyzac-tight").unwrap();
    let setup = setup();
    let kin = machine.kinematics(&setup).unwrap();
    let samples = precession(kin.as_ref(), 405, true);
    let lowered = lower(
        &[path(samples.clone())],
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
            LoweredItem::Reposition(rewind) => Some(rewind),
            _ => None,
        })
        .collect();
    assert_eq!(rewinds.len(), 1);
    check_rewind(
        kin.as_ref(),
        rewinds[0],
        &samples,
        machine.machine().max_rapid_mm_min.unwrap(),
    );
}

#[test]
fn multi_turn_cut_uses_the_minimum_rewinds_and_keeps_each_cut_chord() {
    const TOTAL: u32 = 1200;
    let setup = setup();
    let initial = setup.start_joints.unwrap();
    for name in ["xyzac-tight", "xyzac-table-table"] {
        let machine = profiles::named(name).unwrap();
        let kin = machine.kinematics(&setup).unwrap();
        let samples = precession(kin.as_ref(), TOTAL, false);
        let spin = machine
            .rotaries()
            .iter()
            .find(|axis| axis.name == JointName::C)
            .unwrap();
        let min_rewinds = match spin.travel {
            RotaryTravel::Continuous => 0,
            RotaryTravel::Limited { min, max } => {
                // Positive precession has max - initial travel before the first
                // rewind, and at most one full travel width between later
                // rewinds. Moving off the original branch can occur at a
                // rewind, so it cannot improve this lower bound.
                let remaining = (f64::from(TOTAL) - (max - initial[C])).max(0.);
                let bound = (remaining / (max - min)).ceil() as usize;
                // A same-branch reset from max to max - 360 is legal and
                // provides another turn. For this fixture it meets the bound.
                assert!(max - 360. >= min);
                assert!(remaining <= 360. * bound as f64);
                bound
            }
        };
        let options = LowerOptions {
            axis_lever: 5.,
            ..LowerOptions::default()
        };
        let lowered = lower(&[path(samples.clone())], &machine, &setup, &options, None).unwrap();
        let mut next_sample = 1;
        let mut rewind_count = 0;
        let mut previous = initial;
        let mut progress = samples[0].tip;
        for item in &lowered.items {
            match item {
                LoweredItem::Move(m) => {
                    assert_eq!(m.semantic, MoveKind::Cut);
                    assert_eq!(m.source.index as usize, next_sample);
                    assert!((tip(m.from) - progress).length() < EPS);
                    let end = samples[next_sample].tip;
                    let dest = tip(m.to);
                    assert!(dest.x > progress.x && dest.x <= end.x + EPS);
                    assert!(dest.y.abs() < EPS && dest.z.abs() < EPS);
                    assert_eq!(m.from[A].signum(), m.to[A].signum());
                    assert!(m.to[C] > m.from[C] && (m.to[C] - m.from[C]).abs() < 10.);
                    if dest.distance(end) < EPS {
                        next_sample += 1;
                    }
                    progress = dest;
                }
                LoweredItem::Reposition(rewind) => {
                    rewind_count += 1;
                    check_rewind(
                        kin.as_ref(),
                        rewind,
                        &samples,
                        machine.machine().max_rapid_mm_min.unwrap(),
                    );
                    assert!((tip(rewind.expanded[0].from) - progress).length() < EPS);
                }
                other => panic!("unexpected item in pure precession: {other:?}"),
            }
        }
        for m in lowered.moves() {
            assert!(
                m.from
                    .iter()
                    .zip(previous)
                    .all(|(a, b)| (a - b).abs() < EPS)
            );
            for fraction in [0., 0.25, 0.5, 0.75, 1.] {
                let joints = std::array::from_fn(|i| m.from[i] + (m.to[i] - m.from[i]) * fraction);
                assert!(
                    machine
                        .rotaries()
                        .iter()
                        .all(|axis| axis.travel.contains(joints[axis.name.index()]))
                );
                let carriage = kin.joints_for_tip(tip(joints).to_array(), joints, 0.);
                assert!(
                    machine
                        .linear()
                        .iter()
                        .all(|axis| axis.contains(carriage[axis.name.index()]))
                );
            }
            previous = m.to;
        }
        assert_eq!(next_sample, samples.len());
        assert!((progress - samples.last().unwrap().tip).length() < EPS);
        assert_eq!(rewind_count, min_rewinds);
        if spin.travel == RotaryTravel::Continuous {
            assert!((previous[C] - f64::from(TOTAL)).abs() < EPS);
        }
    }
}
