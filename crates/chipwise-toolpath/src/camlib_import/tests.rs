use std::f64::consts::{FRAC_PI_2, TAU};

use camlib::motion::{DrillCycle, Plane};

use super::*;
use crate::{CycleKind, ValidationCode};

const FEED: f64 = 120.0;

fn line(
    start: legacy::Vec3,
    end: legacy::Vec3,
    kind: legacy::MoveKind,
    feed: Option<f64>,
) -> Event {
    Event::Motion {
        motion: Motion {
            id: 1,
            operation: "op-3".into(),
            tool: "tool-1".into(),
            kind,
            curve: legacy::Curve::Line { start, end },
            feed_mm_min: feed,
        },
    }
}

fn rapid(start: legacy::Vec3, end: legacy::Vec3) -> Event {
    line(start, end, legacy::MoveKind::Rapid, None)
}

fn cut(start: legacy::Vec3, end: legacy::Vec3) -> Event {
    line(start, end, legacy::MoveKind::Cut, Some(FEED))
}

fn drill(start: legacy::Vec3, end: legacy::Vec3) -> Event {
    line(start, end, legacy::MoveKind::Plunge, Some(FEED))
}

fn spindle(rpm: f64) -> Event {
    Event::Spindle {
        rpm,
        direction: legacy::SpindleDirection::Cw,
    }
}

fn only_path(events: &[Event], frame: &WorkFrame) -> Toolpath {
    let mut imported = from_camlib(events, frame).unwrap();
    assert_eq!(imported.len(), 1);
    let path = imported.pop().unwrap();
    path.validate(&ValidateOptions::default()).unwrap();
    path
}

#[test]
fn work_axes_are_columns_in_the_part_frame() {
    let frame = WorkFrame {
        origin_mm: [10., 20., 30.],
        x: [1., 0., 0.],
        y: [0., 0., 1.],
        z: [0., -1., 0.],
    };
    let path = only_path(&[cut([2., 3., 4.], [3., 5., 7.])], &frame);
    let [Span::ConstantAxis { axis, moves }] = &path.spans[..] else {
        panic!("expected a single fixed-axis span");
    };
    assert_eq!(*axis, Unit3::NEG_Y);
    assert_eq!(moves[0].curve.start().to_array(), [12., 16., 33.]);
    assert_eq!(moves[0].curve.end().to_array(), [13., 13., 35.]);
}

fn circle(plane: Plane, sweep: f64, rise: f64) -> legacy::Curve {
    let [u, v, w] = plane.axes();
    let center = [0.; 3];
    let mut start = center;
    start[u] = 3.;
    let mut end = center;
    end[u] = 3. * sweep.cos();
    end[v] = 3. * sweep.sin();
    end[w] = rise;
    if rise == 0. {
        legacy::Curve::Arc {
            start,
            end,
            center,
            plane,
            sweep_rad: sweep,
        }
    } else {
        legacy::Curve::Helix {
            start,
            end,
            center,
            plane,
            sweep_rad: sweep,
        }
    }
}

fn check_circular_evaluation(
    source: legacy::Curve,
    frame: &WorkFrame,
    expected_turns: Option<u32>,
    expected_moves: usize,
) {
    let prepared = source.prepare(1e-6).unwrap();
    let path = only_path(
        &[Event::Motion {
            motion: Motion {
                id: 1,
                operation: "op-3".into(),
                tool: "tool-1".into(),
                kind: legacy::MoveKind::Lead,
                curve: source,
                feed_mm_min: Some(FEED),
            },
        }],
        frame,
    );
    let [Span::ConstantAxis { moves, .. }] = &path.spans[..] else {
        panic!("expected circular motion to stay in a fixed-axis span");
    };
    assert_eq!(moves.len(), expected_moves);
    if let Some(expected) = expected_turns {
        assert!(matches!(moves[0].curve, Curve3::Helix { turns, .. } if turns == expected));
    } else {
        assert!(
            moves
                .iter()
                .all(|motion| matches!(motion.curve, Curve3::Arc { .. }))
        );
    }
    let length = moves.iter().map(|m| m.curve.length()).sum::<f64>();
    assert!((length - prepared.length_mm()).abs() < 1e-9);
    for sample in 0..=20 {
        let fraction = f64::from(sample) / 20.;
        let expected = Point3::from_array(frame.to_design(prepared.position(fraction).unwrap()));
        let mut distance = length * fraction;
        for (index, movement) in moves.iter().enumerate() {
            if distance <= movement.curve.length() || index == moves.len() - 1 {
                let actual = movement.curve.point_at(distance);
                assert!(
                    expected.distance(actual) < 1e-9,
                    "sample {fraction}: {actual:?} != {expected:?}"
                );
                break;
            }
            distance -= movement.curve.length();
        }
    }
}

#[test]
fn circular_geometry_matches_camlib_in_every_plane_and_direction() {
    let q = std::f64::consts::FRAC_1_SQRT_2;
    let frame = WorkFrame {
        origin_mm: [2., 8., 5.],
        x: [1., 0., 0.],
        y: [0., q, q],
        z: [0., -q, q],
    };
    for plane in [Plane::Xy, Plane::Xz, Plane::Yz] {
        for sign in [1., -1.] {
            check_circular_evaluation(circle(plane, sign * FRAC_PI_2, 0.), &frame, None, 1);
            check_circular_evaluation(
                circle(plane, sign * (2. * TAU + FRAC_PI_2), 2.),
                &frame,
                Some(2),
                1,
            );
            check_circular_evaluation(circle(plane, sign * 2. * TAU, -2.), &frame, Some(1), 1);
        }
    }
    check_circular_evaluation(circle(Plane::Yz, -2. * TAU, 0.), &frame, None, 2);
    check_circular_evaluation(circle(Plane::Xz, 2. * TAU + FRAC_PI_2, 0.), &frame, None, 3);
}

#[test]
fn controls_follow_stream_order_and_modals_apply_to_moves() {
    let at = |x| [f64::from(x), 0., 0.];
    let mut next_op = cut(at(4), at(5));
    if let Event::Motion { motion } = &mut next_op {
        motion.operation = "op-4".into();
        motion.tool = "tool-2".into();
    }
    let events = [
        Event::WorkOffset { number: 1 },
        Event::ToolChange {
            tool: "tool-1".into(),
            number: 2,
            length_register: 3,
            position_after_mm: at(0),
        },
        spindle(600.),
        Event::Coolant {
            mode: legacy::Coolant::Flood,
        },
        Event::FeedPerRev { mm_rev: 0.2 },
        Event::CutterCompensation {
            side: legacy::CompensationSide::Left,
            plane: Plane::Xy,
        },
        cut(at(0), at(1)),
        line(at(1), at(2), legacy::MoveKind::Link, Some(FEED)),
        Event::CutterCompensation {
            side: legacy::CompensationSide::Off,
            plane: Plane::Xy,
        },
        Event::FeedPerRev { mm_rev: 0. },
        Event::Dwell { seconds: 0.25 },
        cut(at(2), at(3)),
        line(at(3), at(4), legacy::MoveKind::Rapid, Some(200.)),
        spindle(0.),
        Event::ToolChange {
            tool: "tool-2".into(),
            number: 4,
            length_register: 5,
            position_after_mm: at(4),
        },
        spindle(900.),
        next_op,
        cut(at(5), at(6)),
        Event::Stop { optional: true },
    ];
    let paths = from_camlib(&events, &WorkFrame::identity()).unwrap();
    assert_eq!(
        paths
            .iter()
            .map(|p| (p.op.0.as_str(), p.tool.0.as_str()))
            .collect::<Vec<_>>(),
        [("op-3", "tool-1"), ("op-4", "tool-2"), ("op-3", "tool-1")]
    );
    let [
        Span::Event(MachineEvent::ToolChange {
            number: 2,
            length_register: 3,
            ..
        }),
        Span::Event(MachineEvent::Spindle {
            rpm: 600.,
            direction: SpindleDirection::Cw,
        }),
        Span::Event(MachineEvent::Coolant(CoolantMode::Flood)),
        Span::ConstantAxis { moves: first, .. },
        Span::Event(MachineEvent::Dwell { seconds: 0.25 }),
        Span::ConstantAxis { moves: second, .. },
    ] = &paths[0].spans[..]
    else {
        panic!("unexpected modal/event ordering")
    };
    assert_eq!(first[0].feed, Feed::PerRevolution(0.2));
    assert_eq!(first[0].tag.compensation, CompensationSide::Left);
    assert_eq!(first[1].feed, Feed::PerMinute(FEED));
    assert_eq!(second[0].feed, Feed::PerMinute(FEED));
    assert_eq!(second[0].tag.compensation, CompensationSide::Off);
    assert_eq!(second[1].feed, Feed::PerMinute(200.));
    assert!(matches!(
        paths[1].spans[0],
        Span::Event(MachineEvent::SpindleStop)
    ));
    assert!(matches!(
        paths[1].spans[1],
        Span::Event(MachineEvent::ToolChange { .. })
    ));
    assert!(matches!(
        paths[2].spans[1],
        Span::Event(MachineEvent::Stop { optional: true })
    ));
}

fn cycle_marker(kind: DrillCycle, x: f64, initial: f64, covers: u32) -> Event {
    Event::Cycle {
        cycle: kind,
        center_mm: [x, 0.],
        z_mm: -1.,
        r_mm: 2.,
        initial_z_mm: initial,
        feed_mm_min: FEED,
        peck_mm: matches!(kind, DrillCycle::Peck | DrillCycle::ChipBreak).then_some(2.),
        dwell_s: matches!(kind, DrillCycle::Dwell | DrillCycle::BoreDwell).then_some(0.5),
        reentry_mm: (kind == DrillCycle::Peck).then_some(0.2),
        lift_mm: (kind == DrillCycle::ChipBreak).then_some(0.3),
        shift_mm: (kind == DrillCycle::FineBore).then_some(0.25),
        covers,
    }
}

#[test]
fn g98_cycles_keep_the_first_approach_and_merge_matching_hole_traverses() {
    let events = [
        cycle_marker(DrillCycle::Drill, 3., 5., 4),
        rapid([0., 0., 5.], [3., 0., 5.]),
        rapid([3., 0., 5.], [3., 0., 2.]),
        drill([3., 0., 2.], [3., 0., -1.]),
        rapid([3., 0., -1.], [3., 0., 5.]),
        cycle_marker(DrillCycle::Drill, 7., 5., 4),
        rapid([3., 0., 5.], [7., 0., 5.]),
        rapid([7., 0., 5.], [7., 0., 2.]),
        drill([7., 0., 2.], [7., 0., -1.]),
        rapid([7., 0., -1.], [7., 0., 5.]),
    ];
    let path = only_path(&events, &WorkFrame::identity());
    let [
        Span::ConstantAxis { moves, .. },
        Span::Cycle { cycle, holes, .. },
    ] = &path.spans[..]
    else {
        panic!("expected explicit approach and merged drill cycle");
    };
    assert_eq!(moves.len(), 1);
    assert_eq!(cycle.kind, CycleKind::Drill);
    assert_eq!(holes.len(), 2);
    assert_eq!(holes[0].top.to_array(), [3., 0., 2.]);
    assert_eq!(holes[0].depth, 3.);
    assert_eq!(holes[1].retract, 3.);
    assert_eq!(path.end_pose().unwrap().tip.to_array(), [7., 0., 5.]);
}

#[test]
fn g99_preserves_the_approach_to_r_and_requires_a_valid_covered_end() {
    let mut events = [
        cycle_marker(DrillCycle::Drill, 3., 5., 4),
        rapid([0., 0., 5.], [3., 0., 5.]),
        rapid([3., 0., 5.], [3., 0., 2.]),
        drill([3., 0., 2.], [3., 0., -1.]),
        rapid([3., 0., -1.], [3., 0., 2.]),
    ];
    let path = only_path(&events, &WorkFrame::identity());
    let [Span::ConstantAxis { moves, .. }, Span::Cycle { holes, .. }] = &path.spans[..] else {
        panic!("expected two approach moves and a drill cycle");
    };
    assert_eq!(moves.len(), 2);
    assert_eq!(holes[0].retract, 0.);
    assert_eq!(path.end_pose().unwrap().tip.to_array(), [3., 0., 2.]);
    events[4] = rapid([3., 0., -1.], [3., 0., 3.]);
    assert!(matches!(
        from_camlib(&events, &WorkFrame::identity()),
        Err(ConvertError::InvalidEvent { event_index: 0, .. })
    ));
    events[3] = drill([3., 0., 2.], [3., 0., -0.9]);
    events[4] = rapid([3., 0., -0.9], [3., 0., 2.]);
    assert!(matches!(
        from_camlib(&events, &WorkFrame::identity()),
        Err(ConvertError::InvalidEvent { event_index: 3, .. })
    ));
    events[3] = Event::SpindleOrient { edge_angle_deg: 0. };
    assert!(matches!(
        from_camlib(&events, &WorkFrame::identity()),
        Err(ConvertError::Unsupported { event_index: 3, .. })
    ));
}

#[test]
fn covered_peck_chip_break_and_bore_intents_match_explicit_legs() {
    use legacy::MoveKind::Retract;
    let at = |z| [0., 0., z];
    let cases = [
        (
            DrillCycle::Dwell,
            CycleKind::Dwell,
            vec![
                drill(at(2.), at(-1.)),
                Event::Dwell { seconds: 0.5 },
                rapid(at(-1.), at(2.)),
            ],
        ),
        (
            DrillCycle::Peck,
            CycleKind::Peck,
            vec![
                drill(at(2.), at(0.)),
                rapid(at(0.), at(2.)),
                rapid(at(2.), at(0.2)),
                drill(at(0.2), at(-1.)),
                rapid(at(-1.), at(2.)),
            ],
        ),
        (
            DrillCycle::ChipBreak,
            CycleKind::ChipBreak,
            vec![
                drill(at(2.), at(0.)),
                rapid(at(0.), at(0.3)),
                drill(at(0.3), at(-1.)),
                rapid(at(-1.), at(2.)),
            ],
        ),
        (
            DrillCycle::Bore,
            CycleKind::Bore,
            vec![
                drill(at(2.), at(-1.)),
                line(at(-1.), at(2.), Retract, Some(FEED)),
            ],
        ),
        (
            DrillCycle::BoreDwell,
            CycleKind::BoreDwell,
            vec![
                drill(at(2.), at(-1.)),
                Event::Dwell { seconds: 0.5 },
                line(at(-1.), at(2.), Retract, Some(FEED)),
            ],
        ),
        (
            DrillCycle::BoreStop,
            CycleKind::BoreStop,
            vec![
                drill(at(2.), at(-1.)),
                spindle(0.),
                rapid(at(-1.), at(2.)),
                spindle(600.),
            ],
        ),
    ];
    for (legacy_kind, kind, coverage) in cases {
        let mut events = vec![
            spindle(600.),
            cycle_marker(legacy_kind, 0., 2., coverage.len() as u32),
        ];
        events.extend(coverage);
        let path = only_path(&events, &WorkFrame::identity());
        assert!(
            matches!(path.spans[1], Span::Cycle { cycle: HoleCycle { kind: actual, .. }, .. } if actual == kind)
        );
        assert_eq!(path.spans.len(), 2);
    }
}

#[test]
fn fine_bore_carries_work_edge_direction_to_part_azimuth() {
    let frame = WorkFrame {
        origin_mm: [10., 20., 30.],
        x: [0., 0., 1.],
        y: [0., -1., 0.],
        z: [1., 0., 0.],
    };
    let shift = |x0, z0, x1, z1| line([x0, 0., z0], [x1, 0., z1], legacy::MoveKind::Shift, None);
    let events = [
        spindle(1200.),
        cycle_marker(DrillCycle::FineBore, 3., 2., 6),
        drill([3., 0., 2.], [3., 0., -1.]),
        Event::SpindleOrient { edge_angle_deg: 0. },
        shift(3., -1., 2.75, -1.),
        shift(2.75, -1., 2.75, 2.),
        shift(2.75, 2., 3., 2.),
        spindle(1200.),
    ];
    let path = only_path(&events, &frame);
    let [Span::Event(_), Span::Cycle { cycle, holes, .. }] = &path.spans[..] else {
        panic!("covered spindle and shifts must become one fine bore");
    };
    assert_eq!(cycle.kind, CycleKind::FineBore);
    assert_eq!(cycle.shift, Some(0.25));
    assert_eq!(cycle.shift_angle, Some(FRAC_PI_2));
    assert_eq!(holes[0].top.to_array(), [12., 20., 33.]);
}

#[test]
fn rigid_tap_requires_a_pair_and_derives_pitch_at_current_rpm() {
    let top = [3., 5., 2.];
    let bottom = [3., 5., -1.];
    let tapping = |start, end| line(start, end, legacy::MoveKind::Tap, Some(FEED));
    let mut events = [spindle(600.), tapping(top, bottom), tapping(bottom, top)];
    let path = only_path(&events, &WorkFrame::identity());
    let [Span::Event(_), Span::Cycle { cycle, holes, .. }] = &path.spans[..] else {
        panic!("expected rigid tapping cycle");
    };
    assert_eq!(cycle.kind, CycleKind::RigidTap);
    assert_eq!(cycle.pitch, Some(0.2));
    assert_eq!(cycle.feed, Feed::PerMinute(FEED));
    assert_eq!(holes[0].depth, 3.);
    events[2] = tapping(bottom, [4., 5., 2.]);
    assert!(matches!(
        from_camlib(&events, &WorkFrame::identity()),
        Err(ConvertError::InvalidEvent { .. })
    ));
}

#[test]
fn unsupported_events_report_the_original_index_and_gaps_fail_default_validation() {
    let start = [0., 0., 0.];
    let end = [1., 0., 0.];
    let frame = WorkFrame::identity();
    for event in [
        Event::Beam {
            power_percent: 100.,
        },
        Event::HeightControl { on: true },
        Event::SurfaceSpeed {
            m_min: 50.,
            max_rpm: 1000.,
            direction: legacy::SpindleDirection::Cw,
        },
        Event::SpindleOrient {
            edge_angle_deg: 90.,
        },
        line(start, end, legacy::MoveKind::Shift, None),
        line(start, end, legacy::MoveKind::Thread, Some(FEED)),
    ] {
        assert!(matches!(
            from_camlib(&[spindle(600.), event], &frame),
            Err(ConvertError::Unsupported { event_index: 1, .. })
        ));
    }

    let gap = [cut(start, end), cut([1.00001, 0., 0.], [2., 0., 0.])];
    assert!(matches!(
        from_camlib(&gap, &frame),
        Err(ConvertError::InvalidToolpath { errors, .. })
            if errors.len() == 1 && errors[0].code == ValidationCode::MoveDiscontinuity
    ));
}

#[test]
fn a_trailing_tool_change_requires_a_matching_operation() {
    let events = [
        cut([0.; 3], [1., 0., 0.]),
        spindle(0.),
        Event::ToolChange {
            tool: "tool-2".into(),
            number: 2,
            length_register: 2,
            position_after_mm: [1., 0., 0.],
        },
    ];
    assert!(matches!(
        from_camlib(&events, &WorkFrame::identity()),
        Err(ConvertError::InvalidEvent { event_index: 2, message })
            if message.contains("does not match")
    ));
}
