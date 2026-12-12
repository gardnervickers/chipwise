use chipwise_geom::{Point3, Unit3, Vec3};
use chipwise_kinematics::{
    JointName, Joints, Kinematics, LowerOptions, LoweredItem, LoweredReposition, LoweringError,
    MachineModel, PoseClearance, ProfileError, RotaryTravel, Setup, TcpMotion, TcpMove, lower,
    profiles,
};
use chipwise_toolpath::{
    Clearance, Feed, InterpRule, MoveKind, OpId, Pose, PoseSample, RepositionReason, Span, ToolId,
    Toolpath,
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

fn check_approach(approach: &TcpMove, interrupted: &PoseSample) {
    assert_eq!(approach.feed, interrupted.feed);
    match interrupted.feed {
        Feed::Rapid => {
            assert_eq!(approach.motion, TcpMotion::Rapid);
            assert_eq!(approach.semantic, MoveKind::Rapid);
        }
        Feed::PerMinute(speed) => {
            assert_eq!(approach.motion, TcpMotion::Linear);
            assert_eq!(approach.semantic, MoveKind::Lead);
            let nominal = tip(approach.from).distance(tip(approach.to)) * 60. / speed;
            assert!(approach.duration_s >= nominal - EPS);
        }
        Feed::PerRevolution(_) => unreachable!("fixture uses feed per minute"),
    }
}

fn check_rewind(kin: &dyn Kinematics, rewind: &LoweredReposition, samples: &[PoseSample]) {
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
    check_approach(approach, &samples[sample_index]);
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
    check_rewind(kin.as_ref(), rewinds[0], &samples);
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
                    check_rewind(kin.as_ref(), rewind, &samples);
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

#[test]
fn twenty_turns_obey_a_two_turn_winding_limit_and_rewind_at_pass_boundaries() {
    const DEGREES: u32 = 20 * 360;
    const SAMPLES_PER_TURN: usize = 360 / 5;
    let legacy = profiles::named("xyzac-table-table").unwrap();
    let setup = setup();
    let kin = legacy.kinematics(&setup).unwrap();
    let mut samples = precession(kin.as_ref(), DEGREES, false);
    for (i, sample) in samples.iter_mut().enumerate() {
        sample.tag.pass = Some((i.saturating_sub(1) / SAMPLES_PER_TURN) as u32);
    }
    let job = path(samples.clone());
    let options = LowerOptions::default();
    let run = |machine: &MachineModel, options: &LowerOptions| {
        lower(std::slice::from_ref(&job), machine, &setup, options, None)
    };

    let mut record = legacy.machine().clone();
    record.additional_fields.remove("continuous_rotaries");
    let c = record
        .rotaries
        .iter_mut()
        .find(|axis| axis.name == "C")
        .unwrap();
    c.continuous = true;
    let typed_unlimited = MachineModel::from_machine(&record).unwrap();
    let unlimited = run(&legacy, &options).unwrap();
    assert_eq!(run(&typed_unlimited, &options).unwrap(), unlimited);
    assert!((unlimited.max_winding_deg["C"] - f64::from(DEGREES)).abs() < EPS);

    let c = record
        .rotaries
        .iter_mut()
        .find(|axis| axis.name == "C")
        .unwrap();
    c.winding_limit_deg = Some(720.0);
    let bounded = MachineModel::from_machine(&record).unwrap();
    assert_eq!(bounded.rotaries()[0].winding_limit_deg, Some(720.0));
    let lowered = run(&bounded, &options).unwrap();
    assert!(lowered.max_winding_deg["C"] <= 720.0);
    let mut rewind_count = 0;
    for item in &lowered.items {
        if let LoweredItem::Reposition(rewind) = item {
            rewind_count += 1;
            check_rewind(kin.as_ref(), rewind, &samples);
            let source = rewind.expanded[0].source.index as usize;
            assert_ne!(samples[source - 1].tag.pass, samples[source].tag.pass);
        }
    }
    assert_eq!(rewind_count, 5);
    assert!(
        lowered
            .moves()
            .all(|movement| { movement.from[C].abs() <= 720.0 && movement.to[C].abs() <= 720.0 })
    );

    let disabled = LowerOptions {
        allow_rewind: false,
        ..options
    };
    assert!(
        matches!(run(&bounded, &disabled), Err(LoweringError::WindingExhausted { at }) if at.span == 0 && at.index > 100)
    );
}

#[test]
fn winding_preference_uses_existing_repositions_without_adding_retracts() {
    const TURNS: usize = 10;
    const SAMPLES_PER_TURN: usize = 360 / 5;
    let machine = profiles::named("xyzac-table-table").unwrap();
    let setup = setup();
    let kin = machine.kinematics(&setup).unwrap();
    let samples = precession(kin.as_ref(), TURNS as u32 * 360, false);
    let mut job = path(Vec::new());
    job.spans = Vec::new();
    for turn in 0..TURNS {
        let start = turn * SAMPLES_PER_TURN;
        if start > 0 {
            let at = Pose {
                tip: samples[start].tip,
                axis: samples[start].axis,
            };
            job.spans.push(Span::Reposition {
                from: at,
                to: at,
                via: Clearance::Plane {
                    point: at.tip + at.axis.get() * 15.,
                    normal: at.axis,
                },
                reason: RepositionReason::BetweenPasses,
            });
        }
        job.spans.push(Span::Simultaneous {
            samples: samples[start..=start + SAMPLES_PER_TURN].to_vec(),
            rule: InterpRule::TipLinearAxisSlerp,
        });
    }
    let options = LowerOptions {
        allow_rewind: false,
        ..LowerOptions::default()
    };
    let run = |machine| lower(std::slice::from_ref(&job), machine, &setup, &options, None).unwrap();
    let unlimited = run(&machine);
    assert!((unlimited.max_winding_deg["C"] - 3600.0).abs() < EPS);
    let mut record = machine.machine().clone();
    record
        .rotaries
        .iter_mut()
        .find(|axis| axis.name == "C")
        .unwrap()
        .prefer_unwound = true;
    let preferred = run(&MachineModel::from_machine(&record).unwrap());
    assert!(
        preferred.max_winding_deg["C"] <= 2160.0 + EPS,
        "{:?}",
        preferred.max_winding_deg
    );
    let repositions: Vec<_> = preferred
        .items
        .iter()
        .filter_map(|item| match item {
            LoweredItem::Reposition(reposition) => Some(reposition),
            _ => None,
        })
        .collect();
    assert_eq!(repositions.len(), TURNS - 1);
    assert!(
        repositions
            .iter()
            .any(|reposition| reposition.reason == RepositionReason::Rewind)
    );
}

#[test]
fn winding_limits_are_validated_with_the_rotary_address() {
    let limit = |fields: &str| {
        MachineModel::from_json(&format!(
            r#"{{
            "name": "winding-validation", "min_rpm": 100, "max_rpm": 3000,
            "peak_torque_rpm": 1000, "max_feed_mm_min": 800, "spindle_power_kw": 0.5,
            "tcp": {{"on": ["G43.4"], "off": ["G49"]}},
            "rotaries": [{{"name": "A", "min": -180, "max": 180, {fields}}}]
        }}"#
        ))
    };
    let valid =
        limit(r#""continuous": true, "winding_limit_deg": 720, "prefer_unwound": true"#).unwrap();
    let axis = valid.rotaries()[0];
    assert!(axis.continuous && axis.prefer_unwound);
    assert_eq!(
        axis.travel,
        RotaryTravel::Limited {
            min: -720.0,
            max: 720.0
        }
    );
    for fields in [
        r#""winding_limit_deg": 720"#,
        r#""continuous": true, "winding_limit_deg": -1"#,
    ] {
        assert!(
            matches!(limit(fields), Err(ProfileError::InvalidWindingLimit(axis)) if axis == "A")
        );
    }
}

const TURNS: u32 = 20;

/// Wind C `turns` turns, then reposition into an operation indexed at
/// `c` degrees. Returns the reposition into the indexed operation.
fn index_after_winding(
    machine: &MachineModel,
    clearance: Option<&dyn PoseClearance>,
    turns: u32,
    c: f64,
) -> LoweredReposition {
    let setup = setup();
    let kin = machine.kinematics(&setup).unwrap();
    let samples = precession(kin.as_ref(), turns * 360, false);
    let end = samples.last().unwrap();
    let end = Pose {
        tip: end.tip,
        axis: end.axis,
    };
    let wound = path(samples);
    let index = [0., 0., 0., 20., 0., c];
    let axis = tool_axis(kin.as_ref(), index);
    let flat = Toolpath {
        op: OpId("flat".into()),
        tool: ToolId("ball".into()),
        spans: vec![
            Span::Reposition {
                from: end,
                to: Pose {
                    tip: Point3::ZERO,
                    axis,
                },
                via: Clearance::Sphere {
                    center: Point3::ZERO,
                    radius: 30.,
                },
                reason: RepositionReason::OrientationChange,
            },
            Span::ConstantAxis {
                axis,
                moves: vec![chipwise_toolpath::Move {
                    curve: chipwise_geom::Curve3::line(Point3::ZERO, Point3::new(1., 0., 0.))
                        .unwrap(),
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(400.),
                    tag: Default::default(),
                }],
            },
        ],
        tolerance: Default::default(),
    };
    let options = LowerOptions {
        indexed_rotaries: [("flat".to_owned(), index)].into(),
        clearance_radius_mm: 1.0,
        ..LowerOptions::default()
    };
    let lowered = lower(&[wound, flat], machine, &setup, &options, clearance).unwrap();
    lowered
        .items
        .into_iter()
        .filter_map(|item| match item {
            LoweredItem::Reposition(reposition) => Some(reposition),
            _ => None,
        })
        .last()
        .expect("a reposition into the indexed operation")
}

/// After a cut winds a continuous rotary many turns, the reposition into an
/// indexed operation turns to the nearest angle that gives the index, not
/// back through every turn.
#[test]
fn an_index_after_many_turns_takes_the_nearest_equivalent_angle() {
    let machine = profiles::named("xyzac-table-table").unwrap();
    let turned = index_after_winding(&machine, None, TURNS, 30.0);
    let first = turned.expanded.first().unwrap().from[C];
    let last = turned.expanded.last().unwrap().to[C];
    assert!((first - f64::from(TURNS * 360)).abs() < 1.0, "{first}");
    assert!((last - first).abs() <= 180.0 + EPS, "C{first} to C{last}");
    assert!((last.rem_euclid(360.0) - 30.0).abs() < EPS, "{last}");
    assert!(turned.expanded.len() < 100, "{}", turned.expanded.len());
}

#[test]
fn an_index_at_the_winding_limit_uses_the_nearest_legal_turn() {
    let mut record = profiles::named("xyzac-table-table")
        .unwrap()
        .machine()
        .clone();
    let c = record.rotaries.iter_mut().find(|r| r.name == "C").unwrap();
    c.winding_limit_deg = Some(720.);
    let machine = MachineModel::from_machine(&record).unwrap();
    let turned = index_after_winding(&machine, None, 2, 30.);
    let first = turned.expanded.first().unwrap().from[C];
    let last = turned.expanded.last().unwrap().to[C];
    // From C720, C750 would exceed travel. C390 is the closest legal
    // equivalent of the requested C30 and avoids an extra revolution.
    assert!((first - 720.).abs() < EPS, "{first}");
    assert!((last - 390.).abs() < EPS, "{last}");
}

/// A ball of stock below the origin, for a point tool. Counts the per-step
/// sweeps and clears a turn about a line when the tool stays outside the
/// ball's enclosing cylinder about it.
#[derive(Default)]
struct Ball {
    sweeps: std::sync::atomic::AtomicUsize,
    turns: std::sync::atomic::AtomicUsize,
    /// The bits of the travel the last turn was asked with.
    travel: std::sync::atomic::AtomicU64,
}

const BALL: f64 = 5.0;
const BALL_AT: Point3 = Point3::new(0.0, 0.0, -20.0);

impl PoseClearance for Ball {
    fn pose_margin(&self, tip: Point3, _: Unit3) -> f64 {
        tip.distance(BALL_AT) - BALL
    }

    fn path_clear(&self, poses: &[(Point3, Unit3)], bounds: &[f64]) -> Result<(), usize> {
        self.sweeps
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        for (i, (pair, bound)) in poses.windows(2).zip(bounds).enumerate() {
            if pair[0].0.distance(BALL_AT) - bound <= BALL {
                return Err(i);
            }
        }
        Ok(())
    }

    fn rotation_is_clear(
        &self,
        center: Point3,
        direction: Unit3,
        tip: Point3,
        _: Unit3,
        travel: f64,
    ) -> bool {
        self.turns
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.travel
            .store(travel.to_bits(), std::sync::atomic::Ordering::Relaxed);
        let off = |point: Point3| {
            let v = point - center;
            (v - direction.get() * v.dot(direction.get())).length()
        };
        off(tip) - travel >= off(BALL_AT) + BALL
    }
}

/// An index turn of 160 degrees is cleared with one certificate above the
/// stock instead of one sweep per 2.5 degree step. The certificate is asked
/// for the gap between each step's chord and its arc, not for the step's
/// whole travel.
#[test]
fn an_index_turn_is_cleared_once_above_the_stock() {
    let machine = profiles::named("xyzac-table-table").unwrap();
    let ball = Ball::default();
    let turned = index_after_winding(&machine, Some(&ball), 1, 200.0);
    let first = turned.expanded.first().unwrap().from[C];
    let last = turned.expanded.last().unwrap().to[C];
    assert!((first - 360.0).abs() < 1.0, "{first}");
    assert!((last - 200.0).abs() < EPS, "{last}");
    assert!(turned.expanded.len() > 60, "{}", turned.expanded.len());
    let sweeps = ball.sweeps.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(ball.turns.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert!(sweeps < 20, "{sweeps} sweeps");
    let travel = f64::from_bits(ball.travel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(travel > 0.0 && travel < 0.1, "{travel} mm");
}

/// After many turns a rotary's angle is good to a few ulps of thousands of
/// degrees, and a reposition can come out with a leg that moves nothing
/// but those. It is dropped, not timed: the bearing block's flat finishes
/// after 73 turns of rotary finishing were refused for a move with no
/// duration (#261).
#[test]
fn an_index_after_many_turns_has_no_leg_that_takes_no_time() {
    let machine = profiles::named("xyzac-table-table").unwrap();
    for turns in [5, 10, 15, 20] {
        for c in [0.0, 30.0, 90.0, 135.0, 200.0, 270.0] {
            let turned = index_after_winding(&machine, None, turns, c);
            for motion in &turned.expanded {
                assert!(
                    motion.start_s + motion.duration_s > motion.start_s,
                    "{turns} turns to C{c}: {:?} to {:?}",
                    motion.from,
                    motion.to
                );
            }
        }
    }
}

/// Half a turn either way is as far, so the index keeps its given angle:
/// C180 after one turn from C0 is C180, not C540 or C-180.
#[test]
fn an_index_half_a_turn_away_keeps_its_given_angle() {
    let machine = profiles::named("xyzac-table-table").unwrap();
    let turned = index_after_winding(&machine, None, 1, 180.0);
    let first = turned.expanded.first().unwrap().from[C];
    let last = turned.expanded.last().unwrap().to[C];
    assert!((first - 360.0).abs() < 1.0, "{first}");
    assert!((last - 180.0).abs() < EPS, "C{first} to C{last}");
}
