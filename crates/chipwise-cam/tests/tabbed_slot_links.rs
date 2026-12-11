//! Issue #228: an outside profile with tabs roughs a slot round the part in
//! levels. Fixture trimming left a short piece at depth, straight under the
//! slot the level above cut, with no ramp, drop or outside entry clear
//! against the stock from before the operation. The linker refused it, and
//! the plan fell back to replaying stock inside the operation, which took
//! about a minute. The piece is now entered down the slot's own column.
//!
//! Issue #237: the same trim left a 0.1 mm piece at a slot corner, split
//! by the clamps on both sides. It cut nothing worth an entry, and is now
//! dropped with the rest of the trimmed cut.

use chipwise_cam::{Job, Planned};
use chipwise_geom::Point3;
use chipwise_toolpath::{MoveKind, Span};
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
fn s7_profile() -> (Planned, String) {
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
    (planned, profile)
}

#[test]
fn a_tabbed_profile_under_clamps_links_against_incoming_stock() {
    s7_profile();
}

/// Each run of cutting moves between entries, links and retracts, as its
/// start and length in mm.
fn cut_runs(planned: &Planned, op: &str) -> Vec<(Point3, f64)> {
    let path = planned
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .find(|path| path.op.0 == op)
        .unwrap();
    let mut runs = Vec::new();
    let mut run: Option<(Point3, f64)> = None;
    for span in &path.spans {
        let moves = match span {
            Span::ConstantAxis { moves, .. } => moves.as_slice(),
            _ => &[],
        };
        if moves.is_empty() {
            runs.extend(run.take());
        }
        for motion in moves {
            if motion.kind == MoveKind::Cut {
                run.get_or_insert((motion.curve.start(), 0.0)).1 += motion.curve.length();
            } else {
                runs.extend(run.take());
            }
        }
    }
    runs.extend(run);
    runs
}

/// The clamps trim the profile's floor pass at two slot corners. What the
/// trim keeps there is too short to cut anything; the plan leaves it out
/// and names the clamps that trimmed it.
#[test]
fn trimming_under_clamps_keeps_no_sliver_of_the_profile() {
    let (planned, profile) = s7_profile();
    let result = outcome(&planned, &profile);
    let short: Vec<_> = cut_runs(&planned, &profile)
        .into_iter()
        .filter(|(_, length)| *length < 0.5)
        .collect();
    assert!(short.is_empty(), "short cuts {short:?}");
    let trimmed_by: Vec<_> = result["fixture_leftovers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|name| name.as_str())
        .collect();
    assert!(
        trimmed_by.iter().any(|name| name.starts_with("clamp")),
        "{result}"
    );
}

/// The profile's leads cannot start where the slot still holds stock. The
/// toolpath says so for each end, where the first such pass is, and that
/// stock was in the way (#178).
#[test]
fn leads_left_out_say_where_and_that_stock_was_in_the_way() {
    let (planned, profile) = s7_profile();
    let op = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == profile)
        .unwrap();
    let notes: Vec<_> = op.readouts["limitNotes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|note| note.as_str())
        .filter(|note| note.starts_with("Lead-"))
        .collect();
    assert_eq!(notes.len(), 2, "{notes:?}");
    for note in notes {
        assert!(
            note.contains(" passes, the first near setup X")
                && note.ends_with("The outer end of the lead would start in stock."),
            "{note}"
        );
    }
    let record = &op.readouts["planningRecord"]["leads"];
    assert_eq!(record[0]["obstacle"], "stock", "{record}");
}
