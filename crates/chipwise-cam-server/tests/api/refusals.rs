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
async fn mold_refusals_report_entry_in_setup_coordinates_and_count_each_op_once() {
    let job = Job::sample("mold").await;
    let initial = job.plan(1).await;
    let mut revision = rev(&initial);
    if let Some(roughing) = ops(&initial)
        .filter(|op| op["kind"] == "adaptive" && op["enabled"] == true)
        .filter_map(|op| op["id"].as_str())
        .find(|id| id.starts_with("top-"))
    {
        let disabled = job
            .edit(
                "PATCH",
                &format!("/ops/{roughing}"),
                json!({"enabled": false}),
                revision,
            )
            .await;
        revision = rev(&disabled);
    }
    // The steep-wall waterline still refuses at its first entry; the
    // parallel finish keeps the rows it can enter.
    let entry_id = "top-waterline_finish-94b94e787248beee";
    let parallel_id = "top-parallel_finish-94b94e787248beee";
    let path = format!("/ops/{parallel_id}");
    let enabled = job
        .edit(
            "PATCH",
            &format!("/ops/{entry_id}"),
            json!({"enabled": true}),
            revision,
        )
        .await;
    job.verify(rev(&enabled)).await;
    let snapshot = job.plan(rev(&enabled)).await;
    let entry = op_by_id(&snapshot, entry_id);
    assert!(!entry["targets"]["faces"].as_array().unwrap().is_empty());
    assert_eq!(entry["planFaces"], json!([]));
    assert_eq!(entry["targetsAuthored"], false);
    let steep = ops(&snapshot).find(|op| op["kind"] == "waterline").unwrap();
    assert_eq!(steep["params"]["slopeMin"]["value"], 45.);
    assert_eq!(steep["params"]["slopeMax"]["value"], 90.);
    assert_eq!(steep["params"]["slopeMin"]["source"], "auto");
    let refusal = &entry["refusal"];
    assert_eq!(refusal["code"], "entry_blocked", "{entry}");
    assert_eq!(refusal["stage"], "Linking");
    assert_eq!(refusal["at"]["frame"], "setup");
    let [x, y, z]: [f64; 3] = serde_json::from_value(refusal["at"]["xyz"].clone()).unwrap();
    assert!(
        entry["reason"]
            .as_str()
            .unwrap()
            .contains(&format!("setup X{x:.2}, Y{y:.2}, Z{z:.2}"))
    );
    assert!(
        refusal["actions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|action| action.get("patch").is_none())
    );
    let blockers = snapshot["readiness"]["blockers"].as_array().unwrap();
    for op in ops(&snapshot).filter(|op| op["status"] == "refused") {
        assert_eq!(
            blockers
                .iter()
                .filter(|issue| issue["target"]["op"] == op["id"])
                .count(),
            1,
            "{op}"
        );
    }
    // Parallel finishing owns its pass angle: the edit is kept and planned,
    // and no blocker is about the setting itself.
    let face = job
        .edit(
            "PATCH",
            &path,
            json!({"enabled":true,"targets":{"faces":["face-26"]},"params":{"passAngle":45}}),
            rev(&snapshot),
        )
        .await;
    assert_eq!(
        face["op"]["params"]["passAngle"]["value"], 45,
        "{}",
        face["op"]
    );
    job.verify(rev(&face)).await;
    let checked = job.plan(rev(&face)).await;
    assert_eq!(
        op_by_id(&checked, parallel_id)["planFaces"],
        json!(["face-26"])
    );
    let blockers = checked["readiness"]["blockers"].as_array().unwrap();
    assert!(
        blockers
            .iter()
            .filter(|issue| issue["target"]["op"] == parallel_id)
            .all(|issue| !issue["text"].as_str().unwrap().contains("passAngle")),
        "{blockers:?}"
    );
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
async fn wear_refusal_patch_replans_the_contour() {
    let (job, snapshot) = bracket().await;
    let contour = ops(&snapshot).find(|op| op["kind"] == "contour").unwrap();
    let path = format!("/ops/{}", contour["id"].as_str().unwrap());
    let both = job.edit("PATCH", &path, json!({"params":{
        "compensation":"wear", "leadInType":"arc", "leadInSize":2.0, "leadOutType":"arc", "leadOutSize":2.0
    }}), 1).await;
    assert_eq!(
        both["op"]["refusal"]["code"], "wear_lead",
        "{}",
        both["op"]["reason"]
    );
    assert!(
        both["op"]["refusal"]["actions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|action| action.get("patch").is_none())
    );
    let refused = job
        .edit(
            "PATCH",
            &path,
            json!({"params":{"leadOutType":"line"}}),
            rev(&both),
        )
        .await;
    let refusal = &refused["op"]["refusal"];
    assert_eq!(refusal["code"], "wear_lead", "{}", refused["op"]["reason"]);
    let patch = refusal["actions"][0]["patch"].clone();
    assert_eq!(
        patch,
        json!({"params":{"leadInType":"line","leadInSize":2.0}})
    );
    let fixed = job.edit("PATCH", &path, patch, rev(&refused)).await;
    assert_eq!(
        fixed["op"]["status"], "generated",
        "{}",
        fixed["op"]["reason"]
    );
    assert!(fixed["op"].get("refusal").is_none());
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
    assert_eq!(snapshot["readiness"]["state"], "blocked");
    let blocked: Vec<_> = snapshot["readiness"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|blocker| blocker["kind"] == "unavailable")
        .map(|blocker| blocker["target"]["op"].as_str().unwrap())
        .collect();
    assert_eq!(blocked, [id]);

    let disabled = job
        .edit("PATCH", &route, json!({"enabled": false}), rev(&snapshot))
        .await;
    let snapshot = job.plan(rev(&disabled)).await;
    assert!(
        !snapshot["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|blocker| blocker["kind"] == "unavailable")
    );
}
