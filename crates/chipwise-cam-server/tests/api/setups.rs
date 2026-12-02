use crate::common::*;

#[tokio::test]
async fn default_bracket_flip_posts_and_replays_both_setups() {
    let job = Job::sample("bracket").await;
    let sheet = assert_default_flip(&job, "Bracket").await;
    let flip = &sheet["setups"][1];
    let datums = ["X0 end stop", "Y0 fixed jaw", "Z0 top of parallels"];
    assert_eq!(flip["origin"], datums.join("\n"));
    let touch_off = flip["hold"]
        .as_array()
        .unwrap()
        .iter()
        .find(|fact| fact["label"] == "Touch off")
        .unwrap();
    assert_eq!(
        touch_off["value"],
        "X0 = the part-facing side of the end stop, Y0 = the fixed jaw's contact plane, \
         Z0 = the common top of the seating parallels"
    );

    let response = request("GET", &job.path("/setup-sheet.txt"), "", "", None).await;
    let text = String::from_utf8(response_bytes(response, StatusCode::OK).await).unwrap();
    let (_, run_order) = text.split_once("RUN ORDER\n").unwrap();
    let run_order = run_order.split_once("\n\n").unwrap().0;
    assert!(run_order.contains("G54 stock FL, Z0 top"), "{run_order}");
    assert!(run_order.contains("G55 X0 end stop"), "{run_order}");
    for datum in datums {
        assert!(run_order.contains(datum), "{run_order}");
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
    let step = include_bytes!("../../../../cam/fixtures/challenge-16653068502039449290.step");
    assert_default_flip(&Job::upload_step(name, step).await, "Challenge").await;
}

async fn assert_default_flip(job: &Job, name: &str) -> Value {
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
    let sheet_text = sheet.to_string().to_lowercase();
    for text in ["180", "axis", "machined face", "g55", "stop", "touch off"] {
        assert!(sheet_text.contains(text), "Setup sheet is missing {text}");
    }
    sheet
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
