use crate::common::*;

#[tokio::test]
async fn simulator_loads_follow_playback_and_reject_stale_versions() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let id = facing(&initial)["id"].as_str().unwrap();
    assert_facing_loads(&job, &initial, 1, "fm25", "T31").await;
    job.edit("PATCH", &format!("/ops/{id}"), json!({"toolId":"em6"}), 1)
        .await;
    let changed = job.plan(2).await;
    assert_facing_loads(&job, &changed, 2, "em6", "T4").await;
    for query in ["rev=1", "rev=2&built=999"] {
        json_request(
            "GET",
            &job.path(&format!("/sim/loads?{query}")),
            Value::Null,
            None,
            StatusCode::CONFLICT,
        )
        .await;
    }
}

async fn assert_facing_loads(job: &Job, plan: &Value, rev: u64, tool: &str, number: &str) {
    let face = facing(plan);
    assert_eq!(face["toolId"], tool);
    let playback = get(&job.path(&format!("/sim?rev={rev}&resolution=32"))).await;
    let operation = playback["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == face["id"])
        .expect("facing playback");
    assert_eq!(operation["tool"], number);
    let t0 = operation["t0"].as_f64().unwrap();
    let t1 = operation["t1"].as_f64().unwrap();
    let report = get(&job.path(&format!("/sim/loads?rev={rev}"))).await;
    assert_eq!(report["rev"], rev);
    let samples = report["samples"].as_array().unwrap();
    let mut end = 0.;
    let mut cutting = false;
    let mut reasons = std::collections::BTreeSet::new();
    for sample in samples {
        let start = sample["start_s"].as_f64().unwrap();
        assert!(start >= end, "{sample} after {end}");
        end = sample["end_s"].as_f64().unwrap();
        assert!(end > start);
        if let Some(reason) = sample["reason"].as_str() {
            if start >= t0 && end <= t1 {
                assert_ne!(
                    reason, "Stock grid cannot resolve the cutting depth",
                    "{tool}: {sample}"
                );
            }
            reasons.insert(reason);
            assert!(sample["force_n"].is_null() && sample["spindle_pct"].is_null());
            assert_eq!(sample.get("thrust_n"), Some(&Value::Null));
        } else {
            assert!(sample["thrust_n"].as_f64().unwrap() >= 0.0);
            cutting |= start >= t0
                && end <= t1
                && sample["force_n"].as_f64().unwrap() > 0.
                && sample["spindle_pct"].as_f64().unwrap() > 0.;
        }
    }
    assert!(
        cutting,
        "no {tool} facing load among {} samples: {reasons:?}",
        samples.len()
    );
    assert!((end - playback["total"].as_f64().unwrap()).abs() < 1e-7);
}

#[tokio::test]
async fn drill_feed_in_playback_has_positive_thrust_and_spindle_load() {
    let job = Job::upload_step(
        "drilled-plate.step",
        include_bytes!("../../../../cam/fixtures/coupons/drilled-plate.step"),
    )
    .await;
    let plan = job.plan(1).await;
    let drill = ops(&plan)
        .find(|op| op["holeCycle"] == "drill")
        .expect("automatic drilling operation");
    let playback = get(&job.path("/sim?rev=1&resolution=32")).await;
    let operation = playback["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == drill["id"])
        .expect("drill playback");
    let t0 = operation["t0"].as_f64().unwrap();
    let t1 = operation["t1"].as_f64().unwrap();
    let report = get(&job.path("/sim/loads?rev=1")).await;
    assert_eq!(report["stockPitchMm"], playback["stockPitchMm"]);
    let mut reasons = std::collections::BTreeSet::new();
    let mut engaged = false;
    for sample in report["samples"].as_array().unwrap() {
        assert_ne!(
            sample["reason"],
            "Stock grid cannot resolve the cutting depth"
        );
        if sample["start_s"].as_f64().unwrap() < t0 || sample["end_s"].as_f64().unwrap() > t1 {
            continue;
        }
        if let Some(reason) = sample["reason"].as_str() {
            reasons.insert(reason);
            assert_eq!(sample.get("thrust_n"), Some(&Value::Null));
        } else {
            engaged |= sample["thrust_n"].as_f64().unwrap() > 0.0
                && sample["force_n"].as_f64().unwrap() > 0.0
                && sample["spindle_pct"].as_f64().unwrap() > 0.0;
        }
    }
    assert!(
        engaged,
        "no thrust or spindle load for {operation}: {reasons:?}"
    );
}
