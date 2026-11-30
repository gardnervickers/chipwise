use std::time::Instant;

use chipwise_cam::{Job, Planner, analyse_step, engine::NextRegistry};
use serde_json::json;
use sha2::{Digest, Sha256};

#[test]
#[ignore = "wall-clock measurements on the three STEP samples"]
fn sample_stock_plan_timings() {
    for (name, step) in [
        (
            "bracket",
            &include_bytes!("../../../cam/samples/bracket.step")[..],
        ),
        (
            "manifold",
            &include_bytes!("../../../cam/samples/manifold.step")[..],
        ),
        (
            "mold",
            &include_bytes!("../../../cam/samples/mold.step")[..],
        ),
    ] {
        let part = analyse_step(step).unwrap();
        let job = Job::default();
        let mut planner = Planner::default();
        let mut timed = |job| {
            let start = Instant::now();
            let plan = planner.plan_preview(&part, job).unwrap();
            (plan, start.elapsed().as_secs_f64() * 1000.0)
        };
        let (cold, cold_ms) = timed(job.clone());
        let (warm, warm_ms) = timed(job.clone());
        let cold_bytes = serde_json::to_vec(&cold).unwrap();
        assert_eq!(cold_bytes, serde_json::to_vec(&warm).unwrap());
        let mut edit = job;
        edit.operations = cold.job.operations;
        let last = edit
            .operations
            .iter_mut()
            .rev()
            .find(|op| op.enabled && NextRegistry::production().supports(&op.kind))
            .unwrap();
        last.overrides.insert("pass_angle_deg".into(), json!(7.0));
        let id = last.id.clone();
        let (edited, edit_ms) = timed(edit);
        let count = warm
            .programs
            .iter()
            .map(|setup| setup.toolpaths.len())
            .sum::<usize>();
        assert_eq!(
            edited
                .job
                .operations
                .iter()
                .find(|op| op.id == id)
                .unwrap()
                .status
                .as_deref(),
            Some("planned"),
            "{name}: {:?}",
            edited.export.blocking_reasons
        );
        eprintln!(
            "{name}: {cold_ms:.1} ms cold, {warm_ms:.1} ms warm, {edit_ms:.1} ms edit ({count} paths)"
        );
        eprintln!("{name} plan SHA-256 {:x}", Sha256::digest(cold_bytes));
    }
}
