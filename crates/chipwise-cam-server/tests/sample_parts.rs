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
    Job, StatusCode, Value, assert_no_rubbing, assert_program_never_dwells_or_feeds_nowhere,
    assert_simulation_available, assert_spindle_on_for_every_cut, assert_verification_passed, ops,
    request, response_bytes, rev, test_wait,
};
use proof::rows;
use std::time::Duration;

const SAMPLE_PLAN_WAIT: Duration = Duration::from_secs(480);

/// Plan the sample's default job once, post it and replay it, and run the
/// checks every sample shares on it and on each posted program. Returns the
/// settled snapshot. A sample is planned with its default settings only, and
/// each check of a particular behaviour belongs on the cube or a coupon.
async fn check_sample(name: &'static str) -> Value {
    let job = Job::sample(name).await;
    // The mold plans for about four minutes on a busy host. Stay under the
    // ten minutes after which the test runner stops a test.
    let plan = job.plan_within(1, test_wait().max(SAMPLE_PLAN_WAIT)).await;
    let proof = proof::check_proof(name, &job, rev(&plan)).await;
    for file in rows(&proof.post["files"]) {
        let url = file["url"].as_str().unwrap();
        let bytes = response_bytes(request("GET", url, "", "", None).await, StatusCode::OK).await;
        let program = String::from_utf8(bytes).unwrap();
        assert_program_never_dwells_or_feeds_nowhere(file["name"].as_str().unwrap(), &program);
        assert_spindle_on_for_every_cut(file["name"].as_str().unwrap(), &program);
    }
    assert_default_job_is_complete(name, &proof.snapshot);
    assert_held_adequately(name, &proof.snapshot);
    let verification = job.verify(rev(&plan)).await;
    // The mold's default job leaves stock for the operator to accept; the
    // others pass outright. None gouges, collides or rapids into stock.
    if name == "mold" {
        assert_simulation_available(&verification);
    } else {
        assert_verification_passed(&verification);
    }
    let dangers: Vec<_> = rows(&verification["problems"])
        .filter(|problem| {
            matches!(
                problem["kind"].as_str(),
                Some("gouge" | "collision" | "rapid_into_stock")
            )
        })
        .collect();
    assert!(dangers.is_empty(), "{name}: {dangers:?}");
    proof.snapshot
}

/// Every setup of a sample's default job is held well enough for its
/// heaviest cut: classified OK, with a safety factor of at least one.
fn assert_held_adequately(name: &str, snapshot: &Value) {
    for setup in snapshot["setups"].as_array().unwrap() {
        let adequacy = &setup["workholdingAdequacy"];
        assert_eq!(
            adequacy["classification"], "OK",
            "{name} {}: {adequacy}",
            setup["id"]
        );
        assert!(
            adequacy["safetyFactor"].as_f64().unwrap() >= 1.,
            "{name} {}: {adequacy}",
            setup["id"]
        );
    }
}

/// Every operation left enabled generated a path. Each one the plan switched
/// off says why without repeating its own name, and the job says so once,
/// naming them all. Hole operations are only switched off for holes an
/// earlier operation already cleared.
fn assert_default_job_is_complete(name: &str, snapshot: &Value) {
    assert_no_rubbing(name, snapshot);
    assert_eq!(snapshot["programEmpty"], false, "{name}");
    let enabled: Vec<_> = ops(snapshot).filter(|op| op["enabled"] == true).collect();
    assert!(!enabled.is_empty(), "{name}");
    for op in &enabled {
        assert_eq!(op["status"], "generated", "{name}: {op}");
    }
    let off: Vec<_> = ops(snapshot).filter(|op| op["enabled"] == false).collect();
    for op in &off {
        assert_eq!(op["status"], "disabled", "{name}: {op}");
        let reason = op["switchedOff"].as_str().unwrap_or_default();
        assert!(!reason.is_empty(), "{name}: {op}");
        assert!(!reason.contains(op["name"].as_str().unwrap()), "{reason}");
        if HOLE_KINDS.contains(&op["kind"].as_str().unwrap()) {
            let notes = op["readouts"]["holeNotes"].as_array();
            assert!(
                notes.is_some_and(|notes| !notes.is_empty()
                    && notes.iter().all(|note| note["kind"] == "already_cleared")),
                "{name}: {op}"
            );
        }
    }
    let notes: Vec<_> = rows(&snapshot["readiness"]["notes"])
        .filter(|note| note["kind"] == "switchedOff")
        .collect();
    assert_eq!(notes.len(), usize::from(!off.is_empty()), "{name}");
    if let Some(note) = notes.first() {
        assert_eq!(note["severity"], "warning");
        assert_eq!(rows(&note["targets"]).count(), off.len());
        let text = note["text"].as_str().unwrap();
        for op in &off {
            assert!(text.contains(op["name"].as_str().unwrap()), "{text}");
        }
    }
}

const HOLE_KINDS: [&str; 8] = [
    "spot",
    "drill",
    "peck",
    "reaming",
    "bore",
    "counterbore",
    "tap",
    "threadMill",
];

/// The enabled thread operations. A default job mills its threads, since
/// the default machine does not tap rigidly.
fn assert_threads(name: &str, snapshot: &Value, expected: Option<(&str, f64)>) {
    let enabled = || ops(snapshot).filter(|op| op["enabled"] == true);
    let threads: Vec<_> = enabled()
        .filter(|op| matches!(op["kind"].as_str(), Some("tap" | "threadMill")))
        .collect();
    let spots = enabled().filter(|op| op["kind"] == "spot").count();
    let Some((designation, pitch)) = expected else {
        assert!(threads.is_empty(), "{name}: {threads:?}");
        assert_eq!(spots, 0, "{name}");
        return;
    };
    assert!(spots > 0, "{name}");
    assert_eq!(threads.len(), 1, "{name}: {threads:?}");
    let thread = threads[0];
    assert_eq!(thread["kind"], "threadMill", "{name}");
    assert_eq!(thread["params"]["rigidTap"]["value"], false, "{name}");
    assert_eq!(thread["params"]["thread"]["value"], designation, "{name}");
    assert_eq!(thread["params"]["pitch"]["value"], pitch, "{name}");
    assert!(
        rows(&snapshot["toolLibrary"])
            .any(|tool| tool["id"] == thread["toolId"] && tool["kind"] == "threadMill"),
        "{name}: {thread}"
    );
}

#[tokio::test]
async fn default_bracket() {
    let snapshot = check_sample("bracket").await;
    // The example jobs thread their known tap-drill holes by default
    // (operation_geometry::default_sample_thread).
    assert_threads("bracket", &snapshot, Some(("M5×0.8", 0.8)));
    let enabled = || ops(&snapshot).filter(|op| op["enabled"] == true);
    // The deep holes take the long spot drill, and each drilled size its drill.
    assert!(enabled().any(|op| op["kind"] == "spot" && op["toolId"] == "spot-long"));
    for tool in ["drill6", "drill9"] {
        assert!(enabled().any(|op| op["toolId"] == tool), "{tool}");
    }
    let blind = enabled()
        .find(|op| op["toolId"] == "drill4.2")
        .expect("bracket Ø4.2 blind drill");
    assert!(blind["zMin"].as_f64().is_some_and(|z| z < 0.), "{blind}");
}

#[tokio::test]
async fn default_manifold() {
    let snapshot = check_sample("manifold").await;
    assert_threads("manifold", &snapshot, Some(("M8×1.25", 1.25)));
}

#[tokio::test]
async fn default_mold() {
    let snapshot = check_sample("mold").await;
    assert_threads("mold", &snapshot, None);
}
