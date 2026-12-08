use std::{sync::OnceLock, time::Duration};

use axum::{
    Router,
    body::to_bytes,
    http::{Request, header},
    response::Response,
};
pub(crate) use axum::{body::Body, http::StatusCode};
use chipwise_cam_server::router;
pub(crate) use serde_json::{Value, json};
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::{sleep, timeout};
use tower::ServiceExt;

pub(crate) const CUBE: &[u8] = include_bytes!("../../../../cam/fixtures/step-units/cube-mm.step");

pub(crate) static ACTIVE_JOBS: Semaphore = Semaphore::const_new(2);

// A sample can occupy the shared planner for much longer than a cube.
pub(crate) static ACTIVE_SAMPLES: Semaphore = Semaphore::const_new(1);

pub(crate) fn test_wait() -> Duration {
    std::env::var("CHIPWISE_CAM_TEST_WAIT_SECS")
        .ok()
        .and_then(|seconds| seconds.parse().ok())
        .filter(|&seconds| seconds > 0)
        .map_or(Duration::from_secs(300), Duration::from_secs)
}

pub(crate) fn app() -> &'static Router {
    static APP: OnceLock<Router> = OnceLock::new();
    APP.get_or_init(|| router(None).unwrap())
}

pub(crate) async fn request(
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

pub(crate) async fn response_bytes(response: Response, expected: StatusCode) -> Vec<u8> {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 128 * 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(status, expected, "{}", String::from_utf8_lossy(&bytes));
    bytes.to_vec()
}

pub(crate) async fn json_request(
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

pub(crate) async fn get(route: &str) -> Value {
    json_request("GET", route, Value::Null, None, StatusCode::OK).await
}

pub(crate) fn rev(job: &Value) -> u64 {
    job["rev"].as_u64().expect("numeric job revision")
}

/// The job file of a part the tests upload, `jobs/<part>.chipwise.json`
/// beside its STEP file. A new part's job is empty: tests that plan
/// toolpaths on a part author them in its job file.
pub(crate) fn job_file(name: &str) -> Option<String> {
    let part = match name.trim_end_matches(".step") {
        "test-cube" => "cube-mm",
        part => part,
    };
    let cam = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam");
    [
        "samples",
        "fixtures",
        "fixtures/coupons",
        "fixtures/step-units",
    ]
    .iter()
    .find_map(|dir| {
        std::fs::read_to_string(cam.join(format!("{dir}/jobs/{part}.chipwise.json"))).ok()
    })
}

/// The engine job of a part's job file.
pub(crate) fn engine_job(name: &str) -> chipwise_cam::Job {
    let file: Value = serde_json::from_str(&job_file(name).expect("a job file")).unwrap();
    serde_json::from_value(file["engine"].clone()).unwrap()
}

pub(crate) struct Job {
    pub(crate) id: String,
    pub(crate) route: String,
    _permit: SemaphorePermit<'static>,
    _sample_permit: Option<SemaphorePermit<'static>>,
}

impl Job {
    pub(crate) fn created(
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
            _permit: permit,
            _sample_permit: sample_permit,
        }
    }

    /// A sample part with its job file, `cam/samples/jobs/<name>.chipwise.json`.
    pub(crate) async fn sample(name: &str) -> Self {
        // Wait for the sample slot before reserving a slot in the shared job queue.
        let sample_permit = ACTIVE_SAMPLES.acquire().await.unwrap();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../cam/samples/{name}.step"));
        let step = std::fs::read(path).unwrap();
        let mut job = Self::upload_step(&format!("{name}.step"), &step).await;
        job._sample_permit = Some(sample_permit);
        job
    }

    pub(crate) async fn cube() -> Self {
        Self::cube_step(CUBE).await
    }

    pub(crate) async fn cube_step(step: &[u8]) -> Self {
        Self::upload_step("test-cube.step", step).await
    }

    /// Upload a STEP file with the job file checked in for that part, if any.
    pub(crate) async fn upload_step(name: &str, step: &[u8]) -> Self {
        use sha2::{Digest, Sha256};
        // The job file names the part it was saved with; open it as this upload.
        let saved = job_file(name).map(|saved| {
            let mut saved: Value = serde_json::from_str(&saved).unwrap();
            saved["engine"]["step"] = json!({
                "filename": name,
                "sha256": format!("{:x}", Sha256::digest(step)),
            });
            saved.to_string()
        });
        Self::upload(name, step, saved.as_deref()).await
    }

    /// Upload a STEP file, with a saved job file to open it with.
    pub(crate) async fn upload(name: &str, step: &[u8], saved: Option<&str>) -> Self {
        let permit = ACTIVE_JOBS.acquire().await.unwrap();
        let mut data = Vec::new();
        if let Some(saved) = saved {
            data.extend(format!(
                "--step-boundary\r\nContent-Disposition: form-data; name=\"saved\"\r\nContent-Type: application/json\r\n\r\n{saved}\r\n"
            ).bytes());
        }
        data.extend(format!(
            "--step-boundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: application/step\r\n\r\n"
        ).bytes());
        data.extend_from_slice(step);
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

    pub(crate) fn path(&self, tail: &str) -> String {
        format!("{}{tail}", self.route)
    }

    pub(crate) async fn plan(&self, revision: u64) -> Value {
        self.plan_within(revision, test_wait()).await
    }

    /// [Job::plan] with its own limit, for a job known to plan for minutes.
    pub(crate) async fn plan_within(&self, revision: u64, wait: Duration) -> Value {
        timeout(wait, async {
            loop {
                let job = get(&self.route).await;
                assert_eq!(job["jobId"], self.id);
                if rev(&job) >= revision
                    && job["planning"] == false
                    && job["readiness"]["state"] != "checking"
                    && (job["verification"]["current"] == true
                        || job["verification"]["error"].is_string()
                        || job["planRevision"].is_null()
                        || job["programEmpty"] == true)
                {
                    return job;
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("job plan completed")
    }

    pub(crate) async fn edit(&self, method: &str, tail: &str, value: Value, prior: u64) -> Value {
        let result =
            json_request(method, &self.path(tail), value, Some(prior), StatusCode::OK).await;
        assert_eq!(rev(&result), prior + 1, "mutation {method} {tail}");
        assert!(result["changed"].is_object(), "mutation {method} {tail}");
        result
    }

    pub(crate) async fn settings(&self, patch: Value, prior: u64) -> Value {
        let update = self.edit("PATCH", "/settings", patch, prior).await;
        assert!(update["job"].is_object());
        assert!(update["changed"]["opsRecalculated"].is_number());
        self.plan(rev(&update)).await
    }

    pub(crate) async fn verify(&self, revision: u64) -> Value {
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
}

pub(crate) fn ops(job: &Value) -> impl Iterator<Item = &Value> {
    job["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["ops"].as_array().unwrap())
}

pub(crate) fn assert_simulation_available(report: &Value) {
    assert!(report["deviationTolerance"].is_number(), "{report}");
    assert!(
        report["problems"]
            .as_array()
            .unwrap()
            .iter()
            .all(|problem| {
                // Every toolpath lowered: a setup stays viewable without one
                // that could not be, which is not what these tests accept.
                let code = problem["code"].as_str().unwrap_or_default();
                code != "replay.unavailable" && !code.starts_with("lower.")
            }),
        "{report}"
    );
}

pub(crate) fn assert_verification_passed(report: &Value) {
    assert_simulation_available(report);
    let blockers: Vec<_> = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["severity"] == "error" || problem["blocksPost"] == true)
        .collect();
    assert!(blockers.is_empty(), "{blockers:?}");
}

pub(crate) fn op_by_id<'a>(job: &'a Value, id: &str) -> &'a Value {
    ops(job)
        .find(|op| op["id"] == id)
        .expect("operation in snapshot")
}

pub(crate) fn facing(job: &Value) -> &Value {
    ops(job)
        .find(|op| op["kind"] == "facing")
        .expect("automatic facing operation")
}

pub(crate) fn assert_params(op: &Value, expected: &Value) {
    for (field, value) in expected.as_object().unwrap() {
        let param = &op["params"][field];
        assert_eq!(&param["value"], value, "parameter {field}");
        assert_eq!(param["source"], "override", "parameter {field}");
        assert!(param["valid"].is_boolean(), "parameter {field}");
    }
}

pub(crate) fn assert_floor_generated(op: &Value) {
    assert_eq!(op["status"], "generated", "{op}");
    let timing = &op["timeBreakdown"];
    let cutting = timing["cutting"].as_f64().unwrap();
    let ramps = timing["ramps"].as_f64().unwrap();
    eprintln!(
        "{}: {ramps:.2} s entries, {cutting:.2} s cutting, {:.2} s motion",
        op["toolId"],
        op["playbackTime"].as_f64().unwrap(),
    );
    assert!(cutting > 0.0, "{op}");
    if op["params"]["linking"]["value"] == "zigzag"
        || matches!(
            op["params"]["pattern"]["value"].as_str(),
            Some("offset" | "offset-outside-in")
        )
    {
        assert!(ramps < 0.75 * cutting, "{op}");
    }
}

pub(crate) async fn bracket() -> (Job, Value) {
    let job = Job::sample("bracket").await;
    let snapshot = job.plan(1).await;
    (job, snapshot)
}

pub(crate) fn assert_no_rubbing(job: &str, snapshot: &Value) {
    let notes: Vec<_> = snapshot["readiness"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|note| note["kind"] == "rubbing")
        .collect();
    assert!(notes.is_empty(), "{job}: {notes:?}");
}

/// Every feed move of a posted program runs with the spindle on at a
/// positive speed (#115).
#[allow(dead_code)] // tests/sample_parts.rs checks every sample's programs with it.
pub(crate) fn assert_spindle_on_for_every_cut(name: &str, program: &str) {
    let (mut on, mut speed, mut motion, mut cuts) = (false, 0.0, "G0", 0);
    for (number, line) in program.lines().enumerate() {
        let code = line.split(['(', ';']).next().unwrap_or("");
        let words: Vec<&str> = code.split_ascii_whitespace().collect();
        for word in &words {
            match *word {
                "M3" | "M03" | "M4" | "M04" => on = true,
                "M5" | "M05" | "M6" | "M06" => on = false,
                "G0" | "G00" => motion = "G0",
                "G1" | "G01" | "G2" | "G02" | "G3" | "G03" => motion = "G1",
                _ => {}
            }
            if let Some(s) = word.strip_prefix('S').and_then(|s| s.parse::<f64>().ok()) {
                speed = s;
            }
        }
        let moves = words
            .iter()
            .any(|word| matches!(word.as_bytes().first(), Some(b'X' | b'Y' | b'Z')));
        if moves && motion == "G1" {
            cuts += 1;
            assert!(
                on && speed > 0.0,
                "{name} line {}: feed move with the spindle off: {line}",
                number + 1
            );
        }
    }
    assert!(cuts > 0, "{name}: {program}");
}

/// A posted program must not pause in the cut or feed nowhere: no G4, G82 or
/// G89, every feed positive, no dwell word on a drilling cycle, and no feed
/// move that ends where it starts.
pub(crate) fn assert_program_never_dwells_or_feeds_nowhere(name: &str, program: &str) {
    let mut previous_tip = None;
    for line in program.lines() {
        let code = line.split('(').next().unwrap();
        let words = code.split_whitespace();
        assert!(
            words
                .clone()
                .all(|word| !matches!(word, "G4" | "G82" | "G89")),
            "{name}: {line}"
        );
        assert!(
            words
                .filter_map(|word| word.strip_prefix('F')?.parse::<f64>().ok())
                .all(|feed| feed > 0.0),
            "{name}: {line}"
        );
        if code
            .split_whitespace()
            .any(|word| matches!(word, "G81" | "G83"))
        {
            assert!(
                !code.split_whitespace().any(|word| word.starts_with('P')),
                "{name}: {line}"
            );
        }
        let motion = code
            .split_whitespace()
            .find(|word| matches!(*word, "G0" | "G1" | "G2" | "G3"));
        if let Some(motion) = motion {
            let tip = ['X', 'Y', 'Z'].map(|axis| {
                code.split_whitespace()
                    .find_map(|word| word.strip_prefix(axis)?.parse::<f64>().ok())
            });
            if let [Some(x), Some(y), Some(z)] = tip {
                if motion == "G1" {
                    assert_ne!(previous_tip, Some([x, y, z]), "{name}: {line}");
                }
                previous_tip = Some([x, y, z]);
            } else {
                previous_tip = None;
            }
        } else if code
            .split_whitespace()
            .any(|word| matches!(word, "M6" | "G28" | "G80" | "G81" | "G83"))
        {
            previous_tip = None;
        }
    }
}
