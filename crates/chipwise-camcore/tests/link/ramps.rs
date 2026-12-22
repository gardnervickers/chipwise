use super::*;
use chipwise_camcore::{
    link::FinishStockLimits,
    pattern::{EntryRunway, FinishLink},
};
use chipwise_stockview::StockModel;

#[path = "material.rs"]
mod material;

const ANGLE: f64 = 0.1;
const SKIN: f64 = 0.2;

fn ramp_options() -> LinkOptions {
    let mut options = entry_options(vec![
        EntryStyle::RampBeforePass { ramp_angle: ANGLE },
        EntryStyle::RampThroughSkin { ramp_angle: ANGLE },
    ]);
    options.stock.linking = StockLinking::Incoming;
    options.stock.finish = Some(FinishStockLimits {
        skin_mm: SKIN,
        max_depth_mm: SKIN,
        max_width_mm: 0.5,
    });
    options
}

fn slab(rotation: DQuat) -> AnalyticStock {
    AnalyticStock::new(
        StockBlank::Box(Aabb3::from_points([
            rotation * Point3::new(-3., -3., -1.),
            rotation * Point3::new(9., 3., 0.1),
        ])),
        BUDGET.total(),
    )
    .unwrap()
}

fn back_wall() -> Aabb3 {
    bounds([-3., -3., -0.4], [-0.6, 3., 2.])
}

#[test]
fn a_one_way_row_returns_from_free_space_only_when_the_run_in_is_clear() {
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    for tilt in [
        DQuat::IDENTITY,
        DQuat::from_rotation_y(std::f64::consts::FRAC_PI_2),
    ] {
        let stock = AnalyticStock::new(
            StockBlank::Box(Aabb3::from_points([
                tilt * Point3::new(-3., -3., -1.),
                tilt * Point3::new(6.8, 3., 0.1),
            ])),
            BUDGET.total(),
        )
        .unwrap();
        let direction = Unit3::new(tilt * Vec3::Z).unwrap();
        let row = Row::new([START, tilt * (1.7 * Vec3::X), tilt * END], direction);
        for blocked in [false, true] {
            let mut fixtures = vec![back_wall()];
            if blocked {
                // The approach column beyond the blank is still free, but
                // crossing this clamp on the way to the row is impossible.
                fixtures.push(bounds([6.65, -1., -0.4], [7., 1., 2.]));
            }
            let mut options = ramp_options();
            options
                .entry
                .styles
                .insert(0, EntryStyle::FromOutsideStock { max_distance: 8.0 });
            let (path, _) = linked_pattern(
                &assembly,
                Some(&stock),
                &fixtures,
                tilt,
                options,
                None,
                &row,
            )
            .unwrap();
            let moves: Vec<_> = fixed_moves(&path).collect();
            let first = moves.iter().position(|m| m.kind == MoveKind::Cut).unwrap();
            assert_eq!(moves[first].curve.start(), START);
            assert_eq!(
                moves
                    .iter()
                    .rfind(|m| m.kind == MoveKind::Cut)
                    .unwrap()
                    .curve
                    .end(),
                tilt * END
            );
            assert_eq!(moves[first - 1].kind, MoveKind::Ramp);
            let station = tilt.inverse() * moves[0].curve.start();
            if blocked {
                assert!(station.x > 0. && station.x < END.x, "{station:?}");
            } else {
                assert!(station.x > 6.8 + 0.4, "{station:?}");
                for motion in &moves[..first] {
                    let a = tilt.inverse() * motion.curve.start();
                    let b = tilt.inverse() * motion.curve.end();
                    if b.x < station.x - 1e-8 {
                        assert!(a.x > b.x && a.z > b.z);
                        assert!(chipwise_trig::atan2(a.z - b.z, a.x - b.x) <= ANGLE + 1e-8);
                    }
                }
            }
        }
    }
}

#[test]
fn ramp_prefers_forward_but_can_return_to_a_walled_start_in_the_tool_frame() {
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    for rotation in [
        DQuat::IDENTITY,
        DQuat::from_rotation_y(std::f64::consts::FRAC_PI_2),
    ] {
        let stock = slab(rotation);
        for wall in [false, true] {
            let fixture = [back_wall()];
            let (path, report) = linked(
                &assembly,
                Some(&stock),
                if wall { &fixture } else { &[] },
                rotation,
                ramp_options(),
            )
            .unwrap();
            assert_eq!(report.pieces.len(), 1);
            assert_eq!(
                report.pieces[0].entry,
                Some(EntrySelection::Style {
                    index: usize::from(wall)
                })
            );
            let cuts: Vec<_> = fixed_moves(&path)
                .filter(|m| m.kind == MoveKind::Cut)
                .collect();
            assert_eq!(cuts.len(), 1);
            assert_eq!(cuts[0].curve.start(), START);
            assert_eq!(cuts[0].curve.end(), rotation * END);
            let ramps: Vec<_> = fixed_moves(&path)
                .filter(|m| m.kind == MoveKind::Ramp)
                .collect();
            assert_eq!(ramps.len(), 1);
            let from = rotation.inverse() * ramps[0].curve.start();
            assert_eq!(ramps[0].curve.end(), START);
            assert_eq!(from.x > 0., wall);
            assert!(from.y.abs() < 1e-8 && from.z > 0.1);
            assert!(chipwise_trig::atan2(from.z, from.x.abs()) <= ANGLE + 1e-8);
        }
    }
}

#[test]
fn a_high_clearance_plane_does_not_justify_a_long_finishing_run_in() {
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    let stock = slab(DQuat::IDENTITY);
    let roof = bounds([-4., -1., 4.8], [-0.55, 1., 5.]);
    let mut options = ramp_options();
    options.stock.margin = 1.;
    // There is space for an overlong forward approach under the entire
    // roof, but no clearance column at the height of a finishing ramp.
    let (path, report) =
        linked(&assembly, Some(&stock), &[roof], DQuat::IDENTITY, options).unwrap();
    assert_eq!(
        report.pieces[0].entry,
        Some(EntrySelection::Style { index: 1 })
    );
    let ramp = fixed_moves(&path)
        .find(|m| m.kind == MoveKind::Ramp)
        .unwrap();
    assert!(ramp.curve.start().x > 0.);
    assert!(ramp.curve.start().z <= SKIN + BUDGET.total());
}

struct ShortRow {
    length: f64,
    runway: Option<EntryRunway>,
}

impl Pattern for ShortRow {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Ok(vec![Pass::Poses {
            info: PassInfo {
                entry_runway: self.runway,
                ..PassInfo::cut(1, 0.)
            },
            samples: Row::new([START, self.length * Vec3::X], Unit3::Z).0,
        }])
    }
}

#[test]
fn a_short_stroke_needs_a_contained_runway_or_a_bounded_number_of_legs() {
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    let stock = slab(DQuat::IDENTITY);
    let approach = EntryRunway {
        join: START,
        inside: 2.5 * Vec3::Y,
    };
    let link = |length, runway, walls: &[Aabb3]| {
        linked_pattern(
            &assembly,
            Some(&stock),
            walls,
            DQuat::IDENTITY,
            ramp_options(),
            None,
            &ShortRow { length, runway },
        )
    };
    let (path, _) = link(0.2, Some(approach), &[back_wall()]).unwrap();
    let ramp = fixed_moves(&path)
        .find(|m| m.kind == MoveKind::Ramp)
        .unwrap();
    let from = ramp.curve.start();
    assert!(from.x.abs() < 1e-8 && from.y > 1. && from.y <= approach.inside.y);
    assert_eq!(ramp.curve.end(), START);
    // Neither an approach for a different join nor a line cut short by
    // containment gives permission to extend into the surrounding stock.
    for runway in [
        None,
        Some(EntryRunway {
            join: Vec3::X,
            ..approach
        }),
        Some(EntryRunway {
            inside: 0.3 * Vec3::Y,
            ..approach
        }),
        Some(EntryRunway {
            inside: approach.inside + Vec3::Z,
            ..approach
        }),
    ] {
        assert_entry_failure(&link(0.2, runway, &[back_wall()]).unwrap_err());
    }
    let clamp = bounds([-0.5, 0.55, -0.2], [0.5, 3., 1.]);
    assert_entry_failure(&link(0.2, Some(approach), &[back_wall(), clamp]).unwrap_err());
    let (path, _) = link(0.82, None, &[back_wall()]).unwrap();
    let ramps: Vec<_> = fixed_moves(&path)
        .filter(|m| m.kind == MoveKind::Ramp)
        .collect();
    assert_eq!(ramps.len(), 3);
    assert_eq!(ramps.last().unwrap().curve.end(), START);
    for ramp in ramps {
        let (a, b) = (ramp.curve.start(), ramp.curve.end());
        assert!((0.0..=0.82).contains(&a.x) && a.y == 0. && a.z > b.z);
        assert!(chipwise_trig::atan2(a.z - b.z, (b.x - a.x).abs()) <= ANGLE + 1e-9);
    }
}

#[test]
fn a_reachable_ramp_crossing_a_rib_reports_stock_instead_of_a_missing_entry() {
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    // The row just skims the rib with its side. The short stroke cannot
    // take the ramp itself. A transverse approach crosses the full rib.
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds([-1., 0.30, -1.], [1., 1.2, 0.44])),
        BUDGET.total(),
    )
    .unwrap();
    let link = |side, options| {
        linked_pattern(
            &assembly,
            Some(&stock),
            &[back_wall()],
            DQuat::IDENTITY,
            options,
            None,
            &ShortRow {
                length: 0.2,
                runway: Some(EntryRunway {
                    join: START,
                    inside: Vec3::Y * side,
                }),
            },
        )
    };
    let error = link(2.5, ramp_options()).unwrap_err();
    assert_eq!(error.kind, PlanErrorKind::ExcessFinishStock, "{error:?}");
    assert!(error.finish_stock.is_some(), "{error:?}");
    let (path, _) = link(-2.5, ramp_options()).unwrap();
    assert!(fixed_moves(&path).any(|m| m.kind == MoveKind::Ramp && m.curve.start().y < 0.));
    let mut wider = ramp_options();
    wider.stock.finish.as_mut().unwrap().max_depth_mm = 0.50;
    wider.stock.finish.as_mut().unwrap().max_width_mm = 0.81;
    let (path, _) = link(2.5, wider).unwrap();
    assert!(fixed_moves(&path).any(|m| m.kind == MoveKind::Ramp && m.curve.start().y > 0.));
}

#[test]
fn a_larger_stock_limit_preserves_a_short_interior_approach() {
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    let stock = slab(DQuat::IDENTITY);
    let mut options = ramp_options();
    // The surface has a light skin, but other cuts in the same operation
    // can need a larger engagement limit. Neither the cut nor the runway
    // has room for a descent from the full permitted depth.
    let limits = options.stock.finish.as_mut().unwrap();
    limits.skin_mm = 1.0;
    limits.max_depth_mm = 1.0;
    let approach = EntryRunway {
        join: START,
        inside: 2.5 * Vec3::Y,
    };
    let (path, _) = linked_pattern(
        &assembly,
        Some(&stock),
        &[back_wall()],
        DQuat::IDENTITY,
        options,
        None,
        &ShortRow {
            length: 0.2,
            runway: Some(approach),
        },
    )
    .unwrap();
    let ramp = fixed_moves(&path)
        .find(|m| m.kind == MoveKind::Ramp)
        .unwrap();
    assert_eq!(ramp.curve.end(), START);
    let from = ramp.curve.start();
    assert!(from.y > 0.0 && from.y <= approach.inside.y && from.z > 0.);
    assert!(chipwise_trig::atan2(from.z, from.y) <= ANGLE + 1e-9);
    assert!(fixed_moves(&path).all(|m| m.kind != MoveKind::Plunge));
}

#[test]
fn a_fed_axial_retract_can_start_within_the_travel_margin_of_a_tall_wall() {
    for tilt in [
        DQuat::IDENTITY,
        DQuat::from_rotation_y(std::f64::consts::FRAC_PI_2),
    ] {
        // A 0.15 mm gap to material at the flute/shank joint. Too close
        // to rapid away, but the shank has already passed that wall.
        let stock = AnalyticStock::new(
            StockBlank::Box(Aabb3::from_points([
                tilt * Point3::new(END.x + 0.4, -0.8, -0.2),
                tilt * Point3::new(8.0, 0.8, 2.55),
            ])),
            BUDGET.total(),
        )
        .unwrap();
        let cutter = tool(CutterShape::Flat { diameter: 0.5 });
        let (path, _) = linked(&cutter, Some(&stock), &[], tilt, LinkOptions::default()).unwrap();
        let mut exit = fixed_moves(&path)
            .skip_while(|m| m.kind != MoveKind::Cut)
            .skip(1);
        let feed = exit.next().unwrap();
        assert_eq!(feed.kind, MoveKind::Lead);
        assert_ne!(feed.feed, Feed::Rapid);
        assert!(feed.curve.start().distance(tilt * END) < 1e-9);
        assert!((feed.curve.end() - tilt * END).dot(tilt * Vec3::Z) >= 2.55);
        for m in exit.filter(|m| m.kind == MoveKind::Rapid) {
            assert!((m.curve.start() - tilt * END).dot(tilt * Vec3::Z) >= 2.55);
        }
    }
}

#[test]
fn a_blocked_withdrawal_can_rise_over_the_finished_stroke_without_shortening_it() {
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    let stock = slab(DQuat::IDENTITY);
    let roof = bounds([5.4, -0.8, 4.4], [7., 0.8, 5.]);
    let link = |options| linked(&assembly, Some(&stock), &[roof], DQuat::IDENTITY, options);
    let mut options = ramp_options();
    assert_eq!(
        link(options.clone()).unwrap_err().link_refusal,
        Some(LinkRefusal::FinalRetract)
    );
    options.transfers.lift_back_angle = Some(ANGLE);
    let (path, _) = link(options).unwrap();
    let mut moves = fixed_moves(&path).skip_while(|m| m.kind != MoveKind::Cut);
    let stroke = moves.next().unwrap();
    assert_eq!(stroke.curve.start(), START);
    assert_eq!(stroke.curve.end(), END);
    let escape = moves.next().unwrap();
    assert_eq!(escape.kind, MoveKind::Lead);
    assert_eq!(escape.curve.start(), END);
    let lifted = escape.curve.end();
    assert!(lifted.y.abs() < 1e-9 && (0.0..5.0).contains(&lifted.x));
    assert!(lifted.z > 0. && lifted.z < 0.4);
    assert!(moves.last().unwrap().curve.end().z > roof.max.z);
}

#[test]
fn an_escape_checks_the_rise_below_a_low_clamp_and_respects_the_configured_exit() {
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    let stock = slab(DQuat::IDENTITY);
    let mut options = ramp_options();
    options.transfers.lift_back_angle = Some(ANGLE);
    let roof = |height| bounds([4.3, -0.8, height], [7., 0.8, 5.]);
    let link = |clearance, options| {
        linked(
            &assembly,
            Some(&stock),
            &[roof(clearance)],
            DQuat::IDENTITY,
            options,
        )
    };
    // The cutter fits at depth and could withdraw from the start, but the
    // intervening rise would drive the shank into the underside of the clamp.
    assert_eq!(
        link(4.05, options.clone()).unwrap_err().link_refusal,
        Some(LinkRefusal::FinalRetract)
    );
    link(4.5, options.clone()).unwrap();
    options.leads.outbound = vec![LeadStyle::TangentLine { length: 0.4 }];
    assert!(link(4.5, options).is_err());
}

#[test]
fn a_full_transfer_can_back_out_over_multiple_segments_of_only_the_previous_piece() {
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    let stock = slab(DQuat::IDENTITY);
    let roof = bounds([5.4, -0.8, 4.4], [7., 0.8, 5.]);
    let rows = Rows(vec![
        Row::new([START, 5.6 * Vec3::X, END], Unit3::Z),
        Row::new([2. * Vec3::Y, 2. * Vec3::Y + END], Unit3::Z),
    ]);
    let mut options = ramp_options();
    options.transfers.full_retract_between_pieces = true;
    options.transfers.lift_back_angle = Some(ANGLE);
    let (path, report) = linked_pattern(
        &assembly,
        Some(&stock),
        &[roof],
        DQuat::IDENTITY,
        options,
        None,
        &rows,
    )
    .unwrap();
    assert_eq!(report.pieces.len(), 2);
    let moves: Vec<_> = fixed_moves(&path).collect();
    let end = moves
        .iter()
        .position(|m| m.kind == MoveKind::Cut && m.curve.end() == END)
        .unwrap();
    let between = &moves[end + 1..];
    for m in &between[..2] {
        assert_eq!(m.kind, MoveKind::Lead);
        assert_eq!(m.tag.pass, Some(1));
        let delta = m.curve.end() - m.curve.start();
        assert!(delta.x < 0. && delta.y == 0. && delta.z > 0.);
    }
    let next = between
        .iter()
        .position(|m| m.kind == MoveKind::Cut)
        .unwrap();
    assert!(between[..next].iter().any(|m| m.curve.end().z > roof.max.z));
    assert_eq!(between[next].curve.start(), 2. * Vec3::Y);
    assert_eq!(between[next].curve.end(), 2. * Vec3::Y + END);
}

#[test]
fn open_circular_entries_and_exits_follow_the_arc_in_the_cut_plane() {
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    let roof = bounds([5.4, -0.8, 4.4], [7., 0.8, 5.]);
    for rotation in [
        DQuat::IDENTITY,
        DQuat::from_rotation_y(std::f64::consts::FRAC_PI_2),
    ] {
        let stock = slab(rotation);
        let mut options = ramp_options();
        options.entry.styles.remove(0);
        options.transfers.lift_back_angle = Some(ANGLE);
        let floor = box_mesh(bounds([-6., -6., -2.], [8., 6., -0.65]), rotation);
        let path = on_coupon(
            &assembly,
            &[roof],
            rotation,
            None,
            &Turn { whole: false },
            &floor,
            BUDGET,
            |job, env| {
                let normal = Fixed(Unit3::new(rotation * Vec3::Z).unwrap());
                let job = OpInput {
                    policy: &normal,
                    ..job.clone()
                };
                let resolved = resolve(&job, env).unwrap();
                let (spans, _) = StandardLinker::new(options, Some(&stock))
                    .link_with_report(&resolved.passes, &job, env)
                    .unwrap();
                Toolpath {
                    op: job.op,
                    tool: job.tool,
                    spans,
                    tolerance: resolved.tolerance,
                }
            },
        );
        path.validate(&ValidateOptions {
            budget: BUDGET,
            axis_lever: assembly.reach(),
            ..ValidateOptions::default()
        })
        .unwrap();
        let moves: Vec<_> = fixed_moves(&path).collect();
        let first = moves.iter().position(|m| m.kind == MoveKind::Cut).unwrap();
        let last = moves.iter().rposition(|m| m.kind == MoveKind::Cut).unwrap();
        for (m, kind) in [
            (moves[first - 1], MoveKind::Ramp),
            (moves[last + 1], MoveKind::Lead),
        ] {
            assert_eq!(m.kind, kind);
            assert!(matches!(m.curve, Curve3::Helix { .. }), "{m:?}");
            let mut z = None;
            for i in 0..=16 {
                let p =
                    rotation.inverse() * m.curve.point_at(m.curve.length() * f64::from(i) / 16.);
                assert!(((p.x - 3.).hypot(p.y) - 3.).abs() < 1e-7 && p.y < 1e-7);
                if let Some(old) = z {
                    assert_eq!(p.z > old, kind == MoveKind::Lead);
                }
                z = Some(p.z);
            }
        }
    }
}

struct FinishPair(DQuat, FinishLink);
impl Pattern for FinishPair {
    fn generate(&self, _: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let axis = Unit3::new(self.0 * Vec3::Z).unwrap();
        let offset = 3. * Vec3::Y;
        Ok([[START, END], [END + offset, offset]]
            .into_iter()
            .enumerate()
            .map(|(i, points)| Pass::Poses {
                info: PassInfo {
                    finish_link: (i == 1).then_some(self.1),
                    ..PassInfo::cut(i as u32, 0.)
                },
                samples: Row::new(points.map(|p| self.0 * p), axis).0,
            })
            .collect())
    }
}

#[test]
fn a_curved_finish_step_needs_its_original_endpoints_and_a_clear_sweep() {
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    for tilt in [
        DQuat::IDENTITY,
        DQuat::from_rotation_y(std::f64::consts::FRAC_PI_2),
    ] {
        let stock = slab(tilt);
        let offer = FinishLink {
            from: 0,
            start: tilt * END,
            via: Some(tilt * Point3::new(5.25, 1.5, 0.)),
            end: tilt * (END + Vec3::Y * 3.),
        };
        let try_step = |link: FinishLink, fixtures: &[Aabb3], max, retract| {
            let mut options = ramp_options();
            options.transfers.cutting_step_max_length = max;
            options.transfers.full_retract_between_pieces = retract;
            let (path, _) = linked_pattern(
                &assembly,
                Some(&stock),
                fixtures,
                tilt,
                options,
                Some(&stock),
                &FinishPair(tilt, link),
            )
            .unwrap();
            let count = fixed_moves(&path)
                .filter(|m| m.kind == MoveKind::Lead && matches!(m.curve, Curve3::Arc { .. }))
                .count();
            assert_eq!(
                fixed_moves(&path)
                    .filter(|m| m.kind == MoveKind::Cut)
                    .count(),
                2
            );
            count
        };
        assert_eq!(try_step(offer, &[], 4., false), 1);
        // This clamp touches the proposed bend, well clear of both rows.
        let clamp = bounds([5.1, 1.4, -0.2], [5.4, 1.6, 0.35]);
        assert_eq!(try_step(offer, &[clamp], 4., false), 0);
        assert_eq!(try_step(offer, &[], 3.1, false), 0);
        assert_eq!(try_step(offer, &[], 4., true), 0);
        for altered in [
            FinishLink { from: 2, ..offer },
            FinishLink {
                start: offer.start + tilt * Vec3::X,
                ..offer
            },
            FinishLink {
                end: offer.end + tilt * Vec3::X,
                ..offer
            },
            FinishLink {
                via: offer.via.map(|p| p + tilt * Vec3::Z),
                ..offer
            },
        ] {
            assert_eq!(try_step(altered, &[], 4., false), 0);
        }
    }
}

#[test]
fn a_straight_finish_step_cuts_only_within_the_configured_reach() {
    let assembly = tool(CutterShape::Flat { diameter: 0.8 });
    let offer = FinishLink {
        from: 0,
        start: END,
        via: None,
        end: END + 3. * Vec3::Y,
    };
    let pattern = FinishPair(DQuat::IDENTITY, offer);
    let witness = END + Point3::new(0., 1.5, 0.05);
    for (top, cut_reach, stay_down, expected) in [
        (0.1, 0., None, None),
        (0.1, 2., None, None),
        (0.1, 3., Some(2.), None),
        (0.1, 3., None, Some(MoveKind::Lead)),
        (-0.5, 0., None, Some(MoveKind::Link)),
    ] {
        let blank = StockBlank::Box(bounds([-3., -3., -1.], [9., 4., top]));
        let stock = AnalyticStock::new(blank.clone(), BUDGET.total()).unwrap();
        let mut options = ramp_options();
        options.transfers.cutting_step_max_length = cut_reach;
        options.transfers.max_stay_down_distance = stay_down;
        options.transfers.direct_link_max_length = 4.;
        let (path, report) = linked_pattern(
            &assembly,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            options,
            Some(&stock),
            &pattern,
        )
        .unwrap();
        assert!(report.omitted.is_empty());
        let connector = fixed_moves(&path)
            .find(|motion| motion.curve.start() == offer.start && motion.curve.end() == offer.end)
            .map(|motion| motion.kind);
        assert_eq!(
            connector, expected,
            "top {top}, reach {cut_reach}, stay down {stay_down:?}"
        );
        assert_eq!(
            fixed_moves(&path)
                .filter(|m| m.kind == MoveKind::Cut)
                .count(),
            2
        );

        let stock = DexelStock::new(
            blank,
            DexelSettings {
                spacing: Some(0.05),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(stock.contains(witness), top > 0.);
        let mut tools = ToolTable::new();
        tools.insert(path.tool.clone(), assembly.clone());
        let result = stock
            .commit(
                &path,
                &tools,
                CommitOptions {
                    budget: BUDGET,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(result.last_commit().unwrap().collisions.is_empty());
        assert_eq!(result.contains(witness), top > 0. && expected.is_none());
    }
}

fn wall_drop() -> LinkOptions {
    let mut options = entry_options(Vec::new());
    options.stock.linking = StockLinking::Incoming;
    options.stock.finish = Some(FinishStockLimits {
        skin_mm: SKIN,
        max_depth_mm: SKIN,
        max_width_mm: 0.8,
    });
    options.transfers.drop_beside_stock_rim = 0.3;
    options.transfers.drop_approach_angle = Some(ANGLE);
    options
}

fn standing_wall(tilt: DQuat) -> DexelStock {
    DexelStock::new(
        StockBlank::Box(Aabb3::from_points([
            tilt * Point3::new(-3., -3., -1.),
            tilt * Point3::new(-0.85, 3., 3.5),
        ])),
        DexelSettings {
            spacing: Some(0.1),
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn wall_drop_enters_from_inside_only_above_the_skin() {
    let assembly = flat_with_shank(2., 4., 2., 5.);
    for tilt in [DQuat::IDENTITY, DQuat::from_xyzw(0.5, 0.5, 0.5, 0.5)] {
        let stock = standing_wall(tilt);
        let plan = |options| linked(&assembly, Some(&stock), &[], tilt, options).unwrap();
        let mut straight = wall_drop();
        straight.transfers.drop_approach_angle = None;
        let (baseline, old) = plan(straight);
        assert_eq!(old.pieces[0].entry, Some(EntrySelection::DropBesideStock));
        let (path, report) = plan(wall_drop());
        assert_eq!(report.pieces[0].entry, Some(EntrySelection::RampToDrop));
        let entry: Vec<_> = fixed_moves(&path)
            .take_while(|m| m.kind != MoveKind::Cut)
            .collect();
        let [.., column, ramp, plunge] = entry.as_slice() else {
            panic!("{entry:?}")
        };
        assert_eq!(column.kind, MoveKind::Link);
        assert_eq!(ramp.kind, MoveKind::Ramp);
        assert_eq!(plunge.kind, MoveKind::Plunge);
        let delta = tilt.inverse() * (ramp.curve.start() - ramp.curve.end());
        assert!(delta.z > 0. && delta.z <= delta.x * ANGLE.tan() + 1e-9);
        assert!(delta.y.abs() < 1e-9 && delta.x <= END.x);
        assert!((tilt.inverse() * ramp.curve.end()).z > 0.);
        let finish = |p: &Toolpath| {
            fixed_moves(p)
                .filter(|m| matches!(m.kind, MoveKind::Cut | MoveKind::Plunge))
                .map(|m| m.curve)
                .collect::<Vec<_>>()
        };
        let before = finish(&baseline);
        assert_eq!(finish(&path), before[before.len() - 2..]);
        replay(&path, &assembly, &stock);
    }
}

#[test]
fn wall_drop_keeps_explicit_entry_and_rejects_an_obstructed_column() {
    let stock = standing_wall(DQuat::IDENTITY);
    let assembly = flat_with_shank(2., 4., 2., 5.);
    let plan = |policy, fixtures: &[Aabb3]| {
        linked(&assembly, Some(&stock), fixtures, DQuat::IDENTITY, policy)
            .unwrap()
            .1
            .pieces[0]
            .entry
    };
    assert_eq!(plan(wall_drop(), &[]), Some(EntrySelection::RampToDrop));
    let mut explicit = wall_drop();
    explicit.entry.styles = vec![EntryStyle::Plunge];
    assert_eq!(plan(explicit, &[]), Some(EntrySelection::DropBesideStock));
    // The row at Z0 passes below this bridge. It blocks both shifted
    // columns during descent and leaves the original column untouched.
    let bridge = bounds([1.4, -0.5, 5.5], [3.0, 0.5, 6.]);
    assert_eq!(
        plan(wall_drop(), &[bridge]),
        Some(EntrySelection::DropBesideStock)
    );
}

#[test]
fn wall_drop_requires_engagement_and_clearance_evidence() {
    let assembly = flat_with_shank(2., 4., 2., 5.);
    let stock = standing_wall(DQuat::IDENTITY);
    let plan = |tool, view, options| linked(tool, Some(view), &[], DQuat::IDENTITY, options);
    // Approaching the wall laterally engages more of the flank than a
    // straight drop. Tightening the width must restore the vertical entry.
    let mut tight = wall_drop();
    tight.stock.finish.as_mut().unwrap().max_width_mm = 0.4;
    let (_, report) = plan(&assembly, &stock, tight).unwrap();
    assert_eq!(
        report.pieces[0].entry,
        Some(EntrySelection::DropBesideStock)
    );
    let shank = fluted(2., 1., 3.);
    let error = plan(&shank, &stock, wall_drop()).unwrap_err();
    assert_entry_failure(&error);
    assert_eq!(error.finding().code.as_str(), "plan.entry_holder");

    // No stock proof for the core, even though the same wall fits above.
    let analytic = AnalyticStock::new(
        StockBlank::Box(bounds([-3., -3., -1.], [-0.85, 3., 3.5])),
        BUDGET.total(),
    )
    .unwrap();
    assert_entry_failure(&plan(&assembly, &analytic, wall_drop()).unwrap_err());
}

#[test]
fn wall_drop_respects_retract_plane_lead_and_feed_edits() {
    let assembly = flat_with_shank(2., 4., 2., 5.);
    let stock = standing_wall(DQuat::IDENTITY);
    let rows = Rows(vec![
        Row::new([START, END], Unit3::Z),
        Row::new([Vec3::Y, END + Vec3::Y], Unit3::Z),
    ]);
    let run = |options| {
        linked_pattern(
            &assembly,
            Some(&stock),
            &[],
            DQuat::IDENTITY,
            options,
            None,
            &rows,
        )
        .unwrap()
    };
    let mut options = wall_drop();
    options.transfers.full_retract_between_pieces = true;
    options.clearance.minimum_transfer_plane_point = Some(8. * Vec3::Z);
    let feeds = MoveFeeds {
        cut: 120.,
        lead: 100.,
        plunge: 50.,
        ramp: 65.,
        link: 180.,
        retract: 200.,
        rapid: None,
    };
    let timing = chipwise_camcore::link::TimingLog::new(feeds);
    options.runtime.timing_log = Some(timing.clone());
    let (path, report) = run(options.clone());
    assert_eq!(report.pieces.len(), 2);
    assert!(
        report
            .pieces
            .iter()
            .all(|p| p.entry == Some(EntrySelection::RampToDrop))
    );
    let between = fixed_moves(&path)
        .skip_while(|m| m.kind != MoveKind::Cut)
        .skip(1)
        .take_while(|m| m.kind != MoveKind::Cut);
    let mut raised = false;
    for m in between {
        let (from, to) = (m.curve.start(), m.curve.end());
        if from.y != to.y {
            assert!(from.z.min(to.z) >= 8.);
            raised = true;
        }
    }
    assert!(raised);
    assert!(timing.holds(feeds));
    assert!(!timing.holds(MoveFeeds {
        link: feeds.ramp,
        ..feeds
    }));
    options.leads.inbound = vec![LeadStyle::PerpendicularLine { length: 0.5 }];
    let (_, with_lead) = run(options);
    assert!(
        with_lead
            .pieces
            .iter()
            .all(|p| p.entry != Some(EntrySelection::RampToDrop))
    );
}
