//! Run the successful reuse cases with an explicitly compiled test build ID;
//! ordinary native builds without that identity must disable reuse safely.
use serde_json::{Value, json};
use std::{fs, path::PathBuf, sync::OnceLock};
use step2cam::{cache, runtime};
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
fn plan() -> Value {
    let mut plan = fixture("tests/fixtures/rust-golden/plate.plan.json");
    plan["setups"][0]["operations"]
        .as_array_mut()
        .unwrap()
        .retain(|op| op["kind"] == "holes");
    plan["setups"][0]["fixtures"] =
        fixture("tests/fixtures/browser-cam/vise-plate.json")["setup"]["fixtures"].clone();
    plan
}
fn job(plan: Value, request: &str, revision: u64) -> Value {
    let analysis = fixture("tests/fixtures/plate.analysis.json");
    let source = analysis["binding"]["source_sha256"].clone();
    runtime::create_job(&analysis,&fixture("tests/fixtures/plate.mesh.json"),&fixture("examples/tools.example.json"),
        &json!({"plan":plan,"stamp":{"requestId":request,"projectId":"cache-project","projectRevision":revision,"projectFingerprint":format!("revision-{revision}"),"sourceHash":source}})).unwrap()
}
fn prepared() -> &'static (Value, Value) {
    static PREPARED: OnceLock<(Value, Value)> = OnceLock::new();
    PREPARED.get_or_init(|| {
        let job = job(plan(), "request-old", 1);
        let result = runtime::run_task(&job["tasks"][0]).unwrap();
        assert_eq!(result["status"], "complete");
        (job, result)
    })
}
fn enabled() -> bool {
    cache::engine_identity()["buildId"].as_str().is_some()
}
fn rehash(value: &mut Value, field: &str) {
    value.as_object_mut().unwrap().remove(field);
    value[field] = json!(runtime::fingerprint(value));
}
#[test]
fn missing_compiled_identity_disables_reuse_instead_of_trusting_a_client_version_string() {
    let (job, _) = prepared();
    let task = &job["tasks"][0];
    if !enabled() {
        assert!(
            cache::task_cache_key(task)
                .unwrap_err()
                .contains("compiled engine")
        );
    } else {
        assert!(cache::task_cache_key(task).is_ok());
    }
}
#[test]
fn unchanged_whole_setup_rebinds_only_transport_identity_and_finish_job_accepts_it() {
    if !enabled() {
        return;
    }
    let (old_job, old_result) = prepared();
    let old_task = &old_job["tasks"][0];
    let new_job = job(plan(), "request-new", 2);
    let new_task = &new_job["tasks"][0];
    assert_ne!(old_task["taskFingerprint"], new_task["taskFingerprint"]);
    assert_eq!(
        cache::task_cache_key(old_task).unwrap(),
        cache::task_cache_key(new_task).unwrap()
    );
    let rebound = cache::reuse_task(old_task, old_result, new_task).unwrap();
    assert_eq!(rebound["stamp"], new_task["stamp"]);
    assert_eq!(rebound["program"]["stamp"], new_task["stamp"]);
    assert_eq!(
        rebound["program"]["taskFingerprint"],
        new_task["taskFingerprint"]
    );
    assert_eq!(rebound["program"]["nc"], old_result["program"]["nc"]);
    assert_ne!(
        rebound["resultFingerprint"],
        old_result["resultFingerprint"]
    );
    assert_eq!(rebound["reuse"]["kind"], "complete_setup");
    assert_eq!(
        runtime::finish_job(&new_job, &[rebound]).unwrap()["status"],
        "complete"
    );
}
#[test]
fn every_semantic_input_changes_the_key_or_disables_reuse() {
    if !enabled() {
        return;
    }
    let (job, result) = prepared();
    let old = &job["tasks"][0];
    let key = cache::task_cache_key(old).unwrap();
    let mutations: [(&str, fn(&mut Value)); 15] = [
        ("geometry", |task| {
            task["manifest"]["operations"][0]["centers_mm"][0][0] = json!(95.)
        }),
        ("stock", |task| {
            task["manifest"]["stock"]["cell_size_mm"] = json!(0.3)
        }),
        ("pose", |task| {
            task["manifest"]["initial_position_mm"][0] = json!(1.)
        }),
        ("tool", |task| {
            task["manifest"]["tools"][0]["cutter"]["diameter_mm"] = json!(4.1)
        }),
        ("feed", |task| {
            task["manifest"]["operations"][0]["feed_mm_min"] = json!(149.)
        }),
        ("machine", |task| {
            task["machine"]["max_spindle_rpm"] = json!(23000.)
        }),
        ("fixture", |task| {
            task["manifest"]["verification"]["scene"]["scene"]["bodies"][0]["z_max_mm"] = json!(-3.)
        }),
        ("verification budget", |task| {
            task["manifest"]["verification"]["stock_contact"]["max_nodes"] = json!(199999)
        }),
        ("tool change", |task| {
            task["manifest"]["tool_change"]["xy_mm"][0] = json!(1.)
        }),
        ("cutting provenance", |task| {
            task["cuttingData"][0]["source"] = json!("changed")
        }),
        ("selected part", |task| {
            task["sourceBinding"]["part"] = json!(1)
        }),
        ("raw setup declarations", |task| {
            task["planningFingerprint"] = json!("f".repeat(64))
        }),
        ("fixture declaration", |task| {
            task["fixtures"][0]["frame"]["origin"][1] = json!(-7.)
        }),
        ("stock provenance", |task| {
            task["stockProvenance"]["originModel"][0] = json!(-53.)
        }),
        ("incomplete preparation", |task| {
            task["preparationComplete"] = json!(false)
        }),
    ];
    for (name, mutate) in mutations {
        let mut changed = old.clone();
        mutate(&mut changed);
        rehash(&mut changed, "taskFingerprint");
        assert!(
            cache::task_cache_key(&changed).map_or(true, |changed_key| changed_key != key),
            "{name}"
        );
        assert!(cache::reuse_task(old, result, &changed).is_err(), "{name}");
    }
}
#[test]
fn original_clearance_declarations_remain_dependencies_even_if_the_lowered_motion_is_identical() {
    if !enabled() {
        return;
    }
    let mut first = plan();
    first["setups"][0]["operations"][0]["exit_clear_mm"] = json!(9.);
    let mut second = first.clone();
    second["setups"][0]["operations"][0]["exit_clear_mm"] = json!(10.);
    let first = job(first, "same", 1);
    let second = job(second, "same", 1);
    assert_eq!(
        first["tasks"][0]["manifest"],
        second["tasks"][0]["manifest"]
    );
    assert_ne!(
        cache::task_cache_key(&first["tasks"][0]).unwrap(),
        cache::task_cache_key(&second["tasks"][0]).unwrap()
    );
}
#[test]
fn mutations_partial_uncertain_and_status_only_candidates_are_rejected() {
    if !enabled() {
        return;
    }
    let (job, result) = prepared();
    let task = &job["tasks"][0];
    let mutations: [fn(&mut Value); 8] = [
        |result| result["status"] = json!("partial"),
        |result| result["program"]["uncertain"] = json!(1),
        |result| result["program"]["verification"]["clearMotions"] = json!(0),
        |result| result["operationOutcomes"][0]["status"] = json!("refused"),
        |result| result["program"]["stamp"]["projectRevision"] = json!(999),
        |result| {
            result["program"]["operations"]
                .as_array_mut()
                .unwrap()
                .pop();
        },
        |result| {
            result["program"]["checks"]["restricted_linuxcnc_modal_readback"] = json!("not_run")
        },
        |result| result["program"]["verification"]["uncertainMaterialReports"] = json!(1),
    ];
    for mutate in mutations {
        let mut changed = result.clone();
        mutate(&mut changed);
        rehash(&mut changed, "resultFingerprint");
        assert!(cache::reuse_task(task, &changed, task).is_err());
    }
    let mut changed = result.clone();
    changed["program"]["nc"] = json!("M2\n");
    assert!(
        cache::reuse_task(task, &changed, task)
            .unwrap_err()
            .contains("fingerprint")
    );
    let mut changed = task.clone();
    changed["machine"]["decimals"] = json!(6);
    assert!(cache::reuse_task(&changed, result, task).is_err());
}
#[test]
fn wrong_source_or_compiled_engine_disables_candidate_even_after_integrity_rehash() {
    if !enabled() {
        return;
    }
    let (job, result) = prepared();
    let task = &job["tasks"][0];
    for field in ["sourceHash", "engineBuildId"] {
        let mut changed = task.clone();
        changed["stamp"][field] = json!("f".repeat(64));
        rehash(&mut changed, "taskFingerprint");
        assert!(
            cache::reuse_task(task, result, &changed).is_err(),
            "{field}"
        );
    }
}
