mod common;

use chipwise_cam::{
    Job, Planned, Planner, SetupFixture, Stock, UnderPart, Workholding, analyse_step, plan,
    simulate,
};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");
const MANIFOLD: &[u8] = include_bytes!("../../../cam/samples/manifold.step");

#[test]
fn job_workholding_defaults_to_visible_vise_and_explicit_modes_remove_its_limit() {
    let part = analyse_step(BRACKET).unwrap();
    let job = Job {
        setups: vec![Default::default()],
        stock: Stock::Offsets {
            min: [2., 2., 0.],
            max: [2., 2., 1.],
        },
        ..Job::default()
    };
    let checked = plan(&part, job).unwrap();
    assert_eq!(
        checked.plan["job_settings"]["workholding"],
        json!({"value":"vise","source":"auto"})
    );
    let setup = &checked.plan["setups"][0];
    assert_eq!(
        setup["workholding"],
        checked.plan["job_settings"]["workholding"]
    );
    assert_eq!(setup["vise"]["gripDepth"], 6.);
    assert_eq!(setup["vise"]["gripDepthSource"], "auto");
    assert_eq!(setup["fixtures"].as_array().unwrap().len(), 2);
    assert!(
        setup["fixtures"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["kind"] == "vise")
    );
    check_program(&checked, "bracket", "vise-low-grip");
    let warning = checked.readiness["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|issue| issue["kind"] == "workholding")
        .expect("readiness must explain why the outside profile stops above the bottom");
    let message = warning["message"].as_str().unwrap();
    assert!(message.contains("vise grips the bottom 6 mm"), "{message}");
    assert!(message.contains("part stays attached"), "{message}");
    assert!(
        message.contains("second setup") && message.contains("tabs"),
        "{message}"
    );
    let profile = checked
        .job
        .operations
        .iter()
        .find(|op| warning["op"] == op.id)
        .unwrap();
    assert_eq!(profile.kind, "outside_profile");
    assert!(
        checked.programs[0]
            .posted
            .as_ref()
            .unwrap()
            .operation_lines
            .contains_key(&profile.id)
    );

    let mut job = checked.job;
    job.fixtures = serde_json::from_value(json!({"vise":{"gripDepth":6.}})).unwrap();
    let mut planner = Planner::default();
    for (mode, value) in [
        (Workholding::None, "none"),
        (Workholding::Clamps, "clamps"),
        (Workholding::Plate, "plate"),
    ] {
        job.workholding = Some(mode);
        assert_eq!(serde_json::to_value(&job).unwrap()["workholding"], value);
        let changed = planner.plan_preview(&part, job.clone()).unwrap();
        let setup = &changed.plan["setups"][0];
        assert_eq!(setup["workholding"], json!({"value":value,"source":"job"}));
        assert!(setup["vise"].is_null() && setup["vise_lowest_side_z"].is_null());
        assert_eq!(setup["fixtures"], json!([]));
    }
}

#[test]
fn vise_defaults_limit_side_cutting_unless_grip_is_disabled() {
    for (name, sample, stock_top) in [("bracket", BRACKET, 1.), ("manifold", MANIFOLD, 0.5)] {
        let part = analyse_step(sample).unwrap();
        let mut job: Job = serde_json::from_value(json!({
            "stock":{"kind":"offsets","min":[2.,2.,0.],"max":[2.,2.,stock_top]},
            "setups":[{"id":"top","side":"top","fixture":"vise"}]
        }))
        .unwrap();
        if name == "manifold" {
            job = common::with_manifold_cutter(job);
        }
        let mut planner = Planner::default();
        let checked = planner.plan_preview(&part, job.clone()).unwrap();
        let setup = &checked.plan["setups"][0];
        let bottom = setup["stock"]["min"][2].as_f64().unwrap();
        let top = setup["stock"]["max"][2].as_f64().unwrap();
        let grip = f64::max(6., (top - bottom) * 0.15);
        let limit = bottom + grip + 1.;
        assert_eq!(
            setup["vise"],
            json!({"gripDepth":grip,"jawWidth":150.,"axis":"X","jawThickness":15.,"clearance":1.,
                "gripDepthSource":"auto"})
        );
        assert_eq!(setup["vise_lowest_side_z"]["value"], limit);
        let deepest_side_move = |planned: &Planned| {
            let setup = &planned.plan["setups"][0];
            let side_ops: Vec<_> = setup["operations"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|op| {
                    matches!(
                        op["kind"].as_str(),
                        Some("roughing" | "outside_profile" | "wall_finish" | "flat_finish")
                    )
                })
                .map(|op| op["id"].as_str().unwrap())
                .collect();
            planned.programs[0]
                .motions
                .iter()
                .filter(|motion| side_ops.contains(&motion.operation.as_str()))
                .flat_map(|motion| [motion.curve.start()[2], motion.curve.end()[2]])
                .reduce(f64::min)
                .expect("side-cutting motion")
        };
        assert!(deepest_side_move(&checked) >= limit, "{name}");
        assert!(
            checked
                .warnings
                .iter()
                .any(|note| note.contains("depth limited by vise"))
        );

        if name == "bracket" {
            let mut edited = checked.job.clone();
            edited.fixtures =
                serde_json::from_value(json!({"vise":{"gripDepth":grip,"clearance":2.5}})).unwrap();
            let rough = edited
                .operations
                .iter_mut()
                .find(|op| op.kind == "roughing")
                .unwrap();
            let rough_id = rough.id.clone();
            let floor = bottom + grip + 3.5;
            rough.overrides.insert("floor_z_mm".into(), json!(floor));
            let custom = planner.plan_preview(&part, edited).unwrap();
            assert_eq!(
                custom.plan["setups"][0]["vise_lowest_side_z"]["value"],
                bottom + grip + 2.5
            );
            let rough = custom
                .job
                .operations
                .iter()
                .find(|op| op.id == rough_id)
                .unwrap();
            assert_eq!(rough.params["floor_z_mm"]["source"], "override");
            assert_eq!(rough.params["floor_z_mm"]["value"], floor);
            let cuts: Vec<_> = custom
                .programs
                .iter()
                .flat_map(|program| &program.motions)
                .filter(|motion| {
                    motion.operation == rough_id && motion.kind == camlib::motion::MoveKind::Cut
                })
                .collect();
            assert!(!cuts.is_empty());
            assert!(
                cuts.iter()
                    .all(|motion| motion.curve.start()[2].min(motion.curve.end()[2]) >= floor)
            );
        }

        job.fixtures = serde_json::from_value(json!({"vise":{"gripDepth":0.}})).unwrap();
        let zero = planner.plan_preview(&part, job.clone()).unwrap();
        assert_eq!(zero.plan["setups"][0]["vise"]["gripDepth"], 0.);
        assert!(
            deepest_side_move(&zero) < limit,
            "{name}, explicit zero grip"
        );

        job.setups[0].fixture = Some(SetupFixture::Clamp);
        job.fixtures = serde_json::from_value(json!({"vise":{"gripDepth":6.}})).unwrap();
        let clamp = planner.plan_preview(&part, job).unwrap();
        assert!(clamp.plan["setups"][0]["vise"].is_null());
        assert!(deepest_side_move(&clamp) < limit, "{name}, clamp setup");
    }
}

fn check_program(planned: &Planned, part: &str, challenge: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let setup = &planned.plan["setups"][0];
    let program = planned.programs.first().expect("checked setup has motions");
    let posted = program.posted.as_ref().expect("setup was posted");
    let directory = std::env::temp_dir().join(format!("chipwise-e1-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&directory).unwrap();
    let path = directory.join(format!("{part}.ngc"));
    fs::write(&path, &posted.text).unwrap();
    let stock = ["min", "max"]
        .iter()
        .flat_map(|key| setup["stock"][key].as_array().unwrap())
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let output = Command::new("python3")
        .arg(root.join("cam/acceptance/check_ngc.py"))
        .arg(&path)
        .args([
            "--part",
            part,
            "--challenge",
            challenge,
            &format!("--stock={stock}"),
        ])
        .output()
        .unwrap();
    fs::remove_dir_all(directory).unwrap();
    let allowed = output.status.success() || challenge == "tabs" && output.status.code() == Some(2);
    assert!(
        allowed,
        "{part} {challenge}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Overall PASS") || challenge == "tabs" && stdout.contains("Overall MANUAL")
    );
}

#[test]
fn bracket_breakthrough_reports_depth_and_respects_a_modeled_parallel() {
    let part = analyse_step(BRACKET).unwrap();
    let job = Job {
        workholding: Some(Workholding::Plate),
        under_part: Some(UnderPart::Spoilboard),
        ..Job::default()
    };
    let baseline = plan(&part, job).unwrap();
    let setup = &baseline.plan["setups"][0];
    assert_eq!(
        setup["under_part"],
        json!({"value":"spoilboard","source":"job"})
    );
    let through = setup["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == "holes" && op["diameter"] == 9.)
        .unwrap();
    let id = through["id"].as_str().unwrap();
    let drill = baseline
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    assert_eq!(drill.params["drill_breakthrough_mm"]["value"], 0.5);
    let depth = drill.calculated.as_ref().unwrap()["breakthrough"]["below_part_mm"]
        .as_f64()
        .expect("through drills publish deepest depth below the part");
    let tip = drill.params["drill_tip_length_mm"]["value"]
        .as_f64()
        .unwrap();
    assert!((depth - tip - 0.5).abs() < 1e-6);
    assert!(
        baseline.readiness["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| {
                let text = note.as_str().unwrap();
                text.starts_with(id)
                    && text.contains("below the part bottom")
                    && text.contains("spoilboard")
            })
    );
    let posted = baseline.programs[0].posted.as_ref().unwrap();
    assert!(posted.operation_lines.contains_key(id));
    let center = through["centers"][0].clone();

    let mut job = baseline.job;
    job.setups[0].under_part = Some(UnderPart::Parallels);
    job.prefs.drill_breakthrough_mm = Some(0.75);
    job.fixtures = serde_json::from_value(json!({"items":[
        {"id":"support-a","name":"A","kind":"parallel","center":center,
            "size":[4.,4.],"height":4.,"appliesTo":[id]}
    ]}))
    .unwrap();
    let changed = plan(&part, job).unwrap();
    assert_eq!(
        changed.plan["setups"][0]["under_part"],
        json!({"value":"parallels","source":"setup"})
    );
    assert!(
        changed.readiness["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| {
                note.as_str()
                    .unwrap()
                    .contains("breakthrough lies over parallel A")
            })
    );
    let outcome = changed
        .operation_outcomes
        .iter()
        .find(|op| op["id"] == id)
        .unwrap();
    assert_eq!(outcome["skippedFeatures"][0]["center"], center);
    assert_eq!(outcome["skippedFeatures"].as_array().unwrap().len(), 1);
    assert!(
        changed.programs[0]
            .posted
            .as_ref()
            .unwrap()
            .operation_lines
            .contains_key(id)
    );
    let drill = changed
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    assert_eq!(drill.params["drill_breakthrough_mm"]["value"], 0.75);
    assert_eq!(drill.params["drill_breakthrough_mm"]["source"], "job");
    assert!(!changed.programs[0].motions.iter().any(|motion| {
        motion.operation == id
            && motion.kind == camlib::motion::MoveKind::Plunge
            && json!(&motion.curve.end()[..2]) == center
    }));
}

#[test]
fn bracket_plate_posts_straight_auto_tabs_and_a_snapped_fillet_tab() {
    let part = analyse_step(BRACKET).unwrap();
    let job = Job {
        workholding: Some(Workholding::Plate),
        stock: Stock::Offsets {
            min: [2., 2., 0.],
            max: [2., 2., 1.],
        },
        ..Job::default()
    };
    let initial = Planner::default().plan_preview(&part, job).unwrap();
    let geometry = initial.plan["setups"][0]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["kind"] == "outside_profile")
        .expect("profile geometry");
    let id = geometry["id"].as_str().unwrap();
    let vertices: Vec<[f64; 3]> = serde_json::from_value(geometry["outer"].clone()).unwrap();
    let strokes: Vec<_> = vertices
        .iter()
        .copied()
        .zip(vertices.iter().copied().cycle().skip(1))
        .collect();
    let with_tabs = |job: &mut Job, tabs: Value| {
        job.operations
            .iter_mut()
            .find(|op| op.id == id)
            .unwrap()
            .overrides
            .insert("tabs".into(), tabs);
    };
    let centers = |planned: &Planned| -> Vec<[f64; 2]> {
        let outcome = planned
            .operation_outcomes
            .iter()
            .find(|op| op["id"] == id)
            .unwrap();
        assert_eq!(outcome["status"], "generated", "{outcome}");
        serde_json::from_value(outcome["tabPreview"].clone()).unwrap()
    };
    let mut job = initial.job;
    with_tabs(
        &mut job,
        json!({"placement":"auto", "count":4, "width":3., "height":1.}),
    );
    let automatic = plan(&part, job).unwrap();
    assert!(
        automatic.export.eligible,
        "{:?}",
        automatic.export.blocking_reasons
    );
    check_program(&automatic, "bracket", "tabs");
    let previews = centers(&automatic);
    assert_eq!(previews.len(), 4);
    let library = chipwise_cam::effective_tool_library(&automatic.job).unwrap();
    let profile = automatic
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    let diameter = library["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == profile.params["tool"]["value"])
        .unwrap()["diameter"]
        .as_f64()
        .unwrap();
    let margin = 3. + diameter / 2.;
    for [x, y] in previews {
        assert!(
            strokes
                .iter()
                .copied()
                .any(|([ax, ay, bulge], [bx, by, _])| {
                    let dx = bx - ax;
                    let dy = by - ay;
                    let length = dx.hypot(dy);
                    let along = ((x - ax) * dx + (y - ay) * dy) / length;
                    let off = ((x - ax) * dy - (y - ay) * dx).abs() / length;
                    bulge == 0.
                        && off < 1e-5
                        && along >= margin - 1e-4
                        && along <= length - margin + 1e-4
                }),
            "({x}, {y}) is not a safe distance along a straight edge"
        );
    }
    let setup = &automatic.programs[0];
    let posted = setup.posted.as_ref().unwrap();
    let interpreter = chipwise_gcode::linuxcnc::interpret(
        &posted.text,
        &chipwise_gcode::contract::MachineConfig {
            work_offsets: [(setup.work_offset.clone(), [0.; 3])].into(),
            initial_machine_xyz: setup.program.initial_position_mm,
            ..Default::default()
        },
    );
    let start_line = posted.operation_lines[id];
    let end_line = posted
        .operation_lines
        .values()
        .copied()
        .filter(|line| *line > start_line)
        .min()
        .unwrap_or(usize::MAX);
    let blank_bottom = automatic.plan["setups"][0]["stock"]["min"][2]
        .as_f64()
        .unwrap();
    let near = |actual: f64, target: f64| (actual - target).abs() < 1e-4;
    let mut width = None;
    let mut plateaus = Vec::new();
    for segment in interpreter
        .segments
        .iter()
        .filter(|segment| (start_line..end_line).contains(&segment.line) && segment.is_feed())
    {
        let a = segment.start_work;
        let b = segment.end_work;
        if near(a[2], blank_bottom) && near(b[2], blank_bottom + 1.) && a[..2] == b[..2] {
            width = Some(0.);
        } else if near(a[2], blank_bottom + 1.) && near(b[2], blank_bottom + 1.) {
            if let Some(width) = &mut width {
                *width += (a[0] - b[0]).hypot(a[1] - b[1]);
            }
        } else if near(a[2], blank_bottom + 1.) && near(b[2], blank_bottom) && a[..2] == b[..2] {
            plateaus.extend(width.take());
        } else {
            width = None;
        }
    }
    assert_eq!(plateaus.len(), 4, "{plateaus:?}");
    // The centerline must stay raised for a cutter diameter plus the material tab width.
    assert!(
        plateaus
            .iter()
            .all(|length| (*length - diameter - 3.).abs() < 0.01),
        "{plateaus:?}"
    );

    let ([ax, ay, bulge], [bx, by, _]) = strokes
        .iter()
        .copied()
        .filter(|(a, _)| a[2].abs() > 1e-5)
        .max_by(|(a, b), (c, d)| {
            (b[0] - a[0])
                .hypot(b[1] - a[1])
                .total_cmp(&(d[0] - c[0]).hypot(d[1] - c[1]))
        })
        .expect("a bracket profile fillet");
    let dx = bx - ax;
    let dy = by - ay;
    let midpoint = [(ax + bx + bulge * dy) / 2., (ay + by - bulge * dx) / 2.];
    let outside = 2. * bulge.signum() / dx.hypot(dy);
    let typed = [midpoint[0] + outside * dy, midpoint[1] - outside * dx];
    let mut job = automatic.job;
    with_tabs(
        &mut job,
        json!({"placement":"typed", "positions":[typed], "width":3., "height":1.}),
    );
    let snapped = plan(&part, job).unwrap();
    assert!(
        snapped.export.eligible,
        "{:?}",
        snapped.export.blocking_reasons
    );
    let previews = centers(&snapped);
    assert_eq!(previews.len(), 1);
    assert!(
        (previews[0][0] - midpoint[0]).hypot(previews[0][1] - midpoint[1]) < 0.01,
        "expected {midpoint:?}, got {previews:?}"
    );
    assert!(
        snapped.programs[0]
            .posted
            .as_ref()
            .unwrap()
            .operation_lines
            .contains_key(id)
    );
}

fn check_workholding(sample: &[u8], name: &str, width: f64, challenge: &str, fixtures: Value) {
    let part = analyse_step(sample).unwrap();
    assert!((part.bbox.max[1] - part.bbox.min[1] - width).abs() < 0.01);
    let workholding = match challenge {
        "clamps" => "clamps",
        "vise-low-grip" => "vise",
        _ => "none",
    };
    let job: Job = serde_json::from_value(json!({
        "stock":{"kind":"offsets", "min":[2.,2.,0.], "max":[2.,2.,0.5]},
        "setups":[{"id":"top","side":"top","origin":{"xy":"center","z":"top"}}],
        "fixtures":fixtures, "workholding":workholding,
    }))
    .unwrap();
    let job = if name == "manifold" {
        common::with_manifold_cutter(job)
    } else {
        job
    };
    let planned = plan(&part, job).unwrap();
    assert!(
        planned.programs.len() == 1,
        "{:?}",
        planned.export.blocking_reasons
    );
    let verification = simulate(&planned);
    assert!(!verification["setups"][0]["leftover"].is_null());
    for issue in verification["problems"].as_array().unwrap() {
        assert!(
            issue["with"] != "posted G-code" || issue["severity"] != "error",
            "{issue}"
        );
    }
    assert_eq!(
        verification["setups"][0]["postedVerification"]["passed"],
        true
    );
    assert!(
        planned.export.eligible,
        "{:?}",
        planned.export.blocking_reasons
    );
    if name == "manifold" && challenge == "exclude-region" {
        let profile = planned
            .operation_outcomes
            .iter()
            .find(|outcome| outcome["kind"] == "outside_profile")
            .expect("outside profile disposition");
        assert_eq!(profile["status"], "generated");
        assert!(
            profile["reason"]
                .as_str()
                .unwrap()
                .contains("open profile segments")
        );
        assert!(planned.programs[0].motions.iter().any(|motion| {
            motion.operation == profile["id"].as_str().unwrap()
                && motion.kind == camlib::motion::MoveKind::Lead
        }));
        let drilling = planned
            .operation_outcomes
            .iter()
            .filter(|outcome| outcome["kind"] == "holes")
            .find(|outcome| outcome["skippedFeatures"].is_array())
            .expect("protected hole recorded");
        let skips = drilling["skippedFeatures"].as_array().unwrap();
        assert_eq!(skips.len(), 1);
        assert_eq!(skips[0]["center"], json!([-44., -29.]));
        assert!(skips[0]["feature"].is_string());
        assert_eq!(skips[0]["status"], "skipped");
        assert!(skips[0]["reason"].as_str().unwrap().contains("datum"));
        assert!(
            planned
                .warnings
                .iter()
                .any(|warning| warning.contains("skipped") && warning.contains("datum"))
        );
        assert_eq!(drilling["status"], "generated");
        let original = planned.plan["setups"][0]["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["id"] == drilling["id"])
            .unwrap();
        for center in original["centers"].as_array().unwrap() {
            let [x, y]: [f64; 2] = serde_json::from_value(center.clone()).unwrap();
            assert_eq!(
                planned.programs[0].motions.iter().any(|motion| {
                    motion.operation == drilling["id"].as_str().unwrap()
                        && motion.kind == camlib::motion::MoveKind::Plunge
                        && motion.curve.end()[..2] == [x, y]
                }),
                center != &skips[0]["center"],
                "drilling at {center}"
            );
        }
    }
    check_program(&planned, name, challenge);
    let operations = &planned.job.operations;
    match challenge {
        "clamps" => {
            assert!(operations.iter().any(|op| {
                op.calculated.as_ref().is_some_and(|calc| {
                    calc["fixtureParams"]["clearance_z_mm"]
                        == json!({"value":25.,"source":"auto","unit":"mm"})
                })
            }));
        }
        "vise-low-grip" => {
            assert!(
                planned
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("depth limited by vise"))
            );
        }
        _ => {}
    }
}

macro_rules! challenges {
    ($name:ident, $sample:expr, $width:expr, $clamps:ident, $vise:ident, $exclude:ident) => {
        #[test]
        fn $clamps() {
            let edge = $width / 2. + 2.;
            check_workholding($sample, stringify!($name), $width, "clamps", json!({"items":[
                {"id":"C1","kind":"clamp","center":[0.,-edge],"size":[25.,15.],"height":20.},
                {"id":"C2","kind":"clamp","center":[0.,edge],"size":[25.,15.],"height":20.},
            ]}));
        }

        #[test]
        fn $vise() {
            check_workholding($sample, stringify!($name), $width, "vise-low-grip", json!({
                "vise":{"gripDepth":6.,"jawWidth":150.,"axis":"X"}
            }));
        }

        #[test]
        fn $exclude() {
            check_workholding($sample, stringify!($name), $width, "exclude-region", json!({"items":[
                {"id":"datum","kind":"keepout","corner":"-X-Y","size":[20.,20.],"depth":"all"}
            ]}));
        }
    };
}

challenges!(
    bracket,
    BRACKET,
    80.,
    bracket_clamps,
    bracket_vise,
    bracket_keepout
);
challenges!(
    manifold,
    MANIFOLD,
    70.,
    manifold_clamps,
    manifold_vise,
    manifold_keepout
);

#[test]
fn facing_gouge_has_an_applicable_floor_fix() {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let baseline = plan(&part, Job::default()).unwrap();
    let mut job = baseline.job;
    let face = job
        .operations
        .iter_mut()
        .find(|op| op.kind == "facing")
        .unwrap();
    let floor = face.calculated.as_ref().unwrap()["floor_z_mm"]
        .as_f64()
        .unwrap();
    let id = face.id.clone();
    face.overrides
        .insert("floor_z_mm".into(), json!(floor - 2.));
    let plan_with_gouge = plan(&part, job).unwrap();
    assert!(!plan_with_gouge.export.eligible);
    let result = simulate(&plan_with_gouge);
    let gouge = result["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|problem| problem["kind"] == "gouge" && problem["op"] == id)
        .unwrap();
    assert_eq!(gouge["depth"], 2.);
    assert_eq!(gouge["fix"]["patch"]["op"], id);

    assert!(
        plan_with_gouge
            .accept_problem(gouge["id"].as_str().unwrap())
            .is_err()
    );
    let mut job = plan_with_gouge.job;
    let face = job.operations.iter_mut().find(|op| op.id == id).unwrap();
    face.overrides
        .extend(gouge["fix"]["patch"]["params"].as_object().unwrap().clone());
    let fixed = plan(&part, job).unwrap();
    assert!(fixed.export.eligible, "{:?}", fixed.export.blocking_reasons);
}
