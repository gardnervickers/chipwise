//! Finish faces: settings an operator changes reach the planned motion.

use base64::{Engine as _, engine::general_purpose::STANDARD};

use crate::common::*;

/// The direction most of an operation's cutting runs along across the
/// setup's XY plane, in whole degrees from 0 to 179.
async fn row_direction(job: &Job, snapshot: &Value, id: &str) -> usize {
    let op = op_by_id(snapshot, id);
    assert_eq!(op["status"], "generated", "{op}");
    let setup = snapshot["setups"][0]["id"].as_str().unwrap();
    let route = format!("/toolpaths?setup={setup}&ops={}", op["n"]);
    let paths = get(&job.path(&route)).await;
    let path = &paths["ops"][0];
    let bytes = STANDARD.decode(path["segments"].as_str().unwrap()).unwrap();
    let kinds = path["kinds"].as_array().unwrap();
    let mut length = [0.0; 180];
    for (segment, kind) in bytes.chunks_exact(24).zip(kinds) {
        if !matches!(kind.as_str(), Some("cut" | "feed")) {
            continue;
        }
        let at = |i: usize| {
            f64::from(f32::from_le_bytes(
                segment[4 * i..4 * i + 4].try_into().unwrap(),
            ))
        };
        let (dx, dy) = (at(3) - at(0), at(4) - at(1));
        let run = dx.hypot(dy);
        if run < 1e-3 {
            continue;
        }
        let degrees = dy.atan2(dx).to_degrees().rem_euclid(180.0).round() as usize % 180;
        length[degrees] += run;
    }
    assert!(length.iter().sum::<f64>() > 0.0, "no cutting moves");
    (0..180)
        .max_by(|a, b| length[*a].total_cmp(&length[*b]))
        .unwrap()
}

#[tokio::test]
async fn parallel_finish_lays_its_rows_at_the_pass_angle() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].as_str().unwrap();
    // The face the cube's own flat finish cuts.
    let flat = ops(&initial).find(|op| op["kind"] == "flatFinish").unwrap();
    let face = flat["targets"]["faces"][0].clone();
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({"kind": "parallel", "setup": setup, "targets": {"faces": [face]},
                "toolId": "em6", "params": {"stepover": 2, "stickout": 25}}),
            rev(&initial),
        )
        .await;
    let id = added["op"]["id"].as_str().unwrap().to_owned();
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
        directions.push(row_direction(&job, &snapshot, &id).await);
    }
    assert_eq!(directions, [0, 90, 30]);
}
