use std::{fs, process::Command};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use chipwise_gcode::{
    contract::{MachineConfig, Plane},
    linuxcnc::interpret,
};

use crate::common::*;
use crate::posted::{
    assert_posted_flat_rows, check_playback_times, check_sheet_heights, distance_fed_below_a_land,
    land_at, posted_feed_moves,
};

#[tokio::test]
async fn facing_one_way_climb_preserves_material_side_and_retracts_between_rows() {
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let id = facing(&initial)["id"].as_str().unwrap();
    let update = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"pattern":"parallel","cutDirection":"climb","stepover":5}}),
            1,
        )
        .await;
    let planned = job.plan(rev(&update)).await;
    let op = op_by_id(&planned, id);
    assert_eq!(op["status"], "generated", "{op}");
    assert_params(op, &json!({"pattern":"parallel","cutDirection":"climb"}));
    assert!(op["params"].get("linking").is_none(), "{op}");

    let paths = get(&job.path("/toolpaths")).await;
    let path = paths["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|path| path["id"] == id)
        .unwrap();
    let segments = STANDARD.decode(path["segments"].as_str().unwrap()).unwrap();
    let mut previous_y = None;
    let mut retracted = false;
    let mut repositioned = false;
    let mut rows = 0;
    for (kind, segment) in path["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .zip(segments.chunks_exact(24))
    {
        let [x, y, z, next_x, next_y, next_z]: [f32; 6] = std::array::from_fn(|i| {
            f32::from_le_bytes(segment[i * 4..i * 4 + 4].try_into().unwrap())
        });
        if kind == "cut" {
            assert!(next_x < x && next_y == y && next_z == z);
            if let Some(previous_y) = previous_y {
                // Rows advance toward +Y, putting remaining stock to the right
                // of the -X cut for the clockwise spindle.
                assert!(y > previous_y && retracted && repositioned);
            }
            previous_y = Some(y);
            retracted = false;
            repositioned = false;
            rows += 1;
        } else if next_z > z && x == next_x && y == next_y {
            retracted = true;
        } else if retracted && next_z == z && next_x > x {
            repositioned = true;
        }
    }
    assert!(rows >= 3);
}

/// A job file whose operation names no strategy is refused when read,
/// with the kinds there are.
#[test]
fn cli_post_refuses_an_operation_of_an_unknown_kind() {
    let directory = tempfile::tempdir().unwrap();
    let step = directory.path().join("cube.step");
    let job_file = directory.path().join("cube.json");
    let program = directory.path().join("cube.ngc");
    fs::write(&step, CUBE).unwrap();
    let part = chipwise_cam::analyse_step(CUBE).unwrap();
    let job = chipwise_cam::Planner::default()
        .with_suggested_setups(&part, chipwise_cam::Job::default())
        .unwrap();
    let mut job = serde_json::to_value(chipwise_cam::plan(&part, job).unwrap().job).unwrap();
    let setup = job["setups"][0]["id"].clone();
    job["operations"].as_array_mut().unwrap().push(json!({
        "id": "3c1275d1-1008-407e-ba03-abb216640731",
        "setup": setup,
        "kind": "test_unknown_operation",
    }));
    fs::write(&job_file, serde_json::to_vec(&job).unwrap()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_chipwise-cam"))
        .arg("post")
        .arg(step)
        .arg("--job")
        .arg(job_file)
        .arg("--out")
        .arg(&program)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "{stderr}");
    assert!(stderr.contains("test_unknown_operation"), "{stderr}");
    assert!(stderr.contains("expected one of facing,"), "{stderr}");
    assert!(!program.exists());
}

#[test]
fn cli_posts_one_scoped_warning_when_the_vise_limits_adaptive_depth() {
    let directory = tempfile::tempdir().unwrap();
    let step = directory.path().join("pocket.step");
    let job_file = directory.path().join("pocket.json");
    let program = directory.path().join("pocket.ngc");
    let model = include_bytes!("../../../../cam/fixtures/coupons/pocket.step");
    fs::write(&step, model).unwrap();
    let part = chipwise_cam::analyse_step(model).unwrap();
    let mut job = json!({
        "schema_version": 2,
        "step": {"filename": "pocket.step", "sha256": part.sha256},
        "units": "mm", "material": "aluminum", "machine": "generic-mill",
        "postprocessor": "linuxcnc",
        "post_options": {"g28": false, "units": "mm", "pathMode": "off"},
        "stock": {"kind": "relative", "xMin": 0, "xMax": 0, "yMin": 0, "yMax": 0, "zMin": 0, "zMax": 0},
        "setups": [{
            "id": "top", "work_offset": "G54",
            "axes": {"x": {"direction": [1, 0, 0]}, "z": {"direction": [0, 0, 1]}},
            "origin": {"reference": "stock", "xy": "min_min", "z": "top"},
        }],
        "operations": [{
            "id": "7739fe1e-f244-4df5-86d7-3bcd84fe7f00", "setup": "top", "enabled": true,
            "kind": "roughing", "command": "clear_material", "method": "adaptive",
            "name": "Coupon adaptive", "order": 0, "targets": {},
            "overrides": {
                "tool": "em4", "floor_z_mm": -8, "radial_allowance_mm": 0.25,
                "bottom_allowance_mm": 0.25, "stepover_mm": 0.6, "stepdown_mm": 1.5,
                "feed_mm_min": 450, "plunge_mm_min": 120, "spindle_rpm": 7000,
            },
        }],
    });
    let post = |job: &Value| {
        fs::write(&job_file, serde_json::to_vec(job).unwrap()).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_chipwise-cam"))
            .arg("post")
            .arg(&step)
            .arg("--job")
            .arg(&job_file)
            .arg("--out")
            .arg(&program)
            .output()
            .unwrap();
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert!(result.status.success(), "{stderr}");
        assert!(fs::metadata(&program).unwrap().len() > 0);
        stderr
    };
    let limited = post(&job);
    assert_eq!(
        limited.matches("Vise limits the exterior floor").count(),
        1,
        "{limited}"
    );
    assert!(
        limited.contains("warning: pocket-setup1.ngc / Coupon adaptive: Vise limits the exterior floor to Z-4.000 mm in the operation frame (requested Z-8.000 mm, before 0.250 mm bottom allowance)."),
        "{limited}",
    );
    assert!(
        limited.contains("Exterior tip target Z-3.750 mm"),
        "{limited}"
    );
    // The interior reaches its own deeper shelf, so the whole-path minimum
    // is not evidence of access beside the vise.
    job["setups"][0]["fixture"] = json!("vise");
    job["setups"][0]["vise"] = json!({"gripDepth":6.145});
    job["stock"] = json!({"kind":"relative","xMin":2,"xMax":2,"yMin":2,"yMax":2,"zMin":0,"zMax":0});
    job["operations"][0]["overrides"]["floor_z_mm"] = json!(-6);
    let mixed = post(&job);
    assert_eq!(
        mixed.matches("Vise limits the exterior floor").count(),
        1,
        "{mixed}"
    );
    assert!(mixed.contains("Exterior tip target Z-2.605 mm"), "{mixed}");
    assert!(
        mixed.contains("whole operation in setup coordinates Z-3.7500 mm"),
        "{mixed}"
    );
    job["setups"][0]["vise"] = json!({"gripDepth":5});
    job["stock"] = json!({"kind":"relative","xMin":0,"xMax":0,"yMin":0,"yMax":0,"zMin":0,"zMax":0});
    job["operations"][0]["overrides"]["floor_z_mm"] = json!(-3);
    let clean = post(&job);
    assert!(!clean.contains("Vise limits the exterior floor"), "{clean}");
    assert!(!clean.contains("Stock left:"), "{clean}");
}

/// Post the saved job through the web workbench and the CLI library entry
/// and require one decision: the same blocked reasons, or the same NC.
async fn assert_web_and_cli_release_agree(
    job: &Job,
    revision: u64,
    step: &[u8],
    filename: &str,
) -> Value {
    let report = job.verify(revision).await;
    // Post as the workbench does: its program number and file name, and no
    // post options, so the job's own are the ones posted and replayed.
    let snapshot = get(&job.route).await;
    let post = snapshot["settings"]["post"].as_str().unwrap_or("linuxcnc");
    let web = json_request(
        "POST",
        &job.path("/post"),
        json!({"programNumber":"O1001", "fileName":filename.strip_suffix(".step").unwrap(), "split":"perSetup",
            "post":post}),
        Some(revision),
        StatusCode::OK,
    )
    .await;
    // Each released file is the program the replay checked.
    for file in web["files"].as_array().unwrap() {
        let setup = file["setup"].as_str().unwrap();
        assert_eq!(
            report["programs"][setup], file["programIdentity"],
            "{setup}: {}",
            web["export"]
        );
    }
    let saved = serde_json::to_vec(&get(&job.path("/file")).await).unwrap();
    let part = chipwise_cam::analyse_step(step).unwrap();
    let cli = chipwise_cam_server::post_job_file_for_part(&part, filename, &saved, None);
    let export = &web["export"];
    if export["eligible"] == true {
        let cli = cli.unwrap_or_else(|error| panic!("CLI blocked what the web posted: {error}"));
        let names: Vec<_> = cli.files.iter().map(|file| file.name.as_str()).collect();
        let web_names: Vec<_> = web["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| file["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, web_names);
        for file in &cli.files {
            let response = request(
                "GET",
                &job.path(&format!(
                    "/posted/{}/{}",
                    web["postKey"].as_str().unwrap(),
                    file.name
                )),
                "application/json",
                Vec::new(),
                None,
            )
            .await;
            let text = response_bytes(response, StatusCode::OK).await;
            assert_eq!(file.text, String::from_utf8(text).unwrap(), "{}", file.name);
        }
    } else {
        let error = match cli {
            Ok(_) => panic!("CLI posted what the web blocked: {export}"),
            Err(error) => error,
        };
        let reasons = export["blockedReasons"].as_array().unwrap();
        assert!(!reasons.is_empty(), "{export}");
        for reason in reasons {
            assert!(
                error.contains(reason.as_str().unwrap()),
                "CLI error lacks {reason}: {error}"
            );
        }
    }
    web
}

#[tokio::test]
async fn web_and_cli_export_share_one_release_decision() {
    let job = Job::cube().await;
    job.plan(1).await;
    let posted = assert_web_and_cli_release_agree(&job, 1, CUBE, "test-cube.step").await;
    assert_eq!(posted["export"]["eligible"], true, "{}", posted["export"]);
}

#[tokio::test]
async fn compound_stock_body_chamfer_posts_the_same_program_in_web_and_cli() {
    const STEP: &[u8] = include_bytes!("../fixtures/interrupted-bevel-stock.step");
    let filename = "interrupted-bevel-stock.step";
    let job = Job::upload_empty(filename, STEP).await;
    job.planned(1).await;
    let stock = job.edit("PUT", "/bodies", json!({"stock":"0.1"}), 1).await;
    let added = job
        .edit(
            "POST",
            "/commands",
            json!({"commands":[
                {"action":"settings","body":{"machine":{"profileId":"generic-mill"},"workholding":"none"}},
                {"action":"setup","body":{"side":"top"}},
                {"action":"add","body":{"kind":"chamfer","setup":"top","toolId":"cm6"}}
            ]}),
            rev(&stock),
        )
        .await;
    let opened = job.planned(rev(&added)).await;
    let id = opened["setups"][0]["ops"][0]["id"].as_str().unwrap();
    let selected = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"targets":{"faces":["face-2","face-8"]}}),
            rev(&opened),
        )
        .await;
    let revision = rev(&selected);
    let planned = job.plan(revision).await;
    let op = &planned["setups"][0]["ops"][0];
    assert_eq!(op["status"], "generated", "{op}");
    let posted = assert_web_and_cli_release_agree(&job, revision, STEP, filename).await;
    assert_eq!(posted["export"]["eligible"], true, "{}", posted["export"]);
}

#[tokio::test]
async fn export_refuses_a_program_verification_did_not_replay() {
    let job = Job::cube().await;
    job.plan(1).await;
    job.verify(1).await;
    // Finer coordinates make a different program from the one replayed.
    let posted = json_request(
        "POST",
        &job.path("/post"),
        json!({"options": {"linear_decimals": 5}}),
        Some(1),
        StatusCode::OK,
    )
    .await;
    let export = &posted["export"];
    assert_eq!(export["eligible"], false, "{export}");
    assert!(
        export["blockedReasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reason| reason
                .as_str()
                .unwrap()
                .contains("differs from the one verification replayed")),
        "{export}"
    );
}

/// What only the server shows about a posted program, on the smallest job.
#[tokio::test]
async fn a_posted_cube_reports_each_sections_spindle_speed_and_path_control() {
    let job = Job::cube().await;
    let plan = job.plan(1).await;
    let sheet = |job: &Job| {
        let path = job.path("/setup-sheet.txt");
        async move {
            let response = request("GET", &path, "", Body::empty(), None).await;
            String::from_utf8(response_bytes(response, StatusCode::OK).await).unwrap()
        }
    };

    let posted = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
    assert!(posted["files"][0]["cycleTimeJerkS"].is_number(), "{posted}");
    let sections = posted["sections"].as_array().unwrap();
    assert_eq!(
        sections.len(),
        ops(&plan).filter(|op| op["enabled"] == true).count()
    );
    let mut blended = 0;
    for section in sections {
        let op = op_by_id(&plan, section["op"].as_str().unwrap());
        let speeds = section["spindleSpeedsRpm"].as_array().unwrap();
        assert_eq!(speeds.len(), 1, "{section}");
        // A contour's program can run below the finishing speed it displays.
        if op["kind"] != "contour" {
            // The inspector displays RPM rounded to a whole number.
            assert_eq!(
                speeds[0].as_f64().unwrap().round(),
                op["params"]["rpm"]["value"].as_f64().unwrap(),
                "{section}"
            );
        }
        // By default the post sets no path mode, like Fusion's.
        assert_eq!(section["pathControl"], json!({"mode":"off"}), "{section}");
    }
    assert_eq!(
        sheet(&job)
            .await
            .matches("Path control not set: the controller's own blending applies")
            .count(),
        sections.len()
    );
    // The distinct speeds below are this default post's.
    let mut distinct: Vec<_> = sections
        .iter()
        .map(|section| section["spindleSpeedsRpm"][0].as_f64().unwrap().round() as i64)
        .collect();
    distinct.sort_unstable();
    distinct.dedup();
    assert!(distinct.len() > 1, "{distinct:?}");

    let posted = json_request(
        "POST",
        &job.path("/post"),
        json!({"options":{"path_mode":"blend"}}),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
    let sections = posted["sections"].as_array().unwrap();
    for section in sections {
        let op = op_by_id(&plan, section["op"].as_str().unwrap());
        // Blending takes half the post share of the default 0.1 mm finish tolerance.
        let control = &section["pathControl"];
        if control["mode"] == "G64" {
            assert_eq!(
                control,
                &json!({"mode":"G64","toleranceMm":0.005}),
                "{section}"
            );
            blended += 1;
        } else {
            assert_eq!(control, &json!({"mode":"G61"}), "{section}");
            assert_ne!(
                op["kind"], "adaptive",
                "roughing clear of the part blends: {section}"
            );
        }
    }
    assert!(blended > 0, "{posted}");
    assert_eq!(
        sheet(&job)
            .await
            .matches("Path control G64 P0.005 mm, Q0")
            .count(),
        blended
    );

    let exact = json_request(
        "POST",
        &job.path("/post"),
        json!({"options":{"path_mode":"exact"}}),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(exact["checks"][0]["status"], "pass", "{exact}");
    // Verification replayed the job's own blended program, so this one is
    // held, not handed over: it is listed with what holds it and what it
    // wrote.
    assert_eq!(exact["files"], json!([]), "{exact}");
    let held = &exact["export"]["held"][0];
    assert!(
        held["heldBy"]["text"]
            .as_str()
            .is_some_and(|text| text.contains("differs from the one verification replayed")),
        "{exact}"
    );
    assert!(held["cycleTimeJerkS"].is_number(), "{exact}");
    let sections = exact["sections"].as_array().unwrap();
    assert!(!sections.is_empty(), "{exact}");
    assert!(
        sections
            .iter()
            .all(|section| section["pathControl"] == json!({"mode":"G61"}))
    );
}

const POCKET_PLATE: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/pocket.step");
const DRILLED_PLATE: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/drilled-plate.step");
const DISH: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/dish.step");

/// The plastic finishing rule and a pause-free program, on a plate with one
/// drilled hole: what the server shows of them.
#[tokio::test]
async fn an_acetal_plate_posts_one_full_depth_springless_finish_above_minimum_chip() {
    assert_acetal_finish(false).await;
}

#[tokio::test]
async fn an_acetal_plate_posts_one_full_depth_springless_finish_after_radial_preparation() {
    assert_acetal_finish(true).await;
}

async fn assert_acetal_finish(radial_preparation: bool) {
    let name = "drilled-plate.step";
    let job = Job::upload_step(name, DRILLED_PLATE).await;
    job.plan(1).await;
    let material = job.settings(json!({"material":"acetal"}), 1).await;
    assert_eq!(material["settings"]["prefs"]["plasticFinish"], false);
    let setup = job
        .settings(json!({"prefs":{"plasticFinish":true}}), rev(&material))
        .await;
    let id = ops(&setup)
        .find(|op| op["name"] == "Mill outside profile")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let mut params = json!({"stepover":0.3,"rpm":3000,"feed":1800});
    if radial_preparation {
        // Open the former stock preparation in levels, leaving one 5 mm
        // finish step for the full wall of this plate.
        params["roughingPasses"] = json!(true);
        params["multipleDepths"] = json!(true);
        params["stepdown"] = json!(5.0);
    }
    let edited = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":params}),
            rev(&setup),
        )
        .await;
    let plan = job.plan(rev(&edited)).await;
    assert_no_rubbing(name, &plan);
    assert_eq!(plan["settings"]["prefs"]["plasticFinish"], true);
    let profile = ops(&plan)
        .find(|op| op["name"] == "Mill outside profile")
        .unwrap();
    assert_eq!(profile["status"], "generated", "{profile}");
    assert_eq!(profile["params"]["springPasses"]["value"], 0);
    let depth = -profile["params"]["floorZ"]["value"].as_f64().unwrap();
    assert!(depth > 0.0, "{profile}");
    let passes = &profile["readouts"]["contourPasses"];
    assert_eq!(
        passes["roughing"].is_object() || passes["slotting"].is_object(),
        radial_preparation,
        "{passes}"
    );
    let finish = &passes["finishing"];
    let stepdown = finish["stepdownMm"].as_f64().unwrap();
    // One pass takes the whole wall that is there: facing took the stock
    // down to the model's top, and the stock's own top is within its
    // tolerance of that face.
    let faced = profile["readouts"]["heights"]["levels"]["modelTop"]
        .as_f64()
        .unwrap();
    let wall = depth + faced;
    assert!(wall > 0.0, "{profile}");
    assert!(stepdown > wall - 1e-6 && stepdown < wall + 0.05, "{finish}");
    let finish_feed = finish["feedMmMin"].as_f64().unwrap();
    let radial_stock = profile["params"]["stepover"]["value"].as_f64().unwrap();
    assert_eq!(radial_stock, 0.3);
    assert!(!profile["calculationNotes"].to_string().contains("may rub"));

    let posted = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    assert!(
        posted["checks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|check| check["status"] == "pass")
    );
    let section = posted["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|section| section["op"] == profile["id"])
        .unwrap();
    let speeds = section["spindleSpeedsRpm"].as_array().unwrap();
    assert_eq!(speeds.len(), 1, "{section}");
    let readback_rpm = speeds[0].as_f64().unwrap();
    let selected_rpm = profile["readouts"]["programmedSpindleRpm"]
        .as_f64()
        .unwrap();
    let tool = plan["toolLibrary"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == profile["toolId"])
        .unwrap();
    let diameter = tool["diameter"].as_f64().unwrap();
    let flutes = tool["flutes"].as_f64().unwrap();
    let file = posted["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["name"] == section["file"])
        .unwrap();
    let bytes = response_bytes(
        request(
            "GET",
            file["url"].as_str().unwrap(),
            "",
            Body::empty(),
            None,
        )
        .await,
        StatusCode::OK,
    )
    .await;
    let program = std::str::from_utf8(&bytes).unwrap();
    assert_program_never_dwells_or_feeds_nowhere(name, program);
    // The scan above saw a drilling cycle.
    assert!(
        program.lines().any(|line| line.contains(" G81 ")),
        "{program}"
    );

    // The controller model reads every block with the motion mode, feed and
    // speed in force on it, whether or not the block repeats them.
    let decoded = interpret(program, &MachineConfig::default());
    let id = profile["id"].as_str().unwrap();
    let start = section["startLine"].as_u64().unwrap() as usize;
    let end = section["endLine"].as_u64().unwrap() as usize;
    let block = |line: usize| program.lines().nth(line - 1).unwrap();

    // The model selects a speed and feed; the ordinary post commands them
    // in whole units at these magnitudes; the controller runs what it was
    // commanded. Each is checked against its own source.
    let feeds: Vec<_> = posted_feed_moves(&posted, &decoded, id).collect();
    let commanded_rpm = feeds[0].spindle_rpm;
    assert_eq!(commanded_rpm.fract(), 0.0, "{}", block(feeds[0].line));
    assert!(
        (commanded_rpm - selected_rpm).abs() <= 0.5,
        "{commanded_rpm} {selected_rpm}"
    );
    assert_eq!(readback_rpm, commanded_rpm, "{section}");

    // Tool-centre distance from the plate's sides. The finished wall is the
    // tool radius from them; roughing leaves the radial stock beyond that,
    // so half the stock separates a wall move from every other move.
    let bounds = &plan["setups"][0]["partBounds"];
    let side = |end: &str, axis: usize| bounds[end][axis].as_f64().unwrap();
    let box_distance = |bounds: &Value, [x, y, _]: [f64; 3]| {
        let gap = |axis: usize, point: f64| {
            (bounds["min"][axis].as_f64().unwrap() - point)
                .max(point - bounds["max"][axis].as_f64().unwrap())
                .max(0.0)
        };
        gap(0, x).hypot(gap(1, y))
    };
    let from_sides = |point| box_distance(bounds, point);
    let raw_stock = &plan["setups"][0]["stockBounds"];
    let outside_blank = |point| box_distance(raw_stock, point) > diameter / 2.0 + 1e-4;
    let on_wall = |point: [f64; 3]| {
        (point[2] + depth).abs() <= 1e-6
            && (from_sides(point) - diameter / 2.0).abs() <= radial_stock / 2.0
    };
    let factor = (1.0 - (1.0 - 2.0 * radial_stock / diameter).powi(2)).sqrt();
    let mut modal_finish_moves = 0;
    let mut finished = Vec::new();
    let mut wall_moves = Vec::new();
    let mut arrivals = Vec::new();
    let mut departures = Vec::new();
    for segment in &feeds {
        let line = block(segment.line);
        // Nothing feeds deeper than the finishing pass.
        assert!(
            segment.start_work[2].min(segment.end_work[2]) > -depth - 1e-6,
            "{line}"
        );
        // Every move that touches the finished wall is selected by where it
        // runs, never by its feed, so a wall move at a wrong feed is caught.
        let touching: Vec<_> = [segment.start_work, segment.end_work]
            .into_iter()
            .filter(|point| on_wall(*point))
            .collect();
        if touching.is_empty() {
            continue;
        }
        finished.extend(touching.iter().map(|[x, y, _]| [*x, *y]));
        if !on_wall(segment.start_work) {
            arrivals.push(*segment);
        } else if !on_wall(segment.end_work) {
            departures.push(*segment);
        } else {
            wall_moves.push(*segment);
        }
        assert!(
            segment.inverse_time.is_none() && segment.feed_per_rev.is_none(),
            "{line}: not G94"
        );
        let feed = segment.feed_mm_min.unwrap();
        assert!(
            (feed - finish_feed).abs() <= 0.5,
            "{line}: F{feed} for {finish_feed}"
        );
        assert_eq!(segment.spindle_rpm, commanded_rpm, "{line}");
        // The actual chip at the wall, from what the controller runs.
        // Acetal carbide wall-finishing profile minimum is 0.0044 × diameter.
        let max_chip = feed / (segment.spindle_rpm * flutes) * factor;
        assert!(max_chip >= 0.0044 * diameter, "{line}: {max_chip:.8} mm");
        if !line.split_whitespace().any(|word| word.starts_with('F')) {
            modal_finish_moves += 1;
        }
    }
    // One closed traversal of four straight sides and four rounded
    // corners, regardless of where the post divides a side or corner.
    let [lead_out] = departures[..] else {
        panic!("{} departures from the wall", departures.len());
    };
    assert!(
        lead_out
            .arc
            .as_ref()
            .is_some_and(|arc| arc.plane == Plane::Xy)
    );
    let first = wall_moves.first().expect("the finish loop");
    let last = wall_moves.last().unwrap();
    assert_eq!(
        first.start_work, last.end_work,
        "the finish loop must close"
    );
    assert_eq!(last.end_work, lead_out.start_work);
    for pair in wall_moves.windows(2) {
        assert_eq!(pair[0].end_work, pair[1].start_work);
    }
    let centre = |axis| (side("min", axis) + side("max", axis)) / 2.0;
    let around = |[x, y, _]: [f64; 3]| [x - centre(0), y - centre(1)];
    let advances: Vec<_> = wall_moves
        .iter()
        .map(|motion| {
            let [ax, ay] = around(motion.start_work);
            let [bx, by] = around(motion.end_work);
            (ax * by - ay * bx).atan2(ax * bx + ay * by)
        })
        .collect();
    let turn = advances.iter().sum::<f64>();
    assert!(
        (turn.abs() - std::f64::consts::TAU).abs() < 1e-8,
        "{advances:?}"
    );
    assert!(
        advances.iter().all(|advance| advance * turn > 0.0),
        "{advances:?}"
    );

    let expected_length = 2.0
        * (0..2)
            .map(|axis| side("max", axis) - side("min", axis))
            .sum::<f64>()
        + std::f64::consts::PI * diameter;
    let mut wall_length = 0.0;
    for motion in &wall_moves {
        let [x0, y0, _] = motion.start_work;
        let [x1, y1, _] = motion.end_work;
        assert!(motion.spline.is_none(), "{}", block(motion.line));
        wall_length += if let Some(arc) = &motion.arc {
            assert_eq!(arc.plane, Plane::Xy, "{}", block(motion.line));
            let [cx, cy, _] = arc.center_work;
            let radius = (x0 - cx).hypot(y0 - cy);
            radius * arc.sweep_radians.abs()
        } else {
            assert!(x0 == x1 || y0 == y1, "{}", block(motion.line));
            (x1 - x0).hypot(y1 - y0)
        };
    }
    // The controller decodes rounded offsets and endpoints.
    assert!(
        (wall_length - expected_length).abs() < 0.01,
        "{wall_length} vs {expected_length}"
    );
    // There is one horizontal lead-in. The cutter reaches its entry point
    // off the wall before the lead begins to cut at the finishing feed.
    let [lead_in] = arrivals[..] else {
        panic!("{} arrivals on the wall", arrivals.len());
    };
    assert!(
        lead_in
            .arc
            .as_ref()
            .is_some_and(|arc| arc.plane == Plane::Xy),
        "{}",
        block(lead_in.line)
    );
    let at = decoded
        .segments
        .iter()
        .position(|segment| std::ptr::eq(segment, lead_in))
        .unwrap();
    assert_eq!(lead_in.end_work, first.start_work);
    let posted_loop = &decoded.segments[at + 1..at + 1 + wall_moves.len()];
    assert!(
        posted_loop
            .iter()
            .zip(&wall_moves)
            .all(|(actual, selected)| std::ptr::eq(actual, *selected)),
        "the leads bracket one uninterrupted finish loop"
    );
    assert!(std::ptr::eq(
        &decoded.segments[at + 1 + wall_moves.len()],
        lead_out
    ));
    eprintln!(
        "Acetal wall: {:.6} mm (nominal {:.6} mm), one turn in {} blocks:\n{}",
        wall_length,
        expected_length,
        wall_moves.len(),
        wall_moves
            .iter()
            .map(|motion| block(motion.line))
            .collect::<Vec<_>>()
            .join("\n"),
    );
    let entry = &decoded.segments[at - 1];
    let line = block(entry.line);
    assert!(entry.is_feed(), "{line}");
    assert_eq!(entry.end_work, lead_in.start_work, "{line}");
    assert!(entry.start_work[2] > entry.end_work[2], "{line}");
    assert!((entry.end_work[2] + depth).abs() <= 1e-6, "{line}");
    let clear = |point| from_sides(point) - diameter / 2.0 > radial_stock;
    assert!(
        clear(entry.start_work) && clear(entry.end_work),
        "{line}: on the wall"
    );
    assert!(
        entry.inverse_time.is_none() && entry.feed_per_rev.is_none(),
        "{line}: not G94"
    );
    let axial = |from: [f64; 3], to: [f64; 3]| {
        (from[0] - to[0]).abs() < 1e-6 && (from[1] - to[1]).abs() < 1e-6
    };
    if radial_preparation {
        assert!(
            entry.arc.is_some(),
            "{line}: expected the checked vertical lead-in arc"
        );
    }
    let approach_feed = if let Some(arc) = &entry.arc {
        assert_ne!(arc.plane, Plane::Xy, "{line}: not a vertical arc");
        finish_feed
    } else {
        // The unchanged horizontal lead can also start from a checked,
        // straight drop into open air away from the wall.
        assert!(
            entry.spline.is_none() && axial(entry.start_work, entry.end_work),
            "{line}: oblique approach from {:?} to {:?}",
            entry.start_work,
            entry.end_work
        );
        // The untouched blank encloses all incoming material. A cutter
        // whose axial column lies outside it cannot enter stock here.
        assert!(
            outside_blank(entry.end_work),
            "{line}: entry column intersects the blank"
        );
        profile["params"]["plunge"]["value"].as_f64().unwrap()
    };
    let feed = entry.feed_mm_min.unwrap();
    assert!(
        (feed - approach_feed).abs() <= 0.5,
        "{line}: F{feed} for {approach_feed}"
    );
    assert_eq!(entry.spindle_rpm, commanded_rpm, "{line}");
    if entry.arc.is_some() {
        assert_eq!(lead_in.feed_mm_min, Some(feed), "{}", block(lead_in.line));
    }

    let withdraw_at = at + 2 + wall_moves.len();
    let withdrawal = &decoded.segments[withdraw_at];
    let withdraw = block(withdrawal.line);
    assert_eq!(withdrawal.start_work, lead_out.end_work, "{withdraw}");
    assert!(
        withdrawal.end_work[2] > withdrawal.start_work[2],
        "{withdraw}"
    );
    assert!(
        clear(withdrawal.start_work) && clear(withdrawal.end_work),
        "{withdraw}: on the wall"
    );
    if let Some(arc) = &withdrawal.arc {
        assert_ne!(arc.plane, Plane::Xy, "{withdraw}");
        assert_eq!(withdrawal.feed_mm_min, lead_out.feed_mm_min, "{withdraw}");
    } else if axial(withdrawal.start_work, withdrawal.end_work) {
        assert!(withdrawal.spline.is_none(), "{withdraw}");
        if !radial_preparation {
            assert!(
                outside_blank(withdrawal.start_work),
                "{withdraw}: withdrawal column intersects the blank"
            );
        }
    } else {
        // At a reseamed corner the raised lead can lie in an oblique
        // vertical plane. LinuxCNC receives chords for that quarter arc.
        // Check the same plane, rise, radius and lead feed after decoding.
        let chords: Vec<_> = decoded.segments[withdraw_at..]
            .iter()
            .take_while(|motion| {
                motion.line <= end
                    && motion.is_feed()
                    && motion.arc.is_none()
                    && motion.end_work[2] > motion.start_work[2]
            })
            .collect();
        let [x0, y0, z0] = withdrawal.start_work;
        let [x1, y1, z1] = chords.last().expect("rising lead chords").end_work;
        let rise = z1 - z0;
        let run = (x1 - x0).hypot(y1 - y0);
        assert!(rise > 0.01 && (run - rise).abs() < 0.002, "{run} vs {rise}");
        let [ux, uy] = [(x1 - x0) / run, (y1 - y0) / run];
        let mut previous = withdrawal.start_work;
        let mut along = 0.0;
        for chord in &chords {
            let line = block(chord.line);
            assert_eq!(chord.start_work, previous, "{line}");
            let [x, y, z] = chord.end_work;
            let ahead = (x - x0) * ux + (y - y0) * uy;
            let cross = (x - x0) * uy - (y - y0) * ux;
            assert!(
                chord.spline.is_none() && ahead > along && cross.abs() < 0.002,
                "{line}"
            );
            assert!((ahead.hypot(z - z1) - rise).abs() < 0.002, "{line}");
            assert_eq!(chord.feed_mm_min, lead_out.feed_mm_min, "{line}");
            assert!(
                chord.feed_per_rev.is_none() && chord.inverse_time.is_none(),
                "{line}"
            );
            assert!(clear(chord.end_work), "{line}: on the wall");
            along = ahead;
            previous = chord.end_work;
        }
        eprintln!(
            "Acetal raised withdrawal: {} chords in an oblique vertical plane, rise {rise:.4} mm",
            chords.len()
        );
    }
    eprintln!(
        "Acetal off-wall motion: {line} from {:?} to {:?}; {withdraw} from {:?} to {:?}",
        entry.start_work, entry.end_work, withdrawal.start_work, withdrawal.end_work
    );
    // Most of the loop repeats no F word: its feed is the modal one.
    assert!(modal_finish_moves > 0, "{modal_finish_moves}");
    // The loop is entered and left on its leads, off the wall (#46, #162):
    // nothing comes straight down onto a point of the finishing pass or
    // lifts straight up from one.
    for segment in decoded
        .segments
        .iter()
        .filter(|segment| (start..=end).contains(&segment.line))
    {
        let [x0, y0, z0] = segment.start_work;
        let [x1, y1, z1] = segment.end_work;
        let vertical = (x1 - x0).abs() < 1e-6 && (y1 - y0).abs() < 1e-6 && (z1 - z0).abs() > 1e-6;
        let on_the_pass = finished
            .iter()
            .any(|[x, y]| (x - x1).abs() < 1e-6 && (y - y1).abs() < 1e-6);
        assert!(
            !(vertical && on_the_pass && z0.min(z1) < -depth + 1e-6),
            "a vertical move at X{x1} Y{y1} from Z{z0} to Z{z1} is on the finishing pass"
        );
    }

    let edited = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"feed":finish_feed / 100.0, "springPasses":1}}),
            rev(&plan),
        )
        .await;
    assert_eq!(edited["op"]["status"], "generated", "{}", edited["op"]);
    assert_eq!(edited["op"]["params"]["feed"]["value"], finish_feed / 100.0);
    assert_eq!(edited["op"]["params"]["springPasses"]["value"], 1);
    assert_no_rubbing(name, &edited["job"]);
}

#[test]
fn the_program_scan_refuses_dwells_dead_feeds_and_feed_moves_to_nowhere() {
    let fine = "G0 X0 Y0 Z5\nG1 X0 Y0 Z-1 F100\nG1 X5 Y0 Z-1 F100\nG64 P0.005 Q0\n\
                G81 X1 Y1 Z-3 R1 F50\nG80\nG1 X5 Y0 Z-1 F100\n";
    assert_program_never_dwells_or_feeds_nowhere("fine", fine);
    for bad in [
        "G4 P1",
        "G82 X1 Y1 Z-3 R1 F50",
        "G89 X1 Y1 Z-3 R1 F50",
        "G81 X1 Y1 Z-3 R1 P0.2 F50",
        "G83 X1 Y1 Z-3 R1 Q1 P0.2 F50",
        "G1 X6 Y0 Z-1 F0",
        "G1 X5 Y0 Z-1 F100",
    ] {
        let program = format!("{fine}{bad}\n");
        let scan = || assert_program_never_dwells_or_feeds_nowhere(bad, &program);
        assert!(std::panic::catch_unwind(scan).is_err(), "{bad}");
    }
}

/// The setup sheet's heights agree with the posted program, on a plate with
/// a facing pass, two drilling cycles and several tools.
#[tokio::test]
async fn a_drilled_plates_setup_sheet_heights_match_its_posted_moves() {
    let job = Job::upload_step("drilled-plate.step", DRILLED_PLATE).await;
    job.plan(1).await;
    let (setups, _) = check_sheet_heights("drilled plate", &job).await;
    assert_eq!(setups.len(), 1);
    assert_eq!(setups[0].sheet["wcs"], "G54");
    assert!(setups[0].facing_retract && setups[0].cycle_retract);
}

#[tokio::test]
async fn a_drilled_plates_playback_and_cycle_times_reconcile() {
    let job = Job::upload_step("drilled-plate.step", DRILLED_PLATE).await;
    let snapshot = job.plan(1).await;
    check_playback_times(&job, &snapshot).await;
}

#[tokio::test]
async fn a_cubes_setup_sheet_names_its_work_frame_and_planned_operations() {
    let job = Job::cube().await;
    let snapshot = job.plan(1).await;
    let snapshot = job
        .settings(json!({"coolant":"mist"}), rev(&snapshot))
        .await;
    let zeroed = job
        .edit(
            "PATCH",
            "/setups/top",
            json!({"wcs":"G55", "origin":{"x":"min","y":"min","z":"stockTop"}}),
            rev(&snapshot),
        )
        .await;
    let snapshot = job.plan(rev(&zeroed)).await;
    let face = ops(&snapshot)
        .find(|operation| operation["kind"] == "facing")
        .expect("planned facing operation");
    let id = face["id"].as_str().unwrap();
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"name":"Level stock"}),
            rev(&snapshot),
        )
        .await;
    let snapshot = job.plan(rev(&edit)).await;
    assert_eq!(snapshot["programEmpty"], false);
    let rendered = request(
        "GET",
        &job.path("/setup-sheet.txt"),
        "text/plain",
        Body::empty(),
        None,
    )
    .await;
    let sheet = String::from_utf8(response_bytes(rendered, StatusCode::OK).await).unwrap();
    for expected in [
        "Z0 = stock top, X0 Y0 = front-left corner of stock",
        "G55",
        // The 25.4 mm cube with 2 mm of stock on each side and 1 mm above and below.
        "29.4 x 29.4 x 27.4 mm",
        "Aluminum (6061)",
        "Mist (M7)",
        "Level stock",
    ] {
        assert!(sheet.contains(expected), "missing {expected}: {sheet}");
    }
    // Every posted move uses the work offset the sheet names.
    let (setups, _) = check_sheet_heights("cube in G55", &job).await;
    assert_eq!(setups.len(), 1);
    assert_eq!(setups[0].sheet["wcs"], "G55");
}

/// Holding tabs on the cube, held on a plate: what the server adds to the
/// planner's own tab tests. The cube's stock is 29.4 x 29.4 x 27.4 mm.
#[tokio::test]
async fn a_cube_on_a_plate_posts_four_holding_tabs_and_refuses_bad_ones() {
    const STOCK_BOTTOM: f64 = -27.4;
    let job = Job::cube().await;
    let initial = job.plan(1).await;
    let plan = job
        .settings(
            json!({"material":"acetal","coolant":"off","workholding":"plate",
                   "post":"linuxcnc","prefs":{"plasticFinish":true}}),
            rev(&initial),
        )
        .await;
    let profile = ops(&plan)
        .find(|op| op["name"] == "Mill outside profile")
        .expect("generated cube profile");
    assert_eq!(profile["status"], "generated", "{profile}");
    // Without tabs the profile stops above the stock bottom and leaves a web.
    let web_floor = profile["params"]["floorZ"]["value"].as_f64().unwrap();
    assert!(web_floor > STOCK_BOTTOM + 0.1, "{profile}");
    let id = profile["id"].as_str().unwrap();
    let route = format!("/ops/{id}");
    let update = job
        .edit(
            "PATCH",
            &route,
            json!({"params":{"holdingTabs":true}}),
            rev(&plan),
        )
        .await;
    let current = rev(&update);
    let plan = job.plan(current).await;
    let profile = op_by_id(&plan, id);
    assert_eq!(profile["status"], "generated", "{profile}");
    // With tabs it cuts through, and the tabs hold the part.
    assert_eq!(profile["params"]["floorZ"]["value"], STOCK_BOTTOM);
    assert_params(
        profile,
        &json!({"holdingTabs":true,"tabCount":4,"tabWidth":3,"tabHeight":1}),
    );

    job.verify(current).await;
    let posted = json_request(
        "POST",
        &job.path("/post"),
        json!({}),
        Some(current),
        StatusCode::OK,
    )
    .await;
    assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
    assert!(posted["files"][0]["url"].is_string(), "{posted}");
    assert!(
        posted["sections"]
            .as_array()
            .unwrap()
            .iter()
            .any(|section| section["op"] == id)
    );
    let sheet = request(
        "GET",
        &job.path(&format!(
            "/setup-sheet.txt?post={}",
            posted["postKey"].as_str().unwrap()
        )),
        "",
        Body::empty(),
        None,
    )
    .await;
    let sheet = String::from_utf8(response_bytes(sheet, StatusCode::OK).await).unwrap();
    assert!(
        sheet
            .lines()
            .any(|line| line.contains("Retention") && line.contains("4 tabs 3.0 x 1.0 mm")),
        "{sheet}"
    );

    // The path rides over each tab on a plateau one tab height above the
    // stock bottom. Seen from the 2 mm band of blank around the part, the
    // plateaus of every pass fall at four places.
    let paths = get(&job.path(&format!("/toolpaths?ops={}&rev={current}", profile["n"]))).await;
    let path = &paths["ops"][0];
    assert_eq!(path["id"], id);
    let segments = STANDARD.decode(path["segments"].as_str().unwrap()).unwrap();
    let band = |value: f32| f64::from(value).clamp(1.0, 28.4);
    let mut tabs: Vec<[f64; 2]> = Vec::new();
    let mut between: Vec<[f64; 2]> = Vec::new();
    for segment in segments.chunks_exact(24) {
        let [x0, y0, z0, x1, y1, z1] = std::array::from_fn(|i| {
            f32::from_le_bytes(segment[4 * i..4 * i + 4].try_into().unwrap())
        });
        let middle = [band((x0 + x1) / 2.0), band((y0 + y1) / 2.0)];
        let level = |z: f64| (f64::from(z0) - z).abs() < 1e-3 && (f64::from(z1) - z).abs() < 1e-3;
        let far = |points: &[[f64; 2]], limit: f64| {
            points
                .iter()
                .all(|point| (point[0] - middle[0]).hypot(point[1] - middle[1]) > limit)
        };
        if level(STOCK_BOTTOM + 1.0) && far(&tabs, 2.0) {
            tabs.push(middle);
        } else if level(STOCK_BOTTOM) && (x1 - x0).hypot(y1 - y0) > 4.0 {
            between.push(middle);
        }
    }
    assert_eq!(tabs.len(), 4, "{tabs:?}");
    between.retain(|point| {
        tabs.iter()
            .all(|tab| (tab[0] - point[0]).hypot(tab[1] - point[1]) > 6.0)
    });
    assert!(!between.is_empty());

    // The simulated stock keeps a bridge at each of them and is cut through
    // between them.
    let sim = get(&job.path(&format!("/sim?rev={current}&resolution=256"))).await;
    assert_eq!(sim["summary"]["collisions"], 0);
    assert_eq!(sim["summary"]["gougeMaxMm"], 0.0);
    let volume = &sim["volume"];
    let response = request(
        "GET",
        volume["url"].as_str().unwrap(),
        "",
        Body::empty(),
        None,
    )
    .await;
    let bytes = response_bytes(response, StatusCode::OK).await;
    let dims: [usize; 3] = serde_json::from_value(volume["dims"].clone()).unwrap();
    let min: [f64; 3] = serde_json::from_value(volume["min"].clone()).unwrap();
    let max: [f64; 3] = serde_json::from_value(volume["max"].clone()).unwrap();
    let removal = |point: [f64; 3]| {
        let [x, y, z] = std::array::from_fn(|axis| {
            let fraction = (point[axis] - min[axis]) / (max[axis] - min[axis]);
            assert!((0.0..1.0).contains(&fraction), "{point:?}");
            (fraction * dims[axis] as f64).floor() as usize
        });
        let offset = 2 * (x + dims[0] * (y + dims[1] * z));
        u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
    };
    let cut = |point| {
        assert!(
            (1..u16::MAX).contains(&removal(point)),
            "expected a cut at {point:?}; tabs {tabs:?}"
        );
    };
    for [x, y] in tabs.iter().copied() {
        assert_eq!(
            removal([x, y, STOCK_BOTTOM + 0.5]),
            u16::MAX,
            "missing tab near [{x}, {y}]; tabs {tabs:?}"
        );
        cut([x, y, STOCK_BOTTOM + 1.5]);
    }
    for [x, y] in between.iter().copied() {
        cut([x, y, STOCK_BOTTOM + 0.5]);
    }

    let update = job
        .edit(
            "PATCH",
            &route,
            json!({"params":{"floorZ":STOCK_BOTTOM + 1.0}}),
            current,
        )
        .await;
    let plan = job.plan(rev(&update)).await;
    let refusal = &op_by_id(&plan, id)["refusal"];
    assert_eq!(refusal["code"], "tab_setup", "{refusal}");
    assert!(
        refusal["detail"]
            .as_str()
            .unwrap()
            .contains("continuous web")
    );
    assert!(refusal["detail"].as_str().unwrap().contains("Z -27.400 mm"));

    // The first typed tab is on the part's edge; the second is at its middle.
    let update = job
        .edit(
            "PATCH",
            &route,
            json!({"reset":["floorZ","tabCount"],"params":{"tabPlacement":"typed","tabPositions":[[14.7,27.4],[14.7,14.7]]}}),
            rev(&plan),
        )
        .await;
    let plan = job.plan(rev(&update)).await;
    let refusal = &op_by_id(&plan, id)["refusal"];
    assert_eq!(refusal["code"], "tab_placement", "{refusal}");
    assert!(refusal["detail"].as_str().unwrap().contains("Tab 2"));
    assert!(refusal["detail"].as_str().unwrap().contains("too far"));
    assert_eq!(
        refusal["at"],
        json!({"frame":"setup","xyz":[14.7,14.7,STOCK_BOTTOM]})
    );
}

/// Flat finishing as posted, on a plate with one closed pocket: the top face
/// in one-way rows and the pocket floor zig-zag. One-way rows on the closed
/// floor have no opening to enter from, so each is entered by a straight
/// drop beside the pocket's wall.
#[tokio::test]
async fn a_pocket_plates_flats_post_one_way_on_top_and_zigzag_on_the_floor() {
    let job = Job::upload_step("pocket.step", POCKET_PLATE).await;
    let original = job.plan(1).await;
    let top = ops(&original)
        .find(|op| op["name"] == "Finish top face Z-1")
        .unwrap();
    let edit = job
        .edit(
            "PATCH",
            &format!("/ops/{}", top["id"].as_str().unwrap()),
            json!({"params":{"pattern":"parallel"}}),
            rev(&original),
        )
        .await;
    let plan = job.plan(rev(&edit)).await;
    let operation = |name| ops(&plan).find(|op| op["name"] == name).unwrap();
    let top_finish = operation("Finish top face Z-1");
    let floor_finish = operation("Finish floor Z-5");
    assert_eq!(top_finish["status"], "generated", "{top_finish}");
    assert_eq!(floor_finish["status"], "generated", "{floor_finish}");
    assert_eq!(top_finish["params"]["pattern"]["value"], "parallel");
    assert_eq!(floor_finish["params"]["pattern"]["value"], "zigzag");
    assert!(top_finish["params"].get("linking").is_none());
    assert!(floor_finish["params"].get("linking").is_none());

    let post = async |revision| {
        let posted = json_request(
            "POST",
            &job.path("/post"),
            json!({}),
            Some(revision),
            StatusCode::OK,
        )
        .await;
        assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
        let url = posted["files"][0]["url"].as_str().unwrap();
        let bytes = response_bytes(
            request("GET", url, "", Body::empty(), None).await,
            StatusCode::OK,
        )
        .await;
        let program = interpret(
            std::str::from_utf8(&bytes).unwrap(),
            &MachineConfig::default(),
        );
        (posted, program)
    };
    let (posted, program) = post(rev(&plan)).await;
    let feed_moves = |op: &Value| posted_feed_moves(&posted, &program, op["id"].as_str().unwrap());
    const TOL: f64 = 0.005;
    assert_posted_flat_rows(feed_moves(top_finish), -1.0, TOL, true);
    assert_posted_flat_rows(feed_moves(floor_finish), -5.0, TOL, false);

    let id = floor_finish["id"].as_str().unwrap();
    let update = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params":{"pattern":"parallel"}}),
            rev(&plan),
        )
        .await;
    let explicit = job.plan(rev(&update)).await;
    let floor = op_by_id(&explicit, id);
    assert_params(floor, &json!({"pattern":"parallel"}));
    // A closed pocket has no opening to enter a one-way row from. The rows
    // were refused for that until the tool could drop beside the wall.
    assert_eq!(floor["status"], "generated", "{floor}");
    let (posted, program) = post(rev(&explicit)).await;
    assert_posted_flat_rows(posted_feed_moves(&posted, &program, id), -5.0, TOL, true);
}

/// The mixed-slope dish gets Adaptive roughing and posts its cavity cuts
/// below the top land with no gouge, collision or rapid into stock.
#[tokio::test]
async fn a_dishs_default_job_roughs_the_cavity_without_a_surface_finish() {
    let job = Job::upload_step("dish.step", DISH).await;
    let plan = job.plan(1).await;
    let top = &plan["setups"][0];
    let kind = |kind| {
        let mut found = top["ops"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|op| op["kind"] == kind);
        let op = found
            .next()
            .unwrap_or_else(|| panic!("no {kind}: {}", top["ops"]));
        assert!(found.next().is_none(), "{kind}: {}", top["ops"]);
        assert_eq!(op["status"], "generated", "{op}");
        op
    };
    let rough = kind("adaptive");
    assert!(
        top["ops"].as_array().unwrap().iter().all(|op| !matches!(
            op["kind"].as_str(),
            Some("steepShallow" | "scallop" | "parallel" | "waterline" | "restRough")
        )),
        "{}",
        top["ops"]
    );

    let report = job.verify(rev(&plan)).await;
    let dangers: Vec<_> = report["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| {
            matches!(
                problem["kind"].as_str(),
                Some("gouge" | "collision" | "rapid_into_stock")
            )
        })
        .collect();
    assert!(dangers.is_empty(), "{dangers:?}");

    let posted = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    assert_eq!(posted["checks"][0]["status"], "pass", "{posted}");
    let url = posted["files"][0]["url"].as_str().unwrap();
    let bytes = response_bytes(
        request("GET", url, "", Body::empty(), None).await,
        StatusCode::OK,
    )
    .await;
    let program = interpret(
        std::str::from_utf8(&bytes).unwrap(),
        &MachineConfig::default(),
    );
    // The blank stands 1 mm over the plate, so the land is at Z-1: the
    // 30 mm square less the dish's rim, of radius² 12² - 7.5² = 87.75.
    const TOL: f64 = 0.005;
    let land = land_at(DISH, top, -1.0, TOL);
    let area = 30.0 * 30.0 - std::f64::consts::PI * 87.75;
    assert!((land.area() - area).abs() < 0.01 * area, "{}", land.area());
    let feeds = posted_feed_moves(&posted, &program, rough["id"].as_str().unwrap());
    let below = distance_fed_below_a_land(feeds, &land, -1.0, TOL);
    assert!(below > 0.0, "{below} mm");
}

#[tokio::test]
async fn a_picked_peck_drill_shows_its_depth_and_posts_g83() {
    let job = Job::upload_step("drilled-plate.step", DRILLED_PLATE).await;
    let initial = job.planned(1).await;
    let drill = ops(&initial).find(|op| op["holeCycle"] == "drill").unwrap();
    let setup = initial["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| {
            setup["ops"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["id"] == drill["id"])
        })
        .unwrap();
    let disabled = job
        .edit(
            "PATCH",
            &format!("/ops/{}", drill["id"].as_str().unwrap()),
            json!({"enabled":false}),
            rev(&initial),
        )
        .await;
    let added = job
        .edit(
            "POST",
            "/ops",
            json!({
                "kind":"peck","setup":setup["id"],"targets":{"features":drill["resolvedTargets"]["features"]},"toolId":drill["toolId"],
            }),
            rev(&disabled),
        )
        .await;
    let op = &added["op"];
    assert_eq!(op["status"], "generated", "{op}");
    assert_eq!(op["params"]["cycle"]["value"], "G83", "{op}");
    assert!(
        op["params"]["peck"]["value"]
            .as_f64()
            .is_some_and(|peck| peck > 0.0),
        "{op}"
    );
    let tail = format!("/ops/{}", op["id"].as_str().unwrap());
    let edited = job
        .edit("PATCH", &tail, json!({"params":{"peck":1.25}}), rev(&added))
        .await;
    let op = &edited["op"];
    assert_eq!(op["params"]["peck"]["value"], 1.25, "{op}");
    job.plan(rev(&edited)).await;
    let posted = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    let section = posted["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["op"] == op["id"])
        .expect("the peck drill is in the posted program");
    let file = posted["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == section["file"])
        .unwrap();
    let bytes = response_bytes(
        request(
            "GET",
            file["url"].as_str().unwrap(),
            "",
            Body::empty(),
            None,
        )
        .await,
        StatusCode::OK,
    )
    .await;
    let text = std::str::from_utf8(&bytes).unwrap();
    let first = section["startLine"].as_u64().unwrap() as usize;
    let last = section["endLine"].as_u64().unwrap() as usize;
    assert!(
        text.lines()
            .enumerate()
            .any(|(index, line)| (first..=last).contains(&(index + 1))
                && line.contains("G83 ")
                && line.contains("Q1.25")),
        "{text}"
    );
}
