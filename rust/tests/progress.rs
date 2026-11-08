#![cfg(feature = "provisional-streaming")]
//! Optional provisional observations use the same evolving-stock/posting loop.
use serde_json::{Value, json};
use std::{cell::Cell, fs, mem::size_of_val, path::PathBuf};
use step2cam::{
    plan,
    progress::{self, PreviewContext, PreviewOptions},
    runtime,
};

fn fixture(path: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(path);
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn task() -> (Value, PreviewContext) {
    let analysis = fixture("tests/fixtures/plate.analysis.json");
    let mesh = fixture("tests/fixtures/plate.mesh.json");
    let library = fixture("demo/tools.json");
    let sample = fixture("tests/fixtures/browser-cam/vise-plate.json");
    let mut plan = plan::plan(&analysis, Some(&mesh), &Default::default()).unwrap();
    plan["setups"][0]["fixtures"] = sample["setup"]["fixtures"].clone();
    for operation in plan["setups"][0]["operations"].as_array_mut().unwrap() {
        if operation["kind"] == "facing" {
            operation["toolId"] = json!("em6");
        }
        if operation["kind"] == "roughing" {
            operation["toolId"] = json!("em12");
        }
    }
    let job = runtime::create_job(&analysis, &mesh, &library, &json!({
        "plan":plan,"stamp":{"requestId":"stream-request","generationId":"generation-1","projectId":"project-1",
        "projectRevision":7,"projectFingerprint":"semantic-fingerprint","sourceHash":analysis["binding"]["source_sha256"]}
    })).unwrap();
    assert_eq!(job["tasks"].as_array().unwrap().len(), 1);
    (
        job["tasks"][0].clone(),
        PreviewContext {
            job_fingerprint: job["jobFingerprint"].as_str().unwrap().into(),
            attempt_id: "execution-attempt-1".into(),
        },
    )
}

#[test]
fn real_bounded_chunks_arrive_before_completion_and_keep_exact_final_artifact() {
    let (task, context) = task();
    let expected = runtime::run_task(&task).unwrap();
    assert_eq!(expected["status"], "complete", "{expected}");
    let completed = Cell::new(false);
    let mut records = vec![];
    let mut bytes = 0;
    let mut first_chunk_before_complete = false;
    let run = progress::run_task_stream(
        &task,
        context.clone(),
        PreviewOptions::default(),
        |text, positions, flags| {
            assert!(!completed.get());
            let event: Value = serde_json::from_str(text).unwrap();
            if records.is_empty() {
                first_chunk_before_complete = event["lastMotionId"]
                    .as_str()
                    .unwrap()
                    .parse::<u64>()
                    .unwrap()
                    < expected["program"]["motions"].as_u64().unwrap();
            }
            assert_eq!(positions.len(), flags.len() * 6);
            assert_eq!(
                event["segmentCount"].as_u64().unwrap() as usize,
                flags.len()
            );
            assert!(positions.iter().all(|value| value.is_finite()));
            assert!(
                flags
                    .iter()
                    .all(|value| value & 15 <= 8 && [0, 16, 32].contains(&(value & 48)))
            );
            let size = text.len() + size_of_val(positions) + flags.len();
            assert!(size <= progress::MAX_CHUNK_BYTES);
            bytes += size;
            let spans = event["motionSpans"].as_array().unwrap();
            assert!(spans.len() <= 64);
            let mut offset = 0;
            for span in spans {
                assert_eq!(span["segmentOffset"], offset);
                offset += span["count"].as_u64().unwrap();
                assert!(
                    span["subdivisionStart"].as_u64().unwrap() + span["count"].as_u64().unwrap()
                        <= span["total"].as_u64().unwrap()
                );
            }
            assert_eq!(offset as usize, flags.len());
            records.push(event);
            Ok(())
        },
    )
    .unwrap();
    completed.set(true);
    assert!(first_chunk_before_complete);
    assert!(!records.is_empty());
    for (sequence, event) in records.iter().enumerate() {
        assert_eq!(event["sequence"], sequence);
        assert_eq!(event["provisional"], true);
        assert_eq!(event["basis"], "nominal-motion-after-post-readback");
        assert_eq!(event["taskFingerprint"], task["taskFingerprint"]);
        assert_eq!(event["taskId"], task["id"]);
        assert_eq!(event["stamp"], task["stamp"]);
        assert_eq!(event["attemptId"], context.attempt_id);
        assert_eq!(event["jobFingerprint"], context.job_fingerprint);
    }
    assert_eq!(run.preview.emitted_bytes, bytes);
    assert!(bytes <= progress::MAX_PREVIEW_BYTES);
    assert!(run.preview.chunks <= progress::MAX_CHUNKS);
    assert!(run.preview.retire_on_completion);
    assert_eq!(run.result, expected);
}

#[test]
fn exhausted_budget_and_callback_failure_never_change_checked_generation() {
    let (task, context) = task();
    let expected = runtime::run_task(&task).unwrap();
    let limited = progress::run_task_stream(
        &task,
        context.clone(),
        PreviewOptions {
            max_preview_bytes: 1,
            ..Default::default()
        },
        |_, _, _| panic!("budget forbids even one complete chunk"),
    )
    .unwrap();
    assert!(limited.preview.truncated);
    assert_eq!(limited.preview.chunks, 0);
    assert_eq!(limited.result, expected);
    let failed = progress::run_task_stream(&task, context, PreviewOptions::default(), |_, _, _| {
        Err("display transport is gone".into())
    })
    .unwrap();
    assert!(failed.preview.callback_failed);
    assert!(failed.preview.truncated);
    assert_eq!(failed.preview.chunks, 1);
    assert_eq!(failed.result, expected);
}

#[test]
fn failed_generation_retires_every_provisional_chunk_and_keeps_prefix_authority() {
    let (mut task, context) = task();
    task["manifest"]["operations"][1]["feed_mm_min"] = json!(1_000_000.);
    task.as_object_mut().unwrap().remove("taskFingerprint");
    task["taskFingerprint"] = json!(runtime::fingerprint(&task));
    let expected = runtime::run_task(&task).unwrap();
    assert_ne!(expected["status"], "complete");
    let run =
        progress::run_task_stream(&task, context, PreviewOptions::default(), |_, _, _| Ok(()))
            .unwrap();
    assert!(run.preview.retire_on_completion);
    assert!(run.preview.reason.as_deref().unwrap().contains("retire"));
    assert_eq!(run.result, expected);
    assert_eq!(run.result["export"]["eligible"], false);
}

#[test]
fn invalid_task_or_missing_execution_identity_emits_no_provisional_data() {
    let (task, context) = task();
    let mut stale = task.clone();
    stale["stamp"]["projectRevision"] = json!(8);
    assert!(
        progress::run_task_stream(
            &stale,
            context.clone(),
            PreviewOptions::default(),
            |_, _, _| panic!("stale task was observed")
        )
        .is_err()
    );
    assert!(
        progress::run_task_stream(
            &task,
            PreviewContext {
                attempt_id: String::new(),
                ..context
            },
            PreviewOptions::default(),
            |_, _, _| panic!("unidentified attempt was observed")
        )
        .is_err()
    );
}

#[test]
fn actual_stock_capture_is_independent_of_path_visibility_and_final_export_authority() {
    let (task, context) = task();
    let expected = runtime::run_task(&task).unwrap();
    let run = progress::run_task_stream(
        &task,
        context,
        PreviewOptions {
            max_preview_bytes: 0,
            simulation: Some(Default::default()),
            ..Default::default()
        },
        |_, _, _| panic!("hidden path preview must not publish geometry"),
    )
    .unwrap();
    assert_eq!(run.result, expected);
    assert!(run.preview.truncated);
    assert_eq!(run.preview.chunks, 0);
    let archive = run.archive.as_ref().expect("actual same-run stock archive");
    let metadata = archive.metadata();
    assert_eq!(metadata["exportAuthority"], false);
    assert_eq!(
        metadata["binding"]["resultFingerprint"],
        expected["resultFingerprint"]
    );
    assert!(archive.retained_bytes() <= step2cam::simulation::MAX_ARCHIVE_BYTES);
    let available = metadata["availableCompleted"].as_u64().unwrap();
    assert!(available > 0);
    let original = archive.snapshot(0, 0.).unwrap();
    let remaining = archive.snapshot(available, 0.).unwrap();
    let top = original["stock"]["max"][2].as_f64().unwrap();
    assert!(
        original["upperMm"]
            .as_array()
            .unwrap()
            .iter()
            .all(|height| height.as_f64() == Some(top))
    );
    assert!(
        remaining["upperMm"]
            .as_array()
            .unwrap()
            .iter()
            .any(|height| height.as_f64().unwrap() < top)
    );
    assert_eq!(remaining["belongsToGeneratedSourcePrefix"], true);
    assert_eq!(remaining["exportAuthority"], false);
}
