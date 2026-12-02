use super::*;
use crate::section::{Orientation, Section};

fn rectangle(x: [f64; 2], y: [f64; 2]) -> Vec<Point> {
    vec![[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]]
}

fn level(removable: Vec<Point>) -> Level {
    let stock = rectangle([-8.0, 8.0], [-2.0, 2.0]);
    Level {
        level: 0,
        top: 1.0,
        depth: 0.0,
        tool_radius: 1.0,
        stepover: 0.5,
        max_engagement_rad: 90.0_f64.to_radians(),
        section: Section {
            orientation: Orientation::CcwOuterCwHoles,
            stock_polylines: vec![stock.clone()],
            removable_polylines: vec![removable],
            centre_domain_polylines: vec![stock],
            wall_offset_polylines: Vec::new(),
            protected_polylines: Vec::new(),
            approach_stock_polylines: None,
            edges: Vec::new(),
        },
        before_path: Vec::new(),
    }
}

fn point(x: f64, z: f64, kind: MoveKind) -> PathPoint {
    PathPoint {
        x,
        y: 0.0,
        z_chart_depth: z,
        kind,
    }
}

#[test]
fn tangent_cutter_does_not_gouge() {
    let outer = rectangle([-5.0, 5.0], [-5.0, 5.0]);
    let mut hole = rectangle([-2.0, 2.0], [-2.0, 2.0]);
    hole.reverse();
    let loops = vec![outer, hole];
    let edges: Vec<_> = segments(&loops).collect();
    assert!(!overlaps_protected(&edges, [6.0, 0.0], 1.0));
    assert!(overlaps_protected(&edges, [5.99, 0.0], 1.0));
    assert!(!overlaps_protected(&edges, [1.0, 0.0], 1.0));
    assert!(overlaps_protected(&edges, [1.01, 0.0], 1.0));
    assert!(overlaps_protected(&edges, [3.5, 0.0], 1.0));
}

#[test]
fn analytic_recent_stamps_preserve_full_slot_and_travel_side() {
    let path = [
        point(-4.0, 0.0, MoveKind::Cut),
        point(4.0, 0.0, MoveKind::Cut),
    ];
    let slot = evaluate(&level(rectangle([-8.0, 8.0], [-2.0, 2.0])), &path)
        .unwrap()
        .metrics;
    assert!(slot.engagement_p50_deg >= 176.0, "{slot:?}");
    let left = evaluate(&level(rectangle([-8.0, 8.0], [0.0, 2.0])), &path)
        .unwrap()
        .metrics;
    assert!((left.engagement_p50_deg - 90.0).abs() <= 2.0, "{left:?}");
    assert_eq!(left.counter_flow_fraction, 1.0);
    let right = evaluate(&level(rectangle([-8.0, 8.0], [-2.0, 0.0])), &path)
        .unwrap()
        .metrics;
    assert!((right.engagement_p50_deg - 90.0).abs() <= 2.0, "{right:?}");
    assert_eq!(right.counter_flow_fraction, 0.0);
}

#[test]
fn a_short_planar_link_preserves_reversal_history_and_a_lift_breaks_it() {
    let level = level(rectangle([-8.0, 8.0], [-2.0, 2.0]));
    let joined = [
        point(-4.0, 0.0, MoveKind::Cut),
        point(0.0, 0.0, MoveKind::Cut),
        point(0.5, 0.0, MoveKind::Link),
        point(-3.0, 0.0, MoveKind::Cut),
    ];
    let m = evaluate(&level, &joined).unwrap().metrics;
    assert_eq!(m.pass_count, 2);
    assert_eq!(m.in_cut_reversals, 1);
    assert_eq!(m.station_returns, 1);
    assert!(m.station_return_s > m.link_s);
    let doubled = [
        joined[0],
        joined[1],
        point(-0.5, 0.0, MoveKind::Cut),
        point(0.0, 0.0, MoveKind::Cut),
    ];
    let m = evaluate(&level, &doubled).unwrap().metrics;
    assert_eq!(m.in_cut_reversals, 2);
    let lifted = [
        joined[0],
        joined[1],
        point(0.0, 1.0, MoveKind::Retract),
        point(0.5, 1.0, MoveKind::Rapid),
        point(0.5, 0.0, MoveKind::Plunge),
        joined[3],
    ];
    let m = evaluate(&level, &lifted).unwrap().metrics;
    assert_eq!(m.in_cut_reversals, 0);
    assert_eq!(m.station_returns, 0);
    assert_eq!(m.lifts, 1);
}

#[test]
fn low_load_distinguishes_wall_contour_and_clear_lead() {
    let level = level(rectangle([-8.0, 8.0], [-2.0, -1.8]));
    let path = [
        point(-6.0, 0.0, MoveKind::Lead),
        point(-4.0, 0.0, MoveKind::Lead),
        point(0.0, 0.0, MoveKind::Cut),
        point(4.0, 0.0, MoveKind::WallContour),
    ];
    let (after, checks) = evaluate_after(&level, &path, &[], 0.0).unwrap();
    assert!((after.metrics.low_load_cut_mm - 4.0).abs() < EPS);
    assert_eq!(after.metrics.wall_contour_mm, 4.0);
    assert_eq!(after.metrics.cut_mm, 8.0);
    assert_eq!(after.metrics.link_mm, 2.0);
    assert_eq!(after.metrics.pass_count, 1);
    assert_eq!(checks.uncleared_link_chords, 0);
}

#[test]
fn entries_keep_their_travel_and_floor_load_outside_lateral_statistics() {
    let level = level(rectangle([0.0, 8.0], [-2.0, 2.0]));
    let path = [
        point(0.0, 1.0, MoveKind::Rapid),
        point(0.0, 0.0, MoveKind::Plunge),
        // The dump uses Ramp for the floor orbit as well as the descent.
        point(4.0, 0.0, MoveKind::Ramp),
        point(4.0, 1.0, MoveKind::Retract),
        point(-7.0, 1.0, MoveKind::Rapid),
        point(-7.0, 0.0, MoveKind::Plunge),
        point(-4.0, 0.0, MoveKind::Cut),
    ];
    let before = evaluate(&level, &path).unwrap();
    let (after, checks) = evaluate_after(&level, &path, &[], 0.0).unwrap();
    for m in [before.metrics, after.metrics] {
        assert_eq!(m.entry_mm, 6.0);
        assert!(m.entry_max_deg >= 176.0, "{m:?}");
        assert_eq!(m.cut_mm, 7.0);
        assert_eq!(m.lateral_cut_mm, 3.0);
        assert_eq!(m.engagement_p50_deg, 0.0);
        assert_eq!(m.engagement_p95_deg, 0.0);
        assert_eq!(m.engagement_max_deg, 0.0);
        assert_eq!(m.under_half_aim_fraction, 1.0);
        assert_eq!(m.low_load_cut_mm, 3.0);
        assert_eq!(m.low_load_cut_fraction, 1.0);
        assert!((m.est_cycle_s - path_seconds(&path)).abs() < EPS);
    }
    assert_eq!(checks.over_normal_unrecorded_mm, 0.0);
    assert_eq!(checks.non_climb_mm, 0.0);
    let total = totals(&[before, after]);
    assert_eq!(total.entry_mm, 12.0);
    assert!(total.entry_max_deg >= 176.0);
    assert_eq!(total.low_load_cut_fraction, 1.0);
}

#[test]
fn independent_replay_flags_a_link_inside_the_clearance_margin() {
    let level = level(rectangle([-2.0, 2.0], [1.02, 1.04]));
    let path = [
        point(-4.0, 0.0, MoveKind::Link),
        point(4.0, 0.0, MoveKind::Link),
    ];
    let (_, checks) = evaluate_after(&level, &path, &[], 0.0).unwrap();
    assert_eq!(checks.uncleared_link_chords, 1);
    assert_eq!(checks.illegal_centre_chords, 0);
    assert_eq!(checks.protected_overlap_chords, 0);
}

#[test]
fn enclosed_residue_uses_protected_holes_and_the_reachable_mask() {
    let mut level = level(rectangle([-8.0, 8.0], [-2.0, 2.0]));
    let mut pocket = rectangle([1.0, 3.0], [-0.8, 0.8]);
    pocket.reverse();
    level.section.protected_polylines = vec![rectangle([-5.0, 5.0], [-1.9, 1.9]), pocket];
    let m = evaluate(&level, &[]).unwrap().metrics;
    assert!((2.8..3.2).contains(&m.enclosed_reachable_residue_mm2));
    assert!(m.reachable_residue_mm2 > 20.0);
}

#[test]
fn independent_replay_checks_the_finishing_record_and_budget() {
    let mut level = level(rectangle([-8.0, 8.0], [-2.0, 0.0]));
    level.max_engagement_rad = 80.0_f64.to_radians();
    let path = [
        point(-4.0, 0.0, MoveKind::Cut),
        point(4.0, 0.0, MoveKind::Cut),
    ];
    let (_, checks) = evaluate_after(&level, &path, &[], 0.0).unwrap();
    assert!(checks.over_normal_unrecorded_mm > 0.0);
    assert_eq!(checks.over_finishing_limit_mm, 0.0);

    let stretch = FinishStretch {
        from: path[0].xy(),
        to: path[1].xy(),
        length_mm: 8.0,
    };
    let (_, checks) = evaluate_after(&level, &path, &[stretch], 8.0).unwrap();
    assert_eq!(checks.unmatched_finish_stretches, 0);
    assert_eq!(checks.over_normal_unrecorded_mm, 0.0);
    assert!(!checks.finish_budget_ok);
}
