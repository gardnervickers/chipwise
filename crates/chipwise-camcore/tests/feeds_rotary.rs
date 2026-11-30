use chipwise_camcore::feeds::{
    FeedsError,
    rotary::{feed_report, feed_report_with_machine, rotary_feed_ceiling},
};
use chipwise_geom::{Curve3, Point3, Unit3};
use chipwise_kinematics::{JointName, Joints, LowerOptions, Lowered, Setup, lower, profiles};
use chipwise_toolpath::{
    Feed, InterpRule, MachineEvent, Move, MoveKind, OpId, PoseSample, Span, SpindleDirection,
    ToolId, Toolpath,
};

fn path(spans: Vec<Span>) -> Toolpath {
    Toolpath {
        op: OpId("feed-check".into()),
        tool: ToolId("mill".into()),
        spans,
        tolerance: Default::default(),
    }
}

fn sample(joints: Joints, axis: Unit3, feed: Feed) -> PoseSample {
    PoseSample {
        tip: tip(joints),
        axis,
        kind: MoveKind::Cut,
        feed,
        contact: None,
        tag: Default::default(),
    }
}

fn tip([x, y, z, ..]: Joints) -> Point3 {
    Point3::new(x, y, z)
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= expected.abs() * 1e-6,
        "actual {actual}, expected {expected}"
    );
}

#[test]
fn feeds_wrapped_tcp_caps_match_the_rotary_ceiling() {
    let radius = 10.0;
    let angle_deg = 0.1_f64;
    let (sin, cos) = angle_deg.to_radians().sin_cos();
    // With this angular sample spacing the chord approximates the wrapped
    // arc length to better than 1e-6 relative. The reported feed follows
    // the actual chords emitted by lowering.
    let cases = [
        (
            "xyza-table",
            JointName::A,
            [0.0, 0.0, 20.0 + radius, 20.0, 0.0, 0.0],
            [
                0.0,
                radius * sin,
                20.0 + radius * cos,
                20.0 + angle_deg,
                0.0,
                0.0,
            ],
        ),
        (
            "xyzac-table-table",
            JointName::C,
            [radius, 0.0, 25.0, 25.0, 0.0, 30.0],
            [
                radius * cos,
                -radius * sin,
                25.0,
                25.0,
                0.0,
                30.0 + angle_deg,
            ],
        ),
    ];
    for (name, joint, from, to) in cases {
        let machine = profiles::named(name).unwrap();
        let setup = Setup {
            start_joints: Some(from),
            ..Setup::default()
        };
        let kinematics = machine.kinematics(&setup).unwrap();
        let axis = |joints| Unit3::new(kinematics.forward(joints).axis.into()).unwrap();
        let rate = machine
            .rotaries()
            .iter()
            .find(|rotary| rotary.name == joint)
            .unwrap()
            .max_rate
            .unwrap();
        let analytic_ceiling = radius * rate.to_radians() * 60.0;
        let chord = tip(from).distance(tip(to));
        let ceiling = rotary_feed_ceiling(&machine, from, to, chord)
            .unwrap()
            .unwrap();
        assert_eq!(ceiling.joint, joint);
        close(ceiling.feed_mm_min, analytic_ceiling);

        for (factor, limited) in [(3.0, true), (0.5, false)] {
            let programmed = factor * analytic_ceiling;
            let rpm = 1000.0;
            let feed = Feed::PerRevolution(programmed / rpm);
            let path = path(vec![
                Span::Event(MachineEvent::Spindle {
                    rpm,
                    direction: SpindleDirection::Cw,
                }),
                Span::Simultaneous {
                    samples: vec![sample(from, axis(from), feed), sample(to, axis(to), feed)],
                    rule: InterpRule::TipLinearAxisSlerp,
                },
            ]);
            let lowered = lower(&[path], &machine, &setup, &LowerOptions::default(), None).unwrap();
            let report = feed_report_with_machine(&lowered, &machine, &setup, 0.8).unwrap();
            let basic = feed_report(&lowered).unwrap();
            assert_eq!(report.moves.len(), lowered.moves().count());
            assert_eq!(report.operations.len(), 1);
            assert_eq!(report.operations[0].stats, report.totals);
            assert_eq!(report.operations[0].op.0, "feed-check");
            for motion in &report.moves {
                assert_eq!(motion.source.span, 1);
                assert_eq!(motion.source.index, 1);
                assert_eq!(motion.feed, feed);
                close(motion.programmed_mm_min.unwrap(), programmed);
                close(motion.effective_mm_min, analytic_ceiling.min(programmed));
                assert_eq!(motion.rate_limited, limited);
                if limited {
                    assert_eq!(motion.limiting_joints, vec![joint]);
                    close(motion.cap_ratio.unwrap(), 1.0 / factor);
                    assert!(motion.cap_delay_s > 0.0);
                } else {
                    assert!(motion.limiting_joints.is_empty());
                    assert_eq!(motion.cap_ratio, Some(1.0));
                    assert_eq!(motion.cap_delay_s, 0.0);
                }
            }
            let caps = if limited { report.moves.len() } else { 0 };
            assert_eq!(basic.totals.unattributed_caps, caps);
            assert_eq!(report.totals.unattributed_caps, 0);
            assert_eq!(report.totals.caps_by_joint[joint.index()], caps);
            assert_eq!(report.totals.rate_limited_moves, caps);
            assert_eq!(
                report.totals.cutting_share_below_threshold(),
                Some(if limited { 1.0 } else { 0.0 })
            );
            close(
                report.totals.programmed_cutting_mm_min().unwrap(),
                programmed,
            );
            close(
                report.totals.effective_cutting_mm_min().unwrap(),
                analytic_ceiling.min(programmed),
            );
        }
    }
}

#[test]
fn feeds_xyz_reports_arc_length_and_attributes_a_straight_linear_cap() {
    let machine = profiles::named("xyz").unwrap();
    let setup = Setup::default();
    let from = Point3::new(10.0, 0.0, 0.0);
    let to = Point3::new(0.0, 10.0, 0.0);
    let arc = Curve3::arc_from_center(from, to, Point3::ZERO, Unit3::Z, 1e-9).unwrap();
    let line = Curve3::line(to, to + Point3::X * 10.0).unwrap();
    let report = |line_feed| {
        let moves = [(arc, 1000.0), (line, line_feed)]
            .into_iter()
            .map(|(curve, feed)| Move {
                curve,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(feed),
                tag: Default::default(),
            })
            .collect();
        let lowered = lower(
            &[path(vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves,
            }])],
            &machine,
            &setup,
            &LowerOptions::default(),
            None,
        )
        .unwrap();
        feed_report_with_machine(&lowered, &machine, &setup, 0.8).unwrap()
    };
    let uncapped = report(1000.0);
    assert_eq!(uncapped.totals.rate_limited_moves, 0);
    assert_eq!(uncapped.totals.cutting_cap_ratio(), Some(1.0));

    let report = report(30_000.0);
    assert_eq!(report.moves.len(), 2);
    close(report.moves[0].tip_length_mm, arc.length());
    close(report.moves[0].effective_mm_min, 1000.0);
    assert!(!report.moves[0].rate_limited);
    assert_eq!(report.moves[0].cap_ratio, Some(1.0));
    assert_eq!(report.moves[1].limiting_joints, vec![JointName::X]);
    close(report.moves[1].effective_mm_min, 18_000.0);
    assert_eq!(report.totals.rate_limited_moves, 1);
    close(
        report.totals.cap_delay_s,
        60.0 * line.length() * (1.0 / 18_000.0 - 1.0 / 30_000.0),
    );
    close(
        report.totals.cutting_share_below_threshold().unwrap(),
        report.moves[1].duration_s / report.totals.cutting_time_s,
    );
    assert!(
        rotary_feed_ceiling(&machine, [0.0; 6], [1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 1.0)
            .unwrap()
            .is_none()
    );
}

#[test]
fn feeds_rotary_ceiling_uses_both_rotaries_and_preserves_winding() {
    let machine = profiles::named("xyzac-table-table").unwrap();
    let from = [0.0; 6];
    let to = [0.0, 0.0, 0.0, 15.0, 0.0, 370.0];
    let ceiling = rotary_feed_ceiling(&machine, from, to, 80.0)
        .unwrap()
        .unwrap();
    assert_eq!(ceiling.joint, JointName::C);
    close(ceiling.feed_mm_min, 60.0 * 80.0 * 180.0 / 370.0);
    let to = [0.0, 0.0, 0.0, 30.0, 0.0, 18.0];
    let ceiling = rotary_feed_ceiling(&machine, from, to, 80.0)
        .unwrap()
        .unwrap();
    assert_eq!(ceiling.joint, JointName::A);
    close(ceiling.feed_mm_min, 60.0 * 80.0 * 100.0 / 30.0);
    for length in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
        assert!(matches!(
            rotary_feed_ceiling(&machine, from, to, length),
            Err(FeedsError::InvalidInput(_))
        ));
    }
    assert!(matches!(
        rotary_feed_ceiling(&machine, [f64::NAN; 6], to, 80.0),
        Err(FeedsError::InvalidInput(_))
    ));
    assert!(matches!(
        feed_report(&Lowered::default()),
        Err(FeedsError::InvalidInput(_))
    ));
}
