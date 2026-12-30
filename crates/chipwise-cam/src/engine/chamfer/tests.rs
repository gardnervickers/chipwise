use crate::spec::OpKind;
use std::{collections::BTreeMap, fs, path::Path};

use chipwise_camcheck::{
    Case, Fixture, Operation as CheckOperation, ToolDefinition, benchmark::enforce_plan_budget,
    gate, posted::PostedCase,
};
use chipwise_camcore::chart::PlaneChart;
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{
    ChartGeometry, Curve3, Point3, Rigid, Unit3, Vec3, tolerance::ToleranceBudget,
};
use chipwise_post::tcp;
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
fn inward_chamfer_staging_uses_the_current_step_and_preserves_manual_limits() {
    let mut operation = crate::Operation::new(OpKind::EdgeChamfer);
    operation.calculated = Some(json!({"stepdown_mm":1.0}));
    let mut geometry = json!({"modeled":true,"width":2.0,"angle":45.,
        "chamfer_paths":[{"arc":[[0.,0.],-std::f64::consts::TAU]}]});
    let passes = |op: &crate::Operation, geometry: &Value| {
        inward_passes(geometry, crate::engine::PlanOperation::unrecorded(op))
    };
    assert_eq!(passes(&operation, &geometry), Some(2));
    geometry["angle"] = json!(30.);
    assert_eq!(passes(&operation, &geometry), Some(4));
    operation.calculated = Some(json!({"stepdown_mm":0.5}));
    assert_eq!(passes(&operation, &geometry), Some(7));
    for key in ["passes", "width_step_mm", "max_pass_width_mm"] {
        operation.overrides.insert(key.into(), json!(1));
        assert_eq!(passes(&operation, &geometry), None);
        operation.overrides.remove(key);
    }
    geometry["chamfer_paths"][0]["arc"][1] = json!(std::f64::consts::TAU);
    assert_eq!(passes(&operation, &geometry), None);
}

#[test]
fn chamfer_adapter_preserves_analytics_and_incident_faces() {
    let selection = Selection {
        target: Target::Faces(vec![FaceId(6)]),
        ..Selection::default()
    };
    let geometry = json!({"top_z":2.0,"modeled":true,"width":0.5,"angle":45.0,"chamfer_paths":[
        {"edge_id":"1","start":[0.,0.],"end":[1.,0.],"arc":null,"faces":[1,2]},
        {"edge_id":"2","start":[1.,0.],"end":[1.,0.],"arc":[[0.,0.],-std::f64::consts::TAU],"faces":[3,6]}
    ]});
    let paths = resolved_edges(&geometry, &selection).unwrap();
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0].id, "2");
    assert!((paths[0].curve.sweep() + std::f64::consts::TAU).abs() < 1e-9);
    let bevel = paths[0].modeled.unwrap();
    assert_eq!(bevel.width, 0.5);
    assert!((bevel.depth - 0.5).abs() < 1e-9);

    let mut sharp = geometry;
    sharp["modeled"] = json!(false);
    let paths = resolved_edges(&sharp, &selection).unwrap();
    assert_eq!(paths.len(), 1);
    assert!(paths[0].modeled.is_none());
    assert_eq!(paths[0].wall_draft, 0.0);
}

#[test]
#[ignore = "STEP samples and independently decoded replay"]
fn chamfer_workbench_samples() {
    let mut evidence = Vec::new();
    let mut over_budget = Vec::new();
    let mut missing_cuts = Vec::new();
    for (name, step, bottom) in [
        ("bracket", BRACKET, false),
        ("manifold", MANIFOLD, false),
        ("mold", MOLD, false),
        ("bracket-bottom", BRACKET, true),
    ] {
        let part = analyse_step(step).unwrap();
        let mut job = Job {
            stock: Stock::grown(
                [0., 0., if bottom { 0.5 } else { 0.0 }],
                [0., 0., if bottom { 0.0 } else { 0.5 }],
            ),
            setups: vec![if bottom {
                Setup {
                    id: "bottom".into(),
                    axes: crate::SetupAxes::facing("bottom").unwrap(),
                    ..Setup::default()
                }
            } else {
                Setup::default()
            }],
            ..Job::default()
        };
        // The outside faces begin on size. Facing removes the authored axial
        // allowance, so the chamfer planner reads the committed snapshot.
        job.prefs.keep_operation_order = true;
        let mut job = AppPlanner::default()
            .plan_preview_with_registry(
                &part,
                crate::Planner::default()
                    .with_suggested_setups(&part, job)
                    .unwrap(),
                &NextRegistry::default(),
            )
            .unwrap()
            .job;
        job.step.filename = format!("{}.step", if bottom { "bracket" } else { name });
        let chosen = job
            .operations
            .iter()
            .find(|op| op.kind == OpKind::EdgeChamfer && !bottom)
            .map(|op| op.id.clone());
        for op in &mut job.operations {
            op.enabled = op.kind == OpKind::Facing || chosen.as_ref() == Some(&op.id);
        }
        let setup_id = job.setups[0].id.clone();
        let id = chosen.unwrap_or_else(|| {
            let targets = if bottom {
                // This stock has only been faced. The long flat exterior
                // wall is on size, and the rounded blank corners still
                // need prep before the neighboring arcs can be selected.
                bracket_bottom_edge(&part)
            } else {
                OperationTargets::default()
            };
            job.add_operation("deburr", &setup_id, targets, None, Default::default())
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
            if name != "mold" || outcome["status"] != "skipped" {
                missing_cuts.push((name, outcome["reason"].clone()));
            }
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
        missing_cuts.is_empty(),
        "sample chamfer missing: {missing_cuts:?}"
    );
    if !over_budget.is_empty() {
        let message = format!("cold sample plans exceeded 1000 ms: {over_budget:?}");
        eprintln!("{message}");
        assert!(!enforce_plan_budget(), "{message}");
    }
}

fn bracket_bottom_edge(part: &Part) -> OperationTargets {
    let edges = part.mesh["chamfer_edges"].as_array().unwrap();
    let edge = edges
        .iter()
        .enumerate()
        .filter_map(|(id, edge)| {
            if !edge["circle"].is_null()
                || !edge["sides"]
                    .as_array()?
                    .iter()
                    .any(|side| side["top_normal"][2].as_f64().is_some_and(|z| z < -0.999))
            {
                return None;
            }
            let point = |name| {
                serde_json::from_value::<[f64; 3]>(edge[name].clone())
                    .ok()
                    .map(Point3::from_array)
            };
            let (a, b) = (point("start")?, point("end")?);
            let on_blank_wall = (0..2).any(|i| {
                [part.bbox.min[i], part.bbox.max[i]]
                    .iter()
                    .any(|wall| (a[i] - wall).abs() < 1e-6 && (b[i] - wall).abs() < 1e-6)
            });
            (on_blank_wall && (a.z - part.bbox.min[2]).abs() < 1e-6).then_some((id, a.distance(b)))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .expect("prepared straight bracket edge")
        .0;
    OperationTargets {
        edges: vec![edge.to_string()],
        ..Default::default()
    }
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
            remember: None,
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
    if matches!(name, "bracket" | "manifold") {
        assert!(cut_arcs > 0, "{name} lost the recognized chamfer arcs");
    }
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
    let volumes = program.authorized_removal.clone();
    let ids: Vec<_> = case
        .operations
        .iter()
        .map(|op| op.path.op.0.clone())
        .collect();
    let replay = post
        .replay_with_removal(
            &case,
            spacing,
            std::sync::Arc::new(move |op, point| {
                ids.get(op)
                    .and_then(|id| volumes.get(id))
                    .is_some_and(|volumes| volumes.contains(Point3::from_array(point)))
            }),
        )
        .unwrap();
    assert!(replay.fidelity_gates.iter().all(|gate| gate.pass));
    let metrics = replay.measure(&case, spacing).unwrap();
    for gate in gate::standard_gates(&case, &metrics) {
        assert!(gate.pass, "{name}: {gate:?}");
    }
    assert_eq!(metrics.gouge_max_mm, 0.0);
    let (width_error, probes, sharp_probes) = sample_widths(
        resolved,
        &program
            .toolpaths
            .iter()
            .find(|path| path.op.0 == chamfer_id)
            .unwrap(),
        &replay.sweep.simulation,
    );
    let width_limit = case.tolerance_mm;
    assert!(probes > 0);
    if matches!(name, "manifold" | "bracket-bottom") {
        assert!(sharp_probes > 0, "no sharp-edge width probes");
    }
    assert!(
        width_error <= width_limit,
        "chamfer width error {width_error} exceeds {width_limit}"
    );
    json!({"chamfer_cut_arcs":cut_arcs,"chamfer_posted_cut_arcs":posted_cut_arcs,
        "posted_arcs":arc_count,"gouge_mm":metrics.gouge_max_mm,
        "collisions":metrics.collisions.len(),"spacing_mm":spacing,"posted_bytes":post.program.text.len(),
        "width_error_mm":width_error,"width_limit_mm":width_limit,"width_probes":probes,
        "sharp_width_probes":sharp_probes})
}

fn sample_widths(
    setup: &Value,
    path: &chipwise_toolpath::Toolpath,
    sim: &chipwise_sim::verdict::Simulation,
) -> (f64, usize, usize) {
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
    let regions = target["regions"]
        .as_array()
        .map_or(std::slice::from_ref(target), Vec::as_slice);
    let edges: Vec<_> = regions
        .iter()
        .flat_map(|region| resolved_edges(region, &Selection::default()).unwrap())
        .collect();
    let mut maximum = 0.0_f64;
    let mut probes = 0;
    let mut sharp_probes = 0;
    let grid = sim.sampling_grid();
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
            if length <= 1e-8 {
                continue;
            }
            for fraction in [0.25, 0.5, 0.75] {
                let along = fraction * length;
                let tip = curve.point_at(along);
                let point = chart.to_chart(tip).unwrap();
                let height = (tip - origin).dot(axis.get());
                let Some((edge, source)) = edges
                    .iter()
                    .map(|edge| (edge, edge.curve.closest_point(point)))
                    .min_by(|(a, qa), (b, qb)| {
                        qa.distance(point)
                            .hypot(a.top - height)
                            .total_cmp(&qb.distance(point).hypot(b.top - height))
                    })
                else {
                    continue;
                };
                let outward = curve.tangent_at(along).get().cross(axis.get());
                // The sample tools have a 90-degree cone. Modeled bevels
                // supply their own dimensions.
                let bevel = edge.modeled.unwrap_or(Bevel {
                    width: 0.25,
                    depth: 0.25 / (1.0 - edge.wall_draft),
                });
                let cone = bevel.width / bevel.depth + edge.wall_draft;
                let top = chart.lift(source, edge.top).unwrap().point;
                let middle = top - outward * ((bevel.width - edge.wall_draft * bevel.depth) / 2.0);
                let nearest =
                    [0, 1].map(|i| ((middle[i] - grid.min[i]) / grid.pitch[i]).floor() as isize);
                let samples = (-1..=1).flat_map(|y| (-1..=1).map(move |x| [x, y]));
                for delta in samples {
                    let [u, v] = [0, 1].map(|i| nearest[i] + delta[i]);
                    if u < 0 || v < 0 || u >= grid.dims[0] as isize || v >= grid.dims[1] as isize {
                        continue;
                    }
                    let point = Point3::new(
                        grid.min[0] + (u as f64 + 0.5) * grid.pitch[0],
                        grid.min[1] + (v as f64 + 0.5) * grid.pitch[1],
                        top.z,
                    );
                    let xy = chart.to_chart(point).unwrap();
                    let nominal = edge.curve.closest_point(xy);
                    let inward = match edge.curve {
                        Seg2::Line { from, to } => (to - from).normalize().perp(),
                        Seg2::Arc { center, ccw, .. } => {
                            (nominal - center).normalize() * if ccw { -1.0 } else { 1.0 }
                        }
                    };
                    let inset = (xy - nominal).dot(inward);
                    let axial = (inset - bevel.width) / cone;
                    if axial > -0.15 * bevel.depth || axial < -0.85 * bevel.depth {
                        continue;
                    }
                    // The vertical ray is native. A ray can cross several
                    // parts of the design, so select the material interval
                    // immediately below the targeted level.
                    let up = axis.get().z;
                    let Some(z) = sim
                        .dexel_intervals(2, [u as usize, v as usize])
                        .into_iter()
                        .flatten()
                        .filter_map(|[lo, hi]| {
                            let [inner, outer] = if up > 0.0 { [lo, hi] } else { [hi, lo] };
                            ((inner - top.z) * up < -bevel.depth).then_some(outer)
                        })
                        .min_by(|a, b| (a - top.z).abs().total_cmp(&(b - top.z).abs()))
                    else {
                        continue;
                    };
                    maximum = maximum.max((z - (top.z + up * axial)).abs() * cone);
                    probes += 1;
                    sharp_probes += usize::from(edge.modeled.is_none());
                }
            }
        }
    }
    (maximum, probes, sharp_probes)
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
            "stock":{"kind":"bounds","min":bounds.min,"max":bounds.max},
            "prefs":job.prefs,"tools":job.tools,"simulation":{"tolerance":job.finish_tolerance_mm}},
            "fixtures":{"items":[]}},
    });
    fs::write(
        dir.join(format!("{name}-chamfer.chipwise.json")),
        serde_json::to_string_pretty(&value).unwrap() + "\n",
    )
    .unwrap();
}

/// A plate whose four top edges are chamfered gets a default edge chamfer
/// and outside profile.
#[test]
fn the_chamfered_plates_default_job_chamfers_after_the_outside_profile() {
    chamfers_after_the_outside_profile(
        "chamfered plate",
        include_bytes!("../../../../../cam/fixtures/coupons/chamfered-plate.step"),
    );
}

/// The part's default job orders its edge chamfer after its outside
/// profile, and with the profile's stock taken the chamfer plans and cuts.
fn chamfers_after_the_outside_profile(name: &str, step: &[u8]) {
    let part = analyse_step(step).unwrap();
    let job = AppPlanner::default()
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            NextRegistry::production(),
        )
        .unwrap()
        .job;
    let position = |kind| job.operations.iter().position(|op| op.kind == kind);
    let chamfer = position(OpKind::EdgeChamfer).expect("default chamfer");
    let profile = position(OpKind::OutsideProfile).expect("default outside profile");
    assert!(profile < chamfer, "{name}: chamfer before outside profile");
    let profile_id = job.operations[profile].id.clone();
    let id = job.operations[chamfer].id.clone();
    let planned = AppPlanner::default()
        .plan_with_final_stock(&part, job)
        .unwrap();
    assert!(
        planned.programs[0]
            .toolpaths
            .iter()
            .any(|path| path.op.0 == profile_id && path.cutting_length() > 0.0),
        "{name}: missing outside profile cuts"
    );
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id)
        .unwrap();
    assert_eq!(outcome["status"], "planned", "{name}: {}", **outcome);
    let path = planned.programs[0]
        .toolpaths
        .iter()
        .find(|path| path.op.0 == id)
        .expect("chamfer path");
    assert!(path.cutting_length() > 0.0, "{name}");
}

#[test]
fn the_chamfered_plates_default_job_switches_no_chamfer_off() {
    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/chamfered-plate.step"
    ))
    .unwrap();
    let planned = AppPlanner::default()
        .plan_with_final_stock(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
        )
        .unwrap();
    // Without Adaptive Roughing, which the application registers, the
    // roughing suggestions are switched off here; no chamfer may be.
    let chamfers: Vec<_> = planned
        .job
        .operations
        .iter()
        .filter(|op| op.kind == OpKind::EdgeChamfer)
        .map(|op| op.id.as_str())
        .collect();
    assert!(!chamfers.is_empty());
    let disabled: Vec<_> = planned
        .operation_outcomes
        .iter()
        .filter(|outcome| outcome["status"] == "disabled")
        .filter(|outcome| chamfers.iter().any(|id| outcome["id"] == *id))
        .map(|outcome| outcome["id"].clone())
        .collect();
    assert!(disabled.is_empty(), "{disabled:?}");
}

#[test]
fn chamfer_requests_a_missing_tool_only_for_selected_edges() {
    let plan = |paths: Value| {
        crate::engine::next_floor::tests::plan_with_stub(
            &Planner,
            &json!({"top_z": 5., "chamfer_paths": paths}),
            None,
            &json!({}),
            &|_, _| panic!("a chamfer without a tool cannot reach the chain"),
        )
    };
    assert!(plan(json!([])).is_ok());
    let Err(error) = plan(json!([{"edge_id":"edge","start":[0.,0.],"end":[10.,0.]}])) else {
        panic!("a selected edge needs a cutter");
    };
    assert_eq!(error.finding().code.as_str(), "plan.no_tool");
    assert_eq!(error.diagnostic(&Value::Null)["code"], "no_tool");
}

/// What a stubbed chain answers a chamfer: a trimmed path, nothing left,
/// or a collision refusal, and whether the collision reproduces on a
/// complete route when the chamfer is planned to refuse.
#[derive(Clone, Copy)]
enum Trimmed {
    Partly,
    Nothing,
    Refused,
}

/// Plans one chamfer edge against the stub and returns the result and the
/// collision responses the chain was asked for, `true` for a refusal.
fn chamfer_with(
    trimmed: Trimmed,
    reproduces: bool,
) -> (Result<PlannedOperation, NextPlanError>, Vec<bool>) {
    use chipwise_camcore::pipeline::PathCollision;
    use chipwise_toolpath::{Feed, Move, Toolpath};

    let at = Point3::new(4., 0., 0.);
    let path = |op: &OpInput<'_>| Toolpath {
        op: op.op.clone(),
        tool: op.tool.clone(),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![Move {
                curve: Curve3::Line {
                    from: Point3::new(0., 0., 0.),
                    to: Point3::new(10., 0., 0.),
                },
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(100.),
                tag: Default::default(),
            }]
            .into(),
        }],
        tolerance: Default::default(),
    };
    let refusal = |op: &OpInput<'_>| {
        PlanError::new(
            &op.op,
            Stage::Clearance,
            Some(at),
            PlanErrorKind::CollisionUnresolved,
            "Holder cannot clear the part.",
        )
    };
    let asked = std::cell::RefCell::new(Vec::new());
    let planned = crate::engine::next_floor::tests::plan_with_stub(
        &Planner,
        &json!({"top_z": 0., "chamfer_paths": [{"edge_id":"edge","start":[0.,0.],"end":[10.,0.]}]}),
        Some(&json!({"id": "chamfer-mill", "diameter": 6.})),
        &json!({"calculated": {"feed_mm_min": 100., "plunge_mm_min": 50., "spindle_rpm": 1000.}}),
        &|op, _| {
            let fail = op.collision_response == CollisionResponse::Fail;
            asked.borrow_mut().push(fail);
            if fail {
                // The chain's preview keeps the whole path, each collision
                // located, or keeps the refusal when no route reproduces it.
                if !reproduces {
                    return Err(refusal(op).into());
                }
                return Ok(PlannedOperation {
                    collisions: vec![PathCollision::refused(0, 0, 0.4, at, &refusal(op))],
                    collision_refusal: Some(Box::new(refusal(op))),
                    ..PlannedOperation::with_path(path(op), 0.)
                });
            }
            match trimmed {
                Trimmed::Partly => Ok(PlannedOperation::with_path(path(op), 0.)),
                Trimmed::Nothing => Ok(PlannedOperation {
                    chamfer_notes: vec![SkipNote {
                        edge: "edge".into(),
                        at,
                        reason: SkipReason::Clearance,
                        detail: None,
                    }],
                    ..Default::default()
                }),
                Trimmed::Refused => Err(refusal(op).into()),
            }
        },
    );
    (planned, asked.into_inner())
}

/// #77: a collision never takes a whole chamfer away. One that leaves it
/// nothing to cut, whether by trimming every stretch or by refusing to
/// link, keeps the whole path with the collision located, which blocks
/// only posting. A chamfer the trims leave something of keeps its trimmed
/// path and is never planned to refuse.
#[test]
fn a_chamfer_collisions_leave_nothing_of_keeps_its_whole_path() {
    for trimmed in [Trimmed::Nothing, Trimmed::Refused] {
        let (planned, asked) = chamfer_with(trimmed, true);
        let planned = planned.unwrap();
        assert!(planned.path.is_some());
        assert_eq!(planned.collisions.len(), 1);
        assert!(planned.collision_refusal.is_some());
        assert_eq!(asked.last(), Some(&true), "{asked:?}");
        assert_eq!(planned.spindle_rpm, Some(1000.));
    }

    let (planned, asked) = chamfer_with(Trimmed::Partly, true);
    let planned = planned.unwrap();
    assert!(planned.path.is_some());
    assert!(planned.collisions.is_empty());
    assert_eq!(asked, [false]);

    // Without a collision on a complete route the trimmed outcome stands:
    // nothing cut, the stretch named, and the refusal for a refusal.
    let (planned, asked) = chamfer_with(Trimmed::Nothing, false);
    let planned = planned.unwrap();
    assert!(planned.path.is_none() && planned.collisions.is_empty());
    assert!(
        planned
            .chamfer_notes
            .iter()
            .any(|note| note.reason == SkipReason::Clearance)
    );
    assert_eq!(asked.last(), Some(&true), "{asked:?}");
    let Err(error) = chamfer_with(Trimmed::Refused, false).0 else {
        panic!("an unreproduced refusal is kept");
    };
    assert!(collision_refusal(&error), "{error}");
}

#[test]
fn chamfer_parameter_errors() {
    super::super::trace::params_tests::assert_param_errors(
        &Planner,
        &json!({
            "top_z": 5.,
            "chamfer_paths": [{"edge_id": "edge", "start": [0., 0.], "end": [10., 0.]}]
        }),
        &json!({"calculated": {
            "feed_mm_min": 100., "plunge_mm_min": 50., "spindle_rpm": 1000.
        }}),
        &[
            (
                json!({"overrides": {"selection": {"target":"whole_part"}}}),
                "test-op (Chamfer setup): Chamfer geometry selection: Choose cutting geometry with operation targets. at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"selection": "bad"}}),
                "test-op (Chamfer setup): Chamfer geometry selection: invalid type: string \"bad\", expected struct Selection at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"width_mm": "bad"}}),
                "test-op (Chamfer setup): width_mm must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"width_mm": 0.}}),
                "test-op (Chamfer setup): Chamfer width must be positive at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad"}}),
                "test-op (Chamfer setup): feed_mm_min must be a positive number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"plunge_mm_min": "bad"}}),
                "test-op (Chamfer setup): plunge_mm_min must be a positive number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"spindle_rpm": "bad"}}),
                "test-op (Chamfer setup): spindle_rpm must be a positive number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"feed_mm_min": 0.}}),
                "test-op (Chamfer setup): feed_mm_min must be a positive number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"plunge_mm_min": -1.}}),
                "test-op (Chamfer setup): plunge_mm_min must be a positive number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"spindle_rpm": 0.}}),
                "test-op (Chamfer setup): spindle_rpm must be a positive number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad", "spindle_rpm": "bad"}}),
                "test-op (Chamfer setup): feed_mm_min must be a positive number at [0, 0, 0] mm",
            ),
            (
                json!({
                    "overrides": {"feed_mm_min": null},
                    "calculated": {"notes": ["Use a different tool."]}
                }),
                "test-op (Chamfer setup): Use a different tool. at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"tip_offset_mm": "bad", "tipOffset": 0.}}),
                "test-op (Chamfer setup): Chamfer tip offset must be finite and nonnegative. at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"tipOffset": "bad"}}),
                "test-op (Chamfer setup): Chamfer tip offset must be finite and nonnegative. at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"tip_clearance_mm": "bad"}}),
                "test-op (Chamfer setup): Chamfer tip offset must be finite and nonnegative. at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"tip_offset_mm": -1.}}),
                "test-op (Chamfer setup): Chamfer tip offset must be finite and nonnegative. at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"passes": "bad"}}),
                "test-op (Chamfer setup): passes must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"passes": 0.}}),
                "test-op (Chamfer setup): Chamfer passes must be a whole number from 1 to 4096 at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"passes": 1.5}}),
                "test-op (Chamfer setup): Chamfer passes must be a whole number from 1 to 4096 at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"width_step_mm": "bad", "max_pass_width_mm": 1.}}),
                "test-op (Chamfer setup): width_step_mm must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"max_pass_width_mm": "bad"}}),
                "test-op (Chamfer setup): max_pass_width_mm must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"width_step_mm": 0.}}),
                "test-op (Chamfer setup): Chamfer pass width must be positive at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"stock_to_leave_mm": "bad", "radial_allowance_mm": 0.}}),
                "test-op (Chamfer setup): stock_to_leave_mm must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"radial_allowance_mm": "bad"}}),
                "test-op (Chamfer setup): radial_allowance_mm must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"leave": "bad"}}),
                "test-op (Chamfer setup): leave must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"stock_to_leave_mm": -1.}}),
                "test-op (Chamfer setup): Chamfer stock to leave must be nonnegative at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"lead_radius_mm": "bad"}}),
                "test-op (Chamfer setup): lead_radius_mm must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"lead_radius_mm": -1.}}),
                "test-op (Chamfer setup): Chamfer lead radius must be nonnegative at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"clearance_z_mm": "bad"}}),
                "test-op (Chamfer setup): clearance_z_mm must be a finite number at [0, 0, 0] mm",
            ),
            (
                json!({"overrides": {"clearance_z_mm": 5.}}),
                "test-op (Chamfer setup): Chamfer clearance must be above the setup stock at [0, 0, 0] mm",
            ),
        ],
    );
}

/// On the chamfered plate's default chamfer, cut with a 10 mm 90° chamfer
/// mill (#181).
#[test]
fn a_pinned_tip_offset_on_the_chamfered_plate_is_never_replaced() {
    pinned_tip_offset_is_never_replaced(include_bytes!(
        "../../../../../cam/fixtures/coupons/chamfered-plate.step"
    ));
}

/// Pin the default chamfer's tip offset at 0, 0.5 mm and past the cutter's
/// usable band: the contact moves down the cone by the offset, and an offset
/// that does not fit is reported rather than replaced by a cut at the tip.
fn pinned_tip_offset_is_never_replaced(step: &[u8]) {
    let part = analyse_step(step).unwrap();
    let job = AppPlanner::default()
        .plan_preview_with_registry(
            &part,
            crate::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            NextRegistry::production(),
        )
        .unwrap()
        .job;
    let id = job
        .operations
        .iter()
        .find(|op| op.kind == crate::engine::spec::targets::EDGE_CHAMFER)
        .expect("default chamfer")
        .id
        .clone();
    // The deepest cut each pinned offset makes, if it cuts at all.
    let plan = |offset: f64| {
        let mut job = job.clone();
        let op = job.operations.iter_mut().find(|op| op.id == id).unwrap();
        op.overrides.insert("tip_offset_mm".into(), json!(offset));
        let planned = AppPlanner::default()
            .plan_preview_with_registry(
                &part,
                crate::Planner::default()
                    .with_suggested_setups(&part, job)
                    .unwrap(),
                NextRegistry::production(),
            )
            .unwrap();
        let path = NextRegistry::production()
            .plan_operation(&planned, &id)
            .ok()?;
        let deepest = path
            .spans
            .iter()
            .filter_map(|span| match span {
                chipwise_toolpath::Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .filter(|motion| motion.kind == MoveKind::Cut)
            .map(|motion| motion.curve.start().z.min(motion.curve.end().z))
            .fold(f64::INFINITY, f64::min);
        deepest.is_finite().then_some(deepest)
    };
    let tip = plan(0.0).expect("the tip cuts the default chamfer");
    let low = plan(0.5).expect("a 0.5 mm offset fits the cutter");
    // The contact moves down the cone by the pinned offset.
    assert!((tip - low - 0.5).abs() < 0.05, "tip {tip}, pinned {low}");
    // An offset past the cutter's usable band is reported, not swapped for
    // a cut at the tip.
    assert_ne!(plan(40.0), Some(tip));
}

#[test]
fn chamfer_intent_separates_modeled_legs_from_a_sharp_width_and_leaves_stock_on_both() {
    use chipwise_camcore::pattern::{Pass, PatternCtx};
    use chipwise_cutter::{Cutter, CutterShape};

    // A 90-degree cone moves one millimetre radially for each mm axially.
    // With a sharp tip pinned 0.125 below the wall, the cutter center lies
    // 0.125 to the right of each guide, regardless of bevel width.
    let cuts = std::cell::RefCell::new(Vec::new());
    let geometry = json!({"regions":[
        {"top_z":0., "modeled":true, "width":0.5, "angle":45.,
            "chamfer_paths":[{"edge_id":"seat","start":[0.,1.],"end":[9.,1.],"faces":[1,2]}]},
        {"top_z":-1., "chamfer_paths":[{"edge_id":"rim","start":[0.,5.],"end":[9.,5.],"faces":[3,4]}]}
    ]});
    let tool = json!({"id":"mill","type":"chamfer_mill","angle":90.,"diameter":4.});
    let operation = json!({
        "overrides":{"width_mm":0.25, "tip_offset_mm":0.125, "stock_to_leave_mm":0.0625},
        "calculated":{"feed_mm_min":100., "plunge_mm_min":50., "spindle_rpm":1000.}
    });
    let planned = crate::engine::next_floor::tests::plan_with_stub(
        &Planner,
        &geometry,
        Some(&tool),
        &operation,
        &|op, _| {
            let ctx = PatternCtx {
                op: &op.op,
                chart: op.chart,
                region: None,
                stock: None,
                cutter: &Cutter::new(
                    CutterShape::Chamfer {
                        diameter: 4.,
                        tip_diameter: 0.,
                        half_angle: std::f64::consts::FRAC_PI_4,
                    },
                    4.,
                )
                .unwrap(),
                tolerance: &ToleranceBudget::finishing(),
                depth: op.depth,
                cancellation: &Default::default(),
            };
            let mut trial = Vec::new();
            for pass in op.pattern.generate(&ctx)? {
                let Pass::Chart { info, path, .. } = pass else {
                    panic!("expected chart pass")
                };
                trial.push((
                    info.depth,
                    path.segments[0].from(),
                    path.segments.last().unwrap().to(),
                ));
            }
            cuts.borrow_mut().push(trial);
            Ok(Default::default())
        },
    )
    .unwrap();
    let crate::intent::Target::Chamfer(target) = &planned.intent().unwrap().target else {
        panic!("expected chamfer")
    };
    assert_eq!(target.edges.len(), 2);
    assert_eq!(target.edges[0].id, "seat");
    assert_eq!(target.edges[0].faces, [FaceId(1), FaceId(2)]);
    let modeled = target.edges[0].modeled.unwrap();
    assert_eq!(modeled.width, 0.5);
    assert!((modeled.depth - 0.5).abs() < 1e-9);
    assert_eq!(target.edges[1].id, "rim");
    assert!(target.edges[1].modeled.is_none());
    assert_eq!(target.sharp_width_mm, 0.25);
    assert_eq!(target.radial_allowance_mm, 0.0625);
    assert_eq!(target.mesh_reserve_mm, 0.);
    assert_eq!(target.tip_offset_mm, Some(0.125));
    let mut cuts = cuts.into_inner();
    let preview = cuts.pop().expect("complete route trial");
    assert_eq!(cuts.as_slice(), std::slice::from_ref(&preview));
    let mut cuts = preview;
    cuts.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
    assert_eq!(cuts.len(), 2);
    for ((z, a, b), (y, expected_z)) in cuts.iter().zip([(0.875, -0.5625), (4.875, -1.3125)]) {
        assert!((z - expected_z).abs() < 1e-8);
        assert!((a.y - y).abs() < 1e-8 && (b.y - y).abs() < 1e-8);
    }
    // A sharp open edge needs room at both ends for the cutter footprint.
    assert!(cuts[1].1.x > 0. && cuts[1].2.x < 9.);
    assert_eq!(target.edges[1].curve.from(), Point2::new(0., 5.));
    assert_eq!(target.edges[1].curve.to(), Point2::new(9., 5.));
}

#[test]
fn sharp_rim_mesh_tracks_the_job_budget_and_retained_step_faces() {
    let source = include_bytes!("../../../../../cam/fixtures/coupons/bodies.step");
    let plate = |part: &Part| {
        crate::bodies::machined(
            part,
            &crate::bodies::BodySelection {
                part: Some("0.0".into()),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap()
    };
    let coarse = plate(&analyse_step(source).unwrap());
    let ordinary = coarse.chamfer_mesh_at(f64::INFINITY).unwrap();
    let target = 0.003;
    let tight = clearance_mesh(&coarse, ToleranceBudget::finishing()).unwrap();
    assert!(std::sync::Arc::ptr_eq(
        &tight,
        &coarse.chamfer_mesh_at(target).unwrap()
    ));
    let mut job = Job {
        finish_tolerance_mm: 0.010,
        operations: vec![
            crate::Operation::new(OpKind::Facing),
            crate::Operation::new(OpKind::EdgeChamfer),
        ],
        ..Default::default()
    };
    let replay = |job: &Job| {
        environment::ProgramGeometry::new(&coarse, job)
            .unwrap()
            .part
    };
    assert_eq!(replay(&job).vertices(), tight.vertices());
    job.operations[1].enabled = false;
    // Suppressing chamfer must restore the ordinary prepared mesh.
    // Its vertex buffer can still contain unused stock and fixture points.
    let prepared = environment::part_mesh(&coarse).unwrap();
    let disabled = replay(&job);
    assert_eq!(disabled.vertices(), prepared.vertices());
    assert_eq!(disabled.triangles(), prepared.triangles());
    assert_eq!(disabled.face_of(), prepared.face_of());
    job.operations[1].enabled = true;
    job.finish_tolerance_mm = 0.1;
    assert!(replay(&job).triangles().len() < tight.triangles().len());
    job.finish_tolerance_mm = 0.01;
    assert_eq!(replay(&job).vertices(), tight.vertices());
    let fresh = plate(&crate::analyse_step_with_mesh_limit(source, target).unwrap());
    let expected = fresh.chamfer_mesh_at(f64::INFINITY).unwrap();
    assert!(tight.triangles().len() > ordinary.triangles().len());
    assert_eq!(tight.vertices(), expected.vertices());
    assert_eq!(tight.triangles(), expected.triangles());
    assert_eq!(tight.face_of(), expected.face_of());
    for face in ordinary.faces() {
        assert_eq!(
            ordinary.face_triangle_ranges(face.id).is_empty(),
            tight.face_triangle_ranges(face.id).is_empty()
        );
    }
    assert_eq!(
        coarse.chamfer_mesh_at(1.).unwrap().vertices(),
        ordinary.vertices()
    );
    assert_eq!(
        fresh.chamfer_mesh_at(1.).unwrap().vertices(),
        expected.vertices()
    );
}

#[test]
fn sloped_slot_picks_keep_their_receiver_and_protect_open_ends() {
    use crate::operation_targets::{SurfaceTargets, geometry};
    use chipwise_camcore::pattern::{Pass, Pattern, PatternCtx};
    use chipwise_cutter::{Cutter, CutterShape};
    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/coupons/sloped-rim-slot.step"
    ))
    .unwrap();
    let (s, c) = chipwise_trig::sin_cos(27_f64.to_radians());
    let setup = json!({"origin_model":[0.,0.,0.],"rotation":[[1.,0.,0.],[0.,c,s],[0.,-s,c]]});
    let surface = SurfaceTargets::new(&part, &setup).finishing(0.02);
    let slope = chipwise_trig::tan(15_f64.to_radians());
    let mut seen = [false; 2];
    for (id, edge) in part.mesh["edges"].as_array().unwrap().iter().enumerate() {
        let raw: Vec<f64> = serde_json::from_value(edge.clone()).unwrap();
        if !raw.chunks_exact(3).all(|p| {
            let y = p[1] * c + p[2] * s;
            let z = p[2] * c - p[1] * s;
            (z - 12. - slope * p[0]).abs() < 0.001 && y.abs() <= 3.001 && p[0].abs() <= 8.001
        }) {
            continue;
        }
        let targets = OperationTargets {
            edges: vec![id.to_string()],
            ..Default::default()
        };
        let op = crate::Operation {
            targets: Some(targets),
            ..crate::Operation::new(OpKind::EdgeChamfer)
        };
        let picked = geometry(&op, &[], &surface).unwrap_or_else(|e| panic!("edge-{id}: {e}"));
        let receiver = serde_json::from_value(picked["receiver"].clone()).unwrap();
        let selection = Selection::default();
        let edges = resolved_edges(&picked, &selection).unwrap();
        assert_eq!(edges.len(), 1);
        let curve = edges[0].curve;
        seen[usize::from(curve.sweep() != 0.)] = true;
        let pattern = Chamfer::new(
            edges,
            Settings {
                width: 0.32,
                tip_offset: Some(0.08),
                max_pass_width: Some(0.16),
                stock_to_leave: 0.02,
            },
            selection,
        )
        .with_receivers([(id.to_string(), receiver)].into())
        .protect_sharp_caps();
        let chart = PlaneChart::new(
            Rigid::from_rotation_translation(chipwise_geom::glam::DQuat::IDENTITY, Point3::ZERO)
                .unwrap(),
        );
        let cutter = Cutter::new(
            CutterShape::Chamfer {
                diameter: 4.,
                tip_diameter: 0.5,
                half_angle: std::f64::consts::FRAC_PI_4,
            },
            2.,
        )
        .unwrap();
        let ctx = PatternCtx {
            op: &OpId("slot".into()),
            chart: &chart,
            region: None,
            cutter: &cutter,
            tolerance: &ToleranceBudget::finishing().scaled_to(0.02).unwrap(),
            stock: None,
            depth: 0.,
            cancellation: &Default::default(),
        };
        if curve.sweep() == 0. {
            // A region clipped through the middle of the wall limits both
            // granted material and the tool contact. Do not bridge its end.
            let left = chipwise_geom::plane2d::Region2::rectangle(
                Point2::new(-10., -10.),
                Point2::new(0., 10.),
            )
            .unwrap();
            let limited = PatternCtx {
                region: Some(&left),
                ..ctx
            };
            let cut = pattern.generate(&limited).unwrap();
            assert_eq!(cut.len(), 2);
            assert!(
                pattern
                    .notes()
                    .iter()
                    .any(|n| n.reason == SkipReason::Clearance && n.at.x > 0.)
            );
            for pass in cut {
                let Pass::Chart { path, .. } = pass else {
                    panic!()
                };
                assert!(
                    path.segments
                        .iter()
                        .all(|seg| seg.from().x < 0. && seg.to().x < 0.)
                );
            }
            let granted = pattern.authorized_removal(&limited).unwrap();
            for x in [-2., 2.] {
                let p = Point3::new(x, curve.from().y, 12. + slope * x);
                assert_eq!(granted.contains(p), x < 0.);
            }
        }
        let passes = pattern.generate(&ctx).unwrap();
        assert_eq!(passes.len(), 2, "{:?}", pattern.notes());
        assert_eq!(pattern.notes().len(), 2);
        for (pass, width) in passes.iter().zip([0.15, 0.30]) {
            let Pass::Chart { path, .. } = pass else {
                panic!()
            };
            let z = path.depths.as_ref().unwrap();
            // Sweep the actual strokes, including their interpolated depths.
            // A radial offset alone misses the varying tangent on the ends.
            let mut tips = Vec::new();
            for (i, seg) in path.segments.iter().enumerate() {
                for j in 0..=50 {
                    let t = j as f64 / 50.;
                    tips.push((seg.point_at(t), z[i] + t * (z[i + 1] - z[i])));
                }
            }
            for t in [0., 0.2, 0.4, 0.6, 0.8, 1.] {
                let p = curve.point_at(t);
                let n = curve.tangent_at(t).unwrap().get().perp();
                let floor = |w: f64| {
                    tips.iter()
                        .map(|(tip, z)| z + ((p + n * w).distance(*tip) - 0.25).max(0.))
                        .fold(f64::INFINITY, f64::min)
                };
                if t == 0. || t == 1. {
                    assert!(floor(0.) > 12. + slope * p.x);
                    continue;
                }
                assert!((floor(width) - (12. + slope * (p.x + n.x * width))).abs() < 0.004);
            }
        }
    }
    assert_eq!(seen, [true, true]);
}

#[test]
fn explicit_analytic_chamfer_has_no_step_in_width_at_level() {
    use chipwise_camcore::pattern::{Pass, Pattern, PatternCtx};
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_ops_prismatic::chamfer::Receiver;
    let chart = PlaneChart::new(
        Rigid::from_rotation_translation(chipwise_geom::glam::DQuat::IDENTITY, Point3::ZERO)
            .unwrap(),
    );
    let cutter = Cutter::new(
        CutterShape::Chamfer {
            diameter: 4.,
            tip_diameter: 0.5,
            half_angle: std::f64::consts::FRAC_PI_4,
        },
        2.,
    )
    .unwrap();
    let ctx = PatternCtx {
        op: &OpId("level boundary".into()),
        chart: &chart,
        region: None,
        cutter: &cutter,
        tolerance: &ToleranceBudget::finishing().scaled_to(0.1).unwrap(),
        stock: None,
        depth: 0.,
        cancellation: &Default::default(),
    };
    // One line at Y0. The receiver rises along X. At X0 the exact leg
    // can be read from the envelope of the emitted cone over that section.
    for slope in [None, Some(-1e-5), Some(0.), Some(1e-5)] {
        let edge = Edge {
            id: "wall".into(),
            curve: Seg2::Line {
                from: Point2::new(-5., 0.),
                to: Point2::new(5., 0.),
            },
            top: 0.,
            faces: vec![FaceId(0), FaceId(1)],
            modeled: None,
            wall_draft: 0.,
        };
        let mut pattern = Chamfer::new(
            vec![edge],
            Settings {
                width: 0.25,
                tip_offset: Some(0.05),
                stock_to_leave: 0.,
                max_pass_width: None,
            },
            Selection::default(),
        )
        .with_planar_reserve(0.04);
        if let Some(slope) = slope {
            let plane = Receiver::Plane {
                origin: Point3::ZERO,
                normal: Vec3::new(-slope, 0., 1.).normalize(),
            };
            pattern = pattern.with_receivers([("wall".into(), plane)].into());
        }
        let passes = pattern.generate(&ctx).unwrap();
        let [Pass::Chart { info, path, .. }] = passes.as_slice() else {
            panic!()
        };
        let mut width = 0_f64;
        for (i, seg) in path.segments.iter().enumerate() {
            for f in 0..=100 {
                let t = f as f64 / 100.;
                let p = seg.point_at(t);
                let z = path
                    .depths
                    .as_ref()
                    .map_or(info.depth, |d| d[i] + t * (d[i + 1] - d[i]));
                let r = 0.25 - z;
                if p.x.abs() < r {
                    width = width.max(p.y + (r * r - p.x * p.x).sqrt());
                }
            }
        }
        let expected = if slope.is_some() { 0.25 } else { 0.21 };
        assert!(
            (width - expected).abs() < 1e-6,
            "slope {slope:?} width {width}"
        );
    }
}
