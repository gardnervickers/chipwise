use crate::common::*;
use crate::posted::check_sheet_heights;

const FLIP: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/flip.step");
const DRILLED_PLATE: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/drilled-plate.step");

/// Two sides the operator sets up each post in their own work offset, and
/// the second side's replay starts from the stock the first left (#45). The
/// flip coupon has a pocket on each side.
#[tokio::test]
async fn two_sides_post_and_replay_in_their_own_offsets() {
    assert_two_sides(&Job::upload_step("flip.step", FLIP).await, "Flip coupon").await;
}

async fn assert_two_sides(job: &Job, name: &str) {
    let plan = job.plan(1).await;
    assert_no_rubbing(name, &plan);
    let setups = plan["setups"].as_array().unwrap();
    assert_eq!(setups.len(), 2, "{}", plan["readiness"]);
    let [primary, second] = setups.as_slice() else {
        unreachable!();
    };
    assert_eq!(primary["side"], "top");
    assert_eq!(primary["wcs"], "G54");
    assert_eq!(second["side"], "bottom");
    assert_eq!(second["wcs"], "G55");
    assert!(
        second["ops"]
            .as_array()
            .unwrap()
            .iter()
            .any(|op| op["kind"] == "facing" && op["status"] == "generated"),
        "{}",
        second["ops"]
    );
    // Both sides are roughed and finished down to their pocket floors: the
    // 4 mm top pocket under the 1 mm top allowance, and the 3 mm one beneath.
    for (setup, kind, op_name) in [
        (primary, "adaptive", "Rough stock"),
        (primary, "flatFinish", "Finish top face Z-1"),
        (primary, "flatFinish", "Finish floor Z-5"),
        (primary, "contour", "Mill outside profile"),
        (second, "adaptive", "Rough stock"),
        (second, "flatFinish", "Finish floor Z-4"),
    ] {
        assert!(
            setup["ops"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["kind"] == kind
                    && op["name"] == op_name
                    && op["status"] == "generated"),
            "{name} {} {kind} {op_name}: {}",
            setup["side"],
            setup["ops"]
        );
    }
    let report = job.verify(1).await;
    assert_verification_passed(&report);
    for (index, setup) in setups.iter().enumerate() {
        let id = setup["id"].as_str().unwrap();
        let manifest = get(&job.path(&format!("/sim?rev=1&setup={id}&resolution=32"))).await;
        assert_eq!(manifest["summary"]["stockTransferred"], index > 0);
        assert_eq!(manifest["stockInspection"], true);
        // Before either setup starts, sample the same layer of the
        // original 1 mm top allowance. After the flip that layer is at
        // the bottom and must have been removed by the earlier facing.
        let volume = &manifest["volume"];
        let mid = |i: usize| {
            (volume["min"][i].as_f64().unwrap() + volume["max"][i].as_f64().unwrap()) * 0.5
        };
        let z = if index == 0 {
            volume["max"][2].as_f64().unwrap() - 0.5
        } else {
            volume["min"][2].as_f64().unwrap() + 0.5
        };
        let section = get(&job.path(&format!(
            "/sim/section?rev=1&setup={id}&plane=XY&x={}&y={}&z={z}&span=2&clock=0",
            mid(0),
            mid(1)
        )))
        .await;
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let pixels = STANDARD
            .decode(section["pixels"].as_str().unwrap())
            .unwrap();
        assert_eq!(pixels.len(), 256 * 256);
        assert!(pixels.iter().all(|code| code & 1 == u8::from(index == 0)));
        assert_eq!(manifest["summary"]["collisions"], 0);
        assert_eq!(manifest["summary"]["gougeMaxMm"], 0.0);
    }
    let post = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    assert_eq!(post["export"]["eligible"], true, "{post}");
    let files = post["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{post}");
    for (index, file) in files.iter().enumerate() {
        assert_eq!(file["setup"], setups[index]["id"]);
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
            "{name} setup {} output is missing {wcs}",
            index + 1
        );
    }
    // The second side starts from the stock the first left: the blank, 2 mm
    // over the 40 x 30 x 12 part on each side and 1 mm above and below, less
    // the 1 mm the top facing took. With no grip set the vise grips 15% of
    // that height, at least 6 mm and at most half: 6 mm of 13, so the stock
    // stands 7 mm proud.
    let (sheets, text) = check_sheet_heights(name, job).await;
    assert_eq!(sheets.len(), 2, "{name}");
    for (sheet, wcs) in sheets.iter().zip(["G54", "G55"]) {
        assert_eq!(sheet.sheet["wcs"], wcs, "{name}");
        assert!(sheet.facing_retract, "{name} {wcs}");
    }
    let flip = &sheets[1];
    let holding = |label: &str| {
        flip.sheet["hold"]
            .as_array()
            .unwrap()
            .iter()
            .find(|fact| fact["label"] == label)
            .unwrap_or_else(|| panic!("{name}: no {label} in {}", flip.sheet["hold"]))["value"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(holding("Stock on entry"), "44 × 34 × 13 mm");
    let vise = holding("Vise");
    assert!(
        vise.contains("Grip bottom 6.0 mm. Stock stands 7.0 mm proud."),
        "{vise}"
    );
    assert!(text.contains("Stock on entry 44 x 34 x 13 mm"), "{text}");
    assert!(
        text.contains("Check: Z0 is 7.0 mm above the jaw tops."),
        "{text}"
    );
    assert!(
        flip.program
            .contains("(PROGRAM Stock = 44.00 x 34.00 x 13.00 mm)")
    );
    assert!(
        flip.program
            .contains("(PROGRAM Z0 is 7.0 mm above the jaw tops)")
    );
}

#[tokio::test]
async fn fixture_put_preserves_operation_scope_and_geometry() {
    let job = Job::cube().await;
    let snapshot = job.plan(1).await;
    let roughing_op = ops(&snapshot)
        .find(|op| op["kind"] == "adaptive")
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
    let covered = op_by_id(&snapshot, roughing);
    // It cuts nothing and says why; it does not block the job.
    assert_eq!(covered["status"], "skipped", "{covered}");
    assert!(
        covered["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("keep-outs cover all the stock")),
        "{covered}"
    );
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

/// The table fit warnings. A fit is a warning (Gardner, 2026-12-09: "in
/// general i think we should prefer warning"), never a hold.
fn machine_fit(snapshot: &Value) -> Vec<&Value> {
    let readiness = &snapshot["readiness"];
    let of_fit = |row: &&Value| row["kind"] == "machine_fit";
    assert!(
        !readiness["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| of_fit(&row)),
        "{readiness}"
    );
    readiness["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(of_fit)
        .collect()
}

/// The cube in the default 150 mm vise on the trunnion: the vise, not the
/// part, is too wide for the cradle, and the warning says so and offers the
/// three-axis mill.
#[tokio::test]
async fn a_vise_on_the_trunnion_reports_that_it_does_not_fit_the_cradle() {
    let (job, snapshot) = empty_two_sided_cube().await;
    assert!(machine_fit(&snapshot).is_empty());
    let snapshot = job
        .settings(
            json!({"machine":{"profileId":"xyzac-table-table"}}),
            rev(&snapshot),
        )
        .await;
    let fits = machine_fit(&snapshot);
    let top = fits
        .iter()
        .find(|blocker| blocker["target"]["setup"] == "top")
        .unwrap_or_else(|| panic!("top setup fit blocker: {}", snapshot["readiness"]));
    let text = top["text"].as_str().unwrap();
    assert!(
        text.contains("29.4 × 29.4 mm, 150 mm vise")
            && text.contains("xyzac-table-table")
            && text.contains("92 mm clear across X at the Left cradle cheek"),
        "{text}"
    );
    assert_eq!(
        top["target"]["fix"],
        json!({"settings":{"machine.profileId":"generic-mill"}})
    );
}

#[tokio::test]
async fn a_small_unclamped_part_seats_on_the_trunnion_platter() {
    let job = Job::cube().await;
    let snapshot = job.plan(1).await;
    let snapshot = job
        .settings(
            json!({"machine":{"profileId":"xyzac-table-table"}, "workholding":"none"}),
            rev(&snapshot),
        )
        .await;
    assert!(
        machine_fit(&snapshot).is_empty(),
        "{}",
        snapshot["readiness"]
    );
    let report = job.verify(rev(&snapshot)).await;
    assert_simulation_available(&report);
}

async fn setup_settings(job: &Job, setup: &str, body: Value, prior: u64) -> Value {
    let command = json!({"commands":[{"action":"setupSettings","target":setup,"body":body}]});
    let applied = job.edit("POST", "/commands", command, prior).await;
    job.plan(rev(&applied)).await
}

async fn refused_setup_settings(job: &Job, setup: &str, body: Value, prior: u64) -> Value {
    json_request(
        "POST",
        &job.path("/commands"),
        json!({"commands":[{"action":"setupSettings","target":setup,"body":body}]}),
        Some(prior),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await
}

/// A cube with a manual bottom setup, planned.
/// The cube opened as the workbench opens it, on the three-axis mill, with a
/// setup from the top and one from the bottom and no toolpaths.
async fn empty_two_sided_cube() -> (Job, Value) {
    let job = Job::upload_empty("test-cube.step", CUBE).await;
    let opened = job.plan(1).await;
    let mut planned = job
        .settings(
            json!({"machine":{"profileId":"generic-mill"}}),
            rev(&opened),
        )
        .await;
    for side in ["top", "bottom"] {
        let added = job
            .edit("POST", "/setups", json!({"side": side}), rev(&planned))
            .await;
        planned = job.plan(rev(&added)).await;
    }
    assert_eq!(
        planned["setups"].as_array().unwrap().len(),
        2,
        "{}",
        planned["setups"]
    );
    (job, planned)
}

async fn two_setup_cube() -> (Job, Value) {
    let job = Job::cube().await;
    job.plan(1).await;
    let added = job
        .edit("POST", "/setups", json!({"side":"bottom"}), 1)
        .await;
    let planned = job.plan(rev(&added)).await;
    assert_eq!(
        planned["setups"].as_array().unwrap().len(),
        2,
        "{}",
        planned["setups"]
    );
    (job, planned)
}

#[tokio::test]
async fn setup_settings_set_the_second_setup_across_history_and_file_restore() {
    let (job, initial) = two_setup_cube().await;
    let [top, bottom] = [&initial["setups"][0], &initial["setups"][1]];
    let id = bottom["id"].as_str().unwrap();
    let planned = setup_settings(
        &job,
        id,
        json!({"origin":{"x":"center","y":"center","z":"stockTop"},"wcs":"G57",
            "fixture":"plate","note":"Soft jaws"}),
        rev(&initial),
    )
    .await;
    let [new_top, new_bottom] = [&planned["setups"][0], &planned["setups"][1]];
    assert_eq!(new_bottom["wcs"], "G57");
    assert_eq!(new_bottom["fixture"], "plate");
    assert_eq!(new_bottom["setupSettings"]["note"], "Soft jaws");
    assert_ne!(
        new_bottom["frame"]["originModel"],
        bottom["frame"]["originModel"]
    );
    // The first setup keeps the job-level origin and offset.
    assert_eq!(new_top["wcs"], top["wcs"]);
    assert_eq!(new_top["frame"], top["frame"]);
    assert_eq!(planned["history"]["undo"], "Apply changes");

    let undone = json_request(
        "POST",
        "/api/undo",
        json!({"jobId":job.id,"rev":rev(&planned)}),
        None,
        StatusCode::OK,
    )
    .await;
    let undone = job.plan(rev(&undone)).await;
    assert_eq!(undone["setups"][1]["wcs"], bottom["wcs"]);
    assert_eq!(undone["setups"][1]["frame"], bottom["frame"]);
    assert!(undone["setups"][1]["setupSettings"].is_null());

    let redone = json_request(
        "POST",
        "/api/redo",
        json!({"jobId":job.id}),
        Some(rev(&undone)),
        StatusCode::OK,
    )
    .await;
    let redone = job.plan(rev(&redone)).await;
    assert_eq!(redone["setups"][1]["wcs"], "G57");
    let saved = get(&job.path("/file")).await;
    assert_eq!(saved["setup_settings"][id]["wcs"], "G57", "{saved}");

    let reset = setup_settings(
        &job,
        id,
        json!({"origin":null,"wcs":null,"fixture":null,"note":null}),
        rev(&redone),
    )
    .await;
    assert_eq!(reset["setups"][1]["wcs"], bottom["wcs"]);
    assert_eq!(reset["setups"][1]["frame"], bottom["frame"]);
    let restored = job.edit("PUT", "/file", saved, rev(&reset)).await;
    let restored = job.plan(rev(&restored)).await;
    assert_eq!(restored["setups"][1]["wcs"], "G57");
    assert_eq!(restored["setups"][1]["frame"], new_bottom["frame"]);
    assert_eq!(restored["setups"][0]["frame"], top["frame"]);
}

#[tokio::test]
async fn setup_settings_null_restores_the_fallback_and_rejects_bad_values() {
    let (job, initial) = two_setup_cube().await;
    let [top, bottom] = [&initial["setups"][0], &initial["setups"][1]];
    let id = bottom["id"].as_str().unwrap();
    let top_id = top["id"].as_str().unwrap();
    let prior = rev(&initial);
    for (setup, body) in [
        (id, json!({"wcs":"G60"})),
        (id, json!({"origin":{"z":"middle"}})),
        (id, json!({"origin":{"ref":"table"}})),
        (id, json!({"origin":{"ref":"model"}})),
        (id, json!({"fixture":"magnet"})),
        (id, json!({"color":"red"})),
        ("missing", json!({"wcs":"G57"})),
    ] {
        refused_setup_settings(&job, setup, body, prior).await;
    }
    assert_eq!(rev(&job.plan(prior).await), prior);

    // The first setup's zero and offset are its own settings, as any
    // setup's; null restores the planner's.
    let model = setup_settings(
        &job,
        top_id,
        json!({"origin":{"x":"min","y":"min","z":"stockTop","ref":"part"},"wcs":"G56"}),
        prior,
    )
    .await;
    assert_eq!(model["setups"][0]["setupSettings"]["origin"]["ref"], "part");
    assert!(model["settings"]["origin"].is_null() && model["settings"]["wcs"].is_null());
    assert_eq!(model["setups"][0]["wcs"], "G56");
    // Another setup cannot claim an offset a setup has taken.
    let duplicate = refused_setup_settings(&job, id, json!({"wcs":"G56"}), rev(&model)).await;
    assert!(
        duplicate["error"]
            .as_str()
            .unwrap()
            .contains("already used by setup"),
        "{duplicate}"
    );
    let [stock_origin, model_origin] = [top, &model["setups"][0]]
        .map(|setup| setup["frame"]["originModel"].as_array().unwrap().clone());
    // The default cube stock extends 2 mm past the model on each side.
    for axis in 0..2 {
        let shift = model_origin[axis].as_f64().unwrap() - stock_origin[axis].as_f64().unwrap();
        assert!(
            (shift - 2.0).abs() < 1e-6,
            "{stock_origin:?} {model_origin:?}"
        );
    }
    assert_eq!(model_origin[2], stock_origin[2]);
    let reset = setup_settings(&job, top_id, json!({"origin":null,"wcs":null}), rev(&model)).await;
    assert_eq!(reset["setups"][0]["wcs"], "G54");
    assert_eq!(reset["setups"][0]["frame"], top["frame"]);
    assert_eq!(reset["setups"][1]["frame"], bottom["frame"]);
}

/// A zero picked on a box snap: an edge middle at mid-height, then shifted
/// along the setup's axes. The snapshot echoes it back as written.
#[tokio::test]
async fn setup_zero_takes_a_middle_height_and_a_shift() {
    let (job, initial) = two_setup_cube().await;
    let top = &initial["setups"][0];
    let top_id = top["id"].as_str().unwrap();
    let prior = rev(&initial);
    for body in [
        json!({"origin":{"offset":[1, 2]}}),
        json!({"origin":{"offset":"up"}}),
        json!({"origin":{"offset":[1e9, 0, 0]}}),
    ] {
        refused_setup_settings(&job, top_id, body, prior).await;
    }
    let picked = setup_settings(
        &job,
        top_id,
        json!({"origin":{"x":"center","y":"min","z":"center","ref":"stock","offset":[1, 2, -3]}}),
        prior,
    )
    .await;
    let setup = &picked["setups"][0];
    assert_eq!(setup["origin"]["z"], "center", "{}", setup["origin"]);
    assert_eq!(setup["origin"]["offset"], json!([1., 2., -3.]));
    assert!(
        setup["touchOff"]
            .as_str()
            .unwrap()
            .contains("shifted X+1 Y+2 Z-3"),
        "{}",
        setup["touchOff"]
    );
    // The default zero is the stock's top front-left corner, so the stock
    // box in work coordinates gives the move: half its width in X, half its
    // height down in Z, then the shift.
    let size: [f64; 3] = std::array::from_fn(|i| {
        top["stockBounds"]["max"][i].as_f64().unwrap()
            - top["stockBounds"]["min"][i].as_f64().unwrap()
    });
    let want = [size[0] / 2. + 1., 2., -size[2] / 2. - 3.];
    for axis in 0..3 {
        let moved = setup["frame"]["originModel"][axis].as_f64().unwrap()
            - top["frame"]["originModel"][axis].as_f64().unwrap();
        assert!(
            (moved - want[axis]).abs() < 1e-6,
            "axis {axis}: {moved} vs {}",
            want[axis]
        );
    }
    let reset = setup_settings(&job, top_id, json!({"origin":null}), rev(&picked)).await;
    assert_eq!(reset["setups"][0]["frame"], top["frame"]);
    assert!(reset["setups"][0]["origin"]["offset"].is_null());
}

#[tokio::test]
async fn fixture_items_scoped_to_one_setup_leave_the_others_alone() {
    let (job, initial) = two_setup_cube().await;
    let top = &initial["setups"][0];
    let id = initial["setups"][1]["id"].as_str().unwrap();
    let item = |setup: Value| {
        json!({"items":[{"id":"stop","kind":"keepout","center":[-30.0,-30.0],"size":[5.0,5.0],
            "height":10.0,"setup":setup}]})
    };
    json_request(
        "PUT",
        &job.path("/fixtures"),
        item(json!("missing")),
        Some(rev(&initial)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let scoped = job
        .edit("PUT", "/fixtures", item(json!([id])), rev(&initial))
        .await;
    let planned = job.plan(rev(&scoped)).await;
    let names = |setup: &Value| {
        setup["fixtures"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| item["id"].clone())
            .collect::<Vec<_>>()
    };
    assert!(
        names(&planned["setups"][1]).contains(&json!("stop")),
        "{}",
        planned["setups"][1]
    );
    assert!(
        !names(&planned["setups"][0]).contains(&json!("stop")),
        "{}",
        planned["setups"][0]
    );
    // The first setup plans exactly as it did without the item.
    let toolpaths = |setup: &Value| {
        setup["ops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|op| (op["id"].clone(), op["status"].clone(), op["zMin"].clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(toolpaths(&planned["setups"][0]), toolpaths(top));
    assert_eq!(names(&planned["setups"][0]), names(top));
}

/// The workbench echoes a setup's snapshot origin back unchanged: on the
/// cube set up from the top and the bottom, with no toolpaths.
#[tokio::test]
async fn setup_settings_round_trip_the_cubes_snapshot_origins() {
    let (job, initial) = empty_two_sided_cube().await;
    check_snapshot_origin_round_trip(job, initial).await;
}

/// Send each of the job's two setups its own snapshot origin and work
/// offset, and require its frame, offset and bounds to stay as they were.
async fn check_snapshot_origin_round_trip(job: Job, initial: Value) {
    let mut prior = rev(&initial);
    let mut expected = initial["setups"].clone();
    for index in 0..2 {
        let setup = &initial["setups"][index];
        let body = json!({"origin": setup["origin"], "wcs": setup["wcs"]});
        let planned = setup_settings(&job, setup["id"].as_str().unwrap(), body, prior).await;
        prior = rev(&planned);
        for field in ["origin", "frame", "wcs", "stockBounds", "partBounds"] {
            assert_eq!(
                planned["setups"][index][field], expected[index][field],
                "setup {index} {field}"
            );
        }
        expected = planned["setups"].clone();
    }
}

fn readiness(plan: &Value) -> (Value, usize, Vec<Value>) {
    let blockers = plan["readiness"]["blockers"].as_array().unwrap();
    let kinds = blockers
        .iter()
        .map(|blocker| blocker["kind"].clone())
        .collect();
    (plan["readiness"]["state"].clone(), blockers.len(), kinds)
}

/// The flip coupon (a pocket on each side) opens with two setups. The second
/// takes its own origin and work offset without moving the first, and its
/// fixture is its own to choose.
#[tokio::test]
async fn the_second_side_takes_its_own_origin_and_offset() {
    let job = Job::upload_step("flip.step", FLIP).await;
    let initial = job.plan(1).await;
    let second = &initial["setups"][1];
    let id = second["id"].as_str().unwrap();
    let origin = json!({"x":"center","y":"min","z":"bottom","ref":"part"});
    let planned = setup_settings(&job, id, json!({"origin": origin, "wcs":"G57"}), 1).await;
    let moved = &planned["setups"][1];
    assert_eq!(moved["wcs"], "G57");
    assert_eq!(
        moved["origin"],
        json!({"reference":"part","x":"center","y":"min","z":"bottom"})
    );
    assert_ne!(
        moved["frame"]["originModel"],
        second["frame"]["originModel"]
    );
    assert_eq!(moved["frame"]["rotation"], second["frame"]["rotation"]);
    assert_eq!(moved["setupSettings"]["wcs"], "G57");
    assert_eq!(planned["setups"][0]["frame"], initial["setups"][0]["frame"]);
    assert!(
        moved["settable"]
            .as_array()
            .unwrap()
            .contains(&json!("fixture")),
        "{moved}"
    );
}

/// A centered first-setup origin keeps the second side, and a fixture box
/// placed in the new work frame inside the stock is a named blocker that
/// leaves the second side in place.
#[tokio::test]
async fn centered_origin_keeps_the_second_side_and_names_an_overlapping_fixture() {
    let job = Job::upload_step("flip.step", FLIP).await;
    let initial = job.plan(1).await;
    let top = initial["setups"][0]["id"].clone();
    let centered = setup_settings(
        &job,
        top.as_str().unwrap(),
        json!({"origin":{"x":"center","y":"center","z":"stockTop","ref":"stock"},"wcs":"G56"}),
        1,
    )
    .await;
    assert_eq!(centered["setups"].as_array().unwrap().len(), 2);
    assert_eq!(readiness(&centered), readiness(&initial));

    // The coupon's stock is 44 x 34 x 14 mm, so this box sits inside it.
    let clamp = json!({"items":[{"id":"k1","kind":"box","center":[-15,0],"size":[10,10],
        "zMin":-14,"zMax":10,"appliesTo":"all","setup":top}]});
    let scoped = job.edit("PUT", "/fixtures", clamp, rev(&centered)).await;
    let scoped = job.plan(rev(&scoped)).await;
    assert_eq!(
        scoped["setups"].as_array().unwrap().len(),
        2,
        "{}",
        scoped["readiness"]
    );
    let blockers = scoped["readiness"]["blockers"].as_array().unwrap();
    let named = format!(
        "Fixture k1 overlaps the stock in setup {}.",
        top.as_str().unwrap()
    );
    assert!(
        blockers.iter().any(|blocker| blocker["text"] == named),
        "{blockers:?}"
    );
}

/// ux40 r2 S7: a clamp that keeps the tool off part of a toolpath's cut
/// is one warning for that toolpath, naming the clamp as the job names it,
/// not a note with its internal id.
#[tokio::test]
async fn a_clamp_that_trims_a_cut_is_a_warning_for_the_toolpath() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let setup = initial["setups"][0]["id"].clone();
    let stock = &initial["setups"][0]["stockBounds"];
    let (x, y, top) = (
        stock["max"][0].as_f64().unwrap(),
        stock["max"][1].as_f64().unwrap(),
        stock["max"][2].as_f64().unwrap(),
    );
    // Over the stock's back right corner, clear of its top.
    let clamp = json!({"items":[{"id":"k1","name":"Toe clamp","kind":"box","center":[x, y],
        "size":[12,12],"zMin":top + 0.5,"zMax":top + 15.,"appliesTo":"all","setup":setup}]});
    let edit = job.edit("PUT", "/fixtures", clamp, rev(&initial)).await;
    let planned = job.plan(rev(&edit)).await;
    job.verify(rev(&planned)).await;
    let issues = get(&job.path("/issues")).await;
    let trims: Vec<_> = issues["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| {
            issue["kind"] == "left" && issue["text"].as_str().unwrap().contains("Toe clamp")
        })
        .collect();
    assert!(!trims.is_empty(), "{issues}");
    for trim in &trims {
        assert_eq!(trim["severity"], "warn", "{trim}");
        assert!(trim["op"]["id"].is_string(), "{trim}");
    }
    assert!(!issues.to_string().contains("'k1'"), "{issues}");
}

/// A work-frame box converted to model coordinates with the snapshot frame
/// (model = Rᵀ·work + originModel) resolves back to the same work box, and
/// stays fixed to the part when the setup origin moves: on the cube set up
/// from the top and the bottom, with no toolpaths.
#[tokio::test]
async fn model_frame_fixtures_round_trip_and_stay_with_the_cube() {
    let (job, initial) = empty_two_sided_cube().await;
    check_model_frame_fixtures(job, initial).await;
}

#[tokio::test]
async fn detached_datum_pad_survives_saved_job_import_and_setup_sheet() {
    const BRACKET: &[u8] = include_bytes!("../../../../cam/samples/bracket.step");
    let part = chipwise_cam::analyse_step(BRACKET).unwrap();
    let mut draft = chipwise::config::Draft::new("bracket.step", &part.sha256);
    draft.add_setup("top", None).unwrap();
    // Enter the model-space corner as work coordinates, as in the bracket
    // trial. G54 starts at the blank's lower XY corner and top Z face.
    let misplaced = json!({"id":"datum-pad","name":"Datum pad","kind":"box",
        "center":[-50,-30],"size":[20,20],"zMin":25,"zMax":35,"setup":"top"});
    draft.fixtures = json!({"items":[misplaced]});
    let job = Job::upload(
        "bracket.step",
        BRACKET,
        Some(serde_json::to_value(draft).unwrap()),
    )
    .await;
    let plan = job.planned(1).await;
    let code = "plan.detached_keep_out";
    let ready = &plan["readiness"];
    let expected_target = json!({"setup":"top", "fixture":"datum-pad", "name":"Datum pad"});
    let report = get(&job.path("/issues")).await;
    let items: Vec<_> = report["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| issue["code"] == code)
        .collect();
    assert_eq!(items.len(), 1, "{ready}");
    let issue = items[0];
    let evidence = &issue["findingEvidence"];
    assert_eq!(issue["severity"], "warn");
    assert_eq!(issue["target"], expected_target);
    assert_eq!(issue["at"], json!({"setup":"top", "xyz":[-50.,-30.,30.]}));
    assert_eq!(
        evidence["body"],
        json!({"kind":"fixture", "name":"datum-pad"})
    );
    assert_eq!(
        evidence["bounds"],
        json!({"min":[-60.,-40.,25.], "max":[-40.,-20.,35.]})
    );
    assert!(
        !ready["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|blocker| blocker["target"]["fixture"] == "datum-pad")
    );
    let sheet = get(&job.path("/setup-sheet.json")).await;
    assert!(
        sheet["findings"].as_array().unwrap().contains(evidence),
        "{sheet}"
    );
    let warnings: Vec<_> = sheet["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|warning| warning["finding"] == evidence["id"])
        .collect();
    assert_eq!(warnings.len(), 1, "{sheet}");
    assert_eq!(warnings[0]["setup"], "top");
    assert_eq!(warnings[0]["fixture"], "datum-pad");
    let wording = warnings[0]["text"].as_str().unwrap();
    assert!(wording.contains("setup 1"), "{wording}");
    assert!(wording.contains("work X−50 Y−30 Z30 mm"), "{wording}");

    // Make the pad just touch the blank face at the intended XY corner.
    // Touching is neither a detached warning nor a stock-overlap blocker.
    let mut fixed = misplaced;
    fixed["center"] = json!([12, 12]);
    fixed["zMin"] = json!(0);
    fixed["zMax"] = json!(10);
    let edit = job
        .edit("PUT", "/fixtures", json!({"items":[fixed]}), rev(&plan))
        .await;
    let plan = job.planned(rev(&edit)).await;
    assert!(
        plan["readiness"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|note| note["diagnostic"]["findingEvidence"]["code"] != code)
    );
    assert!(
        plan["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|blocker| blocker["target"]["fixture"] != "datum-pad")
    );
}

/// Put a keep-out beside the stock in each of the job's two setups, given
/// in model coordinates, and check each resolves to the work box it was
/// made from and stays with the part when the first setup's origin moves.
async fn check_model_frame_fixtures(job: Job, initial: Value) {
    let to_model = |setup: &Value, work: [f64; 3]| -> [f64; 3] {
        let rotation = &setup["frame"]["rotation"];
        let origin = &setup["frame"]["originModel"];
        std::array::from_fn(|i| {
            (0..3)
                .map(|j| rotation[j][i].as_f64().unwrap() * work[j])
                .sum::<f64>()
                + origin[i].as_f64().unwrap()
        })
    };
    let model_box = |setup: &Value, lo: [f64; 3], hi: [f64; 3]| {
        let [a, b] = [to_model(setup, lo), to_model(setup, hi)];
        let [min, max]: [[f64; 3]; 2] = [
            std::array::from_fn(|i| a[i].min(b[i])),
            std::array::from_fn(|i| a[i].max(b[i])),
        ];
        json!({"center":[(min[0]+max[0])/2.,(min[1]+max[1])/2.],"size":[max[0]-min[0],max[1]-min[1]],
            "zMin":min[2],"zMax":max[2]})
    };
    let resolved = |plan: &Value, index: usize, id: &str| {
        plan["setups"][index]["fixtures"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("{id} in setup {index}"))
    };
    let close = |a: &Value, b: &Value| {
        let numbers = |v: &Value| {
            [
                &v["center"][0],
                &v["center"][1],
                &v["size"][0],
                &v["size"][1],
                &v["zMin"],
                &v["zMax"],
            ]
            .map(|n| n.as_f64().unwrap())
        };
        numbers(a)
            .iter()
            .zip(numbers(b))
            .all(|(a, b)| (a - b).abs() < 1e-6)
    };
    // A small keep-out beside the stock in each setup's work frame.
    let mut items = Vec::new();
    let mut expected = Vec::new();
    for (index, id) in [(0, "a"), (1, "b")] {
        let setup = &initial["setups"][index];
        let stock = &setup["stockBounds"];
        let x = stock["max"][0].as_f64().unwrap() + 100.;
        let y = stock["min"][1].as_f64().unwrap();
        let (lo, hi) = ([x, y, -5.0], [x + 6.0, y + 4.0, 3.0]);
        let mut item = model_box(setup, lo, hi);
        item["id"] = json!(id);
        item["kind"] = json!("keepout");
        item["frame"] = json!("model");
        item["setup"] = setup["id"].clone();
        items.push(item);
        expected.push(json!({"center":[x + 3.0, y + 2.0],"size":[6.0,4.0],"zMin":-5.0,"zMax":3.0}));
    }
    let edit = job
        .edit("PUT", "/fixtures", json!({"items": items}), rev(&initial))
        .await;
    let planned = job.plan(rev(&edit)).await;
    for (index, id) in [(0, "a"), (1, "b")] {
        let actual = resolved(&planned, index, id);
        assert!(
            close(&actual, &expected[index]),
            "{actual} vs {}",
            expected[index]
        );
        let setup = &planned["setups"][index];
        let notes = planned["readiness"]["notes"].as_array().unwrap();
        let note = notes
            .iter()
            .find(|note| note["target"]["fixture"] == id && note["kind"] == "detached_keep_out")
            .unwrap_or_else(|| panic!("{notes:?}"));
        assert_eq!(note["target"]["setup"], setup["id"]);
        let expected = &expected[index];
        let at = &note["diagnostic"]["findingEvidence"]["at"];
        assert_eq!(at["frame"], "setup");
        assert_eq!(
            at["xyz"],
            json!([expected["center"][0], expected["center"][1], -1.])
        );
    }
    let bad = json!({"items":[{"id":"c","kind":"keepout","frame":"model","center":[0,0],"size":[1,1],"height":3}]});
    json_request(
        "PUT",
        &job.path("/fixtures"),
        bad,
        Some(rev(&planned)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;

    // Moving the first setup's origin moves the work box, not the part box.
    let moved = setup_settings(
        &job,
        "top",
        json!({"origin":{"x":"center","y":"center","z":"stockTop"}}),
        rev(&planned),
    )
    .await;
    let (before, after) = (resolved(&planned, 0, "a"), resolved(&moved, 0, "a"));
    let corner = |plan: &Value, item: &Value| {
        let work = [
            item["center"][0].as_f64().unwrap() - item["size"][0].as_f64().unwrap() / 2.,
            item["center"][1].as_f64().unwrap() - item["size"][1].as_f64().unwrap() / 2.,
            item["zMin"].as_f64().unwrap(),
        ];
        to_model(&plan["setups"][0], work)
    };
    let (a, b) = (corner(&planned, &before), corner(&moved, &after));
    assert!((0..3).all(|i| (a[i] - b[i]).abs() < 1e-6), "{a:?} vs {b:?}");
    assert_ne!(before["center"], after["center"]);
}

/// The drilled plate's through hole seats the stock on the automatic vise's
/// parallels. A keep-out adds to the vise and its parallels instead of
/// replacing them. Clear of the cutters, it leaves the plan as it was.
#[tokio::test]
async fn keep_outs_add_to_the_automatic_vise_and_parallels_on_a_drilled_plate() {
    let job = Job::upload_step("drilled-plate.step", DRILLED_PLATE).await;
    let initial = job.plan(1).await;
    let ids = |setup: &Value| {
        let mut ids = setup["fixtures"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        ids.sort();
        ids
    };
    let top = &initial["setups"][0];
    assert_eq!(ids(top), ["auto-parallel-0", "auto-parallel-1"], "{top}");
    let setups = initial["setups"].as_array().unwrap().len();
    // The stock's -X edge and its top, in the model frame of the top setup,
    // which is the work frame moved to its origin.
    let rotation = &top["frame"]["rotation"];
    for i in 0..3 {
        for j in 0..3 {
            let identity = if i == j { 1.0 } else { 0.0 };
            assert_eq!(rotation[i][j].as_f64().unwrap(), identity, "{rotation}");
        }
    }
    let model = |field: &str, i: usize| {
        top["stockBounds"][field][i].as_f64().unwrap()
            + top["frame"]["originModel"][i].as_f64().unwrap()
    };
    let (left, stock_top) = (model("min", 0), model("max", 2));
    let middle = (model("min", 1) + model("max", 1)) / 2.;
    let item = |x: f64| {
        json!({"items":[{"id":"k1","name":"Clamp 1","kind":"box","center":[x,middle],
            "size":[20,30],"zMin":-1,"zMax":stock_top + 10.,"frame":"model","appliesTo":"all",
            "setup":"top"}]})
    };
    // The box stands 10 mm above the stock top, 5 mm from its edge, where
    // the face mill overhangs: facing is trimmed around it, but the vise and
    // its parallels remain, and so do the setups.
    let edit = job.edit("PUT", "/fixtures", item(left - 15.), 1).await;
    let near = job.plan(rev(&edit)).await;
    assert_eq!(
        ids(&near["setups"][0]),
        ["auto-parallel-0", "auto-parallel-1", "k1"]
    );
    assert_eq!(near["setups"].as_array().unwrap().len(), setups);
    let trimmed = near["readiness"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|note| note["kind"] == "left" && note["target"]["fixture"] == "k1");
    assert!(trimmed, "{}", near["readiness"]);

    let edit = job
        .edit("PUT", "/fixtures", item(left - 60.), rev(&near))
        .await;
    let clear = job.plan(rev(&edit)).await;
    assert_eq!(
        ids(&clear["setups"][0]),
        ["auto-parallel-0", "auto-parallel-1", "k1"]
    );
    assert_eq!(
        readiness(&clear),
        readiness(&initial),
        "{}",
        clear["readiness"]
    );
    let warning = clear["readiness"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|note| note["kind"] == "detached_keep_out")
        .expect("detached keep-out placement");
    assert_eq!(warning["target"]["fixture"], "k1");
}

/// A block over a datum pad at the stock corner: Adaptive Roughing roughs
/// around it and leaves the stock under it standing (issue 49).
#[tokio::test]
async fn keep_out_over_a_datum_pad_is_roughed_around() {
    // The pocket coupon: a 40 x 30 x 10 mm plate about the model origin.
    let job = Job::upload_step(
        "pocket.step",
        include_bytes!("../../../../cam/fixtures/coupons/pocket.step"),
    )
    .await;
    let initial = job.plan(1).await;
    // The pad guards the plate's -X/-Y top corner, its lower face just
    // above the stock.
    let pad = json!({"items":[{"id":"pad","name":"Datum pad","kind":"box","center":[-16,-11],
        "size":[10,10],"zMin":11.1,"zMax":20,"frame":"model","appliesTo":"all","setup":"top"}]});
    let edit = job.edit("PUT", "/fixtures", pad, rev(&initial)).await;
    let guarded = job.plan(rev(&edit)).await;
    let ops = guarded["setups"][0]["ops"].as_array().unwrap();
    let roughing = ops
        .iter()
        .find(|op| op["kind"] == "adaptive" && op["name"] == "Rough stock")
        .expect("whole-stock roughing");
    assert_eq!(roughing["status"], "generated", "{roughing}");
    // The pad changed the path: the roughing went round it.
    let bare = initial["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == roughing["id"])
        .unwrap();
    assert_ne!(roughing["time"], bare["time"], "{roughing}");
}

/// Each setup starts on the default zero, the planner's own origin, and
/// counts as chosen once a zero is sent back.
#[tokio::test]
async fn authored_zeroes_are_explicit_per_setup() {
    let (job, initial) = two_setup_cube().await;
    let mut snapshot = initial;
    for index in 0..2 {
        let setup = &snapshot["setups"][index];
        assert_eq!(setup["zero"]["set"], true, "{}", setup["zero"]);
        assert_eq!(setup["zero"]["chosen"], false, "{}", setup["zero"]);
        assert!(setup["zero"].get("suggested").is_none());
        let id = setup["id"].as_str().unwrap().to_owned();
        let x = if index == 0 { "min" } else { "max" };
        let body =
            json!({"origin":{"x":x,"y":"min","z":"stockTop","ref":"stock"}, "wcs":setup["wcs"]});
        snapshot = setup_settings(&job, &id, body, rev(&snapshot)).await;
        assert_eq!(snapshot["setups"][index]["zero"]["chosen"], true);
        assert_eq!(snapshot["setups"][index]["origin"]["x"], x);
    }
    assert_eq!(snapshot["setups"][0]["zero"]["chosen"], true);
}

/// Setups are added, turned, flipped, previewed and deleted by ID. A
/// preview changes nothing; a tilted frame is refused.
#[tokio::test]
async fn setups_are_turned_previewed_and_deleted_by_id() {
    let job = Job::cube().await;
    let planned = job.plan(1).await;
    let face = |job: &Value, id: &str| {
        job["setups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|setup| setup["id"] == id)
            .map(|setup| {
                (
                    setup["side"].clone(),
                    setup["axes"]["x"]["direction"].clone(),
                )
            })
    };
    assert_eq!(face(&planned, "top").unwrap().0, "top");

    // A preview of the top turned over: Z points down the model, nothing is saved.
    let preview = json_request(
        "POST",
        &job.path("/setups/top/preview"),
        json!({"flip":"z"}),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(preview["faceUp"], "bottom");
    assert_eq!(preview["compass"]["z"], json!([0.0, 0.0, -1.0]));
    assert_eq!(preview["snaps"]["stock"].as_array().unwrap().len(), 27);
    assert_eq!(preview["rev"], rev(&planned));
    assert_eq!(face(&get(&job.path("")).await, "top").unwrap().0, "top");

    // A second setup the same way up, turned a quarter turn.
    let added = job
        .edit(
            "POST",
            "/setups",
            json!({"faceUp":"top","turn":1}),
            rev(&planned),
        )
        .await;
    assert_eq!(added["setup"]["id"], "top-2");
    let planned = job.plan(rev(&added)).await;
    assert_eq!(
        face(&planned, "top-2").unwrap(),
        (json!("top"), json!([0.0, 1.0, 0.0]))
    );
    // Its tool comes from the model's +X instead.
    let edited = job
        .edit(
            "PATCH",
            "/setups/top-2",
            json!({"z":{"direction":[1, 0, 0]}}),
            rev(&planned),
        )
        .await;
    let planned = job.plan(rev(&edited)).await;
    assert_eq!(face(&planned, "top-2").unwrap().0, "right");
    // Tilted between two model axes it faces no part face.
    let tilted = job
        .edit(
            "PATCH",
            "/setups/top-2",
            json!({"z":{"direction":[0, 1, 1]},"fixture":"none"}),
            rev(&planned),
        )
        .await;
    let planned = job.plan(rev(&tilted)).await;
    assert!(face(&planned, "top-2").unwrap().0.is_null());

    let deleted = job
        .edit(
            "DELETE",
            "/setups/top-2",
            json!({"withOps":true}),
            rev(&planned),
        )
        .await;
    let planned = job.plan(rev(&deleted)).await;
    assert!(face(&planned, "top-2").is_none());
}

/// A part opens as an empty job: no setups and no toolpaths. A setup adds
/// none either until its toolpaths are asked for.
#[tokio::test]
async fn an_opened_part_is_an_empty_job_until_toolpaths_are_asked_for() {
    let job = Job::upload_empty("test-cube.step", CUBE).await;
    let opened = job.plan(1).await;
    assert_eq!(opened["setups"], json!([]), "{opened}");
    // The model is shown in its own frame before any setup exists.
    let features = get(&job.path("/features")).await;
    assert!(!features.as_array().unwrap().is_empty(), "{features}");
    let mesh = request("GET", &job.path("/mesh?what=part"), "", Body::empty(), None).await;
    assert!(!response_bytes(mesh, StatusCode::OK).await.is_empty());
    // No machine is picked yet; a setup cannot plan without one.
    assert!(
        opened["settings"]["machine"]["profileId"].is_null(),
        "{}",
        opened["settings"]
    );
    let added = json_request(
        "POST",
        &job.path("/setups"),
        json!({}),
        Some(1),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(added.to_string().contains("Pick a machine"), "{added}");
    let picked = job
        .edit(
            "PATCH",
            "/settings",
            json!({"machine":{"profileId":"generic-mill"}}),
            1,
        )
        .await;
    let picked = job.plan(rev(&picked)).await;
    let added = job.edit("POST", "/setups", json!({}), rev(&picked)).await;
    assert_eq!(added["setup"]["id"], "top");
    let planned = job.plan(rev(&added)).await;
    let count = |job: &Value| ops(job).filter(|op| op["enabled"] == true).count();
    assert_eq!(count(&planned), 0, "{}", planned["setups"]);
    assert!(planned["setups"][0].get("canRestoreSuggestions").is_none());
    for (method, path) in [
        ("POST", "/setups/top/auto-toolpaths"),
        ("GET", "/setups/top/auto-toolpaths/preview"),
        ("POST", "/suggest"),
        ("POST", "/proposals"),
        ("POST", "/proposals/time"),
    ] {
        let res = request(
            method,
            &job.path(path),
            "application/json",
            "{}",
            Some(rev(&planned)),
        )
        .await;
        assert!(
            matches!(
                res.status(),
                StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
            ),
            "{path}"
        );
    }
    assert_eq!(rev(&get(&job.route).await), rev(&planned));
}

#[tokio::test]
async fn deleting_the_last_saved_setup_leaves_the_job_empty() {
    let job = Job::cube().await;
    let opened = job.plan(1).await;
    assert_eq!(opened["setups"].as_array().unwrap().len(), 1);
    let deleted = job
        .edit(
            "DELETE",
            "/setups/top",
            json!({"withOps":true}),
            rev(&opened),
        )
        .await;
    let empty = job.plan(rev(&deleted)).await;
    assert_eq!(empty["setups"], json!([]));
}

#[tokio::test]
async fn setup_edits_reject_operation_heights() {
    let job = Job::cube().await;
    let planned = job.plan(1).await;
    let revision = rev(&planned);
    let body = json!({"heights":{"clearance":{"from":"stockTop","offset":15}}});
    for (method, path) in [("PATCH", "/setups/top"), ("POST", "/setups")] {
        let refused = json_request(
            method,
            &job.path(path),
            body.clone(),
            Some(revision),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await;
        assert!(
            refused["error"]
                .as_str()
                .unwrap()
                .contains("unknown setup setting heights"),
            "{refused}"
        );
    }
    let file = get(&job.path("/file")).await;
    let setups = file["engine"]["setups"].as_array().unwrap();
    assert_eq!(setups.len(), planned["setups"].as_array().unwrap().len());
    assert!(setups.iter().all(|setup| setup.get("heights").is_none()));
    assert_eq!(rev(&get(&job.route).await), revision);
    let mut invalid = file.clone();
    invalid["engine"]["setups"][0]["heights"] = body["heights"].clone();
    let refused = json_request(
        "PUT",
        &job.path("/file"),
        invalid,
        Some(revision),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let error = refused["error"].as_str().unwrap();
    assert!(error.contains("Setup 1 has a heights field"), "{error}");
    assert!(error.contains("affected operations' Heights"), "{error}");
    assert_eq!(rev(&get(&job.route).await), revision);
    assert_eq!(get(&job.path("/file")).await, file);
}

/// A STEP with a plate, a stock block and a fixture plate lists its three
/// bodies. Picking the block as stock and the lower plate as fixture leaves
/// the plate as the part; a body cannot fill two slots.
#[tokio::test]
async fn bodies_are_picked_as_stock_and_fixture() {
    const BODIES: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/bodies.step");
    let job = Job::upload_empty("bodies.step", BODIES).await;
    let opened = job.plan(1).await;
    let listed = get(&job.path("/bodies")).await;
    let bodies = listed["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 3, "{listed}");
    let find = |z_min: f64, x: f64| {
        bodies
            .iter()
            .find(|body| {
                let b = &body["bounds"];
                (b["min"][2].as_f64().unwrap() - z_min).abs() < 1e-3
                    && (b["max"][0].as_f64().unwrap() - b["min"][0].as_f64().unwrap() - x).abs()
                        < 1e-3
            })
            .unwrap()["id"]
            .clone()
    };
    let (stock, fixture) = (find(-1., 44.), find(-6., 60.));
    // Every solid is machined while none is picked: no body is drawn apart.
    assert!(drawn_bodies(&job).await.is_empty());
    let picked = job
        .edit(
            "PUT",
            "/bodies",
            json!({"stock":stock,"fixture":fixture}),
            rev(&opened),
        )
        .await;
    let planned = job.plan(rev(&picked)).await;
    assert_eq!(
        planned["file"]["modelBounds"]["max"],
        json!([20.0, 15.0, 10.0])
    );
    let listed = get(&job.path("/bodies")).await;
    assert_eq!(
        listed["selection"],
        json!({"stock":stock,"fixture":fixture})
    );
    // The stock and fixture bodies are drawn as their meshes.
    assert_eq!(
        drawn_bodies(&job).await,
        [stock.as_str().unwrap(), fixture.as_str().unwrap()]
            .map(str::to_owned)
            .into()
    );
    let twice = json_request(
        "PUT",
        &job.path("/bodies"),
        json!({"part":stock}),
        Some(rev(&planned)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(twice.to_string().contains("not two of them"), "{twice}");
}

/// The bodies the job does not machine, by the IDs their meshes carry.
async fn drawn_bodies(job: &Job) -> std::collections::BTreeSet<String> {
    let bytes = response_bytes(
        request(
            "GET",
            &job.path("/mesh?what=bodies"),
            "",
            Body::empty(),
            None,
        )
        .await,
        StatusCode::OK,
    )
    .await;
    let length = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let gltf: Value = serde_json::from_slice(&bytes[20..20 + length]).unwrap();
    gltf["meshes"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|mesh| mesh["primitives"].as_array().unwrap())
        .map(|primitive| primitive["extras"]["bodyId"].as_str().unwrap().to_owned())
        .collect()
}

/// An assembly STEP (one product per body, as Inventor or OpenCascade
/// write it) opens on its product with the most faces and draws the others
/// as meshes. Another product is made the part as a new version of the
/// model is: compared first, then opened as a new job, where a pick of the
/// old part is reported lost and the old part is a body like the others.
#[tokio::test]
async fn an_assembly_opens_and_another_product_is_picked_as_the_part() {
    use std::time::Duration;
    use tokio::time::{sleep, timeout};
    const ASSEMBLY: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/bodies-assembly.step");
    let job = Job::upload_empty("bodies-assembly.step", ASSEMBLY).await;
    job.plan(1).await;
    let picked = job
        .edit(
            "PATCH",
            "/settings",
            json!({"machine":{"profileId":"generic-mill"}}),
            1,
        )
        .await;
    let opened = job.plan(rev(&picked)).await;
    assert_eq!(
        opened["file"]["modelBounds"]["max"],
        json!([20.0, 15.0, 10.0])
    );
    let listed = get(&job.path("/bodies")).await;
    let bodies = listed["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 3, "{listed}");
    let block = bodies
        .iter()
        .find(|body| body["bounds"]["min"][2] == json!(-1.0))
        .unwrap();
    let plate = bodies
        .iter()
        .find(|body| body["product"].is_null())
        .unwrap()["id"]
        .clone();
    assert_eq!(drawn_bodies(&job).await.len(), 2);
    // A body of another product is not the part's to pick in place.
    let refused = json_request(
        "PUT",
        &job.path("/bodies"),
        json!({"part":block["id"]}),
        Some(rev(&opened)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(refused.to_string().contains("another product"), "{refused}");
    // A setup zeroed on the plate's hole.
    let part = chipwise_cam::analyse_step(ASSEMBLY).unwrap();
    let wall = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|face| face["kind"] == "cylinder")
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let added = job
        .edit(
            "POST",
            "/setups",
            json!({"origin":{"pick":format!("face-{wall}"),"z":"stockTop"}}),
            rev(&opened),
        )
        .await;
    job.plan(rev(&added)).await;
    let product = block["product"].as_u64().unwrap();
    let pick = |apply: bool| {
        format!(
            "--b\r\nContent-Disposition: form-data; name=\"product\"\r\n\r\n{product}\r\n\
             --b\r\nContent-Disposition: form-data; name=\"apply\"\r\n\r\n{apply}\r\n--b--\r\n"
        )
        .into_bytes()
    };
    let send = |job: &Job, apply: bool, expected| {
        let path = job.path("/model");
        async move {
            let response = request(
                "POST",
                &path,
                "multipart/form-data; boundary=b",
                pick(apply),
                None,
            )
            .await;
            serde_json::from_slice::<Value>(&response_bytes(response, expected).await).unwrap()
        }
    };
    let checked = send(&job, false, StatusCode::OK).await;
    assert_eq!(
        checked["report"]["size"]["after"],
        json!([44.0, 34.0, 12.0]),
        "{checked}"
    );
    assert_eq!(
        checked["report"]["detached"][0]["kind"], "setup",
        "{checked}"
    );
    assert!(checked["jobId"].is_null());
    assert_eq!(checked["report"]["canApply"], false);
    send(&job, true, StatusCode::UNPROCESSABLE_ENTITY).await;
    assert_eq!(rev(&get(&job.path("")).await), rev(&added));
    // With no picks to detach the product switch still creates a job.
    let clean = Job::upload_empty("bodies-assembly.step", ASSEMBLY).await;
    clean.plan(1).await;
    let applied = send(&clean, true, StatusCode::OK).await;
    let moved = format!("/api/jobs/{}", applied["jobId"].as_str().unwrap());
    let planned = timeout(test_wait(), async {
        loop {
            let job = get(&moved).await;
            if job["planning"] == false && job["file"]["modelBounds"].is_object() {
                return job;
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        planned["file"]["modelBounds"]["max"],
        json!([22.0, 17.0, 11.0])
    );
    let listed = get(&format!("{moved}/bodies")).await;
    let ids: Vec<&Value> = listed["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|body| &body["id"])
        .collect();
    assert_eq!(ids.len(), 3, "{listed}");
    // The plate is now another product's body.
    assert!(!ids.contains(&&plate), "{listed}");
}

/// ux40 r2 S10: on the plate picked out of a STEP with its stock and
/// fixture bodies, the 5 mm hole drilled to the fixture's limit takes a
/// 0.5 mm chamfer on its rim. The chamfer was refused with every tool
/// because its clearance surface held the stock body around the plate.
#[tokio::test]
async fn a_hole_on_a_body_picked_part_takes_its_chamfer() {
    const BODIES: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/bodies.step");
    let job = Job::upload_empty("bodies.step", BODIES).await;
    // Only the last revision is verified: the earlier ones are edited on.
    let opened = job.planned(1).await;
    let listed = get(&job.path("/bodies")).await;
    let bodies = listed["bodies"].as_array().unwrap();
    let find = |z_min: f64, x: f64| {
        bodies
            .iter()
            .find(|body| {
                let b = &body["bounds"];
                (b["min"][2].as_f64().unwrap() - z_min).abs() < 1e-3
                    && (b["max"][0].as_f64().unwrap() - b["min"][0].as_f64().unwrap() - x).abs()
                        < 1e-3
            })
            .unwrap()["id"]
            .clone()
    };
    let picked = job
        .edit(
            "PUT",
            "/bodies",
            json!({"stock":find(-1., 44.),"fixture":find(-6., 60.)}),
            rev(&opened),
        )
        .await;
    let chosen = job
        .settings(
            json!({"machine":{"profileId":"generic-mill"}}),
            rev(&picked),
        )
        .await;
    let setup = job
        .edit("POST", "/setups", json!({"side":"top"}), rev(&chosen))
        .await;
    // Expose the rim before drilling and deburring it. The picked stock
    // body extends above the plate.
    let faced = job
        .edit(
            "POST",
            "/ops",
            json!({
                "setup":setup["setup"]["id"], "kind":"facing","toolId":"fm25",
            }),
            rev(&setup),
        )
        .await;
    assert_eq!(faced["op"]["status"], "generated", "{}", faced["op"]);
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({
                "setup":setup["setup"]["id"], "kind":"drilling","toolId":"drill5",
            "targets":{"features":["holes:6"]}
            }),
            rev(&faced),
        )
        .await;
    let planned = job.planned(rev(&added)).await;
    // The drill stops above the fixture, as the refusal's own fix offers.
    let drill = planned["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["refusal"]["code"] == "breakthrough_fixture")
        .expect("drill held by the fixture body");
    let limit = drill["refusal"]["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|action| action.get("patch"))
        .unwrap()
        .clone();
    let id = drill["id"].as_str().unwrap();
    let at = job
        .edit("PATCH", &format!("/ops/{id}"), limit, rev(&planned))
        .await;
    let setup = planned["setups"][0]["id"].as_str().unwrap().to_owned();
    // Added with its hole and tool at once: a chamfer with no targets
    // would plan every edge first.
    let at = job
        .edit(
            "POST",
            "/ops",
            json!({"kind":"chamfer", "setup":setup,
                   "targets":{"features":["holes:6"]}, "toolId":"cm10"}),
            rev(&at),
        )
        .await;
    let chamfer = at["op"]["id"].as_str().unwrap().to_owned();
    let planned = job.plan(rev(&at)).await;
    let op = op_by_id(&planned, &chamfer);
    assert_eq!(op["status"], "generated", "{op}");
    let report = job.verify(rev(&planned)).await;
    let found: Vec<_> = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["op"] == chamfer.as_str() && problem["kind"] != "left")
        .collect();
    assert_eq!(found, Vec::<&Value>::new(), "{report}");
}

/// A changed model is matched to the job before it is swapped in: the
/// report says what moved, and the job opened on the new model keeps its
/// zero on the moved hole.
#[tokio::test]
async fn a_changed_model_keeps_the_zero_on_its_moved_hole() {
    use std::time::Duration;
    use tokio::time::{sleep, timeout};
    const BLIND_HOLE: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/blind-hole.step");
    const MOVED: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/blind-hole-moved.step");
    let job = Job::upload_empty("blind-hole.step", BLIND_HOLE).await;
    job.plan(1).await;
    let picked = job
        .edit(
            "PATCH",
            "/settings",
            json!({"machine":{"profileId":"generic-mill"}}),
            1,
        )
        .await;
    let opened = job.plan(rev(&picked)).await;
    let part = chipwise_cam::analyse_step(BLIND_HOLE).unwrap();
    let wall = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|face| face["kind"] == "cylinder")
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let added = job
        .edit(
            "POST",
            "/setups",
            json!({"origin":{"pick":format!("face-{wall}"),"z":"stockTop"}}),
            rev(&opened),
        )
        .await;
    job.plan(rev(&added)).await;
    let upload = |apply: bool| {
        let mut data = b"--b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"moved.step\"\r\n\r\n".to_vec();
        data.extend_from_slice(MOVED);
        data.extend_from_slice(
            format!("\r\n--b\r\nContent-Disposition: form-data; name=\"apply\"\r\n\r\n{apply}\r\n--b--\r\n")
                .as_bytes(),
        );
        data
    };
    let checked = response_bytes(
        request(
            "POST",
            &job.path("/model"),
            "multipart/form-data; boundary=b",
            upload(false),
            None,
        )
        .await,
        StatusCode::OK,
    )
    .await;
    let checked: Value = serde_json::from_slice(&checked).unwrap();
    assert!(
        checked["report"]["faces"]["moved"].as_u64().unwrap() >= 1,
        "{checked}"
    );
    assert_eq!(
        checked["report"]["size"]["before"],
        json!([40.0, 30.0, 12.0])
    );
    assert_eq!(
        checked["report"]["size"]["after"],
        json!([40.0, 30.0, 12.0])
    );
    assert!(
        checked["report"]["faces"]["movedIds"]
            .as_array()
            .unwrap()
            .contains(&json!(wall)),
        "{checked}"
    );
    assert_eq!(checked["report"]["detached"], json!([]));
    assert!(checked["jobId"].is_null());
    // How far the hole moved, and the new model's mesh to show over the
    // old part before the change is applied.
    let moved_by = &checked["report"]["faces"]["movedBy"][wall.to_string()];
    assert!(
        (moved_by[0].as_f64().unwrap() - 6.).abs() < 1e-6,
        "{checked}"
    );
    let model = checked["preview"]["model"].as_str().unwrap();
    let mesh = |model: &str| {
        let path = job.path(&format!("/mesh?what=part&model={model}"));
        async move { request("GET", &path, "application/json", Vec::new(), None).await }
    };
    assert_eq!(mesh(model).await.status(), StatusCode::OK);
    assert_eq!(mesh("0").await.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let applied = response_bytes(
        request(
            "POST",
            &job.path("/model"),
            "multipart/form-data; boundary=b",
            upload(true),
            None,
        )
        .await,
        StatusCode::OK,
    )
    .await;
    let applied: Value = serde_json::from_slice(&applied).unwrap();
    let moved = format!("/api/jobs/{}", applied["jobId"].as_str().unwrap());
    let preview = timeout(test_wait(), async {
        loop {
            let response = request(
                "POST",
                &format!("{moved}/setups/top/preview"),
                "application/json",
                b"{}".to_vec(),
                None,
            )
            .await;
            if response.status() == StatusCode::OK {
                return serde_json::from_slice::<Value>(
                    &response_bytes(response, StatusCode::OK).await,
                )
                .unwrap();
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        (preview["frame"]["origin"][0].as_f64().unwrap() - 6.).abs() < 1e-9,
        "{preview}"
    );
}

/// A setup is switched to three axes and back through the setup API.
#[tokio::test]
async fn a_setup_switches_to_three_axes_and_takes_a_chuck() {
    let job = Job::cube().await;
    let planned = job.plan(1).await;
    let still = job
        .edit(
            "PATCH",
            "/setups/top",
            json!({"threeAxis":true}),
            rev(&planned),
        )
        .await;
    assert_eq!(still["setup"]["threeAxis"], true, "{}", still["setup"]);
    let planned = job.plan(rev(&still)).await;
    let turned = job
        .edit(
            "PATCH",
            "/setups/top",
            json!({"threeAxis":false}),
            rev(&planned),
        )
        .await;
    assert_eq!(turned["setup"]["threeAxis"], false);
    // A chuck is set with its defaults filled, and cleared with null.
    let chucked = job
        .edit(
            "PATCH",
            "/setups/top",
            json!({"chuck":{"tailstock":true}}),
            rev(&turned),
        )
        .await;
    assert_eq!(
        chucked["setup"]["chuck"]["diameter"], 125.0,
        "{}",
        chucked["setup"]
    );
    assert_eq!(chucked["setup"]["chuck"]["tailstock"], true);
    let bad = json_request(
        "PATCH",
        &job.path("/setups/top"),
        json!({"chuck":{"diameter":-1}}),
        Some(rev(&chucked)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(bad.to_string().contains("chuck diameter"), "{bad}");
    let turned = job
        .edit(
            "PATCH",
            "/setups/top",
            json!({"chuck":null,"rotaryReversed":true}),
            rev(&chucked),
        )
        .await;
    assert!(turned["setup"]["chuck"].is_null());
    assert_eq!(turned["setup"]["rotaryReversed"], true);
    // A bad value changes nothing.
    json_request(
        "PATCH",
        &job.path("/setups/top"),
        json!({"rotaryReversed":false,"chuck":{"grip":-1}}),
        Some(rev(&turned)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(
        get(&job.path("/file")).await["engine"]["setups"][0]["rotary_reversed"],
        true
    );
    let refused = json_request(
        "PATCH",
        &job.path("/setups/top"),
        json!({"threeAxis":"yes"}),
        Some(rev(&turned)),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert!(refused.to_string().contains("threeAxis"), "{refused}");
}

#[tokio::test]
async fn raw_samples_start_with_empty_jobs() {
    for sample in ["bracket", "mold", "manifold", "shaft", "bearing-block"] {
        let permit = ACTIVE_JOBS.acquire().await.unwrap();
        let result = json_request(
            "POST",
            "/api/jobs",
            json!({"sample":sample}),
            None,
            StatusCode::ACCEPTED,
        )
        .await;
        let job = Job::created(result, permit);
        let opened = job.plan(1).await;
        assert_eq!(opened["setups"], json!([]), "{sample}");
        assert_eq!(ops(&opened).count(), 0);
    }
}

async fn tilted_hole_job() -> (Job, Value, Vec<String>) {
    let job = Job::upload_empty(
        "angled-hole.step",
        include_bytes!("../../../../cam/fixtures/coupons/angled-hole.step"),
    )
    .await;
    let snapshot = job.plan(1).await;
    let snapshot = job
        .settings(
            json!({"machine":{"profileId":"generic-tcp-trunnion"}, "workholding":"none"}),
            rev(&snapshot),
        )
        .await;
    let mut at = job.edit("POST", "/setups", json!({}), rev(&snapshot)).await;
    let setup = at["setup"]["id"].as_str().unwrap().to_owned();
    // The hole's axis runs from its mouth into the part along (0, 1/2, -√3/2).
    let (sin, cos) = 30f64.to_radians().sin_cos();
    let ids = drill_along(&job, &setup, &mut at, [0.0, -sin, cos], "holes:7").await;
    (job, at, ids)
}

async fn posted_drill(job: &Job, planned: &Value) -> String {
    let verified = job.verify(rev(planned)).await;
    // An unresolved sweep could still let this job post. Check the
    // complete return and the actual release independently.
    for problem in verified["problems"].as_array().unwrap() {
        assert_ne!(problem["code"], "replay.stock_uncertain", "{problem}");
        assert_ne!(problem["code"], "replay.rapid_into_stock", "{problem}");
    }
    let posted = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    let url = posted["files"][0]["url"]
        .as_str()
        .unwrap_or_else(|| panic!("{posted}"));
    let response = request("GET", url, "", Body::empty(), None).await;
    String::from_utf8(response_bytes(response, StatusCode::OK).await).unwrap()
}

/// A hole on the 30° face of `angled-hole.step` is picked for a spot drill
/// and a drill whose tool direction runs down that hole. Both find it in
/// their own tilted chart and plan at that index, though the setup looks
/// straight down and cannot see the hole.
#[tokio::test]
async fn a_tilted_hole_is_picked_along_the_operations_own_axis() {
    let (job, at, ids) = tilted_hole_job().await;
    let mut planned = job.plan(rev(&at)).await;
    for id in &ids {
        let op = op_by_id(&planned, id);
        assert_eq!(op["status"], "generated", "{op}");
        assert_eq!(op["targets"], json!({"features":["holes:7"]}), "{op}");
    }
    // Both posts turn the trunnion to the hole before they drill it: A-30,
    // with C at 0, and no move at the index is posted without them.
    for post in ["linuxcnc", "iso-tcp"] {
        planned = job.settings(json!({"post":post}), rev(&planned)).await;
        let program = posted_drill(&job, &planned).await;
        let rotary = |word: char| {
            program.lines().find_map(|line| {
                line.split_whitespace()
                    .find_map(|token| token.strip_prefix(word)?.parse::<f64>().ok())
            })
        };
        let (a, c) = (rotary('A'), rotary('C'));
        assert!(
            a.is_some_and(|a| (a + 30.0).abs() < 1e-3) && c.is_some_and(|c| c.abs() < 1e-3),
            "{post}: A {a:?} C {c:?}\n{program}"
        );
        // The first move of the spot drill comes after the rotaries.
        let first_rotary = program
            .lines()
            .position(|line| line.contains(" A") || line.starts_with('A'));
        let first_cut = program.lines().position(|line| line.starts_with("G1"));
        assert!(first_rotary < first_cut, "{post}\n{program}");
    }
}

/// Vary the feed and the withdrawal schedule on the existing indexed
/// job. Neither peck re-entry nor a final rapid may skip a feed station.
#[tokio::test]
async fn tilted_drill_returns_follow_pecks_and_breakthrough() {
    let (job, mut at, ids) = tilted_hole_job().await;
    for params in [
        json!({"cycle":"G83","peck":3.2}),
        json!({"cycle":"G73","peck":3.2,"peckReduction":0.5,"minimumPeck":1.9,
               "fullRetractEvery":2,"breakthroughBand":1.8,"breakthroughFeed":87.}),
    ] {
        at = job
            .edit(
                "PATCH",
                &format!("/ops/{}", ids[1]),
                json!({"params":params}),
                rev(&at),
            )
            .await;
        let planned = job.plan(rev(&at)).await;
        let drill = op_by_id(&planned, &ids[1]);
        assert_eq!(drill["status"], "generated", "{drill}");
        let program = posted_drill(&job, &planned).await;
        assert!(
            program
                .lines()
                .filter(|line| line.starts_with("G1 "))
                .count()
                > 4,
            "{program}"
        );
        if params.get("breakthroughFeed").is_some() {
            assert!(program.contains("F87"), "{program}");
        }
    }
}

/// The 30° face of `angled-hole.step`, seen from its own index, is a floor
/// to finish although its stored vertices are level only to the mesh's
/// precision there. Uncut, it has stock above it to rough first.
#[tokio::test]
async fn a_tilted_face_is_a_floor_at_its_own_index() {
    let job = Job::upload_empty(
        "angled-hole.step",
        include_bytes!("../../../../cam/fixtures/coupons/angled-hole.step"),
    )
    .await;
    let snapshot = job.plan(1).await;
    let snapshot = job
        .settings(
            json!({"machine":{"profileId":"generic-tcp-trunnion"}, "workholding":"none"}),
            rev(&snapshot),
        )
        .await;
    let at = job.edit("POST", "/setups", json!({}), rev(&snapshot)).await;
    let setup = at["setup"]["id"].as_str().unwrap().to_owned();
    let at = job
        .edit(
            "POST",
            "/ops",
            json!({"kind":"flatFinish", "setup":setup, "toolId":"em6"}),
            rev(&at),
        )
        .await;
    let id = at["op"]["id"].as_str().unwrap().to_owned();
    let (sin, cos) = 30f64.to_radians().sin_cos();
    let at = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"orientation":{"kind":"tool_axis","axis":[0.0, -sin, cos]},
                "targets":{"faces":["face-2"]}}),
            rev(&at),
        )
        .await;
    let planned = job.plan(rev(&at)).await;
    let op = op_by_id(&planned, &id);
    assert_eq!(op["refusal"]["code"], "finish_stock", "{op}");
}

/// A chamfer cuts its bevel into the finished edges, inside the removal the
/// planner authorized for it. The replay sweeps the moves it could not
/// certify against the bare part again with that removal, so on the blind
/// hole coupon's default job the chamfer is clear and nothing holds the post.
#[tokio::test]
async fn an_edge_chamfer_is_confirmed_clear_inside_its_removal() {
    let job = Job::upload_step(
        "blind-hole.step",
        include_bytes!("../../../../cam/fixtures/coupons/blind-hole.step"),
    )
    .await;
    let planned = job.planned(1).await;
    let setup = planned["setups"][0]["id"].as_str().unwrap().to_owned();
    // ux40 r2 S8: the 0.5 mm chamfer on the 5 mm hole's rim, picked as the
    // hole, with the 10 mm chamfer mill. It comes first: the chamfer of
    // every edge after it also finds the rim, and leaves what is done.
    let hole = job
        .edit(
            "POST",
            "/ops",
            json!({"kind":"chamfer", "setup":setup,
                   "targets":{"features":["holes:6"]}, "toolId":"cm10"}),
            rev(&planned),
        )
        .await;
    let rim = hole["op"]["id"].as_str().unwrap().to_owned();
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({"kind":"chamfer", "setup":setup, "toolId":"cm10"}),
            rev(&hole),
        )
        .await;
    let id = added["op"]["id"].as_str().unwrap().to_owned();
    let planned = job.plan(rev(&added)).await;
    for id in [&id, &rim] {
        assert_eq!(op_by_id(&planned, id)["status"], "generated", "{id}");
    }
    let report = job.verify(rev(&planned)).await;
    // Neither is held, nor left in doubt: a correct chamfer gives no warning.
    let doubts: Vec<_> = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| {
            (problem["op"] == id.as_str() || problem["op"] == rim.as_str())
                && problem["kind"] != "left"
        })
        .collect();
    assert_eq!(doubts, Vec::<&Value>::new(), "{report}");
    let job_now = get(&job.route).await;
    assert_eq!(
        job_now["readiness"]["blockers"],
        json!([]),
        "{}",
        job_now["readiness"]
    );
}

/// A chamfer whose tool runs down the tilted hole of `angled-hole.step`
/// takes the hole, or its rim, as found in its own chart. On the uncut blank
/// the face round the rim is still under stock, so it waits for that.
#[tokio::test]
async fn a_tilted_hole_rim_is_picked_for_a_chamfer() {
    let job = Job::upload_empty(
        "angled-hole.step",
        include_bytes!("../../../../cam/fixtures/coupons/angled-hole.step"),
    )
    .await;
    let snapshot = job.plan(1).await;
    let snapshot = job
        .settings(
            json!({"machine":{"profileId":"generic-tcp-trunnion"}, "workholding":"none"}),
            rev(&snapshot),
        )
        .await;
    let mut at = job.edit("POST", "/setups", json!({}), rev(&snapshot)).await;
    let setup = at["setup"]["id"].as_str().unwrap().to_owned();
    let (sin, cos) = 30f64.to_radians().sin_cos();
    let mut ids = Vec::new();
    for targets in [
        json!({"features":["holes:7"]}),
        json!({"edges":["edge-10"]}),
    ] {
        at = job
            .edit(
                "POST",
                "/ops",
                json!({"kind":"chamfer", "setup":setup, "toolId":"cm10"}),
                rev(&at),
            )
            .await;
        let id = at["op"]["id"].as_str().unwrap().to_owned();
        at = job
            .edit(
                "PATCH",
                &format!("/ops/{id}"),
                json!({"orientation":{"kind":"tool_axis","axis":[0.0, -sin, cos]},
                    "targets":targets, "toolId":"cm10"}),
                rev(&at),
            )
            .await;
        ids.push((id, targets));
    }
    let planned = job.plan(rev(&at)).await;
    for (id, targets) in &ids {
        let op = op_by_id(&planned, id);
        assert_eq!(op["targets"], *targets, "{op}");
        assert_eq!(op["status"], "skipped", "{op}");
        assert_eq!(
            op["reason"], "Prepare the wall and top at this edge before chamfering.",
            "{op}"
        );
    }
}

#[tokio::test]
async fn adding_a_setup_leaves_the_tilted_hole_to_the_user() {
    for machine in ["generic-tcp-trunnion", "generic-mill"] {
        let job = Job::upload_empty(
            "angled-hole.step",
            include_bytes!("../../../../cam/fixtures/coupons/angled-hole.step"),
        )
        .await;
        let snapshot = job.plan(1).await;
        let snapshot = job
            .settings(
                json!({"machine":{"profileId":machine}, "workholding":"none"}),
                rev(&snapshot),
            )
            .await;
        let at = job.edit("POST", "/setups", json!({}), rev(&snapshot)).await;
        let planned = job.plan(rev(&at)).await;
        assert_eq!(ops(&planned).count(), 0, "{machine}");
    }
}

/// The shaft's 5 mm cross hole, through the bar along model Y, is drilled
/// at a 4th-axis index from either side. Its rims on the round bar are no
/// flat circles, but the hole picked by itself is selected whole, and a
/// hand-built drill's pick selects the hole in its own chart.
#[tokio::test]
async fn a_cross_hole_is_drilled_at_an_index_from_either_side() {
    for axis in [[0.0, 1.0, 0.0], [0.0, -1.0, 0.0]] {
        let job = Job::upload_empty(
            "shaft.step",
            include_bytes!("../../../../cam/samples/shaft.step"),
        )
        .await;
        let snapshot = job.plan(1).await;
        let snapshot = job
            .settings(
                json!({"machine":{"profileId":"pm728vt"}, "workholding":"none",
                "stock":{"mode":"cylinder","axis":"x","diameter":24.0,"ends":1.0}}),
                rev(&snapshot),
            )
            .await;
        let mut at = job.edit("POST", "/setups", json!({}), rev(&snapshot)).await;
        let setup = at["setup"]["id"].as_str().unwrap().to_owned();
        let ids = drill_along(&job, &setup, &mut at, axis, "holes:10").await;
        let planned = job.plan(rev(&at)).await;
        for id in &ids {
            let op = op_by_id(&planned, id);
            assert_eq!(op["status"], "generated", "{axis:?} {op}");
        }
    }
}

/// A spot drill and a drill of one hole with their tool down `axis`.
async fn drill_along(
    job: &Job,
    setup: &str,
    at: &mut Value,
    axis: [f64; 3],
    hole: &str,
) -> Vec<String> {
    let mut ids = Vec::new();
    for (kind, tool) in [("spot", "spot1"), ("drilling", "drill5")] {
        *at = job
            .edit(
                "POST",
                "/ops",
                json!({"kind":kind, "setup":setup, "toolId":tool}),
                rev(at),
            )
            .await;
        let id = at["op"]["id"].as_str().unwrap().to_owned();
        *at = job
            .edit(
                "PATCH",
                &format!("/ops/{id}"),
                json!({"orientation":{"kind":"tool_axis","axis":axis},
                    "targets":{"features":[hole]}}),
                rev(at),
            )
            .await;
        ids.push(id);
    }
    ids
}

#[tokio::test]
async fn added_contour_in_the_flipped_setup_gets_cutting_defaults() {
    let part = chipwise_cam::analyse_step(FLIP).unwrap();
    let model_bottom = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|face| face["kind"] == "plane" && face["direction"][2].as_f64() == Some(-1.0))
        .min_by(|a, b| {
            a["centroid"][2]
                .as_f64()
                .unwrap()
                .total_cmp(&b["centroid"][2].as_f64().unwrap())
        })
        .unwrap();
    let chains = part
        .face_chains(model_bottom["id"].as_u64().unwrap() as usize)
        .unwrap();
    assert!(
        chains.len() > 1,
        "profile the outside and pocket rim together"
    );
    let job = Job::upload_empty("flip.step", FLIP).await;
    job.planned(1).await;
    let selected = job
        .settings(json!({"machine":{"profileId":"generic-mill"}}), 1)
        .await;
    let top = job
        .edit("POST", "/setups", json!({"side":"top"}), rev(&selected))
        .await;
    let bottom = job
        .edit("POST", "/setups", json!({"side":"bottom"}), rev(&top))
        .await;
    let setup = bottom["setup"]["id"].as_str().unwrap();
    let contour = job
        .edit(
            "POST",
            "/ops",
            json!({"kind":"contour","setup":setup,"toolId":"em6","targets":{"chains":chains},
                   "params":{"floorZ":-1.5}}),
            rev(&bottom),
        )
        .await;
    let op = &contour["op"];
    for field in ["stepdown", "stepover", "rpm", "feed"] {
        assert!(
            op["params"][field]["value"]
                .as_f64()
                .is_some_and(|value| value > 0.),
            "{field}: {op}"
        );
    }
}

#[tokio::test]
async fn calculating_is_read_only_and_scoped_to_the_requested_revision() {
    let job = Job::upload_empty("cube.step", CUBE).await;
    job.plan(1).await;
    let chosen = job
        .settings(json!({"machine":{"profileId":"generic-mill"}}), 1)
        .await;
    let setup = job.edit("POST", "/setups", json!({}), rev(&chosen)).await;
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({"kind":"facing","setup":"top","toolId":"em6"}),
            rev(&setup),
        )
        .await;
    let r = rev(&added);
    let snapshot = job.plan(r).await;
    let op = ops(&snapshot).next().unwrap();
    assert_eq!(op["toolId"], "em6");
    assert_eq!(
        op["params"]["feed"]["source"], "recipe",
        "{}",
        op["params"]["feed"]
    );
    let url = job.path(&format!(
        "/ops/{}/calculate?rev={r}",
        op["id"].as_str().unwrap()
    ));
    let proposed = get(&url).await;
    assert_eq!(proposed["rev"], r);
    assert!(
        proposed["values"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["key"] == "rpm")
    );
    let after = get(&job.route).await;
    assert_eq!(rev(&after), r);
    assert_eq!(ops(&after).next().unwrap()["params"], op["params"]);
    job.settings(json!({"material":"titanium"}), r).await;
    let edited = job.plan(r + 1).await;
    assert_eq!(
        ops(&edited).next().unwrap()["params"]["feed"],
        op["params"]["feed"]
    );
    json_request("GET", &url, Value::Null, None, StatusCode::CONFLICT).await;
}
