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
        } else {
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
