mod common;

use camlib::motion::{Curve, Event, MoveKind};
use chipwise_cam::{Job, Operation, Part, Planned, analyse_step, plan, simulate};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command, sync::OnceLock};
use uuid::Uuid;

const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");
const MANIFOLD: &[u8] = include_bytes!("../../../cam/samples/manifold.step");
const MOLD: &[u8] = include_bytes!("../../../cam/samples/mold.step");
const CAROUSEL: [&str; 5] = ["em10", "em6-2fl", "bm3", "drill5", "spot1"];

fn bracket() -> &'static Part {
    static PART: OnceLock<Part> = OnceLock::new();
    PART.get_or_init(|| analyse_step(BRACKET).unwrap())
}

fn baseline() -> &'static Planned {
    static BASELINE: OnceLock<Planned> = OnceLock::new();
    BASELINE.get_or_init(|| {
        plan(
            bracket(),
            serde_json::from_value(json!({"coolant":"flood"})).unwrap(),
        )
        .unwrap()
    })
}

fn configured(patch: Value, keep: impl Fn(&Operation) -> bool) -> Job {
    let mut job = serde_json::to_value(&baseline().job).unwrap();
    job.as_object_mut()
        .unwrap()
        .extend(patch.as_object().unwrap().clone());
    let mut job: Job = serde_json::from_value(job).unwrap();
    for op in &mut job.operations {
        op.enabled = keep(op);
    }
    job
}

fn operation<'a>(plan: &'a Planned, kind: &str) -> &'a Operation {
    plan.job
        .operations
        .iter()
        .find(|op| op.enabled && op.kind == kind)
        .unwrap_or_else(|| {
            panic!(
                "missing {kind} operation, outcomes {:?}",
                plan.operation_outcomes
            )
        })
}

fn geometry<'a>(plan: &'a Planned, op: &Operation) -> &'a Value {
    plan.plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["operations"].as_array().unwrap())
        .find(|geometry| geometry["id"] == op.id)
        .expect("enabled operation is in the geometry plan")
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("chipwise-e3-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn check_posted(planned: &Planned, part: &str, challenge: &str) -> String {
    assert!(
        planned.export.eligible,
        "{challenge}: {:?}",
        planned.export.blocking_reasons
    );
    assert!(
        !planned.programs.is_empty(),
        "{challenge} produced no checked setup"
    );
    let temp = Scratch::new();
    let script =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../cam/acceptance/check_ngc.py");
    let post = chipwise_post::lookup("linuxcnc").unwrap();
    let mut result = String::new();
    for setup in &planned.programs {
        let posted = post
            .post(&setup.program, &planned.effective_post_options)
            .unwrap();
        assert!(posted.checks.verified_segments > 0);
        let filename = temp.0.join(format!("{}.ngc", setup.setup));
        fs::write(&filename, &posted.text).unwrap();
        result.push_str(&posted.text);
        let frame = planned.plan["setups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == setup.setup)
            .unwrap();
        let stock = ["min", "max"]
            .into_iter()
            .flat_map(|side| frame["stock"][side].as_array().unwrap())
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let output = Command::new("python3")
            .arg(&script)
            .arg(filename)
            .args(["--part", part, "--challenge", challenge, "--json"])
            .arg(format!("--stock={stock}"))
            .output()
            .expect("python3 runs the CAM acceptance checker");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
        assert!(
            matches!(
                (output.status.code(), report["verdict"].as_str()),
                (Some(0), Some("PASS")) | (Some(2), Some("MANUAL"))
            ),
            "{challenge} checker failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        if challenge == "tool-limit" {
            assert_eq!(report["verdict"], "PASS", "{report}");
        }
        println!("{challenge}/{} {}", setup.setup, report["verdict"]);
    }
    result
}

#[test]
fn default_roughing_models_deflection_with_a_long_cutter() {
    let library = chipwise_cam::cutting::default_library();
    let mut tool = library["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == "em6")
        .unwrap()
        .clone();
    let roughing = json!({"kind":"roughing","top_z_mm":0,"floor_z_mm":-18,
        "clearing":{"kind":"raster","stepover_mm":3}});
    let calculate = |tool: &Value| {
        chipwise_cam::cutting::calculate("aluminum", "generic-mill", tool, &roughing).unwrap()
    };
    tool["stickout"] = json!(22.);
    let short = calculate(&tool);
    tool["stickout"] = json!(42.);
    let long = calculate(&tool);
    let hint = |field: &str| {
        long["explanations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|hint| {
                hint["field"] == field
                    && hint["source"] == "Chipwise peak-force and deflection model"
            })
            .unwrap()
    };
    assert!(hint("deflection_mm")["value"].as_f64().unwrap() > 0.);
    let peak = hint("peak_force_n")["value"].as_f64().unwrap();
    let limit = hint("max_peak_force_n")["value"].as_f64().unwrap();
    assert!(peak <= limit * (1. + 1e-8), "{long}");
    assert!(long["mrr_cm3_min"].as_f64().unwrap() < short["mrr_cm3_min"].as_f64().unwrap());
}

#[test]
fn titanium_recalculates_cutting_data_and_shortens_the_assembly() {
    let job = configured(json!({"material":"titanium","coolant":"flood"}), |op| {
        op.kind == "facing" || (op.kind == "holes" && geometry(baseline(), op)["diameter"] == 4.2)
    });
    let planned = plan(bracket(), job).unwrap();
    let facing = operation(&planned, "facing");
    assert_eq!(facing.params["feed"]["source"], "calc");
    assert_ne!(
        facing.params["feed"]["value"],
        operation(baseline(), "facing").params["feed"]["value"]
    );
    assert_eq!(facing.params["stickout"]["source"], "calc");
    for field in ["feed", "stickout"] {
        assert!(
            facing.params[field]["explanations"]
                .as_array()
                .is_some_and(|hints| !hints.is_empty()),
            "missing {field} explanations"
        );
    }
    let drilling = operation(&planned, "holes");
    let baseline_drilling = baseline()
        .job
        .operations
        .iter()
        .find(|op| op.id == drilling.id)
        .unwrap();
    assert_eq!(
        drilling.params["tool"]["value"],
        baseline_drilling.params["tool"]["value"]
    );
    assert_ne!(
        drilling.params["feed"]["value"],
        baseline_drilling.params["feed"]["value"]
    );
    let library = chipwise_cam::cutting::default_library();
    let catalog_tool = library["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == facing.params["tool"]["value"])
        .unwrap();
    assert!(
        facing.params["stickout"]["value"].as_f64().unwrap()
            < catalog_tool["stickout"].as_f64().unwrap()
    );
    assert_eq!(
        planned.plan["job_settings"]["coolant"]["recommended"],
        "flood"
    );
    let code = check_posted(&planned, "bracket", "material-ti");
    assert!(code.contains("(Material - titanium)\n(Planned coolant - flood)\n"));
    assert!(code.contains("\nM8\n"));
    let number = &catalog_tool["number"];
    let rpm = facing.params["rpm"]["value"].as_f64().unwrap();
    let feed = facing.params["feed"]["value"].as_f64().unwrap();
    let chip = facing.readouts["chipLoad"].as_f64().unwrap();
    let stickout = facing.params["stickout"]["value"].as_f64().unwrap();
    assert!(code.contains(&format!(
        "(Cut {} - T{number} {rpm:.4} rpm - feed {feed:.4} mm/min)",
        facing.name
    )));
    assert!(code.contains(&format!(
        "(Cut {} - T{number} modeled chipload {chip:.5} mm/tooth)",
        facing.name
    )));
    assert!(
        code.lines()
            .any(|line| line.starts_with(&format!("(T{number} D"))
                && line.ends_with(&format!(" - stickout {stickout} mm)")))
    );
    let drilling_label = drilling.name.replace(" × ", " ").replace('Ø', "D");
    assert!(code.lines().any(|line| line.contains(&drilling_label)
        && line.contains("modeled chipload")
        && line.ends_with(" mm/rev)")));
    assert!(!code.contains("contour clears"));
}

#[test]
fn titanium_finish_rates_depend_on_cutter_diameter() {
    let part = analyse_step(MANIFOLD).unwrap();
    let base = common::with_manifold_cutter(
        serde_json::from_value(json!({
            "workholding":"none","setups":[{"id":"top","side":"top"}],"coolant":"flood"
        }))
        .unwrap(),
    );
    let aluminum = plan(&part, base.clone()).unwrap();
    let mut titanium = base;
    titanium.material = "titanium".into();
    let titanium = plan(&part, titanium).unwrap();
    let library = chipwise_cam::cutting::default_library();
    let mut finish = Vec::new();
    let mut compared = 0;
    for op in &titanium.job.operations {
        let Some(previous) = aluminum
            .job
            .operations
            .iter()
            .find(|candidate| candidate.id == op.id)
        else {
            continue;
        };
        if op.status.as_deref() != Some("generated")
            || previous.status.as_deref() != Some("generated")
        {
            continue;
        }
        let variants = |operation: &Operation| {
            if operation.regions.is_empty() {
                vec![(
                    operation.id.clone(),
                    operation.params.clone(),
                    operation.readouts.clone(),
                )]
            } else {
                operation
                    .regions
                    .iter()
                    .filter(|region| region.status == "generated")
                    .map(|region| {
                        let params = json!({
                            "rpm":region.params["spindle_rpm"],
                            "feed":region.params["feed_mm_min"],
                            "tool":{"value":region.tool},
                        });
                        (region.id.clone(), params, Value::Null)
                    })
                    .collect()
            }
        };
        let before = variants(previous);
        for (id, params, readouts) in variants(op) {
            let old = &before.iter().find(|prior| prior.0 == id).unwrap().1;
            for field in ["rpm", "feed"] {
                assert!(params[field]["value"].is_number(), "{id}: {params}");
                assert_ne!(params[field]["value"], old[field]["value"], "{id}: {field}");
            }
            assert!(
                params["rpm"]["explanations"]
                    .to_string()
                    .contains("material Ti-6Al-4V"),
                "{id}: {params}"
            );
            compared += 1;
            if matches!(op.kind.as_str(), "flat_finish" | "wall_finish") {
                let tool = library["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|tool| tool["id"] == params["tool"]["value"])
                    .unwrap();
                let diameter = tool["diameter"].as_f64().unwrap();
                let speed = readouts["surfaceSpeed"].as_f64().unwrap_or_else(|| {
                    diameter * std::f64::consts::PI * params["rpm"]["value"].as_f64().unwrap()
                        / 1000.
                });
                assert!((35. ..=70.).contains(&speed), "{id}: {speed}");
                finish.push((diameter, params["feed"]["value"].as_f64().unwrap()));
            }
        }
    }
    assert!(compared >= 5, "comparison covered {compared} operations");
    assert!(
        finish.iter().any(|(d, f)| finish
            .iter()
            .any(|(other_d, other_f)| d != other_d && (f - other_f).abs() > 1.)),
        "{finish:?}"
    );
    check_posted(&titanium, "manifold", "material-ti");
}

#[test]
fn titanium_m8_at_spindle_minimum_posts_pitch_feed() {
    let part = analyse_step(MANIFOLD).unwrap();
    let job: Job = serde_json::from_value(json!({
        "workholding":"none", "setups":[{"id":"top","side":"top"}],
        "material":"titanium", "coolant":"flood", "machine_overrides":{"rpmMin":300}
    }))
    .unwrap();
    let preview = chipwise_cam::Planner::default().plan_preview(&part, job).unwrap();
    let thread_features = geometry(&preview, operation(&preview, "tap"))["features"]
        .as_array()
        .unwrap();
    let mut job = preview.job.clone();
    for op in &mut job.operations {
        op.enabled = op.kind == "facing" || matches!(op.kind.as_str(), "spot" | "holes" | "tap")
            && geometry(&preview, op)["features"].as_array().is_some_and(|features|
                features.iter().any(|feature| thread_features.contains(feature)));
    }
    let planned = plan(&part, job).unwrap();
    let tap = operation(&planned, "tap");
    assert_eq!(tap.status.as_deref(), Some("generated"), "{:?}", tap.reason);
    assert_eq!(tap.params["rpm"]["value"], 300.);
    assert_eq!(tap.params["pitch_mm"]["value"], 1.25);
    assert_eq!(tap.params["feed"]["value"], 375.);
    assert!(
        tap.calculated.as_ref().unwrap()["notes"]
            .to_string()
            .contains("machine minimum sets 300 rpm")
    );
    let loaded = tap.readouts["torqueNm"].as_f64().unwrap();
    let available = tap.readouts["availableTorqueNm"].as_f64().unwrap();
    assert!(
        (3. ..=available).contains(&loaded),
        "{loaded} > {available}"
    );
    assert_eq!(
        tap.params["thread_mill_alternative"]["value"]["tool"],
        "tm6"
    );
    let code = check_posted(&planned, "manifold", "material-ti");
    assert!(
        code.lines()
            .any(|line| line.starts_with("G84 ") && line.contains("F375"))
    );
    let tap = operation(baseline(), "tap");
    assert!((500. ..=800.).contains(&tap.params["rpm"]["value"].as_f64().unwrap()));

    let mut alternative = planned.job.clone();
    let tap = alternative
        .operations
        .iter_mut()
        .find(|op| op.kind == "tap")
        .unwrap();
    tap.overrides.insert("tap_mode".into(), json!("threadMill"));
    let milled = plan(&part, alternative).unwrap();
    let converted = operation(&milled, "tap");
    assert_eq!(
        converted.status.as_deref(),
        Some("generated"),
        "{:?}",
        converted.reason
    );
    assert_eq!(converted.params["tool"]["value"], "tm6");
    assert_eq!(converted.params["tap_mode"]["source"], "override");
    let code = check_posted(&milled, "manifold", "material-ti");
    assert!(!code.lines().any(|line| line.starts_with("G84 ")));
}

#[test]
fn stickout_cap_and_override_reach_the_posted_assembly() {
    let job = configured(
        json!({"workholding":"none", "tools":{"maxStickout":24.,"shortestStickout":false}}),
        |op| op.kind == "facing",
    );
    let mut job = job;
    let facing = job
        .operations
        .iter_mut()
        .find(|op| op.kind == "facing")
        .unwrap();
    facing.overrides.insert("tool".into(), json!("em6"));
    let capped = plan(bracket(), job.clone()).unwrap();
    assert_eq!(
        capped.plan["job_settings"]["maxStickout"],
        json!({"value":24.,"source":"job"})
    );
    assert_eq!(
        operation(&capped, "facing").params["stickout"]["value"],
        24.
    );
    assert_eq!(
        operation(&capped, "facing").params["stickout"]["source"],
        "job"
    );
    let facing = job
        .operations
        .iter_mut()
        .find(|op| op.kind == "facing")
        .unwrap();
    facing.overrides.insert("stickout_mm".into(), json!(23.));
    let overridden = plan(bracket(), job.clone()).unwrap();
    let facing = operation(&overridden, "facing");
    assert_eq!(facing.params["stickout"]["value"], 23.);
    assert_eq!(facing.params["stickout"]["source"], "override");
    let code = check_posted(&overridden, "bracket", "material-ti");
    assert!(
        code.lines()
            .any(|line| line.starts_with("(T4 D6") && line.ends_with("stickout 23 mm)"))
    );
    let facing = job
        .operations
        .iter_mut()
        .find(|op| op.kind == "facing")
        .unwrap();
    facing.overrides.insert("stickout_mm".into(), json!(25.));
    let refused = plan(bracket(), job).unwrap();
    assert!(
        operation(&refused, "facing")
            .reason
            .as_deref()
            .unwrap()
            .contains("at most 24.000 mm")
    );
}

#[test]
fn delrin_posts_no_dwell_g81_drilling() {
    let job = configured(
        json!({"material":"acetal"}),
        |op| {
            matches!(
                op.kind.as_str(),
                "facing" | "roughing" | "holes" | "wall_finish"
            )
        },
    );
    let planned = plan(bracket(), job).unwrap();
    let facing = operation(&planned, "facing");
    assert_ne!(
        facing.params["feed"]["value"],
        operation(baseline(), "facing").params["feed"]["value"]
    );
    assert_eq!(planned.plan["job_settings"]["plasticFinish"], json!({"value":true,"source":"auto"}));
    assert!(
        planned.job.operations.iter().any(|op| op.enabled
            && op.params["dwell"]["value"] == 0.
            && op.params["dwell"]["source"] == "job"),
        "{:?}",
        planned.operation_outcomes
    );
    let finish = operation(&planned, "wall_finish");
    for (field, value) in [
        ("passes", json!(1)),
        ("springPasses", json!(0)),
        ("finishPasses", json!(1)),
        ("finishStepdownMode", json!("full")),
    ] {
        assert_eq!(finish.params[field]["source"], "auto");
        assert_eq!(finish.params[field]["value"], value);
    }
    let depths: Vec<_> = planned
        .programs
        .iter()
        .flat_map(|setup| &setup.motions)
        .filter(|motion| motion.operation == finish.id && motion.kind == MoveKind::Cut)
        .map(|motion| motion.curve.end()[2])
        .collect();
    assert!(!depths.is_empty());
    assert!(depths.iter().all(|depth| (depth - depths[0]).abs() < 1e-7));
    let code = check_posted(&planned, "bracket", "material-delrin");
    assert!(code.lines().any(|line| line == "(Material - acetal)"));
    assert!(code.contains(" - no-dwell drill cycle)"));
    assert!(code.contains(" - single full-depth finish pass - 0 spring passes)"));
    assert!(code.contains("G81 "));
    assert!(
        !code
            .lines()
            .any(|line| line.starts_with("G4 ") || line.contains("G82 "))
    );
}

#[test]
fn tool_and_operation_stickout_take_precedence_over_shortest_reach() {
    let mut job = configured(
        json!({"workholding":"none","tools":{"shortestStickout":true}}),
        |op| op.kind == "facing",
    );
    let library = chipwise_cam::cutting::default_library();
    let mut tool = library["tools"].as_array().unwrap().iter()
        .find(|tool| tool["id"] == "em6").unwrap().clone();
    tool["stickout"] = json!(34.);
    job.tool_library.tools.push(tool);
    let facing = job.operations.iter_mut().find(|op| op.kind == "facing").unwrap();
    facing.overrides.insert("tool".into(), json!("em6"));
    let tool_length = plan(bracket(), job.clone()).unwrap();
    let op = operation(&tool_length, "facing");
    assert_eq!(op.params["stickout"]["source"], "override");
    assert_eq!(op.params["stickout"]["value"], 34.);
    let code = &tool_length.programs[0].posted.as_ref().unwrap().text;
    assert!(code.lines().any(|line| line.starts_with("(T4 D6") && line.ends_with("stickout 34 mm)")));
    facing_override(&mut job, 32.);
    let op_length = plan(bracket(), job).unwrap();
    assert_eq!(operation(&op_length, "facing").params["stickout"]["source"], "override");
    assert_eq!(operation(&op_length, "facing").params["stickout"]["value"], 32.);
    let code = &op_length.programs[0].posted.as_ref().unwrap().text;
    assert!(code.lines().any(|line| line.starts_with("(T4 D6") && line.ends_with("stickout 32 mm)")));

    fn facing_override(job: &mut Job, length: f64) {
        job.operations.iter_mut().find(|op| op.kind == "facing").unwrap()
            .overrides.insert("stickout_mm".into(), json!(length));
    }
}

#[test]
fn plastic_finish_job_override_turns_the_material_default_off() {
    let job = configured(
        json!({"material":"machinable_wax","prefs":{"plasticFinish":false}}),
        |op| op.kind == "facing",
    );
    let mut automatic = job.clone();
    automatic.prefs.plastic_finish = None;
    let automatic = plan(bracket(), automatic).unwrap();
    assert!(automatic.programs[0].posted.is_some());
    assert_eq!(automatic.plan["job_settings"]["plasticFinish"], json!({"value":true,"source":"auto"}));
    let explicit = plan(bracket(), job).unwrap();
    assert!(explicit.programs[0].posted.is_some());
    assert_eq!(explicit.plan["job_settings"]["plasticFinish"], json!({"value":false,"source":"job"}));
}

#[test]
fn short_roughing_tool_cuts_to_reach_and_reports_deeper_stock() {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let job: Job = serde_json::from_value(json!({
        "tools":{"restrict":true,"allowed":["em2"]}
    }))
    .unwrap();
    let planned = plan(&part, job).unwrap();
    let rough = operation(&planned, "roughing");
    assert_eq!(
        rough.status.as_deref(),
        Some("generated"),
        "{:?}",
        rough.reason
    );
    let floor = rough.params["floor_z_mm"]["value"].as_f64().unwrap();
    let faced_top = rough.calculated.as_ref().unwrap()["precedingFacingTop"]
        .as_f64()
        .unwrap();
    assert!((faced_top + 0.8).abs() < 1e-6);
    assert!((floor - (faced_top - 6. + 0.01)).abs() < 1e-6);
    let deepest = planned
        .programs
        .iter()
        .flat_map(|setup| &setup.motions)
        .filter(|motion| motion.operation == rough.id && motion.kind == MoveKind::Cut)
        .flat_map(|motion| [motion.curve.start()[2], motion.curve.end()[2]])
        .reduce(f64::min)
        .expect("roughing cut to a reachable depth");
    assert!((floor..floor + 0.4).contains(&deepest));
    assert!(
        simulate(&planned)["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| {
                finding["op"] == rough.id
                    && finding["kind"] == "left"
                    && finding["severity"] == "warning"
                    && finding["fix"]["patch"]["kind"] == "roughing"
            })
    );
}

#[test]
fn mold_restricted_carousel_exports_reachable_roughing_and_finishing() {
    let mold = analyse_step(MOLD).unwrap();
    let job: Job = serde_json::from_value(json!({
        "tools":{"restrict":true,"allowed":CAROUSEL}
    }))
    .unwrap();
    for fixture in [None, Some(chipwise_cam::SetupFixture::Vise)] {
        let mut job = job.clone();
        job.default_setup_fixture = fixture;
        let mut planner = chipwise_cam::Planner::default();
        let planned = planner.plan_preview(&mold, job).unwrap();
        assert_restricted_mold(&mold, &mut planner, planned);
    }
}

fn assert_restricted_mold(mold: &chipwise_cam::Part, planner: &mut chipwise_cam::Planner, planned: Planned) {
    let rough = operation(&planned, "roughing");
    let floor = rough.params["floor_z_mm"]["value"].as_f64().unwrap();
    assert!((-13.2..=-13.).contains(&floor), "roughing floor Z={floor}");
    for kind in ["roughing", "parallel_finish"] {
        assert!(
            planned.job.operations.iter().any(|op| op.kind == kind
                && planned
                    .programs
                    .iter()
                    .flat_map(|setup| &setup.motions)
                    .any(|m| { m.operation == op.id && m.kind == camlib::motion::MoveKind::Cut })),
            "{kind} did not cut. Outcomes: {:?}",
            planned.operation_outcomes
        );
    }
    let finish = operation(&planned, "parallel_finish");
    let calculated = finish.calculated.as_ref().unwrap();
    assert_eq!(calculated["tool"], "bm3");
    let faced_top = calculated["precedingFacingTop"].as_f64().unwrap();
    let reach_floor = faced_top - 10.;
    let deepest_finish = planned
        .programs
        .iter()
        .flat_map(|setup| &setup.motions)
        .filter(|m| m.operation == finish.id && m.kind == MoveKind::Cut)
        .map(|m| m.curve.start()[2].min(m.curve.end()[2]))
        .reduce(f64::min)
        .unwrap();
    assert!(
        (reach_floor..reach_floor + 0.15).contains(&deepest_finish),
        "checked finishing depth Z{deepest_finish} from faced top Z{faced_top}"
    );
    let simulation = chipwise_cam::simulate(&planned);
    assert_eq!(finish.status.as_deref(), Some("warning"), "{:?}", finish.reason);
    assert!(finish.reason.as_deref().is_some_and(|reason| reason.contains("usable reach")));
    let problems = simulation["problems"].as_array().unwrap();
    let confirmed = problems.iter()
        .find(|problem| problem["finishedSurface"] == true && problem["blocksPost"] == true)
        .expect("stock above the finish tolerance must block until reviewed");
    assert_eq!(simulation["export"]["eligible"], false);
    assert!(
        simulation["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|problem| problem["kind"] == "left"
                && problem["severity"] == "warning"
                && problem["fix"]["label"] == "Add op")
    );
    let unexplained: Vec<_> = simulation["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| {
            problem["kind"] == "left"
                && (problem["severity"] != "warning"
                    || !(problem["fix"]["patch"]["kind"].is_string()
                        || problem["regionDescription"].as_str().is_some_and(|text| {
                            text.starts_with("Inside floor blend")
                                && text.contains("or smaller that reaches Z")
                        })
                        || (problem["blocksPost"] == true
                            && problem["stockReview"].is_string()
                            && problem["message"]
                                .as_str()
                                .is_some_and(|text| text.contains("Add a finishing or rest pass")))))
        })
        .filter_map(|problem| problem["message"].as_str())
        .collect();
    assert!(
        unexplained.is_empty(),
        "residual warnings without a repair, cutter requirement, or stock review: {:?}",
        unexplained.iter().take(12).collect::<Vec<_>>()
    );
    let accepted = planned.accept_problem(confirmed["id"].as_str().unwrap()).unwrap();
    let accepted = planner.plan_preview(mold, accepted).unwrap();
    let checked = simulate(&accepted);
    assert_eq!(checked["export"]["eligible"], true, "{}", checked["export"]);
    check_posted(&accepted, "mold", "tool-limit");
}

#[test]
fn tool_limit_posts_only_allowed_tools_and_bores_with_an_endmill() {
    let job = configured(
        json!({"tools":{"restrict":true,"allowed":CAROUSEL}}),
        |op| {
            matches!(op.kind.as_str(), "facing" | "counterbore")
                || (op.kind == "holes" && geometry(baseline(), op)["diameter"] == 20.)
        },
    );
    let planned = plan(bracket(), job).unwrap();
    let counterbore = operation(&planned, "counterbore");
    assert_eq!(
        counterbore.calculated.as_ref().unwrap()["operation_kind"],
        "bore"
    );
    let hole = operation(&planned, "holes");
    assert_eq!(hole.calculated.as_ref().unwrap()["operation_kind"], "bore");
    for op in [counterbore, hole] {
        assert!(
            planned
                .programs
                .iter()
                .flat_map(|setup| &setup.motions)
                .any(|motion| motion.operation == op.id
                    && matches!(motion.curve, Curve::Helix { .. }))
        );
    }
    let library = chipwise_cam::cutting::default_library();
    let mut allowed_numbers = Vec::new();
    for tool in library["tools"].as_array().unwrap() {
        if CAROUSEL.contains(&tool["id"].as_str().unwrap()) {
            let number = tool["number"].as_u64().unwrap() as u32;
            allowed_numbers.push(number);
        }
    }
    assert_eq!(allowed_numbers.len(), CAROUSEL.len());
    for event in planned
        .programs
        .iter()
        .flat_map(|setup| &setup.program.events)
    {
        if let Event::ToolChange { number, .. } = event {
            assert!(
                allowed_numbers.contains(number),
                "tool T{number} is excluded"
            );
        }
    }
    check_posted(&planned, "bracket", "tool-limit");

    let mut blocked = planned.job.clone();
    let too_small = blocked
        .operations
        .iter_mut()
        .find(|op| op.kind == "holes" && geometry(baseline(), op)["diameter"] == 4.2)
        .unwrap();
    too_small.enabled = true;
    let id = too_small.id.clone();
    let blocked = plan(bracket(), blocked).unwrap();
    assert!(!blocked.export.eligible);
    let outcome = blocked
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id)
        .unwrap();
    assert_eq!(outcome["status"], "noTool");
    assert!(
        outcome["reason"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty())
    );
}

#[test]
fn low_hp_machine_limits_drive_post_and_operation_readouts() {
    let job = configured(
        json!({
            "machine_overrides":{"powerKw":0.8,"rpmMin":6000.,"rpmMax":24000.,"maxFeed":2800.},
            "tools":{"restrict":true,"allowed":["em10"]}
        }),
        |op| op.kind == "facing",
    );
    let planned = plan(bracket(), job).unwrap();
    check_posted(&planned, "bracket", "low-hp");
    let facing = operation(&planned, "facing");
    for key in ["chipLoad", "surfaceSpeed", "mrr", "powerKw", "powerPct"] {
        assert!(
            facing.readouts[key].as_f64().is_some(),
            "{key}: {}",
            facing.readouts
        );
    }
    assert!(facing.readouts["powerKw"].as_f64().unwrap() <= 0.8);
    assert!(facing.params["feed"]["value"].as_f64().unwrap() <= 2800.);

    let mut invalid = planned.job.clone();
    invalid
        .operations
        .iter_mut()
        .find(|op| op.id == facing.id)
        .unwrap()
        .overrides
        .insert("feed_mm_min".into(), json!(2900.));
    let blocked = plan(bracket(), invalid).unwrap();
    assert!(!blocked.export.eligible);
    assert!(blocked.programs.is_empty());
    let outcome = blocked
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == facing.id)
        .unwrap();
    assert_eq!(outcome["issue"], "limit");
    assert!(!outcome["fix"].is_null());
    assert_eq!(
        operation(&blocked, "facing").params["feed"]["source"],
        "override"
    );
    assert_eq!(operation(&blocked, "facing").params["feed"]["valid"], false);
}

#[test]
fn low_hp_mold_recomputes_load_at_effective_engagement() {
    let mold = analyse_step(MOLD).unwrap();
    let job: Job = serde_json::from_value(json!({
        "machine_overrides":{"powerKw":0.8,"rpmMin":6000.,"rpmMax":24000.},
        "prefs":{"maxEngagementPct":50.},
        "workholding":"none",
        "setups":[{"id":"top","side":"top"}]
    }))
    .unwrap();
    let mut planner = chipwise_cam::Planner::default();
    let at_fifty = planner.plan_preview(&mold, job).unwrap();
    check_posted(&at_fifty, "mold", "low-hp");
    let rough = operation(&at_fifty, "roughing");
    let profile = operation(&at_fifty, "outside_profile");
    for op in [rough, profile] {
        assert!(op.readouts["powerKw"].as_f64().is_some(), "{}", op.readouts);
    }
    assert!(at_fifty.job.operations.iter().filter(|op| op.enabled).any(|op| {
        op.calculated.as_ref().is_some_and(|calculated| {
            calculated["explanations"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|hint| {
                    hint["text"]
                        .as_str()
                        .is_some_and(|text| text.contains("limited by machine power"))
                })
        })
    }));

    let mut edited = at_fifty.job.clone();
    edited
        .operations
        .iter_mut()
        .find(|op| op.id == rough.id)
        .unwrap()
        .overrides
        .extend([
            ("max_engagement_pct".into(), json!(40.)),
            ("feed_mm_min".into(), rough.params["feed"]["value"].clone()),
        ]);
    let at_forty = planner.plan_preview(&mold, edited).unwrap();
    check_posted(&at_forty, "mold", "low-hp");
    let lighter = operation(&at_forty, "roughing");
    assert_eq!(lighter.params["feed"]["value"], rough.params["feed"]["value"]);
    assert!(lighter.readouts["mrr"].as_f64().unwrap() < rough.readouts["mrr"].as_f64().unwrap());
    assert!(lighter.readouts["powerKw"].as_f64().unwrap() < rough.readouts["powerKw"].as_f64().unwrap());
    for planned in [&at_fifty, &at_forty] {
        for op in planned.job.operations.iter().filter(|op| op.enabled) {
            for key in ["powerKw", "peakPowerKw"] {
                if let Some(power) = op.readouts[key].as_f64() {
                    assert!(power <= 0.68 + 1e-7, "{}: {}", op.name, op.readouts);
                }
            }
        }
    }
}

#[test]
fn oversized_stock_changes_the_cut_depth_and_clearing_area() {
    let mold = analyse_step(MOLD).unwrap();
    let job = serde_json::from_value(json!({
        "stock":{"mode":"offset","sides":5.,"top":3.,"bottom":1.},
        "workholding":"none",
        "setups":[{"id":"top","side":"top"}]
    }))
    .unwrap();
    let planned = chipwise_cam::Planner::default().plan_preview(&mold, job).unwrap();
    assert_eq!(
        planned.plan["stock_result"],
        "Facing removes 3 mm top; contour clears 5 mm sides"
    );
    let facing = operation(&planned, "facing");
    assert_eq!(facing.params["totalDepth"]["value"], 2.8);
    assert_eq!(facing.params["totalDepth"]["source"], "calc");
    assert_eq!(facing.params["bottom_allowance_mm"]["value"], 0.2);
    let top = planned.plan["setups"][0]["part_bounds"]["max"][2]
        .as_f64()
        .unwrap();
    let finish = planned
        .job
        .operations
        .iter()
        .find(|op| {
            op.enabled
                && op.kind == "flat_finish"
                && geometry(&planned, op)["flat_levels"][0]["z"] == top
        })
        .expect("automatic top finish");
    assert_eq!(top, -3.);
    assert!(
        planned.programs[0]
            .motions
            .iter()
            .any(|motion| motion.operation == finish.id
                && motion.kind == MoveKind::Cut
                && (motion.curve.end()[2] - top).abs() < 1e-6)
    );
    let code = check_posted(&planned, "mold", "oversize-stock");
    let contour = operation(&planned, "outside_profile");
    let floor = contour.params["depth_z_mm"]["value"].as_f64().unwrap();
    let setup = &planned.plan["setups"][0];
    let part_bottom = setup["part_bounds"]["min"][2].as_f64().unwrap();
    let blank_bottom = setup["stock"]["min"][2].as_f64().unwrap();
    assert!((floor - part_bottom).abs() < 1e-6);
    assert!((floor - blank_bottom - 1.).abs() < 1e-6);
    assert!(code.contains(&format!("(Cut {} ", contour.name)));
    assert!(
        planned
            .programs
            .iter()
            .flat_map(|setup| &setup.motions)
            .any(|motion| motion.operation == contour.id
                && motion.kind == MoveKind::Cut
                && (motion.curve.end()[2] - floor).abs() < 1e-6)
    );

    let simulation = simulate(&planned);
    let stock = &simulation["setups"][0]["stock"];
    let [xmax, ymax, _]: [f64; 3] = serde_json::from_value(stock["max"].clone()).unwrap();
    let width = stock["width"].as_u64().unwrap() as usize;
    let height = stock["height"].as_u64().unwrap() as usize;
    // Sample halfway across the extra 5 mm on each side of the part.
    for (x, y) in [
        (2.5, ymax / 2.),
        (xmax - 2.5, ymax / 2.),
        (xmax / 2., 2.5),
        (xmax / 2., ymax - 2.5),
    ] {
        let ix = (x / xmax * width as f64) as usize;
        let iy = (y / ymax * height as f64) as usize;
        let z = stock["heights_mm"][iy * width + ix].as_f64().unwrap();
        assert!(z < -4., "side stock remains at ({x}, {y}, {z})");
    }
}

#[test]
fn air_blast_changes_cutting_data_and_posts_m7() {
    let job = configured(json!({"coolant":"air"}), |op| op.kind == "facing");
    let planned = plan(bracket(), job).unwrap();
    let air = operation(&planned, "facing");
    let flood = operation(baseline(), "facing");
    assert_ne!(air.params["rpm"]["value"], flood.params["rpm"]["value"]);
    assert_eq!(air.params["coolant"]["value"], "air");
    let code = check_posted(&planned, "bracket", "no-coolant");
    assert!(code.contains("\nM7\n"));
    assert!(!code.contains("\nM8\n"));
}

#[test]
fn g55_uses_the_stock_corner_and_top_in_the_work_frame() {
    let job = configured(
        json!({"wcs":"G55","origin":{"x":"min","y":"min","z":"stockTop"}}),
        |op| op.kind == "facing",
    );
    let planned = plan(bracket(), job).unwrap();
    let setup = &planned.plan["setups"][0];
    assert_eq!(setup["work_offset"], "G55");
    let [x, y, z]: [f64; 3] = serde_json::from_value(setup["origin_model"].clone()).unwrap();
    assert!((x - bracket().bbox.min[0] + 2.).abs() < 1e-6);
    assert!((y - bracket().bbox.min[1] + 2.).abs() < 1e-6);
    assert!((z - bracket().bbox.max[2] - 1.).abs() < 1e-6);
    let min: [f64; 3] = serde_json::from_value(setup["stock"]["min"].clone()).unwrap();
    let max: [f64; 3] = serde_json::from_value(setup["stock"]["max"].clone()).unwrap();
    assert_eq!([min[0], min[1], max[2]], [0.; 3]);
    let code = check_posted(&planned, "bracket", "wcs-g55");
    assert!(code.contains("\nG55\n"));
    assert!(!code.contains("\nG54\n"));
    assert!(code.contains("\nG64 P0.01 Q0.01\n"));
    assert!(!code.contains("G61.1"));
}
