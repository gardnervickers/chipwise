//! A saved rotary rough must remain identifiable and cannot produce motion.

use chipwise_cam::{
    Job, OperationTargets, Planner, analyse_step, engine::NextRegistry, spec::targets::ROTARY_ROUGH,
};
use serde_json::json;

#[test]
fn saved_rotary_rough_is_refused_before_motion() {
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
    let planned = Planner::default()
        .plan_preview_with_registry(&part, job, &NextRegistry::with_builtin_strategies())
        .unwrap();
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id.as_str())
        .unwrap();
    assert_eq!(outcome["status"], "refused", "{outcome:?}");
    assert_eq!(outcome["diagnostic"]["code"], "invalid_option");
    assert!(
        outcome["diagnostic"]["detail"]
            .as_str()
            .unwrap()
            .contains("withdrawn")
    );
    assert!(planned.programs.iter().all(|p| p.toolpaths.is_empty()));
}
