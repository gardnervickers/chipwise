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
    Job, StatusCode, Value, assert_program_never_dwells_or_feeds_nowhere, ops, request,
    response_bytes, rev,
};
use posted::{
    PostedSetup, assert_posted_flat_rows, check_playback_times, check_sheet_heights,
    distance_fed_below_a_land, land_at, posted_feed_moves,
};
use proof::rows;

/// A sample's default job, planned, verified and posted once.
struct Sample {
    job: Job,
    /// The settled snapshot.
    snapshot: Value,
    /// The post response.
    post: Value,
    /// The posted programs, in the order of the post response's files.
    programs: Vec<String>,
}

/// Plan the sample's default job once and run the checks every sample shares
/// on it and on each posted program. Returns the job for the sample's own
/// checks. A sample is planned with its default settings only: material and
/// settings variants belong on the cube or a coupon.
async fn check_sample(name: &'static str) -> Sample {
    let job = Job::sample(name).await;
    let plan = job.plan(1).await;
    let proof = proof::check_proof(name, &job, rev(&plan)).await;
    let mut programs = Vec::new();
    for file in rows(&proof.post["files"]) {
        let url = file["url"].as_str().unwrap();
        let bytes = response_bytes(request("GET", url, "", "", None).await, StatusCode::OK).await;
        let program = String::from_utf8(bytes).unwrap();
        assert_program_never_dwells_or_feeds_nowhere(file["name"].as_str().unwrap(), &program);
        programs.push(program);
    }
    Sample {
        job,
        snapshot: proof.snapshot,
        post: proof.post,
        programs,
    }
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
    check_two_sided_sheet("bracket", &sample).await;
}

#[tokio::test]
async fn default_manifold() {
    let sample = check_sample("manifold").await;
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
    // proud of the jaws by the depth the first profile reached.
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
    assert!(holding("Vise").contains("Stock stands 34.7 mm proud."));
    assert!(text.contains("Stock on entry 104 x 74 x 41 mm"), "{text}");
    assert!(text.contains("Check: Z0 is 34.7 mm above the jaw tops."));
    let program = &flip.program;
    assert!(program.contains("(PROGRAM Stock = 104.00 x 74.00 x 41.00 mm)"));
    assert!(program.contains("(PROGRAM Z0 is 34.7 mm above the jaw tops)"));
}

#[tokio::test]
async fn default_mold() {
    let sample = check_sample("mold").await;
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
}
