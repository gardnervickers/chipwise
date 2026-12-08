//! Jobs that cut a part's candidates: the operations its recognized targets
//! offer. A new part's job is empty; tests author what they plan.

use chipwise_cam::{Job, Operation, Part, Planned, Planner, engine::NextRegistry};
use serde_json::{Value, json};

/// Every setup's candidates in a plan, each with its setup's ID added.
#[allow(dead_code)]
pub fn candidates(planned: &Planned) -> Vec<Value> {
    planned.plan["setups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|setup| {
            setup["candidates"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|candidate| {
                    let mut candidate = candidate.clone();
                    candidate["setup"] = setup["id"].clone();
                    candidate
                })
        })
        .collect()
}

/// Add an enabled operation to `job` that cuts `candidate`; returns its ID.
#[allow(dead_code)]
pub fn author(job: &mut Job, candidate: &Value) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    job.operations.push(Operation {
        id: id.clone(),
        setup: candidate["setup"].as_str().unwrap().into(),
        kind: candidate["kind"].as_str().unwrap().into(),
        geometry: Some(json!({"template": candidate["id"]})),
        enabled: true,
        // Candidates keep the order of the targets they cut.
        order: candidate["order"].as_u64().map(|order| order as u32),
        ..Operation::default()
    });
    id
}

/// `job` with an operation for each candidate `keep` accepts, from an
/// outline of `job` on `part` with the production strategies.
#[allow(dead_code)]
pub fn with_candidates(part: &Part, mut job: Job, keep: impl Fn(&Value) -> bool) -> Job {
    let outline = Planner::default()
        .outline(part, job.clone(), NextRegistry::production())
        .unwrap();
    for candidate in candidates(&outline).iter().filter(|candidate| keep(candidate)) {
        author(&mut job, candidate);
    }
    job
}

/// The engine job of a part's checked-in job file, by part name: a sample
/// such as `bracket`, a coupon such as `pocket`, or `cube-mm`.
#[allow(dead_code)]
pub fn job_file(part: &str) -> Job {
    let cam = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam");
    let file = ["samples", "fixtures", "fixtures/coupons", "fixtures/step-units"]
        .iter()
        .find_map(|dir| std::fs::read(cam.join(format!("{dir}/jobs/{part}.chipwise.json"))).ok())
        .unwrap_or_else(|| panic!("{part} has no job file"));
    let file: Value = serde_json::from_slice(&file).unwrap();
    serde_json::from_value(file["engine"].clone()).unwrap()
}
