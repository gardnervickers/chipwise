//! Hole operations planned on the holes and bores coupons with only the operations
//! each test names. Dimensions come from `cam/fixtures/coupons/make_coupons.py`.

#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/wavefront.rs"]
mod wavefront;

use chipwise_cam::{Operation, Planner};
use coupon::{Coupon, outcome, suggested};
use serde_json::json;

const HOLES: &[u8] = include_bytes!("../../../cam/fixtures/coupons/holes.step");
const BORES: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bores.step");
const TAP: &str = "5b0c7a52-6f1e-4c2d-9d3a-2e7f1a9c4b61";

// The coupon's 4.2 x 8 blind hole at the plate centre is an M5x0.8 tap
// drill. A rigid tap authorizes removal of one cylinder at the thread's
// major diameter, from the mouth down its full thread and the tap's lead
// (one pitch), so the replay accepts the thread it cuts as no gouge.
#[test]
fn tap_authorizes_its_thread_cylinder() {
    let coupon = Coupon::open(HOLES);
    let drill = coupon
        .suggested
        .operations
        .iter()
        .find(|op| op.name == "Machine 1 × Ø4.2 mm")
        .expect("suggested 4.2 mm hole")
        .id
        .clone();
    let tap = Operation {
        id: TAP.into(),
        setup: "top".into(),
        kind: "tap".into(),
        targets: Some(serde_json::from_value(json!({"faces":[7]})).unwrap()),
        ..Operation::default()
    };
    let mut job = coupon.job(vec![
        suggested(&coupon.suggestion("top", "facing")),
        suggested(&drill),
        tap,
    ]);
    job.rigid_tap = true;
    let planned = coupon.plan_with(&mut Planner::default(), job);
    let result = outcome(&planned, TAP);
    assert_eq!(result["status"], "planned", "{result}");
    assert!(
        result["name"].as_str().unwrap().contains("M5×0.8"),
        "{result}"
    );

    let program = planned
        .programs
        .iter()
        .find(|program| program.setup == "top")
        .unwrap();
    let removal = serde_json::to_value(&program.authorized_removal[TAP]).unwrap();
    let thread = coupon::geometry(&planned, TAP)["thread_depth_mm"]
        .as_f64()
        .unwrap();
    assert!(thread > 0. && thread <= 8., "full thread {thread}");
    let cylinders = removal.as_array().unwrap();
    assert_eq!(cylinders.len(), 1, "{removal}");
    let cylinder = &cylinders[0];
    assert_eq!(cylinder["mouth"], json!([0., 0., 10.]), "{removal}");
    assert_eq!(cylinder["axis_out"], json!([0., 0., 1.]), "{removal}");
    assert_eq!(cylinder["radius_mm"], 2.5, "{removal}");
    let depth = cylinder["depth_mm"].as_f64().unwrap();
    assert!(
        (depth - thread - 0.8).abs() < 1e-9,
        "{depth} for {thread} of thread"
    );
}

// The bores coupon's 6 mm through hole sits under a 14 x 4 counterbore.
// Drilling it authorizes removal of its own wall only: one 3 mm radius
// cylinder from the counterbore floor at part Z8 down to the part's bottom,
// though the drill enters at the top and runs on past the bottom.
#[test]
fn drill_under_a_counterbore_authorizes_its_wall() {
    let coupon = Coupon::open(BORES);
    let drill = coupon
        .suggested
        .operations
        .iter()
        .find(|op| op.kind == "holes" && op.name.contains("Ø6 mm"))
        .expect("suggested 6 mm hole")
        .id
        .clone();
    let planned = coupon.plan(vec![
        suggested(&coupon.suggestion("top", "facing")),
        suggested(&drill),
    ]);
    let result = outcome(&planned, &drill);
    assert_eq!(result["status"], "planned", "{result}");
    let program = planned
        .programs
        .iter()
        .find(|program| program.setup == "top")
        .unwrap();
    let removal = serde_json::to_value(&program.authorized_removal[&drill]).unwrap();
    assert_eq!(
        removal,
        json!([{"mouth":[11., 0., 8.], "axis_out":[0., 0., 1.], "depth_mm":8., "radius_mm":3.}])
    );
}

// A vise sits on the table, so its base below a tall stock never meets the
// machine's bed or saddle. The holes coupon on 32 mm of extra stock below
// it (42 mm in all) in the default vise on the generic three-axis mill:
// its blind 4.2 mm hole drills as it does in a thin plate.
#[test]
fn a_drill_in_a_vise_on_tall_stock_clears_the_machine_bed() {
    let mut coupon = Coupon::open(HOLES);
    coupon.suggested.machine = "xyz".into();
    coupon.suggested.stock = chipwise_cam::Stock::grown([2., 2., 32.], [2., 2., 0.]);
    let op = coupon
        .suggested
        .operations
        .iter_mut()
        .find(|op| op.name == "Machine 1 × Ø4.2 mm")
        .expect("suggested 4.2 mm hole");
    op.overrides.insert("tool".into(), json!("drill4.2"));
    let drill = op.id.clone();
    let planned = coupon.plan(vec![suggested(&drill)]);
    let setup = &planned.plan["setups"][0];
    assert_eq!(
        setup["vise"]["underStockClearance"], 0.,
        "{}",
        setup["vise"]
    );
    let result = outcome(&planned, &drill);
    assert_eq!(result["status"], "planned", "{result}");
}
