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
//!
//! Issue #370: a cut keeps only what relies on nothing a trim leaves, so
//! under the clamps the finishing loops are left out whole and none of
//! their leads is tried. Where a finish is cut and stock blocks its leads,
//! as on the profile coupon alone, the toolpath says so (#178).

use chipwise_cam::{Job, Planned};
use chipwise_geom::Point3;
use chipwise_toolpath::{MoveKind, Span};
use serde_json::{Value, json};

pub mod support;

use support::coupon::{Coupon, outcome, suggested};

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
    let profile = coupon.outline_contour("top");
    let mut job = coupon.job(vec![suggested(&facing), suggested(&profile)]);
    job.setups[0].fixture = Some(serde_json::from_value(json!("clamp")).unwrap());
    let op = job
        .operations
        .iter_mut()
        .find(|op| op.id == profile)
        .unwrap();
    op.overrides.insert("tool".into(), json!("em6-2fl"));
    op.overrides.insert("stickout_mm".into(), json!(22.0));
    // Open the slot in levels, then try one full-wall finishing cut.
    op.overrides.insert("roughing_passes".into(), json!(true));
    op.overrides.insert("multiple_depths".into(), json!(true));
    op.overrides.insert("stepdown_mm".into(), json!(17.0));
    op.overrides.insert(
        "tabs".into(),
        json!({"width": 3, "height": 1, "placement": "auto", "shape": "rectangle", "count": 4}),
    );
    let planned = coupon.plan_with(&mut chipwise_cam::Planner::default(), job);
    let result = outcome(&planned, &profile);
    assert_eq!(result["status"], "planned", "{result}");
    (planned, profile)
}

/// The profile's readouts.
fn readouts<'a>(planned: &'a Planned, profile: &str) -> &'a Value {
    &planned
        .job
        .operations
        .iter()
        .find(|op| op.id == profile)
        .unwrap()
        .readouts
}

/// The notes in the readouts' `list` that start with `start`.
fn notes<'a>(readouts: &'a Value, list: &str, start: &str) -> Vec<&'a str> {
    readouts[list]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|note| note.as_str())
        .filter(|note| note.starts_with(start))
        .collect()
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

/// Under the clamps the profile links against incoming stock. The clamps
/// trim its passes near the slot corners; what the trim keeps there is too
/// short to cut anything, and the plan names the clamps. Every finishing
/// loop relies on a stretch the trim leaves in a ring beside it, so none
/// is cut: no cut reaches the floor, the depth readout and note say so,
/// and since no finishing lead is tried, none is said to meet stock.
#[test]
fn a_tabbed_profile_under_clamps_keeps_only_what_relies_on_no_trim() {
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

    let readouts = readouts(&planned, &profile);
    let depth = &readouts["contourDepth"];
    let floor = depth["floorZ"].as_f64().expect("the floor");
    let deepest = depth["deepestLevelZ"].as_f64().expect("a level cut");
    assert!(deepest > floor + 1e-3, "{depth}");
    assert!(
        depth["deepestLoopZ"]
            .as_f64()
            .is_none_or(|z| z > floor + 1e-3),
        "{depth}"
    );
    let floor_note = format!("the floor at Z {floor:.3} mm");
    let note = notes(readouts, "operationNotes", "The ");
    assert!(
        note.iter()
            .any(|note| note.contains("complete level loop") && note.contains(&floor_note)),
        "{note:?}"
    );
    assert_eq!(notes(readouts, "limitNotes", "Lead-"), Vec::<&str>::new());
    assert!(
        readouts["planningRecord"]["leads"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "{readouts}"
    );
}

/// The profile coupon's outside profile, alone, cuts its finish down to
/// the floor. Its roughing rings clear a band outside the finishing skin,
/// and the lead set here is too long to start in it: its outer end stands
/// in the stock beyond. The toolpath says so for each end, where the first
/// such pass is, and that stock was in the way (#178).
#[test]
fn leads_left_out_say_where_and_that_stock_was_in_the_way() {
    let coupon = Coupon::open(PROFILE);
    let profile = coupon.outline_contour("top");
    let mut job = coupon.job(vec![suggested(&profile)]);
    let op = job
        .operations
        .iter_mut()
        .find(|op| op.id == profile)
        .unwrap();
    for (key, value) in [
        ("multiple_depths", json!(true)),
        ("stepdown_mm", json!(2.0)),
        ("lead_in_radius_mm", json!(5.0)),
        ("lead_in_sweep_deg", json!(10.0)),
        ("lead_in_line_mm", json!(8.0)),
        ("lead_in_perpendicular", json!(true)),
    ] {
        op.overrides.insert(key.into(), value);
    }
    let planned = coupon.plan_with(&mut chipwise_cam::Planner::default(), job);
    let result = outcome(&planned, &profile);
    assert_eq!(result["status"], "planned", "{result}");
    let readouts = readouts(&planned, &profile);
    let depth = &readouts["contourDepth"];
    let floor = depth["floorZ"].as_f64().expect("the floor");
    let deepest = depth["deepestLoopZ"].as_f64().expect("a complete loop");
    assert!((deepest - floor).abs() < 1e-3, "{depth}");
    let notes = notes(readouts, "limitNotes", "Lead-");
    assert_eq!(notes.len(), 2, "{notes:?}");
    for note in notes {
        assert!(
            note.contains(" passes, the first near setup X")
                && note.ends_with("The outer end of the lead would start in stock."),
            "{note}"
        );
    }
    let record = &readouts["planningRecord"]["leads"];
    assert_eq!(record[0]["obstacle"], "stock", "{record}");
}
