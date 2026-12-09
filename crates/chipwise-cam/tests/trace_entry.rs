//! A trace along the profile coupon's top outside edge with a chamfer mill
//! plans over several levels, as the same edge does with a flat end mill.

use std::time::{Duration, Instant};

use chipwise_cam::{Job, OperationTargets, Planned, Planner, analyse_step, engine::NextRegistry};
use chipwise_toolpath::{MoveKind, Span};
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

/// The trace's outcome, its plan and how long planning took.
fn trace(part: &chipwise_cam::Part, tool: &str) -> (Value, Planned, String, Duration) {
    let mut job = quiet_job(part);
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
            serde_json::from_value(json!({"tool": tool, "trace_depth_mm": 0.2})).unwrap(),
        )
        .unwrap();
    let start = Instant::now();
    let planned = Planner::default().plan_preview(part, job).unwrap();
    let elapsed = start.elapsed();
    let outcome = serde_json::to_value(&planned.operation_outcomes)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == id.as_str())
        .cloned()
        .unwrap_or(Value::Null);
    (outcome, planned, id, elapsed)
}

/// The distinct heights of the operation's level cutting moves.
fn cutting_levels(planned: &Planned, id: &str) -> Vec<f64> {
    let path = planned
        .programs
        .iter()
        .flat_map(|setup| &setup.toolpaths)
        .find(|path| path.op.0 == id)
        .unwrap_or_else(|| panic!("{id} published"));
    let mut levels: Vec<f64> = Vec::new();
    for span in &path.spans {
        if let Span::ConstantAxis { moves, .. } = span {
            for step in moves.iter().filter(|step| step.kind == MoveKind::Cut) {
                let bounds = step.curve.bounds();
                if bounds.max.z - bounds.min.z < 1e-6
                    && !levels.iter().any(|z| (z - bounds.min.z).abs() < 1e-3)
                {
                    levels.push(bounds.min.z);
                }
            }
        }
    }
    levels
}

#[test]
fn a_chamfer_mill_trace_on_the_top_edge_plans_several_levels() {
    let part = analyse_step(PROFILE).unwrap();
    let (em2, _, _, _) = trace(&part, "em2");
    assert_eq!(em2["status"], "planned", "{em2}");

    let (cm, planned, id, elapsed) = trace(&part, "cm4-long");
    assert_eq!(cm["status"], "planned", "{cm}");
    let levels = cutting_levels(&planned, &id);
    assert!(levels.len() > 1, "{levels:?}");
    assert!(elapsed < Duration::from_millis(500), "{elapsed:?}");
}
