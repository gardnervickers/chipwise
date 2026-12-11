//! Rotary rough plans in seconds. A turned-down length of the shaft sample
//! is roughed from round bar on the PM728's rotary: straight strokes along
//! the bar with the rotary still, in levels around the axis.

use std::time::{Duration, Instant};

use chipwise_cam::{
    Job, OperationTargets, Planner, analyse_step, engine::NextRegistry, spec::targets::ROTARY_ROUGH,
};
use serde_json::json;

/// The longest the shaft's rotary rough may take to plan and take out of the
/// stock, on a loaded machine. It takes about a second; as rings that
/// followed the part with the rotary turning it took over a minute.
const PLAN_LIMIT: Duration = Duration::from_secs(10);

#[test]
fn the_shaft_rotary_rough_plans_in_seconds() {
    let part = analyse_step(include_bytes!("../../../cam/samples/shaft.step")).unwrap();
    let mut job: Job = serde_json::from_value(json!({
        "schema_version": 2,
        "material": "aluminum",
        "machine": "pm728vt",
        "stock": {"kind": "round", "axis": "x", "diameter": {"fixed": 24.0}, "length": {"grow": 1.0}},
        "setups": [{
            "id": "top",
            "axes": {"z": {"direction": [0.0, 0.0, 1.0]}, "x": {"direction": [1.0, 0.0, 0.0]}},
            "work_offset": "G54",
            "origin": {"reference": "stock", "xy": "min_min", "z": "top"},
            "suggest": false
        }],
        "workholding": "none"
    }))
    .unwrap();
    let picks = OperationTargets {
        faces: vec![6],
        ..Default::default()
    };
    let tool = [("tool".to_owned(), json!("em8"))].into_iter().collect();
    let id = job
        .add_operation(ROTARY_ROUGH.as_str(), "top", picks, None, tool)
        .unwrap();
    let started = Instant::now();
    let planned = Planner::default()
        .plan_preview_with_registry(&part, job, &NextRegistry::with_builtin_strategies())
        .unwrap();
    let took = started.elapsed();
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id.as_str())
        .unwrap();
    assert_eq!(outcome["status"], "planned", "{outcome:?}");
    assert!(took < PLAN_LIMIT, "planned in {took:?}");
    assert!(!planned.programs[0].toolpaths.is_empty());
}
