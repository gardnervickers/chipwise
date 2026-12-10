//! Issue #228: an outside profile with tabs roughs a slot round the part in
//! levels. Fixture trimming left a short piece at depth, straight under the
//! slot the level above cut, with no ramp, drop or outside entry clear
//! against the stock from before the operation. The linker refused it, and
//! the plan fell back to replaying stock inside the operation, which took
//! about a minute. The piece is now entered down the slot's own column.

use chipwise_cam::Job;
use serde_json::json;

#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/wavefront.rs"]
mod wavefront;

use coupon::{Coupon, outcome, suggested};

const PROFILE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/profile.step");

/// The UX S7 job as filed in #228: profile.step in 17 mm of stock with
/// 2 mm on top, on a fixture plate under three clamps, facing then the
/// outside contour with em6-2fl at 22 mm stickout and holding tabs, on
/// the ER11 router.
#[test]
fn a_tabbed_profile_under_clamps_links_against_incoming_stock() {
    let items = [
        json!({"id": "clamp-b", "name": "Toe clamp 2", "kind": "clamp", "appliesTo": "all", "setup": "top", "frame": "model", "center": [43.0, 0.0], "size": [30.0, 15.0], "zMin": 10.0, "zMax": 22.0}),
        json!({"id": "fixture-plate", "name": "Fixture plate", "kind": "box", "appliesTo": "all", "setup": "top", "frame": "model", "center": [0.0, 0.0], "size": [110.0, 100.0], "zMin": -15.0, "zMax": 0.0}),
        json!({"id": "clamp-a", "name": "Back clamp", "kind": "clamp", "appliesTo": "all", "setup": "top", "frame": "model", "center": [0.0, 34.0], "size": [40.0, 20.0], "zMin": 10.0, "zMax": 25.0}),
        json!({"id": "clamp-c", "name": "Toe clamp 4", "kind": "clamp", "appliesTo": "all", "setup": "top", "frame": "model", "center": [0.0, -34.0], "size": [40.0, 20.0], "zMin": 10.0, "zMax": 25.0}),
    ];
    let job = Job {
        stock: serde_json::from_value(json!({"kind": "relative", "xMin": 17.0, "xMax": 17.0, "yMin": 17.0, "yMax": 17.0, "zMin": 0.0, "zMax": 2.0})).unwrap(),
        fixtures: serde_json::from_value(json!({ "items": items })).unwrap(),
        machine: "compact-er11-router".into(),
        material: "aluminum".into(),
        ..Job::default()
    };
    let coupon = Coupon::open_with(PROFILE, job);
    let facing = coupon.suggestion("top", "facing");
    let profile = coupon.suggestion("top", "outside_profile");
    let mut job = coupon.job(vec![suggested(&facing), suggested(&profile)]);
    job.setups[0].fixture = Some(serde_json::from_value(json!("clamp")).unwrap());
    let op = job
        .operations
        .iter_mut()
        .find(|op| op.id == profile)
        .unwrap();
    op.overrides.insert("tool".into(), json!("em6-2fl"));
    op.overrides.insert("stickout_mm".into(), json!(22.0));
    op.overrides.insert(
        "tabs".into(),
        json!({"width": 3, "height": 1, "placement": "auto", "shape": "rectangle", "count": 4}),
    );
    let planned = coupon.plan_with(&mut chipwise_cam::Planner::default(), job);
    let result = outcome(&planned, &profile);
    assert_eq!(result["status"], "planned", "{result}");
}
