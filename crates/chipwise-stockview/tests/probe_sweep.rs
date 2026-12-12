mod support;

use chipwise_contact::{LinearMove, ToolPose};
use chipwise_geom::{Point3, Unit3, Vec3};
use chipwise_stockview::{
    AnalyticStock, Assembly, CommitOptions, DexelStock, Presence, Region, StockBlank, StockView,
    swept_stock_clear, swept_stock_probe,
};
use std::sync::Arc;
use support::*;

/// A depth in the upper half of its ray cell, where a section read at the
/// cut plane shows the whole floor as standing.
const FLOOR: f64 = 7.0486;

fn blank() -> StockBlank {
    StockBlank::Box(bounds(Point3::ZERO, p(20.0, 20.0, 10.0)))
}

/// A 20 mm square blank with the square from 4 to 16 mm faced down to
/// [FLOOR], leaving a rim up to Z10 all round.
fn faced() -> Arc<dyn StockView> {
    let stock = DexelStock::new(blank(), settings(0.14)).unwrap();
    let tools = table(&[("flat", flat(3.0, 8.0))]);
    let rows = raster(
        p(7.0, 7.0, FLOOR),
        Vec3::new(6.0, 0.0, 0.0),
        Vec3::new(0.0, 6.0, 0.0),
        7,
    );
    stock
        .commit_prepared(
            &path("face", "flat", vec![lines(Unit3::Z, &rows)]),
            &tools,
            CommitOptions::default(),
        )
        .unwrap()
}

fn probe(
    stock: &dyn StockView,
    tool: &Assembly,
    from: Point3,
    to: Point3,
    cutting: bool,
    margin: f64,
) -> Presence {
    let pose = |tip| ToolPose {
        tip,
        axis: Unit3::Z,
    };
    let motion = LinearMove::new(pose(from), pose(to), tool).unwrap();
    swept_stock_probe(stock, &motion, tool, cutting, margin)
}

fn boxes(stock: &dyn StockView, tool: &Assembly, from: Point3, to: Point3) -> bool {
    let pose = |tip| ToolPose {
        tip,
        axis: Unit3::Z,
    };
    let motion = LinearMove::new(pose(from), pose(to), tool).unwrap();
    swept_stock_clear(stock, &motion, tool, false, 0.0)
}

#[test]
fn travel_over_a_floor_it_just_cut_is_proved_clear() {
    let stock = faced();
    let tool = flat(1.0, 5.0);
    let [from, to] = [p(7.0, 7.0, FLOOR), p(13.0, 12.0, FLOOR)];
    assert_eq!(
        probe(stock.as_ref(), &tool, from, to, false, 0.0),
        Presence::Clear
    );
    // The box certificate cannot prove a move that rests on the floor.
    assert!(!boxes(stock.as_ref(), &tool, from, to));
    // Below the floor the cutter is in stock, and the probe says so.
    let [from, to] = [p(7.0, 7.0, FLOOR - 0.2), p(13.0, 12.0, FLOOR - 0.2)];
    assert!(matches!(
        probe(stock.as_ref(), &tool, from, to, false, 0.0),
        Presence::Material { .. }
    ));
}

#[test]
fn the_margin_widens_the_tool_in_every_direction() {
    let stock = faced();
    let tool = flat(1.0, 5.0);
    // The pocket wall is at X4. The cutter's edge runs 0.5 mm from it, and
    // its end 0.5 mm above the floor.
    let [from, to] = [p(5.5, 7.0, FLOOR + 0.5), p(5.5, 13.0, FLOOR + 0.5)];
    let at = |margin| probe(stock.as_ref(), &tool, from, to, false, margin);
    assert_eq!(at(0.0), Presence::Clear);
    assert_eq!(at(0.3), Presence::Clear);
    assert!(matches!(at(0.7), Presence::Material { .. }));
    assert_eq!(at(f64::NAN), Presence::Unknown);
}

/// Stock found in a sweep comes with where along the move the tool holds
/// it. A cutter run into the pocket wall holds its witness at that point of
/// the move: the witness is within the cutter's radius of the tool axis
/// there, and within its flute.
#[test]
fn stock_found_in_a_sweep_says_where_along_the_move() {
    let stock = faced();
    let tool = flat(1.0, 5.0);
    // Toward the wall at X4, half a millimetre above the floor. The
    // cutter's edge reaches the wall five eighths of the way along.
    let [from, to] = [p(10.0, 10.0, FLOOR + 0.5), p(2.0, 10.0, FLOOR + 0.5)];
    let Presence::Material {
        witness,
        depth_mm,
        fraction,
    } = probe(stock.as_ref(), &tool, from, to, false, 0.0)
    else {
        panic!("the move runs into the wall");
    };
    let fraction = fraction.expect("a sweep says where");
    assert!((0.625..=1.0).contains(&fraction), "{fraction}");
    assert!(depth_mm > 0.0);
    let tip = from.lerp(to, fraction);
    let offset = witness - tip;
    assert!(
        offset.truncate().length() <= 1.0 + 1e-9,
        "{witness:?} at {tip:?}"
    );
    assert!((0.0..=5.0).contains(&offset.z), "{witness:?} at {tip:?}");
    assert!(witness.x <= 4.0 + 0.14, "{witness:?} is in the wall");
}

#[test]
fn a_cutting_move_only_has_to_clear_what_cannot_cut() {
    let stock = faced();
    // 2 mm of flute under a shank of the same diameter.
    let tool = flat(1.0, 2.0);
    // Across the rim, 1 mm below its top: the flute is in the rim and the
    // shank passes over it.
    let [from, to] = [p(-3.0, 10.0, 9.0), p(2.0, 10.0, 9.0)];
    assert_eq!(
        probe(stock.as_ref(), &tool, from, to, true, 0.0),
        Presence::Clear
    );
    assert!(matches!(
        probe(stock.as_ref(), &tool, from, to, false, 0.0),
        Presence::Material { .. }
    ));
    // 3 mm below the rim's top the shank is in it too.
    let [from, to] = [p(-3.0, 10.0, 7.0), p(2.0, 10.0, 7.0)];
    assert!(matches!(
        probe(stock.as_ref(), &tool, from, to, true, 0.0),
        Presence::Material { .. }
    ));
}

/// A tilted tool is tested on the stock's rays too. The rim of its end
/// dips 0.6 mm below its tip: 0.62 mm over the floor it is clear, which the
/// boxes round the sweep cannot prove, and resting on the floor it is in it.
#[test]
fn a_tilted_tool_is_tested_exactly() {
    let stock = faced();
    let tool = flat(1.0, 5.0);
    let tilted = Unit3::new(Vec3::new(0.0, 0.6, 0.8)).unwrap();
    let motion = |z: f64| {
        let pose = |x: f64| ToolPose {
            tip: p(x, 10.0, z),
            axis: tilted,
        };
        LinearMove::new(pose(7.0), pose(13.0), &tool).unwrap()
    };
    assert_eq!(
        swept_stock_probe(stock.as_ref(), &motion(14.0), &tool, false, 0.0),
        Presence::Clear
    );
    assert_eq!(
        swept_stock_probe(stock.as_ref(), &motion(FLOOR + 0.62), &tool, false, 0.0),
        Presence::Clear
    );
    assert!(!boxes_tilted(stock.as_ref(), &motion(FLOOR + 0.62), &tool));
    assert!(matches!(
        swept_stock_probe(stock.as_ref(), &motion(FLOOR), &tool, false, 0.0),
        Presence::Material { .. }
    ));
}

fn boxes_tilted(stock: &dyn StockView, motion: &LinearMove, tool: &Assembly) -> bool {
    swept_stock_clear(stock, motion, tool, false, 0.0)
}

#[test]
fn moves_the_exact_test_does_not_cover_fall_back_to_the_boxes() {
    let tool = flat(1.0, 5.0);
    // A stock with no exact test answers with the boxes.
    let analytic = AnalyticStock::new(blank(), 0.01).unwrap();
    let [high, inside] = [14.0, 5.0].map(|z| {
        probe(
            &analytic,
            &tool,
            p(7.0, 7.0, z),
            p(13.0, 12.0, z),
            false,
            0.0,
        )
    });
    assert_eq!(high, Presence::Clear);
    assert_eq!(inside, Presence::Unknown);
}

#[test]
fn a_tool_thinner_than_the_ray_spacing_is_never_proved_clear_in_stock() {
    let stock = faced();
    let needle = flat(0.04, 5.0);
    // Inside the solid rim.
    let answer = probe(
        stock.as_ref(),
        &needle,
        p(2.0, 2.0, 5.0),
        p(2.0, 3.0, 5.0),
        false,
        0.0,
    );
    assert_eq!(answer, Presence::Unknown);
}

#[test]
fn history_requires_a_cut_even_when_a_box_is_clear() {
    let initial = DexelStock::new(blank(), settings(0.14)).unwrap();
    let stock = faced();
    let outside = bounds(p(25.0, 25.0, 8.0), p(26.0, 26.0, 9.0));
    assert!(stock.probe(&Region::Box(outside), 0.0).is_clear());
    assert_eq!(
        stock.probe(&Region::CutHistoryBox(outside), 0.0).presence,
        Presence::Unknown
    );

    let center = p(10.0, 10.0, 9.0);
    for half in [Vec3::ZERO, Vec3::splat(0.1)] {
        let history = Region::CutHistoryBox(bounds(center - half, center + half));
        assert_eq!(initial.probe(&history, 0.0).presence, Presence::Unknown);
        assert!(stock.probe(&history, 0.0).is_clear());
    }
}

#[test]
fn a_slight_tilt_cuts_below_a_tangent_tip_but_rotation_roundoff_does_not() {
    let stock = DexelStock::new(blank(), settings(0.14)).unwrap();
    let skim = |x, tolerance| {
        let axis = Unit3::new(Vec3::new(x, 0.0, 1.0)).unwrap();
        stock.probe(
            &Region::FlatCutterSweep {
                from: p(10.0, 7.0, 10.0),
                to: p(10.0, 13.0, 10.0),
                axis,
                radius: 2.0,
                flute: 4.0,
            },
            tolerance,
        )
    };
    assert!(skim(0.0, 1e-6).is_clear());
    assert_eq!(skim(1e-14, 1e-6), skim(0.0, 1e-6));
    // The axial component differs from one by less than 1e-9 but the
    // tilted tip reaches 20 nm below the stock surface at its rim.
    assert!(matches!(
        skim(1e-5, 1e-6).presence,
        Presence::Material { .. }
    ));
    for tolerance in [0.0, -1.0, f64::NAN] {
        assert_eq!(skim(1e-5, tolerance).presence, Presence::Unknown);
    }
}
