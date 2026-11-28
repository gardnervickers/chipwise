mod common;

use camlib::motion::{Curve, MoveKind};
use chipwise_cam::{Job, OperationTargets, Planned, Planner, analyse_step, plan, simulate};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

const MANIFOLD: &[u8] = include_bytes!("../../../cam/samples/manifold.step");
const MOLD: &[u8] = include_bytes!("../../../cam/samples/mold.step");

fn mold_job() -> Job {
    serde_json::from_value(json!({
        "machine_overrides":{"powerKw":0.8,"rpmMin":6000.,"rpmMax":24000.}
    }))
    .unwrap()
}

fn assert_acceptance(plan: &Planned, setup_id: &str, code: &str, part: &str, challenge: &str) -> String {
    let setup = plan.plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["id"] == setup_id)
        .unwrap();
    let stock = ["min", "max"]
        .into_iter()
        .flat_map(|bound| setup["stock"][bound].as_array().unwrap())
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let file = std::env::temp_dir().join(format!("chipwise-persona-{}.ngc", uuid::Uuid::new_v4()));
    fs::write(&file, code).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/acceptance/check_ngc.py");
    let checked = Command::new("python3")
        .arg(script)
        .arg(&file)
        .args(["--part", part, "--challenge", challenge, "--json"])
        .arg(format!("--stock={stock}"))
        .output();
    fs::remove_file(file).unwrap();
    let checked = checked.unwrap();
    let report = serde_json::from_slice::<Value>(&checked.stdout).unwrap_or(Value::Null);
    assert!(
        matches!(
            (checked.status.code(), report["verdict"].as_str()),
            (Some(0), Some("PASS")) | (Some(2), Some("MANUAL"))
        ),
        "{challenge}: {}\n{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    report["verdict"].as_str().unwrap().to_owned()
}

#[test]
fn mold_roughing_stepdown_edit_plans_and_posts() {
    let part = analyse_step(MOLD).unwrap();
    let mut planner = Planner::default();
    let initial = planner.plan_preview(&part, mold_job()).unwrap();
    let mut job = initial.job;
    let roughing = job
        .operations
        .iter_mut()
        .find(|op| op.kind == "roughing")
        .unwrap();
    let id = roughing.id.clone();
    roughing.overrides.insert("stepdown_mm".into(), json!(1.2));
    let edited = planner.plan_preview(&part, job).unwrap();
    let roughing = edited.job.operations.iter().find(|op| op.id == id).unwrap();
    assert_eq!(
        roughing.status.as_deref(),
        Some("generated"),
        "{:?}",
        roughing.reason
    );
    assert_eq!(roughing.params["stepdown"]["value"], 1.2);
    let program = edited
        .programs
        .iter()
        .find(|program| program.setup == roughing.setup)
        .unwrap();
    let linear_ramps: Vec<_> = program
        .motions
        .iter()
        .filter_map(|motion| {
            if motion.operation != id || motion.kind != MoveKind::Lead {
                return None;
            }
            let Curve::Line { start, end } = motion.curve else {
                return None;
            };
            let depth = start[2] - end[2];
            (depth > 1e-6).then_some(depth / (end[0] - start[0]).hypot(end[1] - start[1]))
        })
        .collect();
    assert!(!linear_ramps.is_empty());
    assert!(
        linear_ramps
            .iter()
            .all(|slope| *slope <= 3_f64.to_radians().tan() + 1e-9)
    );
    let report = simulate(&edited);
    assert_eq!(
        report["setups"][0]["postedVerification"]["passed"],
        true,
        "{}",
        report["export"],
    );
    let post = chipwise_post::lookup("linuxcnc").unwrap();
    let posted = post
        .post(&program.program, &edited.effective_post_options)
        .unwrap();
    assert!(posted.checks.verified_segments > 0);
    assert_acceptance(&edited, &program.setup, &posted.text, "mold", "low-hp");
}

#[test]
fn delrin_small_ball_rest_and_scallop_post_bounded_entries() {
    let part = analyse_step(MOLD).unwrap();
    let mut job = mold_job();
    job.material = "acetal".into();
    let tools = chipwise_cam::cutting::default_library();
    let mut ball = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == "bm3")
        .unwrap()
        .clone();
    ball["id"] = json!("delrin-ball-3");
    ball["flute_length"] = json!(15.);
    ball["stickout"] = json!(20.);
    job.tool_library.tools.push(ball);
    let geometry = chipwise_cam::plan::plan(&part.analysis, Some(&part.mesh), &Default::default())
        .unwrap();
    let setup = &geometry["setups"][0];
    let initial_ops = setup["operations"].as_array().unwrap();
    let cross = initial_ops
        .iter()
        .find(|op| op["cross_finish"] == true)
        .unwrap();
    let target = cross["blend_transitions"][0]["targets"].clone();
    let setup_id = setup["id"].as_str().unwrap();
    job.setups.push(
        serde_json::from_value(json!({"id":setup_id, "side":setup["side"]}))
            .unwrap(),
    );
    let scallop_id = job
        .add_operation(
            "scallop",
            setup_id,
            OperationTargets {
                faces: serde_json::from_value(target).unwrap(),
                ..Default::default()
            },
            None,
            json!({"tool":"delrin-ball-3"}).as_object().unwrap().clone(),
        )
        .unwrap();
    job.operations[0].order = Some(u32::MAX);
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let rest_id = planned.plan["setups"][0]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["ball_rest"] == true)
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let program = planned
        .programs
        .iter()
        .find(|program| program.setup == setup_id)
        .unwrap();
    let post = chipwise_post::lookup("linuxcnc").unwrap();
    let posted = post
        .post(&program.program, &planned.effective_post_options)
        .unwrap();
    assert!(posted.operation_lines[rest_id] < posted.operation_lines[&scallop_id]);
    let verdict = assert_acceptance(&planned, setup_id, &posted.text, "mold", "material-delrin");
    eprintln!("material-delrin acceptance: {verdict}");
    let report = simulate(&planned);
    assert!(
        report["problems"].as_array().unwrap().iter().all(|issue| {
            issue["op"] != rest_id && issue["op"] != scallop_id
                || !issue["what"]
                    .as_str()
                    .is_some_and(|code| code.starts_with("finish_ramp_"))
        }),
        "{}",
        report["problems"]
    );
    let decoded = chipwise_gcode::linuxcnc::interpret(&posted.text, &Default::default());
    let mut entry_ratios = Vec::new();
    for id in [rest_id, &scallop_id] {
        let op = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == id)
            .unwrap();
        let calculated = op.calculated.as_ref().unwrap();
        assert_eq!(calculated["tool"], "delrin-ball-3");
        assert_eq!(calculated["passes"], 1);
        assert_eq!(calculated["spring_passes"], 0);
        let planned_entry_feed = calculated["plunge_mm_min"].as_f64().unwrap();
        let begin = posted.operation_lines[id];
        let end = posted
            .operation_lines
            .values()
            .copied()
            .filter(|line| *line > begin)
            .min()
            .unwrap_or(usize::MAX);
        let feed_moves: Vec<_> = decoded
            .segments
            .iter()
            .filter(|seg| seg.line > begin && seg.line < end && seg.is_feed())
            .collect();
        assert!(
            program
                .motions
                .iter()
                .any(|motion| motion.operation == id && motion.kind == MoveKind::Cut),
            "{id}: {:?}",
            op.reason
        );
        let entry_moves = feed_moves
            .iter()
            .filter(|seg| {
                seg.feed_mm_min
                    .is_some_and(|rate| (rate - planned_entry_feed).abs() < 0.51)
            })
            .count();
        let ramps = program.motions.iter().filter(|motion| {
            motion.operation == id && motion.kind == MoveKind::EntryRamp
        }).count();
        eprintln!("{id}: {entry_moves}/{} feed blocks at plunge feed, {ramps} ramp strokes", feed_moves.len());
        entry_ratios.push((id, entry_moves, feed_moves.len()));
        for motion in program
            .motions
            .iter()
            .filter(|motion| motion.operation == id && motion.kind == MoveKind::EntryRamp)
        {
            let start = motion.curve.start();
            let end = motion.curve.end();
            let distance = (end[0] - start[0]).hypot(end[1] - start[1]);
            assert!(
                distance >= 3.
                    && (end[2] - start[2]).abs() <= distance * 3_f64.to_radians().tan() + 1e-8,
                "{motion:?}"
            );
        }
    }
    assert!(
        entry_ratios.iter().all(|&(_, entry, total)| entry * 10 < total),
        "entry block counts (operation, plunge, total): {entry_ratios:?}"
    );
}

#[test]
fn oversize_manifold_finishes_with_faced_stock_reach_and_corner_clearance() {
    let part = analyse_step(MANIFOLD).unwrap();
    let job = serde_json::from_value(json!({
        "stock":{"mode":"offset","sides":5.,"top":3.,"bottom":0.}
    }))
    .unwrap();
    let library = chipwise_cam::cutting::default_library();
    // This flute reaches the R3 pocket from the faced deck (22.2 mm)
    // but could not reach its floor from the original blank (25 mm).
    let planned = plan(&part, common::with_manifold_cutter(job)).unwrap();
    let stock = &planned.plan["setups"][1]["incoming_stock"];
    let thickness = stock["max"][2].as_f64().unwrap() - stock["min"][2].as_f64().unwrap();
    assert!((39.95..=40.25).contains(&thickness), "{stock}");
    assert!(
        planned.export.eligible,
        "{:?}",
        planned.export.blocking_reasons
    );
    let candidates: Vec<_> = planned.plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["operations"].as_array().unwrap())
        .filter(|op| op["kind"] == "wall_finish" && op["concave_corner_radius"] == 3.)
        .collect();
    assert!(!candidates.is_empty());
    for geometry in candidates {
        let op = planned
            .job
            .operations
            .iter()
            .find(|op| geometry["id"] == op.id)
            .unwrap();
        assert_eq!(op.status.as_deref(), Some("generated"), "{:?}", op.reason);
        let settings = op.calculated.as_ref().unwrap();
        let tool = library["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["id"] == settings["tool"])
            .unwrap();
        assert!(
            tool["diameter"].as_f64().is_some_and(|size| size <= 6.),
            "{settings:?}"
        );
        assert!(
            planned
                .programs
                .iter()
                .flat_map(|program| &program.motions)
                .any(|motion| {
                    motion.operation == op.id
                        && motion.kind == MoveKind::Cut
                        && (motion.curve.end()[2] - geometry["floor_z"].as_f64().unwrap()).abs()
                            < 1e-6
                })
        );
    }
    let top = &planned.programs[0];
    let posted = top.posted.as_ref().unwrap();
    assert!(posted.text.contains("T4\nM6") && posted.text.contains("G43 H4"));
    assert_acceptance(
        &planned,
        &top.setup,
        &posted.text,
        "manifold",
        "oversize-stock",
    );
}

#[test]
fn mold_blend_repair_uses_a_smaller_cutter_and_removes_stock_at_the_blend() {
    let part = analyse_step(MOLD).unwrap();
    let mut job = mold_job();
    let library = chipwise_cam::cutting::default_library();
    let mut cutter = library["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == "bm3")
        .unwrap()
        .clone();
    cutter["id"] = json!("long-ball-4");
    cutter["name"] = json!("4 mm long-reach ball end mill");
    cutter["number"] = json!(79);
    cutter["diameter"] = json!(4.);
    cutter["flute_length"] = json!(16.);
    cutter["stickout"] = json!(20.);
    job.tool_library.tools.push(cutter);

    let mut planner = Planner::default();
    let baseline = planner.plan_preview(&part, job).unwrap();
    let before = simulate(&baseline);
    let blend = before["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|problem| problem["fix"]["patch"]["toolId"] == "long-ball-4")
        .unwrap_or_else(|| panic!("no compatible blend repair in {before}"));
    assert_eq!(blend["blocksPost"], true);
    assert_eq!(blend["accepted"], false);
    assert_eq!(before["readiness"]["state"], "blocked");
    let patch = &blend["fix"]["patch"];
    let feature = &blend["feature"];
    let floor = patch["params"]["floorZ"].as_f64().unwrap();
    let region_bottom = |finding: &Value| {
        finding["xyz"][2].as_f64().unwrap() - finding["regionSize"][2].as_f64().unwrap() / 2.
    };
    assert!(floor <= region_bottom(blend));
    let mut job = baseline.job;
    let id = job
        .add_operation(
            patch["kind"].as_str().unwrap(),
            patch["setup"].as_str().unwrap(),
            serde_json::from_value(patch["targets"].clone()).unwrap(),
            patch["after"].as_str(),
            [
                ("tool".into(), patch["toolId"].clone()),
                ("floor_z_mm".into(), json!(floor)),
            ]
            .into_iter()
            .collect(),
        )
        .unwrap();
    let finished = planner.plan_preview(&part, job).unwrap();
    let repair = finished
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    assert_eq!(
        repair.status.as_deref(),
        Some("generated"),
        "{:?}",
        repair.reason
    );
    let mut participates = false;
    for setup in &finished.programs {
        if setup
            .motions
            .iter()
            .any(|motion| motion.operation == id && motion.kind == MoveKind::Cut)
        {
            let post = chipwise_post::lookup("linuxcnc").unwrap();
            let posted = post
                .post(&setup.program, &finished.effective_post_options)
                .unwrap();
            assert!(posted.text.contains("T79"));
            participates = setup.motions.iter().any(|motion| {
                motion.operation == id
                    && motion.kind == MoveKind::Cut
                    && motion.curve.end()[2] <= region_bottom(blend) + 0.1
            });
        }
    }
    assert!(
        participates,
        "repair never cut to Z {}",
        region_bottom(blend)
    );
    let after = simulate(&finished);
    let cells = |report: &Value| -> u64 {
        report["problems"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|finding| finding["feature"] == *feature)
            .filter_map(|finding| finding["residualCells"].as_u64())
            .sum()
    };
    assert!(
        cells(&after) < cells(&before),
        "blend residual cells {} -> {}",
        cells(&before),
        cells(&after)
    );
}

#[test]
fn mold_small_ball_finishes_a_single_blend_face() {
    let part = analyse_step(MOLD).unwrap();
    let mut job = mold_job();
    let library = chipwise_cam::cutting::default_library();
    let mut ball = library["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == "bm3")
        .unwrap()
        .clone();
    ball["id"] = json!("small-blend-ball");
    ball["number"] = json!(79);
    ball["flute_length"] = json!(15.);
    ball["stickout"] = json!(20.);
    job.tool_library.tools.push(ball);
    let mut planner = Planner::default();
    let baseline = planner.plan_preview(&part, job).unwrap();
    let setup = &baseline.plan["setups"][0];
    let cross = setup["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["cross_finish"] == true)
        .unwrap();
    let face = cross["blend_transitions"][0]["face"].as_u64().unwrap();
    let setup_id = setup["id"].as_str().unwrap();
    let mut job = baseline.job;
    let overrides = json!({"tool":"small-blend-ball"})
        .as_object()
        .unwrap()
        .clone();
    let targets = OperationTargets {
        faces: vec![face],
        ..Default::default()
    };
    let finish = job
        .add_operation(
            "parallel",
            setup_id,
            targets.clone(),
            None,
            overrides.clone(),
        )
        .unwrap();
    let pencil = job
        .add_operation("pencil", setup_id, targets, Some(&finish), overrides)
        .unwrap();
    let planned = planner.plan_preview(&part, job).unwrap();
    let op = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == finish)
        .unwrap();
    assert_eq!(op.targets.as_ref().unwrap().faces, vec![face]);
    assert!(
        matches!(op.status.as_deref(), Some("generated" | "warning")),
        "{:?}",
        op.reason
    );
    let pencil = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == pencil)
        .unwrap();
    assert_eq!(pencil.params["finish_strategy"]["value"], "pencil");
    if pencil.status.as_deref() == Some("skipped") {
        assert!(
            pencil
                .reason
                .as_deref()
                .is_some_and(|reason| reason.contains("no"))
        );
    }
    let program = planned
        .programs
        .iter()
        .find(|program| program.setup == setup_id)
        .unwrap();
    let posted = chipwise_post::lookup("linuxcnc")
        .unwrap()
        .post(&program.program, &planned.effective_post_options)
        .unwrap();
    assert!(posted.operation_lines.contains_key(&finish));
    assert!(posted.text.contains("T79"));
    assert!(
        program
            .motions
            .iter()
            .any(|motion| motion.operation == finish && motion.kind == MoveKind::Cut),
        "{:?}",
        op.reason
    );
}
