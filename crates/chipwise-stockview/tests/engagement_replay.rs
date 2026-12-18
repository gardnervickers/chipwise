//! Chronological load analysis through a snapshot and an independent simulator.
mod support;

use chipwise_cutter::CutterShape;
use chipwise_dexel::{
    stock::{PoseMove, ReplayInput, StockShape, StockSource, sweep_input},
    tool::Tool,
};
use chipwise_geom::{Unit3, array::Pose};
use chipwise_stockview::{
    AnalyticStock, BandResolution, BlankMesh, CommitOptions, DexelStock, EngagementDensity,
    EngagementHeading, EngagementSummary, ReplayEngagement, StockBlank, StockError, StockSnapshot,
    box_snapshot,
};
use chipwise_toolpath::{Feed, MoveKind, Span};
use std::{collections::BTreeMap, f64::consts::PI, sync::atomic::AtomicBool};
use support::*;

const DENSITY: EngagementDensity = EngagementDensity {
    angular_samples: 72,
    axial_step_mm: 0.5,
    path_step_mm: Some(1.0),
};

#[test]
fn snapshot_sampling_preserves_stock_contacts_clock_and_travel() {
    let b = bounds(p(0., -2., -1.), p(8., 2., 1.));
    let stock = box_snapshot(b, 0.125)
        .unwrap()
        .restarted(5., Some(2000.))
        .unwrap();
    assert_eq!(stock.spacing_mm(), Some([0.125; 3]));
    let tools = table(&[("t", flat(1., 3.))]);
    let point = |x| p(x, 0., 0.);
    let rapid = |a, b| {
        let mut m = cut(point(a), point(b));
        m.kind = MoveKind::Rapid;
        m.feed = Feed::Rapid;
        m
    };
    // Deliberately clip the blank on rapid to exercise a real contact.
    let job = path(
        "slot",
        "t",
        vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![rapid(-3., 1.), cut(point(1.), point(10.)), rapid(10., 11.)],
        }],
    );
    let opts = CommitOptions::default();
    let (expected, contacts) = stock.commit_with_contacts(&job, &tools, opts).unwrap();
    assert!(!contacts.is_empty());
    for step in [None, Some(0.2)] {
        let (after, samples) = stock
            .commit_with_engagement(&job, &tools, opts, DENSITY, step)
            .unwrap();
        assert_eq!(
            after.material_fingerprint(),
            expected.material_fingerprint()
        );
        assert_eq!(after.cutting_fingerprint(), expected.cutting_fingerprint());
        assert_eq!(after.clock_s(), expected.clock_s());
        assert_eq!(after.spindle_rpm(), Some(2000.));
        assert_eq!(after.last_tip_distance_mm(), Some(14.));
        assert_eq!(
            serde_json::to_value(after.last_commit()).unwrap(),
            serde_json::to_value(expected.last_commit()).unwrap()
        );
        assert_eq!(samples.first().unwrap().interval_distance_mm[0], 4.);
        assert_eq!(samples.last().unwrap().interval_distance_mm[1], 13.);
        check(samples[0].interval_time_s[0], 5.08, 1e-12);
        check(samples.last().unwrap().interval_time_s[1], 5.98, 1e-12);
        for s in &samples {
            assert_eq!((s.span, s.item, s.lowered_move), (0, 1, 1));
            assert!(s.interval_time_s[0] <= s.time_s && s.time_s <= s.interval_time_s[1]);
            check(s.pose.tip.x, 1. + (s.time_s - 5.08) * 10., 1e-10);
        }
        for pair in samples.windows(2) {
            assert_eq!(pair[0].interval_time_s[1], pair[1].interval_time_s[0]);
            assert_eq!(
                pair[0].interval_distance_mm[1],
                pair[1].interval_distance_mm[0]
            );
        }
        assert!(samples.iter().any(|s| s.engagement.max_angle_rad > 3.0));
        assert!(samples.last().unwrap().engagement.axial_extent_mm.is_none());
        let reverse = path(
            "return",
            "t",
            vec![lines(Unit3::Z, &[point(7.), point(2.)])],
        );
        let (_, recut) = after
            .commit_with_engagement(&reverse, &tools, opts, DENSITY, step)
            .unwrap();
        assert!(!recut.is_empty());
        assert!(
            recut
                .iter()
                .all(|s| s.time_s > after.clock_s().unwrap() && s.engagement.max_angle_rad < 1e-3)
        );
    }
    assert_eq!(stock.clock_s(), Some(5.));
    let exact = AnalyticStock::new(StockBlank::Box(b), 0.01).unwrap();
    assert!(matches!(
        exact.commit_with_engagement(&job, &tools, opts, DENSITY, None),
        Err(StockError::UnsupportedEngagement)
    ));
}

#[test]
fn mesh_void_is_not_filled_by_the_stock_bounds() {
    // Tetrahedron x+y+z <= 6. Both stations are inside its bounding box.
    let mesh = BlankMesh::new(
        vec![[0., 0., 0.], [6., 0., 0.], [0., 6., 0.], [0., 0., 6.]],
        vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
    )
    .unwrap();
    let stock = DexelStock::from_blank(
        StockBlank::Box(bounds(p(0., 0., 0.), p(6., 6., 6.))),
        Some(&mesh),
        settings(0.125),
    )
    .unwrap();
    assert_eq!(chipwise_stockview::StockView::enclosing_blank(&stock), None);
    let tools = table(&[("t", flat(0.5, 5.))]);
    let job = path(
        "diagonal",
        "t",
        vec![lines(Unit3::Z, &[p(0.5, 1., 1.), p(5.5, 1., 1.)])],
    );
    let (_, samples) = stock
        .commit_with_engagement(&job, &tools, CommitOptions::default(), DENSITY)
        .unwrap();
    assert!(samples[0].engagement.max_angle_rad > 3.);
    assert!(samples.last().unwrap().engagement.axial_extent_mm.is_none());
}

#[test]
fn independent_full_bands_follow_the_line_clock_and_previous_removal() {
    let pose = |x, axis| Pose {
        tip: [x, 0., 0.],
        axis,
    };
    let z = [0., 0., 1.];
    let motion = |from, to, line, t0, t1| PoseMove {
        from,
        to,
        line,
        t0,
        t1,
        rapid: false,
        tool: Some(1),
        op: Some(0),
    };
    let moves = [
        motion(pose(-2., z), pose(10., z), 11, 2., 5.),
        motion(pose(10., z), pose(-2., z), 25, 5., 7.),
        motion(pose(-2., z), pose(-2., [0.6, 0., 0.8]), 30, 7., 9.),
    ];
    let tools = BTreeMap::from([(
        1,
        Tool::from_shape(1, CutterShape::Flat { diameter: 2. }, 3., 5., 2., &[]).unwrap(),
    )]);
    let (stock, _) = sweep_input(
        ReplayInput::Poses(&moves, &tools),
        StockSource::Shape(StockShape::Box {
            min: [0., -2., -1.],
            max: [8., 2., 1.],
        }),
        settings(0.1),
        &AtomicBool::new(false),
    )
    .unwrap();
    let index = stock.engagement_index();
    let probe = ReplayEngagement::new(flat(1., 3.).profile(), DENSITY).unwrap();
    // A pitch-sized axial step places the lowest side sample below the
    // nominal tip error. It is nevertheless fully supported in the slot.
    let fine = ReplayEngagement::new(
        flat(1., 3.).profile(),
        EngagementDensity {
            axial_step_mm: 0.1,
            ..DENSITY
        },
    )
    .unwrap();
    let slot = fine.sample_move_full(&index, &moves[0], None).unwrap();
    let active = slot[5]
        .engagement
        .bands
        .iter()
        .filter(|b| !b.angles.is_empty())
        .collect::<Vec<_>>();
    check(active[0].sample_z_mm, 0.05, 1e-12);
    assert!(
        active
            .iter()
            .all(|b| b.resolution == BandResolution::Resolved)
    );
    for movement in &moves {
        let summary = probe.sample_move(&index, movement).unwrap();
        let fixed = probe.sample_move_full(&index, movement, None).unwrap();
        assert_eq!(summary.len(), fixed.len());
        for (s, f) in summary.iter().zip(&fixed) {
            assert_eq!(s.engagement, EngagementSummary::from(&f.engagement));
            assert_eq!((s.pose, s.time_s), (f.pose, f.time_s));
            check(f.end_s - f.start_s, s.duration_s, 1e-12);
        }
        let samples = probe.sample_move_full(&index, movement, Some(0.2)).unwrap();
        assert_eq!(samples[0].start_s, movement.t0);
        assert_eq!(samples.last().unwrap().end_s, movement.t1);
        assert!(samples.windows(2).all(|p| p[0].end_s == p[1].start_s));
        assert!(
            samples
                .iter()
                .all(|s| s.line == movement.line && s.start_s <= s.time_s && s.time_s <= s.end_s)
        );
        match movement.line {
            11 => {
                assert!(samples.len() > fixed.len());
                let s = &fixed[5];
                assert_eq!(s.time_s, 3.375);
                assert_eq!(s.pose.tip.x, 3.5);
                check(s.engagement.max_angle_rad, PI, 0.002);
                assert!(
                    s.engagement
                        .bands
                        .iter()
                        .flat_map(|b| &b.angles)
                        .any(|a| a.start_rad < 0. && a.end_rad > 0.)
                );
            }
            25 => {
                let s = &fixed[5];
                assert!(s.engagement.max_angle_rad < 0.1);
                assert!(
                    matches!(s.engagement.heading, EngagementHeading::Lateral{forward,..} if forward == -Unit3::X)
                );
            }
            _ => {
                assert!(matches!(
                    fixed[0].engagement.heading,
                    EngagementHeading::Swing { .. }
                ));
                assert!(
                    fixed
                        .windows(2)
                        .all(|p| p[0].pose.axis.get().x < p[1].pose.axis.get().x)
                );
            }
        }
    }
    assert!(probe.sample_move_full(&index, &moves[0], Some(2.)).is_err());
}

#[test]
fn drill_samples_the_remaining_annulus_before_contact() {
    let stock = DexelStock::new(
        StockBlank::Box(bounds(p(-3., -3., -6.), p(3., 3., 0.))),
        settings(0.1),
    )
    .unwrap();
    let drill = assembly(
        CutterShape::Drill {
            diameter: 4.,
            point_angle: PI / 2.,
        },
        6.,
        2.,
    );
    let tools = table(&[("drill", drill), ("pilot", flat(1., 6.))]);
    let plunge = |name: &str, depth: f64| {
        path(
            name,
            name,
            vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![movement(
                    p(0., 0., 1.),
                    p(0., 0., -depth),
                    MoveKind::Plunge,
                    60.,
                )],
            }],
        )
    };
    let job = plunge("drill", 4.);
    let pilot = commit(&stock, &plunge("pilot", 5.), &tools);
    let density = EngagementDensity {
        axial_step_mm: 0.26,
        ..DENSITY
    };
    for (before, pilot_radius) in [(&stock, 0.), (&pilot, 1.)] {
        let (after, samples) = before
            .commit_with_engagement(&job, &tools, CommitOptions::default(), density)
            .unwrap();
        assert!(samples[0].engagement.axial_extent_mm.is_none());
        let cut = &samples.last().unwrap().engagement;
        assert!(matches!(
            cut.heading,
            EngagementHeading::Axial {
                toward_spindle: false,
                ..
            }
        ));
        let mut area = 0.;
        for b in &cut.bands {
            if b.angles.is_empty() {
                assert!(b.radius_mm < pilot_radius || b.slope == Some(0.));
                continue;
            }
            assert_eq!(b.resolution, BandResolution::Resolved, "{b:?}");
            check(b.slope.unwrap(), 1., 1e-12);
            let [lo, hi] = b.radial_mm;
            assert!(lo >= pilot_radius && hi > lo);
            assert_eq!(b.angles.len(), 1);
            check(b.angles[0].end_rad - b.angles[0].start_rad, 2. * PI, 1e-12);
            area += PI * (hi * hi - lo * lo);
        }
        check(area, PI * (4. - pilot_radius * pilot_radius), 1e-12);
        let again = after
            .engagement_along(&job, &tools, CommitOptions::default(), density)
            .unwrap();
        assert!(
            again
                .samples()
                .iter()
                .all(|s| s.engagement.axial_extent_mm.is_none())
        );
    }
}

#[test]
fn flat_face_plunge_and_ramp_need_material_ahead_of_the_cut() {
    let stock = DexelStock::new(
        StockBlank::Box(bounds(p(-5., -2., -4.), p(5., 2., 0.))),
        settings(0.1),
    )
    .unwrap();
    let tools = table(&[("flat", flat(1., 5.))]);
    for (kind, dx) in [(MoveKind::Plunge, 0.), (MoveKind::Ramp, 3.)] {
        let job = path(
            "entry",
            "flat",
            vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![movement(p(-dx, 0., -1.), p(dx, 0., -2.), kind, 60.)],
            }],
        );
        let (after, samples) = stock
            .commit_with_engagement(&job, &tools, CommitOptions::default(), DENSITY)
            .unwrap();
        for s in &samples {
            let mut area = 0.;
            let mut side = false;
            for b in s.engagement.bands.iter().filter(|b| !b.angles.is_empty()) {
                assert_eq!(b.resolution, BandResolution::Resolved, "{b:?}");
                if b.slope.is_none() {
                    assert_eq!(b.axial_mm, [0., 0.]);
                    let [lo, hi] = b.radial_mm;
                    assert!(hi > lo);
                    check(b.angles[0].end_rad - b.angles[0].start_rad, 2. * PI, 1e-12);
                    area += PI * (hi * hi - lo * lo);
                } else {
                    assert_eq!(b.slope, Some(0.));
                    side = true;
                }
            }
            check(area, PI, 1e-12);
            assert_eq!(side, kind == MoveKind::Ramp);
        }
        let recut = after
            .engagement_along(&job, &tools, CommitOptions::default(), DENSITY)
            .unwrap();
        assert!(
            recut
                .samples()
                .iter()
                .all(|s| s.engagement.axial_extent_mm.is_none())
        );
    }
    // Remaining stock beneath the contact plane is thinner than the axial probe.
    let breakthrough = path(
        "breakthrough",
        "flat",
        vec![lines(Unit3::Z, &[p(0., 0., -3.96), p(0., 0., -3.98)])],
    );
    let samples = stock
        .engagement_along(&breakthrough, &tools, CommitOptions::default(), DENSITY)
        .unwrap();
    assert!(samples.samples()[0].engagement.summary_uses_unresolved);
}

#[test]
fn independent_plunge_is_resolved_only_on_the_first_pass() {
    let at = |z| Pose {
        tip: [0., 0., z],
        axis: [0., 0., 1.],
    };
    let pass = |line, t0| PoseMove {
        from: at(1.),
        to: at(-3.),
        line,
        t0,
        t1: t0 + 4.,
        rapid: false,
        op: Some(0),
        tool: Some(1),
    };
    let moves = [pass(5, 2.), pass(8, 9.)];
    let tools = BTreeMap::from([(
        1,
        Tool::from_shape(1, CutterShape::Flat { diameter: 2. }, 4., 6., 2., &[]).unwrap(),
    )]);
    let (stock, _) = sweep_input(
        ReplayInput::Poses(&moves, &tools),
        StockSource::Shape(StockShape::Box {
            min: [-2., -2., -4.],
            max: [2., 2., 0.],
        }),
        settings(0.1),
        &AtomicBool::new(false),
    )
    .unwrap();
    let index = stock.engagement_index();
    let probe = ReplayEngagement::new(flat(1., 4.).profile(), DENSITY).unwrap();
    let first = probe.sample_move_full(&index, &moves[0], None).unwrap();
    assert!(first[0].engagement.axial_extent_mm.is_none());
    for s in &first[1..] {
        check(s.engagement.max_angle_rad, 2. * PI, 1e-12);
        assert!(!s.engagement.summary_uses_unresolved);
    }
    assert!(
        probe
            .sample_move_full(&index, &moves[1], None)
            .unwrap()
            .iter()
            .all(|s| s.engagement.axial_extent_mm.is_none())
    );
}
