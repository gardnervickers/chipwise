mod common;

use camlib::motion::{Curve, MoveKind};
use chipwise_cam::{Job, OperationTargets, Planned, Planner, analyse_step, plan};
use chipwise_gcode::contract::{Limits, MachineConfig, Severity, Tolerances};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::{fs, path::Path, process::Command};
use uuid::Uuid;

const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");
const MANIFOLD: &[u8] = include_bytes!("../../../cam/samples/manifold.step");
const MOLD: &[u8] = include_bytes!("../../../cam/samples/mold.step");

fn operation<'a>(planned: &'a Planned, kind: &str, setup: &str) -> &'a chipwise_cam::Operation {
    planned
        .job
        .operations
        .iter()
        .find(|operation| operation.kind == kind && operation.setup == setup)
        .unwrap_or_else(|| panic!("missing {setup} {kind}: {:?}", planned.operation_outcomes))
}

fn generated<'a>(planned: &'a Planned, kind: &str, setup: &str) -> &'a chipwise_cam::Operation {
    let operation = operation(planned, kind, setup);
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|o| o["id"] == operation.id)
        .unwrap();
    assert_eq!(outcome["status"], "generated", "{outcome}");
    operation
}

fn posted(planned: &Planned, part: &str, challenges: &[&str]) -> Vec<String> {
    assert!(
        planned.export.eligible,
        "{:?}",
        planned.export.blocking_reasons
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let post = chipwise_post::lookup("linuxcnc").unwrap();
    let mut programs = Vec::new();
    for setup in &planned.programs {
        let output = post
            .post(&setup.program, &planned.effective_post_options)
            .unwrap();
        let machine = MachineConfig {
            work_offsets: [(setup.work_offset.clone(), [0.; 3])].into(),
            initial_machine_xyz: setup.program.initial_position_mm,
            ..Default::default()
        };
        let limits = Limits {
            rpm_min: Some(setup.program.machine.min_spindle_rpm),
            rpm_max: Some(setup.program.machine.max_spindle_rpm),
            max_feed_mm_min: Some(setup.program.machine.max_feed_mm_min),
            ..Default::default()
        };
        let report = chipwise_gcode::verify(
            &output.text,
            &machine,
            &limits,
            None,
            &Tolerances::default(),
        );
        assert!(
            report.program.program_ended,
            "{:?}",
            report.program.diagnostics
        );
        assert!(!report.program.segments.is_empty());
        assert!(
            !report
                .program
                .diagnostics
                .iter()
                .chain(report.findings.iter().flatten())
                .any(|issue| issue.severity == Severity::Error),
            "{:?} {:?}",
            report.program.diagnostics,
            report.findings
        );

        let file = std::env::temp_dir().join(format!("chipwise-{part}-{}.ngc", Uuid::new_v4()));
        fs::write(&file, &output.text).unwrap();
        let stock = &planned.plan["setups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|document| document["id"] == setup.setup)
            .unwrap()["stock"];
        let stock = ["min", "max"]
            .into_iter()
            .flat_map(|key| stock[key].as_array().unwrap())
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let verdicts: Vec<_> = challenges
            .iter()
            .map(|challenge| {
                Command::new("python3")
                    .arg(root.join("cam/acceptance/check_ngc.py"))
                    .arg(&file)
                    .args([
                        "--part",
                        part,
                        "--challenge",
                        challenge,
                        &format!("--stock={stock}"),
                    ])
                    .output()
                    .unwrap()
            })
            .collect();
        fs::remove_file(&file).unwrap();
        for (challenge, result) in challenges.iter().zip(verdicts) {
            assert!(
                matches!(result.status.code(), Some(0 | 2)),
                "{part}/{challenge}\n{}\n{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
        }
        programs.push(output.text);
    }
    assert!(!programs.is_empty());
    programs
}

#[test]
fn bracket_finish_patterns_tabs_chamfers_and_adaptive_post() {
    let part = analyse_step(BRACKET).unwrap();
    let mut initial = Job::default();
    initial.workholding = Some(chipwise_cam::Workholding::Plate);
    initial.stock = chipwise_cam::Stock::Offsets {
        min: [2., 2., 0.],
        max: [2., 2., 1.],
    };
    initial.prefs.auto_chamfer = true;
    let baseline = plan(&part, initial).unwrap();
    let auto: Vec<_> = baseline
        .job
        .operations
        .iter()
        .filter(|op| {
            op.params
                .get("auto_chamfer")
                .is_some_and(|tag| tag["source"] == "job")
        })
        .collect();
    assert_eq!(auto.len(), 1);
    let auto_id = auto[0].id.clone();
    let region_tools = auto[0]
        .regions
        .iter()
        .map(|region| {
            assert_eq!(region.status, "generated", "{region:?}");
            assert!(region.feed_mm_min.is_some_and(|feed| feed > 0.));
            assert!(region.plunge_mm_min.is_some_and(|feed| feed > 0.));
            assert!(!region.name.is_empty());
            region.tool.as_deref().unwrap()
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert!(region_tools.len() > 1);
    assert!(auto[0].calculated.as_ref().unwrap().get("tool").is_none());
    let hole_edge_labels = baseline.plan["setups"][0]["hole_edge_labels"]
        .as_object()
        .expect("setup-local hole edge labels");
    assert!(hole_edge_labels.values().any(|label| {
        label.as_str().is_some_and(|name| {
            name.starts_with("Hole Ø") && name.contains("counterbore floor edge @Z")
        })
    }));
    let job_json = serde_json::to_value(&baseline.job).unwrap();
    assert!(
        job_json["operations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|op| op["name"].as_str().is_some_and(|name| !name.is_empty()))
    );
    assert_eq!(
        serde_json::from_value::<Job>(job_json)
            .unwrap()
            .operations
            .len(),
        baseline.job.operations.len()
    );
    assert!(
        baseline.export.eligible,
        "{:?}",
        baseline.export.blocking_reasons
    );
    for kind in [
        "facing",
        "flat_finish",
        "wall_finish",
        "spot",
        "holes",
        "counterbore",
        "slot",
        "outside_profile",
        "edge_chamfer",
    ] {
        generated(&baseline, kind, "top");
    }
    let raster = operation(&baseline, "roughing", "top");
    assert_eq!(raster.status.as_deref(), Some("warning"));
    assert!(
        raster.reason.as_deref().is_some_and(|reason| {
            reason.contains("Skipped") && reason.contains("no clear plunge or checked ramp")
        }),
        "{:?}",
        raster.reason
    );
    assert!(
        baseline.programs[0]
            .posted
            .as_ref()
            .unwrap()
            .operation_lines
            .contains_key(&raster.id)
    );
    for operation in baseline
        .job
        .operations
        .iter()
        .filter(|operation| operation.setup == "top" && operation.kind == "flat_finish")
    {
        assert_eq!(operation.params["cut_direction"]["value"], "climb");
        assert_eq!(operation.params["linking"]["value"], "one-way");
        assert!(
            baseline.programs[0]
                .motions
                .iter()
                .any(|motion| { motion.operation == operation.id && motion.kind == MoveKind::Cut })
        );
    }
    assert_eq!(
        generated(&baseline, "tap", "top").params["tap_mode"]["value"],
        "floating_holder"
    );
    assert!(
        operation(&baseline, "tap", "top")
            .name
            .starts_with("Tap M5")
    );
    let floating_programs = posted(&baseline, "bracket", &[]);
    assert!(floating_programs[0].contains("G84 "));
    assert!(!floating_programs[0].contains("G33.1 "));
    let flat = operation(&baseline, "flat_finish", "top").id.clone();
    let flat_tool = operation(&baseline, "flat_finish", "top").params["tool"].clone();
    let wall = operation(&baseline, "wall_finish", "top").id.clone();
    let profile = operation(&baseline, "outside_profile", "top").id.clone();
    let winding = |planned: &Planned| {
        let mut areas = BTreeMap::new();
        for motion in &planned.programs[0].motions {
            let (start, end) = (motion.curve.start(), motion.curve.end());
            if motion.operation == wall
                && motion.kind == MoveKind::Cut
                && (start[2] - end[2]).abs() < 1e-6
            {
                let z = (end[2] * 1000.).round() as i64;
                *areas.entry(z).or_insert(0.) += start[0] * end[1] - start[1] * end[0];
            }
        }
        areas
            .into_values()
            .filter(|area: &f64| area.abs() > 1.)
            .collect::<Vec<_>>()
    };
    let climb_winding = winding(&baseline);
    assert!(!climb_winding.is_empty());
    let roughing_id = operation(&baseline, "roughing", "top").id.clone();
    let mut job = baseline.job;
    job.machine_overrides.rigid_tap = Some(true);
    job.prefs.auto_chamfer = false;
    job.prefs.pocket_roughing = Some("adaptive".into());
    job.prefs.max_engagement_pct = Some(10.);
    // Add a user-authored multi-level deburr operation with a persistent ID.
    let deburr = job
        .add_operation(
            "edge_chamfer",
            "top",
            serde_json::from_value(json!({"filter":["allOuterTopEdges","allHoleEdges"]})).unwrap(),
            None,
            serde_json::from_value(json!({"width_mm":0.5,"angle_deg":45})).unwrap(),
        )
        .unwrap();
    let duplicate = job.duplicate_operation(&deburr).unwrap();
    for operation in &mut job.operations {
        if operation.id == flat {
            operation.overrides.extend(serde_json::from_value::<serde_json::Map<_, _>>(json!({
                "pattern":"parallel", "pass_angle_deg":0., "linking":"one-way", "surface_finish_ra":0.8,
            })).unwrap());
        }
        if operation.id == profile {
            operation.overrides.insert(
                "tabs".into(),
                json!({"count":4,"width":3,"height":1,"placement":"auto"}),
            );
        }
        if operation.id == wall {
            operation
                .overrides
                .insert("cut_direction".into(), json!("conventional"));
            operation.overrides.insert("stepdown_mm".into(), json!(1.));
        }
        if operation.id == duplicate {
            operation.enabled = false;
        }
    }
    let mut order = job
        .operations
        .iter()
        .filter(|op| op.setup == "top")
        .map(|op| op.id.clone())
        .collect::<Vec<_>>();
    let deburr_index = order.iter().position(|id| *id == deburr).unwrap();
    let duplicate_index = order.iter().position(|id| *id == duplicate).unwrap();
    order.swap(deburr_index, duplicate_index);
    job.reorder_operations("top", &order).unwrap();
    order.retain(|id| *id != auto_id);
    let variant = plan(
        &part,
        serde_json::from_value(serde_json::to_value(job).unwrap()).unwrap(),
    )
    .unwrap();
    assert_eq!(
        variant
            .job
            .operations
            .iter()
            .filter(|op| op.setup == "top")
            .map(|op| op.id.clone())
            .collect::<Vec<_>>(),
        order
    );
    let roughing = operation(&variant, "roughing", "top");
    assert_eq!(roughing.id, roughing_id);
    assert!(
        matches!(roughing.status.as_deref(), Some("generated" | "warning")),
        "{:?}",
        roughing.reason
    );
    if roughing.status.as_deref() == Some("warning") {
        assert!(roughing.reason.as_deref().is_some_and(|reason| {
            reason.contains("Skipped") && reason.contains("no clear plunge or checked ramp")
        }));
    }
    assert!(
        variant.programs[0]
            .motions
            .iter()
            .any(|motion| motion.operation == roughing_id && motion.kind == MoveKind::Cut)
    );
    assert!(
        variant.programs[0]
            .posted
            .as_ref()
            .unwrap()
            .operation_lines
            .contains_key(&roughing_id)
    );
    assert_eq!(
        roughing.params["strategy"],
        json!({"value":"adaptive","source":"job","valid":true})
    );
    assert_eq!(roughing.params["max_engagement_pct"]["value"], 10.);
    assert_eq!(roughing.params["bottom_allowance_mm"]["value"], 0.2);
    let flat_op = generated(&variant, "flat_finish", "top");
    assert_eq!(flat_op.id, flat);
    assert_eq!(flat_op.params["stepover_mm"]["source"], "calc");
    assert_eq!(flat_op.params["surface_finish_ra"]["value"], 0.8);
    let stepover = flat_op.params["stepover_mm"]["value"].as_f64().unwrap();
    let finish = &flat_op.calculated.as_ref().unwrap()["surface_finish"];
    assert!(finish["stepover_mm"].is_null());
    assert_eq!(finish["limited_by"], "feed_marks");
    assert_eq!(flat_op.params["tool"], flat_tool);
    assert!(
        finish["tool_selection"]
            .as_str()
            .unwrap()
            .starts_with("Kept ")
    );
    assert!(stepover > 0.);
    assert_eq!(flat_op.params["cut_direction"]["value"], "climb");
    let conventional_winding = winding(&variant);
    assert!(conventional_winding.len() > 1, "{conventional_winding:?}");
    assert!(
        conventional_winding
            .iter()
            .all(|value| { value.signum() == -climb_winding[0].signum() }),
        "climb: {climb_winding:?} / conventional: {conventional_winding:?}"
    );
    let rows: Vec<_> = variant.programs[0]
        .motions
        .iter()
        .filter(|motion| motion.operation == flat && motion.kind == MoveKind::Cut)
        .filter_map(|motion| match motion.curve {
            Curve::Line { start, end } if (end[0] - start[0]).abs() > 0.01 => Some((start, end)),
            _ => None,
        })
        .collect();
    assert!(rows.len() > 1);
    assert!(
        rows.iter()
            .all(|(start, end)| end[0] > start[0] && (end[1] - start[1]).abs() < 1e-6)
    );
    assert_eq!(
        generated(&variant, "outside_profile", "top").params["tabs"]["value"]["count"],
        4
    );
    let cut_profiles: Vec<_> = variant.programs[0]
        .motions
        .iter()
        .filter(|move_| move_.operation == profile && move_.kind == MoveKind::Cut)
        .collect();
    let floor = cut_profiles
        .iter()
        .map(|move_| move_.curve.end()[2])
        .fold(f64::INFINITY, f64::min);
    let blank_bottom = variant.plan["setups"][0]["stock"]["min"][2]
        .as_f64()
        .unwrap();
    assert!((floor - blank_bottom).abs() < 1e-5);
    assert!(
        cut_profiles
            .iter()
            .any(|move_| (move_.curve.end()[2] - blank_bottom - 1.).abs() < 1e-5)
    );
    assert!(
        variant
            .operation_outcomes
            .iter()
            .any(|op| op["id"] == deburr && op["status"] == "generated"),
        "{:?}",
        variant.export.blocking_reasons
    );
    let simulation = chipwise_cam::simulate(&variant);
    assert!(
        simulation["setups"][0]["leftover"]["authorized_chamfer_groups"]
            .as_u64()
            .is_some_and(|count| count > 0)
    );
    assert!(
        simulation["problems"]
            .as_array()
            .unwrap()
            .iter()
            .all(|issue| issue["kind"] != "gouge"),
        "{}",
        simulation["problems"]
    );
    assert!(
        variant
            .operation_outcomes
            .iter()
            .any(|op| op["id"] == duplicate && op["status"] == "disabled")
    );
    assert_eq!(
        generated(&variant, "tap", "top").params["tap_mode"]["value"],
        "rigid"
    );
    let programs = posted(
        &variant,
        "bracket",
        &[
            "finish-ra",
            "finish-pattern",
            "chamfers",
            "tabs",
            "adaptive",
        ],
    );
    assert!(programs.iter().any(|program| program.contains("G33.1")));
}

#[test]
fn picked_counterbore_floor_chamfer_is_checked_against_the_edge_break() {
    let part = analyse_step(BRACKET).unwrap();
    let baseline = plan(&part, Job::default()).unwrap();
    let (edge, name) = baseline.plan["setups"][0]["hole_edge_labels"]
        .as_object()
        .unwrap()
        .iter()
        .find_map(|(id, name)| {
            name.as_str()
                .filter(|name| name.contains("counterbore floor edge @Z"))
                .map(|name| (id, name))
        })
        .expect("counterbore floor lip");
    let z = name.rsplit_once('@').unwrap().1[1..]
        .parse::<f64>()
        .unwrap();
    let mut job = baseline.job;
    job.prefs.auto_chamfer = false;
    let id = job
        .add_operation(
            "edge_chamfer",
            "top",
            OperationTargets {
                edges: vec![edge.clone()],
                ..Default::default()
            },
            None,
            serde_json::from_value(json!({"width_mm":0.5,"angle_deg":45})).unwrap(),
        )
        .unwrap();
    let checked = plan(&part, job.clone()).unwrap();
    assert!(
        checked.programs[0].motions.iter().any(|motion| {
            motion.operation == id
                && motion.kind == MoveKind::Cut
                && matches!(motion.curve, Curve::Arc { .. })
                && (motion.curve.end()[2] - (z - 1.)).abs() < 1e-6
        }),
        "{:?}",
        checked.export.blocking_reasons
    );
    let verified = chipwise_cam::simulate(&checked);
    assert_eq!(
        verified["setups"][0]["leftover"]["authorized_chamfer_groups"],
        1
    );
    let gcode = posted(&checked, "bracket", &["chamfers"]);
    assert!(gcode[0].lines().any(|line| line == "T36"));
    assert!(gcode[0].contains("G43 H36"));

    // The large cutter may fit other rims but cannot clear this counterbore.
    job.operations
        .iter_mut()
        .find(|op| op.id == id)
        .unwrap()
        .overrides
        .insert("tool".into(), json!("cm10"));
    let refused = plan(&part, job).unwrap();
    let reason = refused
        .operation_outcomes
        .iter()
        .find(|op| op["id"] == id)
        .unwrap()["reason"]
        .as_str()
        .unwrap();
    assert!(
        reason.contains(&format!("Chamfer edge IDs {edge}")),
        "{reason}"
    );
    assert!(
        reason.contains("the shank does not fit the counterbore opening"),
        "{reason}"
    );
}

#[test]
fn manifold_pockets_islands_and_holes_post_on_both_sides() {
    let part = analyse_step(MANIFOLD).unwrap();
    let planned = plan(&part, common::with_manifold_cutter(Job::default())).unwrap();
    for kind in [
        "facing",
        "roughing",
        "flat_finish",
        "wall_finish",
        "spot",
        "holes",
    ] {
        generated(&planned, kind, "top");
    }
    for kind in ["roughing", "flat_finish", "wall_finish", "holes"] {
        generated(&planned, kind, "bottom");
    }
    let roughing = generated(&planned, "roughing", "top");
    let wall = roughing.params["thin_wall_mm"]["value"].as_f64().unwrap();
    assert!(wall > 0. && wall < 3.5);
    assert!(roughing.params["stepdown_mm"]["value"].as_f64().unwrap() <= 0.75 * wall);
    let programs = posted(&planned, "manifold", &["finish-ra"]);
    assert_eq!(programs.len(), 2);
    assert!(programs[0].contains("G84 "));
    assert!(!programs[0].contains("G33.1 "));
}

#[test]
fn mold_roughing_and_freeform_finish_post() {
    let part = analyse_step(MOLD).unwrap();
    assert!(
        part.analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .all(|feature| feature["family"] != "holes"),
        "the mold's spherical recess and drafted pocket are not drillable bores"
    );
    let mut planner = Planner::default();
    let planned = planner.plan_preview(&part, Job::default()).unwrap();
    for kind in [
        "facing",
        "roughing",
        "parallel_finish",
        "waterline_finish",
        "flat_finish",
        "outside_profile",
    ] {
        let op = operation(&planned, kind, "top");
        assert!(matches!(op.status.as_deref(), Some("generated" | "warning")), "{op:?}");
    }
    assert!(planned.job.operations.iter().all(|operation| !matches!(
        operation.kind.as_str(),
        "spot" | "holes" | "counterbore" | "tap" | "thread"
    )));

    let motions = &planned.programs[0].motions;
    for (kind, strategy, from, to) in [
        ("parallel_finish", "parallel", 0., 90.),
        ("waterline_finish", "waterline", 45., 90.),
    ] {
        let finish = operation(&planned, kind, "top");
        assert_eq!(finish.params["finish_strategy"]["value"], strategy);
        assert_eq!(finish.params["slope_from_deg"]["value"], from);
        assert_eq!(finish.params["slope_to_deg"]["value"], to);
        assert!(
            motions
                .iter()
                .any(|motion| { motion.operation == finish.id && motion.kind == MoveKind::Cut })
        );
    }

    let geometry = planned.plan["setups"][0]["operations"].as_array().unwrap();
    for pass in ["cross_finish", "ball_rest"] {
        let finish = geometry.iter().find(|op| op[pass] == true).expect(pass);
        assert!(
            motions
                .iter()
                .any(|motion| { motion.operation == finish["id"] && motion.kind == MoveKind::Cut })
        );
    }
    let flat_levels: Vec<_> = geometry
        .iter()
        .filter(|op| op["kind"] == "flat_finish")
        .map(|op| {
            let z = op["flat_levels"][0]["z"].as_f64().unwrap();
            assert!(
                motions.iter().any(|motion| {
                    motion.operation == op["id"]
                        && motion.kind == MoveKind::Cut
                        && (motion.curve.end()[2] - z).abs() < 1e-6
                }),
                "missing flat finish cuts at Z{z}"
            );
            z
        })
        .collect();
    // Stock-top zero puts the deck, dome cap, shoulder and pocket floor here.
    assert_eq!(flat_levels, [-1., -5., -11., -13.]);
    posted(&planned, "mold", &["finish-ra"]);

    let mut job = planned.job;
    for op in &mut job.operations {
        if matches!(op.kind.as_str(), "parallel_finish" | "waterline_finish") {
            op.enabled = false;
        }
    }
    for strategy in ["parallel", "waterline", "scallop"] {
        let mut job = job.clone();
        let id = job
            .add_operation(
                strategy,
                "top",
                OperationTargets::default(),
                None,
                Default::default(),
            )
            .unwrap();
        assert!(Uuid::parse_str(&id).is_ok());
        let planned = planner.plan_preview(&part, job).unwrap();
        let chosen = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == id)
            .unwrap();
        assert_eq!(chosen.params["finish_strategy"]["value"], strategy);
        assert_eq!(chosen.params["slope_from_deg"]["value"], 0.);
        assert_eq!(chosen.params["slope_to_deg"]["value"], 90.);
        assert!(
            planned.programs[0]
                .motions
                .iter()
                .any(|motion| { motion.operation == id && motion.kind == MoveKind::Cut })
        );
        posted(&planned, "mold", &["finish-ra"]);
    }
}

#[test]
fn mold_waterline_links_nearby_levels_at_cutting_depth() {
    let part = analyse_step(MOLD).unwrap();
    let planned = Planner::default().plan_preview(&part, Job::default()).unwrap();
    let finish = operation(&planned, "waterline_finish", "top");
    let setup = &planned.programs[0];
    let stock_top = planned.plan["setups"][0]["stock"]["max"][2]
        .as_f64()
        .unwrap();
    let mut cut_levels = 0;
    let mut linked_levels = 0;
    let mut local_entries = 0;
    let mut ramp_length = 0.;
    let mut ramp_time = 0.;
    let mut first_ramp_z = None;
    let mut lifted = false;
    let mut previous_cut_z = None;
    for motion in setup
        .motions
        .iter()
        .filter(|motion| motion.operation == finish.id)
    {
        let start = motion.curve.start();
        let end = motion.curve.end();
        match motion.kind {
            MoveKind::Cut => {
                if previous_cut_z != Some(end[2]) {
                    cut_levels += 1;
                    if previous_cut_z.is_some() && !lifted {
                        linked_levels += 1;
                    }
                }
                if first_ramp_z.is_some_and(|z| z < stock_top - 1.) {
                    local_entries += 1;
                }
                first_ramp_z = None;
                lifted = false;
                previous_cut_z = Some(end[2]);
            }
            MoveKind::EntryRamp if start[2] > end[2] => {
                first_ramp_z.get_or_insert(start[2]);
                let length = motion.curve.prepare(0.00001).unwrap().length_mm();
                ramp_length += length;
                ramp_time += length / motion.feed_mm_min.unwrap();
            }
            MoveKind::Rapid | MoveKind::Retract if end[2] > start[2] => lifted = true,
            _ => {}
        }
    }
    assert!(cut_levels > 3);
    assert!(
        linked_levels >= 2,
        "only {linked_levels} levels linked without retract"
    );
    assert!(
        local_entries > linked_levels,
        "only {local_entries} contours started their ramps near cutting depth"
    );
    // The original mold program traveled over 10,000 mm at ramp feed.
    // Check both the path and the time estimate from the generated moves.
    assert!(
        ramp_length < 7_500. && ramp_time < 25.,
        "{ramp_length:.0} mm of ramps at {ramp_time:.1} min"
    );
    posted(&planned, "mold", &["finish-ra"]);
}
