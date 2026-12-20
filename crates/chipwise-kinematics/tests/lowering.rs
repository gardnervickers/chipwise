use std::{
    cell::RefCell,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

use chipwise_geom::{
    Curve3, Point3, Unit3, Vec3,
    tolerance::{ToleranceStage, ToleranceUse},
};
use chipwise_kinematics::{
    Joints, Kinematics, LowerControl, LowerOptions, LowerStage, LoweredItem, LoweringError,
    PoseClearance, Setup, TcpMotion, TcpMove, lower, lower_with_control, profiles,
};
use chipwise_toolpath::{
    Clearance, CycleKind, Feed, HoleCycle, HoleTarget, InterpRule, Move, MoveKind, MoveTag, OpId,
    Pose, PoseSample, RepositionReason, Span, ToolId, Toolpath,
};

const FIVE_AXIS: [&str; 3] = ["xyzac-table-table", "xyzbc-head-table", "xyzbc-head-head"];
const FEED: Feed = Feed::PerMinute(600.0);
const POSITION_EPS: f64 = 1e-6;

fn path(spans: Vec<Span>) -> Toolpath {
    Toolpath {
        op: OpId("acceptance".into()),
        tool: ToolId("ball".into()),
        spans,
        tolerance: ToleranceUse::default(),
    }
}

fn simultaneous(samples: Vec<PoseSample>) -> Span {
    Span::Simultaneous {
        samples,
        rule: InterpRule::TipLinearAxisSlerp,
    }
}

fn cut(tip: Point3, axis: Unit3) -> PoseSample {
    PoseSample {
        tip,
        axis,
        kind: MoveKind::Cut,
        feed: FEED,
        contact: None,
        tag: MoveTag::default(),
    }
}

fn ac_joints(tip: Point3, a: f64, c: f64) -> Joints {
    [tip.x, tip.y, tip.z, a, 0.0, c]
}

fn ac_axis(machine: &dyn Kinematics, a: f64, c: f64) -> Unit3 {
    Unit3::new(machine.forward(ac_joints(Point3::ZERO, a, c)).axis.into()).unwrap()
}

fn tip([x, y, z, ..]: Joints) -> Point3 {
    Point3::new(x, y, z)
}

fn motion(items: &[LoweredItem]) -> impl Iterator<Item = &TcpMove> {
    items.iter().filter_map(|item| match item {
        LoweredItem::Move(move_) => Some(move_),
        _ => None,
    })
}

fn precession(machine: &dyn Kinematics, degrees: u32) -> Toolpath {
    let samples = (0..=degrees / 5)
        .map(|index| {
            cut(
                Point3::new(f64::from(index) / 5.0, 0.0, 0.0),
                ac_axis(machine, 20.0, f64::from(index * 5)),
            )
        })
        .collect();
    path(vec![simultaneous(samples)])
}

#[test]
fn continuous_winding_and_single_limited_rewind_preserve_the_cut() {
    for name in ["xyzac-table-table", "xyzac-tight"] {
        let machine = profiles::named(name).unwrap();
        let setup = Setup {
            start_joints: Some(ac_joints(Point3::ZERO, 20.0, 0.0)),
            ..Setup::default()
        };
        let kinematics = machine.kinematics(&setup).unwrap();
        let path = precession(kinematics.as_ref(), 405);
        let Span::Simultaneous { samples, .. } = &path.spans[0] else {
            unreachable!();
        };
        let options = LowerOptions {
            allow_rewind: true,
            axis_lever: 5.0,
            ..LowerOptions::default()
        };
        let lowered = lower(
            std::slice::from_ref(&path),
            &machine,
            &setup,
            &options,
            None,
        )
        .unwrap();
        let cuts: Vec<_> = motion(&lowered.items).collect();
        assert!(cuts.iter().all(|move_| {
            move_.semantic == MoveKind::Cut
                && move_.from[3].signum() == move_.to[3].signum()
                && (move_.from[3].abs() - 20.0).abs() < 0.1
                && (move_.to[3].abs() - 20.0).abs() < 0.1
                && (move_.to[5] - move_.from[5]).abs() < 10.0
        }));
        assert!(tip(cuts.last().unwrap().to).distance(samples.last().unwrap().tip) < POSITION_EPS);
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
        if name == "xyzac-table-table" {
            assert!(rewinds.is_empty());
            assert!((cuts.last().unwrap().to[5] - 405.0).abs() < 1e-8);
            continue;
        }

        assert_eq!(rewinds.len(), 1);
        let expanded = &rewinds[0].expanded;
        assert!(expanded.len() >= 3);
        assert!(expanded.iter().all(|move_| move_.flags.rewind));
        assert_eq!(expanded[0].semantic, MoveKind::Retract);
        assert!(tip(expanded[0].from).distance(tip(expanded.last().unwrap().to)) < POSITION_EPS);
        assert!(expanded.iter().any(|move_| {
            tip(move_.from).distance(tip(move_.to)) < POSITION_EPS
                && (move_.from[5] - move_.to[5]).abs() > 179.0
        }));
        for move_ in lowered.moves() {
            for angles in [move_.from, move_.to] {
                assert!(angles[3].abs() <= 30.0 + 1e-8);
                assert!(angles[5].abs() <= 200.0 + 1e-8);
            }
        }
        let disallowed = LowerOptions {
            rewind_by_op: [(path.op.0.clone(), false)].into(),
            ..options
        };
        let error = lower(&[path], &machine, &setup, &disallowed, None).unwrap_err();
        assert_winding_failure(error);
    }
}

#[test]
fn selects_an_entire_feasible_winding_before_emitting_moves() {
    let machine = profiles::named("xyzac-tight").unwrap();
    let setup = Setup::default();
    let kinematics = machine.kinematics(&setup).unwrap();
    // The solution nearest zero eventually runs out of C travel. The other
    // inverse branch can make the full sweep with no mid-cut transition.
    let path = precession(kinematics.as_ref(), 350);
    let options = LowerOptions {
        allow_rewind: false,
        axis_lever: 5.0,
        ..LowerOptions::default()
    };
    let lowered = lower(&[path], &machine, &setup, &options, None).unwrap();
    assert!(
        lowered
            .items
            .iter()
            .all(|item| matches!(item, LoweredItem::Move(_)))
    );
    let moves: Vec<_> = lowered.moves().collect();
    assert!(moves.iter().all(|move_| move_.to[3] < 0.0));
    assert!((moves.last().unwrap().to[5] - moves[0].from[5] - 350.0).abs() < 1e-8);
}

#[test]
fn sampled_pole_holds_azimuth_or_reports_the_conflicting_sample() {
    let machine = profiles::named("xyzac-table-table").unwrap();
    let setup = Setup {
        start_joints: Some(ac_joints(Point3::ZERO, 3.0, 20.0)),
        ..Setup::default()
    };
    let kinematics = machine.kinematics(&setup).unwrap();
    let options = LowerOptions {
        axis_lever: 20.0,
        ..LowerOptions::default()
    };
    let make_pass = |angles: &[(f64, f64)]| {
        path(vec![simultaneous(
            angles
                .iter()
                .enumerate()
                .map(|(i, &(a, c))| {
                    cut(
                        Point3::new(i as f64, 0.0, 0.0),
                        ac_axis(kinematics.as_ref(), a, c),
                    )
                })
                .collect(),
        )])
    };
    let pass = make_pass(&[
        (3.0, 20.0),
        (0.5, 20.0),
        (0.0, 20.0),
        (-0.5, 20.0),
        (-3.0, 20.0),
    ]);
    let lowered = lower(&[pass], &machine, &setup, &options, None).unwrap();
    let moves: Vec<_> = motion(&lowered.items).collect();
    assert!(moves.iter().any(|move_| move_.flags.singular_hold));
    assert!(
        moves.iter().all(|move_| {
            (move_.from[5] - 20.0).abs() < 1e-7 && (move_.to[5] - 20.0).abs() < 1e-7
        })
    );
    assert!(moves.last().unwrap().to[3] < 0.0);

    let blocked = make_pass(&[(3.0, 20.0), (0.5, 110.0)]);
    let LoweringError::Singular { at, .. } =
        lower(&[blocked], &machine, &setup, &options, None).unwrap_err()
    else {
        panic!("an incompatible hold must report a singular sample");
    };
    assert_eq!(at.span, 0);
    assert_eq!(at.index, 1);
    assert_location(at.tip, Point3::X);
}

fn cone_direction(tilt_deg: f64, azimuth: f64) -> Unit3 {
    let (sin_tilt, cos_tilt) = tilt_deg.to_radians().sin_cos();
    let (sin_azimuth, cos_azimuth) = azimuth.sin_cos();
    Unit3::new(Vec3::new(
        cos_azimuth * sin_tilt,
        sin_azimuth * sin_tilt,
        cos_tilt,
    ))
    .unwrap()
}

#[test]
fn unprojected_axis_reports_the_arriving_sample() {
    let machine = profiles::named("xyzac-tight").unwrap();
    let tip = Point3::new(1.0, -2.0, 3.0);
    let input = path(vec![simultaneous(vec![
        cut(Point3::ZERO, cone_direction(25.0, 0.3)),
        cut(tip, cone_direction(31.0, 0.4)),
    ])]);
    let error = lower(
        &[input],
        &machine,
        &Setup::default(),
        &LowerOptions::default(),
        None,
    )
    .unwrap_err();
    let LoweringError::UnreachableOrientation { at } = error else {
        panic!("unprojected orientation received the wrong error: {error:?}");
    };
    assert_eq!((at.op, at.span, at.index), (0, 0, 1));
    assert_location(at.tip, tip);
}

fn slerp(a: Unit3, b: Unit3, fraction: f64) -> Unit3 {
    let angle = a.angle_to(&b);
    if angle <= 1e-12 {
        return a;
    }
    Unit3::new(a.get() * ((1.0 - fraction) * angle).sin() + b.get() * (fraction * angle).sin())
        .unwrap()
}

#[test]
fn dense_tool_axis_and_tip_resampling_respects_the_budget_on_every_family() {
    let options = LowerOptions {
        axis_lever: 12.0,
        ..LowerOptions::default()
    };
    let mut random = seed(845_861);
    for name in FIVE_AXIS.into_iter().chain(["xyzac-tight"]) {
        let machine = profiles::named(name).unwrap();
        let tight = name == "xyzac-tight";
        let mut subdivided = false;
        for _ in 0..4 {
            let setup = random_mounting(&mut random);
            let kinematics = machine.kinematics(&setup).unwrap();
            for _ in 0..8 {
                let tilt = |r| {
                    if tight {
                        8.0 + 17.0 * r
                    } else {
                        70.0 + 10.0 * r
                    }
                };
                let axis0 = mounted_axis(
                    &setup,
                    cone_direction(tilt(random()), 0.5 * (random() - 0.5)),
                );
                let axis1 = mounted_axis(
                    &setup,
                    cone_direction(tilt(random()), 1.9 + 0.5 * (random() - 0.5)),
                );
                assert!(tight || axis0.angle_to(&axis1).to_degrees() > 60.0);
                let samples = [
                    cut(Point3::new(-4.0, 2.5, 10.0), axis0),
                    cut(Point3::new(7.0, -1.5, 8.0), axis1),
                ];
                let input = path(vec![simultaneous(samples.to_vec())]);
                let lowered = lower(&[input], &machine, &setup, &options, None)
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
                subdivided |= lowered.moves().any(|mv| mv.flags.subdivided);
                assert_dense_chord(&lowered, kinematics.as_ref(), &samples, &options);
            }
        }
        assert!(subdivided, "{name} never subdivided a two-rotary move");
    }
}

#[test]
fn nonsampled_pole_crossings_and_near_misses_obey_the_hold() {
    let options = LowerOptions {
        axis_lever: 20.0,
        ..LowerOptions::default()
    };
    let mut random = seed(1_732_565);
    for name in FIVE_AXIS {
        let machine = profiles::named(name).unwrap();
        let setup = random_mounting(&mut random);
        let kinematics = machine.kinematics(&setup).unwrap();
        let pole = mounted_axis(&setup, Unit3::Z);
        let start = Point3::new(1.0, -4.0, 12.0);
        let end = Point3::new(11.0, 2.0, 9.0);
        let meridian = |tilt| mounted_axis(&setup, cone_direction(tilt, 0.39));
        let samples = [cut(start, meridian(3.0)), cut(end, meridian(-7.0))];
        assert!(
            samples
                .iter()
                .all(|sample| sample.axis.angle_to(&pole) > options.pole_cone_rad)
        );
        assert!(slerp(samples[0].axis, samples[1].axis, 0.3).angle_to(&pole) < 1e-12);
        let input = path(vec![simultaneous(samples.to_vec())]);
        let lowered = lower(&[input], &machine, &setup, &options, None)
            .unwrap_or_else(|error| panic!("{name}: exact pole crossing failed: {error}"));
        assert!(lowered.moves().any(|mv| mv.flags.singular_hold));
        assert_dense_chord(&lowered, kinematics.as_ref(), &samples, &options);

        let near_axis = |x: f64| {
            mounted_axis(
                &setup,
                Unit3::new(Vec3::new(
                    x.to_radians().tan(),
                    0.4_f64.to_radians().tan(),
                    1.0,
                ))
                .unwrap(),
            )
        };
        let samples = [cut(start, near_axis(3.0)), cut(end, near_axis(-7.0))];
        assert!(
            samples
                .iter()
                .all(|sample| sample.axis.angle_to(&pole) > options.pole_cone_rad)
        );
        let near = slerp(samples[0].axis, samples[1].axis, 0.3).angle_to(&pole);
        assert!((0.3_f64.to_radians()..options.pole_cone_rad).contains(&near));
        let input = path(vec![simultaneous(samples.to_vec())]);
        match lower(&[input], &machine, &setup, &options, None) {
            Ok(lowered) => {
                assert!(lowered.moves().any(|mv| mv.flags.singular_hold));
                assert_dense_chord(&lowered, kinematics.as_ref(), &samples, &options);
            }
            Err(LoweringError::Singular { at }) => {
                assert_eq!((at.op, at.span, at.index), (0, 0, 1));
                let travel = end - start;
                let fraction = (at.tip - start).dot(travel) / travel.length_squared();
                assert!((0.0..1.0).contains(&fraction));
                assert_location(at.tip, start.lerp(end, fraction));
                let bad_axis = slerp(samples[0].axis, samples[1].axis, fraction);
                assert!(bad_axis.angle_to(&pole) <= options.pole_cone_rad + 1e-10);
                assert!(
                    machine
                        .inverse(
                            &setup,
                            chipwise_kinematics::Pose {
                                tip: at.tip.to_array(),
                                axis: bad_axis.get().to_array()
                            },
                            [0.0; 6],
                            0.0
                        )
                        .is_ok()
                );
            }
            Err(error) => panic!("{name}: unexpected near-pole result: {error}"),
        }
    }
}

fn assert_dense_chord(
    lowered: &chipwise_kinematics::Lowered,
    kinematics: &dyn Kinematics,
    samples: &[PoseSample; 2],
    options: &LowerOptions,
) {
    let [start, end] = samples;
    let chord = end.tip - start.tip;
    let budget = options.tolerance.share(ToleranceStage::Orientation);
    let mut measured_rad: f64 = 0.0;
    let mut previous = start.tip;
    assert!(
        lowered
            .items
            .iter()
            .all(|item| matches!(item, LoweredItem::Move(_)))
    );
    for move_ in lowered.moves() {
        assert_eq!((move_.source.span, move_.source.index), (0, 1));
        assert_eq!(move_.feed, FEED);
        assert_location(tip(move_.from), previous);
        previous = tip(move_.to);
        for step in 0..=225 {
            let fraction = f64::from(step) / 225.0;
            let state = std::array::from_fn(|idx| {
                move_.from[idx] + fraction * (move_.to[idx] - move_.from[idx])
            });
            let part = tip(state);
            let carried = kinematics.joints_for_tip(part.into(), state, 0.0);
            let actual = kinematics.forward(carried);
            let t = (part - start.tip).dot(chord) / chord.length_squared();
            assert_location(part, start.tip.lerp(end.tip, t));
            assert_location(Point3::from(actual.tip), part);
            let actual_axis = Unit3::new(actual.axis.into()).unwrap();
            let intended_axis = slerp(start.axis, end.axis, t);
            measured_rad = measured_rad.max(intended_axis.angle_to(&actual_axis));
        }
    }
    assert_location(previous, end.tip);
    assert!(
        measured_rad * options.axis_lever <= budget + 1e-10,
        "{measured_rad}"
    );
    assert!(measured_rad <= lowered.max_orientation_deviation_rad + 1e-9);
    assert!(lowered.max_orientation_deviation_mm <= budget + 1e-10);
}

fn random_mounting(random: &mut impl FnMut() -> f64) -> Setup {
    let axis = Vec3::new(0.25 + random(), random() - 0.5, random() - 0.5)
        .normalize()
        .to_array();
    let angle = 0.2 + random() * 2.8;
    let [x, y, z] = [Vec3::X, Vec3::Y, Vec3::Z]
        .map(|basis| chipwise_kinematics::rotate(basis.to_array(), axis, angle));
    let [tx, ty, tz] = std::array::from_fn(|_| 60.0 * (random() - 0.5));
    Setup {
        work_from_part: [
            x[0], y[0], z[0], tx, x[1], y[1], z[1], ty, x[2], y[2], z[2], tz, 0.0, 0.0, 0.0, 1.0,
        ],
        ..Setup::default()
    }
}

fn mounted_axis(setup: &Setup, work_axis: Unit3) -> Unit3 {
    let m = setup.work_from_part;
    let axis = work_axis.get();
    Unit3::new(Vec3::new(
        axis.dot(Vec3::new(m[0], m[4], m[8])),
        axis.dot(Vec3::new(m[1], m[5], m[9])),
        axis.dot(Vec3::new(m[2], m[6], m[10])),
    ))
    .unwrap()
}

fn seed(mut state: u64) -> impl FnMut() -> f64 {
    move || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 11) as f64 / ((1_u64 << 53) as f64)
    }
}

#[test]
fn tip_feed_is_unchanged_when_rotary_rates_lengthen_a_move() {
    let machine = profiles::named("xyzac-tight").unwrap();
    let setup = Setup::default();
    let kinematics = machine.kinematics(&setup).unwrap();
    let samples = vec![
        cut(Point3::ZERO, ac_axis(kinematics.as_ref(), 20.0, 10.0)),
        cut(
            Point3::new(0.01, 0.0, 0.0),
            ac_axis(kinematics.as_ref(), 22.0, 60.0),
        ),
    ];
    let lowered = lower(
        &[path(vec![simultaneous(samples)])],
        &machine,
        &setup,
        &LowerOptions {
            axis_lever: 5.0,
            ..LowerOptions::default()
        },
        None,
    )
    .unwrap();
    let mut total = 0.0;
    let mut limited = false;
    for move_ in lowered.moves() {
        assert_eq!(move_.feed, FEED);
        assert!(move_.duration_s > 0.0);
        for joint in kinematics
            .joints()
            .iter()
            .filter(|joint| joint.name.is_rotary())
        {
            let Some(rate) = joint.max_velocity else {
                continue;
            };
            let i = joint.name.index();
            let min_duration = (move_.to[i] - move_.from[i]).abs() / rate;
            assert!(move_.duration_s + 1e-12 >= min_duration);
        }
        limited |= move_.flags.rate_limited;
        total += move_.achievable_duration_s();
    }
    assert!(limited);
    assert!(total > 0.01 / 10.0);
    assert!((lowered.total_time_s - total).abs() < 1e-12);
}

#[test]
fn tcp_carriage_rate_caps_a_rapid_with_a_stationary_programmed_tip() {
    let machine = profiles::named("xyza-table").unwrap();
    let setup = Setup {
        work_offset: Some([0.0; 3]),
        gauge_lengths: [("ball".into(), 40.0)].into(),
        ..Setup::default()
    };
    let point = Point3::new(0.0, 300.0, 10.0);
    let input = path(vec![Span::Reposition {
        from: Pose {
            tip: point,
            axis: Unit3::Z,
        },
        to: Pose {
            tip: point,
            axis: Unit3::Y,
        },
        via: Clearance::Plane {
            point: Point3::ZERO,
            normal: Unit3::new(Vec3::Y + Vec3::Z).unwrap(),
        },
        reason: RepositionReason::OrientationChange,
    }]);
    let lowered = lower(&[input], &machine, &setup, &LowerOptions::default(), None).unwrap();
    let spin = lowered
        .moves()
        .find(|move_| (move_.from[3] - move_.to[3]).abs() > 1.0)
        .unwrap();
    assert_eq!(tip(spin.from), point);
    assert_eq!(tip(spin.to), point);
    assert!(matches!(spin.motion, TcpMotion::Rapid));
    assert_eq!(spin.feed, Feed::Rapid);
    let kinematics = machine.kinematics(&setup).unwrap();
    let from = kinematics.joints_for_tip(point.into(), spin.from, 40.0);
    let to = kinematics.joints_for_tip(point.into(), spin.to, 40.0);
    let cartesian_bound = (to[1] - from[1]).abs().max((to[2] - from[2]).abs()) / 300.0;
    assert!(cartesian_bound > (spin.to[3] - spin.from[3]).abs() / 100.0);
    assert!(spin.duration_s >= cartesian_bound - 1e-12);
}

#[test]
fn checks_linear_travel_only_with_work_offset_and_gauge() {
    let machine = profiles::named("xyz").unwrap();
    let mut setup = Setup {
        work_offset: Some([0.0; 3]),
        ..Setup::default()
    };
    let end = Point3::new(1e5, 0.0, 0.0);
    let path = constant_axis(Unit3::Z, Curve3::line(Point3::ZERO, end).unwrap());
    let options = LowerOptions::default();
    let unchecked = lower(
        std::slice::from_ref(&path),
        &machine,
        &setup,
        &options,
        None,
    )
    .unwrap();
    assert!(!unchecked.findings.is_empty());
    setup.gauge_lengths.insert(path.tool.0.clone(), 100.0);
    let LoweringError::TravelExceeded { at, .. } =
        lower(&[path], &machine, &setup, &options, None).unwrap_err()
    else {
        panic!("a destination outside linear joint travel must be reported");
    };
    assert_eq!(at.span, 0);
    assert_eq!(at.index, 0);
    assert_location(at.tip, end);
}

#[test]
fn linear_travel_detects_an_interior_arc_excursion_with_valid_endpoints() {
    let machine = profiles::named("xyz").unwrap();
    let setup = Setup {
        work_offset: Some([10.0, 0.0, 0.0]),
        gauge_lengths: [("ball".into(), 34.0)].into(),
        ..Setup::default()
    };
    let center = Point3::new(475.0, 10.0, 0.0);
    let arc = Curve3::arc_from_center(
        center - 20.0 * Vec3::Y,
        center + 20.0 * Vec3::Y,
        center,
        Unit3::Z,
        0.0,
    )
    .unwrap();
    // Carriage X is 485 mm at both endpoints and 505 mm at the midpoint.
    let error = lower(
        &[constant_axis(Unit3::Z, arc)],
        &machine,
        &setup,
        &LowerOptions::default(),
        None,
    )
    .unwrap_err();
    let LoweringError::TravelExceeded { at, .. } = error else {
        panic!("the arc interior exceeds travel: {error:?}");
    };
    assert_eq!((at.op, at.span, at.index), (0, 0, 0));
}

#[test]
fn machine_travel_restores_the_tool_length_above_the_programmed_tip() {
    let machine = profiles::named("xyz").unwrap();
    let start = Point3::new(0.0, 0.0, 480.0);
    let line = Curve3::line(start, start + Vec3::X).unwrap();
    let input = constant_axis(Unit3::Z, line);
    let mut setup = Setup {
        work_offset: Some([0.0, 0.0, 10.0]),
        gauge_lengths: [("ball".into(), 5.0)].into(),
        ..Setup::default()
    };
    let options = LowerOptions::default();
    let lowered = lower(
        std::slice::from_ref(&input),
        &machine,
        &setup,
        &options,
        None,
    )
    .unwrap();
    assert_eq!(tip(lowered.moves().next().unwrap().from), start);
    setup.gauge_lengths.insert("ball".into(), 20.0);
    let error = lower(&[input], &machine, &setup, &options, None).unwrap_err();
    let LoweringError::TravelExceeded {
        at,
        joint,
        position,
    } = error
    else {
        panic!("the longer tool moves the gauge point outside carriage travel: {error:?}");
    };
    assert_eq!(joint, "z");
    assert_eq!(position, 510.0);
    assert_location(at.tip, start);
}

fn constant_axis(axis: Unit3, curve: Curve3) -> Toolpath {
    path(vec![Span::ConstantAxis {
        axis,
        moves: vec![Move {
            curve,
            kind: MoveKind::Cut,
            feed: FEED,
            tag: MoveTag::default(),
        }],
    }])
}

#[test]
fn mounted_plane_controls_arc_and_helix_retention() {
    let setup = Setup {
        work_from_part: [
            0.8, 0., 0.6, 7., 0., 1., 0., -3., -0.6, 0., 0.8, 4., 0., 0., 0., 1.,
        ],
        ..Setup::default()
    };
    let options = LowerOptions::default();
    let center = Point3::new(3., 2., 1.);
    for (machine, axis, retain) in [
        ("xyz", mounted_axis(&setup, Unit3::Z), true),
        ("xyzbc-head-head", Unit3::Z, false),
    ] {
        let model = profiles::named(machine).unwrap().without_bodies();
        let (u, v) = axis.any_orthonormal_pair();
        let start = center + 5. * u.get();
        let end = center + 5. * v.get();
        for curve in [
            Curve3::arc_from_center(start, end, center, axis, 1e-9).unwrap(),
            Curve3::helix(start, end + 3. * axis.get(), center, axis, 2, 1e-9).unwrap(),
        ] {
            let lowered = lower(
                &[constant_axis(axis, curve)],
                &model,
                &setup,
                &options,
                None,
            )
            .unwrap();
            let moves: Vec<_> = motion(&lowered.items).collect();
            assert!(tip(moves[0].from).distance(start) < POSITION_EPS);
            assert!(tip(moves.last().unwrap().to).distance(curve.end()) < POSITION_EPS);
            if retain {
                assert_eq!(moves.len(), 1);
                let TcpMotion::Arc {
                    center: actual,
                    normal,
                    sweep,
                } = moves[0].motion
                else {
                    panic!("mounted principal plane was lost");
                };
                assert_eq!(actual, center.to_array());
                assert_eq!(normal, axis.get().to_array());
                assert_eq!(sweep, curve.sweep().unwrap());
            } else {
                assert!(moves.len() > 1);
                assert!(moves.iter().all(|m| matches!(m.motion, TcpMotion::Linear)));
                assert!(
                    lowered.max_tessellation_deviation_mm
                        <= options.tolerance.share(ToleranceStage::Tessellation)
                );
            }
        }
    }
}

#[test]
fn indexed_table_retains_arcs_and_helices_only_in_supported_planes() {
    let mount = Setup {
        work_from_part: [
            0.8, 0., 0.6, 7., 0., 1., 0., -3., -0.6, 0., 0.8, 4., 0., 0., 0., 1.,
        ],
        ..Setup::default()
    };
    for (name, setup, a, oblique, retain) in [
        ("xyza-table", Setup::default(), 30.0_f64, false, true),
        ("xyza-table", mount, -52.0, false, true),
        ("xyza-table", Setup::default(), 30.0, true, false),
        ("xyza-table-tcp", Setup::default(), 30.0, false, true),
        ("xyzac-table-table", Setup::default(), 30.0, false, false),
    ] {
        let machine = profiles::named(name).unwrap().without_bodies();
        // Pull back the carriage XY basis independently, through the inverse
        // index and then the inverse mounting. The bore follows carriage Z.
        let (sin, cos) = a.to_radians().sin_cos();
        let work_z = Unit3::new(Vec3::new(0., sin, cos)).unwrap();
        let axis = mounted_axis(&setup, work_z);
        let u = mounted_axis(&setup, Unit3::X).get();
        let v = axis.get().cross(u);
        let normal = if oblique {
            Unit3::new(axis.get() + 0.2 * u).unwrap()
        } else {
            axis
        };
        let u = v.cross(normal.get());
        let center = Point3::new(23.0, -17.0, 8.0);
        let start = center + 5.0 * u;
        let end = center + 5.0 * v;
        let options = LowerOptions {
            indexed_rotaries: [("acceptance".into(), ac_joints(Point3::ZERO, a, 0.0))].into(),
            ..LowerOptions::default()
        };
        for curve in [
            Curve3::arc_from_center(start, end, center, normal, 1e-9).unwrap(),
            Curve3::helix(start, end + 3.0 * normal.get(), center, normal, 2, 1e-9).unwrap(),
        ] {
            let lowered = lower(
                &[constant_axis(axis, curve)],
                &machine,
                &setup,
                &options,
                None,
            )
            .unwrap();
            let moves: Vec<_> = lowered.moves().collect();
            assert!(
                moves
                    .iter()
                    .all(|m| { (m.from[3] - a).abs() < 1e-8 && m.from[3..] == m.to[3..] })
            );
            assert_eq!(tip(moves[0].from), curve.start());
            assert_eq!(tip(moves.last().unwrap().to), curve.end());
            if retain {
                assert_eq!(
                    moves.len(),
                    1,
                    "index {a} should retain the carriage XY curve"
                );
                assert_eq!(
                    moves[0].motion,
                    TcpMotion::Arc {
                        center: center.to_array(),
                        normal: normal.get().to_array(),
                        sweep: curve.sweep().unwrap(),
                    }
                );
                let nominal = curve.length() / 10.0;
                assert!((moves[0].duration_s - nominal).abs() < 1e-12);
                assert!(moves[0].achievable_duration_s() >= nominal);
                assert_eq!(lowered.max_tessellation_deviation_mm, 0.0);
            } else {
                assert!(moves.len() > 1);
                assert!(moves.iter().all(|m| matches!(m.motion, TcpMotion::Linear)));
                assert!(
                    lowered.max_tessellation_deviation_mm
                        <= options.tolerance.share(ToleranceStage::Tessellation)
                );
            }
        }
    }
}

#[test]
fn indexed_table_arc_checks_carriage_travel_between_valid_endpoints() {
    let machine = profiles::named("xyza-table").unwrap().without_bodies();
    let setup = Setup {
        work_offset: Some([10.0, 0.0, 0.0]),
        gauge_lengths: [("ball".into(), 34.0)].into(),
        ..Setup::default()
    };
    let axis = Unit3::new(Vec3::new(0.0, 0.5, 0.75_f64.sqrt())).unwrap();
    let y = axis.get().cross(Vec3::X);
    let center = Point3::new(475.0, 10.0, 0.0);
    let arc =
        Curve3::arc_from_center(center - 20.0 * y, center + 20.0 * y, center, axis, 1e-9).unwrap();
    // A rotation about X leaves X unchanged. The carriage X is 485 mm
    // at both ends and reaches 505 mm at the middle, above its 500 mm limit.
    let error = lower(
        &[constant_axis(axis, arc)],
        &machine,
        &setup,
        &LowerOptions::default(),
        None,
    )
    .unwrap_err();
    let LoweringError::TravelExceeded {
        at,
        joint,
        position,
    } = error
    else {
        panic!("expected interior carriage excursion: {error:?}");
    };
    assert_eq!(joint, "x");
    assert!(position > 500.0);
    assert!(at.tip.x > 490.0);
    assert_eq!((at.op, at.span, at.index), (0, 0, 0));
}

#[test]
fn principal_arcs_keep_exact_geometry_and_the_three_axis_timing() {
    for (name, axis, end_direction, a) in [
        ("xyz", Unit3::Z, Vec3::Y, 0.0),
        ("xyza-table", Unit3::Y, Vec3::NEG_Z, 90.0),
    ] {
        let machine = profiles::named(name).unwrap();
        let center = Point3::new(3.125, -4.25, 1.5);
        let from = center + Vec3::X * 2.0;
        let to = center + end_direction * 2.0;
        let curve = Curve3::arc_from_center(from, to, center, axis, 0.0).unwrap();
        let lowered = lower(
            &[constant_axis(axis, curve)],
            &machine,
            &Setup::default(),
            &LowerOptions::default(),
            None,
        )
        .unwrap();
        let moves: Vec<_> = motion(&lowered.items).collect();
        assert_eq!(moves.len(), 1);
        let move_ = moves[0];
        let TcpMotion::Arc {
            center: actual_center,
            normal,
            sweep,
        } = move_.motion
        else {
            panic!("{name}: principal-plane arc was not retained");
        };
        assert_eq!(
            actual_center.map(f64::to_bits),
            center.to_array().map(f64::to_bits)
        );
        assert_eq!(normal, axis.get().to_array());
        assert_eq!(sweep.to_bits(), curve.sweep().unwrap().to_bits());
        assert_eq!(tip(move_.from), from);
        assert_eq!(tip(move_.to), to);
        assert!((move_.from[3] - a).abs() < 1e-8);
        assert_eq!(&move_.from[3..], &move_.to[3..]);
        assert_eq!(move_.feed, FEED);
        let nominal = curve.length() / 10.0;
        assert!((move_.duration_s - nominal).abs() < 1e-12);
        let achievable = move_.achievable_duration_s();
        assert!(achievable > nominal && achievable < nominal + 0.05);

        let helix_end = to + axis.get() * 3.0;
        let helix = Curve3::helix(from, helix_end, center, axis, 0, 1e-9).unwrap();
        let lowered = lower(
            &[constant_axis(axis, helix)],
            &machine,
            &Setup::default(),
            &LowerOptions::default(),
            None,
        )
        .unwrap();
        let moves: Vec<_> = lowered.moves().collect();
        assert_eq!(moves.len(), 1);
        assert_eq!(moves[0].motion, move_.motion);
        assert_eq!(tip(moves[0].to), helix_end);
        let nominal = helix.length() / 10.0;
        assert!((moves[0].duration_s - nominal).abs() < 1e-12);
        let achievable = moves[0].achievable_duration_s();
        assert!(achievable > nominal && achievable < nominal + 0.05);
    }
}

#[test]
fn oblique_arcs_and_helices_stay_inside_the_tessellation_share() {
    let machine = profiles::named("xyzbc-head-head").unwrap();
    let options = LowerOptions::default();
    let axis = Unit3::new(Vec3::new(0.2, 0.3, 1.0)).unwrap();
    let (x, y) = axis.any_orthonormal_pair();
    let center = Point3::new(3.0, -2.0, 4.0);
    let start = center + x.get() * 10.0;
    let end = center + y.get() * 10.0;
    let arc = Curve3::arc_from_center(start, end, center, axis, 1e-9).unwrap();
    let helix = Curve3::helix(start, end + axis.get() * 6.0, center, axis, 0, 1e-9).unwrap();
    let tolerance = options.tolerance.share(ToleranceStage::Tessellation);
    for curve in [arc, helix] {
        let lowered = lower(
            &[constant_axis(axis, curve)],
            &machine,
            &Setup::default(),
            &options,
            None,
        )
        .unwrap();
        let param = |point: Point3| {
            let offset = point - center;
            offset.dot(y.get()).atan2(offset.dot(x.get())) / curve.sweep().unwrap()
        };
        let moves: Vec<_> = motion(&lowered.items).collect();
        assert!(moves.len() > 1);
        assert!(tip(moves[0].from).distance(curve.start()) < POSITION_EPS);
        assert!(tip(moves.last().unwrap().to).distance(curve.end()) < POSITION_EPS);
        for move_ in moves {
            assert!(matches!(move_.motion, TcpMotion::Linear));
            let a = tip(move_.from);
            let b = tip(move_.to);
            let midpoint = curve.point_at(curve.length() * param(a).midpoint(param(b)));
            assert!(a.midpoint(b).distance(midpoint) <= tolerance + 1e-9);
        }
    }
}

#[test]
fn tilted_cycle_keeps_rotaries_stationary_and_traverses_above_both_holes() {
    let machine = profiles::named("xyzbc-head-table").unwrap();
    let axis = cone_direction(25.0, 0.6);
    let holes = vec![
        HoleTarget {
            top: Point3::new(-5.0, 0.0, 0.0),
            depth: 8.0,
            retract: 2.0,
        },
        HoleTarget {
            top: Point3::new(14.0, 1.0, 8.0),
            depth: 4.0,
            retract: 3.0,
        },
    ];
    let cycle = HoleCycle {
        kind: CycleKind::Drill,
        feed: FEED,
        dwell_s: None,
        peck: None,
        reentry: None,
        lift: None,
        shift: None,
        shift_angle: None,
        pitch: None,
    };
    let input = path(vec![Span::Cycle {
        axis,
        cycle,
        holes: holes.clone(),
    }]);
    let lowered = lower(
        &[input],
        &machine,
        &Setup::default(),
        &LowerOptions::default(),
        None,
    )
    .unwrap();
    let [LoweredItem::Cycle(result)] = lowered.items.as_slice() else {
        panic!("canned cycle intent was discarded");
    };
    let return_tip = |hole: HoleTarget| hole.top + axis.get() * hole.retract;
    let min_level = return_tip(holes[0])
        .dot(axis.get())
        .max(return_tip(holes[1]).dot(axis.get()));
    let rotations = &result.expanded[0].from[3..];
    let mut traverses = 0;
    let mut bottoms = Vec::new();
    for move_ in &result.expanded {
        assert_eq!(&move_.from[3..], rotations);
        assert_eq!(&move_.to[3..], rotations);
        let a = tip(move_.from);
        let b = tip(move_.to);
        if (b - a).cross(axis.get()).length() > POSITION_EPS {
            traverses += 1;
            assert!(a.dot(axis.get()) >= min_level - POSITION_EPS);
            assert!(b.dot(axis.get()) >= min_level - POSITION_EPS);
        }
        if move_.semantic == MoveKind::Plunge {
            bottoms.push(b);
            assert_eq!(move_.feed, FEED);
        }
    }
    assert_eq!(traverses, 1);
    assert_eq!(bottoms.len(), holes.len());
    for (bottom, hole) in bottoms.into_iter().zip(&holes) {
        assert!(bottom.distance(hole.top - axis.get() * hole.depth) < POSITION_EPS);
    }
    assert!(tip(result.expanded.last().unwrap().to).distance(return_tip(holes[1])) < POSITION_EPS);
}

struct TallBox {
    impossible: bool,
}

const CHECKED_RADIUS: f64 = 30.0;

impl PoseClearance for TallBox {
    fn pose_margin(&self, tip: Point3, _: Unit3) -> f64 {
        if self.impossible {
            -1.0
        } else {
            (tip.x.abs() - 1.0).max(tip.z - 9.0)
        }
    }

    fn path_clear(&self, poses: &[(Point3, Unit3)], bounds: &[f64]) -> Result<(), usize> {
        assert_eq!(poses.len(), bounds.len() + 1);
        for (i, (p, bound)) in poses.windows(2).zip(bounds).enumerate() {
            let a = p[0].0;
            let b = p[1].0;
            let angle = p[0].1.angle_to(&p[1].1);
            let travel = a.distance(b) + CHECKED_RADIUS * angle;
            assert!(bound.is_finite() && *bound >= travel - 1e-9);
            if self.impossible || segment_hits_box(a, b) {
                return Err(i);
            }
        }
        Ok(())
    }
}

fn segment_hits_box(a: Point3, b: Point3) -> bool {
    let dx = b.x - a.x;
    if dx.abs() <= 1e-12 {
        return a.x.abs() < 1.0 && a.z.min(b.z) < 9.0;
    }
    let edge0 = (-1.0 - a.x) / dx;
    let edge1 = (1.0 - a.x) / dx;
    let start = edge0.min(edge1).max(0.0);
    let end = edge0.max(edge1).min(1.0);
    start <= end && a.lerp(b, start).z.min(a.lerp(b, end).z) < 9.0
}

#[test]
fn reposition_raises_the_sweep_and_parks_the_tip_during_the_turn() {
    let machine = profiles::named("xyzac-table-table").unwrap();
    let setup = Setup::default();
    let kinematics = machine.kinematics(&setup).unwrap();
    let from = Pose {
        tip: Point3::new(-10.0, 0.0, 0.0),
        axis: ac_axis(kinematics.as_ref(), 15.0, 0.0),
    };
    let to = Pose {
        tip: Point3::new(10.0, 0.0, 0.0),
        axis: ac_axis(kinematics.as_ref(), 22.0, 0.0),
    };
    let input = path(vec![Span::Reposition {
        from,
        to,
        via: Clearance::Plane {
            point: Point3::new(0.0, 0.0, 3.0),
            normal: Unit3::Z,
        },
        reason: RepositionReason::OrientationChange,
    }]);
    let options = LowerOptions {
        clearance_radius_mm: CHECKED_RADIUS,
        ..LowerOptions::default()
    };
    let obstacle = TallBox { impossible: false };
    for checker in [None, Some(&obstacle as &dyn PoseClearance)] {
        let lowered = lower(
            std::slice::from_ref(&input),
            &machine,
            &setup,
            &options,
            checker,
        )
        .unwrap();
        let [LoweredItem::Reposition(reposition)] = lowered.items.as_slice() else {
            panic!("reposition intent was discarded");
        };
        assert_eq!(reposition.reason, RepositionReason::OrientationChange);
        let moves = &reposition.expanded;
        let blocks: Vec<_> = moves
            .iter()
            .map(|move_| (tip(move_.from), tip(move_.to)))
            .collect();
        assert!(blocks.first().unwrap().0.distance(from.tip) < POSITION_EPS);
        assert!(blocks.last().unwrap().1.distance(to.tip) < POSITION_EPS);
        assert!(
            blocks
                .windows(2)
                .all(|pair| pair[0].1.distance(pair[1].0) < POSITION_EPS)
        );
        let turn = moves
            .iter()
            .find(|move_| move_.from[3..] != move_.to[3..])
            .unwrap();
        assert_eq!(tip(turn.from), tip(turn.to));
        if checker.is_some() {
            assert!(blocks.iter().all(|&(a, b)| !segment_hits_box(a, b)));
            assert!(tip(turn.from).z >= 9.0 - POSITION_EPS);
        } else {
            assert!((tip(turn.from).z - 3.0).abs() < POSITION_EPS);
            assert!(blocks.iter().any(|&(a, b)| segment_hits_box(a, b)));
        }
    }

    let impossible = TallBox { impossible: true };
    let LoweringError::RepositionBlocked { at, .. } =
        lower(&[input], &machine, &setup, &options, Some(&impossible)).unwrap_err()
    else {
        panic!("an impassable obstacle must block the reposition");
    };
    assert_eq!(at.span, 0);
    assert_eq!(at.index, 0);
    assert_location(at.tip, from.tip);
}

#[test]
fn radial_reposition_intersects_the_clearance_with_each_tool_ray() {
    let machine = profiles::named("xyza-table").unwrap();
    let setup = Setup::default();
    let from = Pose {
        tip: Point3::new(-2.0, 0.0, 0.0),
        axis: Unit3::Z,
    };
    let to = Pose {
        tip: Point3::new(2.0, 0.0, 0.0),
        axis: Unit3::Y,
    };
    for via in [
        Clearance::Cylinder {
            point: Point3::ZERO,
            axis: Unit3::X,
            radius: 5.0,
        },
        Clearance::Sphere {
            center: Point3::ZERO,
            radius: 5.0,
        },
    ] {
        let input = path(vec![Span::Reposition {
            from,
            to,
            via,
            reason: RepositionReason::OrientationChange,
        }]);
        let lowered = lower(&[input], &machine, &setup, &LowerOptions::default(), None).unwrap();
        let [LoweredItem::Reposition(reposition)] = lowered.items.as_slice() else {
            panic!("radial reposition intent was discarded");
        };
        let moves = &reposition.expanded;
        let lift = if matches!(via, Clearance::Cylinder { .. }) {
            5.0
        } else {
            (25.0_f64 - 4.0).sqrt()
        };
        assert_location(tip(moves[0].to), from.tip + lift * from.axis.get());
        assert_location(
            tip(moves.last().unwrap().from),
            to.tip + lift * to.axis.get(),
        );
        // Between retract and approach, a straight chord across the radial
        // surface would cut through the requested clearance envelope.
        for move_ in &moves[1..moves.len() - 1] {
            for step in 0..=32 {
                let p = tip(move_.from).lerp(tip(move_.to), f64::from(step) / 32.0);
                let radius = match via {
                    Clearance::Cylinder { .. } => p.y.hypot(p.z),
                    Clearance::Sphere { .. } => p.length(),
                    Clearance::Plane { .. } => unreachable!(),
                };
                assert!(radius >= 5.0 - 1e-9, "{via:?}: {p:?}");
            }
        }
    }
}

#[test]
fn repeated_lowering_is_byte_identical() {
    let machine = profiles::named("xyzac-tight").unwrap();
    let setup = Setup {
        start_joints: Some(ac_joints(Point3::ZERO, 20.0, 0.0)),
        ..Setup::default()
    };
    let kinematics = machine.kinematics(&setup).unwrap();
    let input = precession(kinematics.as_ref(), 405);
    let options = LowerOptions {
        allow_rewind: true,
        axis_lever: 5.0,
        ..LowerOptions::default()
    };
    let bytes = || {
        let lowered = lower(
            std::slice::from_ref(&input),
            &machine,
            &setup,
            &options,
            None,
        )
        .unwrap();
        serde_json::to_vec(&lowered).unwrap()
    };
    assert_eq!(bytes(), bytes());
}

/// Operation lowerings by the operation's path and the state it is
/// entered with: the setup-wide inputs are the same throughout a test.
#[derive(Default)]
struct OperationTable {
    entries: std::sync::Mutex<
        std::collections::HashMap<
            Vec<u8>,
            std::sync::Arc<chipwise_kinematics::lower::OperationLowering>,
        >,
    >,
    hits: std::sync::atomic::AtomicUsize,
    misses: std::sync::atomic::AtomicUsize,
}

struct Keyed<'a>(&'a OperationTable, &'a [Toolpath]);

impl Keyed<'_> {
    fn key(&self, op: usize, carried: &chipwise_kinematics::lower::Carried) -> Vec<u8> {
        serde_json::to_vec(&(&self.1[op], carried)).unwrap()
    }
}

impl chipwise_kinematics::lower::OperationStore for Keyed<'_> {
    fn load(
        &self,
        op: usize,
        carried: &chipwise_kinematics::lower::Carried,
    ) -> Option<std::sync::Arc<chipwise_kinematics::lower::OperationLowering>> {
        let known = self
            .0
            .entries
            .lock()
            .unwrap()
            .get(&self.key(op, carried))
            .cloned();
        let counter = if known.is_some() {
            &self.0.hits
        } else {
            &self.0.misses
        };
        counter.fetch_add(1, Ordering::Relaxed);
        known
    }

    fn save(
        &self,
        op: usize,
        carried: &chipwise_kinematics::lower::Carried,
        lowered: &std::sync::Arc<chipwise_kinematics::lower::OperationLowering>,
    ) {
        let key = self.key(op, carried);
        self.0.entries.lock().unwrap().insert(key, lowered.clone());
    }
}

impl OperationTable {
    /// Lower with the table, check the bytes against a lowering without
    /// it, and count the operations taken from it and lowered.
    fn lower(
        &self,
        paths: &[Toolpath],
        machine: &chipwise_kinematics::MachineModel,
        setup: &Setup,
    ) -> ([usize; 2], chipwise_kinematics::Lowered) {
        use chipwise_kinematics::lower::lower_reusing;
        let options = LowerOptions::default();
        let before = [&self.hits, &self.misses].map(|n| n.load(Ordering::Relaxed));
        let reused = lower_reusing(
            paths,
            machine,
            setup,
            &options,
            None,
            &LowerControl::default(),
            Some(&Keyed(self, paths)),
        )
        .unwrap();
        let fresh = lower(paths, machine, setup, &options, None).unwrap();
        assert_eq!(
            serde_json::to_vec(&reused).unwrap(),
            serde_json::to_vec(&fresh).unwrap(),
            "a reused lowering differs from a fresh one"
        );
        let after = [&self.hits, &self.misses].map(|n| n.load(Ordering::Relaxed));
        ([after[0] - before[0], after[1] - before[1]], reused)
    }
}

/// Three operations on a table-table machine: a precession that winds C
/// past a turn with the spindle on, a short continuation, and one more.
fn winding_operations(kin: &dyn Kinematics) -> Vec<Toolpath> {
    use chipwise_toolpath::{MachineEvent, SpindleDirection};
    let mut first = precession(kin, 365);
    first.op = OpId("first".into());
    first.spans.insert(
        0,
        Span::Event(MachineEvent::Spindle {
            rpm: 4_000.,
            direction: SpindleDirection::Cw,
        }),
    );
    let last = match &first.spans[1] {
        Span::Simultaneous { samples, .. } => samples.last().unwrap().clone(),
        _ => unreachable!(),
    };
    let mut end = last.clone();
    end.tip += Point3::X;
    let mut further = end.clone();
    further.tip += Point3::Y;
    let mut second = path(vec![simultaneous(vec![last, end.clone()])]);
    second.op = OpId("second".into());
    let mut third = path(vec![simultaneous(vec![end, further])]);
    third.op = OpId("third".into());
    vec![first, second, third]
}

#[test]
fn joining_operation_clocks_preserves_continuous_runs_and_real_dwells() {
    use chipwise_kinematics::jerk_time::move_times;
    use chipwise_toolpath::MachineEvent;

    let machine = profiles::named("xyz").unwrap();
    let setup = Setup::default();
    let table = OperationTable::default();
    let dwell = |seconds| Span::Event(MachineEvent::Dwell { seconds });
    let point = |i: usize| Point3::new(1. + 0.13 * i as f64, 0.008 * (i % 2) as f64, 0.);
    let stroke = |range: std::ops::Range<usize>| Span::ConstantAxis {
        axis: Unit3::Z,
        moves: range
            .map(|i| Move {
                curve: Curve3::line(point(i), point(i + 1)).unwrap(),
                kind: MoveKind::Cut,
                feed: FEED,
                tag: MoveTag::default(),
            })
            .collect(),
    };
    let mut first = constant_axis(Unit3::Z, Curve3::line(Point3::ZERO, point(0)).unwrap());
    first.op = OpId("prefix".into());
    let mut paths = vec![
        first,
        path(vec![
            stroke(0..180),
            dwell(0.125),
            stroke(180..360),
            dwell(0.25),
        ]),
    ];
    let inspect = |joined: &chipwise_kinematics::Lowered| {
        let times = move_times(joined, &machine, |_| f64::INFINITY, |_| false)
            .unwrap()
            .unwrap();
        let mut end = 0.;
        let mut durations = Vec::new();
        for (m, seconds) in joined.moves().zip(times.moves) {
            if m.op == 1 {
                if !durations.is_empty() {
                    let pause = if durations.len() == 180 { 0.125 } else { 0. };
                    assert_eq!(
                        m.start_s,
                        end + pause,
                        "unexpected break at {}",
                        durations.len()
                    );
                }
                durations.push(seconds);
            }
            end = m.start_s + m.achievable_duration_s();
        }
        assert_eq!(durations.len(), 360);
        assert_eq!(joined.total_time_s, end + 0.25);
        durations
    };
    let (_, a) = table.lower(&paths, &machine, &setup);
    paths[0].spans.push(dwell(137.625));
    let (counts, b) = table.lower(&paths, &machine, &setup);
    assert_eq!(counts, [1, 1]);
    assert_eq!(inspect(&a), inspect(&b));
}

#[test]
fn operations_after_an_edit_that_ends_in_the_same_state_are_reused() {
    let machine = profiles::named("xyzac-table-table").unwrap();
    let setup = Setup {
        start_joints: Some(ac_joints(Point3::ZERO, 20.0, 0.0)),
        ..Setup::default()
    };
    let kin = machine.kinematics(&setup).unwrap();
    let table = OperationTable::default();
    let mut paths = winding_operations(kin.as_ref());
    assert_eq!(table.lower(&paths, &machine, &setup).0, [0, 3]);
    assert_eq!(table.lower(&paths, &machine, &setup).0, [3, 0]);

    // A slower first operation ends where it did, with the same spindle
    // and tool: the operations after it are joined on its later clock.
    let Span::Simultaneous { samples, .. } = &mut paths[0].spans[1] else {
        unreachable!();
    };
    samples
        .iter_mut()
        .for_each(|sample| sample.feed = Feed::PerMinute(300.0));
    let (counts, slower) = table.lower(&paths, &machine, &setup);
    assert_eq!(counts, [2, 1]);
    let last = slower.moves().last().unwrap();
    assert!(last.from[5] > 360.);
    assert_eq!(last.spindle_rpm, Some(4_000.));
    assert_eq!(last.op, 2);

    // A dwell in the middle operation changes only that one.
    paths[1].spans.insert(
        0,
        Span::Event(chipwise_toolpath::MachineEvent::Dwell { seconds: 1.125 }),
    );
    assert_eq!(table.lower(&paths, &machine, &setup).0, [2, 1]);

    // A different tool for the first operation changes what the second is
    // entered with. The third is entered as before and is reused.
    paths[0].tool = ToolId("flat".into());
    let (counts, retooled) = table.lower(&paths, &machine, &setup);
    assert_eq!(counts, [1, 2]);
    assert_eq!(retooled.tools.len(), 2);
    assert!(
        retooled
            .moves()
            .all(|motion| motion.tool == usize::from(motion.op > 0))
    );
}

#[test]
fn a_failure_in_a_later_operation_names_its_place_in_the_program() {
    let machine = profiles::named("xyzac-table-table").unwrap();
    let setup = Setup {
        start_joints: Some(ac_joints(Point3::ZERO, 20.0, 0.0)),
        ..Setup::default()
    };
    let kin = machine.kinematics(&setup).unwrap();
    let mut paths = winding_operations(kin.as_ref());
    paths[2] = path(vec![simultaneous(vec![])]);
    let error = lower(&paths, &machine, &setup, &LowerOptions::default(), None).unwrap_err();
    assert_eq!(error.operation(), Some(2), "{error}");
}

#[test]
fn progress_callback_can_cancel_before_emitting_the_plan() {
    let machine = profiles::named("xyz").unwrap();
    let input = constant_axis(Unit3::Z, Curve3::line(Point3::ZERO, Point3::X).unwrap());
    let cancel = AtomicBool::new(false);
    let reports = RefCell::new(Vec::new());
    let progress = |op, stage, fraction| {
        reports.borrow_mut().push((op, stage, fraction));
        if stage == LowerStage::Select && fraction == 1.0 {
            cancel.store(true, Ordering::Relaxed);
        }
    };
    let control = LowerControl {
        cancel: Some(&cancel),
        progress: Some(&progress),
    };
    let result = lower_with_control(
        &[input],
        &machine,
        &Setup::default(),
        &LowerOptions::default(),
        None,
        &control,
    );
    assert!(matches!(result, Err(LoweringError::Canceled)));
    let reports = reports.borrow();
    assert_eq!(reports.first(), Some(&(0, LowerStage::Validate, 0.0)));
    assert_eq!(reports.last(), Some(&(0, LowerStage::Select, 1.0)));
    assert!(reports.iter().all(|&(op, stage, fraction)| {
        op == 0 && stage != LowerStage::Emit && (0.0..=1.0).contains(&fraction)
    }));
}

#[test]
#[ignore = "50,000-point throughput measurement, not a correctness gate"]
fn throughput_fifty_thousand_samples() {
    let count = 50_000;
    let samples = (0..count)
        .map(|i| {
            let phase = i as f64 / 1000.0;
            cut(
                Point3::new(i as f64 / 2000.0, 0.0, 0.0),
                cone_direction(17.0 + 4.0 * phase.cos(), 0.7 * phase.sin()),
            )
        })
        .collect();
    let input = path(vec![simultaneous(samples)]);
    let options = LowerOptions {
        axis_lever: 10.0,
        ..LowerOptions::default()
    };
    for name in FIVE_AXIS.into_iter().chain(["xyzac-tight"]) {
        let machine = profiles::named(name).unwrap();
        let start = Instant::now();
        let lowered = lower(
            std::slice::from_ref(&input),
            &machine,
            &Setup::default(),
            &options,
            None,
        )
        .unwrap();
        let elapsed = start.elapsed();
        let moves = lowered.moves().count();
        assert!(moves >= count - 1);
        println!(
            "{name}: {:.0} samples/s ({:.3} s, {moves} moves)",
            count as f64 / elapsed.as_secs_f64(),
            elapsed.as_secs_f64()
        );
    }
}

fn assert_location(actual: Point3, expected: Point3) {
    assert!(
        actual.distance(expected) < POSITION_EPS,
        "{actual:?} != {expected:?}"
    );
}

fn assert_winding_failure(error: LoweringError) {
    let LoweringError::WindingExhausted { at } = error else {
        panic!("an exhausted winding must be reported when rewinds are disabled: {error:?}");
    };
    assert_eq!(at.op, 0);
    assert_eq!(at.op_id, OpId("acceptance".into()));
    assert_eq!(at.span, 0);
    assert!(at.index > 0);
    assert_location(at.tip, Point3::new(f64::from(at.index) / 5.0, 0.0, 0.0));
}

#[test]
fn spline_lowering_retains_controls_and_checks_fallback_travel() {
    let setup = Setup {
        work_offset: Some([0.0; 3]),
        gauge_lengths: [("ball".into(), 10.0)].into(),
        ..Setup::default()
    };
    let machine = profiles::named("xyz").unwrap();
    let options = LowerOptions::default();
    for (handle_y, native_travel_checked) in [(4.0, true), (600.0, false)] {
        use chipwise_toolpath::CubicSpline;

        let curve = CubicSpline::new([
            Vec3::ZERO,
            Vec3::new(3.0, handle_y, 0.0),
            Vec3::new(7.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
        ])
        .unwrap();
        let tag = MoveTag {
            pass: Some(21),
            ..MoveTag::default()
        };
        let path = path(vec![Span::Spline {
            axis: Unit3::Z,
            curve,
            kind: MoveKind::Cut,
            feed: FEED,
            tag: tag.clone(),
        }]);
        let lowered = lower(&[path], &machine, &setup, &options, None).unwrap();
        let [spline] = lowered.splines.as_slice() else {
            panic!("missing spline intent")
        };
        assert_eq!(spline.curve, curve);
        assert_eq!(spline.source.index, 0);
        assert_eq!(spline.native_travel_checked, native_travel_checked);
        assert!(
            lowered.max_tessellation_deviation_mm
                <= options.tolerance.share(ToleranceStage::Tessellation)
        );
        let moves = lowered.moves().collect::<Vec<_>>();
        assert_eq!(tip(moves.first().unwrap().from), curve.start());
        assert_eq!(tip(moves.last().unwrap().to), curve.end());
        assert!(moves.iter().all(|movement| {
            movement.motion == TcpMotion::Linear
                && movement.source == spline.source
                && movement.tag.as_ref() == Some(&tag)
                && movement.from[3..] == movement.to[3..]
        }));
        assert!(moves.windows(2).all(|pair| pair[0].to == pair[1].from));
    }
}

/// Chords share the tessellation stage with whatever made the path: a path
/// that used half the share is chorded to the other half, and one that used
/// all of it cannot be chorded at all.
#[test]
fn spline_chords_use_only_the_tessellation_share_the_path_left() {
    use chipwise_toolpath::CubicSpline;

    let setup = Setup {
        work_offset: Some([0.0; 3]),
        gauge_lengths: [("ball".into(), 10.0)].into(),
        ..Setup::default()
    };
    let machine = profiles::named("xyz").unwrap();
    let options = LowerOptions::default();
    let share = options.tolerance.share(ToleranceStage::Tessellation);
    let curve = CubicSpline::new([
        Vec3::ZERO,
        Vec3::new(3.0, 4.0, 0.0),
        Vec3::new(7.0, 0.0, 0.0),
        Vec3::new(10.0, 0.0, 0.0),
    ])
    .unwrap();
    let spline = |used: f64| {
        let mut path = path(vec![Span::Spline {
            axis: Unit3::Z,
            curve,
            kind: MoveKind::Cut,
            feed: FEED,
            tag: MoveTag::default(),
        }]);
        path.tolerance
            .record(ToleranceStage::Tessellation, used)
            .unwrap();
        lower(&[path], &machine, &setup, &options, None)
    };
    let half = spline(share / 2.0).unwrap();
    assert!(half.max_tessellation_deviation_mm <= share / 2.0);
    assert!(matches!(
        spline(share),
        Err(LoweringError::Tessellation { .. })
    ));
}

#[test]
fn rotary_branch_anticipates_carriage_travel_late_in_the_pass() {
    use chipwise_contact::ClearanceScene;
    use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
    use chipwise_kinematics::MachinePoseClearance;

    // The seeded inverse prefers (-30,180), but (+30,0) costs less
    // rotary time. Both reach the first half. Only one finishes the cut.
    let machine = profiles::named("xyzac-table-table")
        .unwrap()
        .without_bodies();
    let start = ac_joints(Point3::ZERO, 30., 110.);
    let setup = Setup {
        start_joints: Some(start),
        work_offset: Some([490.0, 0.0, 0.0]),
        gauge_lengths: [("ball".into(), 50.0)].into(),
        ..Default::default()
    };
    let kin = machine.kinematics(&setup).unwrap();
    let samples: Vec<_> = [0., 5., 10., 15., 20.]
        .into_iter()
        .map(|x| {
            cut(
                Point3::new(x, 0., 0.),
                ac_axis(kin.as_ref(), 30. + x / 2., 0.),
            )
        })
        .collect();
    let job = path(vec![simultaneous(samples.clone())]);
    let tool = Assembly::new(
        Cutter::new(CutterShape::Ball { diameter: 6.0 }, 12.).unwrap(),
        AssemblyGeometry {
            stickout: 30.,
            shank_diameter: 6.,
            neck: None,
            gauge_length: Some(50.),
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let scene = ClearanceScene::new();
    let oracle = MachinePoseClearance::new(&machine, &setup, "ball", &tool, &scene, None, start)
        .unwrap()
        .unwrap();
    let poses = samples.iter().map(|sample| (sample.tip, sample.axis));
    assert!(
        oracle
            .path_hit_from(poses.clone().next().unwrap(), poses)
            .is_none()
    );
    let opts = LowerOptions {
        allow_rewind: false,
        ..Default::default()
    };
    let result = lower(std::slice::from_ref(&job), &machine, &setup, &opts, None).unwrap();
    let cuts = motion(&result.items).collect::<Vec<_>>();
    assert_eq!(cuts.len(), samples.len() - 1);
    for (movement, pair) in cuts.iter().zip(samples.windows(2)) {
        for (joints, sample) in [(movement.from, &pair[0]), (movement.to, &pair[1])] {
            assert_location(tip(joints), sample.tip);
            assert!(ac_axis(kin.as_ref(), joints[3], joints[5]).angle_to(&sample.axis) < 1e-9);
            assert!((joints[3] + 30. + sample.tip.x / 2.).abs() < 1e-6);
            assert!((joints[5] - 180.).abs() < 1e-6);
            let x = kin.joints_for_tip(sample.tip.to_array(), joints, 50.)[0] + 490.;
            assert!((x - (490. - sample.tip.x)).abs() < 1e-6);
        }
    }
    // A start already at the first cutting pose locks the physical
    // branch. Never teleport to the other solution to escape travel.
    let locked = Setup {
        start_joints: Some(ac_joints(Point3::ZERO, 30., 0.)),
        ..setup
    };
    let error = lower(&[job], &machine, &locked, &opts, None).unwrap_err();
    assert!(
        matches!(error,LoweringError::TravelExceeded {joint:"x",at,position} if at.index==3 && position>500.)
    );
}

/// A work-frame tool axis from a two-rotary machine's tilt joint and C.
fn tilted(kin: &dyn Kinematics, tilt: usize, degrees: f64, c: f64) -> Unit3 {
    let mut joints = [0.0; 6];
    joints[tilt] = degrees;
    joints[5] = c;
    Unit3::new(kin.forward(joints).axis.into()).unwrap()
}

/// Cuts at a fixed tilt whose axis turns `sweep` degrees about C, from a
/// quarter turn of C behind `start`. The inverse branches (tilt, C) and
/// (-tilt, C + 180) are equally far from zero tilt and C `start`, and then
/// turn C alike, so whole paths on either cost exactly the same.
fn mirrored(kin: &dyn Kinematics, tilt: usize, degrees: f64, start: f64, sweep: f64) -> Toolpath {
    let samples = (0..=12)
        .map(|index| {
            let f = f64::from(index) / 12.0;
            cut(
                Point3::new(10.0 * f, 2.0, 5.0),
                tilted(kin, tilt, degrees, start - 90.0 + sweep * f),
            )
        })
        .collect();
    path(vec![simultaneous(samples)])
}

fn mounted_point(setup: &Setup, work: Point3) -> Point3 {
    let m = setup.work_from_part;
    let offset = work - Point3::new(m[3], m[7], m[11]);
    Point3::new(
        offset.dot(Vec3::new(m[0], m[4], m[8])),
        offset.dot(Vec3::new(m[1], m[5], m[9])),
        offset.dot(Vec3::new(m[2], m[6], m[10])),
    )
}

/// The same work twelve ways: rigidly remounted with the part poses
/// compensated, so the machine sees the same poses, or with every axis
/// moved by rounding noise far below the angular tolerance.
fn twins(setup: &Setup, work: &Toolpath) -> Vec<(Setup, Toolpath)> {
    let mut random = seed(540);
    (0..12)
        .map(|index| {
            let remount = index % 2 == 0;
            let mounted = if remount {
                Setup {
                    work_from_part: random_mounting(&mut random).work_from_part,
                    ..setup.clone()
                }
            } else {
                setup.clone()
            };
            let mut twin = work.clone();
            for span in &mut twin.spans {
                let Span::Simultaneous { samples, .. } = span else {
                    unreachable!();
                };
                for sample in samples {
                    let noise = if remount { 0.0 } else { 1e-13 };
                    let nudge = Vec3::new(random() - 0.5, random() - 0.5, random() - 0.5) * noise;
                    sample.tip = mounted_point(&mounted, sample.tip);
                    sample.axis =
                        mounted_axis(&mounted, Unit3::new(sample.axis.get() + nudge).unwrap());
                }
            }
            (mounted, twin)
        })
        .collect()
}

/// Each lowered move's kind and rotary joints, from then to. Every twin of
/// the work must lower to the same ones.
fn twin_track(
    machine: &chipwise_kinematics::MachineModel,
    setup: &Setup,
    work: &Toolpath,
    options: &LowerOptions,
) -> Vec<(MoveKind, [f64; 6])> {
    let track = |setup: &Setup, work: &Toolpath| -> Vec<(MoveKind, [f64; 6])> {
        lower(std::slice::from_ref(work), machine, setup, options, None)
            .unwrap()
            .moves()
            .map(|move_| {
                let joints = std::array::from_fn(|i| [move_.from, move_.to][i / 3][3 + i % 3]);
                (move_.semantic, joints)
            })
            .collect()
    };
    let reference = track(setup, work);
    for (index, (setup, twin)) in twins(setup, work).iter().enumerate() {
        let other = track(setup, twin);
        assert_eq!(other.len(), reference.len(), "twin {index}");
        for (step, ((kind, a), (other_kind, b))) in reference.iter().zip(&other).enumerate() {
            assert!(
                kind == other_kind && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6),
                "twin {index} move {step}: {a:?} vs {b:?}"
            );
        }
    }
    reference
}

/// The rotary joints the first cut starts from, then those the last ends at.
fn cut_ends(track: &[(MoveKind, [f64; 6])]) -> ([f64; 3], [f64; 3]) {
    let cuts: Vec<_> = track
        .iter()
        .filter(|(kind, _)| *kind == MoveKind::Cut)
        .map(|(_, joints)| joints)
        .collect();
    let (first, last) = (cuts[0], cuts[cuts.len() - 1]);
    ([first[0], first[1], first[2]], [last[3], last[4], last[5]])
}

#[test]
fn mirror_branch_ties_take_one_path_through_remounting_and_rounding() {
    let options = LowerOptions {
        allow_rewind: false,
        ..LowerOptions::default()
    };
    // Horizontal bands and steeper cones, on a table-table and a
    // head-table machine, either way round C and from several starts.
    for (name, tilt, degrees, start, sweep) in [
        ("xyzac-table-table", 3, 90.0, 0.0, 120.0),
        ("xyzac-table-table", 3, 90.0, 0.0, -200.0),
        ("xyzac-table-table", 3, 35.0, 37.0, 75.0),
        ("xyzbc-head-table", 4, 90.0, 0.0, 150.0),
        ("xyzbc-head-table", 4, 50.0, -61.0, -95.0),
    ] {
        let machine = profiles::named(name).unwrap().without_bodies();
        let setup = Setup {
            start_joints: Some([0.0, 0.0, 0.0, 0.0, 0.0, start]),
            ..Setup::default()
        };
        let kin = machine.kinematics(&Setup::default()).unwrap();
        let work = mirrored(kin.as_ref(), tilt, degrees, start, sweep);
        let track = twin_track(&machine, &setup, &work, &options);
        // Either branch: a quarter turn of C, then C turns with the sweep.
        let (first, last) = cut_ends(&track);
        assert!((first[tilt - 3].abs() - degrees).abs() < 1e-6, "{name}");
        assert!(((first[2] - start).abs() - 90.0).abs() < 1e-6, "{name}");
        assert!((last[2] - first[2] - sweep).abs() < 1e-6, "{name}");
    }
}

#[test]
fn branch_choice_follows_material_cost_and_travel_before_tie_order() {
    let options = LowerOptions {
        allow_rewind: false,
        ..LowerOptions::default()
    };
    // A hundred-thousandth of a degree of C makes one branch cheaper by
    // far more than rounding. The cheaper one wins on either side.
    for (name, tilt) in [("xyzac-table-table", 3), ("xyzbc-head-table", 4)] {
        let machine = profiles::named(name).unwrap().without_bodies();
        let kin = machine.kinematics(&Setup::default()).unwrap();
        let work = mirrored(kin.as_ref(), tilt, 90.0, 0.0, 120.0);
        for lead in [-1e-5, 1e-5] {
            let setup = Setup {
                start_joints: Some([0.0, 0.0, 0.0, 0.0, 0.0, lead]),
                ..Setup::default()
            };
            let track = twin_track(&machine, &setup, &work, &options);
            let (first, _) = cut_ends(&track);
            assert!(
                (first[2] - 90.0 * lead.signum()).abs() < 1e-6,
                "{name} {lead}: {first:?}"
            );
        }
    }
    // On a tight C only one tied branch finishes the sweep without a
    // rewind, whichever way the sweep turns.
    let machine = profiles::named("xyzac-tight").unwrap().without_bodies();
    let kin = machine.kinematics(&Setup::default()).unwrap();
    for sweep in [-150.0, 150.0] {
        let work = mirrored(kin.as_ref(), 3, 20.0, 0.0, sweep);
        let track = twin_track(&machine, &Setup::default(), &work, &options);
        let (first, last) = cut_ends(&track);
        assert!(
            (first[2] + 90.0 * f64::signum(sweep)).abs() < 1e-6,
            "{sweep}"
        );
        assert!((last[2] - first[2] - sweep).abs() < 1e-6, "{sweep}");
        assert!(
            track
                .iter()
                .all(|(_, joints)| joints.iter().all(|a| a.abs() <= 200.0))
        );
    }
}

#[test]
fn small_oblique_leads_keep_tangent_resolution_at_loose_positional_tolerance() {
    let machine = profiles::named("xyzbc-head-head").unwrap();
    let axis = Unit3::new(Vec3::new(0.3, -0.4, 1.)).unwrap();
    let (x, y) = axis.any_orthonormal_pair();
    let start = x.get() * 0.08;
    let curve = Curve3::arc_from_center(start, -start, Point3::ZERO, axis, 1e-9).unwrap();
    let mut path = constant_axis(axis, curve);
    let Span::ConstantAxis { moves, .. } = &mut path.spans[0] else {
        unreachable!()
    };
    moves[0].kind = MoveKind::Lead;
    let result = lower(
        &[path],
        &machine,
        &Setup::default(),
        &LowerOptions::default(),
        None,
    )
    .unwrap();
    let segments: Vec<_> = motion(&result.items)
        .map(|mv| {
            assert_eq!(mv.semantic, MoveKind::Lead);
            Unit3::new(tip(mv.to) - tip(mv.from)).unwrap()
        })
        .collect();
    assert!(segments.len() >= 12);
    assert!(segments[0].angle_to(&y).to_degrees() <= 7.5 + 1e-7);
    assert!(segments.last().unwrap().angle_to(&-y).to_degrees() <= 7.5 + 1e-7);
    for pair in segments.windows(2) {
        assert!(pair[0].angle_to(&pair[1]).to_degrees() <= 15. + 1e-7);
    }
    use chipwise_kinematics::lower::arc_chords;
    assert_eq!(arc_chords(MoveKind::Lead, 3., 0), 0);
    assert_eq!(arc_chords(MoveKind::Lead, 3., 100), 100);
    assert_eq!(arc_chords(MoveKind::Cut, 3., 2), 2);
}
