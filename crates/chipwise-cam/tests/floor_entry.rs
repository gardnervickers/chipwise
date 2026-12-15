//! How a floor finish gets down to the floor of a pocket that roughing has
//! opened, on the boss pocket coupon of
//! `cam/fixtures/coupons/make_coupons.py`: a 34 x 24 mm pocket 4 mm deep
//! with a 6 mm boss standing in it.

use chipwise_cam::spec::OpKind;
use chipwise_toolpath::{MoveKind, Span};

#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/wavefront.rs"]
mod wavefront;

use coupon::{Coupon, outcome, suggested};

const BOSS_POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/boss-pocket.step");

/// The boss breaks the floor's rows, and the loop round it is entered on
/// its own. That loop runs beside walls that still carry their allowance,
/// so no start on it is open air below the top of the stock. The tool used
/// to ramp down along the loop from the top of the stock, 103 mm of ramp
/// in a spiral round the boss. It now drops straight down beside the wall:
/// the pocket is 4 mm deep under 1 mm of stock, so all the entry travel of the
/// floor finish together is two drops of less than 5 mm, one to the rows
/// and one to the loop, less what of them is fed through air as a link.
#[test]
fn a_floor_loop_beside_a_wall_is_entered_by_a_drop_not_a_spiral() {
    let coupon = Coupon::open(BOSS_POCKET);
    let ops = &coupon.suggested.operations;
    let floor = ops
        .iter()
        .find(|op| op.kind == OpKind::FlatFinish && op.name.starts_with("Finish floor"))
        .expect("the pocket floor is suggested a finish")
        .id
        .clone();
    let planned = coupon.plan(
        ops.iter()
            .filter(|op| ["facing", "roughing"].contains(&op.kind.as_str()) || op.id == floor)
            .map(|op| suggested(&op.id))
            .collect(),
    );
    let finished = outcome(&planned, &floor);
    assert_eq!(finished["status"], "planned", "{}", finished["reason"]);
    let path = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .find(|path| path.op.0 == floor)
        .unwrap();
    let entered: f64 = path
        .spans
        .iter()
        .flat_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.as_slice(),
            _ => &[],
        })
        .filter(|motion| matches!(motion.kind, MoveKind::Ramp | MoveKind::Plunge))
        .map(|motion| motion.curve.length())
        .sum();
    assert!(
        entered > 0.0 && entered < 10.0,
        "the floor finish descends {entered:.1} mm"
    );
}

/// Roughing that leaves `allowance` mm of `key` stock, more than a finish
/// takes but within what the cutter can, still lets the coupon's suggested
/// `kind` finish plan, and the finish says where the extra stock stood.
fn finishes_through(
    step: &[u8],
    key: &str,
    allowance: f64,
    kind: &str,
    name: &str,
) -> serde_json::Value {
    let coupon = Coupon::open(step);
    let ops = &coupon.suggested.operations;
    let finish = ops
        .iter()
        .find(|op| op.kind.as_str() == kind && op.name.starts_with(name))
        .unwrap_or_else(|| panic!("no suggested {name}"))
        .id
        .clone();
    let mut job = coupon.job(
        ops.iter()
            .filter(|op| ["facing", "roughing"].contains(&op.kind.as_str()) || op.id == finish)
            .map(|op| suggested(&op.id))
            .collect(),
    );
    for op in job
        .operations
        .iter_mut()
        .filter(|op| op.kind == OpKind::Roughing && op.enabled)
    {
        op.overrides
            .insert(key.into(), serde_json::json!(allowance));
    }
    let planned = coupon.plan_with(&mut chipwise_cam::Planner::default(), job);
    let finished = outcome(&planned, &finish);
    assert_eq!(finished["status"], "planned", "{finished}");
    let op = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == finish)
        .unwrap();
    let warning = &op.readouts[chipwise_cam::engine::FINISH_STOCK_WARNING];
    let notes: Vec<_> = planned.readiness["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["kind"] == "finish_engagement" && n["target"]["op"] == finish)
        .collect();
    assert_eq!(notes.len(), 1, "{notes:?}");
    let note = notes[0];
    assert_eq!(note["severity"], "warning");
    assert_eq!(note["diagnostic"], *warning);
    assert_eq!(note["target"]["setup"], op.setup);
    assert_eq!(note["diagnostic"]["at"]["frame"], "setup");
    assert!(
        note["text"].as_str().is_some_and(
            |text| text.starts_with("Incoming stock stands ") && text.contains(" setup X")
        ),
        "{note}"
    );
    warning.clone()
}

fn check_depth(diagnostic: &serde_json::Value, limit: f64, checked: f64, stock: f64) {
    assert_eq!(diagnostic["code"], "finish_stock", "{diagnostic}");
    assert_eq!(diagnostic["finishStockLimit"], "depth");
    assert_eq!(diagnostic["finishStockLimitMm"], limit);
    assert!((diagnostic["finishStockCheckedLimitMm"].as_f64().unwrap() - checked).abs() < 1e-10);
    let observed = diagnostic["finishStockObservedMm"].as_f64().unwrap();
    assert!((observed - stock).abs() < 0.1, "{diagnostic}");
}

/// 1 mm left on the floor plans the floor finish with a warning. With no
/// roughing at all the 4 mm over the floor is past what a finish can take,
/// and the floor finish is refused.
#[test]
fn a_floor_finish_plans_through_extra_stock_and_refuses_an_unroughed_floor() {
    let warning = finishes_through(
        BOSS_POCKET,
        "bottom_allowance_mm",
        1.0,
        "flat_finish",
        "Finish floor",
    );
    // A successful retry reports the stock above the requested finish limit.
    check_depth(&warning, 0.2, 0.3, 1.0);
    let coupon = Coupon::open(BOSS_POCKET);
    let ops = &coupon.suggested.operations;
    let floor = ops
        .iter()
        .find(|op| op.kind == OpKind::FlatFinish && op.name.starts_with("Finish floor"))
        .unwrap()
        .id
        .clone();
    let planned = coupon.plan(
        ops.iter()
            .filter(|op| op.kind == OpKind::Facing || op.id == floor)
            .map(|op| suggested(&op.id))
            .collect(),
    );
    let refused = outcome(&planned, &floor);
    assert_eq!(refused["status"], "refused", "{refused}");
    assert!(
        !planned.readiness["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["kind"] == "finish_engagement" && n["target"]["op"] == floor)
    );
    // The retry still measured excess at entry above the 12 mm cutter's
    // quarter-diameter limit, even with the 0.1 mm stock tolerance.
    check_depth(&refused["diagnostic"], 3.0, 3.1, 4.0);
}
