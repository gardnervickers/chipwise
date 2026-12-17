mod support;

use chipwise_cutter::CutterShape;
use chipwise_dexel::{
    stock::{PoseMove, StockShape},
    tool::Tool,
};
use chipwise_geom::{Curve3, Point3, Unit3, tolerance::ToleranceBudget};
use chipwise_sim::verdict::simulate_poses;
use chipwise_stockview::{
    AnalyticStock, CommitOptions, CylinderChart, DexelStock, EngagementDensity, EngagementHeading,
    Grid2, Pose, StockBlank, StockError, StockView, measure, measure::Engage,
};
use chipwise_toolpath::{
    Clearance, CycleKind, Feed, HoleCycle, HoleTarget, InterpRule, MachineEvent, MoveKind,
    PoseSample, RepositionReason, Span, SpindleDirection,
};
use rayon::ThreadPoolBuilder;
use std::{
    collections::BTreeMap,
    f64::consts::{FRAC_PI_2, PI, TAU},
    sync::Arc,
};
use support::*;

fn engagement_blank(y_min: f64) -> StockBlank {
    StockBlank::Box(bounds(p(-6.0, y_min, -2.0), p(12.0, 6.0, 1.0)))
}

#[test]
fn full_slot_side_ball_plunge_and_air() {
    let mill = flat(2.0, 4.0);
    let ball = ball(2.0, 4.0);
    let density = EngagementDensity {
        angular_samples: 144,
        axial_step_mm: 0.1,
        path_step_mm: None,
    };
    let pose = Pose {
        tip: Point3::ZERO,
        axis: Unit3::Z,
    };
    let solid = AnalyticStock::new(engagement_blank(-6.0), 0.01).unwrap();
    let equal = |a, b| check(a, b, 1e-10);
    let flat_cut = solid
        .engagement(mill.cutter().profile(), pose, Unit3::X, density)
        .unwrap();
    equal(flat_cut.max_angle_rad, PI);
    equal(flat_cut.ap_mm, 1.0);
    equal(flat_cut.ae_mm.unwrap(), 4.0);

    let ae = 0.75;
    let side = AnalyticStock::new(engagement_blank(2.0 - ae), 0.01).unwrap();
    let expected = (1.0_f64 - ae / 2.0).acos();
    for (heading, sign) in [(Unit3::X, 1.0), (-Unit3::X, -1.0)] {
        let eng = side
            .engagement(mill.cutter().profile(), pose, heading, density)
            .unwrap();
        equal(eng.max_angle_rad, expected);
        equal(eng.ae_mm.unwrap(), ae);
        for band in eng.bands.iter().filter(|b| !b.angles.is_empty()) {
            assert_eq!(band.angles.len(), 1);
            assert!(sign * band.angles[0].start_rad >= -1e-10);
            assert!(sign * band.angles[0].end_rad >= -1e-10);
        }
    }
    let ball_cut = side
        .engagement(ball.cutter().profile(), pose, Unit3::X, density)
        .unwrap();
    for band in ball_cut.bands {
        let radius = (4.0 - (2.0 - band.sample_z_mm).powi(2)).sqrt();
        if band.sample_z_mm > 1.0 || radius <= 1.25 {
            assert!(band.angles.is_empty());
        } else {
            equal(band.radius_mm, radius);
            assert_eq!(band.angles.len(), 1);
            equal(
                band.angles[0].end_rad - band.angles[0].start_rad,
                (1.25 / radius).acos(),
            );
        }
    }
    let ball_cut = solid
        .engagement(ball.cutter().profile(), pose, Unit3::X, density)
        .unwrap();
    equal(ball_cut.ap_mm, 1.0);
    equal(ball_cut.max_angle_rad, PI);
    let plunge = solid
        .engagement(mill.cutter().profile(), pose, -Unit3::Z, density)
        .unwrap();
    assert!(matches!(
        plunge.heading,
        EngagementHeading::Axial {
            toward_spindle: false,
            ..
        }
    ));
    equal(plunge.max_angle_rad, TAU);
    assert!(plunge.ae_mm.is_none());
    let ramp = solid
        .engagement(
            ball.cutter().profile(),
            pose,
            axis(p(1.0, 0.0, -0.5)),
            density,
        )
        .unwrap();
    assert!(ramp.max_angle_rad > PI);
    let air = solid
        .engagement(
            mill.cutter().profile(),
            Pose {
                tip: p(0.0, 0.0, 4.0),
                ..pose
            },
            Unit3::X,
            density,
        )
        .unwrap();
    equal(air.max_angle_rad, 0.0);
    assert!(air.axial_extent_mm.is_none());
}

#[test]
fn chronological_engagement_observes_earlier_cuts() {
    let h = 0.1;
    let blank = DexelStock::new(engagement_blank(-6.0), settings(h)).unwrap();
    let cutter = flat(1.0, 2.0);
    let tools = table(&[("tool", cutter.clone())]);
    let points = [p(-4.0, 0.0, 0.0), p(9.0, 0.0, 0.0), p(-4.0, 0.0, 0.0)];
    let job = path("out and back", "tool", vec![lines(Unit3::Z, &points)]);
    let density = EngagementDensity {
        angular_samples: 72,
        axial_step_mm: 0.25,
        path_step_mm: Some(2.0),
    };
    let (after, samples) = blank
        .commit_with_engagement(&job, &tools, CommitOptions::default(), density)
        .unwrap();
    assert!(samples.windows(2).all(|s| s[0].time_s < s[1].time_s));
    let outbound = commit(
        &blank,
        &path("outbound", "tool", vec![lines(Unit3::Z, &points[..2])]),
        &tools,
    );
    for sample in &samples {
        let from = if sample.item == 0 { &blank } else { &outbound };
        let heading = if sample.item == 0 {
            Unit3::X
        } else {
            -Unit3::X
        };
        let stock = from
            .engagement(cutter.cutter().profile(), sample.pose, heading, density)
            .unwrap();
        check(sample.engagement.max_angle_rad, stock.max_angle_rad, 0.22);
        if sample.item == 0 {
            check(sample.engagement.max_angle_rad, PI, 0.22);
            check(sample.engagement.ap_mm, 1.0, 0.25);
        } else {
            check(sample.engagement.max_angle_rad, 0.0, 0.05);
        }
    }
    assert!(after.occupied_at(Point3::ZERO, 0.0).unwrap());
    assert!(!after.occupied_at(Point3::ZERO, 1.5).unwrap());
    let second = path("again", "tool", vec![lines(Unit3::Z, &points)]);
    let (later, samples) = after
        .commit_with_engagement(&second, &tools, CommitOptions::default(), density)
        .unwrap();
    assert!(samples.iter().all(|s| s.engagement.max_angle_rad < 0.09));
    assert!(later.occupied_at(Point3::ZERO, 0.0).unwrap());
    assert!(!later.occupied_at(Point3::ZERO, 1.5).unwrap());
}

#[test]
fn chained_commits_are_bit_identical_and_rollback_keeps_cache() {
    let initial = DexelStock::new(engagement_blank(-6.0), settings(0.15)).unwrap();
    let tools = table(&[("t", flat(1.0, 2.0))]);
    let nodes = [
        p(-4.0, 0.0, 0.0),
        p(9.0, 0.0, 0.0),
        p(9.0, 1.0, 0.0),
        p(-4.0, 1.0, 0.0),
    ];
    let before = initial.section(&xy(0.5), None, 0.12).unwrap();
    let first = commit(
        &initial,
        &path("first", "t", vec![lines(Unit3::Z, &nodes[..2])]),
        &tools,
    );
    let after = commit(
        &first,
        &path("second", "t", vec![lines(Unit3::Z, &nodes[1..])]),
        &tools,
    );
    let together = commit(
        &initial,
        &path("both", "t", vec![lines(Unit3::Z, &nodes)]),
        &tools,
    );
    assert!(Arc::ptr_eq(
        &before,
        &initial.section(&xy(0.5), None, 0.12).unwrap()
    ));
    assert!(!Arc::ptr_eq(
        &before,
        &after.section(&xy(0.5), None, 0.12).unwrap()
    ));
    assert_eq!(
        serde_json::to_vec(&*after.section(&xy(0.5), None, 0.12).unwrap()).unwrap(),
        serde_json::to_vec(&*together.section(&xy(0.5), None, 0.12).unwrap()).unwrap()
    );
    assert_eq!(
        after.remaining_mm3().to_bits(),
        together.remaining_mm3().to_bits()
    );
    let h = after.history();
    assert_eq!(h.len(), 2);
    assert_eq!(h[0].op.0, "first");
    assert_eq!(h[1].op.0, "second");
    assert_eq!([h[0].move_count, h[1].move_count], [1, 2]);
    assert_eq!(h[0].time_s, [0.0, 1.3]);
    check(h[1].time_s[1], 2.7, 1e-14);
    assert_eq!(h[1].time_s[0], h[0].time_s[1]);
    check(
        h.iter().map(|r| r.removed_mm3).sum(),
        initial.remaining_mm3() - after.remaining_mm3(),
        1e-8,
    );
    let unknown = path("unknown", "missing", vec![lines(Unit3::Z, &nodes)]);
    assert!(matches!(
        after.commit(&unknown, &tools, CommitOptions::default()),
        Err(StockError::UnknownTool(_))
    ));
    let tools = table(&[(
        "t",
        assembly(
            CutterShape::Bull {
                diameter: 2.0,
                corner_radius: 0.5,
            },
            2.0,
            1.0,
        ),
    )]);
    let options = CommitOptions {
        budget: ToleranceBudget::new(1e-18, [1e-20; 5]).unwrap(),
        ..Default::default()
    };
    // The bull's outer torus is circular in replay, so it now commits
    // even when the tolerance would refuse a polygonal approximation.
    let stock = after
        .commit(
            &path("bull", "t", vec![lines(Unit3::Z, &nodes)]),
            &tools,
            options,
        )
        .unwrap();
    assert_eq!(stock.history().last().unwrap().profile_bound_mm, 0.0);
}

#[test]
fn concave_commits_charge_the_replay_chord_bound_only_when_it_fits() {
    use chipwise_cutter::{Profile, ProfilePoint as P, ProfileSegment, SegmentRole};
    use chipwise_dexel::tool::CONCAVE_CHORD_ERROR;
    let role = SegmentRole::Cutting;
    let corner = |radius| {
        let corner = Profile::new(vec![
            ProfileSegment::Line {
                start: P::new(0.0, 0.0),
                end: P::new(1.0, 0.0),
                role,
            },
            ProfileSegment::Arc {
                start: P::new(1.0, 0.0),
                end: P::new(1.0 + radius, radius),
                center: P::new(1.0 + radius, 0.0),
                ccw: false,
                role,
            },
            ProfileSegment::Line {
                start: P::new(1.0 + radius, radius),
                end: P::new(1.0 + radius, radius + 1.0),
                role: SegmentRole::NonCutting,
            },
        ])
        .unwrap();
        assembly(CutterShape::Generic(corner), radius, 1.0 + radius)
    };
    // Even an unusually large radius must not quietly exceed the
    // advertised bound when the shared converter runs out of layers.
    let huge = chipwise_dexel::tool::RevolvedTool::from(&corner(200_000.0));
    assert!(matches!(
        huge.slabs(),
        Err(chipwise_dexel::tool::ProfileReplayError::ConcaveResolution)
    ));
    let tools = table(&[("t", corner(3.0))]);
    let initial = DexelStock::new(engagement_blank(-6.0), settings(0.5)).unwrap();
    let cut = path(
        "corner",
        "t",
        vec![lines(Unit3::Z, &[Point3::ZERO, p(1.0, 0.0, 0.0)])],
    );
    let mut options = CommitOptions {
        budget: ToleranceBudget::finishing(),
        ..Default::default()
    };
    let stock = initial.commit(&cut, &tools, options).unwrap();
    assert_eq!(stock.history()[0].profile_bound_mm, CONCAVE_CHORD_ERROR);
    options.budget = ToleranceBudget::finishing().scaled_to(0.005).unwrap();
    assert!(matches!(
        initial.commit(&cut, &tools, options),
        Err(StockError::UnsupportedProfile { .. })
    ));
}

#[test]
fn tilted_and_simultaneous_lowering_matches_native_replay() {
    let blank = engagement_blank(-6.0);
    let StockBlank::Box(bounds) = blank else {
        unreachable!()
    };
    let settings = settings(0.2);
    let base = DexelStock::new(blank, settings).unwrap();
    let tools = table(&[("t", flat(0.7, 2.0))]);
    let tilt = tilted().0;
    let [a, b, c] = [p(-3.0, 0.0, -0.3), p(0.0, 0.0, -0.3), p(3.0, 0.5, -0.3)];
    let samples = [(b, tilt), (c, Unit3::Z)]
        .map(|(tip, axis)| PoseSample {
            tip,
            axis,
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(600.0),
            contact: None,
            tag: Default::default(),
        })
        .to_vec();
    let stock = commit(
        &base,
        &path(
            "tilt and turn",
            "t",
            vec![
                lines(tilt, &[a, b]),
                Span::Simultaneous {
                    samples,
                    rule: InterpRule::TipLinearAxisSlerp,
                },
            ],
        ),
        &tools,
    );
    let pose = |tip: Point3, axis: Unit3| chipwise_geom::array::Pose {
        tip: tip.to_array(),
        axis: axis.get().to_array(),
    };
    let m = |from, to, t0, t1| PoseMove {
        from,
        to,
        t0,
        t1,
        tool: Some(1),
        op: Some(0),
        line: 1,
        rapid: false,
    };
    let legacy = simulate_poses(
        &[
            m(pose(a, tilt), pose(b, tilt), 0.0, 0.3),
            m(
                pose(b, tilt),
                pose(c, Unit3::Z),
                0.3,
                0.3 + b.distance(c) / 10.0,
            ),
        ],
        StockShape::Box {
            min: bounds.min.to_array(),
            max: bounds.max.to_array(),
        },
        &BTreeMap::from([(
            1,
            Tool::from_shape(1, CutterShape::Flat { diameter: 1.4 }, 2.0, 4.0, 1.4, &[]).unwrap(),
        )]),
        None,
        settings,
    )
    .unwrap();
    assert_eq!(
        legacy.summary.remaining_mm3.to_bits(),
        stock.remaining_mm3().to_bits()
    );
    for i in 0..48 {
        for j in 0..28 {
            let point = p(-4.0 + 0.2 * f64::from(i), -2.8 + 0.2 * f64::from(j), 0.15);
            assert_eq!(
                stock.occupied(point).unwrap().inside,
                legacy.contains(point.to_array(), f64::INFINITY)
            );
        }
    }
}

#[test]
fn reposition_sweeps_the_clearance_route_and_its_actual_obstacles() {
    let tools = table(&[("t", flat(0.5, 4.0))]);
    let replay = |from, to, via, min, max| {
        let path = path(
            "transfer",
            "t",
            vec![Span::Reposition {
                from,
                to,
                via,
                reason: RepositionReason::BetweenPasses,
            }],
        );
        let stock = DexelStock::new(StockBlank::Box(bounds(min, max)), settings(0.1)).unwrap();
        let done = commit(&stock, &path, &tools);
        let record = done.last_commit().unwrap();
        if record.collisions.is_empty() {
            assert_eq!(record.removed_mm3, 0.);
        }
        !record.collisions.is_empty()
    };
    let from = Pose {
        tip: Point3::Y * 6.,
        axis: Unit3::Y,
    };
    let to = Pose {
        tip: Point3::Z * 6.,
        axis: Unit3::Z,
    };
    let cylinder = Clearance::Cylinder {
        point: Point3::ZERO,
        axis: Unit3::X,
        radius: 6.,
    };
    // The straight chord goes through the first box and misses the second.
    assert!(!replay(from, to, cylinder, p(-1., 2., 2.), p(1., 4., 4.)));
    assert!(replay(from, to, cylinder, p(-1., 4.4, 4.4), p(1., 5., 5.)));
    assert!(!replay(
        from,
        Pose {
            tip: -from.tip,
            axis: Unit3::NEG_Y
        },
        Clearance::Sphere {
            center: Point3::ZERO,
            radius: 6.
        },
        p(-1., -1., -1.),
        p(1., 1., 1.)
    ));
    let up = |x| Pose {
        tip: p(x, 0., 0.),
        axis: Unit3::Z,
    };
    assert!(!replay(
        up(-3.),
        up(3.),
        Clearance::Plane {
            point: Point3::Z * 3.,
            normal: Unit3::Z
        },
        p(-1., -1., 0.),
        p(1., 1., 2.)
    ));
}

#[test]
fn cycles_arcs_helices_repositions_and_events_keep_a_monotone_clock() {
    let stock = DexelStock::new(engagement_blank(-4.0), settings(0.2)).unwrap();
    let tools = table(&[("t", flat(0.5, 4.0))]);
    let mut from = p(2.0, 0.0, 5.0);
    let first = p(4.0, 0.0, 5.0);
    let center = p(2.0, 0.0, 5.0);
    let second = p(2.0, 2.0, 5.0);
    let third = p(0.0, 0.0, 6.0);
    let axis = Unit3::Z;
    let at = |tip| Pose { tip, axis };
    let mut moves = vec![cut(from, first)];
    for curve in [
        Curve3::arc_from_center(first, second, center, axis, 1e-9).unwrap(),
        Curve3::helix(second, third, center, axis, 1, 1e-9).unwrap(),
    ] {
        let mut m = cut(first, second);
        m.curve = curve;
        m.feed = Feed::PerRevolution(0.1);
        moves.push(m);
    }
    from = third;
    let hole = HoleTarget {
        top: p(0.0, 0.0, 1.5),
        depth: 2.0,
        retract: 2.0,
    };
    let cycle = HoleCycle {
        kind: CycleKind::Dwell,
        feed: Feed::PerMinute(300.0),
        dwell_s: Some(0.3),
        peck: None,
        reentry: None,
        lift: None,
        shift: None,
        shift_angle: None,
        pitch: None,
    };
    let path = path(
        "mixed",
        "t",
        vec![
            Span::Event(MachineEvent::Spindle {
                rpm: 6000.0,
                direction: SpindleDirection::Cw,
            }),
            Span::ConstantAxis { axis, moves },
            Span::Reposition {
                from: at(from),
                to: at(hole.top + axis.get() * hole.retract),
                via: Clearance::Plane {
                    point: p(0.0, 0.0, 6.0),
                    normal: axis,
                },
                reason: RepositionReason::BetweenPasses,
            },
            Span::Cycle {
                axis,
                cycle,
                holes: vec![hole],
            },
            Span::Event(MachineEvent::Dwell { seconds: 0.5 }),
        ],
    );
    let (cut, samples) = stock
        .commit_with_engagement(
            &path,
            &tools,
            CommitOptions::default(),
            EngagementDensity::default(),
        )
        .unwrap();
    let record = cut.last_commit().unwrap();
    assert!(record.move_count > 20 && record.chord_bound_mm > 0.0);
    let air_len = 2.0 + 2.0 * FRAC_PI_2 + (2.0 * (TAU + FRAC_PI_2)).hypot(1.0);
    check(
        record.time_s[1],
        air_len / 10.0 + 4.5 / 50.0 + 2.0 / 5.0 + 0.3 + 4.0 / 50.0 + 0.5,
        1e-10,
    );
    assert!(record.removed_mm3 > 1.0);
    let sample = samples.last().unwrap();
    assert!(matches!(
        sample.engagement.heading,
        EngagementHeading::Axial { .. }
    ));
}

#[test]
fn deterministic_queries_and_invalid_or_empty_inputs() {
    let calculate = || {
        let stock = prism(0.2);
        let part = mold();
        let chart = CylinderChart::new(p(0.0, 7.0, 4.5), Unit3::X, Point3::Z, 2.0).unwrap();
        let section = stock.section(&xy(5.8), None, 0.17).unwrap();
        let cylindrical =
            measure::cylinder_section(&stock, &chart, Some([1.0, 10.0]), 0.3).unwrap();
        let grid = Grid2::from_pitch(rect(q(0.0, 0.0), q(26.0, 16.0)), 0.5).unwrap();
        let heights = stock.heightfield(&xy(0.0), grid).unwrap();
        let rest = measure::rest_regions(&stock, &part, 0.05).unwrap();
        let pose = Pose {
            tip: p(8.0, 4.0, 4.0),
            axis: Unit3::Z,
        };
        let cutter = flat(0.9, 3.0);
        let engagement = stock
            .engagement(
                cutter.cutter().profile(),
                pose,
                Unit3::X,
                EngagementDensity::default(),
            )
            .unwrap();
        serde_json::to_vec(&(
            stock.remaining_mm3().to_bits(),
            stock.history(),
            &*section,
            &*cylindrical,
            &*heights,
            rest,
            engagement,
        ))
        .unwrap()
    };
    let bytes = ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
        .install(calculate);
    for threads in [2, 8] {
        let result = ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(calculate);
        assert_eq!(result, bytes);
    }
    assert!(Grid2::new(rect(q(0.0, 0.0), q(1.0, 0.0)), [2, 2]).is_err());
    assert!(Grid2::new(rect(q(0.0, 0.0), q(1.0, 1.0)), [0, 2]).is_err());
    assert!(Grid2::from_pitch(rect(q(0.0, 0.0), q(1.0, 1.0)), f64::INFINITY).is_err());
    assert!(CylinderChart::new(Point3::ZERO, Unit3::X, Point3::X, 1.0).is_err());
    assert!(CylinderChart::new(Point3::ZERO, Unit3::X, Point3::Y, 0.0).is_err());
    assert!(Unit3::new(Point3::ZERO).is_none());
    let stock = DexelStock::new(engagement_blank(-4.0), settings(0.2)).unwrap();
    assert!(stock.occupied(p(f64::NAN, 1.0, 1.0)).is_err());
    assert!(stock.occupied_at(Point3::ZERO, f64::INFINITY).is_err());
    assert!(stock.section(&xy(0.5), None, f64::NAN).is_err());
    assert!(
        stock
            .section(&xy(100.0), None, 0.1)
            .unwrap()
            .region
            .components()
            .is_empty()
    );
    let outside = rect(q(-100.0, 100.0), q(-99.0, 101.0));
    let grid = Grid2::from_pitch(outside, 0.1).unwrap();
    assert!(
        measure::section_raster(&stock, &xy(0.0), outside, 0.1)
            .unwrap()
            .material
            .iter()
            .all(|m| !*m)
    );
    assert!(
        stock
            .heightfield(&xy(0.0), grid)
            .unwrap()
            .heights_mm
            .iter()
            .all(Option::is_none)
    );
    let tools = table(&[("t", flat(1.0, 2.0))]);
    assert!(matches!(
        stock.commit(
            &path("empty", "t", vec![]),
            &tools,
            CommitOptions::default()
        ),
        Err(StockError::Toolpath(_))
    ));
    let outside = path(
        "air",
        "t",
        vec![lines(Unit3::Z, &[p(0.0, 0.0, 9.0), p(2.0, 0.0, 9.0)])],
    );
    let after = commit(&stock, &outside, &tools);
    assert_eq!(after.last_commit().unwrap().removed_mm3, 0.0);
    let rapid = path(
        "rapid",
        "t",
        vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![movement(
                p(-8.0, 0.0, 0.0),
                p(3.0, 0.0, 0.0),
                MoveKind::Rapid,
                3000.0,
            )],
        }],
    );
    assert!(
        !commit(&after, &rapid, &tools)
            .last_commit()
            .unwrap()
            .collisions
            .is_empty()
    );
}

#[test]
fn engagement_is_stable_when_a_straight_stroke_is_split_below_dexel_pitch() {
    let stock = DexelStock::new(
        StockBlank::Box(bounds(p(0.0, -2.2, -2.0), p(8.0, 2.2, 1.0))),
        settings(0.4),
    )
    .unwrap();
    let tools = table(&[("t", flat(1.0, 2.0))]);
    let nodes: Vec<_> = (0..=100)
        .map(|i| p(1.0 + 0.025 * f64::from(i), 0.0, 0.0))
        .collect();
    let make = |nodes: &[Point3]| path("stroke", "t", vec![lines(Unit3::Z, nodes)]);
    let density = EngagementDensity {
        angular_samples: 72,
        axial_step_mm: 0.25,
        path_step_mm: Some(0.0251),
    };
    let (_, split) = stock
        .commit_with_engagement(&make(&nodes), &tools, CommitOptions::default(), density)
        .unwrap();
    let (_, line) = stock
        .commit_with_engagement(
            &make(&[nodes[0], nodes[100]]),
            &tools,
            CommitOptions::default(),
            density,
        )
        .unwrap();
    assert_eq!(line.len(), split.len());
    for (a, b) in split.iter().zip(&line).skip(10) {
        check(a.pose.tip.distance(b.pose.tip), 0.0, 1e-12);
        check(a.engagement.max_angle_rad, b.engagement.max_angle_rad, 0.09);
        check(a.engagement.max_angle_rad, PI, 0.09);
    }
}

#[test]
fn simultaneous_orientation_validation_uses_assembly_lever() {
    use chipwise_toolpath::ValidationCode;
    let stock = DexelStock::new(engagement_blank(-4.0), settings(0.2)).unwrap();
    let tools = table(&[("t", flat(1.0, 6.0))]);
    let samples = [0.0_f64, 0.015, 0.0]
        .into_iter()
        .enumerate()
        .map(|(i, tilt)| PoseSample {
            tip: p(i as f64, 0.0, 0.0),
            axis: axis(p(tilt.sin(), 0.0, tilt.cos())),
            feed: Feed::PerMinute(600.0),
            kind: MoveKind::Cut,
            contact: None,
            tag: Default::default(),
        })
        .collect();
    let operation = path(
        "short angular spike",
        "t",
        vec![Span::Simultaneous {
            samples,
            rule: InterpRule::TipLinearAxisSlerp,
        }],
    );
    let err = stock.commit(&operation, &tools, CommitOptions::default());
    assert!(matches!(err, Err(StockError::Toolpath(errors))
        if errors.iter().any(|e| e.code == ValidationCode::AxisSpacing)));
}

fn history(stock: &DexelStock) -> Vec<(&str, usize, f64)> {
    stock
        .history()
        .iter()
        .map(|entry| (entry.op.0.as_str(), entry.move_count, entry.time_s[1]))
        .collect()
}

#[test]
fn tiny_simultaneous_translation_after_elapsed_time_commits() {
    let stock = DexelStock::new(engagement_blank(-4.0), settings(0.2)).unwrap();
    let tools = table(&[("t", flat(1.0, 6.0))]);
    let sample = |x: f64| PoseSample {
        tip: p(x, 0.0, 0.0),
        axis: Unit3::Z,
        feed: Feed::PerMinute(6000.0),
        kind: MoveKind::Cut,
        contact: None,
        tag: Default::default(),
    };
    // 1e-12 mm at 6000 mm/min lasts 1e-14 s: under half an ulp of 3600 s.
    let operation = path(
        "tiny",
        "t",
        vec![
            Span::Event(MachineEvent::Dwell { seconds: 3600.0 }),
            Span::Simultaneous {
                samples: vec![sample(0.0), sample(1e-12)],
                rule: InterpRule::TipLinearAxisSlerp,
            },
        ],
    );
    let committed = commit(&stock, &operation, &tools);
    assert!(history(&stock).is_empty());
    assert_eq!(history(&committed), [("tiny", 1, 3600.0_f64.next_up())]);
}

#[test]
fn timeline_overflow_refuses_commit_and_keeps_prior_stock() {
    let blank = DexelStock::new(engagement_blank(-4.0), settings(0.2)).unwrap();
    let tools = table(&[("t", flat(1.0, 6.0))]);
    let cut_at = |y: f64, length: f64| lines(Unit3::Z, &[p(0.0, y, 0.0), p(length, y, 0.0)]);
    let prior = commit(&blank, &path("first", "t", vec![cut_at(0.0, 4.0)]), &tools);
    let first_end = 60.0 * (4.0 / 600.0);
    let prior_history = [("first", 1, first_end)];
    assert_eq!(history(&prior), prior_history);
    let prior_volume = prior.remaining_mm3();
    // The dwell parks the clock at f64::MAX, so the next cut cannot end later.
    let overflow = path(
        "overflow",
        "t",
        vec![
            Span::Event(MachineEvent::Dwell { seconds: f64::MAX }),
            cut_at(2.0, 1.0),
        ],
    );
    let err = prior.commit(&overflow, &tools, CommitOptions::default());
    assert!(matches!(
        err,
        Err(StockError::InvalidInput(
            "Stock move or duration is not representable"
        ))
    ));
    assert_eq!(history(&prior), prior_history);
    assert_eq!(prior.remaining_mm3(), prior_volume);
    let next = commit(&prior, &path("next", "t", vec![cut_at(2.0, 1.0)]), &tools);
    assert_eq!(
        history(&next),
        [
            ("first", 1, first_end),
            ("next", 1, first_end + 60.0 * (1.0 / 600.0))
        ]
    );
    assert!(next.remaining_mm3() < prior_volume);
}
