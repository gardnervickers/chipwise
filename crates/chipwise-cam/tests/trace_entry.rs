//! Trace takes the chosen depth in one pass unless multiple depths are
//! explicitly enabled. A dormant stepdown must not change the cut.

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
fn trace(
    part: &chipwise_cam::Part,
    tool: &str,
    multiple: bool,
) -> (Value, Planned, String, Duration) {
    let mut job = quiet_job(part);
    let mut overrides = json!({"tool": tool, "trace_depth_mm": 0.2, "stepdown_mm": 0.1});
    if multiple {
        overrides["multiple_depths"] = json!(true);
    }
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
            serde_json::from_value(overrides).unwrap(),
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
    for tool in ["em2", "cm4-long"] {
        for multiple in [false, true] {
            let (op, planned, id, elapsed) = trace(&part, tool, multiple);
            assert_eq!(op["status"], "planned", "{op}");
            let levels = cutting_levels(&planned, &id);
            // The picked edge is at Z8. The multiple-depth entry starts
            // at the stock top (Z9), then descends to 0.2 below the edge.
            let count = if multiple { 12 } else { 1 };
            assert_eq!(levels.len(), count, "{tool} {multiple}: {levels:?}");
            for (index, actual) in levels.iter().enumerate() {
                let target = 7.8 + 0.1 * (count - index - 1) as f64;
                assert!(
                    (actual - target).abs() < 1e-3,
                    "{tool} {multiple}: {levels:?}"
                );
            }
            assert!(elapsed < Duration::from_millis(500), "{elapsed:?}");
        }
    }
}
