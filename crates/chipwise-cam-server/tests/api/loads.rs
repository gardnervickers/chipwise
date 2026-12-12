use crate::common::*;

#[tokio::test]
async fn simulator_loads_follow_playback_and_reject_stale_versions() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let id = facing(&initial)["id"].as_str().unwrap();
    job.edit("PATCH", &format!("/ops/{id}"), json!({"toolId":"em6"}), 1)
        .await;
    job.plan(2).await;
    let playback = get(&job.path("/sim?rev=2&resolution=32")).await;
    let report = get(&job.path("/sim/loads?rev=2")).await;
    assert_eq!(report["rev"], 2);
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
            reasons.insert(reason);
            assert!(sample["force_n"].is_null() && sample["spindle_pct"].is_null());
        } else {
            cutting |= sample["force_n"].as_f64().unwrap() > 0.
                && sample["spindle_pct"].as_f64().unwrap() > 0.;
        }
    }
    assert!(
        cutting,
        "no cutting load among {} samples: {reasons:?}",
        samples.len()
    );
    assert!((end - playback["total"].as_f64().unwrap()).abs() < 1e-7);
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
