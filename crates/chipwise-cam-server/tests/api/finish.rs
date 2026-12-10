//! Finish faces: settings an operator changes reach the planned motion.

use base64::{Engine as _, engine::general_purpose::STANDARD};

use crate::common::*;

/// The cutting moves of one planned operation, as XY runs in its setup's
/// work frame.
async fn cutting_runs(job: &Job, snapshot: &Value, id: &str) -> Vec<(f64, f64)> {
    let op = op_by_id(snapshot, id);
    assert_eq!(op["status"], "generated", "{op}");
    let setup = snapshot["setups"][0]["id"].as_str().unwrap();
    let route = format!("/toolpaths?setup={setup}&ops={}", op["n"]);
    let paths = get(&job.path(&route)).await;
    let path = &paths["ops"][0];
    let bytes = STANDARD.decode(path["segments"].as_str().unwrap()).unwrap();
    let kinds = path["kinds"].as_array().unwrap();
    let runs: Vec<_> = bytes
        .chunks_exact(24)
        .zip(kinds)
        .filter(|(_, kind)| matches!(kind.as_str(), Some("cut" | "feed")))
        .map(|(segment, _)| {
            let at = |i: usize| {
                f64::from(f32::from_le_bytes(
                    segment[4 * i..4 * i + 4].try_into().unwrap(),
                ))
            };
            (at(3) - at(0), at(4) - at(1))
        })
        .filter(|(dx, dy)| dx.hypot(*dy) > 1e-3)
        .collect();
    assert!(!runs.is_empty(), "no cutting moves");
    runs
}

/// The direction most of the cutting runs along across the setup's XY
/// plane, in whole degrees from 0 to 179.
fn row_direction(runs: &[(f64, f64)]) -> usize {
    let mut length = [0.0; 180];
    for (dx, dy) in runs {
        let degrees = dy.atan2(*dx).to_degrees().rem_euclid(180.0).round() as usize % 180;
        length[degrees] += dx.hypot(*dy);
    }
    (0..180)
        .max_by(|a, b| length[*a].total_cmp(&length[*b]))
        .unwrap()
}

/// Of the cutting along X, the share that runs the less common way: near
/// zero when every row runs one way, near a half for zig-zag rows.
fn reversed_share(runs: &[(f64, f64)]) -> f64 {
    let (forward, back) =
        runs.iter()
            .filter(|(dx, dy)| dx.abs() > dy.abs())
            .fold((0.0, 0.0), |(f, b), (dx, _)| {
                if *dx > 0.0 { (f + dx, b) } else { (f, b - dx) }
            });
    f64::min(forward, back) / (forward + back)
}

/// A Parallel finish on the face the cube's own flat finish cuts.
async fn cube_parallel(params: Value) -> (Job, Value, String) {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].as_str().unwrap();
    let flat = ops(&initial).find(|op| op["kind"] == "flatFinish").unwrap();
    let face = flat["targets"]["faces"][0].clone();
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({"kind": "parallel", "setup": setup, "targets": {"faces": [face]},
                "toolId": "em6", "params": params}),
            rev(&initial),
        )
        .await;
    let id = added["op"]["id"].as_str().unwrap().to_owned();
    (job, added, id)
}

#[tokio::test]
async fn parallel_finish_lays_its_rows_at_the_pass_angle() {
    let (job, added, id) = cube_parallel(json!({"stepover": 2, "stickout": 25})).await;
    let mut revision = rev(&added);
    let mut directions = Vec::new();
    for angle in [0, 90, 30] {
        let edited = job
            .edit(
                "PATCH",
                &format!("/ops/{id}"),
                json!({"params": {"passAngle": angle}}),
                revision,
            )
            .await;
        revision = rev(&edited);
        let snapshot = job.plan(revision).await;
        let op = op_by_id(&snapshot, &id);
        assert_eq!(op["params"]["passAngle"]["value"], angle, "{op}");
        directions.push(row_direction(&cutting_runs(&job, &snapshot, &id).await));
    }
    assert_eq!(directions, [0, 90, 30]);
}

#[tokio::test]
async fn parallel_finish_rows_run_one_way_or_zig_zag() {
    let (job, added, id) = cube_parallel(json!({"stepover": 2, "stickout": 25})).await;
    let mut revision = rev(&added);
    let mut shares = Vec::new();
    for rows in ["oneWay", "zigzag"] {
        let edited = job
            .edit(
                "PATCH",
                &format!("/ops/{id}"),
                json!({"params": {"linking": rows}}),
                revision,
            )
            .await;
        revision = rev(&edited);
        let snapshot = job.plan(revision).await;
        assert_eq!(op_by_id(&snapshot, &id)["params"]["linking"]["value"], rows);
        shares.push(reversed_share(&cutting_runs(&job, &snapshot, &id).await));
    }
    assert!(shares[0] < 0.1, "one-way rows {shares:?}");
    assert!(shares[1] > 0.3, "zig-zag rows {shares:?}");
}

#[tokio::test]
async fn surface_finishes_take_a_ramp_angle_that_defaults_to_ten_degrees() {
    let manifest = get("/api/manifest").await;
    let kinds = manifest["toolpathKinds"].as_array().unwrap();
    for id in ["parallel", "waterline", "scallop"] {
        let kind = kinds.iter().find(|kind| kind["id"] == id).unwrap();
        let field = kind["schema"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|field| field["key"] == "rampAngle")
            .unwrap_or_else(|| panic!("{id} offers no ramp angle"));
        assert_eq!(field["default"], 10.0, "{id}: {field}");
        assert_ne!(field["tier"], "hidden", "{id}: {field}");
    }

    let (job, added, id) = cube_parallel(json!({"stepover": 2, "stickout": 25})).await;
    let edited = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params": {"rampAngle": 5}}),
            rev(&added),
        )
        .await;
    let snapshot = job.plan(rev(&edited)).await;
    let op = op_by_id(&snapshot, &id);
    assert_eq!(op["status"], "generated", "{op}");
    assert_eq!(op["params"]["rampAngle"]["value"], 5, "{op}");
    assert_eq!(op["params"]["rampAngle"]["source"], "override", "{op}");
}

/// The replay's warnings that a face a finishing toolpath owns keeps stock.
/// A coupon cut in one setup also keeps its sides and bottom in the stock;
/// those faces have no toolpath.
fn skipped(verification: &Value) -> Vec<&Value> {
    verification["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["code"] == "replay.stock_on_face" && problem["op"].is_string())
        .collect()
}

#[tokio::test]
async fn a_floor_finish_warns_of_the_pocket_corners_its_cutter_cannot_reach() {
    let job = Job::upload_step(
        "pocket.step",
        include_bytes!("../../../../cam/fixtures/coupons/pocket.step"),
    )
    .await;
    // The default job finishes the pocket's floor and walls: nothing left.
    let snapshot = job.plan(1).await;
    let verification = job.verify(1).await;
    assert_eq!(skipped(&verification), Vec::<&Value>::new());
    // Without the wall finish, a 10 mm floor cutter cannot reach into the
    // pocket's 3 mm corners: one warning, on the floor finish, at a corner.
    let mut revision = 1;
    let mut floor = String::new();
    for op in ops(&snapshot) {
        let id = op["id"].as_str().unwrap().to_owned();
        let body = match op["kind"].as_str().unwrap() {
            "wallFinish" => json!({"enabled": false}),
            "flatFinish" if op["name"] == "Finish floor Z-5" => {
                floor.clone_from(&id);
                json!({"toolId": "em10"})
            }
            _ => continue,
        };
        revision = rev(&job.edit("PATCH", &format!("/ops/{id}"), body, revision).await);
    }
    assert!(!floor.is_empty());
    let snapshot = job.plan(revision).await;
    assert_eq!(op_by_id(&snapshot, &floor)["status"], "generated");
    let verification = job.verify(revision).await;
    let notes = skipped(&verification);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0]["op"], floor.as_str(), "{}", notes[0]);
    // The 20 x 14 pocket sits in the middle of the 40 x 30 plate.
    let [x, y, _]: [f64; 3] = serde_json::from_value(notes[0]["xyz"].clone()).unwrap();
    let corner = [(10.0, 8.0), (30.0, 8.0), (10.0, 22.0), (30.0, 22.0)]
        .into_iter()
        .map(|(cx, cy)| f64::hypot(x - cx, y - cy))
        .fold(f64::INFINITY, f64::min);
    assert!(corner < 6.0, "{}", notes[0]);
}

#[tokio::test]
async fn a_finish_held_off_part_of_its_face_is_a_located_warning() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let flat = ops(&initial).find(|op| op["kind"] == "flatFinish").unwrap();
    let id = flat["id"].as_str().unwrap();
    // Facing leaves the finish a skim thinner than the replay resolves;
    // leave it more to take.
    let deeper = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params": {"stepdown": 0.6}}),
            rev(&initial),
        )
        .await;
    let facing = facing(&initial)["id"].as_str().unwrap().to_owned();
    let unfaced = job
        .edit(
            "PATCH",
            &format!("/ops/{facing}"),
            json!({"params": {"leaveFloors": 0.6}}),
            rev(&deeper),
        )
        .await;
    let whole = job.plan(rev(&unfaced)).await;
    assert_eq!(
        op_by_id(&whole, id)["status"],
        "generated",
        "{}",
        op_by_id(&whole, id)["reason"]
    );
    let verification = job.verify(rev(&unfaced)).await;
    assert_eq!(skipped(&verification), Vec::<&Value>::new());
    // Keep the finish inside a strip of its face.
    let containment = json!({"minX": 0.0, "maxX": 10.0, "minY": 0.0, "maxY": 20.0});
    let edited = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params": {"containment": containment}}),
            rev(&unfaced),
        )
        .await;
    let planned = job.plan(rev(&edited)).await;
    assert_eq!(
        op_by_id(&planned, id)["status"],
        "generated",
        "{}",
        op_by_id(&planned, id)["reason"]
    );
    let verification = job.verify(rev(&edited)).await;
    let notes = skipped(&verification);
    assert_eq!(notes.len(), 1, "{}", verification["problems"]);
    assert_eq!(notes[0]["op"], id);
    assert_eq!(notes[0]["severity"], "warning");
    assert!(notes[0]["xyz"].is_array(), "{}", notes[0]);
    // The face it is on is named for the workbench to outline.
    assert!(notes[0]["faces"].as_array().is_some_and(|faces| !faces.is_empty()));
    // A warning, not a danger: nothing on the timeline or blocking the post.
    let snapshot = job.plan(rev(&edited)).await;
    assert!(
        snapshot["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|issue| issue["kind"] != "left"),
        "{}",
        snapshot["readiness"]
    );
}

