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
    let probe = |clock: usize| {
        job.path(&format!(
            "/sim/surface?rev=1&setup={setup}&x={}&y={}&z={model_top}&nx=0&ny=0&nz=1&reach=6&clock={clock}",
            mid(0),
            mid(1)
        ))
    };
    let uncut = get(&probe(0)).await;
    assert_eq!(uncut["rev"], 1);
    assert_eq!(uncut["setup"], setup);
    assert_eq!(uncut["source"], "planned");
    assert_eq!(uncut["state"], "estimated", "{uncut}");
    let thickness = uncut["thicknessMm"].as_f64().unwrap();
    assert!((thickness - (top - model_top)).abs() <= uncut["sampleMm"].as_f64().unwrap());
    let cut = get(&probe(last)).await;
    assert_eq!(cut["state"], "none_detected", "{cut}");
    assert!(cut["thicknessMm"].is_null());
    // An explicit closed section rectangle shares the planned scrub
    // clock. It makes no use of highlighted pixels or the coarse volume.
    let z = model_top + (top - model_top) * 0.5;
    let region = |t: usize| {
        job.path(&format!(
        "/sim/region?rev=1&setup={setup}&minX={}&minY={}&minZ={z}&maxX={}&maxY={}&maxZ={z}&clock={t}",
        mid(0)-0.005,mid(1)-0.005,mid(0)+0.005,mid(1)+0.005,
    ))
    };
    let start_region = get(&region(0)).await;
    assert_eq!(start_region["status"], "material", "{start_region}");
    assert_eq!(start_region["reason"], "interiorPoint");
    assert_eq!(start_region["witness"][2], start_region["min"][2]);
    let end_region = get(&region(last)).await;
    assert_eq!(end_region["source"], "planned");
    assert_eq!(end_region["setup"], setup);
    assert_eq!(end_region["status"], "clear", "{end_region}");
    assert_eq!(end_region["reason"], "covered");
    assert!(end_region["witness"].is_null());
    json_request(
        "GET",
        &region(last + 1),
        Value::Null,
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
    json_request("GET", &probe(0), Value::Null, None, StatusCode::CONFLICT).await;
    json_request("GET", &region(0), Value::Null, None, StatusCode::CONFLICT).await;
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
