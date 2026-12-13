use axum::http::{Request, header};
use chipwise_cam::spec::targets;
use tower::ServiceExt;

use crate::common::*;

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
    // A feed edit publishes and verifies a new clock even when the facing
    // planner can keep every move and write the new rates onto that path.
    assert_eq!(
        facing(&changed["job"])["planning"],
        json!({"source":"reused","timeMs":0.0})
    );
    assert_eq!(changed["op"]["params"]["feed"]["source"], "override");
    assert_eq!(changed["job"]["verification"]["current"], false);
    assert_eq!(job.verify(3).await["rev"], 3);
    let slower = json_request(
        "GET",
        &job.path("/sim?rev=3&resolution=32"),
        Value::Null,
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(slower["rev"], 3);
    assert!(slower["total"].as_f64().unwrap() > playback["total"].as_f64().unwrap());
    for field in ["from", "to", "move"] {
        assert!(playback["segments"][field].is_array(), "{field}");
        assert!(
            slower["segments"][field] == playback["segments"][field],
            "feed changed {field}"
        );
    }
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

/// A geometry pick made while the plan of an earlier edit is still being
/// made is taken at once, checked against the features of the last plan.
#[tokio::test]
async fn geometry_picks_do_not_wait_for_the_plan_in_progress() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let flat = ops(&initial).find(|op| op["kind"] == "flatFinish").unwrap();
    let path = job.path(&format!("/ops/{}", flat["id"].as_str().unwrap()));
    let edit = |body: Value, rev: u64, status: StatusCode| {
        let request = Request::builder()
            .method("PATCH")
            .uri(&path)
            .header(header::HOST, "127.0.0.1:8737")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::IF_MATCH, rev.to_string())
            .header("Prefer", "respond-async")
            .body(Body::from(body.to_string()))
            .unwrap();
        async move {
            let response = app().clone().oneshot(request).await.unwrap();
            let bytes = response_bytes(response, status).await;
            serde_json::from_slice::<Value>(&bytes).unwrap()
        }
    };
    let feed = flat["params"]["feed"]["value"].as_f64().unwrap() as u64 - 100;
    let first = edit(json!({"params":{"feed":feed}}), 1, StatusCode::OK).await;
    assert_eq!(first["job"]["planning"], true);
    let picked = edit(json!({"targets":flat["targets"]}), 2, StatusCode::OK).await;
    assert_eq!(rev(&picked), 3);
    // A pick of geometry the part does not have is still refused, unapplied.
    let failed = edit(
        json!({"targets":{"faces":["face-9999"]}}),
        3,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(
        failed["error"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("geometry"),
        "{failed}"
    );
    let planned = job.plan(3).await;
    assert_eq!(
        op_by_id(&planned, flat["id"].as_str().unwrap())["targets"],
        flat["targets"]
    );
}

/// A roughing toolpath added for a pocket floor is planned ahead of that
/// floor's finish, which still plans once it is switched back on.
#[tokio::test]
async fn pocket_floor_finish_plans_after_an_added_adaptive() {
    let job = Job::upload_step(
        "pocket.step",
        include_bytes!("../../../../cam/fixtures/coupons/pocket.step"),
    )
    .await;
    let initial = job.plan(1).await;
    let top = &initial["setups"][0];
    let finish = ops(&initial)
        .find(|op| {
            op["kind"] == "flatFinish"
                && op["name"]
                    .as_str()
                    .is_some_and(|name| name.starts_with("Finish floor"))
        })
        .expect("the pocket floor finish");
    assert_eq!(finish["status"], "generated", "{finish}");
    let finish_id = finish["id"].as_str().unwrap();
    let finish_path = format!("/ops/{finish_id}");
    let rough = ops(&initial)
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
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({
                "kind": "adaptive", "setup": top["id"], "after": rough["id"],
                "targets": finish["targets"]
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
        failed["error"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("geometry"),
        "{failed}"
    );
    let after = get(&job.route).await;
    assert_eq!(rev(&after), rev(&current));
    assert_eq!(op_by_id(&after, &id), before);
}

#[tokio::test]
async fn rest_kinds_keep_their_settings_and_pencil_reports_an_invalid_face() {
    let kinds = get("/api/operation-kinds").await;
    for id in ["rest", "restRough", "pencil"] {
        let entry = kinds
            .as_array()
            .unwrap()
            .iter()
            .find(|kind| kind["id"] == id)
            .unwrap();
        assert_eq!(entry["available"] == false, id == "restRough");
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
        "leaveWalls",
        "leaveFloors",
        "floorZ",
        "chipClearance",
    ] {
        assert!(fields.iter().any(|field| field == key), "{key}: {fields:?}");
    }
    for key in ["radialEngagementPct", "cutDirection", "stepover"] {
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
        "leadInRadius",
        "leadInSweep",
        "leadInLine",
        "leadOutDifferent",
        "leadOutRadius",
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

    // Surface finishes validate face identities on edit as well.
    let refused = json_request(
        "POST",
        &job.path("/ops"),
        json!({"kind":"pencil","setup":setup,"targets":{"faces":["face-9999"]}}),
        Some(1),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    // The refusal names the problem, never the native face number.
    let error = refused["error"].as_str().unwrap();
    assert!(error.contains("no longer in the model"), "{refused}");
    assert!(!error.contains("9999"), "{refused}");
    assert_eq!(rev(&get(&job.route).await), 1);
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

/// The slots coupon planned once: a 12 mm slot open at one edge with a
/// square end, and a closed 6 mm slot with round ends.
async fn slots_coupon() -> (Job, Value) {
    let job = Job::upload_step(
        "slots.step",
        include_bytes!("../../../../cam/fixtures/coupons/slots.step"),
    )
    .await;
    let snapshot = job.plan(1).await;
    (job, snapshot)
}

fn slot_named<'a>(snapshot: &'a Value, name: &str) -> &'a Value {
    ops(snapshot)
        .find(|op| op["kind"] == targets::SLOT && op["name"] == name)
        .unwrap_or_else(|| {
            panic!(
                "no {name} among {:?}",
                ops(snapshot)
                    .map(|op| format!("{} {} {}", op["kind"], op["name"], op["status"]))
                    .collect::<Vec<_>>()
            )
        })
}

/// A slot that ends square shows the two corners its cutter cannot reach
/// as readouts on the toolpath, and takes allowance edits. They are not
/// reported as notes: stock left is seen in the stock view.
#[tokio::test]
async fn a_square_ended_slot_reports_its_corners_and_accepts_allowance_edits() {
    let (job, snapshot) = slots_coupon().await;
    let slot = slot_named(&snapshot, "Mill 12 mm slot");
    assert_eq!(slot["status"], "generated", "{slot}");
    let id = slot["id"].as_str().unwrap();
    let corners = slot["readouts"]["slot"]["leftovers"].as_array().unwrap();
    assert_eq!(corners.len(), 2, "{slot}");
    for corner in corners {
        // A cutter of radius r leaves r(sqrt 2 - 1) in a square corner.
        let radius = corner["radiusMm"].as_f64().unwrap();
        let remaining = corner["remainingMm"].as_f64().unwrap();
        let unreached = radius * (std::f64::consts::SQRT_2 - 1.0);
        assert!((remaining - unreached).abs() < 1e-9, "{corner}");
        assert!(
            !snapshot["readiness"]["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|note| note["kind"] == "left" && note["target"]["op"] == id),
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
async fn a_slot_ramps_at_its_own_ramp_feed() {
    let (job, snapshot) = slots_coupon().await;
    let slot = slot_named(&snapshot, "Mill 6 mm slot");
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

/// A toolpath's tool changes only when the person changes it: picking a
/// tool on the facing leaves every other toolpath's automatic tool alone.
#[tokio::test]
async fn changing_one_tool_leaves_the_other_toolpaths_tools() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let before: Vec<(Value, Value)> = ops(&initial)
        .map(|op| (op["id"].clone(), op["toolId"].clone()))
        .collect();
    let face = facing(&initial);
    let other = initial["toolLibrary"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["type"] == "end_mill" && tool["id"] != face["toolId"])
        .unwrap()["id"]
        .clone();
    let edited = job
        .edit(
            "PATCH",
            &format!("/ops/{}", face["id"].as_str().unwrap()),
            json!({"toolId":other}),
            rev(&initial),
        )
        .await;
    let after = job.plan(rev(&edited)).await;
    for (id, tool) in before {
        let now = ops(&after).find(|op| op["id"] == id).unwrap();
        if id == face["id"] {
            assert_eq!(now["toolId"], other);
        } else {
            assert_eq!(now["toolId"], tool, "{}", now["name"]);
        }
    }
}

/// Stock accuracy is the simulation's: changing it plans no toolpath again,
/// and the stock is drawn on a finer grid.
#[tokio::test]
async fn stock_accuracy_reuses_every_toolpath_and_draws_a_finer_stock() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    assert_eq!(initial["settings"]["simulation"]["accuracy"], "normal");
    let drawn = |revision: u64| {
        let path = job.path(&format!("/sim?rev={revision}"));
        async move {
            let sim = json_request("GET", &path, Value::Null, None, StatusCode::OK).await;
            sim["volume"]["dims"]
                .as_array()
                .unwrap()
                .iter()
                .map(|cells| cells.as_u64().unwrap())
                .max()
                .unwrap()
        }
    };
    assert_eq!(drawn(1).await, 192);
    // The first edit of an opened job plans its authored form; the edits
    // after it are what reuse.
    let fine = job
        .settings(json!({"simulation":{"accuracy":"fine"}}), 1)
        .await;
    assert_eq!(drawn(rev(&fine)).await, 288);
    let finest = job
        .settings(json!({"simulation":{"accuracy":"finest"}}), rev(&fine))
        .await;
    for op in ops(&finest) {
        assert_eq!(op["planning"]["source"], "reused", "{}", op["name"]);
    }
    assert_eq!(drawn(rev(&finest)).await, 384);
    let refused = json_request(
        "PATCH",
        &job.path("/settings"),
        json!({"simulation":{"accuracy":"coarse"}}),
        Some(rev(&finest)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("simulation.accuracy"),
        "{refused}"
    );
}

#[tokio::test]
async fn custom_stock_accuracy_tracks_actual_grid_and_rejects_invalid_values() {
    let job = Job::cube().await;
    job.plan(1).await;
    let custom = job
        .settings(json!({"simulation":{"accuracy":{"custom":0.08}}}), 1)
        .await;

    let revision = rev(&custom);
    let sim = get(&job.path(&format!("/sim?rev={revision}&resolution=32"))).await;
    let pitches = sim["stockPitchMm"].as_array().unwrap();
    assert_eq!(pitches.len(), 3);
    for (axis, pitch) in pitches.iter().enumerate() {
        let extent = sim["volume"]["max"][axis].as_f64().unwrap()
            - sim["volume"]["min"][axis].as_f64().unwrap();
        let expected = extent / (extent / 0.08 - 1e-9).ceil();
        assert!((pitch.as_f64().unwrap() - expected).abs() < 1e-10);
    }
    for invalid in [json!(0), json!(-1), json!("0.2")] {
        json_request(
            "PATCH",
            &job.path("/settings"),
            json!({"simulation":{"accuracy":{"custom":invalid}}}),
            Some(revision),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    let restored = job
        .settings(json!({"simulation":{"accuracy":"normal"}}), revision)
        .await;
    for op in ops(&restored) {
        assert_eq!(op["planning"]["source"], "reused");
    }
    let normal = get(&job.path(&format!("/sim?rev={}", rev(&restored)))).await;
    assert!(normal["stockPitchMm"][0].as_f64().unwrap() > 0.15);
}

/// Check the producer-to-workbench handoff independently of post formatting.
#[tokio::test]
async fn thin_chip_evidence_follows_the_edited_cut_and_clears_on_restore() {
    let job = Job::cube().await;
    let plan = job.plan(1).await;
    let op = facing(&plan);
    let id = op["id"].as_str().unwrap();
    let feed = op["params"]["feed"]["value"].as_f64().unwrap();
    let path = format!("/ops/{id}");
    let rubbing = |job: &Value| {
        job["readiness"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|note| note["kind"] == "rubbing" && note["target"]["op"] == id)
            .cloned()
            .collect::<Vec<_>>()
    };
    assert!(rubbing(&plan).is_empty());
    let low = job
        .edit(
            "PATCH",
            &path,
            json!({"params":{"feed":feed / 100.}}),
            rev(&plan),
        )
        .await;
    let notes = rubbing(&low["job"]);
    assert_eq!(notes.len(), 1, "{}", low["op"]);
    let cause = &notes[0]["cause"];
    assert_eq!(cause["code"], "feeds.thin_chip");
    assert_eq!(cause["unit"], "mm");
    let actual = cause["observed"].as_f64().unwrap();
    assert!(actual > 0. && actual < cause["limit"].as_f64().unwrap());
    assert_eq!(notes[0]["targets"][0]["cause"], *cause);
    let restored = job
        .edit("PATCH", &path, json!({"params":{"feed":feed}}), rev(&low))
        .await;
    assert!(rubbing(&restored["job"]).is_empty());
}
