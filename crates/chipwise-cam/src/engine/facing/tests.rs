use crate::{Operation, spec::OpKind};
use std::{collections::BTreeMap, fs, path::Path, time::Instant};

use chipwise_camcheck::{Case, Fixture, ToolDefinition, gate::standard_gates, posted::PostedCase};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Point2, Unit3, Vec3, tolerance::ToleranceBudget};
use chipwise_post::tcp;
use chipwise_toolpath::{MoveKind, Span, Toolpath, ValidateOptions};
use serde_json::json;

use super::*;
use crate::{
    Job, Part as StepPart, Planned, Planner, Setup as JobSetup, SetupProgram, analyse_step, chain,
    effective_tool_library,
    engine::{NextRegistry, environment},
};

mod stock;

const SAMPLE: &[u8] = include_bytes!("../../../../../cam/fixtures/step-units/cube-mm.step");

#[test]
fn production_facing_uses_the_bottom_mount() {
    let part = analyse_step(SAMPLE).unwrap();
    let job = Job {
        setups: vec![JobSetup {
            id: "bottom".into(),
            axes: crate::SetupAxes::facing("bottom").unwrap(),
            fixture_program: true,
            ..JobSetup::default()
        }],
        ..Job::default()
    };
    let mut planner = Planner::default();
    let mut job = planner
        .outline(&part, job, NextRegistry::production())
        .unwrap()
        .job;
    let facing = job
        .operations
        .iter_mut()
        .find(|op| op.setup == "bottom" && op.kind == OpKind::Facing)
        .expect("bottom facing suggestion");
    facing.overrides.insert(
        "heights".into(),
        json!({"clearance": {"from":"stockTop","offset":23.}}),
    );
    let planned = planner.plan_preview(&part, job).unwrap();
    let path = &planned.programs[0]
        .toolpaths
        .first()
        .unwrap_or_else(|| panic!("No bottom-facing path: {:?}", planned.operation_outcomes));
    let Some(crate::intent::Target::Facing(goal)) = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == path.op.0)
        .and_then(|outcome| outcome.intent())
        .map(|intent| &intent.target)
    else {
        panic!("expected bottom facing intent")
    };
    let to_chart = goal.frame.frame.inverse();
    assert_eq!(goal.frame.axis, Unit3::new(-Vec3::Z).unwrap());
    assert!(goal.selection.is_none());
    assert!(goal.stock_top_z > goal.cut_z);
    let mut cuts = 0;
    for (axis, movement) in cut_moves(path) {
        assert_eq!(axis, Unit3::new(-Vec3::Z).unwrap());
        assert!((movement.curve.start().z - part.bbox.min[2]).abs() < 1e-8);
        for tip in [movement.curve.start(), movement.curve.end()] {
            let local = to_chart.apply_point(PointIn::new(tip)).into_inner();
            assert!((local.z - goal.cut_z).abs() < 1e-8);
        }
        cuts += 1;
    }
    assert!(cuts > 0);
    let setup = &planned.plan["setups"][0];
    let top = setup["stock"]["max"][2].as_f64().unwrap();
    assert_eq!(goal.stock_top_z, top);
    let zero = setup["origin_model"][2].as_f64().unwrap();
    for pose in [path.start_pose().unwrap(), path.end_pose().unwrap()] {
        assert!((zero - pose.tip.z - top - 23.).abs() < 1e-6);
    }

    let mut job = planned.job;
    let finish = job
        .operations
        .iter_mut()
        .find(|op| op.setup == "bottom" && op.name.starts_with("Finish top face"))
        .unwrap();
    assert!(!finish.enabled);
    finish.enabled = true;
    let with_finish = planner
        .outline(&part, job, NextRegistry::production())
        .unwrap();
    let facing = with_finish
        .job
        .operations
        .iter()
        .find(|op| op.setup == "bottom" && op.kind == OpKind::Facing)
        .unwrap();
    assert_eq!(facing.params["bottom_allowance_mm"]["value"], 0.2);
}

#[test]
fn fractional_stepover_uses_the_same_cutting_calculation_as_millimetres() {
    let part = analyse_step(SAMPLE).unwrap();
    let mut planner = Planner::default();
    let mut job = planner
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    let index = job
        .operations
        .iter()
        .position(|op| op.kind == OpKind::Facing)
        .unwrap();
    let id = job.operations[index].id.clone();
    job.operations[index]
        .overrides
        .insert("stepover_fraction".into(), json!(0.4));
    let fractional = planner.plan_preview(&part, job.clone()).unwrap();

    // The default 25 mm tool cuts with 10 mm programmed engagement. Explicit
    // millimetres take precedence even when a stale fraction is out of range.
    job.operations[index]
        .overrides
        .insert("stepover_fraction".into(), json!(1.01));
    job.operations[index]
        .overrides
        .insert("stepover_mm".into(), json!(10.0));
    let explicit = planner.plan_preview(&part, job.clone()).unwrap();
    for planned in [&fractional, &explicit] {
        let facing = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == id)
            .unwrap();
        assert_eq!(facing.calculated.as_ref().unwrap()["tool"], "fm25");
        assert_eq!(facing.calculated.as_ref().unwrap()["stepover_mm"], 10.0);
        assert_eq!(facing.params["stepover_mm"]["value"], 10.0);
    }
    let registry = NextRegistry::production();
    assert_eq!(
        registry.plan_operation(&fractional, &id).unwrap(),
        registry.plan_operation(&explicit, &id).unwrap()
    );

    job.operations[index].overrides.remove("stepover_mm");
    let invalid = planner.plan_preview(&part, job).unwrap();
    assert!(
        registry
            .plan_operation(&invalid, &id)
            .unwrap_err()
            .to_string()
            .contains("Facing stepover fraction must be greater than zero and at most one")
    );
}

#[test]
#[ignore = "STEP sample plans and volumetric posted replay"]
fn production_facing_samples() {
    for (sample, step) in [
        (
            "bracket",
            &include_bytes!("../../../../../cam/samples/bracket.step")[..],
        ),
        (
            "manifold",
            &include_bytes!("../../../../../cam/samples/manifold.step")[..],
        ),
        (
            "mold",
            &include_bytes!("../../../../../cam/samples/mold.step")[..],
        ),
    ] {
        let filename = format!("{sample}.step");
        let part = analyse_step(step).unwrap();
        let mut planner = Planner::default();
        let mut job = Job {
            setups: vec![JobSetup::default()],
            ..Job::default()
        };
        job.step.filename.clone_from(&filename);
        let initial = planner
            .plan_preview_with_registry(&part, job, &NextRegistry::default())
            .unwrap();
        let mut job = initial.job;
        for op in &mut job.operations {
            op.enabled = op.kind == OpKind::Facing;
        }
        let start = Instant::now();
        let planned = planner.plan_preview(&part, job.clone()).unwrap();
        let plan_ms = start.elapsed().as_secs_f64() * 1000.0;
        let program = &planned.programs[0];
        assert_eq!(
            program.toolpaths.len(),
            1,
            "{sample}: {:?}",
            planned.operation_outcomes
        );
        assert!(
            planned.export.eligible,
            "{sample}: {:?}",
            planned.export.blocking_reasons
        );
        let path = &program.toolpaths[0];
        let operation = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == path.op.0)
            .unwrap();
        let tolerance = planned.job.finish_tolerance_mm;
        path.validate(&ValidateOptions {
            budget: ToleranceBudget::finishing().scaled_to(tolerance).unwrap(),
            ..ValidateOptions::default()
        })
        .unwrap();
        let start = Instant::now();
        let cold = Planner::default().plan_preview(&part, job).unwrap();
        let cold_ms = start.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(path, &cold.programs[0].toolpaths[0]);

        let stock = planned.job.stock.bounds(part.bbox).unwrap();
        let floor = part.bbox.max[2];
        let mut first = BTreeMap::new();
        let mut lowest = f64::INFINITY;
        for (axis, movement) in cut_moves(path) {
            assert_eq!(axis, Unit3::Z);
            let from = movement.curve.start();
            lowest = lowest.min(from.z).min(movement.curve.end().z);
            first.entry(movement.tag.pass.unwrap()).or_insert(from);
        }
        assert!(
            (lowest - floor).abs() <= tolerance,
            "{sample}: floor {floor}, cut {lowest}"
        );
        let min_air = first
            .values()
            .map(|from| {
                let p = Point2::new(from.x, from.y);
                let lo = Point2::new(stock.min[0], stock.min[1]);
                let hi = Point2::new(stock.max[0], stock.max[1]);
                p.distance(p.clamp(lo, hi))
            })
            .fold(f64::INFINITY, f64::min);

        let (posted, case, radius) = post_facing(&part, &planned, program);
        assert!(
            !first.is_empty() && min_air >= radius,
            "{sample}: row air distance {min_air}, radius {radius}"
        );
        assert!(posted.program.text.contains("M3"));
        assert!(!posted.program.decoded_moves.is_empty());
        assert_setup_sheet(
            &planned,
            sample,
            operation,
            case.tools[0].tool_number,
            &posted.program,
        );
        let posted_bytes = posted.program.text.len();

        const SPACING: f64 = 0.25;
        let replay = posted.replay(&case, SPACING).unwrap();
        let metrics = replay.measure(&case, SPACING).unwrap();
        for gate in standard_gates(&case, &metrics) {
            assert!(gate.pass, "{sample}: {gate:?}");
        }
        let sim = &replay.sweep.simulation;
        let mut flatness = 0.0_f64;
        for x in 0..((stock.max[0] - stock.min[0]) / SPACING).ceil() as usize {
            for y in 0..((stock.max[1] - stock.min[1]) / SPACING).ceil() as usize {
                let xy = [
                    stock.min[0] + (x as f64 + 0.5) * SPACING,
                    stock.min[1] + (y as f64 + 0.5) * SPACING,
                ];
                if xy[0] >= stock.max[0] || xy[1] >= stock.max[1] {
                    continue;
                }
                let height = sim.top_z(xy).unwrap();
                flatness = flatness.max((height - floor).abs());
            }
        }
        eprintln!(
            "WP-20 {sample}: plan {plan_ms:.1} ms warm, {cold_ms:.1} ms cold, {} rows, min air {min_air:.5} mm (radius {radius:.5}), floor error {:.6} mm, flatness {flatness:.6} mm, gouge {:.6} mm, {} collisions, {posted_bytes} posted bytes",
            first.len(),
            (lowest - floor).abs(),
            metrics.gouge_max_mm,
            metrics.collisions.len()
        );
        assert!(
            flatness <= tolerance,
            "{sample}: maximum simulated face height error {flatness} mm"
        );
        assert!(
            metrics.gouge_max_mm <= tolerance,
            "{sample}: gouge {} mm",
            metrics.gouge_max_mm
        );
        if let Some(output) = std::env::var_os("CHIPWISE_WP20_JOBS") {
            save_workbench_job(Path::new(&output), sample, &part, &planned.job);
        }
    }
}

// Post the operation sequence as one setup, using the authored blank for
// lowering and for independent NC replay.
fn post_facing(
    part: &StepPart,
    planned: &Planned,
    program: &SetupProgram,
) -> (PostedCase, Case, f64) {
    let env = environment::ProgramGeometry::new(part, &planned.job).unwrap();
    let geometry = planned.plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["id"] == program.setup)
        .unwrap();
    let operations: Vec<_> = program
        .toolpaths
        .iter()
        .map(|path| {
            planned
                .job
                .operations
                .iter()
                .find(|op| op.id == path.op.0)
                .unwrap()
        })
        .collect();
    let ids: Vec<_> = operations.iter().map(|op| op.id.as_str()).collect();
    let fixtures = environment::fixture_meshes(geometry, &ids).unwrap();
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let mut case = Case::from_mesh(
        "facing",
        &planned.job.step.filename,
        env.part,
        StockShape::Box {
            min: stock.min,
            max: stock.max,
        },
    );
    case.tolerance_mm = planned.job.finish_tolerance_mm;
    case.fixtures = fixtures
        .into_iter()
        .map(|fixture| Fixture {
            name: fixture.name,
            mesh: fixture.mesh,
        })
        .collect();
    case.operations = program
        .toolpaths
        .iter()
        .map(|path| chipwise_camcheck::Operation {
            path: path.clone(),
            allowance_mm: program.allowances[&path.op.0],
            target_faces: Vec::new(),
        })
        .collect();

    let mut setup = environment::setup_mount(geometry).unwrap();
    let library =
        environment::import_library(&effective_tool_library(&planned.job).unwrap()).unwrap();
    let path = &program.toolpaths[0];
    let definition = environment::tool_definition(&library, operations[0], &path.tool.0).unwrap();
    for (other_path, op) in program.toolpaths.iter().zip(&operations) {
        // These facing fixtures use one tool assembly for the whole setup.
        assert_eq!(path.tool, other_path.tool);
        assert_eq!(
            definition,
            environment::tool_definition(&library, op, &path.tool.0).unwrap(),
        );
    }
    let holder = library.holder_for(&definition);
    let assembly = environment::assembly(&library, &definition).unwrap();
    let radius = assembly.cutter().profile().max_radius();
    if let Some(gauge) = definition.assembly_gauge_length(holder) {
        setup.gauge_lengths.insert(definition.id.clone(), gauge);
    }
    let number = definition.number.unwrap();
    case.tools.push(ToolDefinition {
        definition: definition.clone(),
        holder: holder.cloned(),
        tool_number: number,
    });

    let fixtures: Vec<_> = case
        .fixtures
        .iter()
        .map(|fixture| chain::FixtureMesh {
            name: &fixture.name,
            mesh: &fixture.mesh,
            clearance_mm: 0.0,
            retract_over: false,
        })
        .collect();
    let allowance = program.allowances.values().copied().fold(0.0, f64::max);
    let scene = chain::clearance_scene(&case.part, &fixtures, allowance).unwrap();
    let lowered = chain::lower(
        chain::LowerInput {
            paths: &program.toolpaths,
            machine: &env.machine,
            setup: &setup,
            tolerance: env.tolerance,
            scene: &scene,
            stock: &env.stock,
            remember: None,
            tools: &BTreeMap::from([(
                path.tool.0.clone(),
                chain::LowerTool {
                    assembly: &assembly,
                    axis_lever_mm: None,
                },
            )]),
        },
        &Default::default(),
    )
    .unwrap();
    drop(scene);

    let options = tcp::Options::default();
    let dialect = tcp::lookup("linuxcnc-tcp").unwrap();
    let assignments = BTreeMap::from([(
        path.tool.0.clone(),
        tcp::ToolAssignment {
            number,
            length_register: number,
            comment: Some(definition.name),
        },
    )]);
    let names = operations
        .iter()
        .map(|op| (op.id.clone(), op.name.clone()))
        .collect();
    let work_offset = serde_json::from_value(json!(program.work_offset)).unwrap();
    let post = || {
        chain::post(
            &lowered,
            chain::PostInput {
                dialect: dialect.as_ref(),
                options: &options,
                assignments: &assignments,
                operation_names: &names,
                work_offset,
                header_comments: &[],
            },
        )
        .unwrap()
    };
    let posted = post();
    assert_eq!(posted.text, post().text);
    let posted = PostedCase::from_program(
        lowered.machine,
        setup,
        lowered.lowered,
        posted,
        BTreeMap::from([(path.tool.0.clone(), assembly.reach())]),
    )
    .unwrap();
    (posted, case, radius)
}

fn cut_moves(path: &Toolpath) -> impl Iterator<Item = (Unit3, &chipwise_toolpath::Move)> {
    path.spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { axis, moves } => {
                Some(moves.iter().map(|movement| (*axis, movement)))
            }
            _ => None,
        })
        .flatten()
        .filter(|(_, movement)| movement.kind == MoveKind::Cut)
}

fn assert_setup_sheet(
    planned: &crate::Planned,
    sample: &str,
    op: &Operation,
    number: u32,
    posted: &tcp::Posted,
) {
    let file = format!("{sample}.ngc");
    let (first, last) = (
        posted.decoded_moves.first().unwrap().line,
        posted.decoded_moves.last().unwrap().line,
    );
    let input = json!({
        "job": {"file": {"name": planned.job.step.filename, "sha256": planned.job.step.sha256},
            "setups": [{"id":op.setup, "wcs":planned.programs[0].work_offset, "ops":[{
                "id":op.id, "name":op.name, "kind":op.kind, "status":op.status,
                "enabled":op.enabled, "toolId":op.tool_ids[0], "toolNumber":number, "params":op.params,
            }]}]},
        "post": {"files":[{"name":file, "setup":op.setup, "lines":posted.text.lines().count(), "bytes":posted.text.len()}],
            "sections":[{"op":op.id, "setup":op.setup, "file":file, "startLine":first, "endLine":last, "toolNumbers":[number]}]},
        "programs": {(file):posted.text},
    });
    let sheet = chipwise_report::build_model(&serde_json::from_value(input).unwrap());
    assert_eq!(sheet.total_ops, 1);
    assert_eq!(sheet.setups[0].ops[0].name, op.name);
    assert!(chipwise_report::render_text(&sheet).contains(&op.name));
}

fn save_workbench_job(output: &Path, sample: &str, part: &StepPart, job: &Job) {
    let file = json!({"name":job.step.filename, "sha256":part.sha256});
    let envelope = json!({
        "format":"chipwise-workbench", "version":1, "file":file, "sample":sample,
        "job": {
            "engine":job,
            "settings": {
                "material":job.material, "machine":{"profileId":job.machine},
                "post":job.postprocessor, "coolant":job.coolant, "wcs":"G54",
                "origin":{"x":"min", "y":"min", "z":"stockTop"},
                "stock":{"mode":"offset", "sides":2.0, "top":1.0, "bottom":1.0},
                "prefs":job.prefs, "tools":job.tools,
                "simulation":{"tolerance":job.finish_tolerance_mm},
            },
            "fixtures":{"items":[]},
        },
    });
    fs::create_dir_all(output).unwrap();
    fs::write(
        output.join(format!("{sample}-facing.chipwise.json")),
        serde_json::to_vec_pretty(&envelope).unwrap(),
    )
    .unwrap();
}

#[test]
fn facing_parameter_errors() {
    super::super::trace::params_tests::assert_param_errors(
        &super::Planner,
        &Value::Null,
        &json!({
            "params": {"floor_z_mm": {"value": -1.}},
            "calculated": {
                "floor_z_mm": -2., "feed_mm_min": 100., "plunge_mm_min": 50.,
                "spindle_rpm": 1000., "pattern": "zigzag", "cut_direction": "climb",
                "stepdown_mm": 1., "stepover_mm": 1., "pass_angle_deg": 0.
            }
        }),
        &[
            (
                json!({"overrides": {"feed_mm_min": "bad"}}),
                "test-op: Facing requires a finite feed_mm_min.",
            ),
            (
                json!({"overrides": {"plunge_mm_min": "bad"}}),
                "test-op: Facing requires a finite plunge_mm_min.",
            ),
            (
                json!({"overrides": {"spindle_rpm": "bad"}}),
                "test-op: Facing requires a finite spindle_rpm.",
            ),
            (
                json!({"overrides": {"feed_mm_min": 0.}}),
                "test-op: Facing feeds and spindle speed must be positive.",
            ),
            (
                json!({"overrides": {"plunge_mm_min": -1.}}),
                "test-op: Facing feeds and spindle speed must be positive.",
            ),
            (
                json!({"overrides": {"spindle_rpm": 0.}}),
                "test-op: Facing feeds and spindle speed must be positive.",
            ),
            (
                json!({
                    "params": {"floor_z_mm": {"value": "bad"}},
                    "calculated": {"floor_z_mm": "bad"}
                }),
                "test-op: Facing requires a finite floor_z_mm.",
            ),
            (
                json!({"overrides": {"pattern": "bad"}}),
                "test-op: Facing pattern must be zigzag or one-way.",
            ),
            (
                json!({"overrides": {"linking": "bad"}}),
                "test-op: Facing linking must be zigzag or one-way.",
            ),
            (
                json!({"overrides": {"linking": null}}),
                "test-op: Facing linking must be zigzag or one-way.",
            ),
            (
                json!({"overrides": {"pattern": "parallel", "linking": "zigzag"}}),
                "test-op: Pattern and linking select different traversals. Set the pattern and clear linking.",
            ),
            (
                json!({"overrides": {"cut_direction": "bad"}}),
                "test-op: Facing cut direction must be climb or conventional.",
            ),
            (
                json!({"overrides": {"stepdown_mm": "bad"}}),
                "test-op: Facing requires a finite stepdown_mm.",
            ),
            (
                json!({"overrides": {"stepover_mm": "bad"}}),
                "test-op: Facing requires a finite stepover_mm.",
            ),
            (
                json!({"overrides": {"pass_angle_deg": "bad"}}),
                "test-op: Facing requires a finite pass_angle_deg.",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad", "spindle_rpm": "bad"}}),
                "test-op: Facing requires a finite feed_mm_min.",
            ),
            (
                json!({"overrides": {"feed_mm_min": 0., "spindle_rpm": "bad"}}),
                "test-op: Facing requires a finite spindle_rpm.",
            ),
            (
                json!({"overrides": {"floor_z_mm": "bad", "pattern": "bad"}}),
                "test-op: Facing pattern must be zigzag or one-way.",
            ),
        ],
    );
}

/// Plans the cube's top facing with `overrides` and returns its cutting moves.
fn facing_cuts(overrides: &[(&str, Value)]) -> (Vec<chipwise_toolpath::Move>, f64) {
    let part = analyse_step(SAMPLE).unwrap();
    let mut planner = Planner::default();
    let mut job = planner
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    let op = job
        .operations
        .iter_mut()
        .find(|op| op.kind == crate::engine::spec::targets::FACING)
        .unwrap();
    let id = op.id.clone();
    for (key, value) in overrides {
        op.overrides.insert((*key).into(), value.clone());
    }
    let planned = planner.plan_preview(&part, job).unwrap();
    let floor = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .and_then(|op| op.params["floor_z_mm"]["value"].as_f64())
        .unwrap();
    let path = NextRegistry::production()
        .plan_operation(&planned, &id)
        .unwrap_or_else(|error| panic!("{overrides:?}: {error}"));
    let cuts = cut_moves(path)
        .map(|(_, movement)| movement.clone())
        .collect();
    (cuts, floor)
}

fn levels(cuts: &[chipwise_toolpath::Move]) -> Vec<f64> {
    let mut levels: Vec<f64> = Vec::new();
    for movement in cuts {
        let z = movement.curve.end().z;
        if (movement.curve.start().z - z).abs() < 1e-9
            && !levels.iter().any(|level| (level - z).abs() < 1e-6)
        {
            levels.push(z);
        }
    }
    levels
}

fn feed(movement: &chipwise_toolpath::Move) -> f64 {
    match movement.feed {
        chipwise_toolpath::Feed::PerMinute(feed) => feed,
        ref other => panic!("unexpected feed {other:?}"),
    }
}

#[test]
fn final_skim_adds_a_level_at_its_own_feed_without_moving_the_floor() {
    let (plain, floor) = facing_cuts(&[]);
    let (skimmed, skim_floor) = facing_cuts(&[
        ("finish_skim_mm", json!(0.3)),
        ("finish_skim_feed_mm_min", json!(321.0)),
    ]);
    assert_eq!(floor, skim_floor);
    let (plain_levels, skim_levels) = (levels(&plain), levels(&skimmed));
    // Toolpaths are in the part frame; the floor setting is in the setup's.
    let bottom = *plain_levels.last().unwrap();
    assert!((skim_levels.last().unwrap() - bottom).abs() < 1e-6);
    // The level above the floor is left 0.3 mm high for the skim.
    let rough = skim_levels[skim_levels.len() - 2];
    assert!((rough - (bottom + 0.3)).abs() < 1e-6, "{skim_levels:?}");
    for movement in &skimmed {
        let at_floor = (movement.curve.end().z - bottom).abs() < 1e-6
            && (movement.curve.start().z - bottom).abs() < 1e-6;
        if at_floor {
            assert_eq!(feed(movement), 321.0);
        } else {
            assert_ne!(feed(movement), 321.0);
        }
    }
    assert!(plain.iter().all(|movement| feed(movement) != 321.0));
    // A zero skim is the same as none.
    let (zero, _) = facing_cuts(&[("finish_skim_mm", json!(0.0))]);
    assert_eq!(zero, plain);
    let (disabled, _) = facing_cuts(&[
        ("finish_skim_enabled", json!(false)),
        ("finish_skim_mm", json!(0.3)),
        ("finish_skim_feed_mm_min", json!(1e9)),
    ]);
    assert_eq!(disabled, plain);
}

#[test]
fn extensions_change_the_swept_area_without_moving_the_floor() {
    let footprint = |cuts: &[chipwise_toolpath::Move]| {
        let mut low = [f64::INFINITY; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        for movement in cuts {
            for point in [movement.curve.start(), movement.curve.end()] {
                for axis in 0..2 {
                    low[axis] = low[axis].min(point[axis]);
                    high[axis] = high[axis].max(point[axis]);
                }
            }
        }
        [high[0] - low[0], high[1] - low[1]]
    };
    let (plain, floor) = facing_cuts(&[("pass_angle_deg", json!(0.0))]);
    let (past, past_floor) =
        facing_cuts(&[("pass_angle_deg", json!(0.0)), ("run_past_mm", json!(8.0))]);
    let (overlap, overlap_floor) = facing_cuts(&[
        ("pass_angle_deg", json!(0.0)),
        ("edge_overlap_mm", json!(9.0)),
    ]);
    assert_eq!(floor, past_floor);
    assert_eq!(floor, overlap_floor);
    let (plain, past, overlap) = (footprint(&plain), footprint(&past), footprint(&overlap));
    // Rows run along X: running past the stock lengthens them, overlap
    // reaches further across.
    assert!(past[0] > plain[0] + 1.0, "{plain:?} -> {past:?}");
    assert!((past[1] - plain[1]).abs() < 1e-6, "{plain:?} -> {past:?}");
    assert!(overlap[1] > plain[1] + 1.0, "{plain:?} -> {overlap:?}");
}

#[test]
fn a_skim_deeper_than_the_stepdown_is_refused() {
    let part = analyse_step(SAMPLE).unwrap();
    let mut planner = Planner::default();
    let mut job = planner
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    let op = job
        .operations
        .iter_mut()
        .find(|op| op.kind == crate::engine::spec::targets::FACING)
        .unwrap();
    let id = op.id.clone();
    op.overrides.insert("stepdown_mm".into(), json!(1.0));
    op.overrides.insert("finish_skim_mm".into(), json!(1.5));
    let planned = planner.plan_preview(&part, job).unwrap();
    let error = NextRegistry::production()
        .plan_operation(&planned, &id)
        .unwrap_err()
        .to_string();
    assert!(error.contains("no deeper than the stepdown"), "{error}");
}
