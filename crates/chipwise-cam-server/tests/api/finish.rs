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
