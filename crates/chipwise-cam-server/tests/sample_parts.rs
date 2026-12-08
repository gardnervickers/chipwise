//! The whole-part integration tests: one per sample part in cam/samples/,
//! each planning its default job once and holding every check that needs
//! that part. Everything else is tested on the cube or a coupon (AGENTS.md
//! "Tests"). Adding a test here means removing or speeding up another.

#[allow(dead_code)] // This binary uses a subset of the helpers shared by tests/api.rs.
#[path = "api/common.rs"]
mod common;
#[allow(dead_code)] // tests/proof_consistency.rs writes the empty-program sample.
#[path = "support/proof.rs"]
mod proof;

use common::{
    Job, StatusCode, Value, assert_program_never_dwells_or_feeds_nowhere, request, response_bytes,
    rev,
};
use proof::rows;

/// Plan the sample's default job once and run the checks every sample shares
/// on it and on each posted program. Returns the settled snapshot for the
/// sample's own checks. A sample is planned with its default settings only:
/// material and settings variants belong on the cube or a coupon.
async fn check_sample(name: &'static str) -> Value {
    let job = Job::sample(name).await;
    let plan = job.plan(1).await;
    let proof = proof::check_proof(name, &job, rev(&plan)).await;
    for file in rows(&proof.post["files"]) {
        let url = file["url"].as_str().unwrap();
        let bytes = response_bytes(request("GET", url, "", "", None).await, StatusCode::OK).await;
        let program = String::from_utf8(bytes).unwrap();
        assert_program_never_dwells_or_feeds_nowhere(file["name"].as_str().unwrap(), &program);
    }
    proof.snapshot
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
