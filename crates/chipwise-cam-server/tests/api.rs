use std::{
    fs,
    process::Command,
    sync::OnceLock,
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
    response::Response,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chipwise_cam_server::router;
use chipwise_camcheck::benchmark::report_plan_budget;
use chipwise_gcode::{
    contract::{EventKind, MachineConfig},
    linuxcnc::interpret,
};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::{sleep, timeout};
use tower::ServiceExt;

const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");
const MANIFOLD: &[u8] = include_bytes!("../../../cam/samples/manifold.step");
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

#[tokio::test]
async fn fixed_index_suggestions_use_the_current_job_without_editing_it() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].as_str().unwrap();
    let route = job.path("/setups/suggest-indexes");
    let request = json!({"setup": setup, "tool": "bm3", "maxIndexes": 1});
    let report = json_request("POST", &route, request.clone(), Some(1), StatusCode::OK).await;
    assert_eq!(report["rev"], 1);
    assert_eq!(report["setup"], setup);
    assert_eq!(report["tool"], "bm3");
    let indexes = report["suggestions"].as_array().unwrap();
    assert_eq!(indexes.len(), 1);
    assert_eq!(indexes[0]["index"]["axis"], json!([0.0, 0.0, 1.0]));
    assert!(report["coveredAreaMm2"].as_f64().unwrap() > 0.0);
    assert!(report["uncoveredAreaMm2"].as_f64().unwrap() > 0.0);
    assert_eq!(job.plan(1).await["history"], initial["history"]);
    json_request("POST", &route, request, Some(0), StatusCode::CONFLICT).await;
    json_request(
        "POST",
        &route,
        json!({"setup": setup, "tool": "outside-catalog"}),
        Some(1),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    json_request(
        "POST",
        &route,
        json!({"setup": setup, "tool": "bm3", "faces": [u32::MAX]}),
        Some(1),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
}

#[tokio::test]
async fn edit_response_publishes_plan_and_verification_tracks_each_revision() {
    // The shared router can reuse the usual cube's path across API tests.
    let mut step = CUBE.to_vec();
    step.push(b'\n');
    let job = Job::cube_step(&step).await;
    job.verify(1).await;
    let initial = job.plan(1).await;
    assert_eq!(initial["planRevision"], 1);
    let op = facing(&initial);
    assert_eq!(op["planning"]["source"], "planned");
    assert!(op["planning"]["timeMs"].as_f64().unwrap() > 0.0);
    let operation_id = op["id"].as_str().unwrap();
    let path = format!("/ops/{operation_id}");
    let renamed = job
        .edit("PATCH", &path, json!({"name":"Face the bracket"}), 1)
        .await;
    assert_eq!(renamed["job"]["planRevision"], 1);
    assert_eq!(
        facing(&renamed["job"])["planning"],
        json!({"source":"reused","timeMs":0.0})
    );
    assert_eq!(renamed["op"]["name"], "Face the bracket");
    assert_eq!(renamed["job"]["verification"]["current"], false);
    assert_eq!(job.verify(2).await["rev"], 2);
    let playback = json_request(
        "GET",
        &job.path("/sim?rev=2&resolution=32"),
        Value::Null,
        None,
        StatusCode::OK,
    )
    .await;
    let playback_op = playback["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == operation_id)
        .unwrap();
    assert_eq!(playback_op["name"], "Face the bracket");
    // A late display request must still match the job snapshot, even on a reused plan.
    for resource in ["mesh", "features", "toolpaths"] {
        let stale = json_request(
            "GET",
            &job.path(&format!("/{resource}?rev=1")),
            Value::Null,
            None,
            StatusCode::CONFLICT,
        )
        .await;
        assert_eq!(stale["details"]["rev"], 2);
        let current = request(
            "GET",
            &job.path(&format!("/{resource}?rev=2")),
            "",
            "",
            None,
        )
        .await;
        assert_eq!(current.status(), StatusCode::OK);
    }

    let feed = op["params"]["feed"]["value"].as_f64().unwrap() * 0.9;
    let changed = job
        .edit("PATCH", &path, json!({"params":{"feed":feed}}), 2)
        .await;
    assert_eq!(changed["job"]["planRevision"], 3);
    assert_eq!(facing(&changed["job"])["planning"]["source"], "planned");
    assert_eq!(changed["op"]["params"]["feed"]["source"], "override");
    assert_eq!(changed["job"]["verification"]["current"], false);
    assert_eq!(job.verify(3).await["rev"], 3);
}

#[tokio::test]
async fn edits_answered_before_their_plan_can_follow_each_other() {
    let mut step = CUBE.to_vec();
    step.extend_from_slice(b"\n\n\n");
    let job = Job::cube_step(&step).await;
    let initial = job.plan(1).await;
    let op = facing(&initial);
    let path = job.path(&format!("/ops/{}", op["id"].as_str().unwrap()));
    let edit = |params: Value, rev: u64| {
        let request = Request::builder()
            .method("PATCH")
            .uri(&path)
            .header(header::HOST, "127.0.0.1:8737")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::IF_MATCH, rev.to_string())
            .header("Prefer", "respond-async")
            .body(Body::from(json!({"params":params}).to_string()))
            .unwrap();
        async move {
            let response = app().clone().oneshot(request).await.unwrap();
            let bytes = response_bytes(response, StatusCode::OK).await;
            serde_json::from_slice::<Value>(&bytes).unwrap()
        }
    };
    let feed = op["params"]["feed"]["value"].as_f64().unwrap() as u64 - 100;
    let first = edit(json!({"feed":feed}), 1).await;
    assert_eq!(first["job"]["planning"], true);
    assert_eq!(first["job"]["planRevision"], Value::Null);
    assert_eq!(first["changed"], Value::Null);
    assert_eq!(first["op"]["params"]["feed"]["value"], feed);
    // The replaced plan stays readable until the new one arrives.
    assert_eq!(first["op"]["time"], op["time"]);
    assert_eq!(first["op"]["planning"], Value::Null);
    let second = edit(json!({"speed":4321}), 2).await;
    assert_eq!(rev(&second), 3);
    let planned = job.plan(3).await;
    assert_eq!(planned["planRevision"], 3);
    assert_eq!(facing(&planned)["params"]["feed"]["value"], feed);
    assert_eq!(facing(&planned)["params"]["speed"]["value"], 4321);
}

#[tokio::test]
async fn facing_one_way_climb_preserves_material_side_and_retracts_between_rows() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let id = facing(&initial)["id"].as_str().unwrap();
    let update = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"linking":"oneWay","cutDirection":"climb","stepover":5}}),
            1,
        )
        .await;
    let planned = job.plan(rev(&update)).await;
    let op = op_by_id(&planned, id);
    assert_eq!(op["status"], "generated", "{op}");
    assert_eq!(op["params"]["pattern"]["value"], "zigzag");
    assert_params(op, &json!({"linking":"oneWay","cutDirection":"climb"}));

    let paths = get(&job.path("/toolpaths")).await;
    let path = paths["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|path| path["id"] == id)
        .unwrap();
    let segments = STANDARD.decode(path["segments"].as_str().unwrap()).unwrap();
    let mut previous_y = None;
    let mut retracted = false;
    let mut repositioned = false;
    let mut rows = 0;
    for (kind, segment) in path["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .zip(segments.chunks_exact(24))
    {
        let [x, y, z, next_x, next_y, next_z]: [f32; 6] = std::array::from_fn(|i| {
            f32::from_le_bytes(segment[i * 4..i * 4 + 4].try_into().unwrap())
        });
        if kind == "cut" {
            assert!(next_x < x && next_y == y && next_z == z);
            if let Some(previous_y) = previous_y {
                // Rows advance toward +Y, putting remaining stock to the right
                // of the -X cut for the clockwise spindle.
                assert!(y > previous_y && retracted && repositioned);
            }
            previous_y = Some(y);
            retracted = false;
            repositioned = false;
            rows += 1;
        } else if next_z > z && x == next_x && y == next_y {
            retracted = true;
        } else if retracted && next_z == z && next_x > x {
            repositioned = true;
        }
    }
    assert!(rows >= 3);
}

struct Job {
    id: String,
    route: String,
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
        Self::cube_step(CUBE).await
    }

    async fn cube_step(step: &[u8]) -> Self {
        Self::upload_step("test-cube.step", step).await
    }

    async fn upload_step(name: &str, step: &[u8]) -> Self {
        let permit = ACTIVE_JOBS.acquire().await.unwrap();
        let mut data = format!(
            "--step-boundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: application/step\r\n\r\n"
        )
        .into_bytes();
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
}

fn ops(job: &Value) -> impl Iterator<Item = &Value> {
    job["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["ops"].as_array().unwrap())
}

fn assert_simulation_available(report: &Value) {
    assert!(report["deviationTolerance"].is_number(), "{report}");
    assert!(
        report["problems"]
            .as_array()
            .unwrap()
            .iter()
            .all(|problem| {
                !problem["text"]
                    .as_str()
                    .is_some_and(|text| text.starts_with("Simulation unavailable:"))
            }),
        "{report}"
    );
}

fn assert_verification_passed(report: &Value) {
    assert_simulation_available(report);
    let blockers: Vec<_> = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["severity"] == "error" || problem["blocksPost"] == true)
        .collect();
    assert!(blockers.is_empty(), "{blockers:?}");
}

fn assert_default_holes_generated(snapshot: &Value) {
    for op in ops(snapshot).filter(|op| {
        matches!(
            op["kind"].as_str(),
            Some(
                "spot"
                    | "drill"
                    | "peck"
                    | "reaming"
                    | "bore"
                    | "counterbore"
                    | "tap"
                    | "threadMill"
            )
        )
    }) {
        if op["enabled"] == false {
            // A refused suggestion also appears disabled. Require evidence
            // that preceding operations already machined these holes.
            let notes = op["readouts"]["holeNotes"].as_array();
            assert!(
                notes.is_some_and(|notes| !notes.is_empty()
                    && notes.iter().all(|note| note["kind"] == "already_cleared")),
                "{op}"
            );
            assert_eq!(op["status"], "disabled", "{op}");
        } else {
            assert_eq!(op["status"], "generated", "{op}");
        }
    }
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

fn assert_floor_generated(op: &Value) {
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

async fn bracket() -> (Job, Value) {
    let job = Job::sample("bracket").await;
    let snapshot = job.plan(1).await;
    (job, snapshot)
}

#[tokio::test]
async fn operations_the_user_disables_are_not_reported_as_switched_off() {
    // Floor finishing now plans on the cube, so take the first default job
    // whose planner still switches off one of its suggestions.
    let mut found = None;
    for sample in ["bracket", "manifold", "mold"] {
        let job = Job::sample(sample).await;
        let initial = job.plan(1).await;
        if ops(&initial).any(|op| op["switchedOff"].is_string()) {
            found = Some((job, initial));
            break;
        }
    }
    let (job, initial) = found.expect("a default job with a suggestion the planner switched off");
    let off = ops(&initial)
        .find(|op| op["switchedOff"].is_string())
        .unwrap();
    let id = off["id"].as_str().unwrap();
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"enabled": false}),
            rev(&initial),
        )
        .await;
    let after = job.plan(rev(&edit)).await;
    assert_eq!(op_by_id(&after, id)["enabled"], false);
    assert!(op_by_id(&after, id)["switchedOff"].is_null());
    for op in ops(&initial).filter(|op| op["id"] != id) {
        let id = op["id"].as_str().unwrap();
        assert_eq!(op_by_id(&after, id)["switchedOff"], op["switchedOff"]);
    }
}

fn assert_no_rubbing(job: &str, snapshot: &Value) {
    let notes: Vec<_> = snapshot["readiness"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|note| note["kind"] == "rubbing")
        .collect();
    assert!(notes.is_empty(), "{job}: {notes:?}");
}

#[tokio::test]
async fn default_sample_jobs_generate_every_enabled_operation() {
    for (name, expected_thread) in [
        ("bracket", Some(("M5×0.8", 0.8))),
        ("manifold", Some(("M8×1.25", 1.25))),
        ("mold", None),
    ] {
        let job = Job::sample(name).await;
        let snapshot = job.plan(1).await;
        assert_no_rubbing(name, &snapshot);
        assert_eq!(snapshot["programEmpty"], false, "{name}");
        assert_default_holes_generated(&snapshot);
        let enabled: Vec<_> = ops(&snapshot).filter(|op| op["enabled"] == true).collect();
        assert!(!enabled.is_empty(), "{name}");
        for op in &enabled {
            assert_eq!(op["status"], "generated", "{name}: {op}");
        }
        for op in ops(&snapshot).filter(|op| op["enabled"] == false) {
            assert_eq!(op["status"], "disabled", "{name}: {op}");
        }
        let off: Vec<_> = ops(&snapshot).filter(|op| op["enabled"] == false).collect();
        assert!(!off.is_empty(), "{name}");
        for op in &off {
            let reason = op["switchedOff"].as_str().unwrap_or_default();
            assert!(!reason.is_empty(), "{name}: {op}");
            assert!(!reason.contains(op["name"].as_str().unwrap()), "{reason}");
        }
        let notes: Vec<_> = snapshot["readiness"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|note| note["kind"] == "switchedOff")
            .collect();
        assert_eq!(notes.len(), 1, "{name}");
        assert_eq!(notes[0]["severity"], "warning");
        assert_eq!(notes[0]["targets"].as_array().unwrap().len(), off.len());
        let text = notes[0]["text"].as_str().unwrap();
        for op in &off {
            assert!(text.contains(op["name"].as_str().unwrap()), "{text}");
        }
        let spots: Vec<_> = enabled.iter().filter(|op| op["kind"] == "spot").collect();
        assert_eq!(!spots.is_empty(), expected_thread.is_some(), "{name}");
        if name == "bracket" {
            assert!(spots.iter().any(|op| op["toolId"] == "spot-long"), "{name}");
            for tool in ["drill6", "drill9"] {
                assert!(
                    enabled.iter().any(|op| op["toolId"] == tool),
                    "{name}: {tool}"
                );
            }
            let drill = enabled
                .iter()
                .find(|op| op["toolId"] == "drill4.2")
                .expect("bracket Ø4.2 blind drill");
            assert!(drill["zMin"].as_f64().is_some_and(|z| z < 0.), "{drill}");
        }
        let threads: Vec<_> = enabled
            .into_iter()
            .filter(|op| matches!(op["kind"].as_str(), Some("tap" | "threadMill")))
            .collect();
        if let Some((designation, pitch)) = expected_thread {
            assert_eq!(threads.len(), 1, "{name}: {threads:?}");
            let thread = threads[0];
            assert_eq!(thread["kind"], "threadMill", "{name}");
            assert_eq!(thread["params"]["rigidTap"]["value"], false, "{name}");
            assert_eq!(thread["params"]["thread"]["value"], designation, "{name}");
            assert_eq!(thread["params"]["pitch"]["value"], pitch, "{name}");
            assert!(
                snapshot["toolLibrary"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|tool| tool["id"] == thread["toolId"] && tool["kind"] == "threadMill"),
                "{name}: {thread}"
            );
        } else {
            assert!(threads.is_empty(), "{name}: {threads:?}");
        }
        let verification = job.verify(1).await;
        if expected_thread.is_some() {
            assert_verification_passed(&verification);
        } else {
            assert_simulation_available(&verification);
        }
    }
}

#[tokio::test]
async fn multipart_jobs_generate_holes_and_report_authored_breakthrough_obstructions() {
    for (filename, bytes) in [("bracket.step", BRACKET), ("manifold.step", MANIFOLD)] {
        let job = Job::upload_step(filename, bytes).await;
        let snapshot = job.plan(1).await;
        assert_default_holes_generated(&snapshot);
        assert_verification_passed(&job.verify(1).await);
        if filename != "bracket.step" {
            continue;
        }

        let setup = &snapshot["setups"][0];
        assert_eq!(setup["parallels"], true);
        let stock_bottom = setup["stockBounds"]["min"][2].as_f64().unwrap();
        let gap = setup["fixtures"]["vise"]["underStockClearance"]
            .as_f64()
            .unwrap();
        let parallels = setup["fixtures"]["items"].as_array().unwrap();
        assert_eq!(parallels.len(), 2, "{parallels:?}");
        for parallel in parallels {
            assert_eq!(parallel["zMax"], stock_bottom, "{parallel}");
            assert_eq!(parallel["zMin"], stock_bottom - gap, "{parallel}");
        }
        let drills: Vec<_> = ["drill6", "drill9"]
            .into_iter()
            .map(|tool| {
                let op = ops(&snapshot).find(|op| op["toolId"] == tool).expect(tool);
                assert_eq!(op["status"], "generated", "{op}");
                let tip = op["zMin"].as_f64().unwrap();
                assert!(stock_bottom - gap < tip && tip < stock_bottom, "{op}");
                op["id"].as_str().unwrap()
            })
            .collect();

        let edit = job
            .edit(
                "PUT",
                "/fixtures",
                json!({
                    "vise":{"underStockClearance":0.0}, "items":[]
                }),
                rev(&snapshot),
            )
            .await;
        let blocked = job.plan(rev(&edit)).await;
        let fixtures = &blocked["setups"][0]["fixtures"];
        assert_eq!(fixtures["vise"]["underStockClearance"], 0.0);
        assert_eq!(fixtures["items"], json!([]));
        for id in &drills {
            let op = op_by_id(&blocked, id);
            assert_eq!(op["status"], "refused", "{op}");
            assert_eq!(op["refusal"]["code"], "breakthrough_fixture", "{op}");
            let actions = op["refusal"]["actions"].as_array().unwrap();
            assert!(
                actions
                    .iter()
                    .any(|action| action["field"] == "underStockClearance"
                        && action["label"]
                            .as_str()
                            .unwrap()
                            .starts_with("Raise on parallels by ")),
                "{actions:?}"
            );
        }
        let limit = op_by_id(&blocked, drills[0])["refusal"]["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|action| action.get("patch"))
            .expect("depth limit action");
        let edit = job
            .edit(
                "PATCH",
                &format!("/ops/{}", drills[0]),
                limit.clone(),
                rev(&blocked),
            )
            .await;
        let limited = job.plan(rev(&edit)).await;
        let drill = op_by_id(&limited, drills[0]);
        assert_eq!(drill["status"], "generated", "{drill}");
        assert!(drill["zMin"].as_f64().unwrap() > stock_bottom, "{drill}");
        assert_eq!(op_by_id(&limited, drills[1])["status"], "refused");
    }
}

#[tokio::test]
async fn manifold_verifies_with_top_roughing_enabled() {
    let job = Job::sample("manifold").await;
    let initial = job.plan(1).await;
    let top = initial["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["side"] == "top")
        .expect("top setup");
    let roughing = top["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == "rough3d")
        .expect("top roughing suggestion");
    let id = roughing["id"].as_str().unwrap().to_owned();
    let setup_id = top["id"].as_str().unwrap().to_owned();
    let snapshot = if roughing["enabled"] == true {
        initial
    } else {
        let enabled = job
            .edit(
                "PATCH",
                &format!("/ops/{id}"),
                json!({"enabled": true}),
                rev(&initial),
            )
            .await;
        job.plan(rev(&enabled)).await
    };
    let revision = rev(&snapshot);
    let roughing = op_by_id(&snapshot, &id);
    assert_eq!(roughing["enabled"], true, "{roughing}");
    assert_eq!(roughing["status"], "generated", "{roughing}");
    assert_simulation_available(&job.verify(revision).await);

    let top = snapshot["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["id"] == setup_id)
        .expect("top setup with roughing enabled");
    let spots: Vec<_> = top["ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|op| op["kind"] == "spot" && op["enabled"] == true)
        .map(|op| op["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(spots.len(), 2, "{spots:?}");
    let long = spots
        .iter()
        .find(|id| op_by_id(&snapshot, id)["toolId"] == "spot-long")
        .expect("top spot operation initially using the long cutter");
    assert!(
        spots
            .iter()
            .any(|id| op_by_id(&snapshot, id)["toolId"] == "spot1")
    );
    let started = Instant::now();
    let edited = job
        .edit(
            "PATCH",
            &format!("/ops/{long}"),
            json!({"toolId": "spot1"}),
            revision,
        )
        .await;
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.;
    let revision = rev(&edited);
    let updated = job.plan(revision).await;
    let replanned: Vec<_> = ops(&updated)
        .filter(|op| op["planning"]["source"] == "planned")
        .map(|op| op["id"].as_str().unwrap())
        .collect();
    assert_eq!(replanned.len(), spots.len(), "replanned {replanned:?}");
    for id in &spots {
        assert!(
            replanned.contains(&id.as_str()),
            "{id}: replanned {replanned:?}"
        );
    }
    for side in ["top", "bottom"] {
        let setup = snapshot["setups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|setup| setup["side"] == side)
            .unwrap_or_else(|| panic!("missing Manifold {side} setup"));
        let mut reused = 0;
        for op in setup["ops"].as_array().unwrap() {
            let id = op["id"].as_str().unwrap();
            if op["status"] == "generated" && !spots.iter().any(|spot| spot == id) {
                let updated_op = op_by_id(&updated, id);
                assert_eq!(updated_op["status"], "generated", "{updated_op}");
                assert_eq!(updated_op["planning"]["source"], "reused", "{updated_op}");
                reused += 1;
            }
        }
        assert!(reused > 0, "Manifold {side} setup needs a reusable path");
        eprintln!("Manifold {side} setup reused {reused} paths");
    }
    let stickouts: Vec<_> = spots
        .iter()
        .map(|id| {
            let spot = op_by_id(&updated, id);
            assert_eq!(spot["status"], "generated", "{spot}");
            assert_eq!(spot["toolId"], "spot1", "{spot}");
            spot["params"]["stickout"]["value"].as_f64().unwrap()
        })
        .collect();
    assert_eq!(stickouts[0], stickouts[1], "{stickouts:?}");
    report_plan_budget("Manifold shared spot tool edit", elapsed_ms, 25_000.);
    assert_simulation_available(&job.verify(revision).await);
}

#[tokio::test]
async fn default_bracket_flip_posts_and_replays_both_setups() {
    assert_default_flip(Job::sample("bracket").await, "Bracket").await;
}

#[tokio::test]
async fn default_bracket_and_manifold_setup_sheet_heights_match_posted_moves() {
    for sample in ["bracket", "manifold"] {
        let job = Job::sample(sample).await;
        job.plan(1).await;
        job.verify(1).await;
        let post = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
        let post_key = post["postKey"].as_str().unwrap();
        let sheet = get(&job.path(&format!("/setup-sheet.json?post={post_key}"))).await;
        let text_response = request(
            "GET",
            &job.path(&format!("/setup-sheet.txt?post={post_key}")),
            "",
            "",
            None,
        )
        .await;
        let text = String::from_utf8(response_bytes(text_response, StatusCode::OK).await).unwrap();
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let files = post["files"].as_array().unwrap();
        let setups = sheet["setups"].as_array().unwrap();
        assert_eq!(files.len(), 2, "{sample}: {}", post["checks"]);
        assert_eq!(setups.len(), 2, "{sample}");
        for (setup, wcs) in setups.iter().zip(["G54", "G55"]) {
            assert_eq!(setup["wcs"], wcs, "{sample}");
            let file = files
                .iter()
                .find(|file| file["name"] == setup["file"])
                .unwrap();
            let response = request("GET", file["url"].as_str().unwrap(), "", "", None).await;
            let nc = String::from_utf8(response_bytes(response, StatusCode::OK).await).unwrap();
            assert_posted_sheet_heights(&nc, setup, &text, &format!("{sample} {wcs}"));
        }
    }
}

fn assert_posted_sheet_heights(nc: &str, setup: &Value, text: &str, label: &str) {
    const EPSILON: f64 = 1e-8;
    let lines: Vec<_> = nc.lines().collect();
    let program = interpret(nc, &MachineConfig::default());
    assert!(program.program_ended, "{label}: {:?}", program.diagnostics);
    assert!(
        program
            .segments
            .iter()
            .all(|move_| move_.work_offset == setup["wcs"]),
        "{label}: posted moves must use the setup work offset"
    );
    let changes: Vec<_> = program
        .events
        .iter()
        .filter(|event| event.kind == EventKind::ToolChange)
        .collect();
    let mut prior_end = 0;
    let mut matched_changes = 0;
    let mut checked_facing = false;
    let mut checked_cycle = false;
    for op in setup["ops"].as_array().unwrap() {
        let retract = op["retract_z_mm"].as_f64();
        let Some((start, end)) = op["lines"].as_str().unwrap().split_once('–') else {
            assert!(op["safe_z_after_tool_change_mm"].is_null());
            assert!(op["clearance_z_mm"].is_null());
            assert!(retract.is_none());
            continue;
        };
        let (start, end): (usize, usize) = (start.parse().unwrap(), end.parse().unwrap());
        let change = changes
            .iter()
            .find(|event| (prior_end + 1..=end).contains(&event.line));
        let safe_z = change.map(|event| {
            matched_changes += 1;
            // M6 can change the current XY. The program establishes Z in its
            // own block before commanding its first lateral move.
            let (lift, height) = lines[event.line..end]
                .iter()
                .enumerate()
                .find_map(|(offset, line)| {
                    line.strip_prefix("G0 Z")
                        .and_then(|z| z.parse::<f64>().ok())
                        .map(|z| (event.line + offset + 1, z))
                })
                .expect("work Z block after M6");
            assert!(lines[lift].starts_with("G0 X") && !lines[lift].contains('Z'));
            assert!(lift + 1 < start, "{label}: {op}");
            assert!(
                program.segments.iter().all(|segment| {
                    segment.line <= event.line || segment.line >= lift || segment.is_dwell()
                }),
                "{label}: motion before post-M6 work Z positioning"
            );
            height
        });

        let motions = || {
            program
                .segments
                .iter()
                .filter(|move_| (start..=end).contains(&move_.line))
        };
        if matches!(
            op["name"].as_str(),
            Some("Mill 6 mm slot" | "Mill 12 mm slot")
        ) {
            for motion in motions() {
                let mode = program
                    .events
                    .iter()
                    .rev()
                    .find(|event| event.kind == EventKind::PathControl && event.line <= motion.line)
                    .expect("posted slot path control");
                if motion.is_rapid()
                    || motion.arc.is_some()
                    || (motion.end_work[2] - motion.start_work[2]).abs() > EPSILON
                {
                    assert_eq!(
                        mode.code.as_deref(),
                        Some("G61"),
                        "{label}: line {}",
                        motion.line
                    );
                } else if mode.code.as_deref() == Some("G64") {
                    assert!(
                        mode.path_tolerance_mm
                            .is_some_and(|p| p > 0.0 && p <= 0.005)
                    );
                    assert_eq!(mode.naive_cam_tolerance_mm, Some(0.0));
                }
            }
        }
        let clearance = motions()
            .filter(|move_| {
                move_.is_rapid()
                    && move_.start_work[..2] != move_.end_work[..2]
                    && (move_.start_work[2] - move_.end_work[2]).abs() < EPSILON
            })
            .map(|move_| move_.end_work[2])
            .reduce(f64::max);
        let upward = || motions().filter(|move_| move_.end_work[2] - move_.start_work[2] > EPSILON);
        if let Some(retract_z) = retract {
            assert!(
                upward().any(|move_| (move_.end_work[2] - retract_z).abs() < EPSILON),
                "{label}: No posted retract reaches Z{retract_z} for {op}",
            );
        }
        let expected_retract = if op["name"] == "Face stock" {
            // The final facing move withdraws from the work at feed.
            let end_move = upward().find(|move_| move_.line == end).unwrap();
            checked_facing = true;
            Some(end_move.end_work[2])
        } else if let Some(cycle_return) = upward()
            .filter(|move_| matches!(move_.cycle.as_deref(), Some("G81" | "G83")))
            .map(|move_| move_.end_work[2])
            .reduce(f64::max)
            .filter(|_| safe_z.is_some())
        {
            // A canned drill cycle started after M6 has no intervening
            // same-tool retract from a prior operation to compare against.
            checked_cycle = true;
            Some(cycle_return)
        } else {
            retract
        };

        for (field, heading, expected) in [
            (
                "safe_z_after_tool_change_mm",
                "Safe Z after tool change",
                safe_z,
            ),
            ("clearance_z_mm", "Highest clearance Z", clearance),
            ("retract_z_mm", "Highest retract Z", expected_retract),
        ] {
            let reported = op[field].as_f64();
            assert!(
                match (reported, expected) {
                    (Some(actual), Some(expected)) => (actual - expected).abs() < EPSILON,
                    _ => reported == expected,
                },
                "{label}: {field} should be {expected:?} for {op}",
            );
            if let Some(z) = reported {
                assert!(
                    text.contains(&format!("{heading} {z} mm")),
                    "{label}: {heading} {z}"
                );
            }
        }
        prior_end = end;
    }
    assert!(
        !changes.is_empty() && matched_changes == changes.len(),
        "{label}"
    );
    assert!(checked_facing, "{label}: expected a facing retract");
    if setup["wcs"] == "G54" {
        assert!(checked_cycle, "{label}: expected a canned drill retract");
    }
}

#[tokio::test]
async fn default_mold_flip_warns_about_an_unstable_seat_and_posts_g54() {
    let job = Job::sample("mold").await;
    let plan = job.plan(1).await;
    assert_eq!(plan["setups"].as_array().unwrap().len(), 1);
    assert_eq!(plan["setups"][0]["wcs"], "G54");
    let refusal = plan["readiness"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|note| note["kind"] == "flip_workholding_refused")
        .expect("Mold should identify the automatic flip workholding failure");
    let diagnostic = &refusal["diagnostic"];
    assert_eq!(diagnostic["code"], "flip_no_stable_seat");
    assert_eq!(diagnostic["setup"], "bottom");
    assert_eq!(diagnostic["grip_available_mm"], 6.0);
    assert_eq!(diagnostic["fixture"], "Flip parallels");
    assert_eq!(diagnostic["face_ids"], json!([9, 11, 12, 24, 25]));
    assert!(
        diagnostic["suggestion"]
            .as_str()
            .unwrap()
            .contains("soft-jaw nest")
    );
    assert_eq!(refusal["severity"], "warning");
    assert_eq!(refusal["target"]["setup"], plan["setups"][0]["id"]);
    assert_eq!(refusal["target"]["oppositeSide"], "bottom");
    assert!(refusal["text"].as_str().unwrap().contains("soft-jaw nest"));
    let report = job.verify(1).await;
    assert_simulation_available(&report);
    let post = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    assert_eq!(post["export"]["eligible"], true, "{}", post["export"]);
    assert_eq!(post["files"].as_array().unwrap().len(), 1);
    assert_eq!(post["files"][0]["setup"], plan["setups"][0]["id"]);
}

#[tokio::test]
async fn default_challenge_flip_posts_and_replays_both_setups() {
    let name = "challenge-16653068502039449290.step";
    let step = include_bytes!("../../../cam/fixtures/challenge-16653068502039449290.step");
    assert_default_flip(Job::upload_step(name, step).await, "Challenge").await;
}

async fn assert_default_flip(job: Job, name: &str) {
    let plan = job.plan(1).await;
    assert_no_rubbing(name, &plan);
    let setups = plan["setups"].as_array().unwrap();
    assert_eq!(setups.len(), 2, "{}", plan["readiness"]);
    let [primary, flip] = setups.as_slice() else {
        unreachable!();
    };
    assert_eq!(primary["side"], "top");
    assert_eq!(primary["wcs"], "G54");
    assert_eq!(flip["side"], "bottom");
    assert_eq!(flip["wcs"], "G55");
    assert_eq!(flip["fixture"], "vise");
    let flip_ops = flip["ops"].as_array().unwrap();
    for kind in ["facing", "contour"] {
        assert!(
            flip_ops
                .iter()
                .any(|op| op["kind"] == kind && op["status"] == "generated"),
            "{flip_ops:#?}",
        );
    }
    let report = job.verify(1).await;
    assert_verification_passed(&report);
    let coverage = &report["finalStock"];
    assert_eq!(coverage["setup"], flip["id"]);
    assert_eq!(coverage["toleranceMm"], 0.1);
    assert_eq!(coverage["flipLeftoverMaxMm"], 0.0, "{report}");
    let mut residual_volume = 0.0_f64;
    let mut residual_names = Vec::new();
    for problem in report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["code"] == "predecessor_residual")
    {
        assert_eq!(problem["severity"], "warning");
        assert!(problem["xyz"].is_array(), "{problem}");
        assert!(problem["depth"].as_f64().unwrap() > 0.1, "{problem}");
        residual_volume += problem["volumeMm3"].as_f64().unwrap();
        residual_names.push(
            problem["nearestFeature"]["name"]
                .as_str()
                .expect("named primary residual"),
        );
    }
    let reported_residual = coverage["predecessorResidualMm3"].as_f64().unwrap();
    let suppressed = coverage["predecessorSuppressedMm3"].as_f64().unwrap();
    assert!(
        (reported_residual - residual_volume - suppressed).abs() < 1e-6,
        "{report}"
    );
    let mut summaries = Vec::new();
    for (index, setup) in setups.iter().enumerate() {
        let id = setup["id"].as_str().unwrap();
        let manifest = get(&job.path(&format!("/sim?rev=1&setup={id}&resolution=32"))).await;
        assert_eq!(manifest["setup"], id);
        assert_eq!(manifest["summary"]["stockTransferred"], index > 0);
        assert_eq!(manifest["summary"]["collisions"], 0);
        assert_eq!(manifest["summary"]["gougeMaxMm"], 0.0);
        summaries.push(manifest["summary"].clone());
    }
    eprintln!(
        "{name} server replay summaries {summaries:#?}\nFinal stock {coverage:#?}\nPrimary residuals {residual_names:?}"
    );
    let post = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    assert_eq!(post["export"]["eligible"], true, "{post}");
    let files = post["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{post}");
    for (index, file) in files.iter().enumerate() {
        assert_eq!(file["setup"], setups[index]["id"]);
        assert_eq!(post["checks"][index]["status"], "pass", "{post}");
        let response = request(
            "GET",
            file["url"].as_str().unwrap(),
            "",
            Body::empty(),
            None,
        )
        .await;
        let nc = String::from_utf8(response_bytes(response, StatusCode::OK).await).unwrap();
        let wcs = setups[index]["wcs"].as_str().unwrap();
        assert!(
            nc.lines().any(|line| {
                let code = line.split(['(', ';']).next().unwrap_or_default();
                code.split_whitespace().any(|word| word == wcs)
            }),
            "Setup {} output is missing {wcs}",
            index + 1
        );
    }
    let sheet = get(&job.path("/setup-sheet.json")).await;
    let holding = sheet["setups"][1]["holding"].as_str().unwrap();
    assert!(holding.contains("Vise") && !holding.contains("soft jaws"));
    let sheet = sheet.to_string().to_lowercase();
    for text in ["180", "axis", "machined face", "g55", "stop", "touch off"] {
        assert!(sheet.contains(text), "Setup sheet is missing {text}");
    }
}

#[tokio::test]
async fn bracket_adaptive_bore_pick_skips_after_the_default_bore() {
    let (job, initial) = bracket().await;
    let top = &initial["setups"][0];
    let bore = ops(&initial)
        .find(|op| op["name"] == "Machine 1 × Ø20 mm")
        .unwrap();
    assert_eq!(bore["status"], "generated", "{bore}");

    // The workbench appends a new operation to the current setup.
    let result = job
        .edit(
            "POST",
            "/ops",
            json!({"kind":"adaptive","setup":top["id"],"targets":{"features":["holes:20"]}}),
            rev(&initial),
        )
        .await;
    let plan = job.plan(rev(&result)).await;
    assert_eq!(
        op_by_id(&plan, bore["id"].as_str().unwrap())["status"],
        "generated"
    );
    assert_bracket_flip_plans_after_skip(&job, &plan, &result["op"]["id"]).await;
}

#[tokio::test]
async fn bracket_default_bore_skips_after_adaptive_clears_it() {
    let (job, initial) = bracket().await;
    let top = &initial["setups"][0];
    let operations = top["ops"].as_array().unwrap();
    let index = operations
        .iter()
        .position(|op| op["name"] == "Machine 1 × Ø20 mm")
        .unwrap();
    let bore = &operations[index];
    assert_eq!(bore["status"], "generated", "{bore}");

    // Clear to finished size. The default roughing allowances would leave
    // genuine floor and wall stock for the bore to finish.
    let result = job
        .edit(
            "POST",
            "/ops",
            json!({
                "kind":"adaptive", "setup":top["id"], "after":operations[index - 1]["id"],
                "targets":{"features":["holes:20"]},
                "params":{"leaveWalls":0.0,"leaveFloors":0.0}
            }),
            rev(&initial),
        )
        .await;
    assert_eq!(result["op"]["status"], "generated", "{}", result["op"]);
    let plan = job.plan(rev(&result)).await;
    assert_bracket_flip_plans_after_skip(&job, &plan, &bore["id"]).await;
}

#[tokio::test]
async fn bracket_adaptive_bore_stock_warnings_are_grouped() {
    let (job, initial) = bracket().await;
    let bore = ops(&initial)
        .find(|op| op["name"] == "Machine 1 × Ø20 mm")
        .unwrap();
    // Keep the adaptive allowance in the bore so replay sees its rough skin.
    let disabled = job
        .edit(
            "PATCH",
            &format!("/ops/{}", bore["id"].as_str().unwrap()),
            json!({"enabled":false}),
            rev(&initial),
        )
        .await;
    let result = job
        .edit(
            "POST",
            "/ops",
            json!({
                "kind":"adaptive", "setup":initial["setups"][0]["id"],
                "targets":{"features":["holes:20"]}
            }),
            rev(&disabled),
        )
        .await;
    assert_eq!(result["op"]["status"], "generated", "{}", result["op"]);
    let report = job.verify(rev(&result)).await;
    assert_verification_passed(&report);
    let coverage = &report["finalStock"];
    assert_eq!(coverage["setup"], initial["setups"][1]["id"]);
    assert_eq!(coverage["flipLeftoverMaxMm"], 0.0);

    let mut features = std::collections::BTreeSet::new();
    let mut warned_volume = 0.0;
    for warning in report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| issue["code"] == "predecessor_residual")
    {
        assert_eq!(warning["severity"], "warning");
        let feature = warning["nearestFeature"]["id"].as_str().unwrap();
        assert!(features.insert(feature), "duplicate warning for {feature}");
        assert!(warning["regionCount"].as_u64().unwrap() >= 1);
        warned_volume += warning["volumeMm3"].as_f64().unwrap();
    }
    assert!(
        warned_volume > 0.0,
        "no genuine predecessor stock warnings: {coverage}"
    );
    let suppressed = coverage["predecessorSuppressedMm3"].as_f64().unwrap();
    assert!(
        suppressed > 0.0,
        "no isolated bore-pick specks removed: {coverage}"
    );
    let raw_volume = coverage["predecessorResidualMm3"].as_f64().unwrap();
    assert!((raw_volume - warned_volume - suppressed).abs() < 1e-6);
    let raw_regions = coverage["predecessorResidualRegions"].as_u64().unwrap();
    assert!(features.len() < raw_regions as usize, "{coverage}");
    eprintln!(
        "Bracket bore pick: {raw_regions} raw regions, {} stock warning groups, {:.3} mm³ of specks suppressed, {:.3} mm³ warned",
        features.len(),
        suppressed,
        warned_volume
    );
}

async fn assert_bracket_flip_plans_after_skip(job: &Job, plan: &Value, skipped: &Value) {
    let op = op_by_id(plan, skipped.as_str().unwrap());
    assert_eq!(op["status"], "skipped", "{op}");
    assert_eq!(op["enabled"], true, "{op}");
    assert_eq!(op["reason"], "No material remaining.", "{op}");
    assert!(op["refusal"].is_null(), "{op}");
    assert!(
        plan["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|blocker| blocker["target"]["op"] != *skipped
                && blocker["kind"] != "missing_predecessor_stock"),
        "{}",
        plan["readiness"]
    );
    let bottom = &plan["setups"][1];
    assert_eq!(bottom["side"], "bottom", "{bottom}");
    let enabled: Vec<_> = bottom["ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|op| op["enabled"] == true)
        .collect();
    assert!(!enabled.is_empty() && enabled.iter().all(|op| op["status"] == "generated"));

    let sheet = get(&job.path("/setup-sheet.json")).await;
    let row = sheet["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["n"] == op["n"])
        .expect("skipped operation appears on the setup sheet");
    assert!(
        row["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note["tag"] == "Note" && note["text"] == "Skipped: No material remaining."),
        "{row}"
    );
}

#[tokio::test]
async fn bracket_flip_preference_can_be_disabled_and_reenabled() {
    let job = Job::sample("bracket").await;
    let initial = job.plan(1).await;
    let plan = job.settings(json!({"prefs":{"autoFlip":false}}), 1).await;
    assert_eq!(plan["setups"].as_array().unwrap().len(), 1);
    assert_eq!(plan["setups"][0]["id"], initial["setups"][0]["id"]);
    let notes = plan["readiness"]["notes"].as_array().unwrap();
    let note = notes
        .iter()
        .find(|note| note["kind"] == "flip_needed")
        .expect("opposite-side work appears in readiness");
    assert_eq!(note["target"]["setup"], plan["setups"][0]["id"]);
    assert_eq!(note["target"]["oppositeSide"], "bottom");
    assert!(
        note["text"]
            .as_str()
            .unwrap()
            .contains("lower outside profile")
    );
    let plan = job
        .settings(json!({"prefs":{"autoFlip":true}}), rev(&plan))
        .await;
    assert_eq!(plan["setups"].as_array().unwrap().len(), 2);
    assert_eq!(plan["setups"][1]["id"], initial["setups"][1]["id"]);
    assert_eq!(plan["setups"][1]["wcs"], "G55");
}

#[tokio::test]
async fn manual_setup_replaces_generated_flip_across_history_and_file_restore() {
    let job = Job::sample("bracket").await;
    let initial = job.plan(1).await;
    let bottom = &initial["setups"][1];
    assert_eq!(bottom["side"], "bottom");
    let automatic = get(&job.path("/file")).await;
    assert_eq!(automatic["engine"]["setups"][1]["generated"], "flip");

    let added = job
        .edit(
            "POST",
            "/setups",
            json!({"side":"bottom","fixture":"plate"}),
            1,
        )
        .await;
    assert_eq!(added["setup"]["id"], bottom["id"]);
    let manual = job.plan(rev(&added)).await;
    assert_eq!(manual["setups"].as_array().unwrap().len(), 2);
    assert_eq!(manual["setups"][1]["fixture"], "plate");
    assert_eq!(manual["setups"][1]["wcs"], bottom["wcs"]);
    let manual_file = get(&job.path("/file")).await;
    assert!(manual_file["engine"]["setups"][1]["generated"].is_null());

    let undone = json_request(
        "POST",
        "/api/undo",
        json!({"jobId":job.id,"rev":rev(&manual)}),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(rev(&undone), rev(&manual) + 1);
    job.plan(rev(&undone)).await;
    assert_eq!(
        get(&job.path("/file")).await["engine"]["setups"][1]["generated"],
        "flip"
    );

    let redone = json_request(
        "POST",
        "/api/redo",
        json!({"jobId":job.id}),
        Some(rev(&undone)),
        StatusCode::OK,
    )
    .await;
    assert_eq!(rev(&redone), rev(&undone) + 1);
    assert_eq!(
        job.plan(rev(&redone)).await["setups"][1]["fixture"],
        "plate"
    );

    let restored = job.edit("PUT", "/file", automatic, rev(&redone)).await;
    assert_eq!(
        job.plan(rev(&restored)).await["setups"][1]["fixture"],
        "vise"
    );
    assert_eq!(
        get(&job.path("/file")).await["engine"]["setups"][1]["generated"],
        "flip"
    );
    let restored = job.edit("PUT", "/file", manual_file, rev(&restored)).await;
    assert_eq!(
        job.plan(rev(&restored)).await["setups"][1]["fixture"],
        "plate"
    );
    assert!(get(&job.path("/file")).await["engine"]["setups"][1]["generated"].is_null());
}

#[tokio::test]
async fn manifold_bottom_pocket_targets() {
    let job = Job::sample("manifold").await;
    let initial = job.plan(1).await;
    assert_eq!(initial["setups"].as_array().unwrap().len(), 2);
    assert_eq!(initial["setups"][0]["wcs"], "G54");
    let bottom = initial["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["side"] == "bottom")
        .expect("bottom setup");
    assert_eq!(bottom["wcs"], "G55");
    assert!(bottom["flipViseJaws"].is_null());
    let setup = bottom["id"].as_str().unwrap();
    let seed = bottom["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == "rough3d")
        .expect("bottom roughing suggestion");
    let mut revision = rev(&initial);
    if seed["enabled"] == true {
        let disabled = job
            .edit(
                "PATCH",
                &format!("/ops/{}", seed["id"].as_str().unwrap()),
                json!({"enabled":false}),
                revision,
            )
            .await;
        revision = rev(&disabled);
    }
    let features = get(&job.path(&format!("/features?setup={setup}"))).await;
    let features = features.as_array().unwrap();
    let pocket = features
        .iter()
        .find(|feature| feature["kind"] == "pocket" && feature["size"] == json!([50., 30.]))
        .expect("50 × 30 mm bottom pocket");
    let floor_z = features
        .iter()
        .find(|feature| feature["id"] == "face-51")
        .unwrap()["z"]
        .as_f64()
        .unwrap();
    for (kind, targets) in [
        ("adaptive", json!({"features":[pocket["id"]]})),
        ("pocket", json!({"faces":["face-51"]})),
    ] {
        let result = job
            .edit(
                "POST",
                "/ops",
                json!({"kind":kind,"setup":setup,"targets":targets}),
                revision,
            )
            .await;
        let op = &result["op"];
        assert_eq!(op["status"], "generated", "{op}");
        let floor = op["params"]["floorZ"]["value"].as_f64().unwrap();
        assert!((floor - floor_z).abs() < 0.01);

        let paths = get(&job.path(&format!("/toolpaths?setup={setup}&ops={}", op["n"]))).await;
        let path = &paths["ops"][0];
        assert_eq!(path["id"], op["id"]);
        let segments = STANDARD.decode(path["segments"].as_str().unwrap()).unwrap();
        let kinds = path["kinds"].as_array().unwrap();
        assert_eq!(segments.len(), kinds.len() * 24);
        let mut deepest = f64::INFINITY;
        for (segment, kind) in segments.chunks_exact(24).zip(kinds) {
            if kind == "cut" {
                for point in segment.chunks_exact(12) {
                    let [x, y, z] = std::array::from_fn(|i| {
                        f64::from(f32::from_le_bytes(
                            point[4 * i..4 * i + 4].try_into().unwrap(),
                        ))
                    });
                    // The pocket is centred at (52, 37) in the flipped work frame.
                    assert!((27.0..=77.0).contains(&x) && (22.0..=52.0).contains(&y));
                    deepest = deepest.min(z);
                }
            }
        }
        let allowance = op["params"]["leaveFloors"]["value"].as_f64().unwrap();
        assert!((deepest - floor_z - allowance).abs() < 0.01);

        // Give the next selection the same committed stock.
        let removed = job
            .edit(
                "DELETE",
                &format!("/ops/{}", op["id"].as_str().unwrap()),
                Value::Null,
                rev(&result),
            )
            .await;
        revision = rev(&removed);
    }
}

#[tokio::test]
async fn conflicting_explicit_stickouts_refuse_only_the_incompatible_operation() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let face = facing(&initial);
    let id = face["id"].as_str().unwrap();
    let tool_id = &face["toolId"];
    let stickout = initial["toolLibrary"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| &tool["id"] == tool_id)
        .unwrap()["stickout"]
        .as_f64()
        .unwrap();
    let floor = face["params"]["floorZ"]["value"].as_f64().unwrap();
    let first = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"toolId":tool_id,"params":{"floorZ":floor + 0.5,"stickout":stickout}}),
            rev(&initial),
        )
        .await;
    assert_eq!(first["op"]["status"], "generated", "{}", first["op"]);
    let second = job
        .edit(
            "POST",
            "/ops",
            json!({
                "kind":"facing","setup":initial["setups"][0]["id"],"after":id,"toolId":tool_id,
                "params":{"floorZ":floor,"stickout":stickout - 1.0}
            }),
            rev(&first),
        )
        .await;
    let incompatible = &second["op"];
    assert_eq!(incompatible["enabled"], true, "{incompatible}");
    assert_eq!(incompatible["status"], "refused", "{incompatible}");
    assert_eq!(
        incompatible["refusal"]["code"], "tool_assembly_conflict",
        "{incompatible}"
    );
    let compatible = op_by_id(&second["job"], id);
    assert_eq!(compatible["status"], "generated", "{compatible}");
    assert_eq!(compatible["params"]["stickout"]["value"], stickout);
}

#[tokio::test]
async fn contour_containment_is_rejected_before_changing_the_job() {
    let catalog = get("/api/operation-kinds").await;
    let contour = catalog
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == "contour")
        .unwrap();
    assert!(
        !contour["editableParams"]
            .as_array()
            .unwrap()
            .contains(&json!("containment"))
    );

    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let contour = ops(&initial).find(|op| op["kind"] == "contour").unwrap();
    let id = contour["id"].as_str().unwrap();
    let bounds = json!({"minX":0, "maxX":10, "minY":0, "maxY":10});
    for (method, path, body) in [
        (
            "POST",
            "/ops".into(),
            json!({"setup":initial["setups"][0]["id"],"kind":"contour","params":{"containment":bounds}}),
        ),
        (
            "PATCH",
            format!("/ops/{id}"),
            json!({"params":{"containment":{"value":bounds,"source":"override"}}}),
        ),
    ] {
        let error = json_request(
            method,
            &job.path(&path),
            body,
            Some(1),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
        assert!(
            error["error"]
                .as_str()
                .unwrap()
                .contains("Contour follows the selected walls"),
            "{error}"
        );
    }
    assert_eq!(rev(&get(&job.route).await), 1);
}

#[tokio::test]
async fn delrin_samples_post_one_full_depth_springless_finish_above_minimum_chip() {
    for (name, depth, step) in [
        (
            "manifold.step",
            34.7,
            include_bytes!("../../../cam/samples/manifold.step").as_slice(),
        ),
        (
            "mold.step",
            30.0,
            include_bytes!("../../../cam/samples/mold.step").as_slice(),
        ),
    ] {
        // Keep the material change out of the other sample tests' shared
        // operation cache by importing the same geometry with its own digest.
        let _sample_permit = ACTIVE_SAMPLES.acquire().await.unwrap();
        let mut step = step.to_vec();
        step.push(b'\n');
        let job = Job::upload_step(name, &step).await;
        job.plan(1).await;
        let plan = job.settings(json!({"material":"acetal"}), 1).await;
        assert_no_rubbing(name, &plan);
        assert_eq!(plan["settings"]["prefs"]["plasticFinish"], true, "{name}");
        let profile = ops(&plan)
            .find(|op| op["name"] == "Mill outside profile")
            .unwrap();
        assert_eq!(profile["status"], "generated", "{name}: {profile}");
        assert_eq!(profile["params"]["springPasses"]["value"], 0, "{name}");
        let finish = &profile["readouts"]["contourPasses"]["finishing"];
        let stepdown = finish["stepdownMm"].as_f64().unwrap();
        assert!((stepdown - depth).abs() < 1e-6, "{name}: {finish}");
        let finish_feed = finish["feedMmMin"].as_f64().unwrap();
        let radial_stock = profile["params"]["stepover"]["value"].as_f64().unwrap();
        assert_eq!(radial_stock, 0.3, "{name}");
        assert!(
            !profile["calculationNotes"].to_string().contains("may rub"),
            "{name}"
        );

        let posted =
            json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
        assert!(
            posted["checks"]
                .as_array()
                .unwrap()
                .iter()
                .all(|check| check["status"] == "pass")
        );
        let section = posted["sections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|section| section["op"] == profile["id"])
            .unwrap();
        let speeds = section["spindleSpeedsRpm"].as_array().unwrap();
        assert_eq!(speeds.len(), 1, "{name}: {section}");
        let rpm = speeds[0].as_f64().unwrap();
        let tool = plan["toolLibrary"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["id"] == profile["toolId"])
            .unwrap();
        let diameter = tool["diameter"].as_f64().unwrap();
        let flutes = tool["flutes"].as_f64().unwrap();
        let file = posted["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["name"] == section["file"])
            .unwrap();
        let bytes = response_bytes(
            request(
                "GET",
                file["url"].as_str().unwrap(),
                "",
                Body::empty(),
                None,
            )
            .await,
            StatusCode::OK,
        )
        .await;
        let start = section["startLine"].as_u64().unwrap() as usize;
        let end = section["endLine"].as_u64().unwrap() as usize;
        let program = std::str::from_utf8(&bytes).unwrap();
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
                    "{line}"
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
        let mut finish_moves = 0;
        let factor = (1.0 - (1.0 - 2.0 * radial_stock / diameter).powi(2)).sqrt();
        let mut min_chip = f64::INFINITY;
        for line in program.lines().skip(start - 1).take(end - start + 1) {
            let word = |prefix| {
                line.split_whitespace()
                    .find_map(|word| word.strip_prefix(prefix)?.parse::<f64>().ok())
            };
            if let Some(feed) = word('F').filter(|feed| (feed - finish_feed).abs() < 1e-5) {
                assert!((word('Z').unwrap() + depth).abs() < 1e-6, "{name}: {line}");
                let max_chip = feed / (rpm * flutes) * factor;
                // Acetal carbide wall-finishing profile minimum is 0.0044 × diameter.
                assert!(max_chip >= 0.0044 * diameter, "{name}: {max_chip:.8} mm");
                min_chip = min_chip.min(max_chip);
                finish_moves += 1;
            }
        }
        // Each rectangular sample has four straight sides and four corner arcs.
        assert_eq!(finish_moves, 8, "{name}: expected one finish loop");
        eprintln!(
            "{name} Delrin: Z−{depth:.1} mm, one finish circuit, {min_chip:.4} mm chip versus {:.4} mm minimum",
            0.0044 * diameter
        );

        if name == "mold.step" {
            let id = profile["id"].as_str().unwrap();
            let edited = job
                .edit(
                    "PATCH",
                    &format!("/ops/{id}"),
                    json!({"params":{"feed":finish_feed / 100.0, "springPasses":1}}),
                    rev(&plan),
                )
                .await;
            assert_eq!(edited["op"]["status"], "generated", "{}", edited["op"]);
            let rubbing = edited["job"]["readiness"]["notes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|note| note["kind"] == "rubbing")
                .expect("rubbing readiness group");
            let notes: Vec<_> = rubbing["targets"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|target| target["op"] == id)
                .filter_map(|target| target["text"].as_str())
                .collect();
            assert!(
                notes
                    .iter()
                    .any(|note| note.starts_with("Actual maximum chip thickness ")),
                "{notes:?}"
            );
            assert!(
                notes
                    .iter()
                    .any(|note| note.contains("0.0000 mm nominal chip thickness")),
                "{notes:?}"
            );
        }
    }
}

#[tokio::test]
async fn mold_default_job_posts_planned_cross_finish_spindle_speed() {
    let job = Job::sample("mold").await;
    let plan = job.plan(1).await;
    let cross = ops(&plan)
        .find(|op| op["name"] == "Cross finish surface")
        .expect("default cross finish operation");
    assert_eq!(cross["status"], "generated", "{cross}");
    let planned_rpm = cross["params"]["rpm"]["value"].as_f64().unwrap();
    let facing_rpm = facing(&plan)["params"]["rpm"]["value"].as_f64().unwrap();
    assert_ne!(planned_rpm, facing_rpm);

    let posted = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
    let adaptive = ops(&plan)
        .find(|op| op["kind"] == "rough3d")
        .expect("default adaptive roughing operation");
    let rough = posted["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|section| section["op"] == adaptive["id"])
        .expect("posted adaptive section");
    assert_eq!(
        rough["pathControl"],
        json!({"mode":"G64","toleranceMm":0.005}),
        "{rough}"
    );
    let section = posted["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|section| section["op"] == cross["id"])
        .expect("posted cross finish section");
    let speeds = section["spindleSpeedsRpm"].as_array().unwrap();
    assert_eq!(speeds.len(), 1, "{section}");
    let posted_rpm = speeds[0].as_f64().unwrap();
    // The inspector displays RPM rounded to a whole number.
    assert_eq!(posted_rpm.round(), planned_rpm, "{section}");
    assert_eq!(
        section["pathControl"],
        json!({"mode":"G64","toleranceMm":0.005}),
        "{section}"
    );
    let bytes = response_bytes(
        request(
            "GET",
            &job.path("/setup-sheet.txt"),
            "",
            Body::empty(),
            None,
        )
        .await,
        StatusCode::OK,
    )
    .await;
    assert!(
        String::from_utf8(bytes)
            .unwrap()
            .contains("Path control G64 P0.005 mm, Q0")
    );
    let exact = json_request(
        "POST",
        &job.path("/post"),
        json!({"options":{"path_mode":"exact"}}),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(exact["checks"][0]["status"], "pass", "{exact}");
    assert!(
        exact["sections"]
            .as_array()
            .unwrap()
            .iter()
            .all(|section| section["pathControl"]["mode"] == "G61")
    );
    let blended_s = posted["files"][0]["cycleTimeJerkS"].as_f64().unwrap();
    let exact_s = exact["files"][0]["cycleTimeJerkS"].as_f64().unwrap();
    assert!(
        blended_s < exact_s,
        "Mold jerk estimate: {blended_s:.3} s blended, {exact_s:.3} s exact"
    );
    eprintln!("Mold jerk estimate: {blended_s:.3} s blended, {exact_s:.3} s exact");
}

#[tokio::test]
async fn mold_default_holding_tabs_post_and_retain_four_bridges() {
    let job = Job::sample("mold").await;
    let initial = job.plan(1).await;
    let plan = job
        .settings(
            json!({"material":"acetal","coolant":"off","workholding":"plate",
                   "post":"linuxcnc","prefs":{"plasticFinish":true}}),
            rev(&initial),
        )
        .await;
    let profile = ops(&plan)
        .find(|op| op["name"] == "Mill outside profile")
        .expect("generated mold profile");
    assert_eq!(profile["status"], "generated", "{profile}");
    assert_eq!(profile["params"]["floorZ"]["value"], -35.5);
    let id = profile["id"].as_str().unwrap();
    let route = format!("/ops/{id}");
    let update = job
        .edit(
            "PATCH",
            &route,
            json!({"params":{"holdingTabs":true}}),
            rev(&plan),
        )
        .await;
    let current = rev(&update);
    let plan = job.plan(current).await;
    let profile = op_by_id(&plan, id);
    assert_eq!(profile["status"], "generated", "{profile}");
    assert_eq!(profile["params"]["floorZ"]["value"], -37.0);
    assert_params(
        profile,
        &json!({"holdingTabs":true,"tabCount":4,"tabWidth":3,"tabHeight":1}),
    );

    job.verify(current).await;
    let posted = json_request(
        "POST",
        &job.path("/post"),
        json!({}),
        Some(current),
        StatusCode::OK,
    )
    .await;
    assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
    assert!(posted["files"][0]["url"].is_string(), "{posted}");
    assert!(
        posted["sections"]
            .as_array()
            .unwrap()
            .iter()
            .any(|section| section["op"] == id)
    );
    let sheet = request(
        "GET",
        &job.path(&format!(
            "/setup-sheet.txt?post={}",
            posted["postKey"].as_str().unwrap()
        )),
        "",
        Body::empty(),
        None,
    )
    .await;
    let sheet = String::from_utf8(response_bytes(sheet, StatusCode::OK).await).unwrap();
    assert!(
        sheet
            .lines()
            .any(|line| line.contains("Retention") && line.contains("4 tabs 3.0 x 1.0 mm")),
        "{sheet}"
    );

    let sim = get(&job.path(&format!("/sim?rev={current}&resolution=256"))).await;
    assert_eq!(sim["summary"]["collisions"], 0);
    assert_eq!(sim["summary"]["gougeMaxMm"], 0.0);
    let volume = &sim["volume"];
    let response = request(
        "GET",
        volume["url"].as_str().unwrap(),
        "",
        Body::empty(),
        None,
    )
    .await;
    let bytes = response_bytes(response, StatusCode::OK).await;
    let dims: [usize; 3] = serde_json::from_value(volume["dims"].clone()).unwrap();
    let min: [f64; 3] = serde_json::from_value(volume["min"].clone()).unwrap();
    let max: [f64; 3] = serde_json::from_value(volume["max"].clone()).unwrap();
    let removal = |point: [f64; 3]| {
        let [x, y, z] = std::array::from_fn(|axis| {
            let fraction = (point[axis] - min[axis]) / (max[axis] - min[axis]);
            assert!((0.0..1.0).contains(&fraction), "{point:?}");
            (fraction * dims[axis] as f64).floor() as usize
        });
        let offset = 2 * (x + dims[0] * (y + dims[1] * z));
        u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
    };
    let cut = |point| {
        assert!(
            (1..u16::MAX).contains(&removal(point)),
            "expected a cut at {point:?}"
        );
    };
    // The four evenly spaced centers on the 12 mm cutter path project to
    // these positions in the 2 mm band of blank around the part.
    for [x, y] in [[54.2, 83.0], [113.0, 44.8], [59.8, 1.0], [1.0, 39.2]] {
        assert_eq!(
            removal([x, y, -36.5]),
            u16::MAX,
            "missing tab near [{x}, {y}]"
        );
        cut([x, y, -35.5]);
    }
    for [x, y] in [[35.0, 83.0], [113.0, 25.0], [39.0, 1.0], [1.0, 59.0]] {
        cut([x, y, -36.5]);
    }

    let update = job
        .edit("PATCH", &route, json!({"params":{"floorZ":-36.0}}), current)
        .await;
    let plan = job.plan(rev(&update)).await;
    let refusal = &op_by_id(&plan, id)["refusal"];
    assert_eq!(refusal["code"], "tab_setup", "{refusal}");
    assert!(
        refusal["detail"]
            .as_str()
            .unwrap()
            .contains("continuous web")
    );
    assert!(refusal["detail"].as_str().unwrap().contains("Z -37.000 mm"));

    let update = job
        .edit(
            "PATCH",
            &route,
            json!({"reset":["floorZ","tabCount"],"params":{"tabPlacement":"typed","tabPositions":[[50,82],[57,42]]}}),
            rev(&plan),
        )
        .await;
    let plan = job.plan(rev(&update)).await;
    let refusal = &op_by_id(&plan, id)["refusal"];
    assert_eq!(refusal["code"], "tab_placement", "{refusal}");
    assert!(refusal["detail"].as_str().unwrap().contains("Tab 2"));
    assert!(refusal["detail"].as_str().unwrap().contains("too far"));
    assert_eq!(
        refusal["at"],
        json!({"frame":"setup","xyz":[57.0,42.0,-37.0]})
    );
}

#[tokio::test]
async fn parallel_finishing_plans_selected_faces_with_authored_options() {
    let catalog = get("/api/operation-kinds").await;
    let parallel = catalog
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == "parallel")
        .unwrap();
    assert!(
        parallel["editableParams"]
            .as_array()
            .unwrap()
            .contains(&json!("floorZ"))
    );

    assert!(
        parallel["editableParams"]
            .as_array()
            .unwrap()
            .contains(&json!("containment"))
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
                "enabled":true, "targets":targets,
                "params":{"linking":"oneWay","cutDirection":"conventional"}
            }),
            1,
        )
        .await;
    let selected = job.plan(rev(&patched)).await;
    let flat = op_by_id(&selected, id);
    assert_eq!(flat["targets"], targets);
    assert_floor_generated(flat);
    assert_eq!(flat["targetsAuthored"], true);
    assert_eq!(flat["params"]["cutDirection"]["source"], "override");

    let containment = json!({"minX": 0.0, "maxX": 10.0, "minY": 0.0, "maxY": 20.0});
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({
                "kind":"parallel", "setup":selected["setups"][0]["id"], "targets":targets,
                "after":id, "toolId":"em6", "params":{"floorZ":-1.07,"stickout":25,"containment":containment}
            }),
            rev(&selected),
        )
        .await;
    let finish_id = added["op"]["id"].as_str().unwrap();
    assert!(uuid::Uuid::parse_str(finish_id).is_ok());
    let planned = job.plan(rev(&added)).await;
    let finish = op_by_id(&planned, finish_id);
    assert_eq!(finish["status"], "generated", "{finish}");
    assert_eq!(finish["targets"], targets);
    assert_eq!(finish["targetsAuthored"], true);
    assert_eq!(finish["planFaces"], targets["faces"]);
    assert_eq!(finish["params"]["containment"]["value"], containment);
    assert_eq!(finish["params"]["containment"]["source"], "override");
    assert_eq!(finish["toolId"], "em6");
    assert_eq!(finish["params"]["floorZ"]["value"], -1.07);
    assert_eq!(finish["params"]["floorZ"]["source"], "override");
    let reset = job
        .edit(
            "PATCH",
            &format!("/ops/{finish_id}"),
            json!({"reset":["floorZ","stickout"]}),
            rev(&planned),
        )
        .await;
    let restored = job.plan(rev(&reset)).await;
    let restored = op_by_id(&restored, finish_id);
    for key in ["floorZ", "stickout"] {
        assert!(restored["params"][key]["value"].is_number(), "{restored}");
        assert_ne!(
            finish["params"][key]["value"],
            restored["params"][key]["value"]
        );
        assert_eq!(
            finish["params"][key]["calc"],
            restored["params"][key]["value"]
        );
    }
}

#[tokio::test]
async fn authored_cut_dimensions_show_the_value_of_resetting_each_dimension_alone() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let op = facing(&initial);
    let path = format!("/ops/{}", op["id"].as_str().unwrap());
    let override_value = |key: &str| op["params"][key]["value"].as_f64().unwrap() / 2.;
    let (doc, woc) = (override_value("stepdown"), override_value("stepover"));
    let changed = job
        .edit(
            "PATCH",
            &path,
            json!({"params":{"stepdown":doc,"stepover":woc}}),
            rev(&initial),
        )
        .await;
    let both = job.plan(rev(&changed)).await;
    let reset_doc = job
        .edit("PATCH", &path, json!({"reset":["stepdown"]}), rev(&both))
        .await;
    let reset_doc = job.plan(rev(&reset_doc)).await;
    let reset_woc = job
        .edit(
            "PATCH",
            &path,
            json!({"params":{"stepdown":doc},"reset":["stepover"]}),
            rev(&reset_doc),
        )
        .await;
    let reset_woc = job.plan(rev(&reset_woc)).await;
    for (key, reset) in [("stepdown", reset_doc), ("stepover", reset_woc)] {
        let default = &facing(&reset)["params"][key]["value"];
        let tag = &facing(&both)["params"][key];
        assert!(default.is_number(), "{reset}");
        assert_ne!(tag["value"], *default);
        assert_eq!(tag["calc"], *default);
    }
}

#[tokio::test]
async fn playback_and_cycle_times_reconcile_for_each_operation_and_setup() {
    let job = Job::sample("mold").await;
    job.verify(1).await;
    let snapshot = job.plan(1).await;
    let setup = &snapshot["setups"][0];
    let manifest = get(&job.path(&format!(
        "/sim?rev=1&setup={}&resolution=32",
        setup["id"].as_str().unwrap()
    )))
    .await;
    let operations = manifest["ops"].as_array().unwrap();
    assert!(operations.len() > 1);
    let mut tool_changes = 0.;
    for path in operations {
        let op = op_by_id(&snapshot, path["id"].as_str().unwrap());
        let playback = path["t1"].as_f64().unwrap() - path["t0"].as_f64().unwrap();
        assert_eq!(op["playbackTime"].as_f64().unwrap(), playback);
        let change = op["timeBreakdown"]["toolChange"].as_f64().unwrap();
        let cycle = op["time"].as_f64().unwrap();
        assert!((playback + change - cycle).abs() < 0.01, "{op}");
        tool_changes += change;
    }
    assert!(tool_changes > 0.);
    assert_eq!(setup["toolChangeTime"], tool_changes);
    let total = manifest["total"].as_f64().unwrap();
    assert_eq!(setup["playbackTime"], manifest["total"]);
    assert!((total + tool_changes - setup["time"].as_f64().unwrap()).abs() < 0.01);
}

#[tokio::test]
async fn mold_cross_finish_displays_outside_entries_as_leads() {
    let job = Job::sample("mold").await;
    let initial = job.plan(1).await;
    let finish = ops(&initial)
        .find(|op| op["name"] == "Cross finish surface")
        .unwrap();
    let id = finish["id"].as_str().unwrap();
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"containment":{"minX":5,"maxX":50,"minY":5,"maxY":70}}}),
            rev(&initial),
        )
        .await;
    assert_eq!(edit["op"]["status"], "generated");
    let paths = get(&job.path(&format!("/toolpaths?ops={}", finish["n"]))).await;
    let path = &paths["ops"][0];
    assert_eq!(path["id"], id);
    let segments = STANDARD.decode(path["segments"].as_str().unwrap()).unwrap();
    let kinds = path["kinds"].as_array().unwrap();
    assert_eq!(segments.len(), kinds.len() * 24);
    let mut entries = 0;
    for (segment, kind) in segments.chunks_exact(24).zip(kinds) {
        let [x0, y0, _, x1, y1, _] = std::array::from_fn(|i| {
            f32::from_le_bytes(segment[4 * i..4 * i + 4].try_into().unwrap())
        });
        if y0 > 70.0 && y1 == 70.0 {
            assert_eq!(kind, "lead");
            entries += 1;
        }
        if kind == "cut" {
            assert!([x0, x1].iter().all(|x| (5.0..=50.0).contains(x)));
            assert!([y0, y1].iter().all(|y| (5.0..=70.0).contains(y)));
        }
    }
    assert!(entries > 0);
    assert!(kinds.iter().any(|kind| kind == "cut"));
}

#[tokio::test]
async fn trial_challenge_plans_the_suggested_five_mm_blind_hole() {
    // Persona round goal-r1 used generator seed 20261201, yielding this part.
    let job = Job::upload_step(
        "challenge-16653068502039449290.step",
        include_bytes!("../../../cam/fixtures/challenge-16653068502039449290.step"),
    )
    .await;
    let imported = job.plan(1).await;
    let hole = ops(&imported)
        .find(|op| op["name"] == "Machine 1 × Ø5 mm")
        .expect("suggested Ø5 flat-bottom blind hole");
    assert_eq!(hole["status"], "generated", "{hole}");
    assert_eq!(hole["enabled"], true, "{hole}");
    let id = hole["id"].as_str().unwrap();

    let setup = job
        .settings(json!({"stock": {"bottom": 7}}), rev(&imported))
        .await;
    let result = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"enabled": true}),
            rev(&setup),
        )
        .await;
    assert_eq!(result["op"]["status"], "generated", "{}", result["op"]);
    assert_eq!(result["op"]["toolId"], "em4");
    assert_eq!(result["op"]["zMin"], -12.0);
}

#[tokio::test]
async fn mold_refusals_report_entry_in_setup_coordinates_and_count_each_op_once() {
    let job = Job::sample("mold").await;
    let initial = job.plan(1).await;
    let mut revision = rev(&initial);
    if let Some(roughing) = ops(&initial)
        .filter(|op| op["kind"] == "rough3d" && op["enabled"] == true)
        .filter_map(|op| op["id"].as_str())
        .find(|id| id.starts_with("top-"))
    {
        let disabled = job
            .edit(
                "PATCH",
                &format!("/ops/{roughing}"),
                json!({"enabled": false}),
                revision,
            )
            .await;
        revision = rev(&disabled);
    }
    let entry_id = "top-parallel_finish-94b94e787248beee";
    let path = format!("/ops/{entry_id}");
    let enabled = job
        .edit("PATCH", &path, json!({"enabled": true}), revision)
        .await;
    job.verify(rev(&enabled)).await;
    let snapshot = job.plan(rev(&enabled)).await;
    let entry = op_by_id(&snapshot, entry_id);
    assert!(!entry["targets"]["faces"].as_array().unwrap().is_empty());
    assert_eq!(entry["planFaces"], json!([]));
    assert_eq!(entry["targetsAuthored"], false);
    let steep = ops(&snapshot).find(|op| op["kind"] == "waterline").unwrap();
    assert_eq!(steep["params"]["slopeMin"]["value"], 45.);
    assert_eq!(steep["params"]["slopeMax"]["value"], 90.);
    assert_eq!(steep["params"]["slopeMin"]["source"], "auto");
    let refusal = &entry["refusal"];
    assert_eq!(refusal["code"], "entry_blocked");
    assert_eq!(refusal["stage"], "Linking");
    assert!(
        refusal["detail"]
            .as_str()
            .unwrap()
            .contains("mm above the tool tip")
    );
    assert_eq!(refusal["at"]["frame"], "setup");
    let [x, y, z]: [f64; 3] = serde_json::from_value(refusal["at"]["xyz"].clone()).unwrap();
    assert!(
        entry["reason"]
            .as_str()
            .unwrap()
            .contains(&format!("setup X{x:.2}, Y{y:.2}, Z{z:.2}"))
    );
    assert!(
        refusal["actions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|action| action.get("patch").is_none())
    );
    let blockers = snapshot["readiness"]["blockers"].as_array().unwrap();
    for op in ops(&snapshot).filter(|op| op["status"] == "refused") {
        assert_eq!(
            blockers
                .iter()
                .filter(|issue| issue["target"]["op"] == op["id"])
                .count(),
            1,
            "{op}"
        );
    }
    let face = job
        .edit(
            "PATCH",
            &path,
            json!({"targets":{"faces":["face-26"]},"params":{"passAngle":45}}),
            rev(&snapshot),
        )
        .await;
    assert_eq!(
        face["op"]["refusal"]["code"], "unspecified",
        "{}",
        face["op"]["reason"]
    );
    job.verify(rev(&face)).await;
    let checked = job.plan(rev(&face)).await;
    assert_eq!(
        op_by_id(&checked, entry_id)["planFaces"],
        json!(["face-26"])
    );
    let blockers: Vec<_> = checked["readiness"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| issue["target"]["op"] == entry["id"])
        .collect();
    assert_eq!(blockers.len(), 1);
    assert!(blockers[0]["text"].as_str().unwrap().contains("passAngle"));
}

#[tokio::test]
async fn facing_already_machined_stock_is_skipped() {
    let job = Job::cube().await;
    let snapshot = job.plan(1).await;
    let facing = facing(&snapshot);
    let id = facing["id"].as_str().unwrap();
    assert_eq!(facing["status"], "generated", "{facing}");
    let duplicate = job
        .edit("POST", &format!("/ops/{id}/duplicate"), json!({}), 1)
        .await;
    assert_eq!(duplicate["op"]["status"], "skipped", "{}", duplicate["op"]);
    assert_eq!(duplicate["op"]["reason"], "No material remaining.");
    assert!(duplicate["op"]["refusal"].is_null());
}

#[tokio::test]
async fn empty_facing_region_and_oversized_stock_have_distinct_refusals() {
    let job = Job::cube().await;
    let snapshot = job.plan(1).await;
    let path = format!("/ops/{}", facing(&snapshot)["id"].as_str().unwrap());
    let empty = job
        .edit("PATCH", &path, json!({"params":{"floorZ":-0.00001}}), 1)
        .await;
    assert_eq!(
        empty["op"]["refusal"]["code"], "empty_region",
        "{}",
        empty["op"]["reason"]
    );
    job.edit("PATCH", &path, json!({"reset":["floorZ"]}), 2)
        .await;
    let stock = job
        .edit(
            "PATCH",
            "/settings",
            json!({"simulation":{"tolerance":0.001}}),
            3,
        )
        .await;
    assert_eq!(
        facing(&stock["job"])["refusal"]["code"],
        "stock_too_large",
        "{}",
        facing(&stock["job"])["reason"]
    );
}

#[tokio::test]
async fn unreachable_index_has_a_field_action() {
    let job = Job::cube().await;
    let snapshot = job.plan(1).await;
    let path = format!("/ops/{}", facing(&snapshot)["id"].as_str().unwrap());
    job.edit(
        "PATCH",
        "/settings",
        json!({"machine":{"profileId":"xyza-table"}}),
        1,
    )
    .await;
    let index = job
        .edit(
            "PATCH",
            &path,
            json!({"orientation":{"kind":"tool_axis","axis":[1,0,0]}}),
            2,
        )
        .await;
    let refusal = &index["op"]["refusal"];
    assert_eq!(refusal["code"], "unreachable", "{}", index["op"]["reason"]);
    assert_eq!(refusal["actions"][0]["field"], "orientation");
    assert!(refusal.get("at").is_none());
}

#[tokio::test]
async fn wear_refusal_patch_replans_the_contour() {
    let (job, snapshot) = bracket().await;
    let contour = ops(&snapshot).find(|op| op["kind"] == "contour").unwrap();
    let path = format!("/ops/{}", contour["id"].as_str().unwrap());
    let both = job.edit("PATCH", &path, json!({"params":{
        "compensation":"wear", "leadInType":"arc", "leadInSize":2.0, "leadOutType":"arc", "leadOutSize":2.0
    }}), 1).await;
    assert_eq!(
        both["op"]["refusal"]["code"], "wear_lead",
        "{}",
        both["op"]["reason"]
    );
    assert!(
        both["op"]["refusal"]["actions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|action| action.get("patch").is_none())
    );
    let refused = job
        .edit(
            "PATCH",
            &path,
            json!({"params":{"leadOutType":"line"}}),
            rev(&both),
        )
        .await;
    let refusal = &refused["op"]["refusal"];
    assert_eq!(refusal["code"], "wear_lead", "{}", refused["op"]["reason"]);
    let patch = refusal["actions"][0]["patch"].clone();
    assert_eq!(
        patch,
        json!({"params":{"leadInType":"line","leadInSize":2.0}})
    );
    let fixed = job.edit("PATCH", &path, patch, rev(&refused)).await;
    assert_eq!(
        fixed["op"]["status"], "generated",
        "{}",
        fixed["op"]["reason"]
    );
    assert!(fixed["op"].get("refusal").is_none());
}

#[tokio::test]
async fn barrel_catalog_edits_derive_taper_diameter() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let added = job
        .edit(
            "PUT",
            "/tools/taper-barrel",
            json!({
                "name":"Taper barrel","type":"barrel_mill","tip_diameter":4.,"taper_angle":12.,
                "flutes":3,"flute_length":8.,"overall_length":55.,"shank_diameter":8.,
                "stickout":25.,"holder_diameter":20.,"holder_length":30.,
                "barrel":{"form":"taper","profile_radius":50.,"contact_zone_length":5.}
            }),
            rev(&initial),
        )
        .await;
    assert_eq!(added["toolId"], "taper-barrel");
    let tool = added["job"]["toolLibrary"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == "taper-barrel")
        .unwrap();
    assert_eq!(tool["kind"], "barrel");
    assert!(tool["diameter"].as_f64().is_some_and(|d| d > 4.));
    assert_eq!(tool["barrel"]["profile_radius"], 50.);
    assert_eq!(tool["barrel"]["contact_zone_length"], 5.);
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
                "enabled":true, "toolId":tool_id
            }),
            rev(&added),
        )
        .await;
    let planned = job.plan(rev(&changed)).await;
    let finish = op_by_id(&planned, finish["id"].as_str().unwrap());
    assert_floor_generated(finish);
    assert_eq!(finish["toolId"], tool_id);
    assert_eq!(finish["toolNumber"], tool["number"]);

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

    json_request(
        "PUT",
        &job.path(path),
        json!({"overall_length":10}),
        Some(rev(&duplicate)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(rev(&get(&job.route).await), rev(&duplicate));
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
    assert_floor_generated(before);
    assert_eq!(before["targets"], targets);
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
    assert_eq!(initial["setups"].as_array().unwrap().len(), 1);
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
    for (patch, expected, source, rigid_tap) in [
        (None, "flood", "auto", false),
        (
            Some(json!({"machine":{"profileId":"compact-er11-router","rigidTap":true}})),
            "off",
            "auto",
            true,
        ),
        (Some(json!({"coolant":"off"})), "off", "job", true),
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
            if rigid_tap {
                assert!(reason.contains("compact-er11-router"));
            }
            assert_eq!(op["params"]["coolant"]["reason"], reason);
        }
    }
}

#[tokio::test]
async fn delrin_coolant_falls_back_to_off_and_posts_with_a_setup_sheet_note() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let snapshot = job
        .settings(json!({"material":"acetal"}), rev(&initial))
        .await;
    let status = &snapshot["settings"]["coolantStatus"];
    assert_eq!(status["value"], "off");
    assert_eq!(status["recommended"], "air");
    assert!(
        status["unsupported"]["air"]
            .as_str()
            .is_some_and(|reason| reason.contains("post does not declare air blast"))
    );
    let reason = status["reason"].as_str().unwrap();
    assert!(reason.contains("LinuxCNC TCP (switchkins) post does not declare air blast"));
    assert!(
        snapshot["readiness"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| { note["kind"] == "coolant_fallback" && note["text"] == reason })
    );
    let posted = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    assert_eq!(posted["export"]["eligible"], true, "{posted}");
    let bytes = response_bytes(
        request(
            "GET",
            &job.path("/setup-sheet.txt"),
            "",
            Body::empty(),
            None,
        )
        .await,
        StatusCode::OK,
    )
    .await;
    assert!(
        String::from_utf8(bytes)
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains("Automatic coolant uses off.")
    );
}

#[tokio::test]
async fn delrin_coolant_posts_m7_when_the_dialect_declares_air() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let mut saved = get(&job.path("/file")).await;
    saved["settings"]["material"] = json!("acetal");
    saved["engine"]["post_options"]["air_via_m7"] = json!(true);
    let restored = job.edit("PUT", "/file", saved, rev(&initial)).await;
    let snapshot = job.plan(rev(&restored)).await;
    assert_eq!(snapshot["settings"]["coolantStatus"]["value"], "air");
    assert!(snapshot["settings"]["coolantStatus"]["unsupported"]["air"].is_null());
    let posted = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    assert_eq!(posted["export"]["eligible"], true, "{posted}");
    let url = posted["files"][0]["url"].as_str().unwrap();
    let bytes = response_bytes(
        request("GET", url, "", Body::empty(), None).await,
        StatusCode::OK,
    )
    .await;
    assert!(
        String::from_utf8(bytes)
            .unwrap()
            .lines()
            .any(|line| line == "M7")
    );
}

#[tokio::test]
async fn explicit_unsupported_coolant_blocks_verification_and_names_the_operation() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let snapshot = job.settings(json!({"coolant":"air"}), rev(&initial)).await;
    let status = &snapshot["settings"]["coolantStatus"];
    assert_eq!(status["value"], "air");
    assert!(status["unsupported"]["air"].is_string(), "{status}");
    let face = facing(&snapshot);
    assert_eq!(face["params"]["coolant"]["value"], "air");
    let finding = snapshot["readiness"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|issue| issue["kind"] == "unsupported_coolant" && issue["target"]["op"] == face["id"])
        .expect("typed coolant readiness blocker");
    assert_eq!(finding["postDisposition"], "resolve");
    assert!(
        finding["text"]
            .as_str()
            .unwrap()
            .starts_with(face["name"].as_str().unwrap())
    );
    let report = job.verify(rev(&snapshot)).await;
    assert!(report["problems"].as_array().unwrap().iter().any(|issue| {
        issue["kind"] == "unsupported_coolant"
            && issue["op"] == face["id"]
            && issue["severity"] == "error"
    }));
}

#[tokio::test]
async fn fixture_put_preserves_operation_scope_and_geometry() {
    let job = Job::cube().await;
    let snapshot = job.plan(1).await;
    let roughing_op = ops(&snapshot)
        .find(|op| op["kind"] == "rough3d")
        .expect("automatic roughing");
    assert_eq!(roughing_op["status"], "generated", "{roughing_op}");
    let roughing = roughing_op["id"].as_str().unwrap();
    let enabled = job
        .edit(
            "PATCH",
            &format!("/ops/{roughing}"),
            json!({"enabled": true}),
            rev(&snapshot),
        )
        .await;
    let update = job
        .edit(
            "PUT",
            "/fixtures",
            json!({"items":[{
                "id":"outer-box","name":"Workholding cover","kind":"box",
                "min":[-100,-100,-50],"max":[100,100,20],"appliesTo":[roughing]
            }]}),
            rev(&enabled),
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
    assert_ne!(job.verify(rev(&snapshot)).await["programEmpty"], true);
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
    assert_eq!(op_by_id(&restored, roughing)["status"], "generated");
    assert_eq!(restored["fixtures"]["items"], json!([]));
}

#[tokio::test]
async fn setup_sheet_names_work_frame_and_planned_operations() {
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
    let snapshot = job.plan(rev(&edit)).await;
    assert_eq!(snapshot["programEmpty"], false);
    let touch_off = "Z0 = stock top, X0 Y0 = front-left corner of stock";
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
async fn rest_kinds_are_editable_and_pencil_reports_an_invalid_face() {
    let kinds = get("/api/operation-kinds").await;
    for id in ["rest", "restRough", "pencil"] {
        let entry = kinds
            .as_array()
            .unwrap()
            .iter()
            .find(|kind| kind["id"] == id)
            .unwrap();
        assert_ne!(entry["available"], false);
        let fields = entry["editableParams"].as_array().unwrap();
        for key in [
            "restSource",
            "referenceDiameter",
            "containment",
            "avoid",
            "height",
        ] {
            assert!(fields.iter().any(|field| field == key), "{id}: {key}");
        }
        assert!(!fields.iter().any(|field| field == "boundary"));
    }
    let flat = kinds
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == "flatFinish")
        .unwrap();
    assert_ne!(flat["available"], false, "flatFinish has a strategy");
    let wall = kinds
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == "wallFinish")
        .unwrap();
    assert_ne!(wall["available"], false, "wallFinish has a strategy");
    let fields = wall["editableParams"].as_array().unwrap();
    for key in ["cutDirection", "leaveWalls", "leaveFloors", "springPasses"] {
        assert!(fields.iter().any(|field| field == key), "{key}: {fields:?}");
    }
    let slot = kinds
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == "slot")
        .unwrap();
    assert_ne!(slot["available"], false, "slot has a strategy");
    let fields = slot["editableParams"].as_array().unwrap();
    for key in [
        "stepdown",
        "stepover",
        "leaveWalls",
        "leaveFloors",
        "floorZ",
        "chipClearance",
    ] {
        assert!(fields.iter().any(|field| field == key), "{key}: {fields:?}");
    }
    for key in ["radialEngagementPct", "cutDirection"] {
        assert!(
            !fields.iter().any(|field| field == key),
            "{key}: {fields:?}"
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
        "roughingStepdown",
        "roughingStepover",
        "roughingFeed",
    ] {
        assert!(fields.iter().any(|field| field == key), "{key}: {fields:?}");
    }
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = &initial["setups"][0]["id"];
    json_request(
        "POST",
        &job.path("/ops"),
        json!({"kind":"flatFinish","setup":setup,"targets":{"faces":["face-9999"]}}),
        Some(1),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(rev(&get(&job.route).await), 1);

    let committed = json_request(
        "POST",
        &job.path("/ops"),
        json!({"kind":"pencil","setup":setup,"targets":{"faces":["face-9999"]}}),
        Some(1),
        StatusCode::OK,
    )
    .await;
    assert_eq!(rev(&committed), 2);
    assert_eq!(committed["op"]["status"], "refused");
    assert!(
        committed["op"]["reason"]
            .as_str()
            .unwrap()
            .contains("Face 9999")
    );
}

#[tokio::test]
async fn slot_strategy_reports_corners_and_accepts_allowance_edits() {
    let (job, snapshot) = bracket().await;
    let slot = ops(&snapshot)
        .find(|op| op["kind"] == "slot" && op["name"] == "Mill 12 mm slot")
        .unwrap();
    assert_eq!(slot["status"], "generated", "{slot}");
    let id = slot["id"].as_str().unwrap();
    let corners = slot["readouts"]["slot"]["leftovers"].as_array().unwrap();
    assert_eq!(corners.len(), 2, "{slot}");
    for corner in corners {
        assert!(corner["remainingMm"].as_f64().is_some_and(|mm| mm > 0.0));
        assert!(
            snapshot["readiness"]["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|note| {
                    note["kind"] == "left"
                        && note["target"]["op"] == id
                        && note["target"]["wallLeftover"] == corner["name"]
                }),
            "{corner}"
        );
    }

    let params = json!({"leaveFloors":0.10,"chipClearance":false});
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":params}),
            rev(&snapshot),
        )
        .await;
    let snapshot = job.plan(rev(&edit)).await;
    let slot = op_by_id(&snapshot, id);
    assert_eq!(slot["status"], "generated", "{slot}");
    assert_params(slot, &params);
    assert_eq!(slot["readouts"]["slot"]["floorAllowanceMm"], 0.10);
}

#[tokio::test]
async fn empty_program_is_explicit_in_every_workbench_view() {
    const MESSAGE: &str = chipwise_cam::NO_TOOLPATHS;
    let job = Job::cube().await;
    let mut snapshot = job.plan(1).await;
    let floor = ops(&snapshot)
        .find(|op| op["kind"] == "flatFinish" && op["status"] == "generated")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // Keep the floor enabled as an authored choice when its facing pass is removed.
    let enabled = job
        .edit(
            "PATCH",
            &format!("/ops/{floor}"),
            json!({"enabled": true}),
            rev(&snapshot),
        )
        .await;
    snapshot = job.plan(rev(&enabled)).await;
    let planned: Vec<_> = ops(&snapshot)
        .filter(|op| op["id"] != floor && op["enabled"] == true && op["status"] != "unavailable")
        .map(|op| op["id"].as_str().unwrap().to_owned())
        .collect();
    assert!(!planned.is_empty());
    for id in planned {
        let edit = job
            .edit(
                "PATCH",
                &format!("/ops/{id}"),
                json!({"enabled": false}),
                rev(&snapshot),
            )
            .await;
        snapshot = job.plan(rev(&edit)).await;
    }
    let revision = rev(&snapshot);
    assert_eq!(snapshot["programEmpty"], true);
    assert_eq!(snapshot["programMessage"], MESSAGE);
    let floor = op_by_id(&snapshot, &floor);
    assert_eq!(floor["enabled"], true);
    assert_eq!(floor["status"], "refused", "{floor}");
    assert_eq!(floor["refusal"]["code"], "finish_stock", "{floor}");
    assert!(
        ops(&snapshot)
            .filter(|op| op["id"] != floor["id"])
            .all(|op| op["status"] == "disabled")
    );

    assert_eq!(get(&job.path("/toolpaths")).await["ops"], json!([]));
    let simulation = get(&job.path("/sim")).await;
    assert_eq!(simulation["programEmpty"], true);
    assert_eq!(simulation["programMessage"], MESSAGE);
    assert!(simulation["volume"].is_null());

    let checked = job.verify(revision).await;
    assert_eq!(checked["programEmpty"], true);
    assert_eq!(checked["programMessage"], MESSAGE);
    assert_eq!(checked["problems"], json!([]));
    assert!(checked["deviationMesh"].is_null());
    let accepted = json_request(
        "POST",
        &job.path("/verify"),
        json!({}),
        Some(revision),
        StatusCode::ACCEPTED,
    )
    .await;
    assert_eq!(accepted["programMessage"], MESSAGE);

    for (method, tail) in [
        ("GET", "/verify/stock"),
        ("GET", "/sim/volume"),
        ("POST", "/post"),
    ] {
        let body = if method == "POST" {
            json!({})
        } else {
            Value::Null
        };
        let error = json_request(
            method,
            &job.path(tail),
            body,
            Some(revision),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
        assert_eq!(error["error"], MESSAGE);
    }
    let response = json_request(
        "GET",
        &job.path("/posted/empty/cube.ngc"),
        Value::Null,
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    assert_eq!(response["error"], "Unknown posted file");

    let sheet = get(&job.path("/setup-sheet.json")).await;
    assert_eq!(sheet["status"]["sentences"][0], MESSAGE);
    for path in ["/setup-sheet.html", "/setup-sheet.txt"] {
        let body = request("GET", &job.path(path), "", Body::empty(), None).await;
        let bytes = response_bytes(body, StatusCode::OK).await;
        assert!(
            String::from_utf8(bytes).unwrap().contains(MESSAGE),
            "{path}"
        );
    }
}

#[test]
fn cli_post_refuses_operations_without_a_strategy() {
    let directory = tempfile::tempdir().unwrap();
    let step = directory.path().join("cube.step");
    let job_file = directory.path().join("cube.json");
    let program = directory.path().join("cube.ngc");
    fs::write(&step, CUBE).unwrap();
    let part = chipwise_cam::analyse_step(CUBE).unwrap();
    let mut job = chipwise_cam::plan(&part, chipwise_cam::Job::default())
        .unwrap()
        .job;
    job.operations.push(chipwise_cam::Operation {
        id: "3c1275d1-1008-407e-ba03-abb216640731".into(),
        setup: job.setups[0].id.clone(),
        kind: "test_unknown_operation".into(),
        targets: Some(Default::default()),
        ..Default::default()
    });
    fs::write(&job_file, serde_json::to_vec(&job).unwrap()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_chipwise-cam"))
        .arg("post")
        .arg(step)
        .arg("--job")
        .arg(job_file)
        .arg("--out")
        .arg(&program)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("has no strategy yet"));
    assert!(!program.exists());
}

#[tokio::test]
async fn old_job_engine_fields_are_ignored_on_restore() {
    let job = Job::cube().await;
    let baseline = job.plan(1).await;
    let mut saved = get(&job.path("/file")).await;
    saved["engine"]["engine"] = json!("next");
    saved["engine"]["operations"][0]["engine"] = json!("old");
    let restored = job.edit("PUT", "/file", saved, 1).await;
    let snapshot = job.plan(rev(&restored)).await;
    assert_eq!(snapshot["programEmpty"], baseline["programEmpty"]);
    let saved_again = get(&job.path("/file")).await;
    assert!(saved_again["engine"].get("engine").is_none());
    assert!(
        saved_again["engine"]["operations"][0]
            .get("engine")
            .is_none()
    );
}

#[tokio::test]
async fn readiness_names_operations_without_a_strategy_until_disabled() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let id = "3c1275d1-1008-407e-ba03-abb216640731";
    let mut saved = get(&job.path("/file")).await;
    saved["engine"]["operations"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id": id,
            "setup": initial["setups"][0]["id"],
            "kind": "test_unknown_operation",
            "targets": {},
            "enabled": false,
        }));
    let restored = job.edit("PUT", "/file", saved, rev(&initial)).await;
    let route = format!("/ops/{id}");
    let initial = job.plan(rev(&restored)).await;
    assert_eq!(op_by_id(&initial, id)["status"], "disabled");
    let enabled = job
        .edit("PATCH", &route, json!({"enabled": true}), rev(&initial))
        .await;
    let snapshot = job.plan(rev(&enabled)).await;
    assert_eq!(op_by_id(&snapshot, id)["status"], "unavailable");
    let saved = get(&job.path("/file")).await;
    let restored = job.edit("PUT", "/file", saved, rev(&snapshot)).await;
    let snapshot = job.plan(rev(&restored)).await;
    let finish = op_by_id(&snapshot, id);
    assert_eq!(finish["enabled"], true);
    assert_eq!(finish["status"], "unavailable");
    assert_eq!(finish["refusal"]["code"], "no_strategy");
    assert_eq!(snapshot["readiness"]["state"], "blocked");
    let blocked: Vec<_> = snapshot["readiness"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|blocker| blocker["kind"] == "unavailable")
        .map(|blocker| blocker["target"]["op"].as_str().unwrap())
        .collect();
    assert_eq!(blocked, [id]);

    let disabled = job
        .edit("PATCH", &route, json!({"enabled": false}), rev(&snapshot))
        .await;
    let snapshot = job.plan(rev(&disabled)).await;
    assert!(
        !snapshot["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|blocker| blocker["kind"] == "unavailable")
    );
}
