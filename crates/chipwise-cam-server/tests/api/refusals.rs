use crate::common::*;

#[tokio::test]
async fn conflicting_explicit_stickouts_refuse_only_the_incompatible_operation() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let face = facing(&initial);
    let id = face["id"].as_str().unwrap();
    let tool_id = &face["toolId"];
    let stickout = initial["toolLibrary"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| &tool["id"] == tool_id)
        .unwrap()["stickout"]
        .as_f64()
        .unwrap();
    let floor = face["params"]["floorZ"]["value"].as_f64().unwrap();
    let first = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"toolId":tool_id,"params":{"floorZ":floor + 0.5,"stickout":stickout}}),
            rev(&initial),
        )
        .await;
    assert_eq!(first["op"]["status"], "generated", "{}", first["op"]);
    let second = job
        .edit(
            "POST",
            "/ops",
            json!({
                "kind":"facing","setup":initial["setups"][0]["id"],"after":id,"toolId":tool_id,
                "params":{"floorZ":floor,"stickout":stickout - 1.0}
            }),
            rev(&first),
        )
        .await;
    let incompatible = &second["op"];
    assert_eq!(incompatible["enabled"], true, "{incompatible}");
    assert_eq!(incompatible["status"], "refused", "{incompatible}");
    assert_eq!(
        incompatible["refusal"]["code"], "tool_assembly_conflict",
        "{incompatible}"
    );
    let compatible = op_by_id(&second["job"], id);
    assert_eq!(compatible["status"], "generated", "{compatible}");
    assert_eq!(compatible["params"]["stickout"]["value"], stickout);
}

#[tokio::test]
async fn empty_facing_region_and_oversized_stock_have_distinct_refusals() {
    let job = Job::cube().await;
    let snapshot = job.plan(1).await;
    let path = format!("/ops/{}", facing(&snapshot)["id"].as_str().unwrap());
    let empty = job
        .edit("PATCH", &path, json!({"params":{"floorZ":-0.00001}}), 1)
        .await;
    assert_eq!(
        empty["op"]["refusal"]["code"], "empty_region",
        "{}",
        empty["op"]["reason"]
    );
    job.edit("PATCH", &path, json!({"reset":["floorZ"]}), 2)
        .await;
    let stock = job
        .edit(
            "PATCH",
            "/settings",
            json!({"simulation":{"tolerance":0.001}}),
            3,
        )
        .await;
    assert_eq!(
        facing(&stock["job"])["refusal"]["code"],
        "stock_too_large",
        "{}",
        facing(&stock["job"])["reason"]
    );
}

#[tokio::test]
async fn unreachable_index_has_a_field_action() {
    let job = Job::cube().await;
    let snapshot = job.plan(1).await;
    let path = format!("/ops/{}", facing(&snapshot)["id"].as_str().unwrap());
    job.edit(
        "PATCH",
        "/settings",
        json!({"machine":{"profileId":"xyza-table"}}),
        1,
    )
    .await;
    let index = job
        .edit(
            "PATCH",
            &path,
            json!({"orientation":{"kind":"tool_axis","axis":[1,0,0]}}),
            2,
        )
        .await;
    let refusal = &index["op"]["refusal"];
    assert_eq!(refusal["code"], "unreachable", "{}", index["op"]["reason"]);
    assert_eq!(refusal["actions"][0]["field"], "orientation");
    assert!(refusal.get("at").is_none());
}

#[tokio::test]
async fn empty_program_is_explicit_in_every_workbench_view() {
    const MESSAGE: &str = chipwise_cam::NO_TOOLPATHS;
    let job = Job::cube().await;
    let mut snapshot = job.plan(1).await;
    let floor = ops(&snapshot)
        .find(|op| op["kind"] == "flatFinish" && op["status"] == "generated")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // 10 mm of stock over the top is more than the floor finish can take
    // once nothing else cuts it.
    let stocked = job
        .edit(
            "PATCH",
            "/settings",
            json!({"stock":{"mode":"offset","sides":2.0,"top":10.0,"bottom":1.0}}),
            rev(&snapshot),
        )
        .await;
    snapshot = job.plan(rev(&stocked)).await;
    // Keep the floor enabled as an authored choice when its facing pass is removed.
    let enabled = job
        .edit(
            "PATCH",
            &format!("/ops/{floor}"),
            json!({"enabled": true}),
            rev(&snapshot),
        )
        .await;
    snapshot = job.plan(rev(&enabled)).await;
    let planned: Vec<_> = ops(&snapshot)
        .filter(|op| op["id"] != floor && op["enabled"] == true && op["status"] != "unavailable")
        .map(|op| op["id"].as_str().unwrap().to_owned())
        .collect();
    assert!(!planned.is_empty());
    for id in planned {
        let edit = job
            .edit(
                "PATCH",
                &format!("/ops/{id}"),
                json!({"enabled": false}),
                rev(&snapshot),
            )
            .await;
        snapshot = job.plan(rev(&edit)).await;
    }
    let revision = rev(&snapshot);
    assert_eq!(snapshot["programEmpty"], true);
    assert_eq!(snapshot["programMessage"], MESSAGE);
    assert_eq!(snapshot["readiness"]["state"], "blocked");
    assert_eq!(snapshot["readiness"]["blockers"][0]["text"], MESSAGE);
    let floor = op_by_id(&snapshot, &floor);
    assert_eq!(floor["enabled"], true);
    assert_eq!(floor["status"], "refused", "{floor}");
    assert_eq!(floor["refusal"]["code"], "finish_stock", "{floor}");
    assert!(
        ops(&snapshot)
            .filter(|op| op["id"] != floor["id"])
            .all(|op| op["status"] == "disabled")
    );

    assert_eq!(get(&job.path("/toolpaths")).await["ops"], json!([]));
    let simulation = get(&job.path("/sim")).await;
    assert_eq!(simulation["programEmpty"], true);
    assert_eq!(simulation["programMessage"], MESSAGE);
    assert!(simulation["volume"].is_null());

    let checked = job.verify(revision).await;
    assert_eq!(checked["programEmpty"], true);
    assert_eq!(checked["programMessage"], MESSAGE);
    assert_eq!(checked["problems"], json!([]));
    assert!(checked["deviationMesh"].is_null());
    let accepted = json_request(
        "POST",
        &job.path("/verify"),
        json!({}),
        Some(revision),
        StatusCode::ACCEPTED,
    )
    .await;
    assert_eq!(accepted["programMessage"], MESSAGE);

    for (method, tail) in [
        ("GET", "/verify/stock"),
        ("GET", "/sim/volume"),
        ("POST", "/post"),
    ] {
        let body = if method == "POST" {
            json!({})
        } else {
            Value::Null
        };
        let error = json_request(
            method,
            &job.path(tail),
            body,
            Some(revision),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
        assert_eq!(error["error"], MESSAGE);
    }
    let response = json_request(
        "GET",
        &job.path("/posted/empty/cube.ngc"),
        Value::Null,
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    assert_eq!(response["error"], "Unknown posted file");

    let sheet = get(&job.path("/setup-sheet.json")).await;
    assert_eq!(sheet["status"]["label"], "NOT READY — DO NOT RUN");
    assert_eq!(sheet["status"]["sentences"][0], format!("{MESSAGE}."));
    for path in ["/setup-sheet.html", "/setup-sheet.txt"] {
        let body = request("GET", &job.path(path), "", Body::empty(), None).await;
        let bytes = response_bytes(body, StatusCode::OK).await;
        assert_eq!(
            String::from_utf8(bytes).unwrap().matches(MESSAGE).count(),
            1,
            "{path}"
        );
    }
}

#[tokio::test]
async fn readiness_names_operations_without_a_strategy_until_disabled() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let id = "3c1275d1-1008-407e-ba03-abb216640731";
    let mut saved = get(&job.path("/file")).await;
    saved["engine"]["operations"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id": id,
            "setup": initial["setups"][0]["id"],
            "kind": "test_unknown_operation",
            "targets": {},
            "enabled": false,
        }));
    let restored = job.edit("PUT", "/file", saved, rev(&initial)).await;
    let route = format!("/ops/{id}");
    let initial = job.plan(rev(&restored)).await;
    assert_eq!(op_by_id(&initial, id)["status"], "disabled");
    let enabled = job
        .edit("PATCH", &route, json!({"enabled": true}), rev(&initial))
        .await;
    let snapshot = job.plan(rev(&enabled)).await;
    assert_eq!(op_by_id(&snapshot, id)["status"], "unavailable");
    let saved = get(&job.path("/file")).await;
    let restored = job.edit("PUT", "/file", saved, rev(&snapshot)).await;
    let snapshot = job.plan(rev(&restored)).await;
    let finish = op_by_id(&snapshot, id);
    assert_eq!(finish["enabled"], true);
    assert_eq!(finish["status"], "unavailable");
    assert_eq!(finish["refusal"]["code"], "no_strategy");
    // The program is posted without it: a warning that says so, never a
    // hold (Gardner, 2026-12-09).
    assert_ne!(snapshot["readiness"]["state"], "blocked");
    assert_ne!(snapshot["readiness"]["state"], "ready");
    let left_out: Vec<_> = snapshot["readiness"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|note| note["kind"] == "leftOut" && note["severity"] == "warning")
        .map(|note| note["target"]["op"].as_str().unwrap())
        .collect();
    assert_eq!(left_out, [id]);

    let disabled = job
        .edit("PATCH", &route, json!({"enabled": false}), rev(&snapshot))
        .await;
    let snapshot = job.plan(rev(&disabled)).await;
    assert!(
        !snapshot["readiness"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note["kind"] == "leftOut")
    );
}
