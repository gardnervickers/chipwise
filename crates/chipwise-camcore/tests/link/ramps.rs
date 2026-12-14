use super::*;
use chipwise_camcore::{link::FinishStockLimits, pattern::EntryRunway};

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
