use super::*;

fn loop_options(free: bool) -> LinkOptions {
    let mut options = lead_options();
    options.schedule.allow_reseam = free;
    options.leads.outbound = options.leads.inbound.clone();
    options
}

fn rectangle(rotation: DQuat, gap: f64) -> Row {
    let tips = [
        (0., 0.),
        (5., 0.),
        (5., -5.),
        (-5., -5.),
        (-5., 0.),
        (-gap, 0.),
    ];
    let mut row = Row::new(
        tips.map(|(x, y)| rotation * Vec3::new(x, y, 0.)),
        Unit3::new(rotation * Vec3::Z).unwrap(),
    );
    for (i, sample) in row.0.iter_mut().enumerate() {
        sample.feed = Feed::PerMinute(100. + i as f64);
    }
    row
}

const FULL: LeadSelection = LeadSelection::Style {
    index: 0,
    scale: 1.0,
};

#[test]
fn free_loop_finds_both_full_arcs_when_only_one_end_was_blocked() {
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    for (x, rotation) in [
        (-3., DQuat::IDENTITY),
        (
            3.,
            DQuat::from_rotation_y(0.47) * DQuat::from_rotation_x(-0.29),
        ),
    ] {
        let block = bounds([x - 0.5, 1.8, -0.5], [x + 0.5, 4., 1.]);
        let row = rectangle(rotation, 0.);
        // Tilt the stock with the cut. The fallback world-aligned box
        // around a tilted part would also block the opposite lead.
        let stock = AnalyticStock::new(
            StockBlank::Cylinder {
                start: rotation * Vec3::new(0., 0., -2.),
                end: rotation * Vec3::new(0., 0., -0.65),
                radius: 11.,
            },
            0.005,
        )
        .unwrap();
        let run = |free| {
            linked_pattern(
                &milling,
                Some(&stock),
                &[block],
                rotation,
                loop_options(free),
                Some(&stock),
                &row,
            )
            .unwrap()
        };
        let (fixed, pinned) = run(false);
        let first = |path: &Toolpath| {
            fixed_moves(path)
                .find(|m| m.kind == MoveKind::Cut)
                .unwrap()
                .curve
                .start()
        };
        assert_eq!(first(&fixed), START);
        let old = &pinned.pieces[0];
        assert_eq!(old.lead_in == FULL, x > 0., "{x}: {old:?}");
        assert_eq!(old.lead_out == FULL, x < 0., "{x}: {old:?}");
        let (path, report) = run(true);
        let [choice] = report.pieces.as_slice() else {
            panic!("{report:?}")
        };
        assert_eq!((choice.lead_in, choice.lead_out), (FULL, FULL));
        assert_ne!(first(&path), START);
        assert!(!choice.reversed);

        // A split may divide a move, but cannot move its feed to another edge.
        let cuts: Vec<_> = fixed_moves(&path)
            .filter(|m| m.kind == MoveKind::Cut)
            .collect();
        assert_eq!(
            cuts.first().unwrap().curve.start(),
            cuts.last().unwrap().curve.end()
        );
        for pair in row.0.windows(2) {
            let a = pair[0].tip;
            let b = pair[1].tip;
            let mut length = 0.;
            for cut in cuts.iter().filter(|m| m.feed == pair[1].feed) {
                let c = cut.curve;
                assert!((c.start() - a).cross(b - a).length() < 1e-8);
                assert!((c.end() - c.start()).dot(b - a) > 0.);
                length += c.length();
            }
            assert!((length - a.distance(b)).abs() < 1e-8);
        }
    }
}

#[test]
fn an_open_gap_is_not_a_license_to_close_or_reverse_the_cut() {
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let block = bounds([-3.5, 1.8, -0.5], [-2.5, 4., 1.]);
    for gap in [0.000_1, 2.0] {
        let row = rectangle(DQuat::IDENTITY, gap);
        let run = |free| {
            linked_pattern(
                &milling,
                None,
                &[block],
                DQuat::IDENTITY,
                loop_options(free),
                None,
                &row,
            )
            .unwrap()
        };
        assert_eq!(run(true), run(false));
    }
}

#[test]
fn an_approved_connection_pins_both_loops_even_with_a_shorter_lead() {
    struct Connected;
    impl Pattern for Connected {
        fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
            Ok([1, 2]
                .map(|id| Pass::Poses {
                    info: PassInfo {
                        finish_link: (id == 2).then_some(chipwise_camcore::pattern::FinishLink {
                            from: 1,
                            start: Point3::ZERO,
                            via: None,
                            end: Point3::ZERO,
                        }),
                        ..PassInfo::cut(id, 0.)
                    },
                    samples: rectangle(DQuat::IDENTITY, 0.).0,
                })
                .into())
        }
    }
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let block = bounds([-3.5, 1.8, -0.5], [-2.5, 4., 1.]);
    let run = |free| {
        linked_pattern(
            &milling,
            None,
            &[block],
            DQuat::IDENTITY,
            loop_options(free),
            None,
            &Connected,
        )
        .unwrap()
    };
    let original = run(false);
    assert_eq!(original.1.pieces.len(), 2);
    assert!(original.1.pieces.iter().all(|p| p.lead_in != FULL));
    assert_eq!(run(true), original);
}

#[test]
fn a_circle_can_start_in_air_with_no_lateral_leads_or_cutting_entry_allowed() {
    circle_in_air(&Turn { whole: true }, 1., false);
}

#[test]
fn a_tangent_join_can_be_the_only_available_start() {
    struct Quadrants;
    impl Pattern for Quadrants {
        fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
            let points =
                [(0., 0.), (3., -3.), (6., 0.), (3., 3.), (0., 0.)].map(|(x, y)| Point2::new(x, y));
            Ok(vec![Pass::Chart {
                info: PassInfo::cut(1, 0.),
                path: ChartPath::new(
                    points
                        .windows(2)
                        .map(|pair| Seg2::Arc {
                            center: Point2::new(3., 0.),
                            from: pair[0],
                            to: pair[1],
                            ccw: true,
                        })
                        .collect(),
                ),
                projection: Some(Projection::CheckOnlyAnalytic),
            }])
        }
    }
    // Every arc midpoint is under stock, but the common tangent at x=6
    // leaves the whole cutter in air. The four arcs need no subdivision.
    circle_in_air(&Quadrants, 5.5, true);
}

fn circle_in_air(pattern: &dyn Pattern, right: f64, quadrants: bool) {
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds([-1., -4., -0.5], [right, 4., 0.5])),
        BUDGET.total(),
    )
    .unwrap();
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let part = box_mesh(bounds([-6., -6., -2.], [8., 6., -0.65]), DQuat::IDENTITY);
    on_coupon(
        &milling,
        &[],
        DQuat::IDENTITY,
        Some(&stock),
        pattern,
        &part,
        BUDGET,
        |job, env| {
            let job = OpInput {
                policy: &Fixed(Unit3::Z),
                ..job.clone()
            };
            let resolved = resolve(&job, env).unwrap();
            let run = |free| {
                let mut options = entry_options(Vec::new());
                options.schedule.allow_reseam = free;
                StandardLinker::new(options, Some(&stock)).link_with_report(
                    &resolved.passes,
                    &job,
                    env,
                )
            };
            assert_eq!(
                run(false).unwrap_err().kind,
                PlanErrorKind::NoAdmissibleEntry
            );
            let (spans, actual) = run(true).unwrap();
            let choice = &actual.pieces[0];
            assert_eq!(choice.entry, Some(EntrySelection::Air));
            assert_eq!(
                (choice.lead_in, choice.lead_out),
                (LeadSelection::None, LeadSelection::None)
            );
            let path = Toolpath {
                op: job.op.clone(),
                tool: job.tool.clone(),
                spans,
                tolerance: resolved.tolerance,
            };
            path.validate(&ValidateOptions {
                budget: BUDGET,
                axis_lever: milling.reach(),
                ..ValidateOptions::default()
            })
            .unwrap();
            let cuts: Vec<_> = fixed_moves(&path)
                .filter(|m| m.kind == MoveKind::Cut)
                .map(|m| m.curve)
                .collect();
            assert!(cuts.first().unwrap().start().x > right + 0.25);
            if quadrants {
                assert_eq!(cuts.len(), 4);
                assert_eq!(cuts[0].start(), END);
            }
            assert_eq!(cuts.last().unwrap().end(), cuts.first().unwrap().start());
            for cut in &cuts {
                let Curve3::Arc { center, normal, .. } = *cut else {
                    panic!("lost the arc: {cut:?}")
                };
                assert!(center.distance(3. * Vec3::X) < 1e-7);
                assert_eq!(normal, Unit3::Z);
            }
            assert!(
                (cuts.iter().map(Curve3::length).sum::<f64>() - 6. * std::f64::consts::PI).abs()
                    < 1e-7
            );
        },
    );
}

#[test]
fn a_clear_seam_keeps_the_original_section_and_does_not_split_an_edge() {
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let row = rectangle(DQuat::IDENTITY, 0.);
    let run = |free| {
        linked_pattern(
            &milling,
            None,
            &[],
            DQuat::IDENTITY,
            loop_options(free),
            None,
            &row,
        )
        .unwrap()
    };
    assert_eq!(run(true), run(false));
}

#[test]
fn moving_a_start_cannot_add_a_cutting_extension_through_stock() {
    // The entire perimeter is in material. Near a corner a short backward
    // extension reaches air, but it would cut outside the supplied loop.
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds([-5.5, -5.5, -0.5], [5.5, 0.5, 0.5])),
        BUDGET.total(),
    )
    .unwrap();
    let milling = tool(CutterShape::Flat { diameter: 0.5 });
    let row = rectangle(DQuat::IDENTITY, 0.);
    let run = |free| {
        let mut options = entry_options(vec![
            EntryStyle::FromOutsideStock { max_distance: 3. },
            EntryStyle::RampAlongPass {
                ramp_angle: 15_f64.to_radians(),
            },
        ]);
        options.schedule.allow_reseam = free;
        linked_pattern(
            &milling,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            options,
            Some(&stock),
            &row,
        )
        .unwrap()
    };
    let original = run(false);
    assert_eq!(
        original.1.pieces[0].entry,
        Some(EntrySelection::Style { index: 1 })
    );
    // The trials cost extra queries. They cannot publish motion or decisions.
    let (path, report) = run(true);
    assert_eq!(path, original.0);
    assert_eq!(report.pieces, original.1.pieces);
    assert!(report.omitted.is_empty());
}

#[test]
fn requested_seam_divides_one_directed_edge_and_keeps_coverage() {
    let mill = tool(CutterShape::Ball { diameter: 0.5 });
    for rotation in [DQuat::IDENTITY, DQuat::from_rotation_x(-0.87)] {
        let row = rectangle(rotation, 0.);
        let stock = AnalyticStock::new(
            StockBlank::Cylinder {
                start: rotation * Vec3::new(0., 0., -2.),
                end: rotation * Vec3::new(0., 0., -0.65),
                radius: 11.,
            },
            0.005,
        )
        .unwrap();
        let point = rotation * Vec3::new(5., -2., 0.);
        let mut options = LinkOptions::default();
        options.stock.linking = StockLinking::Incoming;
        options.leads.at_run_ends = true;
        options.schedule.allow_reseam = true;
        options.schedule.preferred_end = Some(point);
        let (path, report) = linked_pattern(
            &mill,
            Some(&stock),
            &[],
            rotation,
            options,
            Some(&stock),
            &row,
        )
        .unwrap();
        assert!(report.omitted.is_empty());
        let cuts: Vec<_> = fixed_moves(&path)
            .filter(|m| m.kind == MoveKind::Cut)
            .collect();
        assert_eq!(cuts.len(), row.0.len());
        assert!(cuts.first().unwrap().curve.start().distance(point) < 1e-8);
        assert!(cuts.last().unwrap().curve.end().distance(point) < 1e-8);
        assert!(
            cuts[0]
                .curve
                .end()
                .distance(rotation * Vec3::new(5., -5., 0.))
                < 1e-8
        );
        assert!((cuts.iter().map(|m| m.curve.length()).sum::<f64>() - 30.).abs() < 1e-8);
    }
}
