use std::time::Instant;

use chipwise_camcheck::{RunOptions, run_case};
use sha2::{Digest, Sha256};

use super::*;

// SHA-256 of the deterministic responses for the default sample jobs. The
// verification projection leaves out revision links, which contain the job ID.
struct Digests {
    verification: &'static str,
    volume_192: &'static str,
    volume_384: &'static str,
    deviation_mesh: &'static str,
    operation_preview: &'static str,
    scoped_history: &'static str,
}

#[tokio::test]
#[ignore = "full-size workbench replay and both playback resolutions"]
async fn workbench_preview_bracket() {
    workbench_preview(
        "bracket",
        Digests {
            verification: "fbedaf2c859b8facce08c1a409a2393509827a5522df2831d6ffa4a89c37f1cf",
            volume_192: "af93bf32002954516637249677b88e7df3bd5f7d5400d00e55dc6f893e32ee0a",
            volume_384: "d86be99521e563bdd1ca0c52cce9c277e5131a5ef9357b077729ccc34ad6dfa9",
            deviation_mesh: "00e7f5356ea2a6c90a8503f1d4229153bce92f46fb5c609537e22e3447a5c98c",
            operation_preview: "f2aaf49d8d383f7e5042ed204814e7b32f6873c3f37f4027d5ec1e5cab0c1c90",
            scoped_history: "e1f0fcf582510a309e49ed6afebe566e056b7dd74aedfbf83e2079e106a89023",
        },
    )
    .await;
}

#[tokio::test]
#[ignore = "full-size workbench replay and both playback resolutions"]
async fn workbench_preview_mold() {
    workbench_preview(
        "mold",
        Digests {
            verification: "d17ec393d3e07058e0640328d1f5bf527779f200d30281c4cc729c07610ace52",
            volume_192: "6c603b0ff7acea997ae7c12ea36f6943025685c8ac1b362092e670cd1e7b68fc",
            volume_384: "e336c55ff8f4b0cde3bed9b0a6de44f55c649843491613116f2f1b4953bb9863",
            deviation_mesh: "23296a399ddfbe8a9e145f691fa16adc0b38eb3634dc3c5f17b537da4df5c6c2",
            operation_preview: "78e92d5023c919904111da8710b91163964c06994fc76378299781d9d11ef1f0",
            scoped_history: "c2c75e0f6be2441cf6ca21133dcc60ebe3fee0d78e98fd4a765fa1534c47cd01",
        },
    )
    .await;
}

async fn workbench_preview(sample: &str, expected: Digests) {
    let server = App::open_with_registry(None, None).unwrap();
    let app = super::super::super::router_for(server.clone());
    let started = Instant::now();
    let created = call(
        &app,
        "POST",
        "/api/jobs",
        json!({"sample":sample}),
        StatusCode::ACCEPTED,
    )
    .await;
    let id = created["jobId"].as_str().unwrap();
    let job = format!("/api/jobs/{id}");
    let session = server.find(id).unwrap();
    let (_, mut events) = session.subscribe().unwrap();
    while session.lock().unwrap().working {
        if let Err(RecvError::Closed) = events.recv().await {
            panic!("job event stream closed during planning");
        }
    }
    timing(sample, "plan available", started);
    let (part, planned, rev) = {
        let state = session.lock().unwrap();
        (
            state.part.clone().unwrap(),
            state.require_plan().unwrap(),
            state.rev,
        )
    };
    let setup = planned
        .programs
        .iter()
        .find(|s| !s.toolpaths.is_empty())
        .unwrap();

    let sim = format!("{job}/sim?rev={rev}&setup={}", setup.setup);
    let started = Instant::now();
    let playing: Value = serde_json::from_slice(&response(&app, "GET", &sim).await).unwrap();
    timing(sample, "playback manifest", started);
    let verification = wait_for_current_verification(&app, &job).await;
    timing(sample, "background verification", started);
    // The same playback, now with what the check found.
    let manifest: Value = serde_json::from_slice(&response(&app, "GET", &sim).await).unwrap();
    assert_eq!(manifest["verified"], true);
    assert_eq!(manifest["segments"], playing["segments"]);
    check_bytes(
        sample,
        "verification metrics",
        &serde_json::to_vec(&json!({
            "summary":manifest["summary"],
            "problems":verification["problems"],
            "problemGroups":verification["problemGroups"],
            "deviationTolerance":verification["deviationTolerance"],
        }))
        .unwrap(),
        expected.verification,
    );
    let volume = manifest["volume"]["url"].as_str().unwrap();
    let started = Instant::now();
    check_bytes(
        sample,
        "playback volume 192",
        &response(&app, "GET", volume).await,
        expected.volume_192,
    );
    timing(sample, "playback volume 192", started);
    let started = Instant::now();
    check_bytes(
        sample,
        "playback volume 384",
        &response(
            &app,
            "GET",
            &volume.replace("resolution=192", "resolution=384"),
        )
        .await,
        expected.volume_384,
    );
    timing(sample, "playback volume 384", started);
    let started = Instant::now();
    let mesh = verification["deviationMesh"].as_str().unwrap();
    check_bytes(
        sample,
        "deviation mesh",
        &response(&app, "GET", mesh).await,
        expected.deviation_mesh,
    );
    timing(sample, "deviation mesh", started);

    let mut cuts = setup.toolpaths.iter().filter(|p| p.cutting_length() > 0.);
    let first = cuts.next().unwrap();
    let preview_path = format!("{job}/ops/{}/next/plan", first.op.0);
    let started = Instant::now();
    let bytes = response(&app, "POST", &preview_path).await;
    timing(sample, "operation preview", started);
    let preview: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(preview["gates"].is_array(), "{}", preview["gatesReason"]);
    check_bytes(
        sample,
        "operation preview",
        &bytes,
        expected.operation_preview,
    );
    let started = Instant::now();
    assert!(
        response(&app, "POST", &preview_path).await == bytes,
        "{sample} repeat preview changed bytes"
    );
    timing(sample, "repeat operation preview", started);

    // Exercise historical checkpoints and nonzero allowance with two paths
    // from the same plan, using the same stock, meshes and tooling as the
    // operation preview. The HTTP operation route only checks a single path.
    let case_for = |path: &chipwise_toolpath::Toolpath| {
        let op = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == path.op.0)
            .unwrap();
        oracle::operation_case(&part, &planned, op, path).unwrap()
    };
    let mut history = case_for(first);
    let second = case_for(cuts.next().expect("another default cutting operation"));
    history.face_sets.extend(second.face_sets);
    for tool in second.tools {
        if !history.tools.iter().any(|known| known.id() == tool.id()) {
            history.tools.push(tool);
        }
    }
    history.operations.extend(second.operations);
    let scope_face = history.part.face_of()[0];
    history
        .face_sets
        .insert("historyScope".into(), [scope_face].into());
    history.operations[1]
        .target_faces
        .push("historyScope".into());
    history.operations[1].allowance_mm = 0.2;
    let started = Instant::now();
    let report = run_case(
        &history,
        &RunOptions {
            run_mutations: false,
            ..RunOptions::default()
        },
    )
    .unwrap();
    timing(sample, "scoped historical metrics and gates", started);
    let metrics = report.metrics.as_ref().expect("oracle stock evidence");
    assert_eq!(metrics.per_operation.len(), 2);
    assert!(
        metrics.per_operation[&history.operations[1].path.op.0]
            .faces
            .contains_key("historyScope")
    );
    check_bytes(
        sample,
        "scoped historical metrics and gates",
        &serde_json::to_vec(&(&report.metrics, &report.gates)).unwrap(),
        expected.scoped_history,
    );
}

async fn response(app: &Router, method: &str, uri: &str) -> axum::body::Bytes {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(
        status,
        StatusCode::OK,
        "{uri}: {}",
        String::from_utf8_lossy(&body)
    );
    body
}

fn timing(sample: &str, phase: &str, start: Instant) {
    eprintln!(
        "workbench preview {sample} {phase} {:.3} ms",
        start.elapsed().as_secs_f64() * 1000.
    );
}

fn check_bytes(sample: &str, artifact: &str, bytes: &[u8], expected: &str) {
    let digest = format!("{:x}", Sha256::digest(bytes));
    eprintln!(
        "workbench preview {sample} {artifact} {} bytes {digest}",
        bytes.len()
    );
    assert_eq!(digest, expected, "{sample} {artifact}");
}
