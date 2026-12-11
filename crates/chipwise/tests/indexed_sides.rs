//! A host replays and posts a bar roughed from two sides: one roughing
//! toolpath at each rotary angle, the second cutting what the first left.

use chipwise::{Document, Engine, EngineOptions, Job, Part, PlanControl, PostRequest, SimControl};
use serde_json::json;

/// A 12 mm bar with a flat along one side, roughed from 16 mm bar.
const BAR_FLAT: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bar-flat.step");

#[test]
fn a_host_replays_and_posts_each_side_at_its_index() {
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
    }
}
