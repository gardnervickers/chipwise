mod support;

use chipwise_cutter::CutterShape;
use chipwise_geom::{Curve3, Point3, Unit3};
use chipwise_stockview::{
    AnalyticStock, CommitOptions, DexelStock, EngagementDensity, EngagementHeading,
    EngagementSummary, Pose, StockBlank, StockError, measure::Engage,
};
use chipwise_toolpath::{Feed, InterpRule, MachineEvent, Move, MoveKind, PoseSample, Span};
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use support::*;

const PITCH: f64 = 0.1;
const DENSITY: EngagementDensity = EngagementDensity {
    angular_samples: 144,
    axial_step_mm: 0.1,
    path_step_mm: None,
};
const AT_TIP: Pose = Pose {
    tip: Point3::ZERO,
    axis: Unit3::Z,
};

fn blank(y_min: f64, z_max: f64) -> StockBlank {
    StockBlank::Box(bounds(p(-7.0, y_min, -2.0), p(8.0, 6.0, z_max)))
}

#[test]
fn static_summaries_use_the_leading_surface_and_tool_axis() {
    let cutter = flat(2.0, 4.0);
    let profile = cutter.cutter().profile();
    let air = Pose {
        tip: Point3::Z * 3.0,
        ..AT_TIP
    };
    let solid = AnalyticStock::new(blank(-6.0, 1.0), 0.01).unwrap();
    let native = DexelStock::new(blank(-6.0, 1.0), settings(PITCH)).unwrap();
    let sector = TAU / DENSITY.angular_samples as f64;
    // Two endpoints, each within half a sector after six bisections.
    let sampled_angle_tol = sector / 64.0 + 1e-12;
    for (stock, angle_tol, axial_tol) in [
        (&solid as &dyn Engage, 1e-12, DENSITY.axial_step_mm * 0.5),
        (
            &native,
            sampled_angle_tol,
            DENSITY.axial_step_mm * 0.5 + PITCH / 2.0_f64.sqrt(),
        ),
    ] {
        let queries = [(AT_TIP, Unit3::X), (AT_TIP, -Unit3::Z), (air, Unit3::X)];
        let [slot, plunge, air]: [EngagementSummary; 3] = stock
            .engagement_summary_batch(profile, &queries, DENSITY)
            .into_iter()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        check(slot.max_angle_rad, PI, angle_tol);
        check(slot.ae_mm.unwrap(), 4.0, 2.0 * angle_tol);
        check(slot.ap_mm, 1.0, axial_tol);
        assert!(
            matches!(slot.heading, EngagementHeading::Lateral { forward, .. } if forward == Unit3::X)
        );
        check(plunge.max_angle_rad, TAU, angle_tol);
        assert_eq!(plunge.axial_extent_mm, Some([0.0, 0.0]));
        assert_eq!(plunge.ae_mm, None);
        assert!(matches!(
            plunge.heading,
            EngagementHeading::Axial {
                toward_spindle: false,
                ..
            }
        ));
        assert_eq!(air.max_angle_rad.to_bits(), 0.0_f64.to_bits());
        assert_eq!(air.ap_mm.to_bits(), 0.0_f64.to_bits());
        assert_eq!(air.ae_mm, Some(0.0));
        assert_eq!(air.axial_extent_mm, None);
    }

    let side = AnalyticStock::new(blank(0.0, 1.0), 0.01).unwrap();
    let queries = [(AT_TIP, Unit3::X), (AT_TIP, -Unit3::X)];
    let summaries = side.engagement_summary_batch(profile, &queries, DENSITY);
    for ((pose, heading), summary) in queries.into_iter().zip(summaries) {
        let summary = summary.unwrap();
        check(summary.max_angle_rad, FRAC_PI_2, 1e-12);
        check(summary.ae_mm.unwrap(), 2.0, 1e-12);
        let full = side.engagement(profile, pose, heading, DENSITY).unwrap();
        // Looking down from a clockwise spindle, stock on the left is
        // conventional (positive), and stock on the right is climb (negative).
        let sign = heading.get().x;
        for band in full.bands.iter().filter(|band| !band.angles.is_empty()) {
            assert_eq!(band.angles.len(), 1);
            let interval = band.angles[0];
            assert!(sign * interval.start_rad >= -1e-12);
            assert!(sign * interval.end_rad >= -1e-12);
        }
        assert_eq!(summary, EngagementSummary::from(&full));
    }

    let tall = DexelStock::new(blank(-6.0, 6.0), settings(PITCH)).unwrap();
    let tilted = Pose {
        axis: axis(p(0.0, 0.6, 0.8)),
        ..AT_TIP
    };
    let summary = tall.engagement_summary_batch(profile, &[(tilted, Unit3::X)], DENSITY)[0]
        .clone()
        .unwrap();
    check(summary.max_angle_rad, PI, sampled_angle_tol);
    check(summary.ap_mm, 4.0, DENSITY.axial_step_mm * 0.5);
    assert_eq!(summary.axial_extent_mm, Some([0.0, 4.0]));
    assert!(
        matches!(summary.heading, EngagementHeading::Lateral { forward, .. } if forward == Unit3::X)
    );

    let thin = DexelStock::new(blank(-6.0, 0.06), settings(PITCH)).unwrap();
    let fine = EngagementDensity {
        axial_step_mm: 0.05,
        ..DENSITY
    };
    let summary = thin.engagement_summary_batch(profile, &[(AT_TIP, Unit3::X)], fine)[0]
        .clone()
        .unwrap();
    assert!(summary.summary_uses_unresolved);
    check(summary.max_angle_rad, PI, sampled_angle_tol);
    check(summary.ap_mm, 0.06, fine.axial_step_mm * 0.5);
}

#[test]
fn curved_nose_summaries_use_each_rings_own_radius() {
    let wall: f64 = 1.25;
    let top = 1.0;
    let stock = AnalyticStock::new(blank(wall, top), 0.01).unwrap();
    let bull = assembly(
        CutterShape::Bull {
            diameter: 4.0,
            corner_radius: 1.0,
        },
        4.0,
        2.0,
    );
    for (tool, base, corner) in [(ball(2.0, 4.0), 0.0, 2.0), (bull, 1.0, 1.0)] {
        let profile = tool.cutter().profile();
        let radius_at = |z: f64| base + (corner * corner - (corner - z).powi(2)).sqrt();
        let first_contact = corner - (corner * corner - (wall - base).powi(2)).sqrt();
        let last_radius = radius_at(top - 0.5 * DENSITY.axial_step_mm);
        let full = stock
            .engagement(profile, AT_TIP, Unit3::X, DENSITY)
            .unwrap();
        for band in &full.bands {
            let z = band.sample_z_mm;
            if z == 0.0 || z > top || z < first_contact {
                assert!(band.angles.is_empty());
            } else {
                let r = radius_at(z);
                check(band.radius_mm, r, 1e-12);
                assert_eq!(band.angles.len(), 1);
                let interval = band.angles[0];
                check(
                    interval.end_rad - interval.start_rad,
                    (wall / r).acos(),
                    1e-12,
                );
            }
        }
        let summary = stock.engagement_summary_batch(profile, &[(AT_TIP, Unit3::X)], DENSITY)[0]
            .clone()
            .unwrap();
        check(summary.max_angle_rad, (wall / last_radius).acos(), 1e-12);
        check(summary.ae_mm.unwrap(), last_radius - wall, 1e-12);
        check(
            summary.ap_mm,
            top - first_contact,
            0.5 * DENSITY.axial_step_mm,
        );
        assert_eq!(summary, EngagementSummary::from(&full));
    }
}

#[test]
fn path_query_keeps_reentry_and_prior_commit_material_in_order() {
    let stock = DexelStock::new(blank(-6.0, 1.0), settings(PITCH)).unwrap();
    let tools = table(&[("t", flat(1.0, 2.0))]);
    let start = p(-4.0, 0.0, 0.0);
    let end = p(6.0, 0.0, 0.0);
    let job = path(
        "out and back",
        "t",
        vec![lines(Unit3::Z, &[start, end, start])],
    );
    let density = EngagementDensity {
        path_step_mm: Some(2.0),
        ..DENSITY
    };
    let options = CommitOptions::default();
    let before = stock.remaining_mm3().to_bits();
    let series = stock
        .engagement_along(&job, &tools, options, density)
        .unwrap();
    assert_eq!(stock.remaining_mm3().to_bits(), before);
    assert!(stock.history().is_empty());
    assert_eq!(stock.time_s().to_bits(), 0.0_f64.to_bits());

    let outbound = series.samples_for(0, 0);
    let inbound = series.samples_for(0, 1);
    assert_eq!(outbound.len(), 5);
    assert_eq!(inbound.len(), 5);
    assert_eq!(series.samples().len(), outbound.len() + inbound.len());
    let angle_tol = TAU / density.angular_samples as f64;
    for sample in outbound {
        assert_eq!(sample.lowered_move, 0);
        check(sample.engagement.max_angle_rad, PI, angle_tol);
    }
    for sample in inbound {
        assert_eq!(sample.lowered_move, 1);
        check(sample.engagement.max_angle_rad, 0.0, angle_tol);
    }
    for (i, sample) in series.samples().iter().enumerate() {
        check(sample.time_s, (i as f64 + 0.5) / 5.0, 1e-12);
    }
    assert_eq!(
        series.max_angle_rad((0, 0)..(0, 1)),
        series.max_angle_rad((0, 0)..(1, 0))
    );
    check(
        series.max_angle_rad((0, 1)..(1, 0)).unwrap(),
        0.0,
        angle_tol,
    );
    assert_eq!(series.max_angle_rad((0, 2)..(1, 0)), None);
    let reversed = (1, 0)..(0, 0);
    assert_eq!(series.max_angle_rad(reversed), None);

    let (after, full) = stock
        .commit_with_engagement(&job, &tools, options, density)
        .unwrap();
    for (compact, full) in series.samples().iter().zip(full) {
        assert_eq!(
            (compact.span, compact.item, compact.lowered_move),
            (full.span, full.item, full.lowered_move)
        );
        assert_eq!(compact.time_s.to_bits(), full.time_s.to_bits());
        assert_eq!(
            compact.engagement,
            EngagementSummary::from(&full.engagement)
        );
    }
    let repeated = after
        .engagement_along(&job, &tools, options, density)
        .unwrap();
    assert!(repeated.samples()[0].time_s > after.time_s());
    for sample in repeated.samples() {
        check(sample.engagement.max_angle_rad, 0.0, angle_tol);
    }
}

#[test]
fn path_query_groups_lowered_chords_and_uses_simultaneous_destinations() {
    let stock = DexelStock::new(blank(-6.0, 1.0), settings(PITCH)).unwrap();
    let tools = table(&[("t", flat(1.0, 2.0))]);
    let start = p(-2.0, 0.0, 5.0);
    let arc_start = p(2.0, 0.0, 5.0);
    let arc_end = p(0.0, 2.0, 5.0);
    let arc =
        Curve3::arc_from_center(arc_start, arc_end, p(0.0, 0.0, 5.0), Unit3::Z, 1e-9).unwrap();
    let feed = Feed::PerMinute(600.0);
    let swing_tip = arc_end + Point3::X;
    let swing_axis = axis(p(0.0, 0.001, 1.0));
    let job = path(
        "air moves",
        "t",
        vec![
            Span::Event(MachineEvent::Dwell { seconds: 0.4 }),
            Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![
                    Move {
                        curve: Curve3::line(start, arc_start).unwrap(),
                        kind: MoveKind::Rapid,
                        feed: Feed::Rapid,
                        tag: Default::default(),
                    },
                    Move {
                        curve: arc,
                        kind: MoveKind::Cut,
                        feed,
                        tag: Default::default(),
                    },
                ],
            },
            Span::Simultaneous {
                samples: [
                    (arc_end, Unit3::Z),
                    (swing_tip, Unit3::Z),
                    (swing_tip, swing_axis),
                ]
                .map(|(tip, axis)| PoseSample {
                    tip,
                    axis,
                    kind: MoveKind::Cut,
                    feed,
                    contact: None,
                    tag: Default::default(),
                })
                .to_vec(),
                rule: InterpRule::TipLinearAxisSlerp,
            },
        ],
    );
    let series = stock
        .engagement_along(&job, &tools, CommitOptions::default(), DENSITY)
        .unwrap();
    for (span, item) in [(0, 0), (1, 0), (2, 0), (2, 3), (usize::MAX, usize::MAX)] {
        assert!(series.samples_for(span, item).is_empty());
    }
    let arc = series.samples_for(1, 1);
    assert!(arc.len() > 1);
    for (i, sample) in arc.iter().enumerate() {
        assert_eq!(sample.lowered_move, i + 1);
        let arc_fraction = (i as f64 + 0.5) / arc.len() as f64;
        check(
            sample.time_s,
            0.4 + 4.0 / 50.0 + (PI / 10.0) * arc_fraction,
            1e-12,
        );
    }
    let [line] = series.samples_for(2, 1) else {
        panic!("expected one simultaneous sample")
    };
    assert_eq!(line.lowered_move, 1 + arc.len());
    check(line.time_s, 0.4 + 4.0 / 50.0 + PI / 10.0 + 0.05, 1e-12);
    let [swing] = series.samples_for(2, 2) else {
        panic!("expected one swing sample")
    };
    assert_eq!(swing.lowered_move, line.lowered_move + 1);
    assert!(swing.time_s > line.time_s);
    assert!(matches!(
        swing.engagement.heading,
        EngagementHeading::Swing { .. }
    ));
    assert_eq!(swing.engagement.ae_mm, None);
    assert_eq!(series.max_angle_rad((1, 1)..(2, 3)), Some(0.0));
}

#[test]
fn invalid_empty_and_over_budget_queries_are_fallible() {
    let stock = DexelStock::new(blank(-6.0, 1.0), settings(PITCH)).unwrap();
    let cutter = flat(2.0, 4.0);
    let profile = cutter.cutter().profile();
    let tools = table(&[("t", cutter.clone())]);
    let options = CommitOptions::default();
    let invalid = EngagementDensity {
        angular_samples: 7,
        ..DENSITY
    };
    let high = EngagementDensity {
        angular_samples: 16384,
        axial_step_mm: 0.01,
        ..DENSITY
    };
    assert!(
        stock
            .engagement_summary_batch(profile, &[], invalid)
            .is_empty()
    );
    let queries = [
        (AT_TIP, Unit3::X),
        (
            Pose {
                tip: p(f64::NAN, 0.0, 0.0),
                ..AT_TIP
            },
            Unit3::X,
        ),
    ];
    let result = stock.engagement_summary_batch(profile, &queries, DENSITY);
    assert!(result[0].is_ok());
    assert!(matches!(result[1], Err(StockError::InvalidInput(_))));
    assert!(
        stock
            .engagement_summary_batch(profile, &queries, invalid)
            .iter()
            .all(|r| matches!(r, Err(StockError::InvalidInput(_))))
    );
    assert!(
        stock
            .engagement_summary_batch(profile, &queries, high)
            .iter()
            .all(|r| matches!(r, Err(StockError::LimitExceeded(_))))
    );

    let empty = path("empty", "t", vec![]);
    assert!(matches!(
        stock.engagement_along(&empty, &tools, options, DENSITY),
        Err(StockError::Toolpath(_))
    ));
    let event = path(
        "event",
        "t",
        vec![Span::Event(MachineEvent::Dwell { seconds: 1.0 })],
    );
    assert!(
        stock
            .engagement_along(&event, &tools, options, DENSITY)
            .unwrap()
            .samples()
            .is_empty()
    );
    let job = path(
        "one move",
        "t",
        vec![lines(Unit3::Z, &[Point3::ZERO, Point3::X])],
    );
    assert!(matches!(
        stock.engagement_along(&job, &tools, options, invalid),
        Err(StockError::InvalidInput(_))
    ));
    let finer = EngagementDensity {
        path_step_mm: Some(f64::MIN_POSITIVE),
        ..DENSITY
    };
    assert!(matches!(
        stock.engagement_along(&job, &tools, options, finer),
        Err(StockError::LimitExceeded(_))
    ));
}
