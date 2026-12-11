//! Exercise the compiled process boundary, including recovery on a live stream.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};

fn request_stream(input: &[u8]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_chipwise-feeds-native"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start native feeds process");
    let mut stdin = child.stdin.take().unwrap();
    let writer_input = input.to_vec();
    let writer = std::thread::spawn(move || {
        stdin.write_all(&writer_input).unwrap();
        // Dropping stdin signals EOF; no shutdown request or daemon is required.
    });
    let messages = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(|line| serde_json::from_str(&line.unwrap()).expect("stdout contains only JSON frames"))
        .collect();
    writer.join().unwrap();
    let status = child.wait().unwrap();
    let mut diagnostics = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut diagnostics)
        .unwrap();
    assert!(status.success(), "native exit {status}: {diagnostics}");
    assert!(diagnostics.is_empty(), "unexpected stderr: {diagnostics}");
    messages
}

#[test]
fn startup_identity_and_graceful_eof() {
    let messages = request_stream(b"");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["protocol"], "chipwise-feeds-jsonl-v1");
    assert_eq!(messages[0]["version"], env!("CARGO_PKG_VERSION"));
    let digest = messages[0]["source_sha256"].as_str().unwrap();
    assert_eq!(digest.len(), 64);
    assert!(digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
}

#[test]
fn malformed_frames_and_native_errors_do_not_desynchronize_requests() {
    let valid =
        json!({"id":99,"kind":"deep_hole_derating", "input":{"depth_mm":50,"diameter_mm":5}});
    let mut stream = b"not-json\n\xff\nnull\n[]\n{\"id\":7,\"kind\":false,\"input\":{}}\n{\"id\":-1,\"kind\":\"deep_hole_derating\",\"input\":{}}\n{\"id\":8,\"kind\":\"unknown\",\"input\":{}}\n{\"id\":9,\"kind\":\"deep_hole_derating\",\"input\":{}}\n".to_vec();
    // The final complete JSON request is also accepted when EOF has no newline.
    stream.extend(serde_json::to_vec(&valid).unwrap());
    let messages = request_stream(&stream);
    assert_eq!(messages.len(), 10);
    for message in &messages[1..7] {
        assert_eq!(message["ok"], false);
        assert_eq!(message["error"]["type"], "ProtocolError");
    }
    assert_eq!(messages[5]["id"], 7);
    assert_eq!(messages[7]["id"], 8);
    assert_eq!(messages[7]["error"]["type"], "UnsupportedOperation");
    assert_eq!(messages[8]["id"], 9);
    assert_eq!(messages[8]["error"]["type"], "ValueError");
    assert_eq!(messages[9]["id"], 99);
    assert_eq!(messages[9]["ok"], true);
    assert!(messages[9]["result"].is_object());
}

#[test]
fn oversized_frame_is_drained_before_next_request() {
    let mut stream = vec![b' '; 16 * 1024 * 1024 + 1];
    stream.extend_from_slice(b"\n{\"id\":1,\"kind\":\"deep_hole_derating\",\"input\":{\"depth_mm\":5,\"diameter_mm\":5}}\n");
    let messages = request_stream(&stream);
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[1]["error"]["type"], "ProtocolError");
    assert_eq!(messages[2]["id"], 1);
    assert_eq!(messages[2]["ok"], true);
}

#[test]
fn native_transport_preserves_every_calculator_case() {
    // parity.rs checks the numerical expectations. Here the binary must
    // transport exactly the same successful values and errors as the library.
    let mut stream = Vec::new();
    let mut expected = Vec::new();
    let directory =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/rust-feeds");
    for file in [
        "calculator",
        "evaluate_cut",
        "recommend_cut",
        "path_feed",
        "holemaking",
        "operation_modes",
        "ramp_feed",
    ] {
        let bytes = std::fs::read(directory.join(format!("{file}.json"))).unwrap();
        let corpus: Value = serde_json::from_slice(&bytes).unwrap();
        for case in corpus["cases"].as_array().unwrap() {
            let id = expected.len();
            let kind = case["kind"].as_str().unwrap();
            let input = &case["input"];
            let mut answer = chipwise_feeds::dispatch(kind, input);
            answer["id"] = json!(id);
            expected.push((case["id"].clone(), answer));
            serde_json::to_writer(&mut stream, &json!({"id":id,"kind":kind,"input":input}))
                .unwrap();
            stream.push(b'\n');
        }
    }
    assert_eq!(expected.len(), 311);
    let replies = request_stream(&stream);
    assert_eq!(replies.len(), expected.len() + 1);
    for (reply, (case, answer)) in replies[1..].iter().zip(expected) {
        assert_eq!(reply, &answer, "{case}");
    }
}
