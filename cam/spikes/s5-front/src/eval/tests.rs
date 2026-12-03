use super::*;
use crate::section::{Edge, EdgeKind, Orientation, Section};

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
        toolpath_tolerance_mm: None,
        section: Section {
            orientation: Orientation::CcwOuterCwHoles,
            protected_geometry: None,
            wall_geometry: None,
            domain_geometry: None,
            stock_polylines: vec![stock.clone()],
            removable_polylines: vec![removable],
            centre_domain_polylines: vec![stock],
            wall_offset_polylines: Vec::new(),
            protected_polylines: Vec::new(),
            approach_stock_polylines: None,
            local_refinement: false,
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
fn wall_skin_measures_contiguous_stock_and_excludes_unreachable_walls() {
    let mut level = level(rectangle([-8.0, 8.0], [0.0, 2.0]));
    level.section.protected_polylines = vec![rectangle([-8.0, 8.0], [-2.0, 0.0])];
    level.section.centre_domain_polylines = vec![rectangle([-8.0, -1.0], [1.0, 3.0])];
    level.section.edges = vec![
        Edge {
            kind: EdgeKind::Closed,
            points: vec![[-6.0, 0.0], [-2.0, 0.0]],
        },
        Edge {
            kind: EdgeKind::Closed,
            points: vec![[6.0, 0.0], [2.0, 0.0]],
        },
        Edge {
            kind: EdgeKind::Open,
            points: vec![[8.0, 0.0], [8.0, 2.0]],
        },
    ];
    let measure = |centre_y| {
        let path = [-7.0, -1.0].map(|x| PathPoint {
            y: centre_y,
            ..point(x, 0.0, MoveKind::Cut)
        });
        let gates = ResidueGates {
            stock_to_leave_mm: Some(0.3),
        };
        let evaluation = evaluate_with_residue_gates(&level, &path, Some(gates)).unwrap();
        serde_json::to_value(evaluation.wall_skin.unwrap()).unwrap()
    };
    let raised = measure(1.4);
    let tangent = measure(1.0);
    assert!((raised["p50_mm"].as_f64().unwrap() - 0.7).abs() < 1.0 / 64.0);
    assert!((raised["p95_mm"].as_f64().unwrap() - 0.7).abs() < 1.0 / 64.0);
    assert!((raised["max_mm"].as_f64().unwrap() - 0.7).abs() < 1.0 / 64.0);
    assert_eq!(raised["tolerance_mm"], 0.05);
    assert_eq!(raised["over_tolerance_mm"], 4.0);
    assert_eq!(raised["reachable_mm"], 4.0);
    assert_eq!(raised["unreachable_mm"], 4.0);
    assert_eq!(tangent["p50_mm"], 0.3);
    assert_eq!(tangent["over_tolerance_mm"], 0.0);
}

#[test]
fn refinement_residue_is_scoped_to_cutter_reach() {
    let mut level = level(rectangle([-8.0, 8.0], [-2.0, 2.0]));
    level.section.centre_domain_polylines = vec![rectangle([-1.0, 1.0], [-1.0, 1.0])];
    let full = evaluate(&level, &[]).unwrap().metrics;
    assert_eq!(full.total_residue_mm2, 64.0);
    level.section.local_refinement = true;
    let local = evaluate(&level, &[]).unwrap().metrics;
    assert_eq!(local.total_residue_mm2, full.reachable_residue_mm2);
    assert_eq!(local.total_residue_mm2, local.reachable_residue_mm2);
    assert!((local.total_residue_mm2 - (12.0 + std::f64::consts::PI)).abs() < 0.02);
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
fn tentative_floor_chords_match_section_verification_in_rotated_and_mirrored_frames() {
    use angular::{AngularRefusal, AngularReplay};

    for mirror in [false, true] {
        let (sin, cos) = 0.61_f64.sin_cos();
        let transform = |[x, mut y]: Point| {
            if mirror {
                y = -y;
            }
            [12.1 + cos * x - sin * y, 7.3 + sin * x + cos * y]
        };
        let mut level = level(rectangle([-8.0, 8.0], [-2.0, 0.0]));
        level.max_engagement_rad = 40.0_f64.to_radians();
        for ring in level
            .section
            .stock_polylines
            .iter_mut()
            .chain(&mut level.section.removable_polylines)
            .chain(&mut level.section.centre_domain_polylines)
        {
            for point in ring.iter_mut() {
                *point = transform(*point);
            }
            if mirror {
                ring[1..].reverse();
            }
        }
        let p = |x, y, z, kind| {
            let [x, y] = transform([x, y]);
            PathPoint {
                x,
                y,
                z_chart_depth: z,
                kind,
            }
        };
        let path = [
            p(-7.0, 0.85, 1.0, MoveKind::Rapid),
            p(-7.0, 0.85, 0.0, MoveKind::Plunge),
            p(-5.5, 0.85, 0.0, MoveKind::Cut),
            p(-2.5, 0.70, 1.0, MoveKind::Rapid),
            p(-2.0, 0.70, 0.0, MoveKind::Ramp),
            p(-0.5, 0.70, 0.0, MoveKind::Cut),
            p(6.0, 0.85, 1.0, MoveKind::Rapid),
            p(6.0, 0.85, 0.0, MoveKind::Plunge),
            p(4.5, 0.85, 0.0, MoveKind::Cut),
        ];
        let mut replay = AngularReplay::new(&level, &path).unwrap();
        let checks: Vec<_> = (1..=path.len())
            .map(|end| evaluate_after(&level, &path[..end], &[], 0.0).unwrap().1)
            .collect();
        let mut accepted = 0;
        let mut refused = 0;
        for (i, pair) in path.windows(2).enumerate() {
            let [a, b] = [pair[0], pair[1]];
            if b.kind == MoveKind::Cut {
                let [before, after] = [&checks[i], &checks[i + 1]];
                let result = replay.certify(a.xy(), b.xy(), false);
                let direction = after.non_climb_mm - before.non_climb_mm > EPS;
                let load = after.over_normal_unrecorded_mm - before.over_normal_unrecorded_mm > EPS;
                let actual = if direction && load {
                    result.is_err()
                } else if direction {
                    matches!(result, Err(AngularRefusal::Direction { .. }))
                } else if load {
                    matches!(result, Err(AngularRefusal::Load { .. }))
                } else {
                    result.is_ok()
                };
                assert!(actual, "{mirror} {i} {direction} {load} {result:?}");
                accepted += usize::from(!direction && !load);
                refused += usize::from(direction || load);
            }
            replay.stamp(a, b).unwrap();
        }
        assert!(accepted > 0 && refused > 0, "{mirror} {accepted} {refused}");
    }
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
fn a_constant_sense_coil_is_a_tight_turn_and_its_entry_part_is_reported_separately() {
    let level = level(rectangle([-8.0, 8.0], [-2.0, 2.0]));
    let arc: Vec<_> = (0..=18)
        .map(|i| {
            let angle = (i as f64 * 10.0).to_radians();
            PathPoint {
                x: 0.45 * angle.cos(),
                y: 0.45 * angle.sin(),
                ..point(0.0, 0.0, MoveKind::Cut)
            }
        })
        .collect();
    let ordinary = evaluate(&level, &arc).unwrap().metrics;
    assert_eq!(ordinary.in_cut_reversals, 0);
    assert_eq!(ordinary.tight_turns, 1);
    assert_eq!(ordinary.entry_spirals, 0);

    let entry = [
        point(0.0, 0.0, MoveKind::Ramp),
        PathPoint {
            kind: MoveKind::Ramp,
            ..arc[0]
        },
    ];
    let from_entry = evaluate(
        &level,
        &entry
            .into_iter()
            .chain(arc.into_iter().skip(1))
            .collect::<Vec<_>>(),
    )
    .unwrap()
    .metrics;
    assert_eq!(from_entry.in_cut_reversals, 0);
    assert_eq!(from_entry.tight_turns, 0);
    assert_eq!(from_entry.entry_spirals, 1);
}

#[test]
fn a_heading_change_with_both_turning_senses_still_reverses() {
    let mut reversal = Reversals::new(2.0);
    for degrees in [0.0_f64, -20.0, 0.0, 20.0, 40.0, 60.0, 80.0, 100.0, 120.0] {
        let (sin, cos) = degrees.to_radians().sin_cos();
        reversal.start_chord([cos, sin], 0.1);
        assert!(!reversal.cut([cos, sin], 0.1));
    }
    for degrees in [140.0_f64, 160.0] {
        let (sin, cos) = degrees.to_radians().sin_cos();
        reversal.start_chord([cos, sin], 0.1);
        assert_eq!(reversal.cut([cos, sin], 0.1), degrees > 148.0);
    }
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
    let level = level(rectangle([-2.0, 2.0], [1.001, 1.04]));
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
fn replay_admits_only_the_dumped_wall_within_the_declared_band() {
    let mut level = level(rectangle([-8.0, 8.0], [-2.0, 0.0]));
    let section = &mut level.section;
    section.protected_polylines = vec![rectangle([-5.0, 5.0], [0.998, 2.0])];
    section.wall_offset_polylines = vec![rectangle([-5.0, 5.0], [0.0, 2.0])];
    section.centre_domain_polylines = vec![rectangle([-8.0, 8.0], [-2.0, -0.0004])];
    section.protected_geometry = Some(crate::section::RegionApproximation {
        approximation: crate::section::Approximation {
            chord_error_mm: 0.0014,
            quantization_grid_mm: 0.001,
        },
    });
    section.wall_geometry = Some(crate::section::RegionApproximation {
        approximation: crate::section::Approximation {
            chord_error_mm: 0.0009,
            quantization_grid_mm: 0.001,
        },
    });

    for (y, expected) in [(0.0, 0), (0.0002, 1)] {
        let mut path = [
            point(-2.0, 0.0, MoveKind::WallContour),
            point(2.0, 0.0, MoveKind::WallContour),
        ];
        path.iter_mut().for_each(|p| p.y = y);
        let (_, checks) = evaluate_after(&level, &path, &[], 0.0).unwrap();
        assert_eq!(checks.illegal_centre_chords, expected);
        assert_eq!(checks.protected_overlap_chords, expected);
    }

    level.section.centre_domain_polylines = vec![rectangle([-8.0, 8.0], [-2.0, 0.0])];
    let mut approach = [
        point(-2.0, 0.0, MoveKind::Cut),
        point(2.0, 0.0, MoveKind::Cut),
    ];
    approach[0].y = -0.01;
    let (_, checks) = evaluate_after(&level, &approach, &[], 0.0).unwrap();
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

#[test]
fn tangent_tool_radius_lead_joins_its_pass_for_tiny_move_detection() {
    let level = level(rectangle([-8.0, -7.5], [-2.0, -1.8]));
    let mut path: Vec<_> = (0..=12)
        .map(|index| {
            let theta = (12 - index) as f64 * std::f64::consts::FRAC_PI_2 / 12.0;
            PathPoint {
                x: -theta.sin(),
                y: 1.0 - theta.cos(),
                z_chart_depth: 0.0,
                kind: MoveKind::Lead,
            }
        })
        .collect();
    path.push(point(7.0, 0.0, MoveKind::Cut));
    let evaluation = evaluate(&level, &path).unwrap();
    let measured = evaluation.orderliness;
    assert_eq!(measured.lead_count, 1);
    assert!(measured.non_tangent_leads.is_empty());
    assert!(measured.inconsistent_leads.is_empty());
    assert!(measured.tiny_moves.is_empty());
    assert_eq!(measured.fed_air.len(), 1);
    assert!(measured.fed_air_share > 0.99);
}

#[test]
fn sharp_fed_air_stub_is_detected_even_where_legacy_passes_look_long() {
    let level = level(rectangle([-8.0, -7.5], [-2.0, -1.8]));
    let path = [
        point(-6.0, 0.0, MoveKind::Cut),
        point(2.0, 0.0, MoveKind::Cut),
        PathPoint {
            y: 1.0,
            ..point(2.0, 0.0, MoveKind::Link)
        },
        point(2.0, 1.0, MoveKind::Retract),
    ];
    let evaluation = evaluate(&level, &path).unwrap();
    assert_eq!(evaluation.metrics.short_passes, 0);
    assert_eq!(evaluation.orderliness.tiny_moves.len(), 1);
    assert!((evaluation.orderliness.tiny_moves_mm - 1.0).abs() < EPS);
    assert!((evaluation.orderliness.fed_air_mm - 9.0).abs() < EPS);
}

#[test]
fn antiparallel_passes_are_spatial_neighbours_but_fail_directed_parallelism() {
    let level = level(rectangle([-8.0, 8.0], [-2.0, 2.0]));
    let path = [
        point(-4.0, 0.0, MoveKind::Cut),
        point(4.0, 0.0, MoveKind::Cut),
        point(4.0, 1.0, MoveKind::Retract),
        PathPoint {
            y: 0.5,
            ..point(4.0, 1.0, MoveKind::Rapid)
        },
        PathPoint {
            y: 0.5,
            ..point(4.0, 0.0, MoveKind::Plunge)
        },
        PathPoint {
            y: 0.5,
            ..point(-4.0, 0.0, MoveKind::Cut)
        },
    ];
    let evaluation = evaluate(&level, &path).unwrap();
    let measured = evaluation.orderliness;
    assert_eq!(measured.neighbour_p95_deg, Some(180.0));
    assert_eq!(measured.neighbour_p95_mod_180_deg, Some(0.0));
    assert_eq!(measured.monotonicity, Some(1.0));
    assert_eq!(measured.worst_spacing_cv, Some(0.0));
    assert_eq!(measured.neighbour_chords, 2);
}

#[test]
fn tagged_stay_down_intervals_share_a_pass_but_keep_separate_fed_diagnostics() {
    use crate::section::PassFamily;

    let level = level(rectangle([-8.0, -7.5], [-2.0, -1.8]));
    let path = [
        point(-6.0, 0.0, MoveKind::Cut),
        point(-2.0, 0.0, MoveKind::Cut),
        point(2.0, 0.0, MoveKind::Rapid),
        point(6.0, 0.0, MoveKind::Cut),
    ];
    let tags = [PassTag {
        first_chord: 1,
        last_chord: 3,
        family: PassFamily::OffsetRing,
    }];
    let (evaluation, checks) =
        evaluate_tagged_after(&level, &path, &[], 0.0, &tags, &[], &[]).unwrap();
    assert!(checks.passed());
    assert_eq!(evaluation.metrics.pass_count, 2);
    assert_eq!(evaluation.metrics.lifts, 0);
    assert_eq!(evaluation.orderliness.passes.len(), 1);
    assert_eq!(evaluation.orderliness.untagged_passes, 0);
    assert_eq!(evaluation.orderliness.tiny_move_count, 2);
}

#[test]
fn crossings_are_gated_only_between_passes_in_the_same_family() {
    use crate::section::PassFamily::{LeftoverArc, OffsetRing};

    let level = level(rectangle([-8.0, 8.0], [-2.0, 2.0]));
    let depth = level.depth;
    let motions = timed(&[
        point(-2.0, depth, MoveKind::Cut),
        point(2.0, depth, MoveKind::Cut),
        PathPoint {
            y: -2.0,
            ..point(0.0, depth, MoveKind::Rapid)
        },
        PathPoint {
            y: 2.0,
            ..point(0.0, depth, MoveKind::Cut)
        },
    ]);
    let active = Some(orderliness::FedChord {
        start: 0.0,
        end: 1.0,
        low_mm: 0.0,
        radial_width: 0.5,
    });
    let lead = LeadTag {
        first_chord: 3,
        last_chord: 3,
    };
    for (family, lead_tags, same, between, with_lead) in [
        (OffsetRing, &[][..], 1, 0, 0),
        (LeftoverArc, &[][..], 0, 1, 0),
        (OffsetRing, std::slice::from_ref(&lead), 0, 0, 1),
    ] {
        let tags = [
            PassTag {
                first_chord: 1,
                last_chord: 1,
                family: OffsetRing,
            },
            PassTag {
                first_chord: 3,
                last_chord: 3,
                family,
            },
        ];
        let details = orderliness::measure(
            &level,
            &motions,
            &[active, None, active],
            &tags,
            lead_tags,
            &[],
            &mut [&motions[0], &motions[2]],
            true,
        )
        .unwrap();
        assert_eq!(details.cut_crossings, 1);
        assert!(!details.gate_misses.contains(&"cut crossings"));
        assert_eq!(
            details.gate_misses.contains(&"same-family cut crossings"),
            same > 0
        );
        let json = serde_json::to_value(details).unwrap();
        assert_eq!(json["same_family_cut_crossings"], same);
        assert_eq!(json["between_family_cut_crossings"], between);
        assert_eq!(json["lead_crossing_pairs"], with_lead);
    }
}

#[test]
fn disconnected_rest_stock_is_grouped_separately_inside_one_centre_island() {
    let left = rectangle([-8.0, -4.0], [-2.0, 2.0]);
    let right = rectangle([4.0, 8.0], [-2.0, 2.0]);
    let mut level = level(left.clone());
    level.section.removable_polylines = vec![left, right];
    let path = [
        point(-8.0, 0.0, MoveKind::Cut),
        point(-4.0, 0.0, MoveKind::Cut),
        point(-4.0, 1.0, MoveKind::Retract),
        point(4.0, 1.0, MoveKind::Rapid),
        point(4.0, 0.0, MoveKind::Plunge),
        point(8.0, 0.0, MoveKind::Cut),
    ];
    let evaluation = evaluate(&level, &path).unwrap();
    assert_eq!(evaluation.orderliness.passes.len(), 2);
    assert_eq!(evaluation.orderliness.regions.len(), 2);
    assert_eq!(evaluation.orderliness.consecutive_pairs, 0);
}

#[test]
fn evaluator_agrees_on_a_fixed_path_and_its_four_twins() {
    use crate::section::PassFamily::{LeftoverArc, OffsetRing};
    use serde_json::{Value, to_value};

    // Stock on one side of a long chord tests handedness as well as load.
    let mut level = level(rectangle([-7.0, 7.0], [-4.0, 3.0]));
    level.section.stock_polylines = vec![rectangle([-8.0, 8.0], [-5.0, 5.0])];
    level.section.centre_domain_polylines = level.section.stock_polylines.clone();
    level.section.protected_polylines = vec![rectangle([6.0, 7.0], [3.0, 4.0])];
    let pose = |x, y, z, kind| PathPoint {
        x,
        y,
        z_chart_depth: z,
        kind,
    };
    use MoveKind::{Cut, Link, Plunge, Rapid, Retract};
    let path = [
        pose(-5.0, -3.0, 0.0, Cut),
        pose(4.0, 3.0, 0.0, Cut),
        pose(4.0, 3.0, 1.0, Retract),
        pose(4.0, -3.0, 1.0, Rapid),
        pose(4.0, -3.0, 0.0, Plunge),
        pose(-5.0, 3.0, 0.0, Cut),
        pose(-4.0, 2.8, 0.0, Cut),
        pose(-4.0, 2.8, 1.0, Retract),
        pose(-0.8, -0.2, 1.0, Rapid),
        pose(-0.8, -0.2, 0.0, Plunge),
        pose(-0.2, 0.2, 0.0, Link),
        pose(0.2, 0.2, 0.0, Link),
    ];
    let tags = [
        PassTag {
            first_chord: 1,
            last_chord: 1,
            family: OffsetRing,
        },
        PassTag {
            first_chord: 5,
            last_chord: 6,
            family: LeftoverArc,
        },
    ];
    let (reference, verification) =
        evaluate_tagged_after(&level, &path, &[], 0.0, &tags, &[], &[]).unwrap();
    let residue = coupon_reach::measure(&level, &path).unwrap();
    assert!(reference.metrics.cut_crossings > 0);
    assert!(reference.metrics.clear_transit_cut_crossings > 0);
    assert!(reference.metrics.in_cut_reversals > 0);
    assert!(!reference.orderliness.heading_jumps.is_empty());
    assert!(!reference.orderliness.tiny_moves.is_empty());
    assert!(reference.orderliness.fed_air_share > 0.0);
    assert!(reference.metrics.engagement_p95_deg > 0.0);
    assert!(reference.metrics.reachable_residue_mm2 > 0.0);
    assert!(
        !reference
            .orderliness
            .gate_misses
            .contains(&"same-family cut crossings")
    );
    let mut same_family = tags.clone();
    same_family[1].family = tags[0].family;

    // Compare all scalar fields, counts, and gates. Lengths and areas are
    // converted to base units. World-coordinate witnesses and physical-time
    // estimates have their own units. A literal mirror swaps milling sides.
    fn equivalent(a: &Value, b: &Value, field: &str, scale: f64, mirror: bool) {
        if matches!(field, "at" | "start")
            || field.starts_with("first_") && field.ends_with("_at")
            || field.ends_with("_s")
            || mirror && matches!(field, "counter_flow_fraction" | "non_climb_mm")
        {
            return;
        }
        match (a, b) {
            (Value::Object(a), Value::Object(b)) => {
                assert_eq!(a.len(), b.len(), "{field}");
                for (key, value) in a {
                    equivalent(value, &b[key], key, scale, mirror);
                }
            }
            (Value::Array(a), Value::Array(b)) => {
                assert_eq!(a.len(), b.len(), "{field}");
                for (a, b) in a.iter().zip(b) {
                    equivalent(a, b, field, scale, mirror);
                }
            }
            (Value::Number(a), Value::Number(b)) if a.is_f64() => {
                let factor = if field.ends_with("_mm2") {
                    scale * scale
                } else if field.ends_with("_deg_per_mm") {
                    1.0 / scale
                } else if field.ends_with("_mm") {
                    scale
                } else {
                    1.0
                };
                let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap() / factor);
                assert!((a - b).abs() <= 1e-9, "{field}: {a} vs {b}");
            }
            _ => assert_eq!(a, b, "{field}"),
        }
    }

    let (sin, cos) = 37.0_f64.to_radians().sin_cos();
    let rotate = |[x, y]: Point| [cos * x - sin * y, sin * x + cos * y];
    for (transform, scale, mirror) in [
        (&rotate as &dyn Fn(Point) -> Point, 1.0, false),
        (&|[x, y]| [x + 0.37, y - 1.13], 1.0, false),
        (&|[x, y]| [-x, y], 1.0, true),
        (&|[x, y]| [2.0 * x, 2.0 * y], 2.0, false),
    ] {
        let mut twin = level.clone();
        twin.top *= scale;
        twin.depth *= scale;
        twin.tool_radius *= scale;
        twin.stepover *= scale;
        for ring in [
            &mut twin.section.stock_polylines,
            &mut twin.section.removable_polylines,
            &mut twin.section.centre_domain_polylines,
            &mut twin.section.protected_polylines,
        ]
        .into_iter()
        .flatten()
        {
            ring.iter_mut().for_each(|p| *p = transform(*p));
            if mirror {
                ring[1..].reverse();
            }
        }
        let path = path.map(|p| {
            let [x, y] = transform(p.xy());
            pose(x, y, p.z_chart_depth * scale, p.kind)
        });
        let (evaluation, checks) =
            evaluate_tagged_after(&twin, &path, &[], 0.0, &tags, &[], &[]).unwrap();
        let reach = coupon_reach::measure(&twin, &path).unwrap();
        for (a, b) in [
            (to_value(reference.metrics), to_value(evaluation.metrics)),
            (
                to_value(&reference.orderliness),
                to_value(&evaluation.orderliness),
            ),
            (to_value(&verification), to_value(&checks)),
            (
                to_value(verification.rapid_checks),
                to_value(checks.rapid_checks),
            ),
            (to_value(&residue), to_value(&reach)),
        ] {
            equivalent(&a.unwrap(), &b.unwrap(), "", scale, mirror);
        }
        let (evaluation, _) =
            evaluate_tagged_after(&twin, &path, &[], 0.0, &same_family, &[], &[]).unwrap();
        assert!(
            evaluation
                .orderliness
                .gate_misses
                .contains(&"same-family cut crossings")
        );
        if mirror {
            assert_ne!(verification.non_climb_mm, checks.non_climb_mm);
        }
    }
}
