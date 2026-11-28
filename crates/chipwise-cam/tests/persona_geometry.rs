mod common;

use camlib::motion::{Curve, MoveKind};
use chipwise_cam::{Job, Planned, Planner, analyse_step, plan, simulate};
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

fn assert_acceptance(plan: &Planned, setup_id: &str, code: &str, part: &str, challenge: &str) {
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
    assert_eq!(report["export"]["eligible"], true, "{}", report["export"]);
    let post = chipwise_post::lookup("linuxcnc").unwrap();
    let posted = post
        .post(&program.program, &edited.effective_post_options)
        .unwrap();
    assert!(posted.checks.verified_segments > 0);
    assert_acceptance(&edited, &program.setup, &posted.text, "mold", "low-hp");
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
