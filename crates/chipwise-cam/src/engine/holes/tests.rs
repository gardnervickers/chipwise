use std::{collections::BTreeMap, fs, path::Path, time::Instant};

use chipwise_camcheck::{
    Case, Operation as CheckedOperation, ToolDefinition, benchmark::enforce_plan_budget, gate,
    posted::PostedCase,
};
use chipwise_kinematics::lower::LowerControl;
use chipwise_post::tcp;
use chipwise_report::{ReportInput, build_model};
use chipwise_sim::stock::StockShape;
use chipwise_toolpath::{CycleKind, ValidateOptions};
use serde_json::{Value, json};

use super::*;
use crate::{
    Job, OperationTargets, Part, Planned, Planner as JobPlanner, Setup, SetupProgram, Stock,
    Workholding, analyse_step, chain, effective_tool_library,
    engine::{
        NextRegistry,
        environment::{ProgramGeometry, assembly, import_library, setup_mount, tool_definition},
    },
};

const BRACKET: &[u8] = include_bytes!("../../../../../cam/samples/bracket.step");
const MANIFOLD: &[u8] = include_bytes!("../../../../../cam/samples/manifold.step");
const MOLD: &[u8] = include_bytes!("../../../../../cam/samples/mold.step");
const SPACING: f64 = 0.5;
const COLD_PLAN_BUDGET_MS: f64 = 1_000.0;

#[test]
fn nominal_tap_uses_the_selected_wall_and_the_authored_pilot() {
    let operation = Operation {
        kind: "tap".into(),
        overrides: serde_json::from_value(json!({"tap_drill_mm":5.0,"pitch_mm":1.0})).unwrap(),
        targets: Some(OperationTargets {
            faces: vec![3],
            ..Default::default()
        }),
        ..Default::default()
    };
    let targets = [json!({"kind":"holes", "diameter":6.0, "top_z":0.0,
        "bore_top_z":-2.0, "bottom_z":-12.0, "bottom":"through",
        "features":["left", "right"], "centers":[[0.,0.],[8.,0.]],
        "hole_faces":{"left":[2],"right":[3]}})];
    let part = analyse_step(MANIFOLD).unwrap();
    let setup = Value::Null;
    let surface = crate::operation_targets::SurfaceTargets::new(&part, &setup);
    let result = crate::operation_targets::geometry(&operation, &targets, &surface).unwrap();
    assert_eq!(result["centers"], json!([[8., 0.]]));
    assert_eq!(result["major"], 6.0);
    assert_eq!(result["start_diameter"], 5.0);
    assert_eq!(result["top_z"], -2.0);
    assert_eq!(result["through"], true);
}

#[test]
fn a_pointed_drill_honors_the_detected_cone_and_usable_exit() {
    let parameters = Operation::default();
    let drill = |geometry: Value| {
        Dimensions::read(
            &geometry,
            &parameters,
            HoleKind::Drilling,
            -20.,
            4.,
            Some(120_f64.to_radians()),
            1.,
        )
        .unwrap()
    };
    let blind = drill(json!({"diameter":4.0,"top_z":0.0,"bottom_z":-10.0,
        "bottom":"drill_point","tip_limit_z":-10.7}));
    assert_eq!(blind.tip_depth, Some(10.7));
    let through = drill(json!({"diameter":4.0,"top_z":0.0,"bottom_z":-10.0,
        "bottom":"through","exit_clear_mm":0.5}));
    assert_eq!(through.tip_depth, Some(10.3));
}

fn sample_job(name: &str) -> Job {
    let mut job = Job {
        setups: vec![Setup::default()],
        stock: Stock::Offsets {
            min: [0.; 3],
            max: [0.; 3],
        },
        rigid_tap: true,
        workholding: Some(Workholding::None),
        ..Job::default()
    };
    job.step.filename = format!("{name}.step");
    job
}

#[test]
#[ignore = "STEP sample import and independent posted stock replay"]
fn production_hole_samples() {
    let output = std::env::var_os("CHIPWISE_HOLES_SAMPLE_OUT");
    let mut samples = Vec::new();
    for (name, step) in [("bracket", BRACKET), ("manifold", MANIFOLD), ("mold", MOLD)] {
        let part = analyse_step(step).unwrap();
        let recognised = JobPlanner::default()
            .plan_preview_with_registry(&part, sample_job(name), &NextRegistry::default())
            .unwrap();
        let tap_target = recognised.plan["setups"][0]["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|target| target["kind"] == "holes" && target["diameter"] == 6.0)
            .cloned();
        let tap_spot = tap_target.as_ref().and_then(|tap| {
            recognised.plan["setups"][0]["operations"]
                    .as_array()?
                    .iter()
                    .find(|target| {
                        target["kind"] == "spot" && target["features"] == tap["features"]
                    })?["id"]
                    .as_str()
        });
        let mut job = recognised.job;
        let mut enabled = 0;
        for operation in &mut job.operations {
            operation.enabled = matches!(operation.kind.as_str(), "spot" | "holes" | "counterbore");
            if tap_target
                .as_ref()
                .is_some_and(|target| target["id"] == operation.id)
                || tap_spot == Some(operation.id.as_str())
            {
                operation.enabled = false;
            }
            if operation.kind == "spot" {
                operation
                    .overrides
                    .insert("tool".into(), json!("spot-long"));
                if name == "bracket" && operation.name == "Spot drill 1 hole" {
                    operation.overrides.insert("dwell_s".into(), json!(0.15));
                }
            }
            if operation.name == "Machine 2 × Ø9 mm" {
                operation.overrides.insert("cycle".into(), json!("G83"));
                operation.overrides.insert("peck_mm".into(), json!(4.0));
            }
            enabled += usize::from(operation.enabled);
        }
        if name == "mold" {
            assert_eq!(enabled, 0);
            let operation = job
                .add_operation(
                    "drilling",
                    "top",
                    OperationTargets::default(),
                    None,
                    Default::default(),
                )
                .unwrap();
            let plan = JobPlanner::default().plan_preview(&part, job).unwrap();
            let result = plan
                .operation_outcomes
                .iter()
                .find(|result| result["id"] == operation)
                .unwrap();
            assert_eq!(result["status"], "skipped", "{result:?}");
            assert!(
                plan.programs
                    .iter()
                    .all(|program| program.toolpaths.is_empty())
            );
            samples.push(json!({"sample":name, "selected_holes":0, "operations":[]}));
            continue;
        }
        assert!(enabled > 0, "{name} has no hole operations");
        add_pilot_and_tap(&mut job, &tap_target.expect("sample has a nominal Ø6 hole"));
        let mut planner = JobPlanner::default();
        let started = Instant::now();
        let cold = planner.plan_preview(&part, job.clone()).unwrap();
        let cold_total_ms = started.elapsed().as_secs_f64() * 1000.;
        let warm = planner.plan_preview(&part, job).unwrap();
        eprintln!("{name}: cold job {cold_total_ms:.3} ms");
        for op in cold.job.operations.iter().filter(|op| op.enabled) {
            eprintln!(
                "{name} {} {:?} {:?} {:?}",
                op.name,
                op.status,
                op.reason,
                op.calculated
                    .as_ref()
                    .map(|v| (&v["tool"], &v["operation_kind"]))
            );
        }
        assert_eq!(
            serde_json::to_vec(&cold.programs).unwrap(),
            serde_json::to_vec(&warm.programs).unwrap()
        );
        assert!(
            cold.export.eligible,
            "{name}: {:?}",
            cold.export.blocking_reasons
        );
        let mut operations = Vec::new();
        for op in cold.job.operations.iter().filter(|op| op.enabled) {
            let outcome = |plan: &Planned| {
                let row = plan
                    .operation_outcomes
                    .iter()
                    .find(|row| row["id"] == op.id)
                    .unwrap();
                assert_eq!(row["status"], "planned", "{name}: {} {row:?}", op.name);
                row.planning.unwrap()
            };
            let fresh = outcome(&cold);
            let cached = outcome(&warm);
            assert_eq!(fresh.source, crate::OperationPlanningSource::Planned);
            assert_eq!(cached.source, crate::OperationPlanningSource::Reused);
            let ms = fresh.time_ms;
            if !(ms > 0.0 && ms < COLD_PLAN_BUDGET_MS) {
                let message = format!(
                    "{name}: {} planned cold in {ms:.3} ms (limit {COLD_PLAN_BUDGET_MS} ms)",
                    op.name
                );
                eprintln!("{message}");
                assert!(!enforce_plan_budget(), "{message}");
            } else if ms > 250.0 {
                eprintln!("warning: {name}: {} planned cold in {ms:.3} ms", op.name);
            }
            operations.push(json!({"id":op.id, "kind":op.kind, "cold_plan_ms":ms}));
        }
        let program = cold
            .programs
            .iter()
            .find(|program| !program.toolpaths.is_empty())
            .unwrap();
        let evidence = replay(name, &part, &cold, program);
        samples.push(json!({"sample":name, "cold_job_ms":cold_total_ms, "operations":operations, "replay":evidence}));
        if let Some(directory) = &output {
            save_job(Path::new(directory), name, &part, &cold);
        }
    }
    if let Some(output) = output {
        fs::write(
            Path::new(&output).join("workbench-samples.json"),
            serde_json::to_vec_pretty(
                &json!({"schema_version":2, "job_tolerance_mm":crate::DEFAULT_FINISH_TOLERANCE_MM,
                    "spacing_mm":SPACING, "samples":samples}),
            )
            .unwrap(),
        )
        .unwrap();
    }
}

fn add_pilot_and_tap(job: &mut Job, target: &Value) {
    // The sample's cosmetic M5/M8 threads are drawn at pilot size. Use its
    // separate nominal Ø6 bores to validate a real pilot and synchronized tap
    // against retained geometry at the major diameter.
    let targets = OperationTargets {
        features: serde_json::from_value(target["features"].clone()).unwrap(),
        ..Default::default()
    };
    let library = crate::catalogs::default_library();
    let tools = library["tools"].as_array().unwrap();
    let mut tap = tools
        .iter()
        .find(|tool| tool["id"] == "tap-m6")
        .unwrap()
        .clone();
    tap["id"] = json!("sample-m6-tap");
    tap["number"] = json!(901);
    tap["name"] = json!("Long reach M6 tap");
    tap["flute_length"] = json!(30.);
    tap["stickout"] = json!(40.);
    tap["overall_length"] = json!(70.);
    tap["tip_diameter"] = json!(6.);
    job.tool_library.tools.push(tap);
    let pilot = tools.iter().find(|tool| tool["id"] == "drill5").unwrap();
    let pilot_diameter = pilot["diameter"].as_f64().unwrap();
    let half_angle = pilot["point_angle"].as_f64().unwrap().to_radians() / 2.0;
    let point_length = pilot_diameter / 2.0 / half_angle.tan();
    let through = target["bottom"] == "through";
    // The blind CAD floor limits the drill tip. Leave the conical point
    // length plus 0.25 mm below the tap so its pilot is full diameter.
    let tap_lead = if through { 0.0 } else { point_length + 0.25 };
    for (index, (kind, settings)) in [
        (
            "drilling",
            json!({"tool":"drill5", "pilot_diameter_mm":pilot_diameter, "cycle":"G73", "peck_mm":2.0}),
        ),
        (
            "tapping",
            json!({"tool":"sample-m6-tap", "tap_drill_mm":pilot_diameter, "tap_lead_mm":tap_lead}),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        job.add_operation(
            kind,
            "top",
            targets.clone(),
            None,
            settings.as_object().unwrap().clone(),
        )
        .unwrap();
        job.operations.last_mut().unwrap().id =
            uuid::Uuid::from_u128(23001 + index as u128).to_string();
    }
}

fn replay(name: &str, part: &Part, plan: &Planned, program: &SetupProgram) -> Value {
    let env = ProgramGeometry::new(part, &plan.job).unwrap();
    let library = import_library(&effective_tool_library(&plan.job).unwrap()).unwrap();
    let resolved = plan.plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["id"] == program.setup)
        .unwrap();
    let mut setup = setup_mount(resolved).unwrap();
    let (frame, axis) = environment::operation_frame(resolved).unwrap();
    let chart = PlaneChart::new(frame);
    let mut assemblies = BTreeMap::new();
    let mut tools = BTreeMap::new();
    let mut assignments = BTreeMap::new();
    let mut names = BTreeMap::new();
    let mut expected = BTreeMap::<&str, usize>::new();
    let bounds = plan.job.stock.bounds(part.bbox).unwrap();
    let mut case = Case::from_mesh(
        format!("holes/{name}/{}", program.setup),
        name,
        env.part.clone(),
        StockShape::Box {
            min: bounds.min,
            max: bounds.max,
        },
    );
    case.tolerance_mm = plan.job.finish_tolerance_mm;
    for path in &program.toolpaths {
        let operation = plan
            .job
            .operations
            .iter()
            .find(|op| op.id == path.op.0)
            .unwrap();
        let tool = tool_definition(&library, operation, &path.tool.0).unwrap();
        let cutter = assembly(&library, &tool).unwrap();
        path.validate(&ValidateOptions {
            budget: env.tolerance,
            axis_lever: cutter.reach(),
            ..Default::default()
        })
        .unwrap();
        let number = tool.number.unwrap();
        if let Some(gauge) = tool.assembly_gauge_length(library.holder_for(&tool)) {
            setup.gauge_lengths.insert(tool.id.clone(), gauge);
        }
        assignments.insert(
            tool.id.clone(),
            tcp::ToolAssignment {
                number,
                length_register: number,
                comment: Some(tool.name.clone()),
            },
        );
        tools.insert(
            tool.id.clone(),
            ToolDefinition {
                holder: library.holder_for(&tool).cloned(),
                definition: tool.clone(),
                tool_number: number,
            },
        );
        assemblies.insert(tool.id.clone(), cutter);
        names.insert(path.op.0.clone(), operation.name.clone());
        case.operations.push(CheckedOperation {
            path: path.clone(),
            allowance_mm: 0.,
            target_faces: vec![],
        });
        for span in &path.spans {
            if let Span::Cycle { cycle, holes, .. } = span {
                let word = match cycle.kind {
                    CycleKind::Drill => "G81",
                    CycleKind::Dwell => "G82",
                    CycleKind::Peck => "G83",
                    CycleKind::ChipBreak => "G73",
                    CycleKind::Bore => "G85",
                    CycleKind::BoreDwell => "G89",
                    CycleKind::RigidTap => "G33.1",
                    _ => continue,
                };
                *expected.entry(word).or_default() += holes.len();
            }
        }
    }
    case.tools = tools.into_values().collect();
    let lower_tools = assemblies
        .iter()
        .map(|(id, assembly)| {
            (
                id.clone(),
                chain::LowerTool {
                    assembly,
                    axis_lever_mm: None,
                },
            )
        })
        .collect();
    let scene = chain::clearance_scene(&env.part, &[], 0.).unwrap();
    let lowering = chain::lower(
        chain::LowerInput {
            paths: &program.toolpaths,
            machine: &env.machine,
            setup: &setup,
            tolerance: env.tolerance,
            scene: &scene,
            stock: &env.stock,
            tools: &lower_tools,
        },
        &LowerControl {
            cancel: None,
            progress: None,
        },
    )
    .unwrap();
    let posted = chain::post(
        &lowering,
        chain::PostInput {
            dialect: tcp::lookup("linuxcnc-tcp").unwrap().as_ref(),
            options: &tcp::Options::default(),
            assignments: &assignments,
            operation_names: &names,
            work_offset: serde_json::from_value(json!(program.work_offset)).unwrap(),
            header_comments: &[],
        },
    )
    .unwrap();
    let mut words = BTreeMap::new();
    for word in posted.text.split_whitespace() {
        if matches!(
            word,
            "G73" | "G81" | "G82" | "G83" | "G85" | "G86" | "G89" | "G33.1"
        ) {
            *words.entry(word.to_owned()).or_insert(0) += 1;
        }
    }
    words.insert(
        "G80".into(),
        posted
            .text
            .lines()
            .filter(|line| line.trim() == "G80")
            .count(),
    );
    for (word, count) in &expected {
        assert_eq!(
            words.get(*word),
            Some(count),
            "{name} {word} in {}",
            posted.text
        );
    }
    assert_eq!(
        words.get("G80").copied().unwrap_or(0),
        expected.values().sum::<usize>()
    );
    assert_setup_sheet(name, program, &posted, &names);
    let posted_bytes = posted.text.len();
    let posted = PostedCase::from_program(
        lowering.machine,
        setup,
        lowering.lowered,
        posted,
        assemblies
            .iter()
            .map(|(id, assembly)| (id.clone(), assembly.reach()))
            .collect(),
    )
    .unwrap();
    let replay_started = Instant::now();
    let replay = posted.replay(&case, SPACING).unwrap();
    eprintln!(
        "{name}: posted stock replay {:.3} s",
        replay_started.elapsed().as_secs_f64()
    );
    let mut holes = 0;
    let mut max_diameter_error: f64 = 0.;
    let mut max_depth_error: f64 = 0.;
    let stock = &replay.sweep.simulation;
    let target_rows = resolved["operations"].as_array().unwrap();
    for operation in plan
        .job
        .operations
        .iter()
        .filter(|op| op.enabled && matches!(op.kind.as_str(), "holes" | "counterbore" | "tap"))
    {
        let target = target_rows
            .iter()
            .find(|target| target["id"] == operation.id)
            .unwrap();
        for group in regions(target) {
            let top = group["top_z"].as_f64().unwrap();
            let floor = group["bottom_z"]
                .as_f64()
                .or_else(|| group["floor_z"].as_f64())
                .unwrap();
            let radius = group["major"]
                .as_f64()
                .or_else(|| group["diameter"].as_f64())
                .unwrap()
                / 2.;
            for center in group["centers"].as_array().unwrap() {
                let [x, y]: [f64; 2] = serde_json::from_value(center.clone()).unwrap();
                let q = Point2::new(x, y);
                let interior_level = group["bore_top_z"].as_f64().unwrap_or(top).midpoint(floor);
                let mut wall_errors = [0.; 2];
                for (index, side) in [-1., 1.].into_iter().enumerate() {
                    let wall = chart
                        .lift(q + Point2::new(side * radius, 0.), interior_level)
                        .unwrap()
                        .point;
                    let inward = if side > 0. { Unit3::NEG_X } else { Unit3::X };
                    wall_errors[index] = gate::signed_thickness(stock, wall, inward)
                        .unwrap()
                        .expect("Bore wall intersects the replay stock ray");
                }
                max_diameter_error =
                    max_diameter_error.max((wall_errors[0] + wall_errors[1]).abs());
                if group["bottom"] != "through" && group["through"] != true {
                    // Probe the annulus where the tap or counterbore leaves
                    // a floor around the deeper open pilot.
                    let (floor_probe, expected_floor) = match operation.kind.as_str() {
                        "counterbore" => {
                            let pilot = target_rows
                                .iter()
                                .filter(|row| row["kind"] == "holes")
                                .find(|row| row["features"] == group["features"])
                                .and_then(|row| row["diameter"].as_f64())
                                .expect("counterbore pilot");
                            (q + Point2::new(radius.midpoint(pilot / 2.0), 0.0), floor)
                        }
                        "tap" => {
                            let pilot = operation.overrides["tap_drill_mm"].as_f64().unwrap();
                            let lead = operation.overrides["tap_lead_mm"].as_f64().unwrap();
                            (
                                q + Point2::new(radius.midpoint(pilot / 2.0), 0.0),
                                floor + lead,
                            )
                        }
                        _ => (q, floor),
                    };
                    let bottom = chart.lift(floor_probe, expected_floor).unwrap().point;
                    let depth_error = gate::signed_thickness(stock, bottom, axis)
                        .unwrap()
                        .unwrap_or_else(|| {
                            panic!("{}: no retained floor at {bottom:?}", operation.name)
                        });
                    max_depth_error = max_depth_error.max(depth_error.abs());
                } else {
                    let exit = chart.lift(q, floor + SPACING).unwrap().point;
                    assert!(
                        !stock.contains(exit.to_array(), f64::INFINITY),
                        "{name}: blocked hole exit at {exit:?}"
                    );
                }
                holes += 1;
            }
        }
    }
    assert!(holes > 0);
    assert!(
        max_diameter_error <= 2. * case.tolerance_mm + 4. * SPACING,
        "{name}: {max_diameter_error} mm diameter error"
    );
    assert!(
        max_depth_error <= case.tolerance_mm + 2. * SPACING,
        "{name}: {max_depth_error} mm depth error"
    );
    let metrics = replay.measure(&case, SPACING).unwrap();
    for verdict in gate::standard_gates(&case, &metrics) {
        assert!(verdict.pass, "{name}: {verdict:?}");
    }
    json!({"selected_holes":holes,"posted_bytes":posted_bytes,"cycle_words":words,
        "max_diameter_error_mm":max_diameter_error,"max_depth_error_mm":max_depth_error,
        "gouge_max_mm":metrics.gouge_max_mm,"collisions":metrics.collisions.len(),
        "removed_volume_mm3":metrics.removed_volume_mm3})
}

fn assert_setup_sheet(
    name: &str,
    program: &SetupProgram,
    posted: &tcp::Posted,
    names: &BTreeMap<String, String>,
) {
    let file = format!("{name}-{}.ngc", program.setup);
    let mut ops = Vec::new();
    let mut sections = Vec::new();
    for (i, path) in program.toolpaths.iter().enumerate() {
        ops.push(json!({"id":path.op.0,"name":names[&path.op.0],"kind":"holes","n":i+1,"status":"planned"}));
        let lines: Vec<_> = posted
            .move_lines
            .iter()
            .filter(|row| row.operation == i)
            .filter_map(|row| row.lines)
            .collect();
        sections.push(json!({"op":path.op.0,"setup":program.setup,"file":file,
            "startLine":lines.first().unwrap().first,"endLine":lines.last().unwrap().last}));
    }
    let report: ReportInput = serde_json::from_value(json!({
        "job":{"file":{"name":format!("{name}.step")},"setups":[{"id":program.setup,"wcs":program.work_offset,"ops":ops}]},
        "post":{"files":[{"name":file,"setup":program.setup}],"sections":sections},"programs":{file:posted.text},
    })).unwrap();
    assert_eq!(build_model(&report).total_ops, program.toolpaths.len());
}

fn save_job(directory: &Path, name: &str, part: &Part, plan: &Planned) {
    fs::create_dir_all(directory).unwrap();
    let job = &plan.job;
    let setup = &plan.plan["setups"][0];
    let stock = job.stock.bounds(part.bbox).unwrap();
    let draft = json!({
        "format":"chipwise-workbench","version":1,"sample":name,
        "file":{"name":job.step.filename,"sha256":part.sha256},
        "job":{"engine":job,"settings":{
            "material":job.material,"machine":{"profileId":job.machine,"rigidTap":true},
            "post":job.postprocessor,"coolant":job.coolant,"wcs":setup["work_offset"],
            "origin":{"custom":setup["origin_model"]},
            "stock":{"mode":"explicit","min":stock.min,"max":stock.max},"workholding":"none",
            "prefs":job.prefs,"tools":job.tools,"simulation":{"tolerance":job.finish_tolerance_mm},
        },"fixtures":{"items":[]}}
    });
    fs::write(
        directory.join(format!("{name}.job.json")),
        serde_json::to_vec_pretty(job).unwrap(),
    )
    .unwrap();
    fs::write(
        directory.join(format!("{name}.chipwise.json")),
        serde_json::to_vec_pretty(&draft).unwrap(),
    )
    .unwrap();
}
