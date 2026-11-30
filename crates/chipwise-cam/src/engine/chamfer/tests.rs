use std::{collections::BTreeMap, fs, path::Path};

use chipwise_camcheck::{
    Case, Fixture, Operation as CheckOperation, ToolDefinition, gate, posted::PostedCase,
};
use chipwise_geom::{Curve3, tolerance::ToleranceBudget};
use chipwise_post::tcp;
use chipwise_sim::stock::StockShape;
use chipwise_toolpath::ValidateOptions;

use crate::{
    Job, OperationPlanningSource, OperationTargets, Part, Planned, Planner as AppPlanner, Setup,
    Stock, analyse_step, chain, effective_tool_library,
    engine::{NextRegistry, environment},
};

use super::*;

const BRACKET: &[u8] = include_bytes!("../../../../../cam/samples/bracket.step");
const MANIFOLD: &[u8] = include_bytes!("../../../../../cam/samples/manifold.step");
const MOLD: &[u8] = include_bytes!("../../../../../cam/samples/mold.step");

#[test]
fn chamfer_adapter_preserves_analytics_and_incident_faces() {
    let chart = PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 1e-9).unwrap());
    let selection = Selection {
        target: Target::Faces(vec![FaceId(6)]),
        ..Selection::default()
    };
    let geometry = json!({"top_z":2.0,"modeled":true,"width":0.5,"angle":45.0,"chamfer_paths":[
        {"edge_id":"1","start":[0.,0.],"end":[1.,0.],"arc":null,"faces":[1,2]},
        {"edge_id":"2","start":[1.,0.],"end":[1.,0.],"arc":[[0.,0.],-std::f64::consts::TAU],"faces":[3,6]}
    ]});
    let (paths, notes) = resolved_edges(&geometry, &chart, &selection).unwrap();
    assert!(notes.is_empty());
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0].id, "2");
    assert!((paths[0].curve.sweep() + std::f64::consts::TAU).abs() < 1e-9);
    let bevel = paths[0].modeled.unwrap();
    assert_eq!(bevel.width, 0.5);
    assert!((bevel.depth - 0.5).abs() < 1e-9);

    let mut sharp = geometry;
    sharp["modeled"] = json!(false);
    let (paths, notes) = resolved_edges(&sharp, &chart, &selection).unwrap();
    assert!(paths.is_empty());
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].reason, SkipReason::MissingRetainedBevel);
    assert!(notes[0].at.distance(Point3::new(-1., 0., 2.)) < 1e-9);
}

#[test]
#[ignore = "STEP samples and independently decoded replay"]
fn chamfer_workbench_samples() {
    let mut evidence = Vec::new();
    let mut over_budget = Vec::new();
    for (name, step) in [("bracket", BRACKET), ("manifold", MANIFOLD), ("mold", MOLD)] {
        let part = analyse_step(step).unwrap();
        let mut job = Job {
            stock: Stock::Offsets {
                min: [0.; 3],
                max: [0., 0., 0.5],
            },
            setups: vec![Setup::default()],
            ..Job::default()
        };
        // The outside faces begin on size. Facing removes the authored axial
        // allowance, so the chamfer planner reads the committed snapshot.
        job.prefs.keep_operation_order = true;
        let mut job = AppPlanner::default()
            .plan_preview_with_registry(&part, job, &NextRegistry::default())
            .unwrap()
            .job;
        job.step.filename = format!("{name}.step");
        let chosen = job
            .operations
            .iter()
            .find(|op| op.kind == "edge_chamfer")
            .map(|op| op.id.clone());
        for op in &mut job.operations {
            op.enabled = op.kind == "facing" || chosen.as_ref() == Some(&op.id);
        }
        let setup_id = job.setups[0].id.clone();
        let id = chosen.unwrap_or_else(|| {
            job.add_operation(
                "deburr",
                &setup_id,
                OperationTargets::default(),
                None,
                Default::default(),
            )
            .unwrap()
        });
        let mut planner = AppPlanner::default();
        let planned = planner.plan_with_final_stock(&part, job).unwrap();
        let outcome = planned
            .operation_outcomes
            .iter()
            .find(|outcome| outcome["id"] == id)
            .unwrap();
        let timing = outcome.planning.expect("fresh chamfer attempt");
        assert_eq!(timing.source, OperationPlanningSource::Planned);
        if timing.time_ms >= 1_000.0 {
            over_budget.push((name, timing.time_ms));
        }
        if timing.time_ms > 250.0 {
            eprintln!("{name} chamfer exceeded 250 ms: {:.3} ms", timing.time_ms);
        }
        let program = &planned.programs[0];
        assert!(program.toolpaths.iter().any(|path| path.op.0 != id));
        assert!(planned.committed_stock.is_some());
        let replay = if let Some(path) = program.toolpaths.iter().find(|path| path.op.0 == id) {
            assert!(path.cutting_length() > 0.0);
            replay(&part, &planned, name, &id)
        } else {
            assert_ne!(name, "bracket", "modeled chamfer has no path: {outcome:?}");
            assert_eq!(outcome["status"], "skipped", "{outcome:?}");
            Value::Null
        };
        let skips = outcome["chamfer_notes"].as_array().map_or(0, Vec::len);
        eprintln!(
            "{name}: {:.3} ms, {} skip notes, {replay}",
            timing.time_ms, skips
        );
        evidence.push(
            json!({"sample":name,"status":outcome["status"],"cold_plan_ms":timing.time_ms,
            "job_tolerance_mm":planned.job.finish_tolerance_mm,"skip_notes":skips,"replay":replay}),
        );
        if let Some(dir) = std::env::var_os("CHIPWISE_CHAMFER_SAMPLE_OUT") {
            save_job(Path::new(&dir), name, &part, &planned.job);
        }
    }
    if let Some(dir) = std::env::var_os("CHIPWISE_CHAMFER_SAMPLE_OUT") {
        fs::write(
            Path::new(&dir).join("workbench-samples.json"),
            serde_json::to_string_pretty(&json!({"samples":evidence})).unwrap() + "\n",
        )
        .unwrap();
    }
    assert!(
        over_budget.is_empty(),
        "cold sample plans exceeded 1000 ms: {over_budget:?}"
    );
}

fn replay(part: &Part, planned: &Planned, name: &str, chamfer_id: &str) -> Value {
    let program = &planned.programs[0];
    let resolved = &planned.plan["setups"][0];
    let env = environment::ProgramGeometry::new(part, &planned.job).unwrap();
    let library =
        environment::import_library(&effective_tool_library(&planned.job).unwrap()).unwrap();
    let mut setup = environment::setup_mount(resolved).unwrap();
    let ids: Vec<_> = program
        .toolpaths
        .iter()
        .map(|path| path.op.0.as_str())
        .collect();
    let fixtures = environment::fixture_meshes(resolved, &ids).unwrap();
    let stock = planned.job.stock.bounds(part.bbox).unwrap();
    let mut case = Case::from_mesh(
        format!("chamfer/{name}"),
        name,
        env.part.clone(),
        StockShape::Box {
            min: stock.min,
            max: stock.max,
        },
    );
    case.tolerance_mm = planned.job.finish_tolerance_mm;
    case.fixtures = fixtures
        .iter()
        .map(|fixture| Fixture {
            name: fixture.name.clone(),
            mesh: fixture.mesh.clone(),
        })
        .collect();
    let fixtures: Vec<_> = fixtures.iter().map(|fixture| fixture.as_mesh()).collect();
    let scene = chain::clearance_scene(&env.part, &fixtures, 0.0).unwrap();
    let mut tools = BTreeMap::new();
    let mut assignments = BTreeMap::new();
    let mut names = BTreeMap::new();
    let mut cut_arcs = 0;
    for path in &program.toolpaths {
        let op = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == path.op.0)
            .unwrap();
        let tool = environment::tool_definition(&library, op, &path.tool.0).unwrap();
        let assembly = environment::assembly(&library, &tool).unwrap();
        if path.op.0 == chamfer_id {
            cut_arcs = path
                .spans
                .iter()
                .filter_map(|span| match span {
                    Span::ConstantAxis { moves, .. } => Some(moves),
                    _ => None,
                })
                .flatten()
                .filter(|motion| {
                    motion.kind == MoveKind::Cut && matches!(motion.curve, Curve3::Arc { .. })
                })
                .count();
        }
        path.validate(&ValidateOptions {
            budget: ToleranceBudget::finishing()
                .scaled_to(case.tolerance_mm)
                .unwrap(),
            axis_lever: assembly.reach(),
            ..ValidateOptions::default()
        })
        .unwrap();
        let holder = library.holder_for(&tool);
        if let Some(gauge) = tool.assembly_gauge_length(holder) {
            setup.gauge_lengths.insert(tool.id.clone(), gauge);
        }
        let number = tool.number.unwrap();
        if !tools.contains_key(&tool.id) {
            case.tools.push(ToolDefinition {
                definition: tool.clone(),
                holder: holder.cloned(),
                tool_number: number,
            });
        }
        assignments.insert(
            tool.id.clone(),
            tcp::ToolAssignment {
                number,
                length_register: number,
                comment: Some(tool.name),
            },
        );
        tools.insert(tool.id, assembly);
        names.insert(op.id.clone(), op.name.clone());
        case.operations.push(CheckOperation {
            path: path.clone(),
            allowance_mm: 0.,
            target_faces: vec![],
        });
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
        &Default::default(),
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
    let arc_count = posted.checks.arcs;
    assert!(cut_arcs > 0, "{name} lost the recognized chamfer arcs");
    let lines: Vec<_> = posted.text.lines().collect();
    let posted_cut_arcs: usize = lowering
        .lowered
        .moves()
        .zip(&posted.move_lines)
        .filter(|(motion, _)| {
            motion.semantic == MoveKind::Cut && lowering.lowered.ops[motion.op].0 == chamfer_id
        })
        .filter_map(|(_, mapping)| mapping.lines)
        .map(|range| {
            lines[range.first - 1..range.last]
                .iter()
                .filter(|line| {
                    line.split_whitespace()
                        .any(|word| matches!(word, "G2" | "G3"))
                })
                .count()
        })
        .sum();
    assert!(
        posted_cut_arcs >= cut_arcs,
        "{name} lost chamfer cut arcs in NC output"
    );
    assert_setup_sheet(planned, &posted, chamfer_id, &assignments);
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
    let spacing = 0.25;
    let replay = post.replay(&case, spacing).unwrap();
    assert!(replay.fidelity_gates.iter().all(|gate| gate.pass));
    let metrics = replay.measure(&case, spacing).unwrap();
    for gate in gate::standard_gates(&case, &metrics) {
        assert!(gate.pass, "{name}: {gate:?}");
    }
    assert_eq!(metrics.gouge_max_mm, 0.0);
    let (width_error, probes) = sample_widths(
        resolved,
        &program
            .toolpaths
            .iter()
            .find(|path| path.op.0 == chamfer_id)
            .unwrap(),
        &replay.sweep.simulation,
        spacing,
    );
    let width_limit = case.tolerance_mm + spacing;
    assert!(probes > 0);
    assert!(
        width_error <= width_limit,
        "chamfer width error {width_error} exceeds {width_limit}"
    );
    json!({"chamfer_cut_arcs":cut_arcs,"chamfer_posted_cut_arcs":posted_cut_arcs,
        "posted_arcs":arc_count,"gouge_mm":metrics.gouge_max_mm,
        "collisions":metrics.collisions.len(),"spacing_mm":spacing,"posted_bytes":post.program.text.len(),
        "width_error_mm":width_error,"width_limit_mm":width_limit,"width_probes":probes})
}

fn sample_widths(
    setup: &Value,
    path: &chipwise_toolpath::Toolpath,
    sim: &chipwise_sim::stock::Simulation,
    spacing: f64,
) -> (f64, usize) {
    let origin = Point3::from_array(serde_json::from_value(setup["origin_model"].clone()).unwrap());
    let mount = environment::setup_mount(setup).unwrap().work_from_part;
    let axis = |i| Unit3::new(Vec3::new(mount[i], mount[i + 1], mount[i + 2])).unwrap();
    let chart = PlaneChart::new(Rigid::from_axes(origin, axis(0), axis(4), 1e-9).unwrap());
    let target = setup["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|target| target["id"] == path.op.0)
        .unwrap();
    let (edges, _) = resolved_edges(target, &chart, &Selection::default()).unwrap();
    let mut maximum = 0.0_f64;
    let mut probes = 0;
    for (axis, movements) in path.spans.iter().filter_map(|span| match span {
        Span::ConstantAxis { axis, moves } => Some((axis, moves)),
        _ => None,
    }) {
        for movement in movements
            .iter()
            .filter(|movement| movement.kind == MoveKind::Cut)
        {
            let curve = movement.curve;
            let length = curve.length();
            if length <= 4.0 * spacing {
                continue;
            }
            for fraction in [0.25, 0.5, 0.75] {
                let along = fraction * length;
                let point = chart.to_chart(curve.point_at(along)).unwrap();
                let Some((edge, source)) = edges
                    .iter()
                    .map(|edge| (edge, edge.curve.closest_point(point)))
                    .min_by(|(_, a), (_, b)| a.distance(point).total_cmp(&b.distance(point)))
                else {
                    continue;
                };
                if source
                    .distance(edge.curve.from())
                    .min(source.distance(edge.curve.to()))
                    <= spacing
                {
                    continue;
                }
                let outward = Unit3::new(curve.tangent_at(along).get().cross(axis.get())).unwrap();
                let bevel = edge.modeled.unwrap();
                let datum = chart
                    .lift(source, edge.top - bevel.depth * 0.5)
                    .unwrap()
                    .point
                    - outward.get() * (bevel.width * 0.5);
                let error = gate::signed_thickness(sim, datum, outward)
                    .unwrap()
                    .unwrap();
                maximum = maximum.max(error.abs());
                probes += 1;
            }
        }
    }
    (maximum, probes)
}

fn assert_setup_sheet(
    planned: &Planned,
    posted: &tcp::Posted,
    chamfer_id: &str,
    assignments: &BTreeMap<String, tcp::ToolAssignment>,
) {
    let program = &planned.programs[0];
    let operations: Vec<_> = program
        .toolpaths
        .iter()
        .map(|path| {
            let op = planned
                .job
                .operations
                .iter()
                .find(|op| op.id == path.op.0)
                .unwrap();
            json!({"id":op.id,"name":op.name,"kind":op.kind,"status":op.status,"enabled":op.enabled,
            "toolId":path.tool.0,"toolNumber":assignments[&path.tool.0].number,"params":op.params})
        })
        .collect();
    let bytes = posted.text.len();
    let lines = posted.text.lines().count();
    let sheet = chipwise_report::build_model(&serde_json::from_value(json!({
        "job":{"file":{"name":planned.job.step.filename,"sha256":planned.job.step.sha256},
            "setups":[{"id":program.setup,"wcs":program.work_offset,"ops":operations}]},
        "post":{"files":[{"name":"sample.ngc","setup":program.setup,"lines":lines,"bytes":bytes}]},
        "programs":{"sample.ngc":posted.text},
    })).unwrap());
    let chamfer = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == chamfer_id)
        .unwrap();
    assert!(chipwise_report::render_text(&sheet).contains(&chamfer.name));
}

fn save_job(dir: &Path, name: &str, part: &Part, job: &Job) {
    fs::create_dir_all(dir).unwrap();
    let file = json!({"name":job.step.filename,"sha256":part.sha256});
    let bounds = job.stock.bounds(part.bbox).unwrap();
    let value = json!({
        "format":"chipwise-workbench","version":1,"file":file,"sample":name,
        "job":{"engine":job,"settings":{"material":job.material,"machine":{"profileId":job.machine},
            "post":job.postprocessor,"coolant":job.coolant,"wcs":"G54",
            "origin":{"x":"min","y":"min","z":"stockTop"},
            "stock":{"mode":"explicit","min":bounds.min,"max":bounds.max},
            "prefs":job.prefs,"tools":job.tools,"simulation":{"tolerance":job.finish_tolerance_mm}},
            "fixtures":{"items":[]}},
    });
    fs::write(
        dir.join(format!("{name}-chamfer.chipwise.json")),
        serde_json::to_string_pretty(&value).unwrap() + "\n",
    )
    .unwrap();
}
