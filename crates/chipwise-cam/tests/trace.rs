//! Trace on a coupon's top edge: cut data for the cutters it accepts, and
//! what it asks for when nothing is picked.

use chipwise_cam::{Job, OperationTargets, Planner, analyse_step, engine::NextRegistry};
use serde_json::{Value, json};

const PROFILE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/profile.step");

/// The coupon's suggested job with every operation switched off.
fn quiet_job(part: &chipwise_cam::Part) -> Job {
    let mut job = Planner::default()
        .plan_preview_with_registry(
            part,
            Planner::default()
                .with_suggested_setups(part, Job::default())
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    for operation in &mut job.operations {
        operation.enabled = false;
    }
    job
}

#[test]
fn a_chamfer_mill_trace_gets_its_cut_data() {
    let part = analyse_step(PROFILE).unwrap();
    let mut job = quiet_job(&part);
    // Edge 6 is one of the top rim's corner arcs.
    let id = job
        .add_operation(
            "trace",
            "top",
            OperationTargets {
                edges: vec!["6".into()],
                ..Default::default()
            },
            None,
            serde_json::from_value(json!({"tool": "cm4-long", "trace_depth_mm": 0.2})).unwrap(),
        )
        .unwrap();
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let trace = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    let calculated = trace.calculated.as_ref().unwrap_or(&Value::Null);
    for key in ["feed_mm_min", "plunge_mm_min", "spindle_rpm", "stepdown_mm"] {
        assert!(
            calculated[key].as_f64().is_some_and(|value| value > 0.0),
            "{key}: {calculated}"
        );
    }
}

#[test]
fn a_trace_with_nothing_picked_asks_for_edges() {
    let part = analyse_step(PROFILE).unwrap();
    let mut job = quiet_job(&part);
    let reason = match job.add_operation(
        "trace",
        "top",
        OperationTargets::default(),
        None,
        Default::default(),
    ) {
        Err(reason) => reason,
        Ok(id) => {
            let planned = Planner::default().plan_preview(&part, job).unwrap();
            let outcomes = serde_json::to_value(&planned.operation_outcomes).unwrap();
            outcomes
                .as_array()
                .unwrap()
                .iter()
                .find(|outcome| outcome["id"] == id.as_str())
                .unwrap()["reason"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        }
    };
    assert!(reason.contains("Pick the edges to follow"), "{reason}");
    assert!(!reason.contains("swarf"), "{reason}");
}
