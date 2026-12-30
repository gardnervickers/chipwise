use crate::common::*;

#[tokio::test]
async fn a_section_samples_its_own_clock_without_changing_the_job_grid() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    let job = Job::cube().await;
    let plan = job.plan(1).await;
    let sim = job.path("/sim?rev=1&resolution=32");
    let initial = get(&sim).await;
    assert_eq!(initial["stockInspection"], true);
    let setup = initial["setup"].as_str().unwrap();
    let volume = &initial["volume"];
    let mid =
        |i: usize| (volume["min"][i].as_f64().unwrap() + volume["max"][i].as_f64().unwrap()) / 2.;
    let top = volume["max"][2].as_f64().unwrap();
    let base = job.path(&format!(
        "/sim/section?rev=1&setup={setup}&plane=XZ&x={}&y={}&z={top}&span=6",
        mid(0),
        mid(1)
    ));
    let section = |clock: usize| format!("{base}&clock={clock}");
    let bytes = |result: &Value| {
        assert_eq!(result["rev"], 1);
        assert_eq!(result["setup"], setup);
        assert_eq!(result["plane"], "XZ");
        assert_eq!(result["source"], "planned");
        let pixels = STANDARD.decode(result["pixels"].as_str().unwrap()).unwrap();
        assert_eq!(
            pixels.len(),
            (result["size"].as_u64().unwrap() as usize).pow(2)
        );
        assert!(pixels.iter().all(|&code| code < 6));
        pixels
    };
    let last = initial["segments"]["count"].as_u64().unwrap() as usize;
    let before = bytes(&get(&section(0)).await);
    let after = bytes(&get(&section(last)).await);
    // Model membership must not change with time. Facing removes the layer
    // at the centre, while part of this section is outside the blank.
    assert!(before.iter().any(|&c| c == 0));
    assert!(before.iter().any(|&c| c == 3));
    assert!(before.iter().zip(&after).any(|(&a, &b)| a == 1 && b == 0));
    assert!(
        before
            .iter()
            .zip(&after)
            .all(|(&a, &b)| a >> 1 == b >> 1 && a >= b)
    );
    assert_eq!(bytes(&get(&section(0)).await), before);
    let current = get(&sim).await;
    assert_eq!(initial["volume"], current["volume"]);
    assert_eq!(initial["stockPitchMm"], current["stockPitchMm"]);
    json_request(
        "GET",
        &section(last + 1),
        Value::Null,
        None,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let id = facing(&plan)["id"].as_str().unwrap();
    let model_top = facing(&plan)["readouts"]["heights"]["levels"]["modelTop"]
        .as_f64()
        .unwrap();
    // The explicit rectangle binds the planned pose clock and exact bounds
    // independently of the pixels. The same rectangle clears after facing.
    let z = model_top + (top - model_top) * 0.5;
    let query = json!({
        "kind": "region",
        "min": [mid(0) - 0.005, mid(1) - 0.005, z],
        "max": [mid(0) + 0.005, mid(1) + 0.005, z],
    });
    let inspect = job.path("/sim/inspect");
    let region = |generation, index, progress| {
        json!({
            "rev": 1, "state": initial["stockState"], "setup": setup, "generation": generation,
            "cursor": {"source":"planned", "index":index, "progress":progress},
            "query": query,
        })
    };
    let start_region = json_request("POST", &inspect, region(1, 0, 0.), None, StatusCode::OK).await;
    assert_eq!(start_region["job"], job.id);
    assert_eq!(start_region["state"], initial["stockState"]);
    assert_eq!(start_region["generation"], 1);
    assert_eq!(start_region["query"], query);
    assert_eq!(
        start_region["result"]["verdict"], "material",
        "{start_region}"
    );
    assert_eq!(start_region["result"]["witness"]["local"][2], json!(z));
    let end_region = json_request(
        "POST",
        &inspect,
        region(2, last - 1, 1.),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(end_region["cursor"]["source"], "planned");
    assert_eq!(end_region["setup"], setup);
    assert_eq!(end_region["result"]["verdict"], "clear", "{end_region}");
    assert!(end_region["result"]["witness"].is_null());
    json_request(
        "POST",
        &inspect,
        region(3, last, 0.),
        None,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let highlighted = get(&format!("{}&op={id}", section(last))).await;
    assert_eq!(highlighted["op"], id);
    assert!(highlighted["wholeCutMm3"].as_f64().unwrap() > 0.);
    let start = get(&format!("{}&op={id}", section(0))).await;
    assert_eq!(start["wholeCutMm3"], highlighted["wholeCutMm3"]);
    assert_eq!(bytes(&start), before);
    let marked = STANDARD
        .decode(highlighted["pixels"].as_str().unwrap())
        .unwrap();
    assert!(marked.iter().any(|b| b & 8 != 0));
    assert!(
        marked
            .iter()
            .zip(&after)
            .all(|(&b, &c)| b & !8 == c && b & 9 != 9)
    );
    json_request(
        "GET",
        &format!("{}&op=unknown", section(last)),
        Value::Null,
        None,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    job.edit("PATCH", &format!("/ops/{id}"), json!({"toolId":"em6"}), 1)
        .await;
    json_request("GET", &section(0), Value::Null, None, StatusCode::CONFLICT).await;
    json_request(
        "POST",
        &inspect,
        region(4, 0, 0.),
        None,
        StatusCode::CONFLICT,
    )
    .await;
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
