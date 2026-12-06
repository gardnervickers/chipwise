use axum::http::{Request, header};
use chipwise_cam::spec::targets;
use tower::ServiceExt;

use crate::common::*;

#[tokio::test]
async fn fixed_index_suggestions_use_the_current_job_without_editing_it() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].as_str().unwrap();
    let route = job.path("/setups/suggest-indexes");
    let request = json!({"setup": setup, "tool": "bm3", "maxIndexes": 1});
    let report = json_request("POST", &route, request.clone(), Some(1), StatusCode::OK).await;
    assert_eq!(report["rev"], 1);
    assert_eq!(report["setup"], setup);
    assert_eq!(report["tool"], "bm3");
    let indexes = report["suggestions"].as_array().unwrap();
    assert_eq!(indexes.len(), 1);
    assert_eq!(indexes[0]["index"]["axis"], json!([0.0, 0.0, 1.0]));
    assert!(report["coveredAreaMm2"].as_f64().unwrap() > 0.0);
    assert!(report["uncoveredAreaMm2"].as_f64().unwrap() > 0.0);
    assert_eq!(job.plan(1).await["history"], initial["history"]);
    json_request("POST", &route, request, Some(0), StatusCode::CONFLICT).await;
    json_request(
        "POST",
        &route,
        json!({"setup": setup, "tool": "outside-catalog"}),
        Some(1),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    json_request(
        "POST",
        &route,
        json!({"setup": setup, "tool": "bm3", "faces": [u32::MAX]}),
        Some(1),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
}

#[tokio::test]
async fn edit_response_publishes_plan_and_verification_tracks_each_revision() {
    // The shared router can reuse the usual cube's path across API tests.
    let mut step = CUBE.to_vec();
    step.push(b'\n');
    let job = Job::cube_step(&step).await;
    job.verify(1).await;
    let initial = job.plan(1).await;
    assert_eq!(initial["planRevision"], 1);
    let op = facing(&initial);
    assert_eq!(op["planning"]["source"], "planned");
    assert!(op["planning"]["timeMs"].as_f64().unwrap() > 0.0);
    let operation_id = op["id"].as_str().unwrap();
    let path = format!("/ops/{operation_id}");
    let renamed = job
        .edit("PATCH", &path, json!({"name":"Face the bracket"}), 1)
        .await;
    assert_eq!(renamed["job"]["planRevision"], 1);
    assert_eq!(
        facing(&renamed["job"])["planning"],
        json!({"source":"reused","timeMs":0.0})
    );
    assert_eq!(renamed["op"]["name"], "Face the bracket");
    assert_eq!(renamed["job"]["verification"]["current"], false);
    assert_eq!(job.verify(2).await["rev"], 2);
    let playback = json_request(
        "GET",
        &job.path("/sim?rev=2&resolution=32"),
        Value::Null,
        None,
        StatusCode::OK,
    )
    .await;
    let playback_op = playback["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == operation_id)
        .unwrap();
    assert_eq!(playback_op["name"], "Face the bracket");
    // A late display request must still match the job snapshot, even on a reused plan.
    for resource in ["mesh", "features", "toolpaths"] {
        let stale = json_request(
            "GET",
            &job.path(&format!("/{resource}?rev=1")),
            Value::Null,
            None,
            StatusCode::CONFLICT,
        )
        .await;
        assert_eq!(stale["details"]["rev"], 2);
        let current = request(
            "GET",
            &job.path(&format!("/{resource}?rev=2")),
            "",
            "",
            None,
        )
        .await;
        assert_eq!(current.status(), StatusCode::OK);
    }

    let feed = op["params"]["feed"]["value"].as_f64().unwrap() * 0.9;
    let changed = job
        .edit("PATCH", &path, json!({"params":{"feed":feed}}), 2)
        .await;
    assert_eq!(changed["job"]["planRevision"], 3);
    assert_eq!(facing(&changed["job"])["planning"]["source"], "planned");
    assert_eq!(changed["op"]["params"]["feed"]["source"], "override");
    assert_eq!(changed["job"]["verification"]["current"], false);
    assert_eq!(job.verify(3).await["rev"], 3);
}

#[tokio::test]
async fn edits_answered_before_their_plan_can_follow_each_other() {
    let mut step = CUBE.to_vec();
    step.extend_from_slice(b"\n\n\n");
    let job = Job::cube_step(&step).await;
    let initial = job.plan(1).await;
    let op = facing(&initial);
    let path = job.path(&format!("/ops/{}", op["id"].as_str().unwrap()));
    let edit = |params: Value, rev: u64| {
        let request = Request::builder()
            .method("PATCH")
            .uri(&path)
            .header(header::HOST, "127.0.0.1:8737")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::IF_MATCH, rev.to_string())
            .header("Prefer", "respond-async")
            .body(Body::from(json!({"params":params}).to_string()))
            .unwrap();
        async move {
            let response = app().clone().oneshot(request).await.unwrap();
            let bytes = response_bytes(response, StatusCode::OK).await;
            serde_json::from_slice::<Value>(&bytes).unwrap()
        }
    };
    let feed = op["params"]["feed"]["value"].as_f64().unwrap() as u64 - 100;
    let first = edit(json!({"feed":feed}), 1).await;
    assert_eq!(first["job"]["planning"], true);
    assert_eq!(first["job"]["planRevision"], Value::Null);
    assert_eq!(first["changed"], Value::Null);
    assert_eq!(first["op"]["params"]["feed"]["value"], feed);
    // The replaced plan stays readable until the new one arrives.
    assert_eq!(first["op"]["time"], op["time"]);
    assert_eq!(first["op"]["planning"], Value::Null);
    let second = edit(json!({"speed":4321}), 2).await;
    assert_eq!(rev(&second), 3);
    let planned = job.plan(3).await;
    assert_eq!(planned["planRevision"], 3);
    assert_eq!(facing(&planned)["params"]["feed"]["value"], feed);
    assert_eq!(facing(&planned)["params"]["speed"]["value"], 4321);
}

#[tokio::test]
async fn bracket_open_pocket_floor_plans_after_added_adaptive() {
    let (job, fresh) = bracket().await;
    let slot = ops(&fresh)
        .find(|op| op["kind"] == targets::SLOT && op["name"] == "Mill 12 mm slot")
        .expect("default operation for the open pocket");
    // Existing jobs still use the pre-slot floor operation for this pocket.
    let finish_id = "top-flat_finish-016296e3242698e0";
    let mut saved = get(&job.path("/file")).await;
    let saved_slot = saved["engine"]["operations"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|op| op["id"] == slot["id"])
        .expect("saved slot");
    *saved_slot = json!({"id": finish_id, "setup": "top", "kind": targets::FLAT_FINISH});
    saved["ops"][finish_id]["enabledEdited"] = json!(true);
    let restored = job.edit("PUT", "/file", saved, rev(&fresh)).await;
    let initial = job.plan(rev(&restored)).await;
    let top = &initial["setups"][0];
    let finish = op_by_id(&initial, finish_id);
    assert!(
        finish["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("Finish open pocket floor"))
    );
    assert_eq!(finish["status"], "generated", "{finish}");
    let finish_path = format!("/ops/{finish_id}");
    let rough = top["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["name"] == "Rough stock")
        .expect("default roughing");
    let disabled = job
        .edit(
            "PATCH",
            &finish_path,
            json!({"enabled": false}),
            rev(&initial),
        )
        .await;
    let disabled = job.plan(rev(&disabled)).await;
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({
                "kind": "adaptive", "setup": top["id"], "after": rough["id"],
                "targets": {"features": finish["targets"]["features"]}
            }),
            rev(&disabled),
        )
        .await;
    assert_eq!(added["op"]["status"], "generated", "{}", added["op"]);
    let reenabled = job
        .edit("PATCH", &finish_path, json!({"enabled": true}), rev(&added))
        .await;
    let snapshot = job.plan(rev(&reenabled)).await;
    let finish = op_by_id(&snapshot, finish_id);
    let adaptive = op_by_id(&snapshot, added["op"]["id"].as_str().unwrap());
    assert_eq!(adaptive["status"], "generated", "{adaptive}");
    assert!(adaptive["n"].as_u64().unwrap() < finish["n"].as_u64().unwrap());
    assert_eq!(finish["enabled"], true, "{finish}");
    assert_eq!(finish["status"], "generated", "{finish}");
    assert!(finish["refusal"].is_null(), "{finish}");
}

#[tokio::test]
async fn operations_the_user_disables_are_not_reported_as_switched_off() {
    let (job, initial) = bracket().await;
    let rougher = ops(&initial)
        .find(|op| op["name"] == "Rough stock")
        .expect("default bracket roughing");
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{}", rougher["id"].as_str().unwrap()),
            json!({"enabled": false}),
            rev(&initial),
        )
        .await;
    let initial = job.plan(rev(&edit)).await;
    let off = ops(&initial)
        .find(|op| op["switchedOff"].is_string())
        .expect("a default suggestion refused without bulk roughing");
    let id = off["id"].as_str().unwrap();
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"enabled": false}),
            rev(&initial),
        )
        .await;
    let after = job.plan(rev(&edit)).await;
    assert_eq!(op_by_id(&after, id)["enabled"], false);
    assert!(op_by_id(&after, id)["switchedOff"].is_null());
    for op in ops(&initial).filter(|op| op["id"] != id) {
        let id = op["id"].as_str().unwrap();
        assert_eq!(op_by_id(&after, id)["switchedOff"], op["switchedOff"]);
    }
}

#[tokio::test]
async fn contour_containment_is_rejected_before_changing_the_job() {
    let catalog = get("/api/operation-kinds").await;
    let contour = catalog
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == "contour")
        .unwrap();
    assert!(
        !contour["editableParams"]
            .as_array()
            .unwrap()
            .contains(&json!("containment"))
    );

    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let contour = ops(&initial).find(|op| op["kind"] == "contour").unwrap();
    let id = contour["id"].as_str().unwrap();
    let bounds = json!({"minX":0, "maxX":10, "minY":0, "maxY":10});
    for (method, path, body) in [
        (
            "POST",
            "/ops".into(),
            json!({"setup":initial["setups"][0]["id"],"kind":"contour","params":{"containment":bounds}}),
        ),
        (
            "PATCH",
            format!("/ops/{id}"),
            json!({"params":{"containment":{"value":bounds,"source":"override"}}}),
        ),
    ] {
        let error = json_request(
            method,
            &job.path(&path),
            body,
            Some(1),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
        assert!(
            error["error"]
                .as_str()
                .unwrap()
                .contains("Contour follows the selected walls"),
            "{error}"
        );
    }
    assert_eq!(rev(&get(&job.route).await), 1);
}

#[tokio::test]
async fn authored_cut_dimensions_show_the_value_of_resetting_each_dimension_alone() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let op = facing(&initial);
    let path = format!("/ops/{}", op["id"].as_str().unwrap());
    let override_value = |key: &str| op["params"][key]["value"].as_f64().unwrap() / 2.;
    let (doc, woc) = (override_value("stepdown"), override_value("stepover"));
    let changed = job
        .edit(
            "PATCH",
            &path,
            json!({"params":{"stepdown":doc,"stepover":woc}}),
            rev(&initial),
        )
        .await;
    let both = job.plan(rev(&changed)).await;
    let reset_doc = job
        .edit("PATCH", &path, json!({"reset":["stepdown"]}), rev(&both))
        .await;
    let reset_doc = job.plan(rev(&reset_doc)).await;
    let reset_woc = job
        .edit(
            "PATCH",
            &path,
            json!({"params":{"stepdown":doc},"reset":["stepover"]}),
            rev(&reset_doc),
        )
        .await;
    let reset_woc = job.plan(rev(&reset_woc)).await;
    for (key, reset) in [("stepdown", reset_doc), ("stepover", reset_woc)] {
        let default = &facing(&reset)["params"][key]["value"];
        let tag = &facing(&both)["params"][key];
        assert!(default.is_number(), "{reset}");
        assert_ne!(tag["value"], *default);
        assert_eq!(tag["calc"], *default);
    }
}

#[tokio::test]
async fn added_operations_keep_distinct_names_and_cutting_data_when_picking_faces() {
    let job = Job::cube().await;
    let mut current = job.plan(1).await;
    let flat = ops(&current).find(|op| op["kind"] == "flatFinish").unwrap();
    let targets = flat["targets"].clone();
    let body = json!({"kind":"flatFinish", "setup":current["setups"][0]["id"],
        "toolId":"em4", "params":{"feed":1111}});
    let mut names = Vec::new();
    let mut id = String::new();
    for _ in 0..2 {
        let added = job.edit("POST", "/ops", body.clone(), rev(&current)).await;
        id = added["op"]["id"].as_str().unwrap().to_owned();
        current = job.plan(rev(&added)).await;
        names.push(op_by_id(&current, &id)["name"].clone());
    }
    assert_ne!(names[0], names[1]);
    let path = format!("/ops/{id}");
    let selected = job
        .edit("PATCH", &path, json!({"targets":targets}), rev(&current))
        .await;
    current = job.plan(rev(&selected)).await;
    let before = op_by_id(&current, &id);
    assert_eq!(before["name"], names[1]);
    assert_floor_generated(before);
    assert_eq!(before["targets"], targets);
    assert_eq!(before["toolId"], "em4");
    assert_eq!(before["params"]["feed"]["value"], 1111);
    assert_eq!(before["params"]["feed"]["source"], "override");
    let failed = json_request(
        "PATCH",
        &job.path(&path),
        json!({"targets":{"faces":["face-9999"]}}),
        Some(rev(&current)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(
        failed["error"].as_str().unwrap().contains("geometry"),
        "{failed}"
    );
    let after = get(&job.route).await;
    assert_eq!(rev(&after), rev(&current));
    assert_eq!(op_by_id(&after, &id), before);
}

#[tokio::test]
async fn operation_edits_history_and_file_restore_use_monotonic_revisions() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    assert_eq!(initial["file"]["name"], "test-cube.step");
    assert_eq!(initial["setups"].as_array().unwrap().len(), 1);
    let setup = initial["setups"][0]["id"].as_str().unwrap();
    let original = facing(&initial)["id"].as_str().unwrap();
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({"kind": "facing", "setup": setup, "after": original, "targets": {"filter": "allTopFaces"}}),
            1,
        )
        .await;
    let op = added["op"]["id"].as_str().unwrap();
    let op_path = format!("/ops/{op}");
    // An invalid option is refused with its field and changes nothing.
    let refused = json_request(
        "PATCH",
        &job.path(&op_path),
        json!({"name": "Proof pass", "params": {"feed": -5}}),
        Some(rev(&added)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(refused["details"]["fields"][0]["field"], "feed");
    let patched = job
        .edit(
            "PATCH",
            &op_path,
            json!({"name": "Proof pass", "enabled": false, "params": {"feed": 500}}),
            rev(&added),
        )
        .await;
    let snapshot = job.plan(rev(&patched)).await;
    let proof = op_by_id(&snapshot, op);
    assert_eq!(proof["name"], "Proof pass");
    assert_eq!(proof["enabled"], false);
    assert_params(proof, &json!({"feed": 500}));

    let stale = json_request(
        "PATCH",
        &job.path(&op_path),
        json!({"name": "A stale edit"}),
        Some(rev(&added)),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(stale["details"]["rev"], rev(&patched));
    assert_eq!(op_by_id(&get(&job.route).await, op)["name"], "Proof pass");
    let reset = job
        .edit("PATCH", &op_path, json!({"reset": ["feed"]}), rev(&patched))
        .await;
    let snapshot = job.plan(rev(&reset)).await;
    assert_ne!(
        op_by_id(&snapshot, op)["params"]["feed"]["source"],
        "override"
    );

    let duplicate = job
        .edit(
            "POST",
            &format!("{op_path}/duplicate"),
            json!({}),
            rev(&reset),
        )
        .await;
    let copy = duplicate["op"]["id"].as_str().unwrap();
    assert_ne!(copy, op);
    let snapshot = job.plan(rev(&duplicate)).await;
    let mut order: Vec<_> = snapshot["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["id"].clone())
        .collect();
    order.reverse();
    let reordered = job
        .edit(
            "POST",
            "/ops/reorder",
            json!({"setup": setup, "order": order}),
            rev(&duplicate),
        )
        .await;
    let snapshot = job.plan(rev(&reordered)).await;
    assert_eq!(snapshot["setups"][0]["ops"][0]["id"], order[0]);
    // A relative move uses the server's current order.
    let moved = job
        .edit(
            "POST",
            "/ops/reorder",
            json!({"setup": setup, "op": order[2], "by": -1}),
            rev(&reordered),
        )
        .await;
    let snapshot = job.plan(rev(&moved)).await;
    let ids: Vec<_> = snapshot["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["id"].clone())
        .collect();
    let mut expected = order.clone();
    expected.swap(1, 2);
    assert_eq!(ids, expected);
    let gone = json_request(
        "POST",
        &job.path("/ops/reorder"),
        json!({"setup": setup, "op": "missing", "by": 1}),
        Some(rev(&moved)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(gone.to_string().contains("no longer available"), "{gone}");
    let reordered = moved;
    let saved = get(&job.path("/file")).await;
    let removed = job
        .edit(
            "DELETE",
            &format!("/ops/{copy}"),
            Value::Null,
            rev(&reordered),
        )
        .await;
    assert!(!ops(&job.plan(rev(&removed)).await).any(|entry| entry["id"] == copy));

    let undo = json_request(
        "POST",
        "/api/undo",
        json!({"jobId": job.id, "rev": rev(&removed)}),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(rev(&undo), rev(&removed) + 1);
    assert!(undo["label"].as_str().is_some());
    assert!(ops(&job.plan(rev(&undo)).await).any(|entry| entry["id"] == copy));
    let redo = json_request(
        "POST",
        "/api/redo",
        json!({"jobId": job.id}),
        Some(rev(&undo)),
        StatusCode::OK,
    )
    .await;
    assert_eq!(rev(&redo), rev(&undo) + 1);
    assert!(!ops(&job.plan(rev(&redo)).await).any(|entry| entry["id"] == copy));

    let restored = job.edit("PUT", "/file", saved, rev(&redo)).await;
    let restored = job.plan(rev(&restored)).await;
    assert_eq!(op_by_id(&restored, op)["name"], "Proof pass");
    assert_eq!(op_by_id(&restored, copy)["enabled"], false);

    let suggested = job
        .edit(
            "POST",
            "/suggest",
            json!({"setup": setup, "keepEdited": true}),
            rev(&restored),
        )
        .await;
    assert!(suggested["diff"]["added"].is_array());
    assert!(suggested["diff"]["removed"].is_array());
    assert!(suggested["diff"]["changed"].is_array());
    let suggested = job.plan(rev(&suggested)).await;
    assert_eq!(op_by_id(&suggested, op)["name"], "Proof pass");

    let add_setup = job
        .edit(
            "POST",
            "/setups",
            json!({"side":"bottom","fixture":"vise"}),
            rev(&suggested),
        )
        .await;
    assert_eq!(add_setup["setup"]["side"], "bottom");
    let snapshot = job.plan(rev(&add_setup)).await;
    assert!(
        snapshot["setups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["side"] == "bottom")
    );
    job.verify(rev(&snapshot)).await;
}

#[tokio::test]
async fn bulk_cutting_edits_commit_once_for_tool_selection_and_material() {
    let (job, initial) = bracket().await;
    let face = facing(&initial);
    let face_id = face["id"].as_str().unwrap();
    let bore = ops(&initial).find(|op| op["kind"] == "bore").unwrap();
    let drill = ops(&initial).find(|op| op["kind"] == "drill").unwrap();
    let tool = bore["toolId"].as_str().unwrap();
    let tool_number = get("/api/tools")
        .await
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == tool)
        .unwrap()["number"]
        .as_u64()
        .unwrap();
    let using_tool = ops(&initial)
        .filter(|op| op["toolId"] == tool)
        .map(|op| op["id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert!(using_tool.len() > 1);
    assert_eq!(face["readouts"]["chipLoadUnit"], "mm/tooth");
    assert_eq!(drill["readouts"]["chipLoadUnit"], "mm/rev");
    assert!(face["readouts"]["surfaceSpeed"].as_f64().unwrap() > 0.);
    assert!(face["readouts"]["powerPct"].as_f64().unwrap() > 0.);
    let path = "/ops/bulk-feeds";
    let tool_patch = job
        .edit(
            "PATCH",
            path,
            json!({
                "scope":{"tool":format!("T{tool_number}")}, "field":"feed", "value":600
            }),
            rev(&initial),
        )
        .await;
    assert_eq!(rev(&tool_patch), rev(&initial) + 1);
    let snapshot = job.plan(rev(&tool_patch)).await;
    for id in using_tool {
        assert_eq!(op_by_id(&snapshot, id)["params"]["feed"]["value"], 600.);
        assert!(
            tool_patch["bulkEdit"]["applied"]
                .as_array()
                .unwrap()
                .contains(&json!(id))
        );
    }
    assert_eq!(facing(&snapshot)["params"]["feed"], face["params"]["feed"]);

    let drill_id = drill["id"].as_str().unwrap();
    let selected = job
        .edit(
            "PATCH",
            path,
            json!({
                "scope":{"ops":[face_id,drill_id]}, "field":"rpm", "value":4500
            }),
            rev(&snapshot),
        )
        .await;
    let snapshot = job.plan(rev(&selected)).await;
    for id in [face_id, drill_id] {
        assert_eq!(op_by_id(&snapshot, id)["params"]["rpm"]["value"], 4500.);
    }

    let surface = job
        .edit(
            "PATCH",
            path,
            json!({
                "scope":{"ops":[face_id]}, "field":"surfaceSpeed", "value":320
            }),
            rev(&snapshot),
        )
        .await;
    let snapshot = job.plan(rev(&surface)).await;
    assert!(
        (facing(&snapshot)["readouts"]["surfaceSpeed"]
            .as_f64()
            .unwrap()
            - 320.)
            .abs()
            < 0.1
    );

    let chip = job
        .edit(
            "PATCH",
            path,
            json!({
                "scope":{"ops":[face_id,drill_id]}, "field":"chipLoad", "value":0.06
            }),
            rev(&snapshot),
        )
        .await;
    assert_eq!(chip["bulkEdit"]["applied"], json!([face_id]));
    assert_eq!(chip["bulkEdit"]["skipped"][0]["id"], drill_id);
    let before_scale = job.plan(rev(&chip)).await;
    assert!(
        (facing(&before_scale)["readouts"]["chipLoad"]
            .as_f64()
            .unwrap()
            - 0.06)
            .abs()
            < 0.001
    );

    let material = job.edit("PATCH", path, json!({
        "scope":{"material":initial["settings"]["material"]}, "field":"scaleSpeeds", "value":90
    }), rev(&before_scale)).await;
    let snapshot = job.plan(rev(&material)).await;
    assert_eq!(facing(&snapshot)["params"]["rpm"]["valid"], true);
    for key in ["rpm", "feed", "plunge"] {
        let before = facing(&before_scale)["params"][key]["value"]
            .as_f64()
            .unwrap();
        let after = facing(&snapshot)["params"][key]["value"].as_f64().unwrap();
        assert!(
            (after - before * 0.9).abs() <= 1.,
            "{key}: {before} → {after}"
        );
    }

    let invalid = json_request(
        "PATCH",
        &job.path(path),
        json!({
            "scope":{"ops":[face_id,drill_id]}, "field":"feed", "value":1_000_000.
        }),
        Some(rev(&snapshot)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(
        invalid["error"]
            .as_str()
            .unwrap()
            .contains("No operations were edited.")
    );
    assert_eq!(rev(&get(&job.route).await), rev(&snapshot));
    let undone = json_request(
        "POST",
        "/api/undo",
        json!({"jobId":job.id}),
        Some(rev(&snapshot)),
        StatusCode::OK,
    )
    .await;
    let restored = job.plan(rev(&undone)).await;
    assert_eq!(facing(&restored)["params"], facing(&before_scale)["params"]);
}

#[tokio::test]
async fn rest_kinds_are_editable_and_pencil_reports_an_invalid_face() {
    let kinds = get("/api/operation-kinds").await;
    for id in ["rest", "restRough", "pencil"] {
        let entry = kinds
            .as_array()
            .unwrap()
            .iter()
            .find(|kind| kind["id"] == id)
            .unwrap();
        assert_ne!(entry["available"], false);
        let fields = entry["editableParams"].as_array().unwrap();
        for key in [
            "restSource",
            "referenceDiameter",
            "containment",
            "avoid",
            "height",
        ] {
            assert!(fields.iter().any(|field| field == key), "{id}: {key}");
        }
        assert!(!fields.iter().any(|field| field == "boundary"));
    }
    let flat = kinds
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == "flatFinish")
        .unwrap();
    assert_ne!(flat["available"], false, "flatFinish has a strategy");
    let wall = kinds
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == "wallFinish")
        .unwrap();
    assert_ne!(wall["available"], false, "wallFinish has a strategy");
    let fields = wall["editableParams"].as_array().unwrap();
    for key in ["cutDirection", "leaveWalls", "leaveFloors", "springPasses"] {
        assert!(fields.iter().any(|field| field == key), "{key}: {fields:?}");
    }
    let slot = kinds
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == "slot")
        .unwrap();
    assert_ne!(slot["available"], false, "slot has a strategy");
    let fields = slot["editableParams"].as_array().unwrap();
    for key in [
        "stepdown",
        "stepover",
        "leaveWalls",
        "leaveFloors",
        "floorZ",
        "chipClearance",
    ] {
        assert!(fields.iter().any(|field| field == key), "{key}: {fields:?}");
    }
    for key in ["radialEngagementPct", "cutDirection"] {
        assert!(
            !fields.iter().any(|field| field == key),
            "{key}: {fields:?}"
        );
    }
    let profile = kinds
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["id"] == "contour")
        .unwrap();
    let fields = profile["editableParams"].as_array().unwrap();
    for key in [
        "leadInType",
        "leadInSize",
        "leadOutType",
        "leadOutSize",
        "profileStart",
        "breakthrough",
        "stickout",
        "roughingStepdown",
        "roughingStepover",
        "roughingFeed",
    ] {
        assert!(fields.iter().any(|field| field == key), "{key}: {fields:?}");
    }
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = &initial["setups"][0]["id"];
    json_request(
        "POST",
        &job.path("/ops"),
        json!({"kind":"flatFinish","setup":setup,"targets":{"faces":["face-9999"]}}),
        Some(1),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(rev(&get(&job.route).await), 1);

    let committed = json_request(
        "POST",
        &job.path("/ops"),
        json!({"kind":"pencil","setup":setup,"targets":{"faces":["face-9999"]}}),
        Some(1),
        StatusCode::OK,
    )
    .await;
    assert_eq!(rev(&committed), 2);
    assert_eq!(committed["op"]["status"], "refused");
    assert!(
        committed["op"]["reason"]
            .as_str()
            .unwrap()
            .contains("Face 9999")
    );
}

#[tokio::test]
async fn old_job_engine_fields_are_ignored_on_restore() {
    let job = Job::cube().await;
    let baseline = job.plan(1).await;
    let mut saved = get(&job.path("/file")).await;
    saved["engine"]["engine"] = json!("next");
    saved["engine"]["operations"][0]["engine"] = json!("old");
    let restored = job.edit("PUT", "/file", saved, 1).await;
    let snapshot = job.plan(rev(&restored)).await;
    assert_eq!(snapshot["programEmpty"], baseline["programEmpty"]);
    let saved_again = get(&job.path("/file")).await;
    assert!(saved_again["engine"].get("engine").is_none());
    assert!(
        saved_again["engine"]["operations"][0]
            .get("engine")
            .is_none()
    );
}

#[tokio::test]
async fn slot_strategy_reports_corners_and_accepts_allowance_edits() {
    let (job, snapshot) = bracket().await;
    let slot = ops(&snapshot)
        .find(|op| op["kind"] == "slot" && op["name"] == "Mill 12 mm slot")
        .unwrap();
    assert_eq!(slot["status"], "generated", "{slot}");
    let id = slot["id"].as_str().unwrap();
    let corners = slot["readouts"]["slot"]["leftovers"].as_array().unwrap();
    assert_eq!(corners.len(), 2, "{slot}");
    for corner in corners {
        assert!(corner["remainingMm"].as_f64().is_some_and(|mm| mm > 0.0));
        assert!(
            snapshot["readiness"]["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|note| {
                    note["kind"] == "left"
                        && note["target"]["op"] == id
                        && note["target"]["wallLeftover"] == corner["name"]
                }),
            "{corner}"
        );
    }

    let params = json!({"leaveFloors":0.10,"chipClearance":false,"rampAngle":5.0});
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":params}),
            rev(&snapshot),
        )
        .await;
    let snapshot = job.plan(rev(&edit)).await;
    let slot = op_by_id(&snapshot, id);
    assert_eq!(slot["status"], "generated", "{slot}");
    assert_params(slot, &params);
    assert_eq!(slot["readouts"]["slot"]["floorAllowanceMm"], 0.10);
}

#[tokio::test]
async fn adaptive_ramp_angle_is_a_user_setting() {
    let (job, initial) = bracket().await;
    let top = &initial["setups"][0];
    let operations = top["ops"].as_array().unwrap();
    let index = operations
        .iter()
        .position(|op| op["name"] == "Machine 1 × Ø20 mm")
        .unwrap();
    // Clear the bore before its default operation, through a helical entry.
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({
                "kind":"adaptive", "setup":top["id"], "after":operations[index - 1]["id"],
                "targets":{"features":["holes:20"]},
            }),
            rev(&initial),
        )
        .await;
    let id = added["op"]["id"].as_str().unwrap().to_owned();
    let plan = job.plan(rev(&added)).await;
    let op = op_by_id(&plan, &id);
    assert_eq!(op["status"], "generated", "{op}");
    assert!(op["editableParams"].as_array().map_or(true, |fields| {
        fields.iter().any(|field| field == "rampAngle")
    }));
    let ramps = |op: &Value| op["timeBreakdown"]["ramps"].as_f64().unwrap();
    let before = ramps(op);
    assert!(before > 0.0, "{op}");

    let params = json!({"rampAngle":6.0});
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":params}),
            rev(&plan),
        )
        .await;
    let plan = job.plan(rev(&edit)).await;
    let op = op_by_id(&plan, &id);
    assert_eq!(op["status"], "generated", "{op}");
    assert_params(op, &params);
    let after = ramps(op);
    assert!(after < before, "ramp time {before:.2} s -> {after:.2} s");

    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"rampAngle":95.0}}),
            rev(&plan),
        )
        .await;
    let plan = job.plan(rev(&edit)).await;
    let op = op_by_id(&plan, &id);
    assert_ne!(op["status"], "generated", "{op}");
}

#[tokio::test]
async fn a_slot_ramps_at_its_own_ramp_feed() {
    let (job, snapshot) = bracket().await;
    let slot = ops(&snapshot)
        .find(|op| op["kind"] == "slot" && op["name"] == "Mill 6 mm slot")
        .unwrap();
    assert_eq!(slot["status"], "generated", "{slot}");
    let id = slot["id"].as_str().unwrap().to_owned();
    // Unset, it ramps at the plunge feed, and its Ramp row says so.
    let plunge = slot["params"]["plunge"]["value"].as_f64().unwrap();
    assert_eq!(
        slot["params"]["ramp"]["value"].as_f64(),
        Some(plunge),
        "{slot}"
    );
    assert_eq!(slot["params"]["ramp"]["source"], "calc");
    let ramps = |op: &Value| op["timeBreakdown"]["ramps"].as_f64().unwrap();
    let before = ramps(slot);
    assert!(before > 0.0, "{slot}");

    let half = (plunge / 2.0).round();
    let params = json!({"ramp": half});
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":params}),
            rev(&snapshot),
        )
        .await;
    let snapshot = job.plan(rev(&edit)).await;
    let slot = op_by_id(&snapshot, &id);
    assert_eq!(slot["status"], "generated", "{slot}");
    assert_eq!(
        slot["params"]["ramp"]["value"].as_f64(),
        Some(half),
        "{slot}"
    );
    assert_eq!(slot["params"]["ramp"]["source"], "override");
    assert_eq!(slot["params"]["plunge"]["value"].as_f64(), Some(plunge));
    let after = ramps(slot);
    assert!(
        // Ramps slow to half speed; the few straight plunges keep theirs.
        after > before * 1.8 && after <= before * plunge / half + 0.05,
        "ramp time {before:.2} s -> {after:.2} s at half the feed"
    );
}
