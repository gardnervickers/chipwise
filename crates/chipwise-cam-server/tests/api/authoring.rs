use super::common::*;

fn engine_op<'a>(file: &'a Value, id: &str) -> &'a Value {
    file["engine"]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == id)
        .unwrap_or_else(|| panic!("operation {id} in the saved file"))
}

fn pins<'a>(file: &'a Value, id: &str) -> &'a Value {
    &file["ops"][id]["params"]
}

/// Reopen a saved file with its STEP, the way the workbench imports one.
async fn reopen(file: Value) -> Job {
    let permit = ACTIVE_JOBS.acquire().await.unwrap();
    let mut data = format!(
        "--step-boundary\r\nContent-Disposition: form-data; name=\"saved\"\r\nContent-Type: application/json\r\n\r\n{file}\r\n--step-boundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"test-cube.step\"\r\nContent-Type: application/step\r\n\r\n"
    )
    .into_bytes();
    data.extend_from_slice(CUBE);
    data.extend_from_slice(b"\r\n--step-boundary--\r\n");
    let response = request(
        "POST",
        "/api/jobs",
        "multipart/form-data; boundary=step-boundary",
        data,
        None,
    )
    .await;
    let bytes = response_bytes(response, StatusCode::ACCEPTED).await;
    Job::created(serde_json::from_slice(&bytes).unwrap(), permit, None)
}

#[tokio::test]
async fn manifest_lists_the_nine_commands_and_their_methods() {
    let manifest = get("/api/manifest").await;
    let commands = manifest["commands"].as_array().unwrap();
    let ids: Vec<_> = commands
        .iter()
        .map(|command| command["id"].clone())
        .collect();
    assert_eq!(
        ids,
        [
            "face_stock",
            "clear_material",
            "finish_faces",
            "profile",
            "mill_slot",
            "machine_holes",
            "thread",
            "chamfer",
            "trace"
        ]
    );
    let trace = &commands[8]["methods"];
    assert_eq!(trace[0]["id"], "planar");
    assert_eq!(trace[0]["kind"], "trace");
    assert_eq!(trace[0]["available"], true);
    let holes = commands[5]["methods"].as_array().unwrap();
    assert!(holes.iter().any(|method| method["id"] == "peck"
        && method["kind"] == "peck"
        && method["available"] == true));
    assert!(manifest["toolpathKinds"].is_array());
}

#[tokio::test]
async fn authored_pins_survive_edits_history_and_reopen() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].as_str().unwrap();

    // Planning a fresh job pins nothing but each toolpath's first tool,
    // kept so later edits never swap it.
    let file = get(&job.path("/file")).await;
    assert_eq!(file["engine"]["schema_version"], 2);
    for op in file["engine"]["operations"].as_array().unwrap() {
        assert_eq!(unpinned(op), json!({}), "{op}");
        assert!(op["command"].is_string(), "{op}");
    }

    let drill = job
        .edit(
            "POST",
            "/ops",
            json!({"kind": "peck", "setup": setup, "params": {"peck": 1.5, "dwell": 0}}),
            rev(&initial),
        )
        .await;
    let drill_id = drill["op"]["id"].as_str().unwrap().to_owned();
    let rough = job
        .edit(
            "POST",
            "/ops",
            json!({"kind": "adaptive", "setup": setup,
                "params": {"leaveFloors": 0, "leaveWalls": 0.0, "stepover": 1.2}}),
            rev(&drill),
        )
        .await;
    let rough_id = rough["op"]["id"].as_str().unwrap().to_owned();
    let planned = job.plan(rev(&rough)).await;

    let authored_drill = json!({"peck": 1.5, "dwell": 0});
    let authored_rough = json!({"leaveFloors": 0, "leaveWalls": 0.0, "stepover": 1.2});
    let file = get(&job.path("/file")).await;
    assert_eq!(pins(&file, &drill_id), &authored_drill);
    assert_eq!(pins(&file, &rough_id), &authored_rough);
    assert_eq!(engine_op(&file, &drill_id)["command"], "machine_holes");
    assert_eq!(engine_op(&file, &drill_id)["method"], "peck");
    assert_eq!(engine_op(&file, &rough_id)["command"], "clear_material");
    assert_eq!(engine_op(&file, &rough_id)["method"], "adaptive");
    // Planning resolved heights but wrote none of them into the pins.
    assert_eq!(unpinned(engine_op(&file, &rough_id)), json!({}));

    // Reset removes one pin and leaves the others as they were.
    let reset = job
        .edit(
            "PATCH",
            &format!("/ops/{rough_id}"),
            json!({"reset": ["stepover"]}),
            rev(&planned),
        )
        .await;
    let duplicate = job
        .edit(
            "POST",
            &format!("/ops/{drill_id}/duplicate"),
            json!({}),
            rev(&reset),
        )
        .await;
    let copy_id = duplicate["op"]["id"].as_str().unwrap().to_owned();
    let disabled = job
        .edit(
            "PATCH",
            &format!("/ops/{drill_id}"),
            json!({"enabled": false}),
            rev(&duplicate),
        )
        .await;
    let snapshot = job.plan(rev(&disabled)).await;
    let mut order: Vec<_> = snapshot["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|op| op["id"].clone())
        .collect();
    order.reverse();
    let reordered = job
        .edit(
            "POST",
            "/ops/reorder",
            json!({"setup": setup, "order": order}),
            rev(&disabled),
        )
        .await;
    job.plan(rev(&reordered)).await;

    let check = |file: &Value| {
        assert_eq!(pins(file, &drill_id), &authored_drill);
        assert_eq!(pins(file, &copy_id), &authored_drill);
        assert_eq!(
            pins(file, &rough_id),
            &json!({"leaveFloors": 0, "leaveWalls": 0.0})
        );
        assert_eq!(engine_op(file, &drill_id)["enabled"], false);
        assert_eq!(engine_op(file, &copy_id)["method"], "peck");
    };
    let saved = get(&job.path("/file")).await;
    check(&saved);

    let undo = json_request(
        "POST",
        "/api/undo",
        json!({"jobId": job.id, "rev": rev(&reordered)}),
        None,
        StatusCode::OK,
    )
    .await;
    job.plan(rev(&undo)).await;
    let redo = json_request(
        "POST",
        "/api/redo",
        json!({"jobId": job.id}),
        Some(rev(&undo)),
        StatusCode::OK,
    )
    .await;
    job.plan(rev(&redo)).await;
    check(&get(&job.path("/file")).await);
    drop(job);

    let reopened = reopen(saved.clone()).await;
    reopened.plan(1).await;
    let file = get(&reopened.path("/file")).await;
    check(&file);
    for op in file["engine"]["operations"].as_array().unwrap() {
        assert_eq!(
            op["overrides"],
            engine_op(&saved, op["id"].as_str().unwrap())["overrides"],
            "{op}"
        );
    }
}

#[tokio::test]
async fn invalid_options_are_refused_with_each_field() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let id = facing(&initial)["id"].as_str().unwrap();
    let refused = json_request(
        "PATCH",
        &job.path(&format!("/ops/{id}")),
        json!({"params": {"stepover": 0, "feed": "fast", "peck": 1}}),
        Some(rev(&initial)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(refused["details"]["code"], "invalid_options");
    let mut fields: Vec<_> = refused["details"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field["field"].as_str().unwrap().to_owned())
        .collect();
    fields.sort();
    assert_eq!(fields, ["feed", "peck", "stepover"]);
    // Nothing was applied and the revision did not move.
    assert_eq!(rev(&get(&job.route).await), rev(&initial));
}

#[tokio::test]
async fn missing_selection_stays_unresolved_after_reopen() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].as_str().unwrap();
    let mut file = get(&job.path("/file")).await;
    // A pick of a face this part does not have, as left by an edited STEP.
    let id = "missing-pick";
    file["engine"]["operations"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": id, "setup": setup, "kind": "flat_finish",
            "command": "finish_faces", "method": "flat", "targets": {"faces": [9999]}}));
    file["ops"][id] = json!({"targets": {"faces": [9999]}});
    let restored = job.edit("PUT", "/file", file, rev(&initial)).await;
    job.plan(rev(&restored)).await;
    let saved = get(&job.path("/file")).await;
    assert_eq!(engine_op(&saved, id)["targets"]["faces"], json!([9999]));
    drop(job);

    let reopened = reopen(saved).await;
    let snapshot = reopened.plan(1).await;
    let file = get(&reopened.path("/file")).await;
    assert_eq!(engine_op(&file, id)["targets"]["faces"], json!([9999]));
    assert_eq!(engine_op(&file, id)["targets"]["filter"], Value::Null);
    let op = op_by_id(&snapshot, id);
    assert_ne!(op["status"], "generated", "{op}");
}

#[tokio::test]
async fn unsupported_version_and_stale_revision_are_distinct_errors() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let mut newer = get(&job.path("/file")).await;
    newer["engine"]["schema_version"] = json!(99);

    let refused = json_request(
        "PUT",
        &job.path("/file"),
        newer.clone(),
        Some(rev(&initial)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(refused["details"]["code"], "unsupported_job_version");
    assert_eq!(refused["details"]["found"], 99);
    assert_eq!(refused["details"]["supported"], 2);
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("Update Chipwise"),
        "{refused}"
    );

    let imported = json_request(
        "POST",
        "/api/jobs",
        json!({"saved": newer}),
        None,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(imported["details"]["code"], "unsupported_job_version");

    let renamed = job
        .edit(
            "PATCH",
            &format!("/ops/{}", facing(&initial)["id"].as_str().unwrap()),
            json!({"name": "Top face"}),
            rev(&initial),
        )
        .await;
    let stale = json_request(
        "PATCH",
        &job.path(&format!(
            "/ops/{}",
            facing(&initial)["id"].as_str().unwrap()
        )),
        json!({"name": "A stale edit"}),
        Some(rev(&initial)),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(stale["details"]["rev"], rev(&renamed));
    assert!(
        stale["error"].as_str().unwrap().contains("Refresh"),
        "{stale}"
    );
    assert_ne!(stale["details"]["code"], refused["details"]["code"]);
}

#[tokio::test]
async fn an_invalid_saved_option_refuses_only_its_operation_on_reopen() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let face_id = facing(&initial)["id"].as_str().unwrap().to_owned();
    let other_id = ops(&initial)
        .find(|op| op["id"] != face_id.as_str() && op["status"] == "generated")
        .expect("a second generated operation")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut file = get(&job.path("/file")).await;
    // Saved before edits were checked: a negative feed on the facing pass.
    file["ops"][&face_id]["params"] = json!({"feed": -5});
    drop(job);

    let reopened = reopen(file).await;
    let snapshot = reopened.plan(1).await;
    let face = op_by_id(&snapshot, &face_id);
    // Blocked: it has no toolpath and cannot be posted.
    assert_eq!(face["status"], "blocked", "{face}");
    assert!(
        face.to_string().contains("Feed: Enter a positive number."),
        "{face}"
    );
    assert_eq!(op_by_id(&snapshot, &other_id)["status"], "generated");
    // The saved value is kept as it was.
    let saved = get(&reopened.path("/file")).await;
    assert_eq!(pins(&saved, &face_id)["feed"], -5);
}

fn position(job: &Value, id: &str) -> usize {
    job["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .position(|op| op["id"] == id)
        .unwrap_or_else(|| panic!("operation {id} in the first setup"))
}

#[tokio::test]
async fn changing_method_keeps_shared_pins_in_place_and_undoes() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].as_str().unwrap();
    // Flat finishing owns a pattern; parallel finishing does not. Both own
    // a stepover and a pass angle.
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({"kind": "flatFinish", "setup": setup,
                "params": {"stepover": 2, "passAngle": 45, "pattern": "zigzag"}}),
            rev(&initial),
        )
        .await;
    let id = added["op"]["id"].as_str().unwrap().to_owned();
    let disabled = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"enabled": false}),
            rev(&added),
        )
        .await;
    let before = job.plan(rev(&disabled)).await;
    let place = position(&before, &id);

    let changed = job
        .edit(
            "POST",
            &format!("/ops/{id}/method"),
            json!({"command": "finish_faces", "method": "parallel"}),
            rev(&disabled),
        )
        .await;
    assert_eq!(changed["removed"], json!(["pattern"]));
    let after = job.plan(rev(&changed)).await;
    assert_eq!(position(&after, &id), place);
    let file = get(&job.path("/file")).await;
    assert_eq!(pins(&file, &id), &json!({"stepover": 2, "passAngle": 45}));
    assert_eq!(file["ops"][&id]["kind"], "parallel");
    let op = engine_op(&file, &id);
    assert_eq!(op["command"], "finish_faces");
    assert_eq!(op["method"], "parallel");
    assert_eq!(op["enabled"], false);
    assert!(op["overrides"].get("pattern").is_none(), "{op}");

    let undo = json_request(
        "POST",
        "/api/undo",
        json!({"jobId": job.id}),
        Some(rev(&changed)),
        StatusCode::OK,
    )
    .await;
    let restored = job.plan(rev(&undo)).await;
    assert_eq!(position(&restored, &id), place);
    let file = get(&job.path("/file")).await;
    assert_eq!(
        pins(&file, &id),
        &json!({"stepover": 2, "passAngle": 45, "pattern": "zigzag"})
    );
    assert_eq!(engine_op(&file, &id)["method"], "flat");
}

#[tokio::test]
async fn changing_method_sets_aside_picks_it_cannot_use() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].as_str().unwrap();
    let mut file = get(&job.path("/file")).await;
    let id = "picked-hole";
    file["engine"]["operations"].as_array_mut().unwrap().push(
        json!({"id": id, "setup": setup, "kind": "holes", "command": "machine_holes",
            "method": "drill", "targets": {"features": ["hole-9999"]}}),
    );
    file["ops"][id] = json!({"kind": "drill", "targets": {"features": ["hole-9999"]}});
    let restored = job.edit("PUT", "/file", file, rev(&initial)).await;
    job.plan(rev(&restored)).await;

    // Facing takes faces, not hole features.
    let changed = job
        .edit(
            "POST",
            &format!("/ops/{id}/method"),
            json!({"command": "face_stock", "method": "face"}),
            rev(&restored),
        )
        .await;
    let snapshot = job.plan(rev(&changed)).await;
    let file = get(&job.path("/file")).await;
    let op = engine_op(&file, id);
    assert_eq!(op["method"], "face");
    assert_eq!(
        op["unresolved_targets"]["features"],
        json!(["hole-9999"]),
        "{op}"
    );
    // Nothing is widened to automatic targets.
    let targets = &op["targets"];
    for key in ["faces", "edges", "features", "filter"] {
        assert!(
            targets[key].is_null() || targets[key] == json!([]),
            "{targets}"
        );
    }
    assert_eq!(file["ops"][id]["targets"], *targets);
    let planned = op_by_id(&snapshot, id);
    assert_ne!(planned["status"], "generated", "{planned}");
}

#[tokio::test]
async fn changing_to_an_unknown_or_unplanned_method_is_refused() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let id = facing(&initial)["id"].as_str().unwrap();
    for body in [
        json!({"command": "face_stock", "method": "nonesuch"}),
        json!({"command": "nonesuch", "method": "face"}),
        // A real method under a command that does not own it.
        json!({"command": "trace", "method": "face"}),
    ] {
        let refused = json_request(
            "POST",
            &job.path(&format!("/ops/{id}/method")),
            body.clone(),
            Some(rev(&initial)),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
        assert!(refused["error"].is_string(), "{body}: {refused}");
    }
    assert_eq!(rev(&get(&job.route).await), rev(&initial));
}

/// An operation's overrides without the automatic tool its first plan kept.
fn unpinned(op: &Value) -> Value {
    let mut overrides = op["overrides"].clone();
    overrides
        .as_object_mut()
        .unwrap()
        .remove(chipwise_cam::job::AUTO_TOOL);
    overrides
}
