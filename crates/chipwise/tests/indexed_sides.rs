//! A host replays and posts a bar roughed from two sides: one roughing
//! toolpath at each rotary angle, the second cutting what the first left.

use chipwise::{Document, Engine, EngineOptions, Job, Part, PlanControl, PostRequest, SimControl};
use serde_json::json;

/// A 12 mm bar with a flat along one side, roughed from 16 mm bar.
const BAR_FLAT: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bar-flat.step");

#[test]
fn a_host_replays_and_posts_each_side_at_its_index() {
    replay_and_post("pm728vt", true);
}

#[test]
fn plain_fourth_axis_agrees_on_touch_off_entry_and_park() {
    replay_and_post("xyza-table", false);
}

fn replay_and_post(machine: &str, custom: bool) {
    let job: Job = serde_json::from_value(json!({
        "schema_version": 2,
        "material": "aluminum",
        "machine": machine,
        "stock": {"kind": "round", "axis": "x", "diameter": {"fixed": 16.0}, "length": {"grow": 0.0}},
        "setups": [{
            "id": "top",
            "axes": {"z": {"direction": [0.0, 0.0, 1.0]}, "x": {"direction": [1.0, 0.0, 0.0]}},
            "work_offset": "G54",
            "origin": (if custom { json!({"custom": [0.0, 0.0, 0.0]}) } else { json!({}) }),
            "suggest": false
        }],
        "workholding": "none",
        "operations": [{
            "id": "3c1275d1-1008-407e-ba03-abb216640731",
            "setup": "top",
            "kind": "roughing",
            "name": "Rough A0",
            "enabled": true,
            "targets": {},
            "orientation": {"kind": "rotary", "a": 0.0},
            "overrides": {"tool": "em4"}
        }, {
            "id": "3c1275d1-1008-407e-ba03-abb216640732",
            "setup": "top",
            "kind": "roughing",
            "name": "Rough A180",
            "enabled": true,
            "targets": {},
            "orientation": {"kind": "rotary", "a": 180.0},
            "overrides": {"tool": "em4"}
        }]
    }))
    .unwrap();
    let engine = Engine::new(EngineOptions::default());
    let document = Document::new(Part::from_step(BAR_FLAT).unwrap(), job);
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    let verification = engine
        .verify(&document, &plan, &SimControl::default())
        .unwrap();
    let [setup] = verification.setups() else {
        panic!("one setup");
    };
    let removed: f64 = setup.stock().removed_volume_by_line().values().sum();
    assert!(removed > 0.0, "the replay cuts stock");
    let posted = engine
        .post(&document, &plan, &verification, &PostRequest::default())
        .unwrap();
    assert!(!posted.files.is_empty(), "held: {:?}", posted.held);
    // The program names both toolpaths, and turns to the second side's index.
    for file in &posted.files {
        assert!(file.text.contains("Rough A0"), "{}", file.text);
        assert!(file.text.contains("Rough A180"), "{}", file.text);
        assert!(file.text.contains("A180"), "{}", file.text);
        if !custom {
            // The 16 mm bar sweeps 8 mm above the centreline. Keep
            // 10 mm of withdrawal plus any higher fixture/part margin,
            // without the extra 3.31 mm from the stock box's corners.
            assert!(setup.posted());
            let mut turns = setup.motion().moves.iter().filter(|m| m.from[3] != m.to[3]);
            let index = turns.next().unwrap();
            assert_eq!([index.from[3], index.to[3]], [0., 180.]);
            assert_eq!(index.from[..3], index.to[..3]);
            assert!((18.0..20.0).contains(&index.from[2]), "{:?}", index.from);
            let park = turns.next().unwrap();
            assert_eq!([park.from[3], park.to[3]], [180., 0.]);
            assert!(turns.next().is_none());
            assert!(
                file.text
                    .contains("Y0 and Z0 on the A axis. X0 at the right stock end.")
            );
            assert!(file.text.contains("G91 G28 Z0\nG90\n"));
            let blocks: Vec<_> = file.text.lines().collect();
            let change = blocks
                .iter()
                .position(|line| line.ends_with(" M6"))
                .unwrap();
            assert_eq!(blocks[change + 1], "G0 A0");
            assert!(blocks[change + 2].starts_with("G43 H"));
            assert!(blocks[change + 3].starts_with("G0 Z"));
            assert!(blocks[change + 4].starts_with("G0 X"));
            assert!(blocks[change + 4].contains(" Y") && !blocks[change + 4].contains(" Z"));
            assert!(file.text.ends_with("G0 A0\nG49\nM2\n"));
        }
    }
}

/// Roughing plans around the chuck that holds the bar: the bar between the
/// jaws and the part is stock like any other, but the passes that would
/// clear it stay a holder's reach off the jaws instead of running into
/// them, so the side the chuck end is open on still roughs, with nothing
/// for the collision checks to refuse.
#[test]
fn roughing_plans_around_the_chuck_holding_the_bar() {
    let job: Job = serde_json::from_value(json!({
        "schema_version": 2,
        "material": "aluminum",
        "machine": "pm728vt",
        "stock": {"kind": "round", "axis": "x", "diameter": {"fixed": 16.0}, "length": {"grow": 0.0}},
        "setups": [{
            "id": "top",
            "axes": {"z": {"direction": [0.0, 0.0, 1.0]}, "x": {"direction": [1.0, 0.0, 0.0]}},
            "work_offset": "G54",
            "origin": {"custom": [0.0, 0.0, 0.0]},
            "chuck": {"stickOut": 10.0},
            "suggest": false
        }],
        "workholding": "none",
        "operations": [{
            "id": "3c1275d1-1008-407e-ba03-abb216640733",
            "setup": "top",
            "kind": "roughing",
            "name": "Rough A180",
            "enabled": true,
            "targets": {},
            "orientation": {"kind": "rotary", "a": 180.0},
            "overrides": {"tool": "em4"}
        }]
    }))
    .unwrap();
    let engine = Engine::new(EngineOptions::default());
    let document = Document::new(Part::from_step(BAR_FLAT).unwrap(), job);
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    let [outcome] = plan.planned().operation_outcomes.as_slice() else {
        panic!("one outcome");
    };
    let collisions: Vec<_> = outcome.collision_errors().collect();
    assert!(collisions.is_empty(), "{collisions:?}");
    // No pass is left out for want of a way in past the jaws.
    let unarrived: Vec<_> = outcome
        .adaptive_gaps()
        .iter()
        .filter(|gap| serde_json::to_value(gap.reason).unwrap() == "no_certified_arrival")
        .map(|gap| gap.area_mm2)
        .collect();
    assert!(
        unarrived.is_empty(),
        "{unarrived:?} mm2 left with no arrival"
    );
    let outcome = serde_json::to_value(outcome).unwrap();
    assert_eq!(outcome["status"], "planned", "{outcome}");
    // The jaws hold the bar's 10 mm end, ending 10 mm short of the part
    // at x 0. The tool cuts up to the part's held end and keeps its tip a
    // radius clear of them.
    let [toolpath] = plan.toolpaths("top") else {
        panic!("one toolpath");
    };
    let nearest = toolpath.bounds().min.x;
    assert!(
        nearest < 0.0,
        "the cut stops at x {nearest}, short of the part"
    );
    assert!(
        nearest > -10.0 + 2.0,
        "a cut at x {nearest} runs into the jaws"
    );
}
