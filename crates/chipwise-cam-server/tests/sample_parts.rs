//! The whole-part integration tests: one per sample part in cam/samples/,
//! each planning its default job once and holding every check that needs
//! that part. Everything else is tested on the cube or a coupon (AGENTS.md
//! "Tests"). Adding a test here means removing or speeding up another.

#[allow(dead_code)] // This binary uses a subset of the helpers shared by tests/api.rs.
#[path = "api/common.rs"]
mod common;
#[allow(dead_code)]
#[path = "support/proof.rs"]
mod proof;

use common::{Job, Value, facing, json, op_by_id, ops, rev};
use proof::rows;

/// Plan the sample's default job once and run the checks every sample shares.
/// Returns the settled snapshot for the sample's own checks.
async fn check_sample(name: &'static str) -> Value {
    let job = Job::sample(name).await;
    let plan = job.plan(1).await;
    proof::check_proof(name, &job, rev(&plan)).await
}

/// Whether the numbered setup has a generated operation of this kind whose
/// name starts with `name`.
fn generates(snapshot: &Value, setup: usize, kind: &str, name: &str) -> bool {
    rows(&snapshot["setups"][setup]["ops"]).any(|op| {
        op["kind"] == kind
            && op["status"] == "generated"
            && op["name"].as_str().is_some_and(|op| op.starts_with(name))
    })
}

#[tokio::test]
async fn default_bracket() {
    check_sample("bracket").await;
}

#[tokio::test]
async fn default_manifold() {
    let snapshot = check_sample("manifold").await;
    // Both sides are faced or roughed, profiled and finished, down to the
    // bottom pocket floor.
    let (top, bottom) = (0, 1);
    for (setup, kind, name) in [
        (top, "adaptive", "Rough stock"),
        (top, "flatFinish", "Finish top face"),
        (top, "contour", "Mill outside profile"),
        (bottom, "facing", "Face stock"),
        (bottom, "adaptive", "Rough stock"),
        (bottom, "flatFinish", "Finish floor Z-9"),
    ] {
        assert!(
            generates(&snapshot, setup, kind, name),
            "setup {setup} {kind} {name}: {}",
            snapshot["setups"][setup]["ops"]
        );
    }
}

#[tokio::test]
async fn default_mold() {
    check_sample("mold").await;
}

// The four edited-sample cases below are superseded by the cube cases in
// tests/proof_consistency.rs and leave with the slow tier (#140).

#[tokio::test]
async fn mold_air() {
    let job = Job::sample("mold").await;
    let initial = job.plan(1).await;
    let plan = job
        .settings(json!({"coolant":"air","post":"linuxcnc"}), rev(&initial))
        .await;
    assert_eq!(plan["settings"]["coolantStatus"]["value"], "air");
    assert!(
        rows(&plan["readiness"]["blockers"]).any(|issue| issue["kind"] == "unsupported_coolant")
    );
    proof::check_proof("mold-air", &job, rev(&plan)).await;
}

#[tokio::test]
async fn mold_tabs() {
    let job = Job::sample("mold").await;
    let initial = job.plan(1).await;
    let plan = job
        .settings(
            json!({"material":"acetal","coolant":"off","workholding":"plate",
                "post":"linuxcnc","prefs":{"plasticFinish":true}}),
            rev(&initial),
        )
        .await;
    let profile = ops(&plan)
        .find(|op| op["name"] == "Mill outside profile")
        .unwrap();
    let id = profile["id"].as_str().unwrap();
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"holdingTabs":true}}),
            rev(&plan),
        )
        .await;
    let updated = job.plan(rev(&edit)).await;
    let profile = op_by_id(&updated, id);
    assert_eq!(profile["status"], "generated");
    assert_eq!(profile["params"]["holdingTabs"]["value"], true);
    proof::check_proof("mold-tabs", &job, rev(&edit)).await;
}

#[tokio::test]
async fn user_disabled_finish() {
    let job = Job::sample("mold").await;
    let initial = job.plan(1).await;
    let finish = ops(&initial)
        .find(|op| op["name"] == "Cross finish surface")
        .unwrap();
    assert_eq!(finish["status"], "generated");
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
    proof::check_proof("user-disabled-finish", &job, rev(&edit)).await;
}

#[tokio::test]
async fn bracket_blocker() {
    let job = Job::sample("bracket").await;
    let initial = job.plan(1).await;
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
    let snapshot = proof::check_proof("bracket-blocker", &job, rev(&edit)).await;
    assert!(rows(&snapshot["readiness"]["blockers"]).any(|blocker| blocker["accepted"] != true));
}
