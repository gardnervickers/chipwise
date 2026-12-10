use chipwise_camcheck::{Case, Tier};
use chipwise_camcore::{axis::Fixed, link::EntryStyle};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Curve3, Point3, Unit3};
use chipwise_ops_prismatic::contour::{
    DEFAULT_RAMP_ANGLE_DEG, StockContour, StockCutting, TabPlacement, TabShape, Tabs,
};
use chipwise_stockview::{
    CommitOptions, DexelSettings, DexelStock, EngagementDensity, StockBlank, ToolTable,
};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath};

use super::{
    coupons,
    oracle::{self, Run, cuts, plan, verify},
};

const STOCK_CUTTING: StockCutting = StockCutting {
    finish_stepover: 0.3,
    rough_stepover: 0.8,
    rough_stepdown: 2.0,
    rough_feed: 180.0,
    slot_stepdown: 0.5,
    slot_feed: 120.0,
};

#[test]
fn stock_roughing_caps_engagement_and_preserves_the_wall_and_floor() {
    let (mut case, contour) = coupons::roughing_boss(7.5);
    let mut run = Run::xyz();
    run.entry[0] = EntryStyle::FromOutsideStock { max_distance: 30.0 };
    let (path, elapsed) = oracle::plan_stock(&case, &contour, STOCK_CUTTING, &run).unwrap();
    engagement_gate(&case, &path).unwrap();
    let report = verify(&mut case, path, &run, &["wall"], Tier::Fast, elapsed);
    oracle::baseline("stock-roughing", &report);

    let finish_only = plan(&case, &contour, &run, &Fixed(Unit3::Z), &oracle::plane()).unwrap();
    let error = engagement_gate(&case, &finish_only).expect_err("skipping roughing must fail");
    assert!(error.contains("slot depth"), "{error}");
    eprintln!("stock-roughing mutation: {error}");
}

#[test]
fn stock_entry_ramp_preserves_short_tab_transitions() {
    let (case, mut contour) = coupons::roughing_boss(5.0);
    let tab_height = 1.7;
    contour.tabs = Some(Tabs {
        placement: TabPlacement::Count(6),
        shape: TabShape::Rectangle,
        width: 2.0,
        height: tab_height,
        corner_clearance: 0.0,
        seam_clearance: 0.0,
        on_finishing: true,
    });
    let (path, _) = oracle::plan_stock(&case, &contour, STOCK_CUTTING, &Run::xyz()).unwrap();
    let has_cut_at = |depth: f64| {
        cuts(&path).any(|movement| {
            (movement.curve.start().z - depth).abs() < 1e-8
                && (movement.curve.end().z - depth).abs() < 1e-8
        })
    };
    assert!(has_cut_at(contour.floor));
    assert!(has_cut_at(contour.floor + tab_height));
}

/// A blank that runs well past the part is a plate the part is cut out of,
/// and holding tabs need stock left standing to hold on to. Either way the
/// profile cuts one slot round the part, a cutter wide, and leaves the rest
/// of the blank: nothing cuts farther from the wall than the slot.
#[test]
fn a_plate_or_a_tabbed_profile_is_cut_out_with_one_slot() {
    let tool_radius = 2.0;
    let slot = 5.0 + 2.0 * tool_radius + STOCK_CUTTING.finish_stepover;
    let farthest = |path: &Toolpath| {
        cuts(path)
            .flat_map(|cut| [cut.curve.start(), cut.curve.end()])
            .map(|point| point.truncate().length() + tool_radius)
            .fold(0.0, f64::max)
    };

    // 12 mm of stock all round a 4 mm cutter.
    let (case, contour) = coupons::roughing_boss(12.0);
    let (path, _) = oracle::plan_stock(&case, &contour, STOCK_CUTTING, &Run::xyz()).unwrap();
    let reach = farthest(&path);
    assert!(
        (slot - 0.05..=slot + 0.05).contains(&reach),
        "the plate is cut out to {reach} mm from the centre, not a {slot} mm slot"
    );

    // 5 mm of stock is cleared to its edge, unless tabs have to hold the part.
    let (case, mut contour) = coupons::roughing_boss(5.0);
    let (path, _) = oracle::plan_stock(&case, &contour, STOCK_CUTTING, &Run::xyz()).unwrap();
    assert!(farthest(&path) > slot + 1.0, "{}", farthest(&path));
    contour.tabs = Some(Tabs {
        placement: TabPlacement::Count(4),
        shape: TabShape::Rectangle,
        width: 2.0,
        height: 1.0,
        corner_clearance: 0.0,
        seam_clearance: 0.0,
        on_finishing: true,
    });
    let (path, _) = oracle::plan_stock(&case, &contour, STOCK_CUTTING, &Run::xyz()).unwrap();
    let reach = farthest(&path);
    assert!(
        (slot - 0.05..=slot + 0.05).contains(&reach),
        "the tabbed profile cuts to {reach} mm from the centre, not a {slot} mm slot"
    );
}

#[test]
fn stock_within_finishing_stepover_keeps_the_finishing_only_path() {
    let (case, contour) = coupons::roughing_boss(0.2);
    let run = Run::xyz();
    let (path, _) = oracle::plan_stock(&case, &contour, STOCK_CUTTING, &run).unwrap();
    let finish_only = plan(&case, &contour, &run, &Fixed(Unit3::Z), &oracle::plane()).unwrap();
    assert!(
        serde_json::to_vec(&path).unwrap() == serde_json::to_vec(&finish_only).unwrap(),
        "near-net blank changed the finishing-only path ({} vs {} cuts)",
        cuts(&path).count(),
        cuts(&finish_only).count()
    );
}

#[test]
fn in_process_stock_within_finishing_stepover_needs_no_roughing() {
    let (case, contour) = coupons::roughing_boss(10.0);
    // Independently sweep away the outer collar to leave 0.15 mm on the boss.
    let mut clearing = case.tools[0].clone();
    clearing.definition.id = "clearing-tool".into();
    clearing.definition.geometry.diameter = Some(12.0);
    clearing.definition.geometry.shank_diameter = Some(12.0);
    let tool = ToolId(clearing.definition.id.clone());
    let radius = 11.15;
    let depth = contour.floor - 0.1;
    let a = Point3::new(radius, 0.0, depth);
    let b = Point3::new(-radius, 0.0, depth);
    let path = Toolpath {
        op: OpId("prior-roughing".into()),
        tool: tool.clone(),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: [(a, radius, b), (b, -radius, a)]
                .into_iter()
                .map(|(from, y, to)| Move {
                    curve: Curve3::arc_through(from, Point3::new(0.0, y, depth), to, 1e-8).unwrap(),
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(180.0),
                    tag: Default::default(),
                })
                .collect(),
        }],
        tolerance: Default::default(),
    };
    let mut tools = ToolTable::new();
    tools.insert(tool, clearing.assembly().unwrap());
    let stock = incoming_cylinder(&case, 0.1)
        .commit(&path, &tools, CommitOptions::default())
        .unwrap();
    let run = Run::xyz();
    let finish_only = oracle::plan_in_process(&case, &contour, &contour, &run, &stock).unwrap();
    let stock_aware = oracle::plan_in_process(
        &case,
        &contour,
        &contour.from_stock(STOCK_CUTTING),
        &run,
        &stock,
    )
    .unwrap();
    assert!(
        stock_aware == finish_only,
        "near-net in-process stock changed the finishing-only path ({} vs {} cuts)",
        cuts(&stock_aware).count(),
        cuts(&finish_only).count()
    );
}

/// The stock a profile is planned on can stand lower than the top the
/// profile is given, which is the top of the blank: an earlier cut took it
/// down. Here a wide cutter has taken the whole blank down 2.5 mm.
///
/// The profile's cutting levels start at the stock that is there, so no
/// level is cut in the air above it. Its ramps start just above that stock
/// too, because the stock proves the cutter clear where each would start.
/// Told to enter in the open, the same profile starts its ramps above the
/// top it was given: the way in that needs no proof, which the application
/// falls back to when the linker finds none from the low start, as on the
/// default bracket job (#203).
#[test]
fn levels_and_ramps_start_at_the_stock_when_it_proves_the_start_clear() {
    let (case, contour) = coupons::roughing_boss(5.0);
    let stock_top = contour.top - 2.5;
    // One short pass of a cutter wider than the blank.
    let mut wide = case.tools[0].clone();
    wide.definition.id = "wide-tool".into();
    wide.definition.geometry.diameter = Some(24.0);
    wide.definition.geometry.shank_diameter = Some(24.0);
    let tool = ToolId(wide.definition.id.clone());
    let lowered = Toolpath {
        op: OpId("earlier-cut".into()),
        tool: tool.clone(),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![Move {
                curve: Curve3::line(
                    Point3::new(-1.0, 0.0, stock_top),
                    Point3::new(1.0, 0.0, stock_top),
                )
                .unwrap(),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(180.0),
                tag: Default::default(),
            }],
        }],
        tolerance: Default::default(),
    };
    let mut tools = ToolTable::new();
    tools.insert(tool, wide.assembly().unwrap());
    let stock = incoming_cylinder(&case, 0.1)
        .commit(&lowered, &tools, CommitOptions::default())
        .unwrap();

    let mut run = Run::xyz();
    run.entry[0] = EntryStyle::FromOutsideStock { max_distance: 30.0 };
    // The highest level cut, and the highest point of any ramp.
    let heights = |path: &Toolpath| {
        let highest = |kind: MoveKind| {
            path.spans
                .iter()
                .flat_map(|span| match span {
                    Span::ConstantAxis { moves, .. } => moves.as_slice(),
                    _ => &[],
                })
                .filter(|movement| movement.kind == kind)
                .flat_map(|movement| [movement.curve.start().z, movement.curve.end().z])
                .fold(f64::NEG_INFINITY, f64::max)
        };
        (highest(MoveKind::Cut), highest(MoveKind::Ramp))
    };

    let low = contour.from_stock(STOCK_CUTTING);
    let path = oracle::plan_in_process(&case, &contour, &low, &run, &stock).unwrap();
    let (cut, ramp) = heights(&path);
    assert!(
        cut < stock_top - 0.1,
        "a level is cut at Z{cut}, above stock that stands to Z{stock_top}"
    );
    assert!(low.started_low());
    assert!(
        (stock_top + 0.5 - 1e-9..=stock_top + 1.0 + 1e-9).contains(&ramp),
        "ramps start at Z{ramp}, not just above stock that stands to Z{stock_top}"
    );

    let open = low.with_open_entries();
    let path = oracle::plan_in_process(&case, &contour, &open, &run, &stock).unwrap();
    let (cut, ramp) = heights(&path);
    assert!(cut < stock_top - 0.1, "a level is cut at Z{cut}");
    assert!(!open.started_low());
    assert!(
        ramp >= contour.top,
        "ramps start at Z{ramp}, inside the blank's box (top Z{})",
        contour.top
    );
}

/// A ring cut all the way round at one level leaves a slot for the next
/// level to start in. Each later ramp starts half a millimetre above the
/// floor its ring was last cut to and not above the top of the stock, so
/// no roughing ramp comes down more than one step and that half
/// millimetre: 2.5 mm here, where the stock is 4 mm deep. The linker
/// reaches the low start by the proof that the tool has been there.
#[test]
fn a_level_ramps_down_from_the_level_before_it() {
    let (case, contour) = coupons::roughing_boss(5.0);
    let stock = incoming_cylinder(&case, 0.1);
    let mut run = Run::xyz();
    run.entry[0] = EntryStyle::FromOutsideStock { max_distance: 30.0 };
    let low = contour.from_stock(STOCK_CUTTING);
    let path = oracle::plan_in_process(&case, &contour, &low, &run, &stock).unwrap();
    assert!(low.started_low());
    // Each unbroken run of ramp moves, as the heights it starts and ends at.
    let mut ramps: Vec<(f64, f64)> = Vec::new();
    let mut ramping = false;
    for span in &path.spans {
        let Span::ConstantAxis { moves, .. } = span else {
            continue;
        };
        for movement in moves {
            let (from, to) = (movement.curve.start().z, movement.curve.end().z);
            match (movement.kind == MoveKind::Ramp, ramping) {
                (true, true) => ramps.last_mut().unwrap().1 = to,
                (true, false) => ramps.push((from, to)),
                (false, _) => {}
            }
            ramping = movement.kind == MoveKind::Ramp;
        }
    }
    // The last ramp is the finishing pass's. Its ring lies nearer the wall
    // than any roughing ring, where no level has cut, so it comes down
    // from above the stock.
    let (finishing, roughing) = ramps.split_last().unwrap();
    assert!(finishing.0 > contour.top && (finishing.1 - contour.floor).abs() < 1e-9);
    assert!(roughing.len() > 4, "{roughing:?}");
    for (from, to) in roughing {
        assert!(
            from - to <= STOCK_CUTTING.rough_stepdown + 0.5 + 1e-9,
            "a roughing ramp comes down from Z{from} to Z{to}"
        );
    }
}

/// Ramps onto closed rings come down at the profile's ramp angle: 8 degrees
/// unless the operation sets another (#250).
#[test]
fn ramps_follow_the_ramp_angle() {
    let (case, contour) = coupons::roughing_boss(5.0);
    let stock = incoming_cylinder(&case, 0.1);
    let mut run = Run::xyz();
    run.entry[0] = EntryStyle::FromOutsideStock { max_distance: 30.0 };
    // Descent per mm along, over every ramp move.
    let slopes = |pattern: &StockContour<'_>| {
        let path = oracle::plan_in_process(&case, &contour, pattern, &run, &stock).unwrap();
        path.spans
            .iter()
            .flat_map(|span| match span {
                Span::ConstantAxis { moves, .. } => moves.as_slice(),
                _ => &[],
            })
            .filter(|movement| movement.kind == MoveKind::Ramp)
            .map(|movement| {
                let (a, b) = (movement.curve.start(), movement.curve.end());
                (a.z - b.z)
                    / (movement.curve.length() * movement.curve.length()
                        - (a.z - b.z) * (a.z - b.z))
                        .sqrt()
            })
            .collect::<Vec<_>>()
    };
    for (pattern, degrees) in [
        (contour.from_stock(STOCK_CUTTING), DEFAULT_RAMP_ANGLE_DEG),
        (
            contour
                .from_stock(STOCK_CUTTING)
                .with_ramp_angle(16_f64.to_radians()),
            16.0,
        ),
    ] {
        let slopes = slopes(&pattern);
        let expected = chipwise_trig::tan(degrees.to_radians());
        assert!(!slopes.is_empty());
        for slope in slopes {
            assert!((slope - expected).abs() < 1e-6, "{degrees}: {slope}");
        }
    }
}

fn incoming_cylinder(case: &Case, spacing: f64) -> DexelStock {
    let StockShape::Cylinder { start, end, radius } = case.stock else {
        panic!("expected cylindrical stock");
    };
    DexelStock::new(
        StockBlank::Cylinder {
            start: start.into(),
            end: end.into(),
            radius,
        },
        DexelSettings {
            spacing: Some(spacing),
            finish_tolerance: case.tolerance_mm,
        },
    )
    .unwrap()
}

fn engagement_gate(case: &Case, path: &Toolpath) -> Result<(), String> {
    let spacing = 0.10;
    let density = EngagementDensity {
        angular_samples: 24,
        axial_step_mm: 0.125,
        path_step_mm: Some(0.6),
    };
    let incoming = incoming_cylinder(case, spacing);
    let mut tools = ToolTable::new();
    tools.insert(path.tool.clone(), case.tools[0].assembly().unwrap());
    let (_, samples) = incoming
        .commit_with_engagement(path, &tools, CommitOptions::default(), density)
        .unwrap();
    // For this circular coupon the first ring is the outermost cutting radius.
    let first_ring = cuts(path)
        .map(|cut| cut.curve.start().truncate().length())
        .max_by(f64::total_cmp)
        .unwrap();
    let radial_limit = STOCK_CUTTING.rough_stepover + case.tolerance_mm;
    let slot_limit = STOCK_CUTTING.slot_stepdown + density.axial_step_mm / 2.0;
    let mut max_radial_after_first = 0.0_f64;
    let mut max_slot_depth = 0.0_f64;
    for sample in samples {
        if sample.engagement.ae_mm.is_none() {
            continue;
        }
        let tip = sample.pose.tip;
        let on_first_ring = tip.truncate().length() >= first_ring - spacing;
        let mut ae = 0.0_f64;
        let mut deepest = f64::INFINITY;
        let mut shallowest = f64::NEG_INFINITY;
        for band in sample.engagement.bands {
            // Face bands describe axial cutting on a ramp. Radial immersion
            // is measured on the cylindrical flank.
            if band.axial_mm[0] == band.axial_mm[1] {
                continue;
            }
            let angle = band
                .angles
                .iter()
                .map(|interval| interval.end_rad - interval.start_rad)
                .sum::<f64>()
                .min(std::f64::consts::PI);
            let width = band.radius_mm * (1.0 - angle.cos());
            ae = ae.max(width);
            if width > radial_limit {
                deepest = deepest.min(band.axial_mm[0]);
                shallowest = shallowest.max(band.axial_mm[1]);
            }
        }
        if !on_first_ring {
            max_radial_after_first = max_radial_after_first.max(ae);
        }
        if ae > radial_limit {
            let ap = shallowest - deepest;
            if ap > slot_limit {
                return Err(format!(
                    "slot depth {ap:.3} mm > {slot_limit:.3} mm at {tip} (ae {ae:.3} mm)"
                ));
            }
            if !on_first_ring {
                return Err(format!(
                    "radial engagement {ae:.3} mm > {radial_limit:.3} mm after the first ring at {tip}"
                ));
            }
            max_slot_depth = max_slot_depth.max(ap);
        }
    }
    eprintln!(
        "stock-roughing: maximum radial engagement after first ring {max_radial_after_first:.3} mm, maximum slot depth {max_slot_depth:.3} mm"
    );
    Ok(())
}
