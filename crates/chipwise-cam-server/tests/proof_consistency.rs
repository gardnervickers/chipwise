//! The snapshot, the setup sheet and the posted program must tell one story
//! in every readiness state. Each state is reached on the cube; the sample
//! parts run the same comparison in tests/sample_parts.rs.

#[allow(dead_code)] // This binary uses a subset of the helpers shared by tests/api.rs.
#[path = "api/common.rs"]
mod common;
#[allow(dead_code)] // tests/sample_parts.rs reads the post response.
#[path = "support/proof.rs"]
mod proof;

use common::{
    Job, StatusCode, facing, get, json, json_request, op_by_id, ops, request, response_bytes, rev,
};
use proof::{SHEET_BLOCKED, check_proof, rows, snapshot_is_checking, write_fixture};

fn unaccepted_blockers(snapshot: &common::Value) -> usize {
    rows(&snapshot["readiness"]["blockers"])
        .filter(|blocker| blocker["accepted"] != true)
        .count()
}

/// The job's snapshot once its first plan is listed. The cases below edit
/// the job then, without waiting for a verification they do not read.
async fn listed(job: &Job) -> common::Value {
    loop {
        let snapshot = get(&job.route).await;
        if ops(&snapshot).next().is_some() {
            return snapshot;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn default_cube() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let snapshot = check_proof("cube", &job, rev(&initial)).await.snapshot;
    assert_eq!(unaccepted_blockers(&snapshot), 0);
}

#[tokio::test]
async fn cube_air() {
    let job = Job::cube().await;
    listed(&job).await;
    let plan = job
        .settings(json!({"coolant":"air","post":"linuxcnc"}), 1)
        .await;
    assert_eq!(plan["settings"]["coolantStatus"]["value"], "air");
    // The post has no air blast: a warning, posted with the coolant off.
    let snapshot = check_proof("cube-air", &job, rev(&plan)).await.snapshot;
    assert!(
        !rows(&snapshot["readiness"]["blockers"])
            .any(|issue| issue["kind"] == "unsupported_coolant")
    );
    assert_ne!(snapshot["readiness"]["state"], "blocked");
    assert!(snapshot["readiness"]["warnings"].as_u64().unwrap() > 0);
}

#[tokio::test]
async fn cube_tabs() {
    let job = Job::cube().await;
    let settings = json!({"material":"acetal","coolant":"off","workholding":"plate",
        "post":"linuxcnc","prefs":{"plasticFinish":true}});
    listed(&job).await;
    let mut update = job.edit("PATCH", "/settings", settings, 1).await;
    let plan = update["job"].take();
    let profile = ops(&plan)
        .find(|op| op["name"] == "Mill outside profile")
        .unwrap();
    let id = profile["id"].as_str().unwrap();
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"holdingTabs":true}}),
            rev(&update),
        )
        .await;
    let updated = job.plan(rev(&edit)).await;
    let profile = op_by_id(&updated, id);
    assert_eq!(profile["status"], "generated");
    assert_eq!(profile["params"]["holdingTabs"]["value"], true);
    check_proof("cube-tabs", &job, rev(&edit)).await;
}

#[tokio::test]
async fn cube_user_disabled_finish() {
    let job = Job::cube().await;
    let initial = listed(&job).await;
    let finish = ops(&initial).find(|op| op["kind"] == "flatFinish").unwrap();
    let id = finish["id"].as_str().unwrap();
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"enabled":false}),
            rev(&initial),
        )
        .await;
    let updated = job.plan(rev(&edit)).await;
    let disabled = op_by_id(&updated, id);
    assert_eq!(disabled["enabled"], false);
    assert!(disabled["switchedOff"].is_null());
    let snapshot = check_proof("cube-user-disabled-finish", &job, rev(&edit))
        .await
        .snapshot;
    // The operator's own choice is not reported as an operation switched off.
    assert_eq!(snapshot["readiness"]["coverage"]["switchedOff"], 0);
}

#[tokio::test]
async fn cube_blocker() {
    let job = Job::cube().await;
    let initial = listed(&job).await;
    // The same near-zero facing depth as tests/api/refusals.rs.
    let id = facing(&initial)["id"].as_str().unwrap();
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"floorZ":-0.00001}}),
            rev(&initial),
        )
        .await;
    assert_eq!(
        edit["op"]["refusal"]["code"], "empty_region",
        "{}",
        edit["op"]
    );
    // The refused facing is left out of the program: a warning, not a hold
    // (Gardner, 2026-12-09). The part is not finished, and every view
    // agrees on that.
    let snapshot = check_proof("cube-blocker", &job, rev(&edit)).await.snapshot;
    assert_eq!(
        unaccepted_blockers(&snapshot),
        0,
        "{}",
        snapshot["readiness"]
    );
    assert_eq!(snapshot["readiness"]["state"], "incomplete");
    assert!(
        rows(&snapshot["readiness"]["notes"])
            .any(|note| note["kind"] == "leftOut" && note["target"]["op"] == id),
        "{}",
        snapshot["readiness"]
    );
}

#[tokio::test]
async fn empty_program_has_one_blocker_and_no_ready_claim() {
    const MESSAGE: &str = chipwise_cam::NO_TOOLPATHS;
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let mut saved = get(&job.path("/file")).await;
    for op in saved["engine"]["operations"].as_array_mut().unwrap() {
        op["enabled"] = false.into();
    }
    let edit = job.edit("PUT", "/file", saved, rev(&initial)).await;
    let revision = rev(&edit);
    job.plan(revision).await;
    let verification = job.verify(revision).await;
    let snapshot = get(&job.path("")).await;
    assert_eq!(rev(&snapshot), revision);
    assert_eq!(snapshot["verification"]["current"], true);
    assert!(!snapshot_is_checking(&snapshot));
    assert_eq!(snapshot["programEmpty"], true);
    assert_eq!(snapshot["readiness"]["state"], "blocked");
    assert_eq!(snapshot["readiness"]["unfinished"], json!([]));
    assert_eq!(
        snapshot["readiness"]["coverage"],
        json!({"leftOut":0, "switchedOff":0, "materialLeft":0, "viseStopped":0, "featuresWithoutCut":0})
    );
    assert_eq!(
        snapshot["readiness"]["blockers"],
        json!([{"kind":"noToolpaths", "text":MESSAGE, "target":{}}])
    );
    let refused = json_request(
        "POST",
        &job.path("/post"),
        json!({}),
        Some(rev(&snapshot)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(refused["error"], MESSAGE);
    let sheet = get(&job.path("/setup-sheet.json")).await;
    assert_eq!(sheet["status"]["label"], SHEET_BLOCKED);
    assert_eq!(sheet["status"]["sentences"][0], format!("{MESSAGE}."));
    let text = request(
        "GET",
        &job.path("/setup-sheet.txt"),
        "",
        axum::body::Body::empty(),
        None,
    )
    .await;
    let text = response_bytes(text, StatusCode::OK).await;
    assert_eq!(String::from_utf8(text).unwrap().matches(MESSAGE).count(), 1);
    write_fixture(
        "empty-program",
        &snapshot,
        &verification,
        None,
        SHEET_BLOCKED,
        None,
    );
}
