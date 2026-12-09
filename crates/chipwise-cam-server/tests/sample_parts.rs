//! The whole-part integration tests: one per sample part in cam/samples/,
//! each planning its default job once and holding every check that needs
//! that part. Everything else is tested on the cube or a coupon (AGENTS.md
//! "Tests"). Adding a test here means removing or speeding up another.

#[allow(dead_code)] // This binary uses a subset of the helpers shared by tests/api.rs.
#[path = "api/common.rs"]
mod common;
#[allow(dead_code)] // tests/api.rs runs the same checks on coupons.
#[path = "support/posted.rs"]
mod posted;
#[allow(dead_code)] // tests/proof_consistency.rs writes the empty-program sample.
#[path = "support/proof.rs"]
mod proof;

use chipwise_gcode::{contract::MachineConfig, linuxcnc::interpret};
use common::{
    Job, StatusCode, Value, assert_no_rubbing, assert_program_never_dwells_or_feeds_nowhere,
    assert_simulation_available, assert_spindle_on_for_every_cut, assert_verification_passed, ops,
    request, response_bytes, rev, test_wait,
};
use posted::{
    PostedSetup, assert_posted_flat_rows, check_playback_times, check_sheet_heights,
    distance_fed_below_a_land, land_at, posted_feed_moves,
};
use proof::rows;
use std::time::Duration;

const SAMPLE_PLAN_WAIT: Duration = Duration::from_secs(480);

/// A sample's default job, planned, verified and posted once.
struct Sample {
    job: Job,
    /// The settled snapshot.
    snapshot: Value,
    /// The post response.
    post: Value,
    /// The posted programs, in the order of the post response's files.
    programs: Vec<String>,
    /// The verification of the planned revision.
    verification: Value,
}

/// Plan the sample's default job once and run the checks every sample shares
/// on it and on each posted program. Returns the job for the sample's own
/// checks. A sample is planned with its default settings only: material and
/// settings variants belong on the cube or a coupon.
async fn check_sample(name: &'static str) -> Sample {
    let job = Job::sample(name).await;
    // The mold plans for about four minutes on a busy host. Stay under the
    // ten minutes after which the test runner stops a test.
    let plan = job.plan_within(1, test_wait().max(SAMPLE_PLAN_WAIT)).await;
    let proof = proof::check_proof(name, &job, rev(&plan)).await;
    let mut programs = Vec::new();
    for file in rows(&proof.post["files"]) {
        let url = file["url"].as_str().unwrap();
        let bytes = response_bytes(request("GET", url, "", "", None).await, StatusCode::OK).await;
        let program = String::from_utf8(bytes).unwrap();
        assert_program_never_dwells_or_feeds_nowhere(file["name"].as_str().unwrap(), &program);
        assert_spindle_on_for_every_cut(file["name"].as_str().unwrap(), &program);
        programs.push(program);
    }
    assert_default_job_is_complete(name, &proof.snapshot);
    assert_held_adequately(name, &proof.snapshot);
    let verification = job.verify(rev(&plan)).await;
    // The mold's default job leaves stock for the operator to accept; the
    // others pass outright.
    if name == "mold" {
        assert_simulation_available(&verification);
    } else {
        assert_verification_passed(&verification);
    }
    Sample {
        job,
        snapshot: proof.snapshot,
        post: proof.post,
        programs,
        verification,
    }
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

/// A two-sided sample posts one program per setup, in G54 then G55, and each
/// setup's sheet heights match its posted moves. Returns the setups and the
/// text sheet.
async fn check_two_sided_sheet(name: &str, sample: &Sample) -> (Vec<PostedSetup>, String) {
    let (setups, text) = check_sheet_heights(name, &sample.job).await;
    assert_eq!(setups.len(), 2, "{name}");
    for (setup, wcs) in setups.iter().zip(["G54", "G55"]) {
        assert_eq!(setup.sheet["wcs"], wcs, "{name}");
        assert!(setup.facing_retract, "{name} {wcs}");
    }
    assert!(setups[0].cycle_retract, "{name} G54");
    (setups, text)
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
    let sample = check_sample("bracket").await;
    assert_threads("bracket", &sample.snapshot, Some(("M5×0.8", 0.8)));
    let enabled = || ops(&sample.snapshot).filter(|op| op["enabled"] == true);
    // The deep holes take the long spot drill, and each drilled size its drill.
    assert!(enabled().any(|op| op["kind"] == "spot" && op["toolId"] == "spot-long"));
    for tool in ["drill6", "drill9"] {
        assert!(enabled().any(|op| op["toolId"] == tool), "{tool}");
    }
    let blind = enabled()
        .find(|op| op["toolId"] == "drill4.2")
        .expect("bracket Ø4.2 blind drill");
    assert!(blind["zMin"].as_f64().is_some_and(|z| z < 0.), "{blind}");
    check_two_sided_sheet("bracket", &sample).await;
}

#[tokio::test]
async fn default_manifold() {
    let sample = check_sample("manifold").await;
    assert_threads("manifold", &sample.snapshot, Some(("M8×1.25", 1.25)));
    let snapshot = &sample.snapshot;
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
            generates(snapshot, setup, kind, name),
            "setup {setup} {kind} {name}: {}",
            snapshot["setups"][setup]["ops"]
        );
    }

    // The flipped setup starts from the stock the first one left, standing
    // proud of the jaws by the depth the first profile reached. The default
    // grip is 15% of that 41 mm carried stock, 6.15 mm.
    let (setups, text) = check_two_sided_sheet("manifold", &sample).await;
    let flip = &setups[1];
    let holding = |label: &str| {
        rows(&flip.sheet["hold"])
            .find(|fact| fact["label"] == label)
            .unwrap()["value"]
            .as_str()
            .unwrap()
    };
    assert_eq!(holding("Stock on entry"), "104 × 74 × 41 mm");
    assert!(
        holding("Vise").contains("Stock stands 34.9 mm proud."),
        "{}",
        holding("Vise")
    );
    assert!(text.contains("Stock on entry 104 x 74 x 41 mm"), "{text}");
    assert!(text.contains("Check: Z0 is 34.9 mm above the jaw tops."), "{text}");
    let program = &flip.program;
    assert!(program.contains("(PROGRAM Stock = 104.00 x 74.00 x 41.00 mm)"));
    assert!(program.contains("(PROGRAM Z0 is 34.9 mm above the jaw tops)"));
}

#[tokio::test]
async fn default_mold() {
    let sample = check_sample("mold").await;
    assert_threads("mold", &sample.snapshot, None);
    let snapshot = &sample.snapshot;
    check_playback_times(&sample.job, snapshot).await;

    // Steep walls and shallow areas split at 45°, chosen automatically: by
    // the steep and shallow pass when the job has one, else by the waterline.
    let surface = ops(snapshot).find(|op| op["kind"] == "steepShallow");
    let split = match surface {
        Some(pass) => &pass["params"]["crossoverSlope"],
        None => {
            let steep = ops(snapshot).find(|op| op["kind"] == "waterline");
            &steep.expect("a steep waterline")["params"]["slopeMin"]
        }
    };
    assert_eq!(split["value"], 45.0, "{split}");
    assert_eq!(split["source"], "auto", "{split}");

    // The flats are finished by their own operations: the top face in
    // one-way rows, the cavity floor zig-zag.
    let top = &snapshot["setups"][0];
    let operation = |name| rows(&top["ops"]).find(|op| op["name"] == name);
    let top_finish = operation("Finish top face Z-1").unwrap();
    let floor_finish = operation("Finish floor Z-13").unwrap();
    assert_eq!(top_finish["status"], "generated", "{top_finish}");
    assert_eq!(floor_finish["status"], "generated", "{floor_finish}");
    assert_eq!(top_finish["params"]["linking"]["value"], "oneWay");
    assert_eq!(floor_finish["params"]["linking"]["value"], "zigzag");
    let posted = &sample.post;
    assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
    let program = interpret(&sample.programs[0], &MachineConfig::default());
    let feed_moves = |op: &Value| posted_feed_moves(posted, &program, op["id"].as_str().unwrap());
    const TOL: f64 = 0.005;
    assert_posted_flat_rows(feed_moves(top_finish), -1.0, TOL, true);
    assert_posted_flat_rows(feed_moves(floor_finish), -13.0, TOL, false);

    // The surface finish works below the top land and never crosses it.
    let surface_finish = surface
        .or_else(|| operation("Cross finish surface"))
        .expect("a surface finish");
    assert_eq!(surface_finish["status"], "generated", "{surface_finish}");
    let land = land_at(
        include_bytes!("../../../cam/samples/mold.step"),
        top,
        -1.0,
        TOL,
    );
    assert!(land.area() > 1000.0);
    let below = distance_fed_below_a_land(feed_moves(surface_finish), &land, -1.0, TOL);
    assert!(below > 100.0, "{below} mm");

    // Wavefront Adaptive roughs the mold, and its posted program replays
    // with no gouge, collision or rapid into stock. Issue #89 was such a
    // rapid, over a skin of stock on the faced top; the stock the adaptive
    // strategy reads is now the shared one (private_stock_models.rs).
    let roughing = rows(&top["ops"])
        .find(|op| op["kind"] == "adaptive")
        .expect("Wavefront Adaptive roughing");
    assert_eq!(roughing["status"], "generated", "{roughing}");
    let dangers: Vec<_> = rows(&sample.verification["problems"])
        .filter(|problem| {
            matches!(
                problem["kind"].as_str(),
                Some("gouge" | "collision" | "rapid_into_stock")
            )
        })
        .collect();
    assert!(dangers.is_empty(), "{dangers:?}");
}
