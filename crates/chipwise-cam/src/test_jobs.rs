//! The job files checked in for the parts tests open. A new part's job is
//! empty: a test that plans toolpaths on a part starts from its job file,
//! `jobs/<part>.chipwise.json` beside the part's STEP file.

use crate::Job;

/// The engine job of a part's job file, by part name: a sample such as
/// `bracket`, a coupon such as `pocket`, or `cube-mm`.
pub(crate) fn job(part: &str) -> Job {
    let cam = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam");
    let file = ["samples", "fixtures", "fixtures/coupons", "fixtures/step-units"]
        .iter()
        .find_map(|dir| std::fs::read(cam.join(format!("{dir}/jobs/{part}.chipwise.json"))).ok())
        .unwrap_or_else(|| panic!("{part} has no job file"));
    let file: serde_json::Value = serde_json::from_slice(&file).unwrap();
    serde_json::from_value(file["engine"].clone()).unwrap()
}

/// Every setup's candidates in a plan, each with its setup's ID added.
pub(crate) fn candidates(planned: &crate::Planned) -> Vec<serde_json::Value> {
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

/// Add an enabled operation to `job` that cuts `candidate`; returns its ID,
/// a UUID derived from the candidate's, so captures are stable.
pub(crate) fn author(job: &mut Job, candidate: &serde_json::Value) -> String {
    let id = authored_id(candidate["id"].as_str().unwrap());
    job.operations.push(crate::Operation {
        id: id.clone(),
        setup: candidate["setup"].as_str().unwrap().into(),
        kind: candidate["kind"].as_str().unwrap().into(),
        geometry: Some(serde_json::json!({"template": candidate["id"]})),
        enabled: true,
        // Candidates keep the order of the targets they cut.
        order: candidate["order"].as_u64().map(|order| order as u32),
        ..crate::Operation::default()
    });
    id
}

/// `job` with an operation for each candidate `keep` accepts, from an
/// outline of `job` on `part`, as planned once: with its operations named
/// and their parameters calculated.
pub(crate) fn with_candidates(
    part: &crate::Part,
    job: Job,
    registry: &crate::engine::NextRegistry,
    keep: impl Fn(&serde_json::Value) -> bool,
) -> Job {
    planned_with_candidates(part, job, registry, keep).job
}

/// The plan of `job` with an operation for each candidate `keep` accepts.
pub(crate) fn planned_with_candidates(
    part: &crate::Part,
    mut job: Job,
    registry: &crate::engine::NextRegistry,
    keep: impl Fn(&serde_json::Value) -> bool,
) -> crate::Planned {
    let outline = crate::Planner::default()
        .outline(part, job.clone(), registry)
        .unwrap();
    for candidate in candidates(&outline).iter().filter(|candidate| keep(candidate)) {
        author(&mut job, candidate);
    }
    crate::Planner::default()
        .plan_preview_with_registry(part, job, registry)
        .unwrap()
}

/// A stable UUID for the operation that cuts a candidate: two 64-bit FNV-1a
/// hashes of its ID.
pub(crate) fn authored_id(candidate: &str) -> String {
    let fnv = |seed: u64| {
        candidate.bytes().fold(seed, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    };
    uuid::Uuid::from_u64_pair(fnv(0xcbf2_9ce4_8422_2325), fnv(0x6c62_272e_07bb_0142))
        .to_string()
}

/// `job` with an operation for each candidate of an outline of `job` on
/// `part`, without planning it.
pub(crate) fn outlined_with_candidates(
    part: &crate::Part,
    mut job: Job,
    registry: &crate::engine::NextRegistry,
) -> Job {
    let outline = crate::Planner::default()
        .outline(part, job.clone(), registry)
        .unwrap();
    for candidate in candidates(&outline) {
        author(&mut job, &candidate);
    }
    job
}
