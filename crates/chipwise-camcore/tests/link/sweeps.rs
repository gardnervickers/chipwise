use super::*;
use chipwise_camcore::{
    link::{Between, LiftProfile, LinkKind, OrderingMode},
    pattern::DirectionHint,
};

#[test]
fn long_changing_axis_cut_checks_the_entire_shank_sweep_including_late_obstructions() {
    let mill = fluted(0.6, 0.5, 0.6);
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds([1., -1., -0.5], [5., 1., 0.38])),
        BUDGET.total(),
    )
    .unwrap();
    let mut policy = entry_options(Vec::new());
    policy.stock.linking = StockLinking::Incoming;
    policy.stock.local_clearance = true;
    // A long pass rocks the cutter across the feed direction. Even at
    // maximum tilt the bottom of its shank is above z=0.42.
    // Choose a count that also places partition boundaries inside chords.
    let chords = 4100;
    let mut row = Row::new(
        (0..=chords).map(|i| END * (i as f64 / chords as f64)),
        Unit3::Z,
    );
    for (i, sample) in row.0.iter_mut().enumerate() {
        let tilt = [0., 0.2, 0., -0.2][i % 4];
        sample.axis = Unit3::new(Vec3::Z + tilt * Vec3::Y).unwrap();
    }
    let poses = row
        .0
        .iter()
        .map(|s| chipwise_contact::ToolPose {
            tip: s.tip,
            axis: s.axis,
        })
        .collect::<Vec<_>>();
    let sweep = chipwise_contact::PolylineMove::new(&poses, &mill).unwrap();
    assert!(!chipwise_stockview::swept_stock_clear(
        &stock, &sweep, &mill, true, 0.
    ));
    let link = |row: &Row| {
        linked_pattern(
            &mill,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            policy.clone(),
            None,
            row,
        )
    };
    let (path, report) = link(&row).unwrap();
    assert_eq!(report.pieces.len(), 1);
    assert!(report.omitted.is_empty());
    let cutting = path.spans.iter().flat_map(|s| match s {
        Span::Simultaneous { samples, .. } => samples.windows(2),
        _ => [].windows(2),
    });
    let poses = |pair: &[PoseSample]| [(pair[0].tip, pair[0].axis), (pair[1].tip, pair[1].axis)];
    assert!(cutting.map(poses).eq(row.0.windows(2).map(poses)));
    // Past three quarters of the way through, sink the vertical shank
    // into the stock without moving the entry, midpoint, or exit.
    row.0[3200].tip.z = -0.3;
    let error = link(&row).unwrap_err();
    assert_eq!(error.link_refusal, Some(LinkRefusal::CutStockClearance));
}

#[test]
fn stay_down_caps_fixed_and_changing_axis_tip_travel() {
    let mill = tool(CutterShape::Ball { diameter: 0.8 });
    for (axis, lifted) in [
        (Unit3::Z, LinkKind::MinimumLift),
        (
            Unit3::new(Vec3::Z + 0.1 * Vec3::Y).unwrap(),
            LinkKind::FullRetract,
        ),
    ] {
        for (gap, cap, retract, expected) in [
            (0.0, 0.0, false, LinkKind::Direct),
            (1.0, 1.0, false, LinkKind::Direct),
            (1.0, 1.0f64.next_down(), false, lifted),
            (1.0, 1.0, true, LinkKind::FullRetract),
        ] {
            let start = END + gap * Vec3::Y;
            let rows = Rows(vec![
                Row::new([START, END], Unit3::Z),
                Row::new([start, start + Vec3::X], axis),
            ]);
            let mut policy = LinkOptions::default();
            policy.transfers.between = Between::StayLow;
            policy.transfers.max_stay_down_distance = Some(cap);
            policy.transfers.full_retract_between_pieces = retract;
            let (_, report) =
                linked_pattern(&mill, None, &[], DQuat::IDENTITY, policy, None, &rows).unwrap();
            assert_eq!(
                report.pieces[1].incoming, expected,
                "{axis:?} {cap} {retract}"
            );
        }
    }
}

#[test]
fn a_spline_can_exceed_the_cap_when_its_chord_fits() {
    let mill = tool(CutterShape::Ball { diameter: 0.8 });
    let start = END + Vec3::X + Vec3::Y;
    let rows = Rows(vec![
        Row::new([START, END], Unit3::Z),
        Row::new([start, start + Vec3::Y], Unit3::Z),
    ]);
    let chord = END.distance(start);
    let tight = chord + 0.005;
    let roomy = 1.8;
    for (cap, expected) in [(roomy, LinkKind::StayDown), (tight, LinkKind::Direct)] {
        let mut policy = LinkOptions::default();
        policy.transfers.between = Between::StayLow;
        policy.transfers.max_stay_down_distance = Some(cap);
        policy.transfers.spline_stay_down = true;
        let (path, report) =
            linked_pattern(&mill, None, &[], DQuat::IDENTITY, policy, None, &rows).unwrap();
        assert_eq!(report.pieces[1].incoming, expected, "cap {cap}");
        if cap == roomy {
            let curve = path
                .spans
                .iter()
                .find_map(|span| match span {
                    Span::Spline { curve, .. } => Some(curve),
                    _ => None,
                })
                .expect("room for a tangent spline");
            // The two chords give an independent lower bound on true travel.
            let mid = curve.point(0.5);
            assert!(chord < tight && END.distance(mid) + mid.distance(start) > tight);
        }
    }
}

#[test]
fn small_lift_profiles_count_their_detour_without_capping_minimum_lift() {
    let mill = tool(CutterShape::Ball { diameter: 0.8 });
    let start = END + Vec3::Y;
    let rows = Rows(vec![
        Row::new([START, END], Unit3::Z),
        Row::new([start, start + Vec3::X], Unit3::Z),
    ]);
    for (profile, length) in [
        (LiftProfile::LiftLineDrop, 2.0),
        (LiftProfile::Arc, std::f64::consts::FRAC_PI_2),
    ] {
        for (cap, expected) in [
            (length, LinkKind::StayDown),
            (length - 0.001, LinkKind::MinimumLift),
        ] {
            let mut policy = LinkOptions::default();
            policy.transfers.between = Between::StayLow;
            policy.transfers.max_stay_down_distance = Some(cap);
            policy.transfers.min_lift_height = 0.5;
            policy.transfers.lift_profile = profile;
            policy.transfers.direct_link_max_length = 0.0;
            let (_, report) =
                linked_pattern(&mill, None, &[], DQuat::IDENTITY, policy, None, &rows).unwrap();
            assert_eq!(report.pieces[1].incoming, expected, "{profile:?} cap {cap}");
        }
    }
}

struct Raster(DQuat, Vec<[f64; 3]>);

impl Pattern for Raster {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let axis = Unit3::new(self.0 * Vec3::Z).unwrap();
        Ok(self
            .1
            .iter()
            .zip(0..)
            .map(|(&[x0, x1, y], id)| {
                let row = Row::new([x0, x1].map(|x| self.0 * Point3::new(x, y, 0.)), axis);
                let mut info = PassInfo::cut(id, 0.);
                if x0 > x1 {
                    info.direction = DirectionHint::Reverse;
                }
                Pass::Poses {
                    info,
                    samples: row.0,
                }
            })
            .collect())
    }
}

fn options(step: f64, extension: f64) -> LinkOptions {
    let mut options = LinkOptions::default();
    options.stock.linking = StockLinking::Incoming;
    options.schedule.ordering = OrderingMode::ContinuousRows;
    options.transfers.row_turn_extension = Some(extension);
    options.transfers.cutting_step_max_length = step;
    options
}

#[test]
fn an_obstacle_in_the_turn_leaves_the_checked_chord_available() {
    let mill = tool(CutterShape::Ball { diameter: 0.8 });
    for tilt in [DQuat::IDENTITY, DQuat::from_rotation_y(0.69)] {
        let raster = Raster(tilt, vec![[0., 6., 0.], [6., 0., 0.8]]);
        let options = options(1.6, 0.4);
        // Both rows and the chord fit. The half circle would run into the clamp.
        let clamp = bounds([6.58, 0.2, -0.1], [6.92, 0.6, 0.7]);
        for blocked in [false, true] {
            let fixtures = if blocked { vec![clamp] } else { vec![] };
            let (path, report) =
                linked_pattern(&mill, None, &fixtures, tilt, options.clone(), None, &raster)
                    .unwrap();
            assert_eq!(report.pieces[1].incoming, LinkKind::StayDown);
            let turns = fixed_moves(&path)
                .filter(|m| m.kind == MoveKind::Lead && matches!(m.curve, Curve3::Arc { .. }))
                .count();
            assert_eq!(turns, if blocked { 0 } else { 2 });
            let cuts: Vec<_> = fixed_moves(&path)
                .filter(|m| m.kind == MoveKind::Cut)
                .collect();
            assert_eq!(cuts.len(), 2);
            assert_eq!(cuts[0].curve.end(), tilt * END);
            assert_eq!(cuts[1].curve.end(), tilt * (0.8 * Vec3::Y));
        }
    }
}

#[test]
fn aligning_a_stagger_keeps_the_axial_and_whole_turn_budgets() {
    let mill = tool(CutterShape::Ball { diameter: 1. });
    for dx in [-0.45, 0.45] {
        let raster = Raster(DQuat::IDENTITY, vec![[0., 6., 0.], [6. + dx, 0., 0.16]]);
        for (step, extension, max, retract, allowed) in [
            (0.32, 0.5, 1., false, true),
            (0.20, 0.5, 1., false, false),
            (0.32, 0.4, 1., false, false),
            (0.32, 0.5, 0.6, false, false),
            (0.32, 0.5, 1., true, false),
        ] {
            let mut options = options(step, extension);
            options.schedule.ordering = OrderingMode::AsGiven;
            options.transfers.max_stay_down_distance = Some(max);
            options.transfers.full_retract_between_pieces = retract;
            let (path, report) =
                linked_pattern(&mill, None, &[], raster.0, options, None, &raster).unwrap();
            let arc = fixed_moves(&path)
                .find(|m| m.kind == MoveKind::Lead && matches!(m.curve, Curve3::Arc { .. }));
            assert_eq!(
                arc.is_some(),
                allowed,
                "{dx} {step} {extension} {max} {retract}"
            );
            if let Some(m) = arc {
                assert_eq!(report.pieces[1].incoming, LinkKind::StayDown);
                assert!((m.curve.length() - 0.08 * std::f64::consts::PI).abs() < 1e-8);
                assert!((m.curve.start().x - (6. + dx.max(0.))).abs() < 1e-8);
            }
        }
    }
}

#[test]
fn a_subresolution_stagger_never_creates_a_spurious_line() {
    let mill = tool(CutterShape::Ball { diameter: 1. });
    let tilt = DQuat::from_rotation_y(0.62);
    for shift in [0., 1e-13, -1e-13] {
        let raster = Raster(tilt, vec![[0., 6., 0.], [6. + shift, 0., 0.2]]);
        let (path, report) =
            linked_pattern(&mill, None, &[], tilt, options(0.4, 0.5), None, &raster).unwrap();
        assert_eq!(report.pieces.len(), 2);
        assert!(fixed_moves(&path).all(|m| m.curve.length() > 1e-8));
        assert!(fixed_moves(&path).any(|m| matches!(m.curve, Curve3::Arc { .. })));
    }
}

#[test]
fn short_ramps_must_start_clear_and_fit_the_authored_slope() {
    // A short stroke at the side of a tall tilted blank. A high approach
    // above all material under the ramp would need a much longer runway.
    let tilt = DQuat::from_rotation_y(0.75);
    let mill = tool(CutterShape::Ball { diameter: 0.5 });
    let mut policy = entry_options(vec![EntryStyle::RampAlongPass { ramp_angle: 0.23 }]);
    policy.stock.linking = StockLinking::Incoming;
    policy.entry.local_ramp_starts = true;
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds([-0.25, -1., -0.2], [0.25, 1., 18.])),
        BUDGET.total(),
    )
    .unwrap();
    let pattern = Raster(tilt, vec![[0., 2., 0.]]);
    let (path, report) = linked_pattern(
        &mill,
        Some(&stock),
        &[],
        tilt,
        policy.clone(),
        Some(&stock),
        &pattern,
    )
    .unwrap();
    assert_eq!(
        report.pieces[0].entry,
        Some(EntrySelection::Style { index: 0 })
    );
    let mut ramps = 0;
    for m in fixed_moves(&path).filter(|m| m.kind == MoveKind::Ramp) {
        let a = tilt.inverse() * m.curve.start();
        let b = tilt.inverse() * m.curve.end();
        assert!(a.x > b.x && a.x <= 2. + 1e-9 && a.z > b.z);
        assert!((a.z - b.z).atan2(a.x - b.x) <= 0.23 + 1e-9);
        ramps += 1;
    }
    assert!(ramps > 0);
    let solid = AnalyticStock::new(
        StockBlank::Box(bounds([-3., -3., -3.], [5., 5., 5.])),
        BUDGET.total(),
    )
    .unwrap();
    let refused = linked_pattern(
        &mill,
        Some(&solid),
        &[],
        tilt,
        policy,
        Some(&solid),
        &pattern,
    )
    .unwrap_err();
    assert_eq!(refused.kind, PlanErrorKind::NoAdmissibleEntry);
}

#[test]
fn interrupted_rows_form_two_complete_sweeps_across_a_gap() {
    use chipwise_camcore::pipeline::SplitReason;

    let tilt = DQuat::from_rotation_x(-0.4);
    let mill = tool(CutterShape::Ball { diameter: 0.8 });
    let raster = Raster(
        tilt,
        vec![
            [0., 2., 0.],
            [4., 6., 0.],
            [6., 4., 0.3],
            [2., 0., 0.3],
            [0., 2., 0.6],
            [4., 6., 0.6],
            [6., 4., 0.9],
            [2., 0., 0.9],
        ],
    );
    let part = box_mesh(bounds([-6., -6., -2.], [8., 6., -0.65]), tilt);
    on_coupon(
        &mill,
        &[],
        tilt,
        None,
        &raster,
        &part,
        BUDGET,
        |job, env| {
            let mut resolved = resolve(job, env).unwrap();
            for (i, p) in resolved.passes.iter_mut().enumerate() {
                p.info.id = (i / 2) as u32;
                for sample in &mut p.samples {
                    sample.tag.pass = Some(p.info.id);
                }
                if i % 2 == 0 {
                    p.split_after = Some(SplitReason::OffTarget);
                } else {
                    p.split_before = Some(SplitReason::OffTarget);
                }
            }
            // The original order can cross the gaps without a new entry
            // when both limits allow the 2 mm shortcut.
            for (order, direct, stay_down, shortcuts) in [
                (OrderingMode::ContinuousRows, 0.8, 0.8, 0),
                (OrderingMode::AsGiven, 0.8, 0.8, 0),
                (OrderingMode::ContinuousRows, 2.0, 0.8, 0),
                (OrderingMode::ContinuousRows, 2.0, 2.0, 4),
            ] {
                let log = LeadLog::default();
                let mut policy = options(0.6, 0.4);
                policy.transfers.max_stay_down_distance = Some(stay_down);
                policy.transfers.direct_link_max_length = direct;
                policy.schedule.ordering = order;
                policy.runtime.lead_log = Some(log.clone());
                let (spans, report) = StandardLinker::new(policy, None)
                    .link_with_report(&resolved.passes, job, env)
                    .unwrap();
                assert_eq!(log.pieces(), report.pieces);
                assert!(report.omitted.is_empty());
                let path = Toolpath {
                    op: job.op.clone(),
                    tool: job.tool.clone(),
                    tolerance: resolved.tolerance,
                    spans,
                };
                let cuts: Vec<_> = fixed_moves(&path)
                    .filter(|m| m.kind == MoveKind::Cut)
                    .collect();
                assert_eq!(cuts.len(), 8);
                let sequence: Vec<_> = cuts
                    .iter()
                    .map(|m| {
                        resolved
                            .passes
                            .iter()
                            .position(|pass| {
                                pass.samples[0].tip == m.curve.start()
                                    && pass.samples[1].tip == m.curve.end()
                                    && m.tag == pass.samples[1].tag
                            })
                            .unwrap()
                    })
                    .collect();
                let kept_down = report
                    .pieces
                    .iter()
                    .filter(|p| p.incoming == LinkKind::StayDown)
                    .count();
                assert_eq!(
                    report
                        .pieces
                        .iter()
                        .filter(|p| p.incoming == LinkKind::Direct)
                        .count(),
                    shortcuts
                );
                if order == OrderingMode::AsGiven || shortcuts > 0 {
                    assert_eq!(sequence, (0..8).collect::<Vec<_>>());
                    assert_eq!(kept_down, 3);
                } else {
                    let mut sorted = sequence.clone();
                    sorted.sort();
                    assert_eq!(sorted, (0..8).collect::<Vec<_>>());
                    assert_eq!(kept_down, 6, "{sequence:?}");
                }
            }
        },
    )
}

fn surface_policy(radius: f64) -> LinkOptions {
    let mut policy = options(0.55, 0.55);
    policy.leads.cutting = true;
    policy.leads.at_run_ends = true;
    policy.leads.inbound = vec![LeadStyle::SurfaceRoll { radius }, LeadStyle::None];
    policy.leads.outbound = policy.leads.inbound.clone();
    policy.entry.styles.clear();
    policy.entry.disable_fixture_ramps = true;
    policy.schedule.allow_partial_coverage = true;
    policy.schedule.skip_unlinkable = true;
    policy
}

fn skin(tilt: DQuat, height: f64) -> AnalyticStock {
    AnalyticStock::new(
        StockBlank::Cylinder {
            start: tilt * Vec3::new(0., 0., -2.),
            end: tilt * Vec3::new(0., 0., height),
            radius: 10.,
        },
        0.005,
    )
    .unwrap()
}

#[test]
fn surface_runs_spend_leads_only_at_exposed_ends() {
    let mill = tool(CutterShape::Ball { diameter: 0.4 });
    for tilt in [DQuat::IDENTITY, DQuat::from_rotation_x(0.76)] {
        let stock = skin(tilt, 0.15);
        let raster = Raster(tilt, vec![[0., 4., 0.], [4., 0., 0.2], [0., 4., 0.4]]);
        let mut policy = surface_policy(0.6);
        policy.schedule.ordering = OrderingMode::AsGiven;
        for retract in [false, true] {
            policy.transfers.full_retract_between_pieces = retract;
            let (path, report) = linked_pattern(
                &mill,
                Some(&stock),
                &[],
                tilt,
                policy.clone(),
                Some(&stock),
                &raster,
            )
            .unwrap();
            assert_eq!(report.pieces.len(), 3);
            assert!(report.omitted.is_empty());
            let full = LeadSelection::Style {
                index: 0,
                scale: 1.,
            };
            for (i, p) in report.pieces.iter().enumerate() {
                if retract || i == 0 {
                    assert!(matches!(p.lead_in, LeadSelection::Style { index: 0, .. }));
                } else {
                    assert_eq!(p.lead_in, LeadSelection::None);
                }
                assert_eq!(
                    p.lead_out,
                    if retract || i == 2 {
                        full
                    } else {
                        LeadSelection::None
                    }
                );
                assert_eq!(p.lead_in_blocked, None);
                assert_eq!(p.lead_out_blocked, None);
            }
            assert_eq!(
                fixed_moves(&path)
                    .filter(|m| m.kind == MoveKind::Cut)
                    .count(),
                3
            );
            assert!(fixed_moves(&path).all(|m| m.kind != MoveKind::Ramp));
        }
    }
}

#[test]
fn separated_strips_can_need_opposite_sweeps_to_cover_every_stroke() {
    let mill = tool(CutterShape::Ball { diameter: 0.4 });
    for tilt in [DQuat::IDENTITY, DQuat::from_rotation_y(0.58)] {
        let stock = skin(tilt, 0.5);
        let raster = Raster(
            tilt,
            vec![[0., 4., 0.], [4., 0., 0.2], [0., 4., 3.], [4., 0., 3.2]],
        );
        // The left end of the first strip and right end of the second
        // have room for a row turn but no lead to an air station.
        let blocks = [
            bounds([-1.2, -0.4, -0.1], [-0.34, 0.6, 1.7]),
            bounds([4.34, 2.6, -0.1], [5.2, 3.6, 1.7]),
        ];
        let mut policy = surface_policy(0.8);
        policy.schedule.preferred_start = Some(tilt * Vec3::new(0., -2., 0.));
        let (path, report) = linked_pattern(
            &mill,
            Some(&stock),
            &blocks,
            tilt,
            policy.clone(),
            Some(&stock),
            &raster,
        )
        .unwrap();
        assert!(report.omitted.is_empty(), "{report:?}");
        assert_eq!(report.pieces.len(), 4);
        for (i, ends) in [(0, [1, 0]), (2, [2, 3])] {
            let pair = &report.pieces[i..i + 2];
            assert_eq!(pair[0].piece_index, ends[0]);
            assert_eq!(pair[1].piece_index, ends[1]);
            assert_eq!(pair[1].incoming, LinkKind::StayDown);
        }
        assert!(fixed_moves(&path).all(|m| m.kind != MoveKind::Ramp));
        // The opposite order is possible without breaking either run.
        // Trying to pull just one endpoint off a strip would strand
        // its neighbour against a clamp.
        let mut other = policy.clone();
        other.schedule.preferred_start = Some(tilt * Vec3::new(0., 3., 0.));
        other.schedule.preferred_end = Some(tilt * Vec3::new(4., 0., 0.));
        let (_, reverse) = linked_pattern(
            &mill,
            Some(&stock),
            &blocks,
            tilt,
            other,
            Some(&stock),
            &raster,
        )
        .unwrap();
        assert!(reverse.omitted.is_empty());
        assert_eq!(
            reverse
                .pieces
                .iter()
                .map(|p| p.piece_index)
                .collect::<Vec<_>>(),
            [2, 3, 1, 0]
        );
        for i in [1, 3] {
            assert_eq!(reverse.pieces[i].incoming, LinkKind::StayDown);
        }

        // Strict pattern order keeps its meaning even with a preference.
        policy.schedule.ordering = OrderingMode::AsGiven;
        let (_, fixed) = linked_pattern(
            &mill,
            Some(&stock),
            &blocks,
            tilt,
            policy,
            Some(&stock),
            &raster,
        )
        .unwrap();
        assert!(fixed.pieces.len() < 4 && !fixed.omitted.is_empty());
    }
}

#[test]
fn odd_bidirectional_runs_can_only_start_from_their_tail() {
    let mill = tool(CutterShape::Ball { diameter: 0.4 });
    for tilt in [DQuat::IDENTITY, DQuat::from_rotation_y(0.58)] {
        let stock = skin(tilt, 0.5);
        let raster = Raster(
            tilt,
            vec![
                [0., 4., 0.],
                [4., 0., 0.2],
                [0., 4., 0.4],
                [0., 4., 3.],
                [4., 0., 3.2],
                [0., 4., 3.4],
            ],
        );
        // Either transverse sweep of the first strip starts on the left
        // against the stop. The second strip needs no change of direction.
        let blocks = [bounds([-1.2, -0.4, -0.1], [-0.34, 0.8, 1.7])];
        let trial = |allow, order| {
            let mut policy = surface_policy(0.8);
            policy.schedule.allow_reverse = allow;
            policy.schedule.ordering = order;
            linked_pattern(
                &mill,
                Some(&stock),
                &blocks,
                tilt,
                policy,
                Some(&stock),
                &raster,
            )
            .unwrap()
        };
        for (allow, order) in [
            (false, OrderingMode::ContinuousRows),
            (true, OrderingMode::AsGiven),
        ] {
            let (_, fixed) = trial(allow, order);
            assert!(!fixed.omitted.is_empty());
            assert!(fixed.pieces.iter().all(|p| !p.reversed));
        }
        let (path, recovered) = trial(true, OrderingMode::ContinuousRows);
        assert!(recovered.omitted.is_empty(), "{recovered:?}");
        assert_eq!(recovered.pieces.len(), 6);
        for piece in &recovered.pieces {
            assert_eq!(piece.reversed, piece.piece_index < 3);
        }
        let cuts: Vec<_> = fixed_moves(&path)
            .filter(|m| m.kind == MoveKind::Cut)
            .collect();
        assert_eq!(cuts.len(), 6);
        for (m, piece) in cuts.iter().zip(&recovered.pieces) {
            let [a, b, y] = raster.1[piece.piece_index];
            let (x0, x1) = if piece.reversed { (b, a) } else { (a, b) };
            assert!(m.curve.start().distance(tilt * Vec3::new(x0, y, 0.)) < 1e-9);
            assert!(m.curve.end().distance(tilt * Vec3::new(x1, y, 0.)) < 1e-9);
        }
        assert!(fixed_moves(&path).all(|m| m.kind != MoveKind::Ramp));

        // Moving the intact run to the end must keep the reversal, or
        // selecting a start on the open strip would lose a cut again.
        let mut picked = surface_policy(0.8);
        picked.schedule.allow_reverse = true;
        picked.schedule.preferred_start = Some(tilt * Vec3::new(0., 3., 0.));
        let (_, report) = linked_pattern(
            &mill,
            Some(&stock),
            &blocks,
            tilt,
            picked,
            Some(&stock),
            &raster,
        )
        .unwrap();
        assert!(report.omitted.is_empty());
        assert_eq!(report.pieces[0].piece_index, 3);
        assert!(
            report
                .pieces
                .iter()
                .filter(|p| p.piece_index < 3)
                .all(|p| p.reversed)
        );
    }
}

#[test]
fn a_start_inside_an_open_strip_keeps_the_order_needed_on_a_blocked_strip() {
    let mill = tool(CutterShape::Ball { diameter: 0.4 });
    for tilt in [DQuat::IDENTITY, DQuat::from_rotation_y(-0.67)] {
        let stock = skin(tilt, 0.5);
        let raster = Raster(
            tilt,
            vec![
                [0., 4., 0.],
                [4., 0., 0.2],
                [0., 4., 3.],
                [4., 0., 3.2],
                [0., 4., 3.4],
            ],
        );
        // Only row 1 can feed row 0. Row 3 can be reached on its own
        // but is interior to both monotone sweeps over the upper strip.
        let blocks = [bounds([-1.2, -0.4, -0.1], [-0.34, 0.6, 1.7])];
        let mut policy = surface_policy(0.8);
        policy.schedule.preferred_start = Some(tilt * Vec3::new(4., 3.2, 0.));
        let (path, report) = linked_pattern(
            &mill,
            Some(&stock),
            &blocks,
            tilt,
            policy,
            Some(&stock),
            &raster,
        )
        .unwrap();
        assert!(report.omitted.is_empty());
        let order: Vec<_> = report.pieces.iter().map(|p| p.piece_index).collect();
        assert!(order.windows(2).any(|w| w == [1, 0]), "{order:?}");
        assert_eq!(order[0], 3, "{order:?}");
        assert_eq!(
            fixed_moves(&path)
                .filter(|m| m.kind == MoveKind::Cut)
                .count(),
            5
        );
    }
}

#[test]
fn custom_surface_leads_are_tangent_to_a_slope_in_either_frame() {
    let mill = tool(CutterShape::Ball { diameter: 0.6 });
    for tilt in [DQuat::IDENTITY, DQuat::from_rotation_x(1.23)] {
        let mut options = surface_policy(0.7);
        let shape = LeadShape {
            radius: 0.4,
            sweep: 1.2,
            line_length: 0.3,
            perpendicular: false,
            vertical_radius: 0.35,
        };
        let styles = vec![LeadStyle::Shape(shape), LeadStyle::None];
        options.leads.inbound = styles.clone();
        options.leads.outbound = styles;
        let row = Row::new(
            [Point3::ZERO, tilt * Point3::new(4., 0., 2.)],
            Unit3::new(tilt * Vec3::Z).unwrap(),
        );
        let (path, report) = linked_pattern(&mill, None, &[], tilt, options, None, &row).unwrap();
        let full = LeadSelection::Style {
            index: 0,
            scale: 1.,
        };
        let cut = &report.pieces[0];
        assert_eq!((cut.lead_in, cut.lead_out), (full, full));
        let moves = fixed_moves(&path).collect::<Vec<_>>();
        let i = moves.iter().position(|m| m.kind == MoveKind::Cut).unwrap();
        let run = &moves[i - 3..=i + 3];
        for both in run.windows(2) {
            let (a, b) = (both[0].curve, both[1].curve);
            assert!(a.end().distance(b.start()) < 1e-9);
            assert!(
                a.tangent_at(a.length())
                    .get()
                    .distance(b.tangent_at(0.).get())
                    < 1e-9
            );
        }
        for (j, r) in [(0, 0.35), (2, 0.4), (4, 0.4), (6, 0.35)] {
            assert!((run[j].curve.radius().unwrap() - r).abs() < 1e-9);
        }
    }
}

#[test]
fn an_adjacent_facet_cannot_veto_a_clear_side_entry() {
    let mill = tool(CutterShape::Ball { diameter: 0.4 });
    for tilt in [DQuat::IDENTITY, DQuat::from_rotation_y(0.93)] {
        for sign in [-1., 1.] {
            let stock = AnalyticStock::new(
                StockBlank::Cylinder {
                    start: tilt * Vec3::new(0., -9.5 * sign, -2.),
                    end: tilt * Vec3::new(0., -9.5 * sign, 0.3),
                    radius: 10.,
                },
                0.005,
            )
            .unwrap();
            let axis = Unit3::new(tilt * Vec3::Z).unwrap();
            let mut row = Row::new([Point3::ZERO, tilt * Point3::new(2., 0., 0.)], axis);
            // At a trimmed edge the contact may be on another facet.
            // Here its normal points away from the only open side.
            row.0[0].contact = Some(chipwise_toolpath::Contact {
                point: Point3::ZERO,
                normal: Unit3::new(tilt * Vec3::new(0., -sign, 1.)).unwrap(),
            });
            let (path, report) = linked_pattern(
                &mill,
                Some(&stock),
                &[],
                tilt,
                surface_policy(0.6),
                Some(&stock),
                &row,
            )
            .unwrap();
            assert!(report.omitted.is_empty());
            let moves = fixed_moves(&path).collect::<Vec<_>>();
            let i = moves.iter().position(|m| m.kind == MoveKind::Cut).unwrap();
            let m = moves[i - 1];
            assert_eq!(m.kind, MoveKind::Lead);
            assert!(m.curve.start().dot(tilt * Vec3::Y) * sign > 0.5);
            for i in 0..=40 {
                let tip = m.curve.point_at(m.curve.length() * i as f64 / 40.);
                assert!(tip.dot(axis.get()).abs() < 1e-9, "{m:?}");
            }
            assert!(
                m.curve
                    .tangent_at(m.curve.length())
                    .get()
                    .distance(tilt * Vec3::X)
                    < 1e-9
            );
        }
    }
}

#[test]
fn auto_roll_cannot_bury_an_axial_descent_in_a_deep_blank() {
    let mill = tool(CutterShape::Ball { diameter: 0.4 });
    for tilt in [DQuat::IDENTITY, DQuat::from_rotation_y(0.58)] {
        // Only the tallest half turn starts clear. Its middle would
        // travel straight down through the stock.
        let stock = skin(tilt, 0.73);
        let raster = Raster(tilt, vec![[0., 6., 0.]]);
        let mut policy = surface_policy(0.2);
        let run = |policy| {
            linked_pattern(
                &mill,
                Some(&stock),
                &[],
                tilt,
                policy,
                Some(&stock),
                &raster,
            )
        };
        for before in [false, true] {
            if before {
                // Still an automatic roll, even if a higher-priority straight
                // lead has already been rejected inside the same blank.
                policy
                    .leads
                    .inbound
                    .insert(0, LeadStyle::TangentLine { length: 0.1 });
            }
            let error = run(policy.clone())
                .err()
                .expect("excessive descent should prevent automatic entry");
            assert!(
                matches!(error.link_refusal, Some(LinkRefusal::Entry { .. })),
                "{error:?}"
            );
        }
        policy.entry.styles = vec![EntryStyle::RampAlongPass { ramp_angle: 0.25 }];
        let (path, report) = run(policy).unwrap();
        assert!(report.omitted.is_empty());
        assert!(fixed_moves(&path).any(|m| m.kind == MoveKind::Ramp));
    }
}
