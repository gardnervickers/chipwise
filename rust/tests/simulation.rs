#![cfg(feature = "provisional-streaming")]
use camlib::{
    motion::Motion,
    stream::{DEFAULT_FRAME_LIMIT, StreamManifest, StreamReceiver},
    verification::Status,
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
use step2cam::{
    post::PostObserver,
    runtime,
    simulation::{ReplayArchive, ReplayOptions},
};

fn fixture(path: &str) -> Value {
    serde_json::from_str(
        &fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join(path),
        )
        .unwrap(),
    )
    .unwrap()
}
fn task(with_target: bool) -> Value {
    let analysis = fixture("tests/fixtures/plate.analysis.json");
    let mesh = fixture("tests/fixtures/plate.mesh.json");
    let mut plan = fixture("tests/fixtures/rust-golden/plate.plan.json");
    plan["setups"][0]["operations"]
        .as_array_mut()
        .unwrap()
        .retain(|op| op["kind"] == "holes" && op["diameter"] == 4.2);
    plan["setups"][0]["fixtures"] =
        fixture("tests/fixtures/browser-cam/vise-plate.json")["setup"]["fixtures"].clone();
    if with_target {
        plan["setups"][0]["materialChecks"] = json!([{"after_operation":null,"target":{"version":1,"units":"mm","id":"protected-inset-top","revision":"1","floor_z_mm":-11.,"floor_error_mm":0.,
        "machining_region":{"version":1,"units":"mm","name":"retained-inset","boundary_error_mm":0.,"source":null,"components":[{"outer":{"vertices":[[0.,0.,0.],[104.,0.,0.],[104.,64.,0.],[0.,64.,0.]]},"holes":[{"vertices":[[20.,20.,0.],[20.,30.,0.],[30.,30.,0.],[30.,20.,0.]]}]}]}}}]);
    }
    runtime::create_job(&analysis,&mesh,&fixture("examples/tools.example.json"),&json!({"plan":plan,"stamp":{"requestId":"sim-request","sourceHash":analysis["binding"]["source_sha256"]}})).unwrap()["tasks"][0].clone()
}
struct Capture {
    archive: ReplayArchive,
    frames: Vec<Vec<u8>>,
    motions: Vec<Motion>,
}
impl PostObserver for Capture {
    fn stock_chunk(
        &mut self,
        raw: &[u8],
        motion: &Motion,
        status: Option<Status>,
        _: Option<&[u8]>,
    ) -> Result<(), String> {
        self.archive.push(raw, motion, status)?;
        self.frames.push(raw.to_vec());
        self.motions.push(motion.clone());
        Ok(())
    }
    fn diagnostic(
        &mut self,
        motion: &Motion,
        check: &camlib::stream_verification::Check,
    ) -> Result<(), String> {
        self.archive.record_diagnostic(Some(motion), check)
    }
    fn material_report(
        &mut self,
        check: &camlib::stream_verification::Check,
    ) -> Result<(), String> {
        self.archive.record_diagnostic(None, check)
    }
}
fn capture(task: &Value, options: ReplayOptions) -> (Capture, Value) {
    let mut capture = Capture {
        archive: ReplayArchive::new(task, options).unwrap(),
        frames: vec![],
        motions: vec![],
    };
    let result = runtime::run_task_observed(task, Some(&mut capture)).unwrap();
    capture.archive.bind_final(&result).unwrap();
    (capture, result)
}

#[test]
fn exact_checked_delta_replay_matches_native_receiver_and_backward_scrubbing_is_repeatable() {
    let task = task(false);
    let mut options = ReplayOptions::default();
    options.checkpoint_every = 2;
    options.max_checkpoints = 4;
    let (capture, result) = capture(&task, options);
    assert_eq!(result, runtime::run_task(&task).unwrap());
    let manifest: StreamManifest = serde_json::from_value(task["manifest"].clone()).unwrap();
    let mut receiver = StreamReceiver::new(manifest).unwrap();
    for frame in &capture.frames {
        receiver.accept(frame, DEFAULT_FRAME_LIMIT).unwrap();
    }
    let end = capture
        .archive
        .snapshot(capture.frames.len() as u64, 0.)
        .unwrap();
    assert_eq!(
        end["stockVolume"],
        serde_json::to_value(receiver.stock().unwrap().volume()).unwrap()
    );
    assert!(end["stockVolume"]["removed_upper_mm3"].as_f64().unwrap() > 0.);
    let start = capture.archive.snapshot(0, 0.).unwrap();
    assert_eq!(start["stockVolume"]["removed_upper_mm3"], 0.);
    capture.archive.snapshot(3, 0.).unwrap();
    assert_eq!(
        end,
        capture
            .archive
            .snapshot(capture.frames.len() as u64, 0.)
            .unwrap()
    );
    assert_eq!(
        end["binding"]["resultFingerprint"],
        result["resultFingerprint"]
    );
    assert_eq!(end["binding"]["basis"], "planned_source_motion");
    assert_eq!(end["binding"]["postedRoundedReplay"], false);
    assert_eq!(end["belongsToGeneratedSourcePrefix"], true);
    assert_eq!(end["exportAuthority"], false);
    assert!(end["displayGrid"][0].as_u64().unwrap() <= 64);
    assert_eq!(
        end["lowerMm"].as_array().unwrap().len(),
        end["upperMm"].as_array().unwrap().len()
    );
}

#[test]
fn partial_sweep_and_nominal_time_queries_use_the_real_next_motion_without_mutating_history() {
    let task = task(false);
    let (capture, _) = capture(&task, ReplayOptions::default());
    let frame = capture
        .motions
        .iter()
        .position(|motion| motion.kind == camlib::motion::MoveKind::Plunge)
        .unwrap();
    let before = capture.archive.snapshot(frame as u64, 0.).unwrap();
    let half = capture.archive.snapshot(frame as u64, 0.5).unwrap();
    let after = capture.archive.snapshot(frame as u64 + 1, 0.).unwrap();
    let endpoint = capture.archive.snapshot(frame as u64, 1.).unwrap();
    assert_eq!(endpoint["stockVolume"], after["stockVolume"]);
    assert_eq!(endpoint["lowerMm"], after["lowerMm"]);
    assert_eq!(endpoint["upperMm"], after["upperMm"]);
    assert!(
        before["stockVolume"]["removed_upper_mm3"].as_f64().unwrap()
            <= half["stockVolume"]["removed_upper_mm3"].as_f64().unwrap()
    );
    assert!(
        half["stockVolume"]["removed_lower_mm3"].as_f64().unwrap()
            <= after["stockVolume"]["removed_upper_mm3"].as_f64().unwrap()
    );
    assert_eq!(before, capture.archive.snapshot(frame as u64, 0.).unwrap());
    let time = half["nominalTimeSeconds"].as_f64().unwrap();
    let by_time = capture.archive.snapshot_time(time).unwrap();
    assert_eq!(by_time["cursor"]["completed"], half["cursor"]["completed"]);
    assert!((by_time["cursor"]["fraction"].as_f64().unwrap() - 0.5).abs() < 1e-9);
    assert!(half["tool"]["sourceMotion"]["id"].is_string());
}

#[test]
fn exhausted_archive_exposes_only_reconstructible_history_and_never_fakes_final_stock() {
    let task = task(false);
    let mut options = ReplayOptions::default();
    options.max_frames = 2;
    let (capture, result) = capture(&task, options);
    let metadata = capture.archive.metadata();
    assert_eq!(metadata["truncated"], true);
    assert_eq!(metadata["availableCompleted"], 2);
    assert_eq!(
        metadata["authoritativeCompleted"],
        result["program"]["motions"]
    );
    assert!(metadata["authoritativeCompleted"].as_u64().unwrap() > 2);
    assert!(
        capture
            .archive
            .snapshot(3, 0.)
            .unwrap_err()
            .contains("unavailable")
    );
    assert!(capture.archive.snapshot(2, 0.5).is_err());
    assert!(capture.archive.retained_bytes() <= ReplayOptions::default().max_bytes);
    let mut options = ReplayOptions::default();
    options.max_bytes = 1024;
    assert!(
        ReplayArchive::new(&task, options)
            .err()
            .unwrap()
            .contains("budget")
    );
}

fn proposed(tool: &str, kind: &str, start: [f64; 3], end: [f64; 3]) -> Value {
    json!({"id":"9007199254740993","operation":"simulation-probe","tool":tool,"kind":kind,"curve":{"kind":"line","start":start,"end":end},"feed_mm_min":if kind=="rapid"{Value::Null}else{json!(100.)}})
}
#[test]
fn rapid_into_current_stock_and_fixture_contacts_have_distinct_read_only_witnesses() {
    let task = task(false);
    let (capture, _) = capture(&task, ReplayOptions::default());
    let tool = task["manifest"]["tools"][0]["id"].as_str().unwrap();
    let before = capture.archive.snapshot(0, 0.).unwrap();
    let stock = capture
        .archive
        .probe_motion(
            0,
            0.,
            &proposed(tool, "rapid", [25., 25., 10.], [25., 25., -5.]),
        )
        .unwrap();
    assert_eq!(stock["status"], "violation");
    assert_eq!(stock["stockContact"]["status"], "violation");
    assert!(
        stock["stockContact"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| !finding["finding"]["witness"].is_null())
    );
    assert_eq!(stock["proposedMotion"]["id"], "9007199254740993");
    let jaw = capture
        .archive
        .probe_motion(
            0,
            0.,
            &proposed(tool, "cut", [22., -6., -8.], [82., -6., -8.]),
        )
        .unwrap();
    assert_eq!(jaw["status"], "violation");
    assert!(
        jaw["scene"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(
                |finding| finding["object_id"] == "vise-fixed-jaw" && !finding["witness"].is_null()
            )
    );
    assert_eq!(capture.archive.snapshot(0, 0.).unwrap(), before);
    assert_eq!(jaw["stockMutated"], false);
}

#[test]
fn target_gouging_remains_separate_from_permitted_cutting_of_current_stock() {
    let task = task(true);
    let (capture, result) = capture(&task, ReplayOptions::default());
    assert_eq!(result["status"], "complete", "{}", result["error"]);
    let tool = task["manifest"]["tools"][0]["id"].as_str().unwrap();
    let result = capture
        .archive
        .probe_motion(
            0,
            0.,
            &proposed(tool, "plunge", [25., 25., 2.], [25., 25., -3.]),
        )
        .unwrap();
    assert_eq!(result["status"], "violation");
    assert!(
        result["materialTargets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|report| report["target_id"] == "protected-inset-top"
                && report["gouge"]["assessment"] == "definite_excess"),
        "{result}"
    );
    assert_eq!(result["exportAuthority"], false);
}

#[test]
fn changed_result_cannot_bind_and_unknown_rapid_time_is_not_invented() {
    let mut task = task(false);
    task["machine"]
        .as_object_mut()
        .unwrap()
        .remove("rapid_mm_min");
    task.as_object_mut().unwrap().remove("taskFingerprint");
    task["taskFingerprint"] = json!(runtime::fingerprint(&task));
    let mut capture = Capture {
        archive: ReplayArchive::new(&task, ReplayOptions::default()).unwrap(),
        frames: vec![],
        motions: vec![],
    };
    let result = runtime::run_task_observed(&task, Some(&mut capture)).unwrap();
    let mut changed = result.clone();
    changed["program"]["nc"] = json!("M2\n");
    assert!(
        capture
            .archive
            .bind_final(&changed)
            .unwrap_err()
            .contains("stale or changed")
    );
    capture.archive.bind_final(&result).unwrap();
    assert!(
        capture
            .archive
            .snapshot_time(0.01)
            .unwrap_err()
            .contains("declared rapid speed")
    );
    let timeline = capture.archive.timeline(0, 256).unwrap();
    assert!(timeline["frames"][0]["endSeconds"].is_null());
}

#[test]
fn failed_operation_trial_history_is_fenced_from_the_exported_successful_prefix() {
    let analysis = fixture("tests/fixtures/plate.analysis.json");
    let mesh = fixture("tests/fixtures/plate.mesh.json");
    let mut plan = fixture("tests/fixtures/rust-golden/plate.plan.json");
    plan["setups"][0]["operations"]
        .as_array_mut()
        .unwrap()
        .retain(|op| op["kind"] == "holes");
    plan["setups"][0]["operations"]
        .as_array_mut()
        .unwrap()
        .truncate(2);
    let mut library = fixture("examples/tools.example.json");
    library["machine"]["max_feed_mm_min"] = json!(160.);
    let task =
        runtime::create_job(&analysis, &mesh, &library, &json!({"plan":plan})).unwrap()["tasks"][0]
            .clone();
    let (capture, result) = capture(&task, ReplayOptions::default());
    assert_eq!(result["status"], "partial", "{}", result["error"]);
    let metadata = capture.archive.metadata();
    let authoritative = metadata["authoritativeCompleted"].as_u64().unwrap();
    let available = metadata["availableCompleted"].as_u64().unwrap();
    assert!(available > authoritative);
    assert_eq!(metadata["trialHistory"], true);
    let trial = capture.archive.snapshot(available, 0.).unwrap();
    assert_eq!(trial["belongsToGeneratedSourcePrefix"], false);
    assert_eq!(trial["provisional"], true);
    assert_eq!(trial["exportAuthority"], false);
    let prefix = capture.archive.snapshot(authoritative, 0.).unwrap();
    assert_eq!(prefix["belongsToGeneratedSourcePrefix"], true);
    assert_eq!(prefix["trialHistory"], true);
}
