use crate::common::*;

#[tokio::test]
async fn default_bracket_flip_posts_and_replays_both_setups() {
    let job = Job::sample("bracket").await;
    assert_default_flip(&job, "Bracket").await;
}

#[tokio::test]
async fn default_mold_flip_finishes_the_outside_band() {
    let (plan, sheet) = assert_default_flip(&Job::sample("mold").await, "Mold").await;
    for op in ops(&plan).filter(|op| op["enabled"] == true) {
        assert_eq!(op["status"], "generated", "{op}");
    }
    let [(top_cut, _), (flip_cut, contour)] =
        [&plan["setups"][0], &plan["setups"][1]].map(|setup| {
            let contour = setup["ops"]
                .as_array()
                .unwrap()
                .iter()
                .find(|op| op["kind"] == "contour")
                .expect("outside profile");
            let origin = setup["frame"]["originModel"][2].as_f64().unwrap();
            let up = setup["frame"]["rotation"][2][2].as_f64().unwrap();
            (origin + up * contour["zMin"].as_f64().unwrap(), contour)
        });
    assert!(
        flip_cut > top_cut,
        "G55 cut to {flip_cut}, G54 cut to {top_cut}"
    );
    let passes = &contour["readouts"]["contourPasses"];
    assert!(
        passes["finishing"]["stepdownMm"].as_f64().unwrap() > 0.0,
        "{contour}"
    );

    let instructions = sheet["setups"][1]["steps"].to_string();
    for text in [
        "Seat machined face 3 on both supports",
        "Support 1 spans X55.5",
        "Support 2 spans X106.50–109.50 Y",
        "X110.00 = the part-facing side of the end stop",
    ] {
        assert!(instructions.contains(text), "{instructions}");
    }

    let flip = &plan["setups"][1];
    let adequacy = &flip["workholdingAdequacy"];
    assert_eq!(adequacy["classification"], "WARN", "{adequacy}");
    let contact = adequacy["supportContactMm2"].as_f64().unwrap();
    let percent = adequacy["supportPercent"].as_f64().unwrap();
    assert!((contact - 144.).abs() < 0.02, "{adequacy}");
    assert!((percent - 1.64).abs() < 0.02, "{adequacy}");
    assert!(adequacy["cogMarginMm"].as_f64().unwrap() > 0., "{adequacy}");
    assert!(adequacy["overhangMm"].as_f64().unwrap() > 45., "{adequacy}");
    assert!(
        adequacy["axialOverhangMm"].as_f64().unwrap() > 0.,
        "{adequacy}"
    );
    assert!(
        adequacy["safetyFactor"].as_f64().unwrap() >= 1.,
        "{adequacy}"
    );
    let operation = &adequacy["heaviestOperation"];
    let heaviest = op_by_id(&plan, operation["id"].as_str().unwrap());
    assert_eq!(operation["name"], heaviest["name"]);
    let finding = plan["readiness"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|note| {
            note["kind"] == "workholding_adequacy_warning" && note["target"]["setup"] == flip["id"]
        })
        .expect("Mold flip workholding warning");
    assert_eq!(finding["severity"], "warning");
    assert_eq!(finding["target"]["op"], heaviest["id"]);
    assert!(
        finding["text"]
            .as_str()
            .unwrap()
            .contains(heaviest["name"].as_str().unwrap()),
        "{finding}"
    );
    assert_eq!(&sheet["setups"][1]["workholding_adequacy"], adequacy);
}

#[tokio::test]
async fn default_challenge_flip_posts_and_replays_both_setups() {
    let name = "challenge-16653068502039449290.step";
    let step = include_bytes!("../../../../cam/fixtures/challenge-16653068502039449290.step");
    assert_default_flip(&Job::upload_step(name, step).await, "Challenge").await;
}

async fn assert_default_flip(job: &Job, name: &str) -> (Value, Value) {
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
    let sheet = get(&job.path("/setup-sheet.json")).await;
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
        if index == 1 {
            let response = request("GET", &job.path("/setup-sheet.txt"), "", "", None).await;
            let text = String::from_utf8(response_bytes(response, StatusCode::OK).await).unwrap();
            assert_flip_datums(&text, &nc, flip, &sheet["setups"][1]);
        }
    }
    let holding = sheet["setups"][1]["holding"].as_str().unwrap();
    assert!(holding.contains("Vise") && !holding.contains("soft jaws"));
    let sheet_text = sheet.to_string().to_lowercase();
    for text in ["180", "axis", "machined face", "g55", "stop", "touch off"] {
        assert!(sheet_text.contains(text), "Setup sheet is missing {text}");
    }
    (plan, sheet)
}

fn assert_flip_datums(sheet: &str, nc: &str, flip: &Value, page: &Value) {
    let (_, run_order) = sheet.split_once("RUN ORDER\n").unwrap();
    let run_order = run_order.split_once("\n\n").unwrap().0;
    assert!(run_order.contains("G54 stock FL, Z0 top"), "{run_order}");
    let (_, flip_row) = run_order.split_once("G55 ").unwrap();
    let run_words: Vec<_> = flip_row
        .lines()
        .zip(["end stop", "fixed jaw", "top of supports"])
        .map(|(line, reference)| {
            let (word, label) = line.trim_start().split_once(' ').unwrap();
            assert!(label.starts_with(reference), "{line}");
            word
        })
        .collect();

    let (_, flip_page) = sheet.split_once("FLIP FROM SETUP 1\n").unwrap();
    let (instructions, holding) = flip_page.split_once("HOLDING AND ORIGIN\n").unwrap();
    let (_, detail) = holding.split_once("  Touch off ").unwrap();
    let (detail, _) = detail.split_once("\n  Stock on entry").unwrap();
    let detail = detail.split_whitespace().collect::<Vec<_>>().join(" ");
    let detailed_words: Vec<_> = detail
        .split(", ")
        .map(|datum| datum.split_once(" = ").unwrap().0)
        .collect();
    assert_eq!(run_words, detailed_words, "{run_order}\n{detail}");
    let instructions = instructions
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(instructions.contains(&detail), "{instructions}");
    let posted_datum = format!("(PROGRAM {detail})");
    assert!(nc.lines().any(|line| line == posted_datum), "{detail}");
    let top_svg = page["top_svg"].as_str().unwrap();
    assert!(
        top_svg.contains(&format!(
            "G55 {} = the part-facing side of the end stop",
            run_words[0]
        )),
        "{top_svg}"
    );

    // The setup's resolved fixtures are in the G55 frame used by the posted moves.
    let stop = flip["fixtures"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|fixture| fixture["id"] == "flip-stop")
        .unwrap();
    let value = |word: &str, axis| word.strip_prefix(axis).unwrap().parse::<f64>().unwrap();
    let x = value(run_words[0], 'X');
    let y = value(run_words[1], 'Y');
    let stop_center = stop["center"][0].as_f64().unwrap();
    let half_width = stop["size"][0].as_f64().unwrap() / 2.0;
    let part_min = flip["partBounds"]["min"][0].as_f64().unwrap();
    let stop_plane = if stop_center < part_min {
        stop_center + half_width
    } else {
        stop_center - half_width
    };
    let fixed_jaw_plane = flip["flipViseJaws"][0]["max"][1].as_f64().unwrap();
    assert!(
        (x - stop_plane).abs() < 0.005,
        "{detail}, stop X{stop_plane}"
    );
    assert!(
        (y - fixed_jaw_plane).abs() < 0.005,
        "{detail}, jaw Y{fixed_jaw_plane}"
    );
    assert_eq!(value(run_words[2], 'Z'), 0.0);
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
    assert_eq!(covered["status"], "refused", "{covered}");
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

fn machine_fit(snapshot: &Value) -> Vec<&Value> {
    snapshot["readiness"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|blocker| blocker["kind"] == "machine_fit")
        .collect()
}

#[tokio::test]
async fn bracket_in_a_vise_reports_that_it_does_not_fit_the_trunnion() {
    let (job, snapshot) = bracket().await;
    assert!(machine_fit(&snapshot).is_empty());
    let snapshot = job
        .settings(
            json!({"machine":{"profileId":"xyzac-table-table"}}),
            rev(&snapshot),
        )
        .await;
    let fits = machine_fit(&snapshot);
    assert!(!fits.is_empty(), "{}", snapshot["readiness"]);
    let top = fits
        .iter()
        .find(|blocker| blocker["target"]["setup"] == "top")
        .expect("top setup fit blocker");
    let text = top["text"].as_str().unwrap();
    assert!(
        text.contains("124 × 84 mm, 150 mm vise")
            && text.contains("xyzac-table-table")
            && text.contains("92 mm clear across X at the Left cradle cheek"),
        "{text}"
    );
    assert_eq!(
        top["target"]["fix"],
        json!({"settings":{"machine.profileId":"generic-mill"}})
    );
    let report = job.verify(rev(&snapshot)).await;
    assert_simulation_available(&report);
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
        (id, json!({"wcs": top["wcs"]})),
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
    let duplicate = refused_setup_settings(&job, id, json!({"wcs": top["wcs"]}), prior).await;
    assert!(
        duplicate["error"]
            .as_str()
            .unwrap()
            .contains("already used by setup"),
        "{duplicate}"
    );
    assert_eq!(rev(&job.plan(prior).await), prior);

    // The first setup's settings are the job settings; null restores their defaults.
    let model = setup_settings(
        &job,
        top_id,
        json!({"origin":{"x":"min","y":"min","z":"stockTop","ref":"part"},"wcs":"G56"}),
        prior,
    )
    .await;
    assert_eq!(model["settings"]["origin"]["ref"], "part");
    assert_eq!(model["settings"]["wcs"], "G56");
    assert_eq!(model["setups"][0]["wcs"], "G56");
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
    assert_eq!(reset["settings"]["wcs"], "G54");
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

/// The workbench echoes a setup's snapshot origin back unchanged.
#[tokio::test]
async fn setup_settings_round_trip_the_snapshot_origin() {
    let job = Job::sample("bracket").await;
    let initial = job.plan(1).await;
    let mut prior = 1;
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
    assert_eq!(initial["setups"][1]["origin"]["reference"], "part");
}

fn readiness(plan: &Value) -> (Value, usize, Vec<Value>) {
    let blockers = plan["readiness"]["blockers"].as_array().unwrap();
    let kinds = blockers
        .iter()
        .map(|blocker| blocker["kind"].clone())
        .collect();
    (plan["readiness"]["state"].clone(), blockers.len(), kinds)
}

/// The automatic flip takes its own origin and work offset; it stays held in
/// the vise, so a fixture choice for it is refused.
#[tokio::test]
async fn automatic_flip_takes_its_own_origin_and_offset() {
    let job = Job::sample("bracket").await;
    let initial = job.plan(1).await;
    let flip = &initial["setups"][1];
    assert_eq!(flip["id"], "bottom");
    let origin = json!({"x":"center","y":"min","z":"bottom","ref":"part"});
    let planned = setup_settings(&job, "bottom", json!({"origin": origin, "wcs":"G57"}), 1).await;
    let moved = &planned["setups"][1];
    assert_eq!(moved["wcs"], "G57");
    assert_eq!(
        moved["origin"],
        json!({"reference":"part","x":"center","y":"min","z":"bottom"})
    );
    assert_ne!(moved["frame"]["originModel"], flip["frame"]["originModel"]);
    assert_eq!(moved["frame"]["rotation"], flip["frame"]["rotation"]);
    assert_eq!(moved["setupSettings"]["wcs"], "G57");
    assert_eq!(readiness(&planned), readiness(&initial));
    assert_eq!(planned["setups"][0]["frame"], initial["setups"][0]["frame"]);

    // The snapshot states what each setup accepts, with the command's reason.
    assert_eq!(
        planned["setups"][0]["settable"],
        json!(["origin", "wcs", "fixture", "note", "rotaryAxis"])
    );
    assert!(planned["setups"][0]["settableReasons"].is_null());
    assert_eq!(moved["settable"], json!(["origin", "wcs", "note"]));
    let reason = &moved["settableReasons"]["fixture"];
    assert!(
        reason.as_str().unwrap().contains("always held in the vise"),
        "{moved}"
    );
    let refused =
        refused_setup_settings(&job, "bottom", json!({"fixture":"plate"}), rev(&planned)).await;
    assert_eq!(&refused["error"], reason);
}

/// A centered first-setup origin keeps the automatic flip, and a fixture box
/// placed in the new work frame inside the stock is a named blocker that
/// leaves the flip in place.
#[tokio::test]
async fn centered_origin_keeps_the_flip_and_names_an_overlapping_fixture() {
    let job = Job::sample("bracket").await;
    let initial = job.plan(1).await;
    let centered = setup_settings(
        &job,
        "top",
        json!({"origin":{"x":"center","y":"center","z":"stockTop","ref":"stock"},"wcs":"G56"}),
        1,
    )
    .await;
    assert_eq!(centered["setups"].as_array().unwrap().len(), 2);
    assert_eq!(readiness(&centered), readiness(&initial));

    let clamp = |setup: Value| {
        json!({"items":[{"id":"k1","kind":"box","center":[-15,42],"size":[20,30],
            "zMin":-27,"zMax":10,"appliesTo":"all","setup":setup}]})
    };
    let scoped = job
        .edit("PUT", "/fixtures", clamp(json!("top")), rev(&centered))
        .await;
    let scoped = job.plan(rev(&scoped)).await;
    assert_eq!(
        scoped["setups"].as_array().unwrap().len(),
        2,
        "{}",
        scoped["readiness"]
    );
    let blockers = scoped["readiness"]["blockers"].as_array().unwrap();
    assert!(
        blockers
            .iter()
            .any(|blocker| blocker["text"] == "Fixture k1 overlaps the stock in setup top."),
        "{blockers:?}"
    );

    // A clamp that also applies to the flip side keeps the flip from its vise
    // model; the readiness warning names it.
    let mut unscoped = clamp(Value::Null);
    unscoped["items"][0]["kind"] = json!("clamp");
    let everywhere = job.edit("PUT", "/fixtures", unscoped, rev(&scoped)).await;
    let everywhere = job.plan(rev(&everywhere)).await;
    assert_eq!(everywhere["setups"].as_array().unwrap().len(), 1);
    let notes = everywhere["readiness"]["notes"].as_array().unwrap();
    assert!(
        notes
            .iter()
            .any(|note| note["kind"] == "flip_workholding_refused"
                && note["text"].as_str().unwrap().contains("and k1 changes it")),
        "{notes:?}"
    );
}

/// A work-frame box converted to model coordinates with the snapshot frame
/// (model = Rᵀ·work + originModel) resolves back to the same work box, and
/// stays fixed to the part when the setup origin moves.
#[tokio::test]
async fn model_frame_fixtures_round_trip_and_stay_with_the_part() {
    let job = Job::sample("bracket").await;
    let initial = job.plan(1).await;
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
        let x = stock["max"][0].as_f64().unwrap() + 10.;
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
        .edit("PUT", "/fixtures", json!({"items": items}), 1)
        .await;
    let planned = job.plan(rev(&edit)).await;
    for (index, id) in [(0, "a"), (1, "b")] {
        let actual = resolved(&planned, index, id);
        assert!(
            close(&actual, &expected[index]),
            "{actual} vs {}",
            expected[index]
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

/// A keep-out adds to the automatic vise and its parallels instead of
/// replacing them. Clear of the cutters, it leaves the plan as it was.
#[tokio::test]
async fn keep_outs_add_to_the_automatic_vise_and_parallels() {
    let job = Job::sample("bracket").await;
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
    assert_eq!(
        ids(&initial["setups"][0]),
        ["auto-parallel-0", "auto-parallel-1"]
    );
    let item = |x: f64| {
        json!({"items":[{"id":"k1","name":"Clamp 1","kind":"box","center":[x,0],
            "size":[20,30],"zMin":-1,"zMax":36,"frame":"model","appliesTo":"all","setup":"top"}]})
    };
    // The reported box stands 10 mm above the stock top, 5 mm from its
    // edge, where the face mill overhangs: it stays an obstacle, but the
    // vise, its parallels and the flip remain.
    let edit = job.edit("PUT", "/fixtures", item(-77.), 1).await;
    let near = job.plan(rev(&edit)).await;
    assert_eq!(
        ids(&near["setups"][0]),
        ["auto-parallel-0", "auto-parallel-1", "k1"]
    );
    assert_eq!(near["setups"].as_array().unwrap().len(), 2);

    let edit = job.edit("PUT", "/fixtures", item(-120.), rev(&near)).await;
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
}

/// A block over a datum pad at the stock corner: Adaptive Wavefront roughs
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
    // It cut less than without the pad: the stock under the pad stays.
    let bare = initial["setups"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == roughing["id"])
        .unwrap();
    assert!(
        roughing["time"].as_f64().unwrap() < bare["time"].as_f64().unwrap(),
        "{roughing}"
    );
}

/// Each setup starts on the default zero, the planner's own origin, and
/// counts as chosen once a zero is sent back.
#[tokio::test]
async fn accepting_the_suggested_zero_sets_each_setup_zero() {
    let (job, initial) = two_setup_cube().await;
    let mut snapshot = initial;
    for index in 0..2 {
        let setup = &snapshot["setups"][index];
        assert_eq!(setup["zero"]["set"], true, "{}", setup["zero"]);
        assert_eq!(setup["zero"]["chosen"], false, "{}", setup["zero"]);
        let suggested = &setup["zero"]["suggested"];
        assert_eq!(suggested["origin"]["z"], setup["origin"]["z"]);
        assert_eq!(suggested["wcs"], setup["wcs"]);
        let id = setup["id"].as_str().unwrap().to_owned();
        let body = json!({"origin":suggested["origin"], "wcs":suggested["wcs"]});
        snapshot = setup_settings(&job, &id, body, rev(&snapshot)).await;
        assert_eq!(snapshot["setups"][index]["zero"]["chosen"], true);
    }
    assert_eq!(snapshot["setups"][0]["zero"]["chosen"], true);
}
