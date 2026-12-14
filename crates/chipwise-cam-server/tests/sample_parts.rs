//! Run the complete API and replay on existing, authored sample jobs.
//! The raw STEP import contract is covered by raw_samples_start_with_empty_jobs.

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

// Large examples share one planner.
static ACTIVE_SAMPLES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

struct ThreadCallout {
    pilot: f64,
    count: usize,
    major: f64,
    pitch: f64,
    tool: &'static str,
}

/// Author the drawing's thread callout explicitly. Neither the STEP name
/// nor a matching pilot diameter asks for threading in a new job.
async fn check_sample(name: &'static str, thread: Option<ThreadCallout>) -> Value {
    let _sample = ACTIVE_SAMPLES.acquire().await.unwrap();
    let file = format!("{name}.step");
    let step = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../cam/samples")
            .join(&file),
    )
    .unwrap();
    let part = chipwise_cam::analyse_step(&step).unwrap();
    assert!(chipwise_cam::verification::threaded_holes(&part).is_empty());
    let mut draft = common::authored::draft(&file, &part, false);
    if let Some(ThreadCallout {
        pilot: diameter,
        count: expected,
        major,
        pitch,
        tool,
    }) = thread
    {
        let pilots: Vec<String> = rows(&part.analysis["features"])
            .filter(|f| {
                f["family"] == "holes"
                    && f["record"]["bottom"] != "through"
                    && f["record"]["diameter"]
                        .as_f64()
                        .is_some_and(|d| (d - diameter).abs() < 1e-6)
            })
            .map(|f| f["id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(pilots.len(), expected);
        draft
            .engine
            .add_operation(
                "threadMill",
                "top",
                chipwise_cam::OperationTargets {
                    features: pilots,
                    ..Default::default()
                },
                None,
                common::json!({"tool":tool, "thread_major_mm":major,"pitch_mm":pitch})
                    .as_object()
                    .unwrap()
                    .clone(),
            )
            .unwrap();
    }
    let job = Job::upload(&file, &step, Some(serde_json::to_value(draft).unwrap())).await;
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
    assert_job_is_complete(name, &proof.snapshot);
    assert_holding_geometry(name, &proof.snapshot);
    let verification = job.verify(rev(&plan)).await;
    // Check all programs for gouges, collisions and rapids into stock.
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

/// The vise must support each setup. Without a load calculation there is
/// no evidence for a specific holding factor.
fn assert_holding_geometry(name: &str, snapshot: &Value) {
    for setup in snapshot["setups"].as_array().unwrap() {
        let adequacy = &setup["workholdingAdequacy"];
        assert_eq!(
            adequacy["classification"], "UNRATED",
            "{name} {}: {adequacy}",
            setup["id"]
        );
        assert!(adequacy["safetyFactor"].is_null(), "{name} {adequacy}");
        assert!(
            adequacy["supportPercent"].as_f64().is_some_and(|p| p > 0.),
            "{name} {adequacy}"
        );
    }
}

/// Every operation left enabled generated a path. Each one the plan switched
/// off says why without repeating its own name, and the job says so once,
/// naming them all. Hole operations are only switched off for holes an
/// earlier operation already cleared.
fn assert_job_is_complete(name: &str, snapshot: &Value) {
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

/// The enabled thread operations. The sample job mills its threads, since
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
async fn authored_bracket() {
    let snapshot = check_sample(
        "bracket",
        Some(ThreadCallout {
            pilot: 4.2,
            count: 3,
            major: 5.,
            pitch: 0.8,
            tool: "tm3-long",
        }),
    )
    .await;
    assert_threads("bracket", &snapshot, Some(("M5×0.8", 0.8)));
    // The example job thread-mills its M5 holes, so none is noted as not
    // threaded, and it reads ready.
    let readiness = &snapshot["readiness"];
    assert_eq!(readiness["state"], "ready", "{readiness}");
    assert!(
        rows(&readiness["notes"]).all(|note| note["kind"] != "left"
            || !note["text"]
                .as_str()
                .is_some_and(|text| text.contains("not threaded"))),
        "{readiness}"
    );
}

#[tokio::test]
async fn authored_manifold() {
    let snapshot = check_sample(
        "manifold",
        Some(ThreadCallout {
            pilot: 6.8,
            count: 4,
            major: 8.,
            pitch: 1.25,
            tool: "tm6",
        }),
    )
    .await;
    assert_threads("manifold", &snapshot, Some(("M8×1.25", 1.25)));
}

#[tokio::test]
async fn authored_mold() {
    let snapshot = check_sample("mold", None).await;
    assert_threads("mold", &snapshot, None);
}
