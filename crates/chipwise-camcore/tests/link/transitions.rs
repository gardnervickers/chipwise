use super::*;
use chipwise_camcore::link::{Between, LinkKind, OrderingMode};

fn interrupted(tilt: DQuat, order: OrderingMode, cap: f64, wall: bool) -> (Toolpath, LinkReport) {
    interrupted_after(tilt, order, cap, wall, 1)
}

fn interrupted_after(
    tilt: DQuat,
    order: OrderingMode,
    cap: f64,
    wall: bool,
    count: usize,
) -> (Toolpath, LinkReport) {
    let assembly = tool(CutterShape::Flat { diameter: 0.2 });
    let axis = Unit3::new(tilt * Vec3::Z).unwrap();
    let row = |from, to, y| Row::new([from, to].map(|x| tilt * Vec3::new(x, y, 0.)), axis);
    let station = |i: usize| 2. * i as f64 / count as f64;
    let mut rows = Rows(
        (0..count)
            .map(|i| row(station(i), station(i + 1), 0.))
            .collect(),
    );
    rows.0.extend([row(3., 4., 0.), row(3.5, 4., 1.)]);
    let fixtures = [bounds([2.46, -0.04, -0.3], [2.54, 0.04, 1.8])];
    let mut options = LinkOptions::default();
    options.schedule.ordering = order;
    options.stock.linking = StockLinking::Incoming;
    options.transfers.between = Between::StayLow;
    options.transfers.max_stay_down_distance = Some(cap);
    let blank = AnalyticStock::new(
        StockBlank::Cylinder {
            start: tilt * Vec3::new(0., 0., -2.),
            end: tilt * Vec3::new(0., 0., -0.65),
            radius: 11.,
        },
        0.005,
    )
    .unwrap();
    linked_pattern(
        &assembly,
        Some(&blank),
        if wall { &fixtures } else { &[] },
        tilt,
        options,
        Some(&blank),
        &rows,
    )
    .unwrap()
}

#[test]
fn shortest_endpoint_gap_can_require_an_avoidable_lift() {
    let order = |r: &LinkReport| r.pieces.iter().map(|p| p.pass_id).collect::<Vec<_>>();
    for tilt in [DQuat::IDENTITY, DQuat::from_rotation_x(0.38)] {
        let (path, chosen) = interrupted(tilt, OrderingMode::ShortestLink, 2., true);
        let (_, locked) = interrupted(tilt, OrderingMode::AsGiven, 2., true);
        let (_, clear) = interrupted(tilt, OrderingMode::ShortestLink, 2., false);

        assert_eq!(order(&locked), [1, 2, 3]);
        assert_eq!(order(&clear), [1, 2, 3]);
        assert_ne!(locked.pieces[1].incoming, LinkKind::Direct);
        assert_eq!(order(&chosen), [1, 3, 2]);
        assert!(
            chosen.pieces[1..]
                .iter()
                .all(|p| p.incoming == LinkKind::Direct)
        );
        let cuts: Vec<_> = fixed_moves(&path)
            .filter(|m| m.kind == MoveKind::Cut)
            .collect();
        assert_eq!(cuts.len(), 3);
        assert!(
            cuts.iter()
                .all(|m| (m.curve.end() - m.curve.start()).dot(tilt * Vec3::X) > 0.)
        );
    }
}

#[test]
fn loop_seam_is_an_exit_choice_even_when_the_original_entry_is_clear() {
    let assembly = tool(CutterShape::Flat { diameter: 0.4 });
    let blank = AnalyticStock::new(
        StockBlank::Box(bounds([-6., -6., -2.], [8., 6., -0.65])),
        0.005,
    )
    .unwrap();
    let mut ring = Row::new(
        [
            (0., 0.),
            (5., 0.),
            (5., -4.),
            (-5., -4.),
            (-5., 0.),
            (0., 0.),
        ]
        .map(|(x, y)| Vec3::new(x, y, 0.)),
        Unit3::Z,
    );
    for (i, s) in ring.0.iter_mut().enumerate() {
        s.feed = Feed::PerMinute(100. + i as f64);
    }
    let tail = Row::new(
        [Vec3::new(4., -4.75, 0.), Vec3::new(6., -4.75, 0.)],
        Unit3::Z,
    );
    let cuts = Rows(vec![ring, tail]);
    let make = |free| {
        let mut options = LinkOptions::default();
        options.schedule.allow_reseam = free;
        options.stock.linking = StockLinking::Incoming;
        options.transfers.between = Between::StayLow;
        options.transfers.max_stay_down_distance = Some(1.);
        linked_pattern(
            &assembly,
            Some(&blank),
            &[],
            DQuat::IDENTITY,
            options,
            Some(&blank),
            &cuts,
        )
        .unwrap()
    };
    let (fixed, pin) = make(false);
    let (moving, choice) = make(true);
    assert_ne!(pin.pieces[1].incoming, LinkKind::Direct);
    assert_eq!(choice.pieces[1].incoming, LinkKind::Direct);
    let first = |p: &Toolpath| {
        fixed_moves(p)
            .find(|m| m.kind == MoveKind::Cut)
            .unwrap()
            .curve
            .start()
    };
    assert_eq!(first(&fixed), Point3::ZERO);
    assert_eq!(first(&moving), Vec3::new(4., -4., 0.));
    // A split must preserve each arriving feed, directed line and full length.
    for edge in cuts.0[0].0.windows(2) {
        let (a, b) = (edge[0].tip, edge[1].tip);
        let mut length = 0.;
        for m in fixed_moves(&moving).filter(|m| m.kind == MoveKind::Cut && m.feed == edge[1].feed)
        {
            let (u, v) = (m.curve.start(), m.curve.end());
            assert_eq!((u - a).cross(b - a), Vec3::ZERO);
            assert!((v - u).dot(b - a) > 0.);
            length += v.distance(u);
        }
        assert_eq!(length, b.distance(a));
    }
}

#[test]
fn distinct_physical_retries_keep_the_same_ordered_left_to_right_cuts() {
    let assembly = tool(CutterShape::Flat { diameter: 0.4 });
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds([-6., -6., -2.], [8., 6., -0.65])),
        0.005,
    )
    .unwrap();
    let cuts = Rows(
        (0..4)
            .map(|i| Row::new([0., 1.].map(|x| Vec3::new(x, i as f64, 0.)), Unit3::Z))
            .collect(),
    );
    let run = |rank| {
        let mut options = LinkOptions::default();
        options.runtime.route_rank = rank;
        options.stock.linking = StockLinking::Incoming;
        options.transfers.between = Between::StayLow;
        linked_pattern(
            &assembly,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            options,
            Some(&stock),
            &cuts,
        )
        .unwrap()
    };
    let mut seen = Vec::new();
    for rank in 0..4 {
        let (path, report) = run(rank);
        assert_eq!(
            report
                .pieces
                .iter()
                .map(|p| p.piece_index)
                .collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
        assert_eq!(
            report
                .pieces
                .iter()
                .filter(|p| p.incoming == LinkKind::FullRetract)
                .count(),
            usize::from(rank != 0)
        );
        assert!(report.omitted.is_empty() && report.pieces.iter().all(|p| !p.reversed));
        assert!(!seen.contains(&path));
        assert_eq!(run(rank).0, path);
        seen.push(path);
    }
}

#[test]
fn normal_search_work_is_bounded_independently_of_the_number_of_interrupted_rows() {
    let assembly = tool(CutterShape::Flat { diameter: 0.1 });
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds([-6., -6., -2.], [8., 6., -0.65])),
        0.005,
    )
    .unwrap();
    for count in [8, 64, 512] {
        let cuts = Rows(
            (0..count)
                .map(|i| {
                    Row::new(
                        [0., 1.].map(|x| Vec3::new(x, i as f64 / (count as f64), 0.)),
                        Unit3::Z,
                    )
                })
                .collect(),
        );
        let mut options = LinkOptions::default();
        options.schedule.ordering = OrderingMode::ShortestLink;
        options.stock.linking = StockLinking::Incoming;
        options.transfers.full_retract_between_pieces = true;
        let (_, report) = linked_pattern(
            &assembly,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            options,
            Some(&stock),
            &cuts,
        )
        .unwrap();
        assert_eq!(report.pieces.len(), count);
        assert!(report.trials * count <= 256);
        assert!(
            report
                .pieces
                .iter()
                .skip(1)
                .all(|p| p.incoming == LinkKind::FullRetract)
        );
    }
}

#[test]
fn an_easy_prefix_cannot_spend_an_unrelated_late_decision() {
    let n = 258;
    let run = |order, wall| interrupted_after(DQuat::IDENTITY, order, 2., wall, n);
    let (path, chosen) = run(OrderingMode::ShortestLink, true);
    let (_, locked) = run(OrderingMode::AsGiven, true);
    let (_, clear) = run(OrderingMode::ShortestLink, false);
    assert_ne!(locked.pieces[n].incoming, LinkKind::Direct);
    assert_eq!(clear.trials, 0);
    assert_eq!(chosen.trials, 1);
    let order: Vec<_> = chosen.pieces.iter().map(|p| p.piece_index).collect();
    assert_eq!(order, (0..n).chain([n + 1, n]).collect::<Vec<_>>());
    assert!(
        chosen.pieces[1..]
            .iter()
            .all(|p| p.incoming == LinkKind::Direct)
    );
    assert_eq!(
        fixed_moves(&path)
            .filter(|m| m.kind == MoveKind::Cut)
            .count(),
        n + 2
    );
}

#[test]
fn reverse_only_when_allowed_and_check_the_new_entry() {
    let assembly = tool(CutterShape::Flat { diameter: 0.2 });
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds([-6., -6., -2.], [8., 6., -0.65])),
        0.005,
    )
    .unwrap();
    let rows = Rows(vec![
        Row::new([Point3::ZERO, 2. * Vec3::X], Unit3::Z),
        Row::new([Vec3::new(3., 0., 0.), Vec3::new(3.1, 1., 0.)], Unit3::Z),
    ]);
    let run = |allow, order| {
        let mut options = LinkOptions::default();
        options.schedule.ordering = order;
        options.schedule.allow_reverse = allow;
        options.transfers.between = Between::StayLow;
        options.transfers.max_stay_down_distance = Some(1.7);
        options.stock.linking = StockLinking::Incoming;
        linked_pattern(
            &assembly,
            Some(&stock),
            &[bounds([2.46, -0.04, -0.3], [2.54, 0.04, 1.8])],
            DQuat::IDENTITY,
            options,
            Some(&stock),
            &rows,
        )
        .unwrap()
    };
    for (_, locked) in [
        run(false, OrderingMode::ShortestLink),
        run(true, OrderingMode::AsGiven),
    ] {
        assert!(locked.pieces.iter().all(|s| !s.reversed));
        assert_ne!(locked.pieces[1].incoming, LinkKind::Direct);
    }
    let (path, chosen) = run(true, OrderingMode::ShortestLink);
    assert!(chosen.pieces[1].reversed);
    assert_eq!(chosen.pieces[1].incoming, LinkKind::Direct);
    let second = fixed_moves(&path)
        .filter(|m| m.kind == MoveKind::Cut)
        .nth(1)
        .unwrap();
    assert_eq!(second.curve.start(), rows.0[1].0[1].tip);
    assert_eq!(second.curve.end(), rows.0[1].0[0].tip);
}

#[test]
fn balanced_turns_can_begin_in_the_other_sense_only_when_reversible() {
    let assembly = tool(CutterShape::Flat { diameter: 0.2 });
    let stock = AnalyticStock::new(
        StockBlank::Cylinder {
            start: -Vec3::X,
            end: 2. * Vec3::X,
            radius: 0.9,
        },
        0.005,
    )
    .unwrap();
    let rings = Rows(
        [0., 1.]
            .map(|x| {
                let mut ring = Row::new([Vec3::Z; 17], Unit3::Z);
                for (i, s) in ring.0.iter_mut().enumerate() {
                    let axis =
                        DQuat::from_rotation_x((i % 16) as f64 * std::f64::consts::TAU / 16.)
                            * Vec3::Z;
                    s.axis = Unit3::new(axis).unwrap();
                    s.tip = 2.5 * axis + x * Vec3::X;
                    s.feed = Feed::PerMinute(70. + i as f64);
                }
                ring
            })
            .into(),
    );
    let run = |allow_reverse, rank| {
        let mut options = LinkOptions::default();
        options.runtime.route_rank = rank;
        options.schedule.allow_reverse = allow_reverse;
        options.schedule.winding_balance =
            Some(chipwise_camcore::link::WindingBalance { axis: Unit3::X });
        options.stock.linking = StockLinking::Incoming;
        options.transfers.between = Between::StayLow;
        options.clearance.surface = ClearanceChoice::Explicit(Clearance::Cylinder {
            point: Point3::ZERO,
            axis: Unit3::X,
            radius: 4.,
        });
        linked_on_part(
            &assembly,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            options,
            Some(&stock),
            &rings,
            box_mesh(bounds([-1., -0.5, -0.5], [2., 0.5, 0.5]), DQuat::IDENTITY),
            BUDGET,
        )
        .unwrap()
    };
    // Later ranks may also request a different transfer. They cannot
    // reverse one ring independently and strand two turns in one sense.
    for rank in 2..=4 {
        let (_, report) = run(true, rank);
        assert_eq!(report.pieces.len(), 2);
        assert_ne!(
            report.pieces[0].reversed, report.pieces[1].reversed,
            "rank {rank} must balance both rings"
        );
    }
    for (allow, rank, direction) in [
        (false, 1, [false, false]),
        (true, 0, [false, true]),
        (true, 1, [true, false]),
    ] {
        let (path, report) = run(allow, rank);
        assert_eq!(
            report
                .pieces
                .iter()
                .map(|s| s.piece_index)
                .collect::<Vec<_>>(),
            [0, 1]
        );
        assert_eq!(
            report.pieces.iter().map(|s| s.reversed).collect::<Vec<_>>(),
            direction
        );
        let mut emitted = path
            .spans
            .iter()
            .filter_map(|s| {
                if let Span::Simultaneous { samples, .. } = s {
                    Some(samples.windows(2))
                } else {
                    None
                }
            })
            .flatten()
            .filter(|pair| pair[1].kind == MoveKind::Cut);
        for (ring, reversed) in rings.0.iter().zip(direction) {
            for i in 0..16 {
                let j = if reversed { 15 - i } else { i };
                let from = &ring.0[j + usize::from(reversed)];
                let to = &ring.0[j + usize::from(!reversed)];
                let pair = emitted.next().unwrap();
                assert_eq!((pair[0].tip, pair[0].axis), (from.tip, from.axis));
                assert_eq!(
                    (pair[1].tip, pair[1].axis, pair[1].feed),
                    (to.tip, to.axis, ring.0[j + 1].feed)
                );
            }
        }
        assert!(emitted.next().is_none());
    }
}

/// A long fixture rail denies the left-hand *departure*, and staggered
/// stops deny independent arrivals in a tilted frame. A complete route
/// can require many changes even though the visit order need not change.
#[test]
fn independent_directions_can_be_resolved_along_one_accepted_prefix() {
    let tool = tool(CutterShape::Ball { diameter: 0.3 });
    for long in [false, true] {
        let count = if long { 272 } else { 7 };
        let tilt = if long {
            DQuat::IDENTITY
        } else {
            DQuat::from_rotation_y(0.43)
        };
        let axis = Unit3::new(tilt * Vec3::Z).unwrap();
        let at = |x, i| tilt * Vec3::new(x, 1.5 * i as f64, 0.);
        let turns = |i: usize| !long && (i % 4 >= 2);
        let rows = Rows(
            (0..count)
                .map(|i| {
                    let mut stroke = Row::new([at(0., i), at(1., i), at(3., i)], axis);
                    stroke.0[1].feed = Feed::PerMinute(81. + i as f64);
                    stroke
                })
                .collect(),
        );
        // A 0.18 lead plus cutter radius and margin fits in 0.95. Even
        // the shortest 4 mm / 4 lead cannot fit at the same gate.
        let stop = |x: f64, a: f64, b: f64| bounds([x - 1.8, a, -0.35], [x + 1.8, b, 0.85]);
        let mut fixtures = if long {
            vec![stop(-2.75, -0.6, 1.5 * count as f64)]
        } else {
            (0..count)
                .map(|i| {
                    let y = i as f64 * 1.5;
                    stop(if turns(i) { -2.75 } else { 5.75 }, y - 0.28, y + 0.28)
                })
                .collect()
        };
        let shape = |length| vec![LeadStyle::TangentLine { length }];
        let part = bounds([-1., -1., -2.], [4., 1.5 * count as f64, -0.65]);
        let blank = AnalyticStock::new(
            StockBlank::Cylinder {
                start: tilt * Vec3::new(0., 0., -2.),
                end: tilt * Vec3::new(0., 0., -0.65),
                radius: 12.,
            },
            0.005,
        )
        .unwrap();
        let run = |fixtures: &[Aabb3], free, pattern: &Rows| {
            let mut options = LinkOptions::default();
            options.schedule.ordering = OrderingMode::ShortestLink;
            options.schedule.allow_reverse = free;
            options.transfers.full_retract_between_pieces = true;
            options.leads.require_lateral = true;
            options.leads.inbound = shape(if long { 0.18 } else { 4. });
            options.leads.outbound = shape(if long { 4. } else { 0.18 });
            options.stock.linking = StockLinking::Incoming;
            linked_on_part(
                &tool,
                Some(&blank),
                fixtures,
                tilt,
                options,
                Some(&blank),
                pattern,
                box_mesh(part, tilt),
                BUDGET,
            )
        };
        let witness = Rows(
            rows.0
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let mut copy = Row(r.0.clone());
                    if turns(i) {
                        copy.0.reverse();
                        copy.0[1].feed = r.0[2].feed;
                        copy.0[2].feed = r.0[1].feed;
                    }
                    copy
                })
                .collect(),
        );
        let (_, control) = run(&fixtures, false, &witness).unwrap();
        assert!(control.omitted.is_empty());
        if !long {
            assert!(run(&fixtures, false, &rows).is_err());
        }
        let (path, report) = run(&fixtures, true, &rows).unwrap();
        assert!(report.omitted.is_empty());
        assert_eq!(report.pieces.len(), count);
        if long {
            let (_, clear) = run(&[], true, &rows).unwrap();
            let denied = clear.pieces.iter().filter(|s| s.reversed).count();
            assert_eq!(denied, count / 2);
            assert_eq!(report.trials, 1);
        }
        let mut seen = vec![false; count];
        let mut emitted = fixed_moves(&path).filter(|m| m.kind == MoveKind::Cut);
        for piece in &report.pieces {
            let i = piece.piece_index;
            assert!(!std::mem::replace(&mut seen[i], true));
            assert_eq!(piece.reversed, turns(i));
            for pair in witness.0[i].0.windows(2) {
                let cut = emitted.next().unwrap();
                assert_eq!(cut.curve.start(), pair[0].tip);
                assert_eq!(cut.curve.end(), pair[1].tip);
                assert_eq!(cut.feed, pair[1].feed);
            }
        }
        assert!(emitted.next().is_none());
        if !long {
            fixtures.push(stop(5.75, 8.7, 9.3));
            assert!(run(&fixtures, true, &rows).is_err());
        }
    }
}

#[test]
fn repaired_endpoints_do_not_publish_failed_arrivals_to_the_next_stock_batch() {
    let assembly = tool(CutterShape::Flat { diameter: 0.4 });
    let stock = DexelStock::new(
        StockBlank::Box(bounds([1.2, -1., -1.], [2.8, 6., 0.18])),
        DexelSettings {
            spacing: Some(0.1),
            ..Default::default()
        },
    )
    .unwrap();
    let strokes = |start, end| {
        Rows(
            (0..6)
                .map(|i| Row::new([start, end].map(|x| Vec3::new(x, i as f64, 0.)), Unit3::Z))
                .collect(),
        )
    };
    let rail = bounds([-4.5, -1., -0.25], [-0.97, 6., 0.85]);
    for mode in [
        StockLinking::Incoming,
        StockLinking::Rolling,
        StockLinking::OnDemand,
    ] {
        let run = |free, pattern: &Rows, limit: Option<f64>| {
            let mut options = LinkOptions::default();
            options.schedule.ordering = if free {
                OrderingMode::ShortestLink
            } else {
                OrderingMode::AsGiven
            };
            options.schedule.allow_reverse = free;
            options.leads.require_lateral = true;
            options.leads.inbound = vec![LeadStyle::TangentLine { length: 4. }];
            options.leads.outbound = vec![LeadStyle::TangentLine { length: 0.2 }];
            options.transfers.full_retract_between_pieces = true;
            options.stock.linking = mode;
            options.stock.finish = limit.map(|depth| chipwise_camcore::link::FinishStockLimits {
                max_depth_mm: depth,
                skin_mm: depth,
                max_width_mm: 0.4,
            });
            on_coupon(
                &assembly,
                &[rail],
                DQuat::IDENTITY,
                Some(&stock),
                pattern,
                &box_mesh(bounds([-1., -1., -2.], [5., 6., -0.65]), DQuat::IDENTITY),
                BUDGET,
                |job, env| {
                    let resolved = resolve(job, env)?;
                    let (spans, report) = StandardLinker::new(options, Some(&stock))
                        .link_with_report(&resolved.passes, job, env)?;
                    Ok::<_, PlanError>((
                        Toolpath {
                            op: job.op.clone(),
                            tool: job.tool.clone(),
                            spans,
                            tolerance: resolved.tolerance,
                        },
                        report,
                    ))
                },
            )
        };
        let forward = strokes(0., 4.);
        assert!(run(false, &forward, None).is_err());
        let (witness, _) = run(false, &strokes(4., 0.), None).unwrap();
        let (path, report) = run(true, &forward, None).unwrap();
        assert!(report.omitted.is_empty());
        assert_eq!(report.pieces.len(), 6);
        assert!(report.pieces.iter().all(|piece| piece.reversed));
        assert!(report.stock_commits <= 6);
        assert_eq!(path, witness);
        path.validate(&ValidateOptions {
            budget: BUDGET,
            axis_lever: assembly.reach(),
            ..ValidateOptions::default()
        })
        .unwrap();
        replay(&path, &assembly, &stock);
        if mode == StockLinking::Incoming {
            // The same choices still owe the caller's stock limit.
            let refused = run(true, &forward, Some(0.05)).unwrap_err();
            assert!(refused.finish_stock.is_some(), "{refused}");
        }
    }
}
