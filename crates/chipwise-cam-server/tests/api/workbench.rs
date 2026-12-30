use crate::common::*;

#[tokio::test]
async fn planar_picks_keep_their_support_beyond_the_display_precision() {
    let step = std::str::from_utf8(CUBE)
        .unwrap()
        .replace("25.4", "25.4032");
    let job = Job::upload_empty("fractional.step", step.as_bytes()).await;
    job.plan(1).await;
    let features = get(&job.path("/features")).await;
    let faces = features.as_array().unwrap();
    let top = faces.iter().find(|f| f["looks"] == "up").unwrap();
    assert_eq!(top["z"], 25.4);
    assert_eq!(top["normal"], json!([0., 0., 1.]));
    assert_eq!(top["planePoint"], json!([12.7016, 12.7016, 25.4032]));
    let side = faces
        .iter()
        .find(|f| f["normal"] == json!([-1., 0., 0.]))
        .unwrap();
    assert_eq!(side["planePoint"], json!([0., 12.7016, 12.7016]));
}

/// The manifest describes every toolpath kind and how features are addressed.
#[tokio::test]
async fn manifest_lists_kinds_features_and_entities() {
    let manifest = get("/api/manifest").await;
    assert!(!manifest["toolpathKinds"].as_array().unwrap().is_empty());
    for kind in manifest["featureKinds"].as_array().unwrap() {
        assert!(matches!(
            kind["address"].as_str(),
            Some("features" | "faces" | "edges")
        ));
    }
    for entity in ["stock", "machine", "fixture", "setup"] {
        assert!(
            manifest["entityKinds"][entity]["fields"].is_array(),
            "{entity}"
        );
    }
}

#[tokio::test]
async fn adding_a_toolpath_and_editing_settings_is_one_undo_step() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].as_str().unwrap().to_owned();
    let before = ops(&initial).count();
    let mut commands =
        vec![json!({"action":"add", "body":{"kind":"facing","setup":setup,"toolId":"em6"}})];
    let adds = commands.len();
    commands.push(json!({"action":"settings", "body":{"coolant":"flood"}}));
    let applied = job
        .edit("POST", "/commands", json!({"commands": commands}), 1)
        .await;
    let added = applied["op"]["id"].as_str().expect("the added toolpath");
    let planned = job.plan(2).await;
    assert_eq!(ops(&planned).count(), before + adds);
    assert!(ops(&planned).any(|op| op["id"] == added));
    assert_eq!(planned["settings"]["coolant"], "flood");
    assert_eq!(planned["history"]["undo"], "Apply changes");
    // Replaying the batch against the old revision is refused, so it
    // cannot be added twice.
    json_request(
        "POST",
        &job.path("/commands"),
        json!({"commands": commands}),
        Some(1),
        StatusCode::CONFLICT,
    )
    .await;

    let undo = json_request(
        "POST",
        "/api/undo",
        json!({"jobId": job.id, "rev": 2}),
        None,
        StatusCode::OK,
    )
    .await;
    let restored = job.plan(rev(&undo)).await;
    assert_eq!(ops(&restored).count(), before);
    assert_eq!(
        restored["settings"]["coolant"],
        initial["settings"]["coolant"]
    );
}

/// A bad command rejects the whole batch and leaves the job untouched.
#[tokio::test]
async fn commands_are_all_or_nothing() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let route = job.path("/commands");
    for body in [
        json!({"commands": []}),
        json!({"commands": [{"action":"settings","body":{"coolant":"flood"}}, {"action":"post","body":{}}]}),
        json!({"commands": [{"action":"settings","body":{"coolant":"flood"}}, {"action":"delete","target":"missing"}]}),
    ] {
        json_request(
            "POST",
            &route,
            body,
            Some(1),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    let after = job.plan(1).await;
    assert_eq!(rev(&after), 1);
    assert_eq!(after["settings"]["coolant"], initial["settings"]["coolant"]);
    json_request(
        "POST",
        &route,
        json!({"commands": [{"action":"settings","body":{"coolant":"flood"}}]}),
        Some(0),
        StatusCode::CONFLICT,
    )
    .await;
}

/// Readiness, refusals and verification findings arrive as one list.
#[tokio::test]
async fn issues_list_the_job_in_one_place() {
    let job = Job::cube().await;
    job.verify(1).await;
    let snapshot = job.plan(1).await;
    let report = get(&job.path("/issues")).await;
    assert_eq!(report["rev"], 1);
    assert_eq!(report["verified"], true);
    let issues = report["issues"].as_array().unwrap();
    let blockers = snapshot["readiness"]["blockers"].as_array().unwrap().len();
    assert_eq!(
        issues.iter().filter(|i| i["source"] == "readiness").count(),
        blockers
    );
    for issue in issues {
        assert!(matches!(
            issue["severity"].as_str(),
            Some("blocks-post" | "warn" | "info")
        ));
        assert!(issue["text"].as_str().is_some_and(|t| !t.is_empty()));
    }
}

/// Distinct inherited kinematics and overridden limits travel with the job
/// even after the source record is edited or deleted.
#[tokio::test]
async fn saved_machines_carry_their_overrides_into_a_job() {
    let three = "generic-mill";
    let rotary = "xyza-table";
    let flat_route = "/api/shop/machines/test-saved-three";
    let rotary_route = "/api/shop/machines/test-saved-rotary";
    let flat_input = json!({"name":"Bench mill","base":three,"rpmMax":6000.0,"maxFeed":3000.0});
    let rotary_input = json!({"name":"Rotary mill","base":rotary,"cornerBlendMm":0.025});
    json_request("POST", flat_route, flat_input.clone(), None, StatusCode::OK).await;
    let saved = json_request(
        "POST",
        rotary_route,
        rotary_input.clone(),
        None,
        StatusCode::OK,
    )
    .await;

    let machine = |id: &str| {
        saved["machines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .unwrap()
    };
    let flat = machine("test-saved-three");
    let indexed = machine("test-saved-rotary");
    assert_eq!(flat["mine"], true);
    assert!(flat["rotaryAxes"].is_null());
    assert!(flat["travelX"].is_number());
    assert_eq!(indexed["rotaryAxes"], json!(["A"]));
    assert_eq!(indexed["overrides"]["cornerBlendMm"], 0.025);
    assert_eq!(flat["rpmMax"], 6000.0);
    let flat_version = flat["version"].as_str().unwrap();
    let rotary_version = indexed["version"].as_str().unwrap();

    json_request(
        "POST",
        flat_route,
        flat_input.clone(),
        None,
        StatusCode::CONFLICT,
    )
    .await;
    json_request(
        "PUT",
        flat_route,
        json!({"name":"Bad travel","base":three,"travelX":9000.0}),
        None,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    json_request(
        "PUT",
        flat_route,
        rotary_input.clone(),
        None,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    json_request(
        "POST",
        "/api/shop/machines/xyza-table",
        rotary_input.clone(),
        None,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    json_request(
        "DELETE",
        "/api/shop/machines/xyza-table",
        Value::Null,
        None,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;

    let job = Job::cube().await;
    job.plan(1).await;
    let flat = job
        .settings(json!({"machine":{"select":"test-saved-three"}}), 1)
        .await;
    let machine = &flat["settings"]["machine"];
    // Selection used the server's actual saved record after the rejected writes.
    assert_eq!(machine["shopId"], "test-saved-three");
    assert_eq!(machine["shopName"], "Bench mill");
    assert_eq!(machine["profileId"], three);
    assert_eq!(machine["rpmMax"], 6000.0);
    assert_eq!(machine["maxFeed"], 3000.0);

    let indexed = job
        .settings(
            json!({"machine":{"select":"test-saved-rotary"}}),
            rev(&flat),
        )
        .await;
    assert!(indexed["planError"].is_null(), "{}", indexed["planError"]);
    let snapshot = &indexed["settings"]["machine"];
    assert_eq!(snapshot["profileId"], rotary);
    assert_eq!(snapshot["shopId"], "test-saved-rotary");
    assert_eq!(snapshot["cornerBlendMm"], 0.025);
    assert!(snapshot["rpmMax"].is_null());
    let file = get(&job.path("/file")).await;
    assert_eq!(file["settings"]["machine"], *snapshot);
    assert_eq!(file["engine"]["machine"], rotary);
    assert_eq!(file["engine"]["machine_overrides"]["cornerBlendMm"], 0.025);

    let updated = json_request(
        "PUT", rotary_route, json!({"name":"Newer settings","base":rotary,"cornerBlendMm":"unbounded","version":rotary_version}),
        None, StatusCode::OK,
    ).await;
    json_request(
        "DELETE",
        &format!("{rotary_route}?version={rotary_version}"),
        Value::Null,
        None,
        StatusCode::CONFLICT,
    )
    .await;
    let version = updated["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "test-saved-rotary")
        .unwrap()["version"]
        .as_str()
        .unwrap();
    let after = json_request(
        "DELETE",
        &format!("{rotary_route}?version={version}"),
        Value::Null,
        None,
        StatusCode::OK,
    )
    .await;
    assert!(
        after["machines"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["id"] != "test-saved-rotary")
    );
    json_request(
        "PUT",
        rotary_route,
        rotary_input,
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    json_request(
        "PATCH",
        &job.path("/settings"),
        json!({"machine":{"select":"test-saved-rotary"}}),
        Some(rev(&indexed)),
        StatusCode::NOT_FOUND,
    )
    .await;
    assert_eq!(
        get(&job.path("/file")).await["settings"]["machine"],
        *snapshot
    );

    drop(job);
    let reopened = Job::upload("test-cube.step", CUBE, Some(file)).await;
    assert_eq!(reopened.plan(1).await["settings"]["machine"], *snapshot);
    let builtin = reopened
        .settings(json!({"machine":{"select":three}}), 1)
        .await;
    let builtin = &builtin["settings"]["machine"];
    assert_eq!(builtin["profileId"], three);
    assert!(builtin["shopId"].is_null());
    assert!(builtin["cornerBlendMm"].is_null());
    json_request(
        "DELETE",
        &format!("{flat_route}?version={flat_version}"),
        Value::Null,
        None,
        StatusCode::OK,
    )
    .await;
}

/// Toolpaths made so far are served only for the revision being planned:
/// once the plan is published they come from /toolpaths, and another
/// revision is a conflict.
#[tokio::test]
async fn built_toolpaths_follow_the_revision_being_planned() {
    let job = Job::cube().await;
    job.plan(1).await;
    let built = get(&job.path("/built?rev=1")).await;
    assert_eq!(built["ops"], json!([]));
    // An in-flight partial manifest must never receive the published
    // volume of the same revision.
    for endpoint in ["sim", "sim/volume"] {
        json_request(
            "GET",
            &job.path(&format!("/{endpoint}?rev=1&built=1")),
            Value::Null,
            None,
            StatusCode::CONFLICT,
        )
        .await;
    }
    json_request(
        "GET",
        &job.path("/built?rev=7"),
        Value::Null,
        None,
        StatusCode::CONFLICT,
    )
    .await;
}
