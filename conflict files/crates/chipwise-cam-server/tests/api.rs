use std::{
    future::poll_fn, path::Path, pin::Pin, process::Command, sync::OnceLock, time::Duration,
};

use axum::{
    Router,
    body::{Body, HttpBody, to_bytes},
    http::{Request, StatusCode, header},
    response::Response,
};
use chipwise_cam_server::router;
use serde_json::{Value, json};
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::{sleep, timeout};
use tower::ServiceExt;

const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
static ACTIVE_JOBS: Semaphore = Semaphore::const_new(2);
// A sample can occupy the shared planner for much longer than a cube.
static ACTIVE_SAMPLES: Semaphore = Semaphore::const_new(1);

fn test_wait() -> Duration {
    std::env::var("CHIPWISE_CAM_TEST_WAIT_SECS")
        .ok()
        .and_then(|seconds| seconds.parse().ok())
        .filter(|&seconds| seconds > 0)
        .map_or(Duration::from_secs(300), Duration::from_secs)
}

fn app() -> &'static Router {
    static APP: OnceLock<Router> = OnceLock::new();
    APP.get_or_init(|| router(None).unwrap())
}

async fn request(
    method: &str,
    route: &str,
    content_type: &str,
    body: impl Into<Body>,
    rev: Option<u64>,
) -> Response {
    let mut builder = Request::builder()
        .method(method)
        .uri(route)
        .header(header::HOST, "127.0.0.1:8737");
    if !content_type.is_empty() {
        builder = builder.header(header::CONTENT_TYPE, content_type);
    }
    if let Some(rev) = rev {
        builder = builder.header(header::IF_MATCH, format!("\"{rev}\""));
    }
    app()
        .clone()
        .oneshot(builder.body(body.into()).unwrap())
        .await
        .unwrap()
}

async fn response_bytes(response: Response, expected: StatusCode) -> Vec<u8> {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 128 * 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(status, expected, "{}", String::from_utf8_lossy(&bytes));
    bytes.to_vec()
}

async fn json_request(
    method: &str,
    route: &str,
    value: Value,
    rev: Option<u64>,
    expected: StatusCode,
) -> Value {
    let (media_type, data) = if matches!(method, "GET" | "DELETE") && value.is_null() {
        ("", String::new())
    } else {
        ("application/json", value.to_string())
    };
    let response = request(method, route, media_type, data, rev).await;
    let bytes = response_bytes(response, expected).await;
    if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    }
}

async fn get(route: &str) -> Value {
    json_request("GET", route, Value::Null, None, StatusCode::OK).await
}

fn rev(job: &Value) -> u64 {
    job["rev"].as_u64().expect("numeric job revision")
}

async fn read_events_until_verified(mut events: Body, revision: u64) -> Vec<Value> {
    let mut received = String::new();
    timeout(test_wait(), async {
        loop {
            let frame = poll_fn(|cx| Pin::new(&mut events).poll_frame(cx))
                .await
                .expect("SSE stream stays open")
                .unwrap();
            if let Ok(data) = frame.into_data() {
                received.push_str(std::str::from_utf8(&data).unwrap());
            }
            let events: Vec<_> = received
                .lines()
                .filter_map(|line| line.strip_prefix("data:"))
                .filter_map(|data| serde_json::from_str::<Value>(data.trim()).ok())
                .collect();
            if events.iter().any(|event| {
                event["type"] == "verify" && event["rev"] == revision && event["pct"] == 100
            }) {
                return events;
            }
        }
    })
    .await
    .expect("completed verification event")
}

#[tokio::test]
async fn edit_response_publishes_plan_and_verification_tracks_each_revision() {
    let job = Job::sample("bracket").await;
    job.verify(1).await;
    let initial = job.plan(1).await;
    assert_eq!(initial["planRevision"], 1);
    let op = facing(&initial);
    let path = format!("/ops/{}", op["id"].as_str().unwrap());
    let renamed = job
        .edit("PATCH", &path, json!({"name":"Face the bracket"}), 1)
        .await;
    assert_eq!(renamed["job"]["planRevision"], 1);
    assert_eq!(renamed["op"]["name"], "Face the bracket");
    assert_eq!(renamed["job"]["verification"]["current"], false);
    assert_eq!(job.verify(2).await["rev"], 2);

    let events = request(
        "GET",
        &job.progress,
        "text/event-stream",
        Body::empty(),
        None,
    )
    .await;
    assert_eq!(events.status(), StatusCode::OK);
    let feed = op["params"]["feed"]["value"].as_f64().unwrap() * 0.913;
    let (changed, events) = tokio::join!(
        job.edit("PATCH", &path, json!({"params":{"feed":feed}}), 2),
        read_events_until_verified(events.into_body(), 3)
    );
    assert_eq!(changed["job"]["planRevision"], 3);
    assert_eq!(changed["op"]["params"]["feed"]["source"], "override");
    assert_eq!(changed["job"]["verification"]["current"], false);
    assert_eq!(job.verify(3).await["rev"], 3);
    let operation_events: Vec<_> = events
        .iter()
        .filter(|event| event["type"] == "plan-operation" && event["rev"] == 3)
        .collect();
    assert!(operation_events.len() > 1, "{operation_events:?}");
    assert!(
        operation_events.windows(2).all(|pair| {
            pair[0]["total"] == pair[1]["total"]
                && pair[0]["index"].as_u64() < pair[1]["index"].as_u64()
        }),
        "{operation_events:?}"
    );
    for event in &operation_events {
        let (index, total) = (
            event["index"].as_u64().unwrap(),
            event["total"].as_u64().unwrap(),
        );
        assert!((1..=total).contains(&index), "{event}");
        assert!(
            event["name"]
                .as_str()
                .is_some_and(|name| !name.trim().is_empty()),
            "{event}"
        );
        assert_ne!(event["name"], event["op"], "{event}");
    }
    assert!(
        operation_events.iter().any(|event| {
            event["op"] == op["id"] && event["name"] == renamed["op"]["name"]
        }),
        "{operation_events:?}"
    );
    assert!(events.iter().any(|event| {
        event["type"] == "verify" && event["rev"] == 3
            && event["pct"].as_u64().is_some_and(|pct| (1..100).contains(&pct))
    }));
}

#[tokio::test]
async fn default_sample_jobs_report_cutter_fit_and_leftovers() {
    for (sample, remainder) in [
        ("bracket", "Square internal corners"),
        ("manifold", "blind bore floor"),
        ("mold", "Inside floor blend"),
    ] {
        let job = Job::sample(sample).await;
        let revision = 1;
        let checked = job.verify(revision).await;
        let snapshot = get(&job.route).await;
        let count: u64 = checked["problems"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|problem| problem["kind"] == "left" && problem["accepted"] != true)
            .map(|problem| problem["count"].as_u64().unwrap())
            .sum();
        assert!(count > 0);
        assert_eq!(checked["leftoverCount"], count);
        assert_eq!(snapshot["readiness"]["leftoverCount"], count);
        let post = json_request(
            "POST",
            &format!("{}/post", job.route),
            json!({}),
            Some(revision),
            StatusCode::OK,
        )
        .await;
        assert_eq!(
            post["export"]["eligible"], false,
            "{sample}: {}",
            post["export"]
        );
        if sample == "manifold" {
            // The facing allowance leaves a 22.2 mm cut for the 22 mm flute.
            assert!(has_readiness_message(&snapshot, "inside corner needs Ø6"));
            let blockers = snapshot["readiness"]["blockers"].as_array().unwrap();
            assert_eq!(blockers.len(), 2, "{blockers:?}");
            let remaining_stock = blockers
                .iter()
                .find(|issue| issue["kind"] == "left")
                .unwrap();
            let targets = remaining_stock["targets"].as_array().unwrap();
            assert!(targets.len() > 1, "{targets:?}");
            assert_eq!(remaining_stock["count"], targets.len());
            for target in targets {
                assert!(
                    checked["problems"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|problem| {
                            problem["id"] == target["problem"]
                                && problem["kind"] == "left"
                                && problem["blocksPost"] == true
                                && problem["accepted"] == false
                        }),
                    "{target}"
                );
            }
            assert!(!post["files"].as_array().unwrap().is_empty());
        }
        if sample == "bracket" {
            let revision = job.accept_remaining_stock(revision).await;
            let post = json_request(
                "POST",
                &job.path("/post"),
                json!({}),
                Some(revision),
                StatusCode::OK,
            )
            .await;
            assert_eq!(post["export"]["eligible"], true, "{}", post["export"]);
            let tool_change_time = assert_cycle_time(&snapshot);
            let mut changes = 0;
            for file in post["files"].as_array().unwrap() {
                let code = String::from_utf8(program(file).await).unwrap();
                changes += code.lines().filter(|line| line.trim() == "M6").count();
            }
            assert!(changes > 0);
            assert_eq!(tool_change_time, 8. * changes as f64);
            assert_program_word_precision(&post, "G21", 0).await;
            let inch = json_request(
                "POST",
                &job.path("/post"),
                json!({"options": {"units": "inch"}}),
                Some(revision),
                StatusCode::OK,
            )
            .await;
            assert_eq!(inch["export"]["eligible"], true, "{}", inch["checks"]);
            assert_program_word_precision(&inch, "G20", 1).await;
            for (options, preamble) in [
                (json!({"pathMode":"exact"}), "G61.1"),
                (
                    json!({"pathMode":"blend","blendTolerance":0.005,"naiveCamTolerance":0.008}),
                    "G64 P0.005 Q0.008",
                ),
            ] {
                let configured = json_request(
                    "POST",
                    &job.path("/post"),
                    json!({"options": options}),
                    Some(revision),
                    StatusCode::OK,
                )
                .await;
                assert_eq!(
                    configured["export"]["eligible"], true,
                    "{}",
                    configured["checks"]
                );
                let code = String::from_utf8(program(&configured["files"][0]).await).unwrap();
                assert!(code.lines().any(|line| line.trim() == preamble));
            }
        }
        assert!(
            checked["problems"]
                .as_array()
                .unwrap()
                .iter()
                .any(|finding| {
                    finding["severity"] == "warning"
                        && finding["accepted"] == false
                        && (finding["fix"]["label"] == "Add op"
                            || sample == "mold" && finding["fix"].is_null())
                        && finding["text"]
                            .as_str()
                            .is_some_and(|text| text.contains(remainder))
                }),
            "{sample}: {checked}"
        );
        if sample == "mold" {
            let blend: Vec<_> = checked["problems"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|finding| {
                    finding["nearestFeature"]["id"] == "face-18"
                        && finding["regionDescription"]
                            .as_str()
                            .is_some_and(|text| text.contains(remainder))
                        && finding["depth"].as_f64().is_some_and(|depth| depth < 1.)
                })
                .collect();
            assert_eq!(blend.len(), 1);
            assert!(
                blend[0]["regionCount"]
                    .as_u64()
                    .is_some_and(|count| count > 1)
            );
        }
    }
}

fn assert_cycle_time(snapshot: &Value) -> f64 {
    let mut totals = [0.; 6];
    let mut total_share = 0.;
    let mut op_count = 0;
    for setup in snapshot["setups"].as_array().unwrap() {
        let mut seconds = 0.;
        for op in setup["ops"].as_array().unwrap() {
            let Some(breakdown) = op["timeBreakdown"].as_object() else {
                assert_eq!(op["time"], 0.);
                continue;
            };
            let mut op_seconds = 0.;
            for (total, key) in totals.iter_mut().zip([
                "cutting",
                "rapids",
                "ramps",
                "linking",
                "toolChange",
                "dwell",
            ]) {
                let value = breakdown[key].as_f64().unwrap();
                assert!(value.is_finite() && value >= 0., "{}: {key}", op["name"]);
                *total += value;
                op_seconds += value;
            }
            assert!((op_seconds - op["time"].as_f64().unwrap()).abs() < 0.54);
            let share = op["timeSharePct"].as_f64().unwrap();
            assert_eq!(op["dominatesTime"], share >= 35.);
            total_share += share;
            op_count += 1;
            seconds += op_seconds;
        }
        assert!((seconds - setup["time"].as_f64().unwrap()).abs() <= 0.5 + 0.03 * op_count as f64);
    }
    assert!(
        totals[..5].iter().all(|seconds| *seconds > 0.),
        "{totals:?}"
    );
    assert!((total_share - 100.0).abs() <= 0.05 * op_count as f64);
    totals[4]
}

async fn assert_program_word_precision(post: &Value, units: &str, feed_places: usize) {
    for file in post["files"].as_array().unwrap() {
        let code = String::from_utf8(program(file).await).unwrap();
        let mut saw_units = false;
        let mut saw_spindle = false;
        let mut saw_feed = false;
        for line in code.lines() {
            let block = line.split_once('(').map_or(line, |(words, _)| words);
            let tapping = block.split_whitespace().any(|word| word == "G84");
            for word in block.split_whitespace() {
                saw_units |= word == units;
                let max_places = match word.as_bytes()[0] {
                    b'S' => {
                        saw_spindle = true;
                        0
                    }
                    b'F' => {
                        saw_feed = true;
                        if tapping { 6 } else { feed_places }
                    }
                    b'X' | b'Y' | b'Z' | b'I' | b'J' | b'K' | b'R' => 4,
                    _ => continue,
                };
                let (integer, fraction) = word[1..].split_once('.').unwrap_or((&word[1..], ""));
                assert!(
                    integer.parse::<i64>().is_ok()
                        && fraction.len() <= max_places
                        && fraction.bytes().all(|byte| byte.is_ascii_digit()),
                    "{}: {word} exceeds the {max_places}-place limit in {line}",
                    file["name"]
                );
            }
        }
        assert!(saw_units && saw_spindle && saw_feed, "{}", file["name"]);
    }
}

struct Job {
    id: String,
    route: String,
    progress: String,
    _permit: SemaphorePermit<'static>,
    _sample_permit: Option<SemaphorePermit<'static>>,
}

impl Job {
    fn created(
        response: Value,
        permit: SemaphorePermit<'static>,
        sample_permit: Option<SemaphorePermit<'static>>,
    ) -> Self {
        assert_eq!(rev(&response), 1);
        assert!(response["changed"].is_object());
        let id = response["jobId"].as_str().unwrap().to_owned();
        let progress = response["progress"].as_str().unwrap().to_owned();
        let route = format!("/api/jobs/{id}");
        assert_eq!(progress, format!("{route}/events"));
        Self {
            id,
            route,
            progress,
            _permit: permit,
            _sample_permit: sample_permit,
        }
    }

    async fn sample(name: &str) -> Self {
        // Wait for the sample slot before reserving a slot in the shared job queue.
        let sample_permit = ACTIVE_SAMPLES.acquire().await.unwrap();
        let permit = ACTIVE_JOBS.acquire().await.unwrap();
        let created = json_request(
            "POST",
            "/api/jobs",
            json!({"sample": name}),
            None,
            StatusCode::ACCEPTED,
        )
        .await;
        Self::created(created, permit, Some(sample_permit))
    }

    async fn cube() -> Self {
        let permit = ACTIVE_JOBS.acquire().await.unwrap();
        let mut data = b"--step-boundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"test-cube.step\"\r\nContent-Type: application/step\r\n\r\n".to_vec();
        data.extend_from_slice(CUBE);
        data.extend_from_slice(b"\r\n--step-boundary--\r\n");
        let response = request(
            "POST",
            "/api/jobs",
            "multipart/form-data; boundary=step-boundary",
            data,
            None,
        )
        .await;
        let bytes = response_bytes(response, StatusCode::ACCEPTED).await;
        Self::created(serde_json::from_slice(&bytes).unwrap(), permit, None)
    }

    fn path(&self, tail: &str) -> String {
        format!("{}{tail}", self.route)
    }

    async fn plan(&self, revision: u64) -> Value {
        timeout(test_wait(), async {
            loop {
                let job = get(&self.route).await;
                assert_eq!(job["jobId"], self.id);
                if rev(&job) >= revision
                    && matches!(
                        job["readiness"]["state"].as_str(),
                        Some("ready" | "blocked")
                    )
                {
                    return job;
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("job plan completed")
    }

    async fn edit(&self, method: &str, tail: &str, value: Value, prior: u64) -> Value {
        let result =
            json_request(method, &self.path(tail), value, Some(prior), StatusCode::OK).await;
        assert_eq!(rev(&result), prior + 1, "mutation {method} {tail}");
        assert!(result["changed"].is_object(), "mutation {method} {tail}");
        result
    }

    async fn settings(&self, patch: Value, prior: u64) -> Value {
        let update = self.edit("PATCH", "/settings", patch, prior).await;
        assert!(update["job"].is_object());
        assert!(update["changed"]["opsRecalculated"].is_number());
        self.plan(rev(&update)).await
    }

    async fn verify(&self, revision: u64) -> Value {
        let result = timeout(test_wait(), async {
            loop {
                let result = get(&self.path("/verify")).await;
                if result["rev"] == revision && result["current"] == true {
                    assert!(result["problems"].is_array());
                    assert_eq!(result["pct"], 100);
                    return result;
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        match result {
            Ok(verified) => verified,
            Err(_) => panic!(
                "verification of revision {revision} did not finish: {}",
                get(&self.route).await["readiness"]
            ),
        }
    }

    async fn accept_remaining_stock(&self, mut revision: u64) -> u64 {
        let checked = self.verify(revision).await;
        for problem in checked["problems"].as_array().unwrap() {
            if problem["kind"] != "left"
                || problem["blocksPost"] != true
                || problem["accepted"] == true
            {
                continue;
            }
            let fingerprint = problem["regionFingerprint"]
                .as_str()
                .expect("stock region fingerprint");
            let accepted = self
                .edit(
                    "POST",
                    &format!("/verify/problems/{fingerprint}/accept"),
                    json!({}),
                    revision,
                )
                .await;
            revision = rev(&accepted);
            let checked = self.verify(revision).await;
            assert!(checked["problems"].as_array().unwrap().iter().any(|issue| {
                issue["regionFingerprint"] == fingerprint && issue["accepted"] == true
            }));
        }
        revision
    }

    async fn post(&self, revision: u64) -> Value {
        self.verify(revision).await;
        let post = json_request(
            "POST",
            &self.path("/post"),
            json!({
                "post": "linuxcnc",
                "programNumber": "O1001",
                "fileName": "api-test",
                "split": "perSetup",
                "options": {"comments": true, "lineNumbers": true, "arcs": true, "g28": false}
            }),
            Some(revision),
            StatusCode::OK,
        )
        .await;
        assert_eq!(rev(&post), revision);
        assert!(post["changed"].is_object());
        assert!(post["files"].is_array());
        assert!(post["sections"].is_array());
        assert!(post["checks"].is_array());
        assert!(post["export"]["eligible"].is_boolean());
        post
    }
}

fn ops(job: &Value) -> impl Iterator<Item = &Value> {
    job["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["ops"].as_array().unwrap())
}

fn op_by_id<'a>(job: &'a Value, id: &str) -> &'a Value {
    ops(job)
        .find(|op| op["id"] == id)
        .expect("operation in snapshot")
}

fn facing(job: &Value) -> &Value {
    ops(job)
        .find(|op| op["kind"] == "facing")
        .expect("automatic facing operation")
}

fn assert_params(op: &Value, expected: &Value) {
    for (field, value) in expected.as_object().unwrap() {
        let param = &op["params"][field];
        assert_eq!(&param["value"], value, "parameter {field}");
        assert_eq!(param["source"], "override", "parameter {field}");
        assert!(param["valid"].is_boolean(), "parameter {field}");
    }
}

fn has_readiness_message(job: &Value, fragment: &str) -> bool {
    ["blockers", "notes"]
        .iter()
        .flat_map(|field| job["readiness"][field].as_array().unwrap())
        .any(|issue| {
            ["text", "detail"].into_iter().any(|field| {
                issue[field]
                    .as_str()
                    .is_some_and(|text| text.contains(fragment))
            }) || issue["targets"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|target| {
                    target["text"]
                        .as_str()
                        .is_some_and(|text| text.contains(fragment))
                })
        })
}

async fn program(file: &Value) -> Vec<u8> {
    let response = request(
        "GET",
        file["url"].as_str().unwrap(),
        "text/plain",
        Body::empty(),
        None,
    )
    .await;
    response_bytes(response, StatusCode::OK).await
}

async fn check_ngc(post: &Value, challenge: &str, stock: Option<&str>) -> bool {
    check_sample_ngc(post, "bracket", challenge, stock).await
}

async fn check_sample_ngc(
    post: &Value,
    sample: &str,
    challenge: &str,
    stock: Option<&str>,
) -> bool {
    let directory = tempfile::tempdir().unwrap();
    let checker = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/acceptance/check_ngc.py");
    let mut command = Command::new("python3");
    command
        .arg(checker)
        .args(["--part", sample, "--challenge", challenge, "--json"]);
    if let Some(stock) = stock {
        command.arg(format!("--stock={stock}"));
    }
    let files = post["files"].as_array().unwrap();
    assert!(!files.is_empty(), "{challenge}: no preview files");
    for (index, file) in files.iter().enumerate() {
        let path = directory.path().join(format!("setup-{index}.ngc"));
        std::fs::write(&path, program(file).await).unwrap();
        command.arg(path);
    }
    let result = command.output().unwrap();
    assert!(
        matches!(result.status.code(), Some(0 | 2)),
        "{challenge}: {}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr),
    );
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert!(matches!(
        report["verdict"].as_str(),
        Some("PASS" | "MANUAL")
    ));
    report["verdict"] == "PASS"
}

async fn bracket() -> (Job, Value) {
    let job = Job::sample("bracket").await;
    let snapshot = job.plan(1).await;
    (job, snapshot)
}

#[tokio::test]
async fn sample_plan_verify_post_and_download() {
    let job = Job::sample("bracket").await;
    let events = request(
        "GET",
        &job.progress,
        "text/event-stream",
        Body::empty(),
        None,
    )
    .await;
    assert_eq!(events.status(), StatusCode::OK);
    assert!(
        events.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    let events = read_events_until_verified(events.into_body(), 1).await;
    let progress: Vec<_> = events
        .iter()
        .filter(|event| event["type"] == "verify" && event["rev"] == 1)
        .map(|event| event["pct"].as_u64().unwrap())
        .collect();
    assert_eq!(progress.first(), Some(&0));
    assert_eq!(progress.last(), Some(&100));
    assert!(progress.len() > 2 && progress.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(
        !events
            .iter()
            .any(|event| event["type"] == "phase" && event["phase"] == "verifying")
    );
    assert_eq!(
        get(&job.route).await["verification"],
        json!({"pct":100, "current":true})
    );
    assert!(events.iter().any(|event| {
        event["type"] == "phase"
            && matches!(
                event["phase"].as_str(),
                Some("reading" | "features" | "planning" | "feeds" | "posting")
            )
            && event["pct"]
                .as_f64()
                .is_some_and(|pct| (0.0..=100.0).contains(&pct))
    }));

    let snapshot = job.plan(1).await;
    assert_eq!(snapshot["file"]["name"], "bracket.step");
    assert_eq!(snapshot["file"]["sha256"].as_str().unwrap().len(), 64);
    assert_eq!(snapshot["file"]["size"].as_array().unwrap().len(), 3);
    assert!(snapshot["readiness"]["blockers"].is_array());
    let op = facing(&snapshot);
    assert!(op["params"]["feed"]["value"].as_f64().unwrap() > 0.0);
    assert_eq!(op["params"]["feed"]["source"], "calc");
    assert_eq!(op["params"]["feed"]["valid"], true);
    assert_eq!(op["params"]["feed"]["unit"], "mm/min");
    for field in ["feed", "rpm"] {
        assert_eq!(op["params"][field]["value"].as_f64().unwrap().fract(), 0.0);
    }
    assert!(op["readouts"].is_object());
    let roughing = ops(&snapshot)
        .find(|op| op["kind"] == "rough3d")
        .expect("3D roughing operation");
    assert!(
        matches!(roughing["status"].as_str(), Some("generated" | "warning"))
            && roughing["time"].as_f64().is_some_and(|time| time > 0.),
        "{roughing}"
    );
    if roughing["status"] == "warning" {
        assert!(
            roughing["reason"]
                .as_str()
                .is_some_and(|reason| reason.contains("Skipped")),
            "{roughing}"
        );
    }
    let drill = ops(&snapshot)
        .find(|op| {
            matches!(op["kind"].as_str(), Some("drill" | "peck")) && op["status"] == "generated"
        })
        .expect("generated drilling operation");
    for op in [roughing, drill] {
        assert!(
            op["targets"]["features"]
                .as_array()
                .is_some_and(|targets| !targets.is_empty())
        );
    }
    let chamfer = ops(&snapshot)
        .find(|op| {
            op["kind"] == "chamfer"
                && op["status"] == "generated"
                && op["name"]
                    .as_str()
                    .is_some_and(|name| name.contains("modeled"))
        })
        .expect("modeled chamfer operation");
    assert!(
        chamfer["targets"]["edges"]
            .as_array()
            .is_some_and(|edges| !edges.is_empty())
    );
    let tap = ops(&snapshot)
        .find(|op| op["kind"] == "tap")
        .expect("M5 tap operation");
    assert_eq!(tap["status"], "generated");
    assert_eq!(tap["params"]["tapMode"]["value"], "floating_holder");
    assert!(tap["name"].as_str().unwrap().contains("Tap M5"));
    let m5_drill = ops(&snapshot)
        .find(|op| op["params"]["modelBoreDepth"]["value"] == 12.)
        .unwrap();
    assert_eq!(m5_drill["params"]["drillDepth"]["value"], 12.);

    for kind in ["part", "stock", "fixtures"] {
        let response = request(
            "GET",
            &job.path(&format!("/mesh?what={kind}")),
            "model/gltf-binary",
            Body::empty(),
            None,
        )
        .await;
        assert!(
            response_bytes(response, StatusCode::OK)
                .await
                .starts_with(b"glTF")
        );
    }
    let features = get(&job.path("/features")).await;
    let count = snapshot["file"]["featureCount"].as_u64().unwrap() as usize;
    assert!(count > 0 && count < features.as_array().unwrap().len());
    let path = get(&job.path(&format!("/toolpaths?ops={}", op["n"]))).await;
    assert_eq!(path["ops"][0]["id"], op["id"]);
    assert!(!path["ops"][0]["segments"].as_str().unwrap().is_empty());
    assert_eq!(
        path["ops"][0]["kinds"].as_array().unwrap().len(),
        path["ops"][0]["lineMap"].as_array().unwrap().len()
    );
    let motions = path["ops"][0]["motions"].as_array().unwrap();
    assert_eq!(
        motions
            .iter()
            .map(|motion| motion["segments"].as_u64().unwrap() as usize)
            .sum::<usize>(),
        path["ops"][0]["kinds"].as_array().unwrap().len()
    );
    assert!(
        motions
            .iter()
            .any(|motion| motion["feed"].as_f64().is_some_and(|feed| feed > 0.))
    );
    assert_eq!(path["ops"][0]["toolAxis"], json!([0., 0., 1.]));

    json_request(
        "POST",
        &job.path("/verify"),
        json!({}),
        Some(1),
        StatusCode::ACCEPTED,
    )
    .await;
    let checked = job.verify(1).await;
    let needs_stock_review = checked["problems"].as_array().unwrap().iter().any(|issue| {
        issue["kind"] == "left" && issue["blocksPost"] == true && issue["accepted"] != true
    });
    assert_eq!(
        snapshot["readiness"]["state"],
        if needs_stock_review {
            "blocked"
        } else {
            "ready"
        },
        "{}",
        snapshot["readiness"]
    );
    if needs_stock_review {
        let blocked_post = job.post(1).await;
        assert_eq!(blocked_post["export"]["eligible"], false);
        assert!(
            blocked_post["export"]["blockedReasons"]
                .as_array()
                .unwrap()
                .iter()
                .any(|reason| {
                    reason
                        .as_str()
                        .is_some_and(|reason| reason.contains("Unaddressed stock"))
                })
        );
    }
    let leftover_summaries: Vec<_> = checked["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["kind"] == "left")
        .collect();
    let notes: Vec<_> = snapshot["readiness"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|note| note["kind"] == "left")
        .collect();
    assert!(!notes.is_empty(), "expected bracket corner stock notes");
    for note in notes {
        let region = leftover_summaries
            .iter()
            .find(|region| region["id"] == note["target"]["problem"])
            .expect("each stock note points to its own region");
        assert_stock_region_message(region);
        assert_eq!(note["text"], region["text"]);
        assert_eq!(note["count"], 1);
    }
    let leftover: Vec<_> = checked["problemGroups"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|group| group["kind"] == "left")
        .collect();
    assert_eq!(leftover.len(), leftover_summaries.len(), "{leftover:?}");
    let locations = leftover.into_iter().flat_map(|group| {
        let grouped = group["locations"].as_array().unwrap();
        let summary = leftover_summaries
            .iter()
            .find(|summary| summary["id"] == group["id"])
            .expect("one summary per group");
        assert_eq!(group["count"], grouped.len());
        assert_eq!(summary["count"], group["count"]);
        grouped
    });
    for location in locations {
        if let Some(witness) = location["xyz"].as_array() {
            assert_eq!(witness.len(), 3);
            assert!(location["nearestFeature"]["name"].is_string());
        }
        if let Some(id) = location["nearestOp"]["id"].as_str() {
            let op = op_by_id(&snapshot, id);
            assert_eq!(location["nearestOp"]["name"], op["name"]);
        }
        assert!(location["problem"].is_number());
    }
    let deviation_mesh = checked["deviationMesh"].as_str().unwrap();
    let response = request(
        "GET",
        deviation_mesh,
        "model/gltf-binary",
        Body::empty(),
        None,
    )
    .await;
    assert!(
        response_bytes(response, StatusCode::OK)
            .await
            .starts_with(b"glTF")
    );
    let revision = job.accept_remaining_stock(1).await;
    let draft_sheet = get(&job.path("/setup-sheet.json")).await;
    assert_eq!(draft_sheet["rev"], revision.to_string());
    assert_eq!(draft_sheet["status"]["class"], "draft");

    let post = job.post(revision).await;
    assert_eq!(post["export"]["eligible"], true, "{}", post["checks"]);
    assert!(
        post["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|check| { check["source"] == "chipwise-gcode" && check["status"] == "pass" })
    );
    let file = &post["files"][0];
    assert!(file["name"].as_str().unwrap().ends_with(".ngc"));
    let code = String::from_utf8(program(file).await).unwrap();
    let emitted = code
        .lines()
        .filter_map(|line| {
            let block = line.split('(').next()?;
            block
                .split_whitespace()
                .find_map(|word| word.strip_prefix('T')?.parse::<u64>().ok())
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert!(!emitted.is_empty());
    assert_eq!(
        post["programTools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["number"].as_u64().unwrap())
            .collect::<std::collections::BTreeSet<_>>(),
        emitted
    );
    let lines = code.lines().count();
    assert_eq!(file["lines"], lines);
    assert!(code.contains("G21") && code.contains("G54") && code.contains("M2"));
    let g84_lines = code
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            line.split('(')
                .next()
                .is_some_and(|words| words.split_whitespace().any(|word| word == "G84"))
                .then_some(index + 1)
        })
        .collect::<Vec<_>>();
    assert_eq!(g84_lines.len(), 3);
    let tap_paths = get(&job.path(&format!("/toolpaths?ops={}", tap["n"]))).await;
    let tap_line_map = tap_paths["ops"][0]["lineMap"].as_array().unwrap();
    for g84 in g84_lines {
        assert_eq!(
            tap_line_map.iter().filter(|line| **line == g84).count(),
            2,
            "G84 line {g84} maps both tapping strokes: {tap_line_map:?}"
        );
    }
    assert!(code.lines().any(|line| line.starts_with('N')));
    assert!(post["sections"].as_array().unwrap().iter().any(|section| {
        section["op"] == op["id"]
            && section["startLine"]
                .as_u64()
                .is_some_and(|start| start > 0 && start <= section["endLine"].as_u64().unwrap())
            && section["endLine"].as_u64().unwrap() <= lines as u64
    }));
    let response = request(
        "GET",
        &job.path("/summary.txt"),
        "text/plain",
        Body::empty(),
        None,
    )
    .await;
    assert!(!response.headers().contains_key(header::CONTENT_DISPOSITION));
    let summary = String::from_utf8(response_bytes(response, StatusCode::OK).await).unwrap();
    assert!(summary.contains("bracket"));
    for (ext, content_type) in [
        ("html", "text/html; charset=utf-8"),
        ("txt", "text/plain; charset=utf-8"),
        ("json", "application/json"),
    ] {
        let response = request(
            "GET",
            &job.path(&format!("/setup-sheet.{ext}")),
            content_type,
            Body::empty(),
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK, "{ext}");
        assert_eq!(response.headers()[header::CONTENT_TYPE], content_type);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_DISPOSITION)
                .map(|v| v.to_str().unwrap()),
            (ext == "txt").then_some("attachment; filename*=UTF-8''bracket-setup-sheet.txt"),
            "{ext}"
        );
        let sheet = String::from_utf8(response_bytes(response, StatusCode::OK).await).unwrap();
        match ext {
            "html" => {
                assert!(sheet.contains("<!doctype html>"));
                assert!(
                    sheet
                        .replace("&#x2f;", "/")
                        .contains("href=\"./setup-sheet.txt\" download")
                );
                assert!(sheet.contains("READY TO RUN"));
                assert!(sheet.contains(file["name"].as_str().unwrap()));
            }
            "txt" => assert_eq!(sheet, summary),
            "json" => {
                let sheet: Value = serde_json::from_str(&sheet).unwrap();
                assert_eq!(sheet["rev"], revision.to_string());
                assert_eq!(sheet["file"], "bracket.step");
                assert_eq!(sheet["status"]["class"], "ok");
                assert_eq!(sheet["setups"][0]["file"], file["name"]);
                assert_eq!(sheet["setups"][0]["lines"], lines.to_string());
            }
            _ => unreachable!(),
        }
    }
    let html_download = request(
        "GET",
        &job.path("/setup-sheet.html?download=1"),
        "text/html; charset=utf-8",
        Body::empty(),
        None,
    )
    .await;
    assert_eq!(
        html_download.headers()[header::CONTENT_DISPOSITION],
        "attachment; filename*=UTF-8''bracket-setup-sheet.html"
    );
    let html = String::from_utf8(response_bytes(html_download, StatusCode::OK).await).unwrap();
    assert!(html.contains("bracket-setup-sheet.txt"));

    let renamed = json_request(
        "POST",
        &job.path("/post"),
        json!({"post":"linuxcnc","fileName":"another-preview","options":{"comments":false}}),
        Some(revision),
        StatusCode::OK,
    )
    .await;
    assert_ne!(renamed["files"][0]["url"], file["url"]);
    assert_eq!(renamed["files"][0]["name"], "another-preview-setup1.ngc");
    assert_eq!(renamed["files"][0]["program"], "O1001");
    let sheet = get(&job.path(&format!(
        "/setup-sheet.json?post={}",
        post["postKey"].as_str().unwrap()
    )))
    .await;
    assert_eq!(sheet["setups"][0]["file"], file["name"]);
    assert!(
        String::from_utf8(program(&renamed["files"][0]).await)
            .unwrap()
            .contains("(Program O1001)")
    );
    assert_eq!(program(file).await, code.as_bytes());
    assert_eq!(
        get(&job.path("/setup-sheet.json")).await["setups"][0]["file"],
        renamed["files"][0]["name"]
    );
    assert_eq!(job.post(revision).await["files"][0]["url"], file["url"]);
    assert_eq!(
        get(&job.path("/setup-sheet.json")).await["setups"][0]["file"],
        file["name"]
    );
}

#[tokio::test]
async fn setup_sheet_uses_numbered_programs_and_checked_stock_for_each_setup() {
    let job = Job::sample("manifold").await;
    let snapshot = job.plan(1).await;
    let snapshot = if snapshot["setups"].as_array().unwrap().len() == 1 {
        let add = job
            .edit(
                "POST",
                "/setups",
                json!({"side":"bottom","fixture":"vise"}),
                1,
            )
            .await;
        job.plan(rev(&add)).await
    } else {
        snapshot
    };
    let snapshot = job
        .settings(json!({"wcs":"G55", "coolant":"air"}), rev(&snapshot))
        .await;
    let revision = rev(&snapshot);
    let post = json_request(
        "POST",
        &job.path("/post"),
        json!({}),
        Some(revision),
        StatusCode::OK,
    )
    .await;
    let sheet = get(&job.path("/setup-sheet.json")).await;
    assert!(
        sheet["generated_at"]
            .as_str()
            .is_some_and(|stamp| stamp.len() == 16)
    );
    let setups = snapshot["setups"].as_array().unwrap();
    assert_eq!(setups.len(), 2);
    assert_eq!(post["files"].as_array().unwrap().len(), setups.len());
    for setup in setups {
        assert_eq!(
            setup["origin"],
            json!({"reference":"stock","x":"min","y":"min","z":"stockTop"})
        );
    }
    let flip = &setups[1];
    assert_eq!(flip["side"], "bottom");
    assert_eq!(
        flip["frame"]["rotation"],
        json!([[1., 0., 0.], [0., -1., 0.], [0., 0., -1.]])
    );
    let operator_note = flip["operatorNote"].as_str().unwrap();
    assert!(operator_note.contains("Flip 180 degrees about X"));
    assert!(operator_note.contains("Set G56"));
    assert!(operator_note.contains("New front-left was back-left"));

    async fn positions(job: &Job, query: &str) -> Vec<[f64; 3]> {
        let mesh = request("GET", &job.path(query), "", Body::empty(), None).await;
        let mesh = response_bytes(mesh, StatusCode::OK).await;
        let json_len = u32::from_le_bytes(mesh[12..16].try_into().unwrap()) as usize;
        let gltf: Value = serde_json::from_slice(&mesh[20..20 + json_len]).unwrap();
        let vertices = gltf["meshes"][0]["primitives"][0]["attributes"]["POSITION"]
            .as_u64()
            .unwrap() as usize;
        let accessor = &gltf["accessors"][vertices];
        let view = &gltf["bufferViews"][accessor["bufferView"].as_u64().unwrap() as usize];
        let start = 28 + json_len + view["byteOffset"].as_u64().unwrap() as usize;
        let end = start + view["byteLength"].as_u64().unwrap() as usize;
        mesh[start..end]
            .chunks_exact(12)
            .map(|point| {
                std::array::from_fn(|axis| {
                    f32::from_le_bytes(point[axis * 4..axis * 4 + 4].try_into().unwrap()) as f64
                })
            })
            .collect()
    }
    let top_mesh = positions(&job, "/mesh?what=part").await;
    let bottom_mesh = positions(&job, "/mesh?what=part&setup=bottom").await;
    assert!(!top_mesh.is_empty());
    assert_eq!(top_mesh.len(), bottom_mesh.len());
    let top_origin: [f64; 3] =
        serde_json::from_value(setups[0]["frame"]["originModel"].clone()).unwrap();
    let bottom_origin: [f64; 3] =
        serde_json::from_value(flip["frame"]["originModel"].clone()).unwrap();
    let model: chipwise_cam::Bounds =
        serde_json::from_value(snapshot["file"]["modelBounds"].clone()).unwrap();
    assert_eq!(
        top_origin,
        [model.min[0] - 2., model.min[1] - 2., model.max[2] + 1.]
    );
    assert_eq!(
        bottom_origin,
        [model.min[0] - 2., model.max[1] + 2., model.min[2] - 1.]
    );
    for (top, bottom) in top_mesh.into_iter().zip(bottom_mesh) {
        for (axis, sign) in [1., -1., -1.].into_iter().enumerate() {
            let expected = sign * (top[axis] + top_origin[axis] - bottom_origin[axis]);
            assert!((bottom[axis] - expected).abs() < 0.0001);
        }
    }
    let paths = get(&job.path("/toolpaths?setup=bottom")).await;
    let paths = paths["ops"].as_array().unwrap();
    assert!(!paths.is_empty());
    for path in paths {
        assert_eq!(path["toolAxis"], json!([0., 0., 1.]));
        assert!(
            flip["ops"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["id"] == path["id"])
        );
    }
    let bottom_op = &flip["ops"][0];
    let top_op = &setups[0]["ops"][0];
    let query = format!(
        "/toolpaths?setup=bottom&ops={},{}",
        top_op["n"], bottom_op["n"]
    );
    let filtered = get(&job.path(&query)).await;
    assert_eq!(filtered["ops"].as_array().unwrap().len(), 1);
    assert_eq!(filtered["ops"][0], paths[0]);
    let unknown_setup = request(
        "GET",
        &job.path("/toolpaths?setup=unknown"),
        "",
        Body::empty(),
        None,
    )
    .await;
    assert_eq!(unknown_setup.status(), StatusCode::UNPROCESSABLE_ENTITY);
    for (index, setup) in setups.iter().enumerate() {
        let number = format!("O{}", 1001 + index);
        let file = &post["files"][index];
        assert_eq!(file["name"], format!("manifold-setup{}.ngc", index + 1));
        assert_eq!(file["program"], number);
        assert_eq!(file["setup"], setup["id"]);
        let code = String::from_utf8(program(file).await).unwrap();
        assert!(code.contains(&format!("(Program {number})")));
        let wcs = ["G55", "G56"][index];
        assert_eq!(setup["wcs"], wcs);
        assert_eq!(setup["wcsSource"], ["job", "auto"][index]);
        assert_eq!(post["setupOffsets"][index]["wcs"], wcs);
        assert!(code.contains(&format!("(Work offset = {wcs})")));
        assert!(
            code.lines().any(|line| line == wcs),
            "posted work offset {wcs}"
        );
        let touch_off = setup["touchOff"].as_str().unwrap();
        assert!(code.contains(touch_off));
        assert!(touch_off.contains("X0 Y0 = front-left"));
        let page = &sheet["setups"][index];
        assert_eq!(page["file"], file["name"]);
        assert_eq!(page["program"], number);
        assert_eq!(page["wcs"], wcs);
        if index == 1 {
            assert!(code.contains(operator_note));
            let steps = page["steps"].as_array().unwrap();
            assert!(steps.iter().any(|step| step == operator_note));
            assert!(
                steps
                    .iter()
                    .any(|step| step.as_str().unwrap().contains(touch_off))
            );
        }
        let grip = setup["fixtures"]["vise"]["gripDepth"].as_f64().unwrap();
        let bottom = setup["stockBounds"]["min"][2].as_f64().unwrap();
        let jaw_top = format!("{:.1}", bottom + grip).replace('-', "−");
        assert!(
            page["front_svg"]
                .as_str()
                .unwrap()
                .contains(&format!("Lowest side cut Z {jaw_top} mm (grip limit)"))
        );
        let generated = setup["ops"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|op| op["enabled"] == true && op["status"] == "generated")
            .collect::<Vec<_>>();
        assert!(!generated.is_empty());
        for op in generated {
            assert!(op["zMin"].is_number(), "{op}");
            let clearance = op["params"]["clearance"]["value"].as_f64().unwrap();
            let retract = op["params"]["retract"]["value"].as_f64().unwrap();
            assert!(
                clearance >= retract && retract > op["zMin"].as_f64().unwrap(),
                "{op}"
            );
        }
    }
    check_sample_ngc(
        &json!({"files":[post["files"][0]]}),
        "manifold",
        "wcs-g55",
        None,
    )
    .await;
    check_sample_ngc(&post, "manifold", "no-coolant", None).await;
    let single = json_request(
        "POST",
        &job.path("/post"),
        json!({"split":"single"}),
        Some(revision),
        StatusCode::OK,
    )
    .await;
    let code = String::from_utf8(program(&single["files"][0]).await).unwrap();
    let (first, second) = code.split_once("\nM0\n").expect("refixture stop");
    assert!(first.lines().any(|line| line == "G55"));
    assert!(second.lines().any(|line| line == "G56"));
    assert!(second.contains("Work offset = G56") && second.contains(operator_note));
    assert!(second.contains(flip["touchOff"].as_str().unwrap()));
    assert_eq!(single["setupOffsets"][1]["wcs"], "G56");
    let sheet = get(&job.path("/setup-sheet.json")).await;
    assert_eq!(sheet["setups"][0]["wcs"], "G55");
    assert_eq!(sheet["setups"][1]["wcs"], "G56");
}

#[tokio::test]
async fn finishing_library_and_selected_faces_reach_the_native_engine() {
    let catalog = get("/api/operation-kinds").await;
    let parallel = catalog
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == "parallel")
        .unwrap();
    assert_eq!(
        parallel["finishStrategies"],
        json!(["parallel", "waterline", "scallop", "pencil", "rest"])
    );
    assert!(
        parallel["editableParams"]
            .as_array()
            .unwrap()
            .contains(&json!("floorZ"))
    );

    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let flat = ops(&initial).find(|op| op["kind"] == "flatFinish").unwrap();
    let id = flat["id"].as_str().unwrap();
    let face = flat["targets"]["faces"][0].clone();
    let targets = json!({"faces":[face]});
    let patched = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({
                "targets":targets, "params":{"linking":"oneWay","cutDirection":"conventional"}
            }),
            1,
        )
        .await;
    let selected = job.plan(rev(&patched)).await;
    let flat = op_by_id(&selected, id);
    assert_eq!(flat["targets"], targets);
    assert_eq!(flat["status"], "generated", "{flat}");
    assert_eq!(flat["params"]["cutDirection"]["source"], "override");

    let added = job
        .edit(
            "POST",
            "/ops",
            json!({
                "kind":"parallel", "setup":selected["setups"][0]["id"], "targets":targets,
                "after":id, "toolId":"em6", "params":{"finishStrategy":"parallel","floorZ":-1.07}
            }),
            rev(&selected),
        )
        .await;
    let finish_id = added["op"]["id"].as_str().unwrap();
    assert!(uuid::Uuid::parse_str(finish_id).is_ok());
    let planned = job.plan(rev(&added)).await;
    let finish = op_by_id(&planned, finish_id);
    assert_eq!(finish["status"], "generated", "{finish}");
    assert_eq!(finish["toolId"], "em6");
    assert_eq!(finish["params"]["floorZ"]["value"], -1.07);
    assert_eq!(finish["params"]["floorZ"]["source"], "override");
}

#[tokio::test]
async fn job_tool_library_edits_are_persistent_and_reach_the_planner() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let tool_id = "long-5";
    let path = "/tools/long-5";
    let added = job
        .edit(
            "PUT",
            path,
            json!({
                "name":"Long 5 mm end mill","type":"end_mill","diameter":5,
                "flutes":3,"flute_length":25,"overall_length":75,
                "shank_diameter":6,"stickout":35,"holder_diameter":20,"holder_length":35
            }),
            rev(&initial),
        )
        .await;
    assert_eq!(added["toolId"], tool_id);
    let find_tool = |snapshot: &Value, id: &str| {
        snapshot["toolLibrary"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["id"] == id)
            .unwrap()
            .clone()
    };
    let tool = find_tool(&added["job"], tool_id);
    assert_eq!(tool["diameter"], 5.);
    assert_eq!(tool["fluteLength"], 25.);
    assert!(
        added["job"]["settings"]["tools"]["allowed"]
            .as_array()
            .unwrap()
            .contains(&json!(tool_id))
    );

    let finish = ops(&added["job"])
        .find(|op| op["kind"] == "flatFinish")
        .unwrap();
    let changed = job
        .edit(
            "PATCH",
            &format!("/ops/{}", finish["id"].as_str().unwrap()),
            json!({
                "toolId":tool_id
            }),
            rev(&added),
        )
        .await;
    assert_eq!(changed["op"]["status"], "generated", "{}", changed["op"]);
    assert_eq!(changed["op"]["toolId"], tool_id);
    assert_eq!(changed["op"]["toolNumber"], tool["number"]);
    let mount = &changed["op"]["params"]["stickout"];
    assert_eq!(mount["value"], 35., "{mount}");
    assert_eq!(mount["source"], "override", "{mount}");
    assert_eq!(mount["assemblyOverride"], true, "{mount}");

    let edited = job
        .edit(
            "PUT",
            path,
            json!({"flute_length":26,"holder_length":40}),
            rev(&changed),
        )
        .await;
    assert_eq!(find_tool(&edited["job"], tool_id)["holder_length"], 40.);
    let duplicate = job
        .edit(
            "PUT",
            "/tools/long-5-copy",
            json!({"copyFrom":tool_id}),
            rev(&edited),
        )
        .await;
    let copy = find_tool(&duplicate["job"], "long-5-copy");
    assert_eq!(copy["name"], "Long 5 mm end mill copy");
    assert_eq!(copy["fluteLength"], 26.);
    assert_ne!(copy["number"], tool["number"]);
    let saved = get(&job.path("/file")).await;
    let rows = saved["engine"]["tool_library"]["tools"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|tool| tool["id"] == "long-5-copy" && tool["holder_length"] == 40.)
    );

    let roughing = ops(&duplicate["job"])
        .find(|op| op["kind"] == "rough3d" && op["toolNumber"].is_u64())
        .expect("cube roughing has a mounted cutter");
    let occupied = roughing["toolId"].as_str().unwrap();
    let pocket = roughing["toolNumber"].clone();
    json_request(
        "PUT",
        &job.path(path),
        json!({"number":pocket}),
        Some(rev(&duplicate)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(rev(&get(&job.route).await), rev(&duplicate));

    json_request(
        "PUT",
        &job.path(path),
        json!({"number":copy["number"]}),
        Some(rev(&duplicate)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let swapped = job
        .edit(
            "PUT",
            path,
            json!({"number":pocket,"swapWith":occupied}),
            rev(&duplicate),
        )
        .await;
    assert_eq!(find_tool(&swapped["job"], tool_id)["number"], pocket);
    assert_eq!(
        find_tool(&swapped["job"], occupied)["number"],
        tool["number"]
    );
    assert_eq!(
        find_tool(&swapped["job"], occupied)["stickout_is_estimate"],
        true
    );
    assert_ne!(
        find_tool(&swapped["job"], tool_id)["stickout_is_estimate"],
        true
    );
    let finish = ops(&swapped["job"])
        .find(|op| op["kind"] == "flatFinish")
        .unwrap();
    assert_eq!(finish["toolId"], tool_id);
    assert_eq!(finish["toolNumber"], pocket);

    let renumbered = job
        .edit("PUT", path, json!({"number":99}), rev(&swapped))
        .await;
    assert_eq!(find_tool(&renumbered["job"], tool_id)["number"], 99);
    json_request(
        "PUT",
        &job.path(path),
        json!({"overall_length":10}),
        Some(rev(&renumbered)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(rev(&get(&job.route).await), rev(&renumbered));

    let warned = job.plan(rev(&renumbered)).await;
    let warning = warned["readiness"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|note| {
            note["kind"] == "tool_changer_capacity" && note["target"]["fix"]["toolId"] == tool_id
        })
        .expect("the readiness warning has a renumber fix");
    assert_eq!(warning["severity"], "warning");
    assert!(
        warning["text"].as_str().unwrap().contains("T99"),
        "{warning}"
    );
    let slot = warning["target"]["fix"]["number"]
        .as_u64()
        .expect("a spare slot");
    assert!((1..=12).contains(&slot));
    let fixed = job
        .edit("PUT", path, json!({"number":slot}), rev(&warned))
        .await;
    let checked = job.plan(rev(&fixed)).await;
    assert_eq!(find_tool(&checked, tool_id)["number"], slot);
    assert!(ops(&checked).any(|op| {
        op["toolId"] == tool_id && op["toolNumber"] == slot && op["toolSource"] == "override"
    }));
    assert!(
        !checked["readiness"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note["kind"] == "tool_changer_capacity"
                && note["target"]["fix"]["toolId"] == tool_id)
    );
}

#[tokio::test]
async fn added_operations_keep_distinct_names_and_cutting_data_when_picking_faces() {
    let job = Job::cube().await;
    let mut current = job.plan(1).await;
    let flat = ops(&current).find(|op| op["kind"] == "flatFinish").unwrap();
    let targets = flat["targets"].clone();
    let body = json!({"kind":"flatFinish", "setup":current["setups"][0]["id"],
        "toolId":"em4", "params":{"feed":1111}});
    let mut names = Vec::new();
    let mut id = String::new();
    for _ in 0..2 {
        let added = job.edit("POST", "/ops", body.clone(), rev(&current)).await;
        id = added["op"]["id"].as_str().unwrap().to_owned();
        current = job.plan(rev(&added)).await;
        names.push(op_by_id(&current, &id)["name"].clone());
    }
    assert_ne!(names[0], names[1]);
    let path = format!("/ops/{id}");
    let selected = job
        .edit("PATCH", &path, json!({"targets":targets}), rev(&current))
        .await;
    current = job.plan(rev(&selected)).await;
    let before = op_by_id(&current, &id);
    assert_eq!(before["name"], names[1]);
    assert_eq!(before["status"], "generated", "{before}");
    assert_eq!(before["toolId"], "em4");
    assert_eq!(before["params"]["feed"]["value"], 1111);
    assert_eq!(before["params"]["feed"]["source"], "override");
    let failed = json_request(
        "PATCH",
        &job.path(&path),
        json!({"targets":{"faces":["face-9999"]}}),
        Some(rev(&current)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(
        failed["error"].as_str().unwrap().contains("geometry"),
        "{failed}"
    );
    let after = get(&job.route).await;
    assert_eq!(rev(&after), rev(&current));
    assert_eq!(op_by_id(&after, &id), before);
}

#[tokio::test]
async fn operation_edits_history_and_file_restore_use_monotonic_revisions() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    assert_eq!(initial["file"]["name"], "test-cube.step");
    let setup = initial["setups"][0]["id"].as_str().unwrap();
    let original = facing(&initial)["id"].as_str().unwrap();
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({"kind": "facing", "setup": setup, "after": original, "targets": {"filter": "allTopFaces"}}),
            1,
        )
        .await;
    let op = added["op"]["id"].as_str().unwrap();
    let op_path = format!("/ops/{op}");
    let patched = job
        .edit(
            "PATCH",
            &op_path,
            json!({"name": "Proof pass", "enabled": false, "params": {"feed": -5}}),
            rev(&added),
        )
        .await;
    let snapshot = job.plan(rev(&patched)).await;
    let proof = op_by_id(&snapshot, op);
    assert_eq!(proof["name"], "Proof pass");
    assert_eq!(proof["enabled"], false);
    assert_params(proof, &json!({"feed": -5}));
    assert_eq!(proof["params"]["feed"]["valid"], false);
    assert!(proof["params"]["feed"]["message"].as_str().is_some());

    let stale = json_request(
        "PATCH",
        &job.path(&op_path),
        json!({"name": "A stale edit"}),
        Some(rev(&added)),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(stale["details"]["rev"], rev(&patched));
    assert_eq!(op_by_id(&get(&job.route).await, op)["name"], "Proof pass");
    let reset = job
        .edit("PATCH", &op_path, json!({"reset": ["feed"]}), rev(&patched))
        .await;
    let snapshot = job.plan(rev(&reset)).await;
    assert_ne!(
        op_by_id(&snapshot, op)["params"]["feed"]["source"],
        "override"
    );

    let duplicate = job
        .edit(
            "POST",
            &format!("{op_path}/duplicate"),
            json!({}),
            rev(&reset),
        )
        .await;
    let copy = duplicate["op"]["id"].as_str().unwrap();
    assert_ne!(copy, op);
    let snapshot = job.plan(rev(&duplicate)).await;
    let mut order: Vec<_> = snapshot["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["id"].clone())
        .collect();
    order.reverse();
    let reordered = job
        .edit(
            "POST",
            "/ops/reorder",
            json!({"setup": setup, "order": order}),
            rev(&duplicate),
        )
        .await;
    let snapshot = job.plan(rev(&reordered)).await;
    assert_eq!(snapshot["setups"][0]["ops"][0]["id"], order[0]);
    let saved = get(&job.path("/file")).await;
    let removed = job
        .edit(
            "DELETE",
            &format!("/ops/{copy}"),
            Value::Null,
            rev(&reordered),
        )
        .await;
    assert!(!ops(&job.plan(rev(&removed)).await).any(|entry| entry["id"] == copy));

    let undo = json_request(
        "POST",
        "/api/undo",
        json!({"jobId": job.id, "rev": rev(&removed)}),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(rev(&undo), rev(&removed) + 1);
    assert!(undo["label"].as_str().is_some());
    assert!(ops(&job.plan(rev(&undo)).await).any(|entry| entry["id"] == copy));
    let redo = json_request(
        "POST",
        "/api/redo",
        json!({"jobId": job.id}),
        Some(rev(&undo)),
        StatusCode::OK,
    )
    .await;
    assert_eq!(rev(&redo), rev(&undo) + 1);
    assert!(!ops(&job.plan(rev(&redo)).await).any(|entry| entry["id"] == copy));

    let restored = job.edit("PUT", "/file", saved, rev(&redo)).await;
    let restored = job.plan(rev(&restored)).await;
    assert_eq!(op_by_id(&restored, op)["name"], "Proof pass");
    assert_eq!(op_by_id(&restored, copy)["enabled"], false);

    let suggested = job
        .edit(
            "POST",
            "/suggest",
            json!({"setup": setup, "keepEdited": true}),
            rev(&restored),
        )
        .await;
    assert!(suggested["diff"]["added"].is_array());
    assert!(suggested["diff"]["removed"].is_array());
    assert!(suggested["diff"]["changed"].is_array());
    let suggested = job.plan(rev(&suggested)).await;
    assert_eq!(op_by_id(&suggested, op)["name"], "Proof pass");

    let add_setup = job
        .edit(
            "POST",
            "/setups",
            json!({"side":"bottom","fixture":"vise"}),
            rev(&suggested),
        )
        .await;
    assert_eq!(add_setup["setup"]["side"], "bottom");
    let snapshot = job.plan(rev(&add_setup)).await;
    assert!(
        snapshot["setups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["side"] == "bottom")
    );
    job.verify(rev(&snapshot)).await;
}

#[tokio::test]
async fn unaddressed_stock_blocks_until_the_verified_stock_is_accepted() {
    let job = Job::cube().await;
    let snapshot = job.plan(1).await;
    let face_id = facing(&snapshot)["id"].as_str().unwrap();
    let facing_route = format!("/ops/{face_id}");
    let mut revision = rev(&snapshot);
    // Make a valid, deliberately incomplete program with a shallow facing cut.
    for op in ops(&snapshot).filter(|op| op["id"] != face_id) {
        let result = job
            .edit(
                "PATCH",
                &format!("/ops/{}", op["id"].as_str().unwrap()),
                json!({"enabled":false}),
                revision,
            )
            .await;
        revision = rev(&result);
    }
    let shallow = job
        .edit(
            "PATCH",
            &facing_route,
            json!({"params":{"floor_z_mm":-0.25}}),
            revision,
        )
        .await;
    // The all-depth strip divides the remaining stock into two regions.
    let divider = job
        .edit(
            "PUT",
            "/fixtures",
            json!({"items":[{
                "id":"divider", "kind":"keepout",
                "min":[0,13,-27.4], "max":[29.4,16,0]
            }]}),
            rev(&shallow),
        )
        .await;
    revision = rev(&divider);
    let checked = job.verify(revision).await;
    let findings: Vec<_> = checked["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["kind"] == "left" && problem["severity"] == "warning")
        .collect();
    let finding = findings.last().expect("unaddressed stock region");
    let fingerprints: std::collections::HashSet<_> = findings
        .iter()
        .map(|region| region["regionFingerprint"].as_str().unwrap())
        .collect();
    assert!(
        findings.len() > 1,
        "fixture should exercise independent acceptance"
    );
    assert_eq!(fingerprints.len(), findings.len());
    let unaccepted = job.plan(revision).await;
    assert_eq!(unaccepted["readiness"]["state"], "blocked");
    let route = job.path("/post");
    let preview = json_request("POST", &route, json!({}), Some(revision), StatusCode::OK).await;
    assert_eq!(preview["export"]["eligible"], false);
    let token = preview["export"]["confirmationKey"]
        .as_str()
        .expect("reviewable output");
    let confirmation = json!({"key":token,"text":"POST ANYWAY"});
    json_request(
        "POST",
        &route,
        json!({"confirmPost":confirmation, "fileName":"different"}),
        Some(revision),
        StatusCode::CONFLICT,
    )
    .await;
    let refused = json_request(
        "POST",
        &route,
        json!({"options":{"safe_z_mm":100.0}}),
        Some(revision),
        StatusCode::OK,
    )
    .await;
    assert_eq!(refused["export"]["eligible"], false);
    assert_eq!(refused["export"]["canPostAnyway"], false);
    assert!(refused["export"]["confirmationKey"].is_null());
    json_request(
        "POST",
        &route,
        json!({"confirmPost":{"key":token,"text":"post anyway"}}),
        Some(revision),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let posted = json_request(
        "POST",
        &route,
        json!({"confirmPost":confirmation}),
        Some(revision),
        StatusCode::OK,
    )
    .await;
    assert_eq!(posted["export"]["eligible"], true);
    assert_eq!(
        posted["export"]["reviewedReasons"],
        preview["export"]["blockedReasons"]
    );
    assert!(posted["files"][0]["url"].is_string());
    let text = String::from_utf8(program(&posted["files"][0]).await).unwrap();
    assert!(text.contains("Operator override: POST ANYWAY"));
    assert!(text.contains(token));
    assert_eq!(job.plan(revision).await["readiness"]["state"], "blocked");
    let unconfirmed = json_request("POST", &route, json!({}), Some(revision), StatusCode::OK).await;
    assert_eq!(unconfirmed["export"]["eligible"], false);
    assert!(
        findings
            .iter()
            .any(|region| region["residualCells"].as_u64().unwrap() > 1)
    );
    for region in &findings {
        let group = checked["problemGroups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["id"] == region["id"])
            .expect("one group per residual region");
        let locations = group["locations"].as_array().unwrap();
        assert_eq!(group["count"], 1);
        assert_eq!(locations.len(), 1);
        assert_eq!(locations[0]["problem"], region["id"]);
        assert_eq!(locations[0]["xyz"], region["xyz"]);
        assert_eq!(group["regionSize"], region["regionSize"]);
        assert_eq!(region["accepted"], false);
        assert_eq!(region["blocksPost"], true);
        assert_eq!(group["regionFingerprint"], region["regionFingerprint"]);
        assert_stock_region_message(region);
        let blocker_target = unaccepted["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|issue| issue["targets"].as_array().unwrap())
            .find(|target| target["problem"] == region["id"])
            .expect("each stock region remains individually navigable from Readiness");
        assert_eq!(blocker_target["xyz"], region["xyz"]);
        assert_eq!(
            blocker_target["regionFingerprint"],
            region["regionFingerprint"]
        );
        assert!(
            preview["export"]["blockedReasons"]
                .as_array()
                .unwrap()
                .contains(&region["text"])
        );
    }
    let fingerprint = finding["regionFingerprint"].as_str().unwrap();
    let path = format!("/verify/problems/{fingerprint}/accept");
    let updated = job.edit("POST", &path, json!({}), revision).await;
    let checked = job.verify(rev(&updated)).await;
    let accepted = checked["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["kind"] == "left" && problem["blocksPost"] == true)
        .collect::<Vec<_>>();
    assert_eq!(accepted.len(), findings.len());
    for region in accepted {
        assert_eq!(
            region["accepted"] == true,
            region["regionFingerprint"] == finding["regionFingerprint"]
        );
    }
    assert_eq!(
        job.plan(rev(&updated)).await["readiness"]["state"],
        "blocked"
    );
    let result = json_request(
        "POST",
        &job.path(&path),
        json!({"rev": revision}),
        None,
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(result["details"]["rev"], rev(&updated));
    // A feed change requires a new motion plan but leaves the checked geometry.
    let previous_feed = facing(&shallow["job"])["params"]["feed"]["value"]
        .as_f64()
        .expect("facing feed");
    let edited = job
        .edit(
            "PATCH",
            &facing_route,
            json!({"params":{"feed":previous_feed * 0.95}}),
            rev(&updated),
        )
        .await;
    let checked = job.verify(rev(&edited)).await;
    let after_feed: Vec<_> = checked["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| issue["kind"] == "left" && issue["blocksPost"] == true)
        .collect();
    assert_eq!(
        fingerprints,
        after_feed
            .iter()
            .map(|issue| issue["regionFingerprint"].as_str().unwrap())
            .collect()
    );
    assert!(
        after_feed.iter().any(|issue| {
            issue["regionFingerprint"] == fingerprint && issue["accepted"] == true
        })
    );
    assert_eq!(
        job.plan(rev(&edited)).await["readiness"]["state"],
        "blocked"
    );
    let all_accepted = job.accept_remaining_stock(rev(&edited)).await;
    assert_eq!(job.plan(all_accepted).await["readiness"]["state"], "ready");
    assert_eq!(job.post(all_accepted).await["export"]["eligible"], true);
    let saved = get(&job.path("/file")).await;
    let saved_reviews = saved["stock_reviews"][finding["setup"].as_str().unwrap()]
        .as_array()
        .unwrap();
    for fingerprint in &fingerprints {
        assert!(saved_reviews.contains(&json!(format!("region:{fingerprint}"))));
    }
    let changed = job
        .edit(
            "PATCH",
            &facing_route,
            json!({"params":{"floor_z_mm":-0.35}}),
            all_accepted,
        )
        .await;
    let checked = job.verify(rev(&changed)).await;
    let changed_regions: Vec<_> = checked["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| issue["kind"] == "left" && issue["blocksPost"] == true)
        .collect();
    assert!(
        changed_regions
            .iter()
            .any(|issue| { !fingerprints.contains(issue["regionFingerprint"].as_str().unwrap()) })
    );
    // Facing changes the cells on both sides of the divider. Decisions follow each region's evidence.
    for issue in changed_regions {
        let fingerprint = issue["regionFingerprint"].as_str().unwrap();
        assert_eq!(issue["accepted"], fingerprints.contains(fingerprint));
    }
    assert_eq!(
        job.plan(rev(&changed)).await["readiness"]["state"],
        "blocked"
    );
    let current: std::collections::HashSet<_> = checked["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|issue| issue["regionFingerprint"].as_str())
        .collect();
    let after_change = get(&job.path("/file")).await;
    let remaining_reviews = after_change["stock_reviews"][finding["setup"].as_str().unwrap()]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    for fingerprint in &fingerprints {
        assert_eq!(
            remaining_reviews.contains(&json!(format!("region:{fingerprint}"))),
            current.contains(fingerprint)
        );
    }
    let reverted = job
        .edit(
            "PATCH",
            &facing_route,
            json!({"params":{"floor_z_mm":-0.25}}),
            rev(&changed),
        )
        .await;
    let checked = job.verify(rev(&reverted)).await;
    for fingerprint in &fingerprints {
        let region = checked["problems"]
            .as_array()
            .unwrap()
            .iter()
            .find(|issue| issue["regionFingerprint"] == *fingerprint)
            .expect("the original region returns after reverting its geometry");
        assert_eq!(region["accepted"], current.contains(fingerprint));
    }
    // Restoring the accepted geometry and evidence reconnects its decision.
    let restored = job.edit("PUT", "/file", saved, rev(&reverted)).await;
    let report = job.verify(rev(&restored)).await;
    let again: Vec<_> = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["kind"] == "left" && problem["blocksPost"] == true)
        .collect();
    assert_eq!(again.len(), findings.len());
    assert!(again.iter().all(|region| region["accepted"] == true));
}

fn assert_stock_region_message(region: &Value) {
    let xyz = region["xyz"].as_array().unwrap();
    let size = region["regionSize"].as_array().unwrap();
    let depth = region["depth"].as_f64().unwrap();
    let label = region["nearestFeature"]["name"].as_str().unwrap();
    let message = region["text"].as_str().unwrap();
    assert_eq!(xyz.len(), 3);
    assert!(xyz.iter().all(Value::is_number));
    assert_eq!(size.len(), 3);
    assert!(size.iter().all(|extent| extent.as_f64().unwrap() > 0.));
    assert!(depth > 0.);
    assert!(message.contains(label), "{message}");
    assert!(
        message.contains(&format!(
            "centred at X {}, Y {}, Z {} mm",
            xyz[0].as_f64().unwrap(),
            xyz[1].as_f64().unwrap(),
            xyz[2].as_f64().unwrap(),
        )),
        "{message}"
    );
    assert!(
        message.contains(&format!(
            "Footprint spans {} × {} mm, with up to {depth} mm of excess stock",
            size[0].as_f64().unwrap(),
            size[1].as_f64().unwrap(),
        )),
        "{message}"
    );
}

#[tokio::test]
async fn facing_gouge_fix_round_trips_through_the_revisioned_api() {
    let job = Job::cube().await;
    let snapshot = job.plan(1).await;
    let face = facing(&snapshot);
    let id = face["id"].as_str().unwrap();
    let route = format!("/ops/{id}");
    // The part top stays fixed when automatic facing leaves finish allowance.
    let part_top = -snapshot["settings"]["stock"]["top"].as_f64().unwrap();
    let changed = job
        .edit(
            "PATCH",
            &route,
            json!({"params":{"floor_z_mm":part_top-2.}}),
            1,
        )
        .await;
    let revision = rev(&changed);
    let checked = job.verify(revision).await;
    let gouge = checked["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|issue| issue["kind"] == "gouge" && issue["op"] == id && issue["fix"].is_object())
        .unwrap_or_else(|| panic!("expected an attributed facing gouge with a repair: {checked}"));
    assert_eq!(gouge["depth"], 2.);
    assert_eq!(gouge["severity"], "error");
    assert_eq!(gouge["what"], "cutter");
    assert_eq!(gouge["with"], "part");
    assert_eq!(gouge["accepted"], false);
    assert_eq!(gouge["xyz"].as_array().unwrap().len(), 3);
    let min = gouge["bounds"]["min"][2].as_f64().unwrap();
    let max = gouge["bounds"]["max"][2].as_f64().unwrap();
    assert_eq!(
        max - min,
        2.,
        "gouge bounds include the refused facing depth"
    );
    let problem_id = gouge["id"].as_u64().unwrap();
    let snapshot = job.plan(revision).await;
    let blocker = snapshot["readiness"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|issue| issue["target"]["problem"] == problem_id)
        .unwrap();
    assert_eq!(blocker["safetyCritical"], true);
    assert_eq!(blocker["postDisposition"], "confirm");
    assert_eq!(blocker["target"]["op"], id);
    let post_route = job.path("/post");
    let preview = json_request(
        "POST",
        &post_route,
        json!({"options":{"comments":false}}),
        Some(revision),
        StatusCode::OK,
    )
    .await;
    assert_eq!(preview["export"]["eligible"], false);
    assert!(
        preview["export"]["criticalReviewReasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reason| reason == &blocker["text"])
    );
    let token = &preview["export"]["confirmationKey"];
    assert!(token.is_string(), "{}", preview["export"]);
    let confirmed = json_request(
        "POST",
        &post_route,
        json!({"confirmPost":{"key":token,"text":"POST ANYWAY"}, "options":{"comments":false}}),
        Some(revision),
        StatusCode::OK,
    )
    .await;
    assert_eq!(confirmed["export"]["eligible"], true);
    let text = String::from_utf8(program(&confirmed["files"][0]).await).unwrap();
    assert!(text.contains("Operator override: POST ANYWAY"));
    assert!(text.contains("safety-critical"));
    let location = checked["problemGroups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|group| group["locations"].as_array().unwrap())
        .find(|location| location["problem"] == problem_id)
        .expect("the repairable gouge is also grouped");
    assert_eq!(location["op"], id);
    assert_eq!(location["nearestOp"]["name"], face["name"]);
    assert_eq!(location["bounds"], gouge["bounds"]);
    json_request(
        "POST",
        &job.path(&format!("/verify/problems/{problem_id}/accept")),
        json!({}),
        Some(revision),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;

    let patch = &gouge["fix"]["patch"];
    assert_eq!(patch["op"], id);
    assert!(patch["params"].is_object());
    let changed = job
        .edit("PATCH", &route, json!({"params":patch["params"]}), revision)
        .await;
    let revision = job.accept_remaining_stock(rev(&changed)).await;
    let post = job.post(revision).await;
    assert_eq!(post["export"]["eligible"], true, "{}", post["export"]);
}

#[tokio::test]
async fn libraries_assets_and_local_host_are_available() {
    for library in ["materials", "machines", "tools", "posts"] {
        let records = get(&format!("/api/{library}")).await;
        let records = records.as_array().unwrap();
        assert!(!records.is_empty(), "{library}");
        assert!(
            records
                .iter()
                .all(|record| record["id"].is_string() && record["name"].is_string())
        );
    }
    let machines = get("/api/machines").await;
    let machines = machines.as_array().unwrap();
    let mill = machines
        .iter()
        .find(|machine| machine["id"] == "generic-mill")
        .unwrap();
    assert_eq!(mill["rpmMin"], 300.);
    assert_eq!(mill["travelX"], 600.);
    assert_eq!(mill["travelY"], 400.);
    assert_eq!(mill["travelZ"], 400.);
    for id in ["compact-er11-router", "bt30-carousel-vmc"] {
        assert!(machines.iter().any(|machine| machine["id"] == id));
    }
    assert!(
        !machines
            .iter()
            .any(|machine| machine["id"] == "generic-vmc-linuxcnc")
    );
    let tools = get("/api/tools").await;
    assert!(tools.as_array().unwrap().iter().any(|tool| {
        tool["id"] == "em6-2fl" && tool["flutes"] == 2 && tool["holder_length"] == 35.
    }));
    let posts = get("/api/posts").await;
    let linuxcnc = posts
        .as_array()
        .unwrap()
        .iter()
        .find(|post| post["id"] == "linuxcnc")
        .unwrap();
    assert_eq!(linuxcnc["ext"], ".ngc");
    assert!(linuxcnc["optionsSchema"].is_object());
    for path in [
        "/",
        "/app.js",
        "/api.js",
        "/views.js",
        "/simulation.js",
        "/vendor/three.module.min.js",
        "/vendor/GLTFLoader.js",
    ] {
        let response = request("GET", path, "text/html", Body::empty(), None).await;
        let bytes = response_bytes(response, StatusCode::OK).await;
        if path == "/views.js" {
            assert!(String::from_utf8(bytes).unwrap().contains("Try a sample:"));
        }
    }
    let response = app()
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/posts")
                .header(header::HOST, "other.test")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn automatic_coolant_replans_when_the_machine_or_override_changes() {
    let job = Job::cube().await;
    let mut snapshot = job.plan(1).await;
    for (patch, expected, source, command, rigid_tap) in [
        (None, "flood", "auto", Some("M8"), false),
        (
            Some(json!({"machine":{"profileId":"compact-er11-router","rigidTap":true}})),
            "air",
            "auto",
            Some("M7"),
            true,
        ),
        (Some(json!({"coolant":"off"})), "off", "job", None, true),
    ] {
        if let Some(patch) = patch {
            snapshot = job.settings(patch, rev(&snapshot)).await;
        }
        let setting = &snapshot["settings"]["coolantStatus"];
        assert_eq!(
            snapshot["settings"]["coolant"],
            if source == "auto" { "auto" } else { "off" }
        );
        assert_eq!(setting["value"], expected);
        assert_eq!(setting["source"], source);
        assert_eq!(setting["recommended"], "flood");
        let op = facing(&snapshot);
        assert_eq!(op["params"]["coolant"]["value"], expected);
        assert_eq!(op["params"]["coolant"]["source"], source);
        assert_eq!(op["params"]["rigidTap"]["value"], rigid_tap);
        assert_eq!(op["params"]["rigidTap"]["source"], "job");
        if source == "auto" {
            let reason = setting["reason"]
                .as_str()
                .expect("explanation of automatic coolant");
            assert!(reason.contains("material profile"));
            if expected == "air" {
                assert!(reason.contains("compact-er11-router"));
            }
            assert_eq!(op["params"]["coolant"]["reason"], reason);
        }
        let posted = job.post(rev(&snapshot)).await;
        let code = String::from_utf8(program(&posted["files"][0]).await).unwrap();
        let relay = |word| {
            code.lines()
                .any(|line| line.split_ascii_whitespace().last() == Some(word))
        };
        assert_eq!(relay("M7"), command == Some("M7"));
        assert_eq!(relay("M8"), command == Some("M8"));
    }
}

#[tokio::test]
async fn machine_rigid_tap_setting_changes_the_planned_and_posted_cycle() {
    let job = Job::sample("bracket").await;
    let mut snapshot = job.plan(1).await;
    for (rigid, mode, cycle, unwanted) in [
        (true, "rigid", "G33.1", "G84"),
        (false, "floating_holder", "G84", "G33.1"),
    ] {
        snapshot = job
            .settings(json!({"machine":{"rigidTap":rigid}}), rev(&snapshot))
            .await;
        let tap = ops(&snapshot)
            .find(|operation| operation["kind"] == "tap")
            .expect("M5 tap operation");
        assert_eq!(tap["status"], "generated", "{tap}");
        assert_eq!(tap["params"]["rigidTap"]["value"], rigid);
        assert_eq!(tap["params"]["rigidTap"]["source"], "job");
        assert_eq!(tap["params"]["tapMode"]["value"], mode);
        assert!(
            snapshot["readiness"]["notes"]
                .to_string()
                .contains("below the last full thread")
        );
        let checked = job.verify(rev(&snapshot)).await;
        assert!(
            checked["problems"]
                .as_array()
                .unwrap()
                .iter()
                .any(|problem| {
                    problem["kind"] == "tap_clearance"
                        && problem["op"] == tap["id"]
                        && problem["severity"] == "warning"
                })
        );
        let posted = job.post(rev(&snapshot)).await;
        let code = String::from_utf8(program(&posted["files"][0]).await).unwrap();
        let cycles = |word| {
            code.lines()
                .filter(|line| {
                    line.split('(')
                        .next()
                        .is_some_and(|block| block.split_whitespace().any(|token| token == word))
                })
                .count()
        };
        assert_eq!(cycles(cycle), 3);
        assert_eq!(cycles(unwanted), 0);
        let (comment, sheet_label) = if rigid {
            ("G33.1 rigid tapping", "rigid (G33.1)")
        } else {
            ("G84 floating tapping", "floating (G84)")
        };
        assert!(code.contains(comment));
        let report = get(&job.path("/setup-sheet.json")).await;
        let tap_row = report["setups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|setup| setup["ops"].as_array().unwrap())
            .find(|row| row["n"] == tap["n"])
            .expect("tap row on the setup sheet");
        assert!(tap_row["hint"].as_str().unwrap().contains(sheet_label));
        assert!(tap_row["notes"].as_array().unwrap().iter().any(|note| {
            note["text"]
                .as_str()
                .is_some_and(|text| text.contains("below the last full thread"))
        }));
        let warnings = posted["export"]["limitations"].as_array().unwrap();
        assert!(
            warnings
                .iter()
                .any(|note| { note.as_str().is_some_and(|note| note.starts_with(comment)) })
        );
        assert_eq!(
            warnings.iter().any(|warning| {
                warning
                    .as_str()
                    .is_some_and(|text| text.contains("spindle synchronization"))
            }),
            rigid
        );
        assert_eq!(
            warnings.iter().any(|warning| {
                warning
                    .as_str()
                    .is_some_and(|text| text.contains("floating or tension-compression"))
            }),
            !rigid
        );
        assert!(
            posted["checks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|check| { check["source"] == "chipwise-gcode" && check["status"] == "pass" })
        );
    }
}

#[tokio::test]
async fn challenge_material_ti() {
    let (job, snapshot) = bracket().await;
    let materials = get("/api/materials").await;
    let material = materials
        .as_array()
        .unwrap()
        .iter()
        .find(|m| {
            let name = m["name"].as_str().unwrap().to_lowercase();
            name.contains("titanium") || name.contains("ti-6al-4v")
        })
        .expect("titanium in material catalog");
    let snapshot = job.settings(json!({"material": material["id"], "coolant": "flood", "tools": {"shortestStickout": true}}), rev(&snapshot)).await;
    assert_eq!(snapshot["settings"]["material"], material["id"]);
    assert_eq!(snapshot["settings"]["tools"]["shortestStickout"], true);
    let post = job.post(rev(&snapshot)).await;
    check_ngc(&post, "material-ti", None).await;
}

#[tokio::test]
async fn challenge_material_delrin() {
    let (job, snapshot) = bracket().await;
    let materials = get("/api/materials").await;
    let material = materials
        .as_array()
        .unwrap()
        .iter()
        .find(|m| {
            let name = m["name"].as_str().unwrap().to_lowercase();
            name.contains("acetal") || name.contains("delrin")
        })
        .expect("acetal in material catalog");
    let snapshot = job
        .settings(
            json!({"material": material["id"], "prefs": {"plasticFinish": true}}),
            rev(&snapshot),
        )
        .await;
    assert_eq!(snapshot["settings"]["material"], material["id"]);
    assert_eq!(snapshot["settings"]["prefs"]["plasticFinish"], true);
    let post = job.post(rev(&snapshot)).await;
    check_ngc(&post, "material-delrin", None).await;
}

#[tokio::test]
async fn challenge_finish_ra() {
    let (job, snapshot) = bracket().await;
    let snapshot = job
        .settings(json!({"prefs": {"finishAllowance": 0.2}}), rev(&snapshot))
        .await;
    assert_eq!(snapshot["settings"]["prefs"]["finishAllowance"], 0.2);
    let params = json!({"ra":0.8, "cutDirection":"climb"});
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({
                "kind":"flatFinish", "setup":snapshot["setups"][0]["id"],
                "targets":{"filter":"allTopFaces"}, "params":params
            }),
            rev(&snapshot),
        )
        .await;
    let id = added["op"]["id"].as_str().unwrap();
    let snapshot = job.plan(rev(&added)).await;
    let finish = op_by_id(&snapshot, id);
    assert_params(finish, &params);
    assert_eq!(finish["status"], "generated", "{finish}");
    assert_eq!(finish["params"]["stepover"]["source"], "calc");
    let post = job.post(rev(&snapshot)).await;
    // The checker leaves actual roughness and allowance to manual review.
    check_ngc(&post, "finish-ra", None).await;
    let route = format!("/ops/{id}");
    let explicit = job
        .edit(
            "PATCH",
            &route,
            json!({"params":{"stepover":0.7}}),
            rev(&snapshot),
        )
        .await;
    let checked = job.plan(rev(&explicit)).await;
    let finish = op_by_id(&checked, id);
    assert!(finish["params"]["ra"]["overriddenBy"].is_null());
    assert_eq!(finish["params"]["ra"]["value"], 0.8);
    let reset = job
        .edit(
            "PATCH",
            &route,
            json!({"reset":["stepover"]}),
            rev(&explicit),
        )
        .await;
    let checked = job.plan(rev(&reset)).await;
    assert!(op_by_id(&checked, id)["params"]["ra"]["overriddenBy"].is_null());
}

#[tokio::test]
async fn challenge_finish_pattern() {
    let (job, snapshot) = bracket().await;
    let id = facing(&snapshot)["id"].as_str().unwrap();
    let params = json!({"pattern":"parallel","passAngle":0,"linking":"oneWay"});
    let patched = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":params}),
            rev(&snapshot),
        )
        .await;
    let snapshot = job.plan(rev(&patched)).await;
    assert_params(op_by_id(&snapshot, id), &params);
    let post = job.post(rev(&snapshot)).await;
    check_ngc(&post, "finish-pattern", None).await;
}

#[tokio::test]
async fn challenge_chamfers() {
    let (job, snapshot) = bracket().await;
    let geometry = get(&job.path("/features")).await;
    let edges = geometry
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["kind"] == "edge")
        .collect::<Vec<_>>();
    assert!(!edges.is_empty());
    assert!(edges.iter().all(|row| {
        row["name"].as_str().is_some_and(|name| name.contains("@Z"))
            && row["size"].as_f64().is_some_and(|length| length > 0.)
    }));
    let hole = edges
        .iter()
        .find(|row| {
            row["name"]
                .as_str()
                .is_some_and(|name| name.starts_with("Hole Ø") && name.contains(" top edge"))
        })
        .expect("recognized hole top edge label");
    assert!(hole["dia"].as_f64().is_some_and(|diameter| diameter > 0.));
    let modeled = ops(&snapshot)
        .find(|op| {
            op["kind"] == "chamfer"
                && op["status"] == "generated"
                && op["targets"]["edges"].is_array()
        })
        .expect("generated modeled chamfer with reachable edges");
    let modeled_id = modeled["id"].as_str().unwrap().to_owned();
    let edge_id = modeled["targets"]["edges"][0].clone();
    assert!(edges.iter().any(|row| row["id"] == edge_id));
    let targets = json!({"filter":["allOuterTopEdges","allHoleEdges"]});
    let params = json!({"chamferWidth":0.5,"angle":45});
    let added = job.edit("POST", "/ops", json!({
        "kind":"chamfer", "setup":snapshot["setups"][0]["id"], "targets":targets, "params":params
    }), rev(&snapshot)).await;
    let id = added["op"]["id"].as_str().unwrap();
    let snapshot = job.plan(rev(&added)).await;
    let op = op_by_id(&snapshot, id);
    assert_params(op, &params);
    assert_eq!(op["status"], "generated", "{op}");
    let resolved = op["resolvedTargets"]["edges"].as_array().unwrap();
    assert!(resolved.len() > 1);
    assert!(
        resolved
            .iter()
            .all(|id| edges.iter().any(|row| row["id"] == *id))
    );
    let regions = op["regions"].as_array().unwrap();
    assert!(regions.len() > 1);
    assert!(regions.iter().all(|region| region["name"].is_string()
        && region["toolDescription"].is_string()
        && region["feed"].as_f64().is_some_and(|feed| feed > 0.)));
    let post = job.post(rev(&snapshot)).await;
    check_ngc(&post, "chamfers", None).await;
    let numbers = assert_posted_tool_inventory(&job, &post).await;
    assert!(
        numbers.contains(&36),
        "Expected the long-reach chamfer cutter"
    );
    let selected = json!({"edges":[edge_id]});
    let geometry_edit = job
        .edit(
            "PATCH",
            &format!("/ops/{modeled_id}"),
            json!({"targets":selected}),
            rev(&snapshot),
        )
        .await;
    assert_eq!(geometry_edit["op"]["targets"], selected);
    assert_eq!(
        op_by_id(&get(&job.route).await, &modeled_id)["targets"],
        selected
    );
}

const WORKHOLDING_STOCK: &str = "-62,-42,-25.5,62,42,0";

async fn workholding_bracket() -> (Job, Value) {
    let (job, snapshot) = bracket().await;
    let snapshot = job
        .settings(
            json!({
                "origin":{"x":"center","y":"center","z":"stockTop"},
                "stock":{"top":0.5,"bottom":0}
            }),
            rev(&snapshot),
        )
        .await;
    (job, snapshot)
}

#[tokio::test]
async fn challenge_exclude_region() {
    let (job, snapshot) = workholding_bracket().await;
    let fixtures = json!({"items": [
        {"id":"K1","kind":"keepout","corner":"-X-Y","size":[20,20],"depth":"all","appliesTo":"all"}
    ]});
    let update = job
        .edit("PUT", "/fixtures", fixtures.clone(), rev(&snapshot))
        .await;
    let snapshot = job.plan(rev(&update)).await;
    let item = &snapshot["fixtures"]["items"][0];
    for key in ["id", "corner", "size", "depth", "appliesTo"] {
        assert_eq!(item[key], fixtures["items"][0][key], "{key}");
    }
    let revision = job.accept_remaining_stock(rev(&snapshot)).await;
    let post = job.post(revision).await;
    assert_eq!(post["export"]["eligible"], true, "{}", post["export"]);
    assert!(check_ngc(&post, "exclude-region", Some(WORKHOLDING_STOCK)).await);
}

#[tokio::test]
async fn challenge_clamps() {
    let (job, snapshot) = workholding_bracket().await;
    let fixtures = json!({"items": [
        {"id":"C1","kind":"clamp","center":[0,-42],"size":[25,15],"height":20,"appliesTo":"all"},
        {"id":"C2","kind":"clamp","center":[0,42],"size":[25,15],"height":20,"appliesTo":"all"}
    ]});
    let update = job
        .edit("PUT", "/fixtures", fixtures.clone(), rev(&snapshot))
        .await;
    let snapshot = job.plan(rev(&update)).await;
    assert_eq!(
        snapshot["fixtures"]["items"][0]["center"],
        fixtures["items"][0]["center"]
    );
    assert_eq!(snapshot["fixtures"]["items"][1]["height"], 20);
    assert_eq!(
        facing(&snapshot)["params"]["clearance"]["value"].as_f64(),
        Some(25.)
    );
    assert_eq!(facing(&snapshot)["params"]["clearance"]["source"], "auto");
    let revision = job.accept_remaining_stock(rev(&snapshot)).await;
    let post = job.post(revision).await;
    assert_eq!(post["export"]["eligible"], true, "{}", post["export"]);
    assert!(check_ngc(&post, "clamps", Some(WORKHOLDING_STOCK)).await);
}

#[tokio::test]
async fn challenge_vise_grip() {
    let (job, snapshot) = workholding_bracket().await;
    let fixtures = json!({"items": [], "vise":{"gripDepth":6,"jawWidth":150,"axis":"X"}});
    let update = job
        .edit("PUT", "/fixtures", fixtures.clone(), rev(&snapshot))
        .await;
    let snapshot = job.plan(rev(&update)).await;
    for key in ["gripDepth", "jawWidth", "axis"] {
        assert_eq!(snapshot["fixtures"]["vise"][key], fixtures["vise"][key]);
    }
    let warning = snapshot["readiness"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|note| note["kind"] == "workholding" && note["severity"] == "warning")
        .expect("the limited profile reports that the part remains attached");
    let text = warning["text"].as_str().unwrap();
    for fragment in [
        "Outside profile stops at Z-18.50",
        "vise grips the bottom 6 mm",
        "part stays attached",
        "second setup",
        "tabs with plate workholding",
    ] {
        assert!(text.contains(fragment), "{text}");
    }
    let revision = job.accept_remaining_stock(rev(&snapshot)).await;
    let post = job.post(revision).await;
    assert_eq!(post["export"]["eligible"], true, "{}", post["export"]);
    assert!(check_ngc(&post, "vise-low-grip", Some(WORKHOLDING_STOCK)).await);
}

#[tokio::test]
async fn edited_vise_clearance_allows_a_shallower_roughing_floor() {
    let (job, snapshot) = workholding_bracket().await;
    let fixtures = json!({"items": [], "vise":{"gripDepth":6,"clearance":2.5}});
    let update = job.edit("PUT", "/fixtures", fixtures, rev(&snapshot)).await;
    let snapshot = job.plan(rev(&update)).await;
    let setup = &snapshot["setups"][0];
    let bottom = setup["stockBounds"]["min"][2].as_f64().unwrap();
    let limit = bottom + 6. + 2.5;
    assert_eq!(snapshot["fixtures"]["vise"]["clearance"], 2.5);
    assert_eq!(setup["viseLowestSideZ"]["value"], limit);

    let roughing = ops(&snapshot).find(|op| op["kind"] == "rough3d").unwrap();
    let id = roughing["id"].as_str().unwrap();
    let floor = limit + 1.;
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"floorZ":floor}}),
            rev(&snapshot),
        )
        .await;
    let snapshot = job.plan(rev(&edit)).await;
    let operation = op_by_id(&snapshot, id);
    assert!(
        matches!(operation["status"].as_str(), Some("generated" | "warning"))
            && operation["time"].as_f64().is_some_and(|time| time > 0.),
        "{operation}"
    );
    if operation["status"] == "warning" {
        assert!(
            operation["reason"]
                .as_str()
                .is_some_and(|reason| reason.contains("Skipped")),
            "{operation}"
        );
    }
    assert_eq!(operation["params"]["floorZ"]["source"], "override");
    assert_eq!(operation["params"]["floorZ"]["value"], floor);
    assert!(operation["zMin"].as_f64().unwrap() >= floor);

    let display = get(&job.path(&format!("/toolpaths?ops={}", operation["n"]))).await;
    let paths = display["ops"].as_array().unwrap();
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0]["id"], id);
    assert!(!paths[0]["motions"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn fixture_put_replans_and_restores_the_scoped_operation() {
    let job = Job::cube().await;
    let snapshot = job.plan(1).await;
    let roughing_op = ops(&snapshot)
        .find(|op| op["kind"] == "rough3d")
        .expect("automatic roughing");
    let baseline_status = &roughing_op["status"];
    assert_eq!(baseline_status, "generated", "{roughing_op}");
    let roughing = roughing_op["id"].as_str().unwrap();
    let update = job
        .edit(
            "PUT",
            "/fixtures",
            json!({"items":[{
                "id":"outer-box","name":"Workholding cover","kind":"box",
                "min":[-100,-100,-50],"max":[100,100,20],"appliesTo":[roughing]
            }]}),
            rev(&snapshot),
        )
        .await;
    let snapshot = job.plan(rev(&update)).await;
    assert_eq!(
        snapshot["fixtures"]["items"][0]["appliesTo"],
        json!([roughing])
    );
    assert_eq!(
        snapshot["fixtures"]["items"][0]["name"],
        "Workholding cover"
    );
    assert_eq!(facing(&snapshot)["status"], "generated");
    assert_eq!(op_by_id(&snapshot, roughing)["status"], "refused");
    let checked = job.verify(rev(&snapshot)).await;
    assert!(
        checked["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|problem| {
                matches!(
                    problem["kind"].as_str(),
                    Some("collision" | "fixture" | "holder")
                ) && problem["op"] == roughing
                    && problem["with"] == "Workholding cover"
                    && problem["moveIndex"].is_null()
                    && problem["fix"]["patch"]["enabled"] == false
            }),
        "{}",
        checked["problems"]
    );
    let bytes = response_bytes(
        request(
            "GET",
            &job.path("/mesh?what=fixtures"),
            "",
            Body::empty(),
            None,
        )
        .await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(&bytes[0..4], b"glTF");
    let length = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let gltf: Value = serde_json::from_slice(&bytes[20..20 + length]).unwrap();
    assert!(
        gltf["meshes"]
            .as_array()
            .is_some_and(|meshes| !meshes.is_empty())
    );
    let update = job
        .edit("PUT", "/fixtures", json!({"items":[]}), rev(&snapshot))
        .await;
    let restored = job.plan(rev(&update)).await;
    assert_eq!(
        op_by_id(&restored, roughing)["status"],
        baseline_status.clone()
    );
    let checked = job.verify(rev(&restored)).await;
    assert!(
        checked["problems"]
            .as_array()
            .unwrap()
            .iter()
            .all(|problem| problem["with"] != "Workholding cover"),
        "{}",
        checked["problems"]
    );
}

#[tokio::test]
async fn challenge_tool_limit() {
    let (job, snapshot) = bracket().await;
    let allowed = json!(["em10", "em6-2fl", "bm3", "drill5", "spot1"]);
    let snapshot = job
        .settings(
            json!({"tools":{"restrict":true,"allowed":allowed}}),
            rev(&snapshot),
        )
        .await;
    assert_eq!(snapshot["settings"]["tools"]["restrict"], true);
    assert_eq!(snapshot["settings"]["tools"]["allowed"], allowed);
    for op in ops(&snapshot).filter(|op| op["status"] == "generated") {
        assert!(allowed.as_array().unwrap().contains(&op["toolId"]));
    }
    let post = job.post(rev(&snapshot)).await;
    if !post["files"].as_array().unwrap().is_empty() {
        check_ngc(&post, "tool-limit", None).await;
    }
}

#[tokio::test]
async fn challenge_low_power() {
    let (job, snapshot) = bracket().await;
    let snapshot = job
        .settings(
            json!({"machine":{"powerKw":0.8,"rpmMin":6000,"rpmMax":24000}}),
            rev(&snapshot),
        )
        .await;
    assert_eq!(snapshot["settings"]["machine"]["powerKw"], 0.8);
    assert_eq!(snapshot["settings"]["machine"]["rpmMin"], 6000);
    assert_eq!(snapshot["settings"]["machine"]["rpmMax"], 24000);
    let post = job.post(rev(&snapshot)).await;
    check_ngc(&post, "low-hp", None).await;
}

#[tokio::test]
async fn challenge_oversize_stock() {
    let job = Job::sample("manifold").await;
    let initial = job.plan(1).await;
    let snapshot = job
        .settings(
            json!({"stock":{"mode":"offset","sides":5,"top":3,"bottom":0}}),
            rev(&initial),
        )
        .await;
    assert_eq!(snapshot["settings"]["stock"]["sides"], 5);
    assert_eq!(snapshot["settings"]["stock"]["top"], 3);
    let post = job.post(rev(&snapshot)).await;
    check_sample_ngc(
        &post,
        "manifold",
        "oversize-stock",
        Some("0,0,-43,110,80,0"),
    )
    .await;
    assert_posted_tool_inventory(&job, &post).await;
    let sheet = get(&job.path("/setup-sheet.json")).await;
    let setups = snapshot["setups"].as_array().unwrap();
    assert_eq!(setups.len(), 2);
    assert_eq!(setups[0]["stockSize"], json!([110., 80., 43.]));
    let flipped = &setups[1];
    assert_eq!(flipped["wcs"], "G55");
    assert!(
        flipped["touchOff"]
            .as_str()
            .unwrap()
            .starts_with("Z0 = the stock face now up")
    );
    let thickness = flipped["stockSize"][2].as_f64().unwrap();
    assert!((39.95..=40.25).contains(&thickness), "{flipped}");
    assert!(
        sheet["setups"][1]["hold"]
            .as_array()
            .unwrap()
            .iter()
            .any(|fact| {
                fact["label"] == "Stock on entry"
                    && fact["value"]
                        .as_str()
                        .is_some_and(|size| size.ends_with("40 mm") || size.ends_with("40.2 mm"))
            }),
        "{}",
        sheet["setups"][1]
    );
}

async fn assert_posted_tool_inventory(job: &Job, post: &Value) -> std::collections::BTreeSet<u32> {
    let sheet = get(&job.path("/setup-sheet.json")).await;
    let summary = response_bytes(
        request("GET", &job.path("/summary.txt"), "", Body::empty(), None).await,
        StatusCode::OK,
    )
    .await;
    let summary = String::from_utf8(summary).unwrap();
    let mut tool_numbers = std::collections::BTreeSet::new();
    let mut change_count = 0;
    for file in post["files"].as_array().unwrap() {
        let code = String::from_utf8(program(file).await).unwrap();
        for line in code.lines().filter(|line| !line.contains('(')) {
            for word in line.split_whitespace() {
                if let Some(register) = word.strip_prefix('H').and_then(|h| h.parse::<u32>().ok()) {
                    assert!(
                        summary
                            .split(|c: char| !c.is_alphanumeric())
                            .any(|text| text == format!("H{register}")),
                        "{word} missing from the setup sheet"
                    );
                }
                if let Some(number) = word.strip_prefix('T').and_then(|t| t.parse::<u32>().ok()) {
                    tool_numbers.insert(number);
                }
                change_count += usize::from(word == "M6");
            }
        }
    }
    assert!(!tool_numbers.is_empty());
    assert_eq!(post["toolNumbers"], json!(tool_numbers));
    assert_eq!(
        post["programTools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["number"].as_u64().unwrap() as u32)
            .collect::<std::collections::BTreeSet<_>>(),
        tool_numbers
    );
    let sheet_tools = sheet["tools"].as_array().unwrap();
    assert_eq!(sheet_tools.len(), tool_numbers.len());
    for number in &tool_numbers {
        assert!(
            sheet_tools
                .iter()
                .any(|tool| tool["tool"] == format!("T{number}"))
        );
    }
    assert_eq!(sheet["total_changes"], change_count);
    tool_numbers
}

#[tokio::test]
async fn challenge_holding_tabs() {
    let (job, snapshot) = bracket().await;
    let params =
        json!({"holdingTabs":true,"tabCount":4,"tabWidth":3,"tabHeight":1,"tabPlacement":"auto"});
    let edit = if let Some(op) = ops(&snapshot).find(|op| op["kind"] == "contour") {
        job.edit(
            "PATCH",
            &format!("/ops/{}", op["id"].as_str().unwrap()),
            json!({"params":params}),
            rev(&snapshot),
        )
        .await
    } else {
        job.edit(
            "POST",
            "/ops",
            json!({
                "kind":"contour", "setup":snapshot["setups"][0]["id"],
                "targets":{"filter":"allOuterTopEdges"}, "params":params
            }),
            rev(&snapshot),
        )
        .await
    };
    let id = edit["op"]["id"].as_str().unwrap();
    let snapshot = job.plan(rev(&edit)).await;
    let op = op_by_id(&snapshot, id);
    assert_params(op, &params);
    let post = job.post(rev(&snapshot)).await;
    if op["status"] == "generated" {
        check_ngc(&post, "tabs", None).await;
    } else {
        assert_eq!(post["export"]["eligible"], false);
    }
}

#[tokio::test]
async fn challenge_no_coolant_air_blast() {
    let (job, snapshot) = bracket().await;
    let snapshot = job.settings(json!({"coolant":"air"}), rev(&snapshot)).await;
    assert_eq!(snapshot["settings"]["coolant"], "air");
    let post = job.post(rev(&snapshot)).await;
    check_ngc(&post, "no-coolant", None).await;
}

#[tokio::test]
async fn imported_workholding_and_setup_offset_reach_the_post() {
    let (job, snapshot) = bracket().await;
    assert_eq!(snapshot["settings"]["chooseWorkholding"], true);
    let choice = job
        .edit(
            "PUT",
            "/workholding",
            json!({"mode":"vise","gripDepth":1.5}),
            rev(&snapshot),
        )
        .await;
    let snapshot = job.plan(rev(&choice)).await;
    assert_eq!(snapshot["settings"]["chooseWorkholding"], false);
    assert_eq!(snapshot["settings"]["wcs"], "G54");
    assert_eq!(snapshot["setups"][0]["fixtures"]["vise"]["gripDepth"], 1.5);
    let id = snapshot["setups"][0]["id"].as_str().unwrap();
    let route = format!("/setups/{id}");
    let edited = job
        .edit("PATCH", &route, json!({"workOffset":"G55"}), rev(&snapshot))
        .await;
    let snapshot = job.plan(rev(&edited)).await;
    let setup = &snapshot["setups"][0];
    assert_eq!(snapshot["settings"]["wcs"], "G54");
    assert_eq!(setup["wcs"], "G55");
    assert_eq!(setup["workOffsetOverride"], "G55");
    assert!(setup["frame"]["originModel"].is_array());
    let posted = job.post(rev(&snapshot)).await;
    let text = String::from_utf8(program(&posted["files"][0]).await).unwrap();
    assert!(text.lines().any(|line| {
        let mut words = line.split_ascii_whitespace();
        match words.next() {
            Some("G55") => true,
            Some(sequence) if sequence.starts_with('N') => words.next() == Some("G55"),
            _ => false,
        }
    }));
    assert!(text.contains(setup["touchOff"].as_str().unwrap()));
    let reset = job
        .edit("PATCH", &route, json!({"workOffset":null}), rev(&snapshot))
        .await;
    assert_eq!(reset["setup"]["wcs"], "G54");
    assert!(reset["setup"]["workOffsetOverride"].is_null());
}

#[tokio::test]
async fn roughing_accepts_a_corrected_stepdown_and_the_calculated_fix() {
    let (job, initial) = bracket().await;
    let roughing = ops(&initial).find(|op| op["kind"] == "rough3d").unwrap();
    let id = roughing["id"].as_str().unwrap();
    let path = format!("/ops/{id}");
    let invalid = json!({"toolId":"em10","params":{"stepdown":31.26}});
    let edit = job
        .edit("PATCH", &path, invalid.clone(), rev(&initial))
        .await;
    let blocked = job.plan(rev(&edit)).await;
    let op = op_by_id(&blocked, id);
    assert_eq!(op["params"]["stepdown"]["value"], 31.26);
    assert_eq!(op["params"]["stepdown"]["valid"], false);
    assert!(
        op["reason"].as_str().unwrap().contains("cutting length 30"),
        "{op}"
    );

    let edit = job
        .edit(
            "PATCH",
            &path,
            json!({"params":{"stepdown":2.3}}),
            rev(&blocked),
        )
        .await;
    let corrected = job.plan(rev(&edit)).await;
    let op = op_by_id(&corrected, id);
    assert_eq!(op["status"], "generated", "{op}");
    assert_eq!(op["params"]["stepdown"]["value"], 2.3);
    assert_eq!(op["params"]["stepdown"]["source"], "override");

    let edit = job.edit("PATCH", &path, invalid, rev(&corrected)).await;
    let blocked = job.plan(rev(&edit)).await;
    let fix = blocked["readiness"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|issue| issue["target"]["op"] == id && issue["target"]["field"] == "stepdown")
        .map(|issue| &issue["fix"])
        .unwrap();
    assert_eq!(fix["label"], "Use calculated stepdown");
    let edit = job
        .edit(
            "PATCH",
            &path,
            json!({"params":fix["patch"]["params"]}),
            rev(&blocked),
        )
        .await;
    let reset = job.plan(rev(&edit)).await;
    let op = op_by_id(&reset, id);
    assert_eq!(op["status"], "generated", "{op}");
    assert_eq!(op["params"]["stepdown"]["source"], "calc");
    assert_eq!(op["params"]["stepdown"]["valid"], true);
}

#[tokio::test]
async fn operations_insert_before_release_and_keep_edited_setup_order() {
    let (job, initial) = bracket().await;
    let setup = initial["setups"][0]["id"].as_str().unwrap();
    let profile = ops(&initial)
        .find(|op| op["kind"] == "contour")
        .expect("bracket outside profile");
    let profile_id = profile["id"].as_str().unwrap();
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({"setup":setup,"kind":"facing","enabled":false,"targets":{"filter":"allTopFaces"}}),
            rev(&initial),
        )
        .await;
    let first = added["op"]["id"].as_str().unwrap();
    let current = job.plan(rev(&added)).await;
    let order = |snapshot: &Value| {
        snapshot["setups"][0]["ops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|op| op["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let ids = order(&current);
    assert!(
        ids.windows(2).any(|pair| pair == [first, profile_id]),
        "{ids:?}"
    );

    let source = facing(&current)["id"].as_str().unwrap();
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({"setup":setup,"kind":"facing","enabled":false,"after":source,
                "targets":{"filter":"allTopFaces"}}),
            rev(&current),
        )
        .await;
    let second = added["op"]["id"].as_str().unwrap();
    let current = job.plan(rev(&added)).await;
    let mut ids = order(&current);
    assert!(
        ids.windows(2).any(|pair| pair == [source, second]),
        "{ids:?}"
    );

    ids.retain(|id| id != second);
    ids.push(second.into());
    let edited = job
        .edit(
            "POST",
            "/ops/reorder",
            json!({"setup":setup,"order":ids}),
            rev(&current),
        )
        .await;
    assert_eq!(order(&job.plan(rev(&edited)).await), ids);
}

#[tokio::test]
async fn finish_strategy_edits_keep_distinct_operation_names() {
    let job = Job::sample("mold").await;
    let initial = job.plan(1).await;
    let first = ops(&initial)
        .find(|op| op["kind"] == "parallel")
        .expect("mold parallel finish");
    let second = ops(&initial)
        .find(|op| op["kind"] == "waterline")
        .expect("mold waterline finish");
    assert_ne!(first["name"], second["name"]);
    let first_id = first["id"].as_str().unwrap();
    let second_id = second["id"].as_str().unwrap();
    let changed = job
        .edit(
            "PATCH",
            &format!("/ops/{first_id}"),
            json!({"params":{"finishStrategy":"waterline"}}),
            rev(&initial),
        )
        .await;
    let changed = job.plan(rev(&changed)).await;
    assert_eq!(op_by_id(&changed, first_id)["name"], first["name"]);
    assert_eq!(op_by_id(&changed, second_id)["name"], second["name"]);
    let changed = job
        .edit(
            "PATCH",
            &format!("/ops/{second_id}"),
            json!({"name":"Inspect steep faces","params":{"finishStrategy":"parallel"}}),
            rev(&changed),
        )
        .await;
    assert_eq!(changed["op"]["name"], "Inspect steep faces");
}

#[tokio::test]
async fn shortest_stickout_reports_reduction_and_honors_explicit_setting() {
    let (job, initial) = bracket().await;
    let op = ops(&initial)
        .find(|op| op["params"]["stickout"]["catalogValue"].is_number())
        .expect("the bracket has a cutter shortened for reach");
    let shorter = &op["params"]["stickout"];
    let authored = shorter["catalogValue"].as_f64().unwrap();
    assert_eq!(shorter["source"], "calc", "{shorter}");
    assert!(authored > shorter["value"].as_f64().unwrap(), "{shorter}");
    let id = op["id"].as_str().unwrap();
    let changed = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"stickout":authored}}),
            rev(&initial),
        )
        .await;
    let current = job.plan(rev(&changed)).await;
    let op = op_by_id(&current, id);
    assert_eq!(op["status"], "generated", "{op}");
    assert_eq!(op["params"]["stickout"]["value"], authored, "{op}");
    assert_eq!(op["params"]["stickout"]["source"], "override", "{op}");
    assert!(op["params"]["stickout"]["catalogValue"].is_null(), "{op}");
}

#[tokio::test]
async fn library_strategy_change_and_duplicate_bore_are_visible() {
    let (job, initial) = bracket().await;
    let current = job
        .settings(json!({"workholding":"none"}), rev(&initial))
        .await;
    let drill = ops(&current)
        .find(|op| {
            matches!(op["kind"].as_str(), Some("drill" | "peck"))
                && op["name"]
                    .as_str()
                    .is_some_and(|name| name.contains("Ø4.2"))
                && op["status"] == "generated"
        })
        .expect("bracket Ø4.2 drill group");
    let drill_id = drill["id"].as_str().unwrap();
    assert_eq!(drill["toolSource"], "auto");

    let tool_id = "long-reach-4";
    let added = job
        .edit(
            "PUT",
            &format!("/tools/{tool_id}"),
            json!({"copyFrom":"em6","name":"4 mm long-reach end mill","number":38,
                "diameter":4,"flute_length":30,"stickout":35}),
            rev(&current),
        )
        .await;
    let current = job.plan(rev(&added)).await;
    let bore = op_by_id(&current, drill_id);
    assert_eq!(bore["kind"], "bore", "{bore}");
    let note = bore["strategyChange"]
        .as_str()
        .expect("operation strategy note");
    assert!(
        note.contains("Switched from drill to helical boring") && note.contains("T38"),
        "{note}"
    );
    assert!(
        bore["calculationNotes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item == note)
    );

    let added = job
        .edit(
            "POST",
            "/ops",
            json!({"kind":"bore","setup":current["setups"][0]["id"],"after":drill_id,
                "targets":{"features":bore["targets"]["features"]},"toolId":tool_id}),
            rev(&current),
        )
        .await;
    let verified = job.verify(rev(&added)).await;
    let duplicate_id = &added["op"]["id"];
    let duplicate = verified["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|problem| problem["kind"] == "duplicateCut" && problem["op"] == *duplicate_id)
        .expect("duplicate bore warning");
    assert_eq!(duplicate["severity"], "warning");
    assert_eq!(duplicate["otherOperation"]["id"], drill_id);
    assert_eq!(duplicate["otherOperation"]["name"], bore["name"]);
    assert_eq!(duplicate["nearestOp"]["id"], *duplicate_id);
    assert_eq!(duplicate["nearestOp"]["name"], added["op"]["name"]);
}

#[tokio::test]
async fn manifold_adaptive_recalculates_depth_feed_and_cycle_time() {
    let job = Job::sample("manifold").await;
    let initial = job.plan(1).await;
    let baseline = ops(&initial).find(|op| op["kind"] == "rough3d").unwrap();
    let id = baseline["id"].as_str().unwrap();
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"strategy":"adaptive","radialEngagementPct":10}}),
            rev(&initial),
        )
        .await;
    let updated = job.plan(rev(&edit)).await;
    let adaptive = op_by_id(&updated, id);
    assert_eq!(adaptive["name"], baseline["name"], "{adaptive}");
    let tools = chipwise_cam::cutting::default_library();
    let tool = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == adaptive["toolId"])
        .unwrap();
    let diameter = tool["diameter"].as_f64().unwrap();
    let depth = adaptive["params"]["stepdown"]["value"].as_f64().unwrap();
    let width = adaptive["params"]["stepover"]["value"].as_f64().unwrap();
    assert_eq!(adaptive["status"], "generated", "{adaptive}");
    assert!(
        depth >= 1.5 * diameter && depth <= tool["flute_length"].as_f64().unwrap(),
        "{adaptive}"
    );
    assert!(width <= 0.1 * diameter, "{adaptive}");
    assert_ne!(
        adaptive["params"]["feed"]["value"],
        baseline["params"]["feed"]["value"]
    );
    let time = adaptive["time"].as_f64().unwrap();
    println!(
        "manifold adaptive: {depth:.2} mm axial, {width:.2} mm radial, {:.1} min",
        time / 60.
    );
    assert!(time > 0. && time < 120. * 60., "{adaptive}");
}

#[tokio::test]
async fn challenge_adaptive_engagement() {
    let (job, snapshot) = bracket().await;
    let snapshot = job
        .settings(
            json!({"prefs":{"pocketRoughing":"adaptive","maxEngagementPct":10}}),
            rev(&snapshot),
        )
        .await;
    assert_eq!(snapshot["settings"]["prefs"]["pocketRoughing"], "adaptive");
    assert_eq!(snapshot["settings"]["prefs"]["maxEngagementPct"], 10);
    let post = job.post(rev(&snapshot)).await;
    check_ngc(&post, "adaptive", None).await;
}

#[tokio::test]
async fn challenge_wcs_g55() {
    let (job, snapshot) = bracket().await;
    let snapshot = job
        .settings(
            json!({"wcs":"G55","origin":{"x":"min","y":"min","z":"stockTop"}}),
            rev(&snapshot),
        )
        .await;
    assert_eq!(snapshot["settings"]["wcs"], "G55");
    assert_eq!(snapshot["settings"]["origin"]["x"], "min");
    assert_eq!(snapshot["settings"]["origin"]["y"], "min");
    assert_eq!(snapshot["settings"]["origin"]["z"], "stockTop");
    let post = job.post(rev(&snapshot)).await;
    check_ngc(&post, "wcs-g55", None).await;
}

#[tokio::test]
async fn setup_sheet_and_program_name_the_checked_work_frame_and_operations() {
    let (job, snapshot) = bracket().await;
    let snapshot = job
        .settings(
            json!({
                "wcs":"G55", "origin":{"x":"min","y":"min","z":"stockTop"},
                "coolant":"mist"
            }),
            rev(&snapshot),
        )
        .await;
    let face = ops(&snapshot)
        .find(|operation| operation["kind"] == "facing")
        .expect("planned facing operation");
    let id = face["id"].as_str().unwrap();
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"name":"Level stock"}),
            rev(&snapshot),
        )
        .await;
    let post = job.post(rev(&edit)).await;
    let text = String::from_utf8(program(&post["files"][0]).await).unwrap();
    let touch_off = "Z0 = stock top, X0 Y0 = front-left corner of stock";
    for expected in [
        "(Work offset = G55)",
        touch_off,
        "(Stock = 124 x 84 x 27 mm)",
        "(Material = Aluminum 6061)",
        "(Coolant = mist - M7)",
    ] {
        assert!(text.contains(expected), "G-code missing {expected}");
    }
    let section = post["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|section| section["op"] == id)
        .unwrap();
    let line = section["startLine"].as_u64().unwrap() as usize;
    assert!(
        text.lines()
            .nth(line - 1)
            .is_some_and(|line| line.contains("(OP 1: Level stock - T") && line.contains("25 mm"))
    );
    assert!(!text.contains(id));

    let rendered = request(
        "GET",
        &job.path("/setup-sheet.txt"),
        "text/plain",
        Body::empty(),
        None,
    )
    .await;
    let sheet = String::from_utf8(response_bytes(rendered, StatusCode::OK).await).unwrap();
    for expected in [
        touch_off,
        "G55",
        "124 x 84 x 27 mm",
        "Aluminum (6061)",
        "Mist (M7)",
        "Level stock",
    ] {
        assert!(sheet.contains(expected), "setup sheet missing {expected}");
    }
}

#[tokio::test]
async fn authored_refusal_names_survive_every_diagnostic_surface() {
    let job = Job::sample("bracket").await;
    let snapshot = job.plan(1).await;
    let operation = ops(&snapshot)
        .find(|operation| operation["kind"] == "drill")
        .expect("bracket drill");
    let template = operation["id"].as_str().unwrap();
    let duplicate = job
        .edit("POST", &format!("/ops/{template}/duplicate"), json!({}), 1)
        .await;
    let id = duplicate["op"]["id"].as_str().unwrap();
    let display = "Finish floor Z-8";
    let cutter = "10 mm 3-flute flat end mill";
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"name":display, "toolId":"em10"}),
            rev(&duplicate),
        )
        .await;
    let revision = rev(&edit);
    let verified = job.verify(revision).await;
    let snapshot = job.plan(revision).await;
    let operation = op_by_id(&snapshot, id);
    assert_eq!(operation["status"], "refused");
    assert_eq!(operation["toolId"], "em10");
    assert_eq!(operation["toolDescription"], cutter);
    let readable = |message: &str| {
        assert!(message.contains(display), "{message}");
        assert!(message.contains(cutter), "{message}");
        assert!(
            !message.contains(id) && !message.contains("em10"),
            "{message}"
        );
    };
    readable(operation["reason"].as_str().unwrap());
    let scoped = |entry: &&Value| entry["target"]["op"] == id;
    let blockers = snapshot["readiness"]["blockers"].as_array().unwrap();
    let scoped_blockers: Vec<_> = blockers.iter().filter(scoped).collect();
    assert_eq!(scoped_blockers.len(), 1, "{scoped_blockers:?}");
    for blocker in scoped_blockers {
        readable(blocker["text"].as_str().unwrap());
    }
    let verification_problem = verified["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|problem| problem["op"] == id)
        .expect("refused operation finding");
    readable(verification_problem["text"].as_str().unwrap());

    let posted = job.post(revision).await;
    let reasons = posted["export"]["blockedReasons"].as_array().unwrap();
    assert!(
        reasons
            .iter()
            .filter_map(Value::as_str)
            .any(|text| text.contains(display) && text.contains(cutter))
    );
    assert!(
        reasons
            .iter()
            .filter_map(Value::as_str)
            .all(|text| !text.contains(id) && !text.contains("em10"))
    );

    let response = request(
        "GET",
        &job.path("/setup-sheet.txt"),
        "text/plain",
        Body::empty(),
        None,
    )
    .await;
    let sheet = String::from_utf8(response_bytes(response, StatusCode::OK).await).unwrap();
    let wrapped = sheet.split_whitespace().collect::<Vec<_>>().join(" ");
    readable(&wrapped);
}

#[tokio::test]
async fn overlapping_imports_are_accepted_and_each_job_finishes() {
    let (bracket, cube) = tokio::join!(Job::sample("bracket"), Job::cube());
    assert_ne!(bracket.id, cube.id);
    let (bracket_plan, cube_plan) = tokio::join!(bracket.plan(1), cube.plan(1));
    assert_eq!(bracket_plan["file"]["name"], "bracket.step");
    assert_eq!(cube_plan["file"]["name"], "test-cube.step");
}

#[tokio::test]
async fn bulk_cutting_edits_commit_once_for_tool_selection_and_material() {
    let (job, initial) = bracket().await;
    let face = facing(&initial);
    let face_id = face["id"].as_str().unwrap();
    let bore = ops(&initial).find(|op| op["kind"] == "bore").unwrap();
    let drill = ops(&initial).find(|op| op["kind"] == "drill").unwrap();
    let tool = bore["toolId"].as_str().unwrap();
    let tool_number = get("/api/tools")
        .await
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == tool)
        .unwrap()["number"]
        .as_u64()
        .unwrap();
    let using_tool = ops(&initial)
        .filter(|op| op["toolId"] == tool)
        .map(|op| op["id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert!(using_tool.len() > 1);
    assert_eq!(face["readouts"]["chipLoadUnit"], "mm/tooth");
    assert_eq!(drill["readouts"]["chipLoadUnit"], "mm/rev");
    assert!(face["readouts"]["surfaceSpeed"].as_f64().unwrap() > 0.);
    assert!(face["readouts"]["powerPct"].as_f64().unwrap() > 0.);
    let curved = &bore["readouts"]["arcFeed"];
    assert!(curved["center"][0].as_f64().is_some(), "{curved}");
    assert!(
        curved["innerEdge"].is_null() && curved["outerEdge"].is_null(),
        "{curved}"
    );

    let path = "/ops/bulk-feeds";
    let tool_patch = job
        .edit(
            "PATCH",
            path,
            json!({
                "scope":{"tool":format!("T{tool_number}")}, "field":"feed", "value":600
            }),
            rev(&initial),
        )
        .await;
    assert_eq!(rev(&tool_patch), rev(&initial) + 1);
    let snapshot = job.plan(rev(&tool_patch)).await;
    for id in using_tool {
        assert_eq!(op_by_id(&snapshot, id)["params"]["feed"]["value"], 600.);
        assert!(
            tool_patch["bulkEdit"]["applied"]
                .as_array()
                .unwrap()
                .contains(&json!(id))
        );
    }
    assert_eq!(facing(&snapshot)["params"]["feed"], face["params"]["feed"]);

    let drill_id = drill["id"].as_str().unwrap();
    let selected = job
        .edit(
            "PATCH",
            path,
            json!({
                "scope":{"ops":[face_id,drill_id]}, "field":"rpm", "value":4500
            }),
            rev(&snapshot),
        )
        .await;
    let snapshot = job.plan(rev(&selected)).await;
    for id in [face_id, drill_id] {
        assert_eq!(op_by_id(&snapshot, id)["params"]["rpm"]["value"], 4500.);
    }

    let surface = job
        .edit(
            "PATCH",
            path,
            json!({
                "scope":{"ops":[face_id]}, "field":"surfaceSpeed", "value":320
            }),
            rev(&snapshot),
        )
        .await;
    let snapshot = job.plan(rev(&surface)).await;
    assert!(
        (facing(&snapshot)["readouts"]["surfaceSpeed"]
            .as_f64()
            .unwrap()
            - 320.)
            .abs()
            < 0.1
    );

    let chip = job
        .edit(
            "PATCH",
            path,
            json!({
                "scope":{"ops":[face_id,drill_id]}, "field":"chipLoad", "value":0.06
            }),
            rev(&snapshot),
        )
        .await;
    assert_eq!(chip["bulkEdit"]["applied"], json!([face_id]));
    assert_eq!(chip["bulkEdit"]["skipped"][0]["id"], drill_id);
    let before_scale = job.plan(rev(&chip)).await;
    assert!(
        (facing(&before_scale)["readouts"]["chipLoad"]
            .as_f64()
            .unwrap()
            - 0.06)
            .abs()
            < 0.001
    );

    let material = job.edit("PATCH", path, json!({
        "scope":{"material":initial["settings"]["material"]}, "field":"scaleSpeeds", "value":90
    }), rev(&before_scale)).await;
    let snapshot = job.plan(rev(&material)).await;
    assert_eq!(facing(&snapshot)["params"]["rpm"]["valid"], true);
    for key in ["rpm", "feed", "plunge"] {
        let before = facing(&before_scale)["params"][key]["value"]
            .as_f64()
            .unwrap();
        let after = facing(&snapshot)["params"][key]["value"].as_f64().unwrap();
        assert!(
            (after - before * 0.9).abs() <= 1.,
            "{key}: {before} → {after}"
        );
    }

    let invalid = json_request(
        "PATCH",
        &job.path(path),
        json!({
            "scope":{"ops":[face_id,drill_id]}, "field":"feed", "value":1_000_000.
        }),
        Some(rev(&snapshot)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(
        invalid["error"]
            .as_str()
            .unwrap()
            .contains("No operations were edited.")
    );
    assert_eq!(rev(&get(&job.route).await), rev(&snapshot));
    let undone = json_request(
        "POST",
        "/api/undo",
        json!({"jobId":job.id}),
        Some(rev(&snapshot)),
        StatusCode::OK,
    )
    .await;
    let restored = job.plan(rev(&undone)).await;
    assert_eq!(facing(&restored)["params"], facing(&before_scale)["params"]);
}

#[tokio::test]
async fn unavailable_and_invalid_target_adds_leave_the_revision_intact() {
    let kinds = get("/api/operation-kinds").await;
    for id in ["rest", "restRough"] {
        let entry = kinds
            .as_array()
            .unwrap()
            .iter()
            .find(|kind| kind["id"] == id)
            .unwrap();
        assert_eq!(entry["available"], false);
        assert_eq!(
            entry["reason"],
            chipwise_cam::unavailable_operation_reason(id).unwrap()
        );
    }
    for id in ["pencil", "rest_finish"] {
        assert!(
            kinds
                .as_array()
                .unwrap()
                .iter()
                .any(|kind| { kind["id"] == id && kind["available"] == true }),
            "missing {id}: {kinds}"
        );
    }
    let profile = kinds
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == "contour")
        .unwrap();
    let fields = profile["editableParams"].as_array().unwrap();
    for key in [
        "leadInType",
        "leadInSize",
        "leadOutType",
        "leadOutSize",
        "profileStart",
        "breakthrough",
        "stickout",
    ] {
        assert!(fields.iter().any(|field| field == key), "{key}: {fields:?}");
    }
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = &initial["setups"][0]["id"];
    for body in [
        json!({"kind":"restRough","setup":setup}),
        json!({"kind":"flatFinish","setup":setup,"targets":{"faces":["face-9999"]}}),
    ] {
        json_request(
            "POST",
            &job.path("/ops"),
            body,
            Some(1),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    assert_eq!(rev(&get(&job.route).await), 1);
}
