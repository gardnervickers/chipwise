use std::{collections::BTreeMap, fs, path::Path, time::Instant};

use chipwise_camcheck::{Case, Fixture, Operation, ToolDefinition, gate, posted::PostedCase};
use chipwise_camcore::chart::{Chart, ChartGeometry};
use chipwise_geom::{Curve3, Point3, Rigid, Unit3, Vec3};
use chipwise_kinematics::lower::LowerControl;
use chipwise_post::tcp;
use chipwise_report::{ReportInput, build_model, render_text};
use chipwise_sim::stock::StockShape;
use chipwise_toolpath::{MoveKind, Span, ValidateOptions};
use serde_json::{Value, json};

use super::{Lead, boundaries, lead, profile_start};
use crate::{
    Job, Part, Planned, Planner, Setup, SetupProgram, analyse_step, chain, effective_tool_library,
    engine::{
        NextRegistry,
        environment::{
            ProgramGeometry, assembly, fixture_meshes, import_library, setup_mount, tool_definition,
        },
    },
};

const CASES: [(&str, &[u8]); 3] = [
    (
        "bracket",
        include_bytes!("../../../../../cam/samples/bracket.step"),
    ),
    (
        "manifold",
        include_bytes!("../../../../../cam/samples/manifold.step"),
    ),
    (
        "mold",
        include_bytes!("../../../../../cam/samples/mold.step"),
    ),
];
const SPACING: f64 = 0.5;
const CUBE: &[u8] = include_bytes!("../../../../../cam/fixtures/step-units/cube-mm.step");

#[test]
fn bulges_and_explicit_start_are_in_the_setup_chart() {
    let geometry = json!({
        "outer":[[0.,0.,0.],[8.,0.,1.],[8.,5.,0.],[0.,5.,1.]]
    });
    let boundary = boundaries(&geometry, &Value::Null, 0.01).unwrap().remove(0);
    let entry = json!({"start_xy_mm":[4.,0.]});
    let point = profile_start(&Value::Null, &entry).unwrap().unwrap();
    let boundary = boundary.with_start_near(point, 0.01).unwrap();
    assert_eq!(boundary.contour.segments()[0].from(), point);
    assert!(boundary.contour.to_bulges().iter().any(|v| v[2] != 0.));
}

#[test]
fn lead_size_zero_disables_the_legacy_lead() {
    let settings = json!({"lead_in_mm": 0.});
    assert_eq!(
        lead(&settings, &Value::Null, "lead_in").unwrap(),
        Lead::None
    );
    for kind in [json!(true), json!("arc"), json!("line")] {
        let settings = json!({"lead_in_type":kind, "lead_in_mm":0.});
        assert!(lead(&settings, &Value::Null, "lead_in").is_err());
    }
    let entry = json!({"lead_in":{"kind":"arc", "size_mm":1.5}});
    assert_eq!(
        lead(&Value::Null, &entry, "lead_in").unwrap(),
        Lead::Arc(1.5)
    );
}

#[test]
fn bottom_setup_profiles_along_its_mounted_axis() {
    let part = analyse_step(CUBE).unwrap();
    let job = Job {
        setups: vec![Setup {
            id: "bottom".into(),
            side: "bottom".into(),
            ..Setup::default()
        }],
        ..Job::default()
    };
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let [program] = planned.programs.as_slice() else {
        panic!("expected a single bottom setup");
    };
    let profile = planned
        .job
        .operations
        .iter()
        .find(|operation| operation.kind == "outside_profile")
        .expect("bottom profile operation");
    let Some(path) = program
        .toolpaths
        .iter()
        .find(|path| path.op.0 == profile.id)
    else {
        panic!("missing bottom profile: {:?}", planned.operation_outcomes);
    };
    let mut axes = path.spans.iter().filter_map(|span| match span {
        Span::ConstantAxis { axis, moves } if moves.iter().any(|m| m.kind == MoveKind::Cut) => {
            Some(axis)
        }
        _ => None,
    });
    assert_eq!(axes.next(), Some(&Unit3::NEG_Z));
    assert!(axes.all(|axis| *axis == Unit3::NEG_Z));
}

#[test]
#[ignore = "STEP sample import and full posted contour replay"]
fn samples_profile_through_the_app() {
    let directory = std::env::var_os("CHIPWISE_CONTOUR_SAMPLE_OUT");
    let mut evidence = Vec::new();
    for (name, step) in CASES {
        let part = analyse_step(step).unwrap();
        let mut planner = Planner::default();
        let job = Job {
            setups: vec![Setup::default()],
            ..Job::default()
        };
        let mut baseline = planner
            .plan_preview_with_registry(&part, job, &NextRegistry::default())
            .unwrap();
        baseline.job.step.filename = format!("{name}.step");
        let mut total = 0;
        for operation in &mut baseline.job.operations {
            operation.enabled = operation.kind == "outside_profile";
            total += usize::from(operation.enabled);
        }
        assert!(total > 0, "{name} has no resolved exterior profile");
        let started = Instant::now();
        let planned = planner.plan_preview(&part, baseline.job).unwrap();
        let plan_ms = started.elapsed().as_secs_f64() * 1000.;
        eprintln!("{name}: {plan_ms:.3} ms plan");
        assert!(
            planned.export.eligible,
            "{name}: {:?}",
            planned.export.blocking_reasons
        );
        assert_eq!(
            planned
                .programs
                .iter()
                .map(|p| p.toolpaths.len())
                .sum::<usize>(),
            total,
            "{name}: {:?}",
            planned.operation_outcomes
        );
        for program in planned.programs.iter().filter(|p| !p.toolpaths.is_empty()) {
            evidence.push(replay_program(name, &part, &planned, program, plan_ms));
        }
        if let Some(directory) = &directory {
            save_workbench_job(Path::new(directory), name, &part, &planned);
        }
    }
    if let Some(directory) = directory {
        fs::write(
            Path::new(&directory).join("workbench-samples.json"),
            serde_json::to_vec_pretty(&json!({"schema_version":1,"samples":evidence})).unwrap(),
        )
        .unwrap();
    }
}

fn replay_program(
    name: &str,
    part: &Part,
    planned: &Planned,
    program: &SetupProgram,
    plan_ms: f64,
) -> Value {
    let resolved = planned.plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["id"] == program.setup)
        .unwrap();
    let env = ProgramGeometry::new(part, &planned.job).unwrap();
    let library = import_library(&effective_tool_library(&planned.job).unwrap()).unwrap();
    let mut setup = setup_mount(resolved).unwrap();
    let mut tools = BTreeMap::new();
    let mut assignments = BTreeMap::new();
    let mut names = BTreeMap::new();
    let mut expected_arcs = 0;
    let mut cut_move_count = 0;
    let mut point_count = 0;
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let mut case = Case::from_mesh(
        format!("contour/{name}/{}", program.setup),
        name,
        env.part.clone(),
        StockShape::Box {
            min: stock.min,
            max: stock.max,
        },
    );
    case.tolerance_mm = planned.job.finish_tolerance_mm;
    let ids: Vec<_> = program
        .toolpaths
        .iter()
        .map(|path| path.op.0.as_str())
        .collect();
    let fixtures = fixture_meshes(resolved, &ids).unwrap();
    case.fixtures = fixtures
        .iter()
        .map(|fixture| Fixture {
            name: fixture.name.clone(),
            mesh: fixture.mesh.clone(),
        })
        .collect();
    let fixtures: Vec<_> = fixtures.iter().map(|fixture| fixture.as_mesh()).collect();
    let scene = chain::clearance_scene(&env.part, &fixtures, 0.).unwrap();
    let mut resolved_targets = Vec::new();
    for path in &program.toolpaths {
        let operation = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == path.op.0)
            .unwrap();
        let target = resolved["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|target| target["id"] == operation.id)
            .unwrap();
        let floor = operation.params["floor_z_mm"]["value"].as_f64().unwrap();
        let chart = chart_for_setup(resolved);
        let cuts = path
            .spans
            .iter()
            .filter_map(|span| match span {
                Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .filter(|movement| movement.kind == MoveKind::Cut)
            .collect::<Vec<_>>();
        let floor_reached = cuts
            .iter()
            .flat_map(|m| [m.curve.start(), m.curve.end()])
            .map(|p| {
                let m = setup.work_from_part;
                Vec3::new(m[8], m[9], m[10]).dot(p) + m[11]
            })
            .min_by(f64::total_cmp)
            .unwrap();
        assert!(
            (floor_reached - floor).abs() <= 1e-8,
            "{name} {operation:?}"
        );
        let target_has_arcs = boundaries(target, &Value::Null, env.tolerance.total())
            .unwrap()
            .iter()
            .flat_map(|b| b.contour.to_bulges())
            .any(|v| v[2] != 0.);
        let canonical_arcs = cuts
            .iter()
            .filter(|m| matches!(m.curve, Curve3::Arc { .. }))
            .count();
        assert!(
            !target_has_arcs || canonical_arcs > 0,
            "{name} lost boundary arcs"
        );
        expected_arcs += canonical_arcs;
        cut_move_count += cuts.len();
        point_count += path
            .spans
            .iter()
            .map(|span| match span {
                Span::ConstantAxis { moves, .. } => moves.len() + 1,
                Span::Simultaneous { samples, .. } => samples.len(),
                Span::Cycle { holes, .. } => holes.len(),
                Span::Reposition { .. } => 2,
                Span::Event(_) => 0,
            })
            .sum::<usize>();
        let tool = tool_definition(&library, operation, &path.tool.0).unwrap();
        let assembly = assembly(&library, &tool).unwrap();
        path.validate(&ValidateOptions {
            budget: env.tolerance,
            axis_lever: assembly.reach(),
            ..ValidateOptions::default()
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
        if !tools.contains_key(&tool.id) {
            case.tools.push(ToolDefinition {
                holder: library.holder_for(&tool).cloned(),
                definition: tool.clone(),
                tool_number: number,
            });
        }
        tools.insert(tool.id.clone(), assembly);
        names.insert(operation.id.clone(), operation.name.clone());
        case.operations.push(Operation {
            path: path.clone(),
            allowance_mm: 0.,
            target_faces: vec![],
        });
        resolved_targets.push((target, chart, floor));
    }
    let lower_tools = tools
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
    assert!(
        posted.checks.arcs >= expected_arcs,
        "{name} lost posted arcs"
    );
    assert_eq!(
        posted
            .text
            .lines()
            .filter(|line| {
                line.split_whitespace()
                    .any(|word| matches!(word, "G2" | "G3"))
            })
            .count(),
        posted.checks.arcs,
    );
    assert!(posted.text.contains("M3"));
    assert_setup_sheet(name, program, &posted, &names);

    let post = PostedCase::from_program(
        lowering.machine,
        setup,
        lowering.lowered,
        posted,
        tools
            .iter()
            .map(|(id, assembly)| (id.clone(), assembly.reach()))
            .collect(),
    )
    .unwrap();
    let replay = post.replay(&case, SPACING).unwrap();
    let metrics = replay.measure(&case, SPACING).unwrap();
    let gates = gate::standard_gates(&case, &metrics);
    for gate in &gates {
        assert!(gate.pass, "{name}: {gate:?}");
    }
    assert!(metrics.gouge_max_mm <= case.tolerance_mm);
    assert!(metrics.removed_volume_mm3 > 0.);
    let deviation_limit = case.tolerance_mm + 2. * SPACING;
    let mut wall_max = 0_f64;
    let mut floor_max = 0_f64;
    let mut probes = 0;
    for (target, chart, floor) in resolved_targets {
        let wall_depth = floor + 2. * SPACING;
        let axis = chart
            .nominal_axis(chipwise_geom::Point2::ZERO, wall_depth)
            .unwrap();
        for boundary in boundaries(target, &Value::Null, env.tolerance.total()).unwrap() {
            for segment in boundary.contour.segments() {
                let point = segment.point_at(0.5);
                let tangent = segment.tangent_at(0.5).unwrap();
                let wall = chart.lift(point, wall_depth).unwrap().point;
                let travel = chart
                    .lift_tangent(point, wall_depth, tangent)
                    .unwrap()
                    .get();
                let left = axis.get().cross(travel);
                let outward = Unit3::new(if boundary.contour.is_ccw() {
                    -left
                } else {
                    left
                })
                .unwrap();
                if segment.length() <= 2. * SPACING {
                    continue;
                }
                let floor_probe =
                    chart.lift(point, floor).unwrap().point + outward.get() * (2. * SPACING);
                let bounds_contain =
                    |p: Point3| (0..3).all(|i| stock.min[i] <= p[i] && p[i] <= stock.max[i]);
                if !bounds_contain(floor_probe) {
                    continue;
                }
                let wall_error = gate::signed_thickness(&replay.sweep.simulation, wall, outward)
                    .unwrap()
                    .unwrap_or(f64::INFINITY)
                    .abs();
                let floor_error =
                    gate::signed_thickness(&replay.sweep.simulation, floor_probe, axis)
                        .unwrap()
                        .unwrap_or(f64::INFINITY)
                        .abs();
                wall_max = wall_max.max(wall_error);
                floor_max = floor_max.max(floor_error);
                probes += 1;
            }
        }
    }
    eprintln!(
        "{name}/{}: {cut_move_count} cut moves, {} arcs, {} bytes, gouge {:.5} mm, wall {wall_max:.5} mm, floor {floor_max:.5} mm ({probes} probes, limit {deviation_limit:.3} mm), {} collisions",
        program.setup,
        post.program.checks.arcs,
        post.program.text.len(),
        metrics.gouge_max_mm,
        metrics.collisions.len(),
    );
    assert!(probes > 0, "{name}: no target wall or floor probes");
    assert!(wall_max <= deviation_limit, "{name}: wall error {wall_max}");
    assert!(
        floor_max <= deviation_limit,
        "{name}: floor error {floor_max}"
    );
    json!({
        "case_id":case.id,
        "setup":program.setup,
        "plan_time_ms":(plan_ms * 1000.).round() / 1000.,
        "plan_target_ms":1000.,
        "spacing_mm":SPACING,
        "tolerance_mm":case.tolerance_mm,
        "deviation_limit_mm":deviation_limit,
        "point_count":point_count,
        "cut_move_count":cut_move_count,
        "sweep_move_count":metrics.sweep_move_count,
        "posted_arcs":post.program.checks.arcs,
        "posted_bytes":post.program.text.len(),
        "cycle_time_s":post.lowered.total_time_s,
        "gouge_max_mm":metrics.gouge_max_mm,
        "gouge_volume_mm3":metrics.gouge_volume_mm3,
        "removed_volume_mm3":metrics.removed_volume_mm3,
        "collision_count":metrics.collisions.len(),
        "wall_max_abs_mm":wall_max,
        "floor_max_abs_mm":floor_max,
        "wall_and_floor_probes":probes,
        "gates":gates,
    })
}

fn chart_for_setup(resolved: &Value) -> chipwise_camcore::chart::PlaneChart {
    let mount = setup_mount(resolved).unwrap();
    let origin: [f64; 3] = serde_json::from_value(resolved["origin_model"].clone()).unwrap();
    let [x, y] = [0, 4].map(|i| {
        let rows = &mount.work_from_part;
        Unit3::new(Vec3::new(rows[i], rows[i + 1], rows[i + 2])).unwrap()
    });
    chipwise_camcore::chart::PlaneChart::new(
        Rigid::from_axes(Point3::from_array(origin), x, y, 1e-9).unwrap(),
    )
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
        let name = &names[&path.op.0];
        ops.push(json!({"id":path.op.0,"name":name,"kind":"contour","n":i+1,"status":"planned"}));
        let mut lines = posted
            .move_lines
            .iter()
            .filter(|m| m.operation == i)
            .filter_map(|m| m.lines);
        let first = lines.next().unwrap();
        let last = lines.next_back().unwrap_or(first);
        sections.push(json!({
            "op":path.op.0,"setup":program.setup,"file":file,
            "startLine":first.first,"endLine":last.last,
        }));
    }
    let input: ReportInput = serde_json::from_value(json!({
        "job":{"file":{"name":format!("{name}.step")},"setups":[{"id":program.setup,"wcs":program.work_offset,"ops":ops}]},
        "post":{"files":[{"name":file,"setup":program.setup}],"sections":sections},
        "programs":{file:posted.text},
    })).unwrap();
    let sheet = build_model(&input);
    assert_eq!(sheet.total_ops, program.toolpaths.len());
    let text = render_text(&sheet);
    for name in names.values() {
        assert!(text.contains(name), "{text}");
    }
}

fn save_workbench_job(directory: &Path, name: &str, part: &Part, plan: &Planned) {
    fs::create_dir_all(directory).unwrap();
    let job = &plan.job;
    let setup = &plan.plan["setups"][0];
    let stock = job.stock.bounds(part.bbox).unwrap();
    let draft = json!({
        "format":"chipwise-workbench", "version":1, "sample":name,
        "file":{"name":job.step.filename,"sha256":part.sha256},
        "job":{
            "engine":job,
            "settings":{
                "material":job.material,"machine":{"profileId":job.machine},
                "post":job.postprocessor,"coolant":job.coolant,"wcs":setup["work_offset"],
                "origin":{"custom":setup["origin_model"]},
                "stock":{"mode":"explicit","min":stock.min,"max":stock.max},
                "workholding":job.effective_workholding(job.setups.first()),
                "prefs":job.prefs,"tools":job.tools,
                "simulation":{"tolerance":job.finish_tolerance_mm},
            },
            "fixtures":{"items":[]},
        },
    });
    fs::write(
        directory.join(format!("{name}-contour.chipwise.json")),
        serde_json::to_vec_pretty(&draft).unwrap(),
    )
    .unwrap();
}
