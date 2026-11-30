use super::*;

#[tokio::test]
async fn operation_preview_replays_the_edit_and_prefix_without_publishing_it() {
    let (job, initial) = bracket().await;
    let r = rev(&initial);
    let verified = job.verify(r).await;
    let file = get(&job.path("/file")).await;
    let op = ops(&initial)
        .find(|op| op["kind"] == "rough3d" && op["status"] == "generated")
        .unwrap();
    let id = op["id"].as_str().unwrap();
    let route = format!("/ops/{id}");
    let proposed_route = job.path(&format!("{route}/preview"));
    let n = op["n"].as_u64().unwrap();
    let prefix = ops(&initial)
        .take_while(|o| o["n"].as_u64().unwrap() <= n)
        .filter(|o| o["enabled"] == true && o["status"] == "generated")
        .map(|o| o["n"].to_string())
        .collect::<Vec<_>>()
        .join(",");
    let prefix_route = job.path(&format!("/toolpaths?ops={prefix}"));
    let before = get(&prefix_route).await;
    let (strategy, editable_strategy) = if op["effectiveStrategy"] == "offset" {
        ("raster", "zigzag")
    } else {
        ("offset", "offset")
    };
    let patch = json!({"name":"Preview bracket rougher","params":{"strategy":strategy,"feed":911}});
    let result = json_request(
        "POST",
        &proposed_route,
        patch.clone(),
        Some(r),
        StatusCode::OK,
    )
    .await;
    assert_eq!(result["rev"], r);
    assert_eq!(result["opId"], id);
    let proposed = &result["op"];
    assert_eq!(op_by_id(&result["job"], id), proposed);
    assert_eq!(proposed["name"], "Preview bracket rougher");
    assert_eq!(proposed["status"], "generated");
    assert_eq!(proposed["targets"], op["targets"]);
    assert_params(proposed, &json!({"strategy":editable_strategy,"feed":911}));
    assert_eq!(proposed["requestedStrategy"], strategy);
    assert_eq!(proposed["effectiveStrategy"], strategy);
    assert_ne!(proposed["effectiveStrategy"], op["effectiveStrategy"]);
    assert_eq!(result["baselineSeconds"], op["timeSeconds"]);
    assert_eq!(result["proposedSeconds"], proposed["timeSeconds"]);
    assert!(result["proposedSeconds"].as_f64().unwrap() > 0.);
    assert_ne!(result["baselineSeconds"], result["proposedSeconds"]);
    let tools = result["tools"].as_array().unwrap();
    assert!(
        tools.iter().any(
            |t| t["id"] == proposed["toolId"] && t["diameter"].as_f64().is_some_and(|d| d > 0.)
        )
    );
    let rows = result["toolpaths"]["ops"].as_array().unwrap();
    let initial_rows = before["ops"].as_array().unwrap();
    assert!(rows.len() > 1);
    assert_eq!(rows.len(), initial_rows.len());
    assert_eq!(
        &rows[..rows.len() - 1],
        &initial_rows[..initial_rows.len() - 1],
        "upstream cuts establish incoming stock"
    );
    assert_eq!(rows.last().unwrap()["id"], id);
    assert_ne!(
        rows.last().unwrap()["segments"],
        initial_rows.last().unwrap()["segments"]
    );

    assert_eq!(rev(&get(&job.route).await), r);
    assert_eq!(get(&job.path("/file")).await, file);
    assert_eq!(get(&prefix_route).await, before);
    assert_eq!(job.verify(r).await, verified);
    let applied = job.edit("PATCH", &route, patch, r).await;
    let after = job.plan(rev(&applied)).await;
    assert_eq!(op_by_id(&after, id), proposed);
    assert_eq!(get(&prefix_route).await, result["toolpaths"]);
    let stale = json_request(
        "POST",
        &proposed_route,
        json!({}),
        Some(r),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(stale["details"]["rev"], rev(&after));

    let facing = facing(&after);
    let face_id = facing["id"].as_str().unwrap();
    let face_route = job.path(&format!("/ops/{face_id}/preview"));
    let cutter_change = json_request(
        "POST",
        &face_route,
        json!({"toolId":"em6"}),
        Some(rev(&after)),
        StatusCode::OK,
    )
    .await;
    assert_ne!(facing["toolId"], "em6");
    assert_eq!(cutter_change["op"]["toolId"], "em6");
    assert_eq!(cutter_change["op"]["status"], "generated");
    let end_mill = cutter_change["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "em6")
        .unwrap();
    assert_eq!(end_mill["kind"], "flat");
    assert_eq!(end_mill["diameter"].as_f64(), Some(6.));
    assert_eq!(cutter_change["toolpaths"]["ops"][0]["id"], face_id);
    let blocked = json_request(
        "POST",
        &face_route,
        json!({"params":{"feed":-5}}),
        Some(rev(&after)),
        StatusCode::OK,
    )
    .await;
    assert_eq!(blocked["op"]["params"]["feed"]["valid"], false);
    assert_eq!(blocked["op"]["status"], "blocked");
    assert!(
        blocked["toolpaths"]["ops"]
            .as_array()
            .unwrap()
            .iter()
            .all(|o| o["id"] != face_id)
    );
    let kinds = get("/api/operation-kinds").await;
    assert!(
        kinds
            .as_array()
            .unwrap()
            .iter()
            .all(|k| k["operationPreview"] == true)
    );
    for (uri, body, revision, expected) in [
        (
            face_route.clone(),
            json!({}),
            None,
            StatusCode::PRECONDITION_REQUIRED,
        ),
        (
            face_route,
            json!({"name":""}),
            Some(rev(&after)),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            job.path("/ops/missing-op/preview"),
            json!({}),
            Some(rev(&after)),
            StatusCode::NOT_FOUND,
        ),
    ] {
        assert!(json_request("POST", &uri, body, revision, expected).await["error"].is_string());
    }
}
