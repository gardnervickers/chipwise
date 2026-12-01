use std::time::Instant;

use chipwise_camcheck::{RunOptions, run_case};
use sha2::{Digest, Sha256};

use super::*;

// SHA-256 of the deterministic response bytes from d7bfb8e8. The verification
// projection leaves out revision links, which contain the random job ID.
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
            verification: "17a57b1614404a8305b704c0d0e932a534baa2134ead8b1a737d028525f1c0d2",
            volume_192: "388d99e34dfdbc1983eb7f7bdb72867c5e2323e0798756dd3049720a8e95d19a",
            volume_384: "ff3923735deb0d959a4ebeb77ddb1c30ba4b8419a990dd5583c7aa3ff563ffc0",
            deviation_mesh: "ade390bf1d3defc3572959614186eb913f07ec8b1d853348e0cb4f36f891be91",
            operation_preview: "f2aaf49d8d383f7e5042ed204814e7b32f6873c3f37f4027d5ec1e5cab0c1c90",
            scoped_history: "33856a283fb0504c7f179bf2c61d17c13e4d819cfb1003b598d417a56f4ecb49",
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
            verification: "88017b1707cb0f99af380720c88055634206bdeacd655f5828f1864de19213b1",
            volume_192: "90ffa3a891202f2533c900322ca074b758960daa02631419cea648ea5bca7792",
            volume_384: "313d8aa7a877879b9581f3ab5915fbcedc0bfec4da5a94d5a08bf1ffa4b99f37",
            deviation_mesh: "23296a399ddfbe8a9e145f691fa16adc0b38eb3634dc3c5f17b537da4df5c6c2",
            operation_preview: "78e92d5023c919904111da8710b91163964c06994fc76378299781d9d11ef1f0",
            scoped_history: "a6e4bd6028f9ff0f408a07b3809174a0b49f15cbe966b22a52a54068c22f9ce4",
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

    let started = Instant::now();
    let manifest: Value = serde_json::from_slice(
        &response(
            &app,
            "GET",
            &format!("{job}/sim?rev={rev}&setup={}", setup.setup),
        )
        .await,
    )
    .unwrap();
    timing(
        sample,
        "background verification + playback manifest",
        started,
    );
    let verification = call(
        &app,
        "GET",
        &format!("{job}/verify"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    assert_eq!(verification["current"], true);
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
