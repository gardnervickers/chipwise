use chipwise_camcore::{
    axis::Fixed,
    chart::PlaneChart,
    link::EntryStyle,
    pattern::TraceCurve,
    pipeline::{CollisionResponse, MoveFeeds},
};
use chipwise_geom::{
    Point2, Point3, Polyline2, Rigid, Unit3, glam::DQuat, tolerance::ToleranceBudget,
};
use chipwise_toolpath::{OpId, ToolId, ValidateOptions};
use serde_json::json;

use super::*;
use crate::{NO_TOOLPATHS, OperationTargets, Planner, analyse_step};

mod rest;
pub(super) mod stock_timing;
mod surface;
mod timing;

const SAMPLE: &[u8] = include_bytes!("../../../../cam/fixtures/step-units/cube-mm.step");
const MOLD: &[u8] = include_bytes!("../../../../cam/samples/mold.step");

#[test]
fn mold_chart_containment_outside_stock_is_refused() {
    let part = analyse_step(MOLD).unwrap();
    let mut planner = Planner::default();
    let suggested = planner
        .plan_preview_with_registry(&part, Job::default(), &NextRegistry::default())
        .unwrap();
    let job = suggested.job.clone();
    let coordinates =
        crate::plan::setup_coordinates(part.bbox, &job.stock, &job.setups[0]).unwrap();
    assert_eq!(coordinates.stock.max[..2], [114.0, 84.0]);

    for kind in ["parallel_finish", "waterline_finish"] {
        let mut job = job.clone();
        let id = enable_mold_finish(
            &mut job,
            &part,
            kind,
            json!({"minX": 200.0, "maxX": 220.0, "minY": 5.0, "maxY": 10.0}),
        );
        let planned = planner.plan_preview(&part, job).unwrap();
        let finish = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == id)
            .unwrap();
        assert_eq!(finish.status.as_deref(), Some("refused"), "{kind}");
        let reason = finish.reason.as_deref().unwrap();
        assert!(reason.contains("Containment boundary 1"), "{reason}");
        assert!(reason.contains("the incoming stock"), "{reason}");
        assert!(!planned.has_toolpaths(), "{kind}");
    }
}

#[test]
fn mold_partial_chart_containment_cuts_only_where_the_cutter_finds_surface() {
    use chipwise_toolpath::{MoveKind, Span};

    let part = analyse_step(MOLD).unwrap();
    let mut planner = Planner::default();
    let suggested = planner
        .plan_preview_with_registry(&part, Job::default(), &NextRegistry::default())
        .unwrap();
    let mut job = suggested.job.clone();
    let coordinates =
        crate::plan::setup_coordinates(part.bbox, &job.stock, &job.setups[0]).unwrap();
    let id = enable_mold_finish(
        &mut job,
        &part,
        "parallel_finish",
        json!({"minX": 60.0, "maxX": 68.0, "minY": -15.0, "maxY": 20.0}),
    );
    let finish = job.operations.iter_mut().find(|op| op.id == id).unwrap();
    // Sweep from beyond the front stock edge into the high flat of the Mold.
    finish
        .overrides
        .insert("pass_angle_deg".into(), json!(90.0));
    finish.overrides.insert("floor_z_mm".into(), json!(-1.25));

    let planned = planner.plan_preview(&part, job).unwrap();
    for setup in planned.plan["setups"].as_array().unwrap() {
        for op in setup["operations"].as_array().unwrap() {
            if op["id"] == id.as_str() {
                let mut op = op.clone();
                for (_, v) in op.as_object_mut().unwrap().iter_mut() {
                    if v.to_string().len() > 300 { *v = json!(format!("<{} chars>", v.to_string().len())); }
                }
                eprintln!("DIAGOP {op}");
            }
        }
    }
    let path = NextRegistry::production()
        .plan_operation(&planned, &id)
        .unwrap();
    let finish = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    assert!(
        finish.readouts["trimmed"]["faces"]
            .as_u64()
            .is_some_and(|count| count > 0),
        "The resolver must report locate misses on the unsupported end of this raster"
    );
    let origin = Point3::from_array(coordinates.origin_model);
    assert_eq!(path.tool.0, "bull6r1");
    // The 6 mm cutter can touch the part edge even with its center just
    // outside the stock. Its edge cannot reach from the rest of the sweep.
    let min_supported_y = part.bbox.min[1] - origin.y - 3.0 - planned.job.finish_tolerance_mm;
    let mut cuts = 0;
    for span in &path.spans {
        if let Span::ConstantAxis { moves, .. } = span {
            for motion in moves {
                if motion.kind == MoveKind::Cut {
                    assert!(motion.curve.bounds().min.y - origin.y >= min_supported_y);
                    assert!(!motion.tag.source.is_empty(), "{motion:?}");
                    cuts += 1;
                }
                if motion.kind == MoveKind::Plunge {
                    assert!(motion.curve.end().y - origin.y >= min_supported_y);
                }
            }
        }
    }
    assert!(cuts > 0);
}

#[test]
fn side_edge_loop_plans_in_the_indexed_operation_chart() {
    use chipwise_toolpath::{MoveKind, Span};
    let part = analyse_step(SAMPLE).unwrap();
    let edges = part.mesh["edges"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .filter(|(_, edge)| {
            edge.as_array()
                .unwrap()
                .iter()
                .skip(1)
                .step_by(3)
                .all(|v| (v.as_f64().unwrap() - part.bbox.max[1]).abs() < 1e-6)
        })
        .map(|(i, _)| format!("edge-{i}"))
        .collect::<Vec<_>>();
    assert_eq!(edges.len(), 4);
    let job: Job = serde_json::from_value(json!({
        "machine":"xyza-table","workholding":"none",
        "stock":{"kind":"offset","sides":0,"top":0},
        "setups":[{"id":"top","side":"top","fixture":"none"}],
    }))
    .unwrap();
    let mut planner = Planner::default();
    let mut job = planner
        .plan_preview_with_registry(&part, job, &NextRegistry::default())
        .unwrap()
        .job;
    for op in &mut job.operations {
        op.enabled = false;
    }
    let id = "30ce5038-a323-4250-9d7f-453152de8981";
    job.operations.push(
        serde_json::from_value(json!({
            "id":id,"kind":"waterline_finish","setup":"top",
            "orientation":{"kind":"rotary","a":90},
            "geometry":{"floor_z":25.0},
            "overrides":{"tool":"bull6r1","boundary":{
                "source":{"kind":"edgeLoop","edges":edges},"mode":"on","offset":-3.0
            }}
        }))
        .unwrap(),
    );
    let planned = planner.plan_preview(&part, job).unwrap();
    let op = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    assert_eq!(op.status.as_deref(), Some("planned"), "{:?}", op.reason);
    assert_eq!(
        op.readouts["selectionFrame"]["originModel"],
        json!([0., 0., 25.4])
    );
    let path = NextRegistry::production()
        .plan_operation(&planned, id)
        .unwrap();
    let mut cuts = 0;
    for span in &path.spans {
        if let Span::ConstantAxis { axis, moves } = span {
            for motion in moves.iter().filter(|m| m.kind == MoveKind::Cut) {
                let p = motion.curve.end();
                assert!(axis.get().distance(Point3::Y) < 1e-8);
                assert!((p.y - 25.4).abs() < 0.1, "{p:?}");
                assert!(
                    (p.x - 3.)
                        .abs()
                        .min((p.x - 22.4).abs())
                        .min((p.z - 3.).abs())
                        .min((p.z - 22.4).abs())
                        < 0.1,
                    "{p:?}"
                );
                cuts += 1;
            }
        }
    }
    assert!(cuts > 0);
}

/// Adds a `kind` surface finish over every face of the Mold, as the old
/// default job suggested it, and returns its id.
fn add_mold_finish(job: &mut Job, part: &crate::Part, kind: &str) -> String {
    let faces = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|face| face["id"].as_u64())
        .collect();
    // A corner-radius cutter on the Mold's tight blends, and waterline
    // levels only on the steep band.
    let overrides = if kind == "waterline_finish" {
        json!({"tool": "bull6r1", "slope_from_deg": 45.0})
    } else {
        json!({"tool": "bull6r1"})
    };
    job.add_operation(
        kind,
        "top",
        OperationTargets {
            faces,
            ..Default::default()
        },
        None,
        serde_json::from_value(overrides).unwrap(),
    )
    .unwrap()
}

fn enable_mold_finish(job: &mut Job, part: &crate::Part, kind: &str, containment: Value) -> String {
    let id = add_mold_finish(job, part, kind);
    let finish = job.operations.iter_mut().find(|op| op.id == id).unwrap();
    finish.overrides.insert("containment".into(), containment);
    let id = finish.id.clone();
    for op in &mut job.operations {
        op.enabled = op.id == id;
    }
    id
}

#[test]
fn production_registry_plans_the_mold_waterline_finish() {
    let part = analyse_step(MOLD).unwrap();
    let mut planner = Planner::default();
    let suggested = planner
        .plan_preview_with_registry(&part, Job::default(), &NextRegistry::default())
        .unwrap();
    let mut job = suggested.job.clone();
    let id = add_mold_finish(&mut job, &part, "waterline_finish");
    let finish = job.operations.iter_mut().find(|op| op.id == id).unwrap();
    // Give the finishing regression the shallow band just below the part top.
    finish.overrides.insert("floor_z_mm".into(), json!(-1.25));
    let id = finish.id.clone();
    for operation in &mut job.operations {
        operation.enabled = operation.id == id;
    }
    let planned = planner.plan_preview(&part, job).unwrap();
    let registry = NextRegistry::production();
    assert!(registry.supports("parallel_finish"));
    let path = registry.plan_operation(&planned, &id).unwrap();
    assert!(path.cutting_length() > 0.0);
    path.validate(&ValidateOptions {
        budget: ToleranceBudget::finishing()
            .scaled_to(planned.job.finish_tolerance_mm)
            .unwrap(),
        ..ValidateOptions::default()
    })
    .unwrap();
}

#[test]
fn production_registry_plans_swarf_for_a_selected_step_wall() {
    let part = analyse_step(SAMPLE).unwrap();
    let wall = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|face| face["kind"] == "plane" && face["direction"] == json!([-1., 0., 0.]))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let mut planner = Planner::default();
    let mut job = planner
        .plan_preview_with_registry(
            &part,
            Job {
                machine: "generic-tcp-trunnion".into(),
                workholding: Some(crate::Workholding::None),
                setups: vec![Setup::default()],
                stock: Stock::Offsets {
                    min: [0.0; 3],
                    max: [0.0; 3],
                },
                ..Job::default()
            },
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    for operation in &mut job.operations {
        operation.enabled = false;
    }
    let id = job
        .add_operation(
            "swarf",
            "top",
            OperationTargets {
                faces: vec![wall],
                ..Default::default()
            },
            None,
            serde_json::from_value(json!({"tool":"em10","max_segment_mm":2.0})).unwrap(),
        )
        .unwrap();
    let planned = planner.plan_preview(&part, job).unwrap();
    let path = NextRegistry::production()
        .plan_operation(&planned, &id)
        .unwrap();
    assert!(path.cutting_length() > 20.0);
    let env = environment::ProgramGeometry::new(&part, &planned.job).unwrap();
    assert_eq!(env.machine.rotaries().len(), 2);
    let operation = planned
        .job
        .operations
        .iter()
        .find(|operation| operation.id == id)
        .unwrap();
    let passes = operation.readouts["swarfDeviation"]["passes"]
        .as_array()
        .unwrap();
    assert!(!passes.is_empty());
    assert!(passes.iter().all(|pass| pass["face"] == wall));
    // The readouts say how far the tool leans and on how many faces it cuts.
    assert_eq!(operation.readouts["swarfFlankFaces"], 1);
    let tilt = operation.readouts["swarfMaxTiltDeg"].as_f64().unwrap();
    assert!((0.0..=90.0).contains(&tilt), "{tilt}");
}

#[test]
fn swarf_finish_plans_with_its_limits_and_refuses_a_boundary() {
    let part = analyse_step(SAMPLE).unwrap();
    let wall = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|face| face["kind"] == "plane" && face["direction"] == json!([-1., 0., 0.]))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let limits = json!({
        "containment":{"minX":-500.,"maxX":500.,"minY":-500.,"maxY":500.},
        "avoid":[],
        "height":{"bottom":-500.,"top":500.},
        "slope_from_deg":0.,
        "slope_to_deg":90.,
    });
    let boundary = json!({
        "boundary":{"source":{"kind":"silhouette"},"mode":"center"},
    });
    for (settings, refused) in [(&limits, false), (&boundary, true)] {
        let mut overrides = json!({"tool":"em10","max_segment_mm":2.0});
        for (key, value) in settings.as_object().unwrap() {
            overrides[key] = value.clone();
        }
        let mut planner = Planner::default();
        let mut job = planner
            .plan_preview_with_registry(
                &part,
                Job {
                    machine: "generic-tcp-trunnion".into(),
                    workholding: Some(crate::Workholding::None),
                    setups: vec![Setup::default()],
                    stock: Stock::Offsets {
                        min: [0.0; 3],
                        max: [0.0; 3],
                    },
                    ..Job::default()
                },
                &NextRegistry::default(),
            )
            .unwrap()
            .job;
        for operation in &mut job.operations {
            operation.enabled = false;
        }
        let id = job
            .add_operation(
                "swarf",
                "top",
                OperationTargets {
                    faces: vec![wall],
                    ..Default::default()
                },
                None,
                serde_json::from_value(overrides).unwrap(),
            )
            .unwrap();
        let planned = planner.plan_preview(&part, job).unwrap();
        let outcome = planned
            .operation_outcomes
            .iter()
            .find(|outcome| outcome["id"] == id.as_str())
            .unwrap();
        if refused {
            assert_eq!(outcome["status"], "refused", "{outcome:?}");
            assert_eq!(outcome["diagnostic"]["code"], "invalid_selection");
            assert!(outcome["diagnostic"]["settings"]["boundary"].is_string());
        } else {
            assert_ne!(
                outcome["diagnostic"]["code"], "invalid_selection",
                "{outcome:?}"
            );
            let path = NextRegistry::production()
                .plan_operation(&planned, &id)
                .unwrap();
            assert!(path.cutting_length() > 20.0);
        }
    }
}

#[test]
fn parallel_finish_replays_only_the_authored_mold_dome_faces() {
    let part = analyse_step(MOLD).unwrap();
    let mesh = environment::part_mesh(&part).unwrap();
    let center = Point2::new(-28.0, 0.0);
    let dome_faces: Vec<_> = mesh
        .faces()
        .iter()
        .filter_map(|face| {
            let mut points = mesh
                .face_triangle_ranges(face.id)
                .iter()
                .flat_map(|range| range.clone())
                .flat_map(|i| mesh.triangles()[i as usize])
                .map(|i| mesh.vertices()[i as usize])
                .peekable();
            points.peek()?;
            points
                .all(|p| p.z >= 25.0 - 1e-5 && p.truncate().distance(center) < 19.0)
                .then_some(u64::from(face.id.0))
        })
        .collect();
    assert!(dome_faces.len() >= 2, "{dome_faces:?}");
    let mut planner = Planner::default();
    let mut job = planner
        .plan_preview_with_registry(&part, Job::default(), &NextRegistry::default())
        .unwrap()
        .job;
    for op in &mut job.operations {
        op.enabled = false;
    }
    let id = job
        .add_operation(
            "parallel_finish",
            "top",
            OperationTargets {
                faces: dome_faces.clone(),
                ..Default::default()
            },
            None,
            serde_json::from_value(json!({"stepover_mm": 0.6})).unwrap(),
        )
        .unwrap();
    let mut registry = NextRegistry::default();
    registry.register("parallel_finish", MoldDomeReplay);
    let planned = planner
        .plan_preview_with_registry(&part, job, &registry)
        .unwrap();
    let path = registry.plan_operation(&planned, &id).unwrap();
    assert!(path.cutting_length() > 20.0);
    let tool_id = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap()
        .calculated
        .as_ref()
        .unwrap()["tool"]
        .as_str()
        .unwrap();
    assert_eq!(tool_id, path.tool.0);
    let tool = crate::effective_tool_library(&planned.job).unwrap()["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == tool_id)
        .unwrap()
        .clone();
    let tool_radius = tool["diameter"].as_f64().unwrap() * 0.5;
    for span in &path.spans {
        if let chipwise_toolpath::Span::ConstantAxis { moves, .. } = span {
            for motion in moves
                .iter()
                .filter(|motion| motion.kind == chipwise_toolpath::MoveKind::Cut)
            {
                assert!(!motion.tag.source.is_empty());
                assert!(
                    motion
                        .tag
                        .source
                        .iter()
                        .all(|id| dome_faces.contains(&u64::from(*id)))
                );
                for tip in [motion.curve.start(), motion.curve.end()] {
                    assert!(
                        tip.truncate().distance(center) <= 18.0 + tool_radius + 0.05,
                        "{tip}"
                    );
                }
            }
        }
    }
}

// Reproduce stock left around the boss by roughing. The app adapter still
// receives the full mold for contact and protection and uses its real tool.
struct MoldDomeReplay;

impl NextPlanner for MoldDomeReplay {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        _: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        use chipwise_camcheck::{Case, ToolDefinition};
        use chipwise_camcore::select::Target;
        use chipwise_gate::{GateRun, Slice};
        use chipwise_sim::stock::StockShape;

        let mesh = environment::part_mesh(input.part).unwrap();
        let setup = setup_mount(input.resolved_setup).unwrap();
        let library = import_library(&crate::effective_tool_library(input.job).unwrap()).unwrap();
        let operation = input.operation;
        let mut case = Case::from_mesh(
            "wp26/mold-dome",
            "Mold dome with local stock after roughing",
            mesh,
            StockShape::Box {
                min: [-35.0, -7.0, 30.70],
                max: [-21.0, 7.0, 31.25],
            },
        );
        case.tolerance_mm = input.job.finish_tolerance_mm;

        next_surface::FinishingPlanner.plan(input, &|op, link_options| {
            let Target::Faces(faces) = &op.selection().target else {
                panic!("the app failed to attach the resolved mold dome faces");
            };
            let tool = tool_definition(&library, operation, &op.tool.0).unwrap();
            let mut case = case.clone();
            case.tools.push(ToolDefinition {
                holder: library.holder_for(&tool).cloned(),
                definition: tool,
                tool_number: 1,
            });
            // The blend at the foot of the dome is outside this coverage gate.
            // Scope leftover to the flat cap and retain the full part for gouge.
            let cap = faces
                .iter()
                .copied()
                .find(|&face| {
                    case.part
                        .face_triangle_ranges(face)
                        .iter()
                        .flat_map(|range| range.clone())
                        .flat_map(|i| case.part.triangles()[i as usize])
                        .all(|i| (case.part.vertices()[i as usize].z - 31.0).abs() < 1e-5)
                })
                .expect("mold dome cap");
            case.face_sets.insert("cap".into(), [cap].into());
            let report = GateRun::run(&Slice {
                preparation: &[],
                case: &case,
                operation: op,
                machine: "xyz",
                dialect: "iso-tcp",
                setup: setup.clone(),
                target_faces: &["cap".into()],
                spacing_mm: 0.22,
                link_options,
                assembly: None,
            });
            if let Some(failure) = report.failure {
                return Err(input_error(operation, failure.to_string()));
            }
            let metrics = report.metrics.unwrap();
            eprintln!(
                "mold dome replay: gouge {:.6} mm, {} collisions",
                metrics.gouge_max_mm,
                metrics.collisions.len()
            );
            Ok(
                PlannedOperation::with_path(report.canonical.unwrap(), op.allowance)
                    .with_spindle_rpm(10_000.0),
            )
        })
    }
}

#[test]
fn workbench_finishing_targets_resolve_edges_and_features_to_faces() {
    let part = analyse_step(MOLD).unwrap();
    let registry = NextRegistry::default();
    let mut planner = Planner::default();
    let base = planner
        .plan_preview_with_registry(&part, Job::default(), &registry)
        .unwrap();
    let id = &base
        .job
        .operations
        .iter()
        .find(|op| op.kind == spec::targets::STEEP_SHALLOW_FINISH)
        .unwrap()
        .id;

    let upward = |id: u64| {
        part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .any(|face| {
                face["id"].as_u64() == Some(id)
                    && face["kind"] == "plane"
                    && face["direction"][2].as_f64().is_some_and(|z| z > 0.99)
            })
    };
    let (edge, owners) = part
        .edge_faces()
        .unwrap()
        .into_iter()
        .enumerate()
        .find(|(_, owners)| owners.len() == 2 && owners.iter().any(|&id| upward(id as u64)))
        .expect("mold edge with an upward incident face");
    let feature = part.analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| {
            feature["faces"]
                .as_array()
                .is_some_and(|faces| faces.iter().filter_map(Value::as_u64).any(upward))
        })
        .expect("mold feature with an upward face");
    for (targets, mut expected) in [
        (
            OperationTargets {
                edges: vec![edge.to_string()],
                ..Default::default()
            },
            owners.into_iter().map(|id| id as u64).collect::<Vec<_>>(),
        ),
        (
            OperationTargets {
                features: vec![feature["id"].as_str().unwrap().into()],
                ..Default::default()
            },
            feature["faces"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_u64)
                .collect(),
        ),
    ] {
        let mut job = base.job.clone();
        let operation = job.operations.iter_mut().find(|op| &op.id == id).unwrap();
        operation.set_targets(targets);
        assert!(operation.targets.is_none());
        base.validate_target_edit(job.clone(), id, &part).unwrap();
        let selected = planner
            .plan_preview_with_registry(&part, job, &registry)
            .unwrap();
        let target = selected.plan["setups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|setup| setup["operations"].as_array().unwrap())
            .find(|target| target["id"] == *id)
            .unwrap();
        expected.sort_unstable();
        expected.dedup();
        assert_eq!(target["target_faces"], json!(expected));
    }
}

#[test]
fn saved_engine_fields_are_ignored_in_an_empty_program() {
    let part = analyse_step(SAMPLE).unwrap();
    let mut planner = Planner::default();
    let registry = NextRegistry::default();
    let baseline = planner
        .plan_preview_with_registry(&part, Job::default(), &registry)
        .unwrap();
    assert_eq!(baseline.job.setups.len(), 1);
    let mut old = serde_json::to_value(&baseline.job).unwrap();
    old["engine"] = json!("next");
    // Both camlib and next used to be persisted as strings.
    old["operations"][0]["engine"] = json!("next");

    let planned = planner
        .plan_preview_with_registry(&part, serde_json::from_value(old).unwrap(), &registry)
        .unwrap();
    let saved = serde_json::to_value(&planned.job).unwrap();
    assert!(saved.get("engine").is_none());
    assert!(saved["operations"][0].get("engine").is_none());
    assert_eq!(planned.operation_outcomes, baseline.operation_outcomes);
    assert!(!planned.has_toolpaths());
    assert_eq!(planned.export.blocking_reasons, [NO_TOOLPATHS]);
    assert_eq!(planned.readiness["state"], "empty");
    assert_eq!(planned.readiness["blockers"], json!([]));
    for op in &planned.job.operations {
        assert_eq!(op.status.as_deref(), Some("unavailable"));
        assert_eq!(
            op.reason.as_deref(),
            Some(format!("no strategy available yet for {}", op.kind).as_str())
        );
    }
}

struct TestPlanner;

impl NextPlanner for TestPlanner {
    fn plan(
        &self,
        input: NextPlanInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, NextPlanError> {
        assert_eq!(input.operation.kind, "facing");
        assert_eq!(input.operation.setup, input.setup.id);
        assert_eq!(input.geometry["id"], input.operation.id);
        assert!(input.stock_bounds.max[2] > input.part.bbox.max[2]);
        assert!(!input.tools.is_empty());
        assert!(input.tool.is_some());
        assert!(input.operation.calculated.as_ref().unwrap()["feed_mm_min"].is_number());
        assert!(input.machine.max_feed_mm_min > 0.);
        let depth = input.part.bbox.max[2];
        let pattern = TraceCurve::new(
            Polyline2::new(vec![Point2::new(5., 10.), Point2::new(15., 10.)]).unwrap(),
            depth,
        );
        chain(
            &OpInput {
                op: OpId(input.operation.id.clone()),
                tool: ToolId(input.tool.unwrap()["id"].as_str().unwrap().into()),
                chart: &PlaneChart::new(
                    Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
                ),
                region: None,
                pattern: &pattern,
                policy: &Fixed(Unit3::Z),
                projection: Default::default(),
                fit_located_arcs: false,
                collision_response: CollisionResponse::Fail,
                allowance: 0.1,
                depth,
                feeds: MoveFeeds {
                    cut: 120.,
                    lead: 100.,
                    plunge: 80.,
                    ramp: 100.,
                    link: 120.,
                    retract: 200.,
                    rapid: None,
                },
                clearance_margin: 4.,
                parameters: Default::default(),
            },
            LinkOptions {
                entry: vec![EntryStyle::RampAlongPass {
                    ramp_angle: 35_f64.to_radians(),
                }],
                ..LinkOptions::default()
            },
        )
        .map(|planned| planned.with_spindle_rpm(10_000.0))
    }
}

#[test]
fn registered_operations_contribute_canonical_toolpaths_in_job_order() {
    let part = analyse_step(SAMPLE).unwrap();
    let mut planner = Planner::default();
    let mut baseline = planner
        .plan_preview_with_registry(&part, Job::default(), &NextRegistry::default())
        .unwrap();
    let facing = baseline
        .job
        .operations
        .iter()
        .find(|op| op.kind == "facing")
        .unwrap();
    let first = facing.id.clone();
    let setup = facing.setup.clone();
    let second = baseline.job.duplicate_operation(&first).unwrap();
    let third = baseline
        .job
        .add_operation(
            "facing",
            &setup,
            OperationTargets::default(),
            Some(&second),
            Default::default(),
        )
        .unwrap();

    let local = baseline
        .job
        .operations
        .iter()
        .filter(|op| op.setup == setup)
        .map(|op| op.id.clone())
        .rev()
        .collect::<Vec<_>>();
    baseline.job.reorder_operations(&setup, &local).unwrap();
    baseline
        .job
        .operations
        .iter_mut()
        .find(|op| op.id == second)
        .unwrap()
        .enabled = false;

    let mut registry = NextRegistry::default();
    registry.register("facing", TestPlanner);
    let planned = planner
        .plan_preview_with_registry(&part, baseline.job, &registry)
        .unwrap();
    let program = planned
        .programs
        .iter()
        .find(|program| program.setup == setup)
        .unwrap();
    let operation_ids = program
        .toolpaths
        .iter()
        .map(|toolpath| toolpath.op.0.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        operation_ids,
        [&third, &first],
        "{:?}",
        planned.operation_outcomes
    );
    assert!(planned.has_toolpaths());
    let validation = ValidateOptions {
        budget: ToleranceBudget::finishing()
            .scaled_to(planned.job.finish_tolerance_mm)
            .unwrap(),
        ..ValidateOptions::default()
    };
    for path in &program.toolpaths {
        assert_eq!(path, registry.plan_operation(&planned, &path.op.0).unwrap());
        path.validate(&validation).unwrap();
    }
}

#[test]
fn pocket_alias_preserves_programmed_cutting_parameters() {
    use spec::params::{
        CUT_DIRECTION, ENGAGEMENT, FLOOR_Z, LEAVE_FLOORS, LEAVE_WALLS, Param, SPINDLE_RPM,
        STEPDOWN, STEPOVER,
    };

    fn parameter<'a, T: ?Sized>(
        operation: &'a Operation,
        param: &Param<T>,
    ) -> Option<&'a serde_json::Value> {
        param
            .get_resolved(&operation.params)
            .or_else(|| operation.overrides.get(param.key()))
            .or_else(|| param.get(operation.calculated.as_ref()?))
    }

    let part = analyse_step(SAMPLE).unwrap();
    let registry = NextRegistry::default();
    let mut planner = Planner::default();
    let mut job = planner
        .plan_preview_with_registry(&part, Job::default(), &registry)
        .unwrap()
        .job;
    let setup = job.setups[0].id.clone();
    let requested_numbers = [
        (&FLOOR_Z, json!(-6.0)),
        (&STEPDOWN, json!(5.0)),
        (&STEPOVER, json!(1.7)),
        (&LEAVE_WALLS, json!(0.42)),
        (&LEAVE_FLOORS, json!(0.16)),
        (&ENGAGEMENT, json!(16.0)),
    ];
    let cut_direction = json!("conventional");
    let pocket = job
        .add_operation(
            "pocket",
            &setup,
            OperationTargets::default(),
            None,
            requested_numbers
                .iter()
                .map(|(param, value)| (param.key().to_string(), value.clone()))
                .chain([(CUT_DIRECTION.key().to_string(), cut_direction.clone())])
                .collect(),
        )
        .unwrap();
    let planned = planner
        .plan_preview_with_registry(&part, job, &registry)
        .unwrap();
    let operation = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == pocket)
        .unwrap();
    assert_eq!(operation.kind, "roughing");
    assert!(
        SPINDLE_RPM
            .decode(parameter(operation, &SPINDLE_RPM))
            .is_some(),
        "{:?}",
        operation.calculated
    );
    for (param, expected) in requested_numbers {
        assert_eq!(
            parameter(operation, param),
            Some(&expected),
            "{}",
            param.key()
        );
    }
    assert_eq!(parameter(operation, &CUT_DIRECTION), Some(&cut_direction));
}

#[test]
#[ignore = "diagnostic"]
fn diag_mold_parallel_entries_and_order() {
    use chipwise_toolpath::{MoveKind, Span};
    let part = analyse_step(MOLD).unwrap();
    let mut planner = Planner::default();
    let suggested = planner
        .plan_preview_with_registry(&part, Job::default(), &NextRegistry::default())
        .unwrap();
    let mut job = suggested.job.clone();
    let kind = std::env::var("DIAG_KIND").unwrap_or("parallel_finish".into());
    let id = add_mold_finish(&mut job, &part, &kind);
    if let Ok(order) = std::env::var("DIAG_ORDER") {
        let op = job.operations.iter_mut().find(|op| op.id == id).unwrap();
        op.overrides.insert(spec::params::LINK_ORDER.key().into(), json!(order));
    }
    for op in &mut job.operations {
        if op.kind == spec::targets::STEEP_SHALLOW_FINISH && op.id != id {
            op.enabled = false;
        }
        eprintln!("DIAG op {} {} enabled={}", op.kind, op.name, op.enabled);
    }
    let planned = planner.plan_preview(&part, job).unwrap();
    let op = planned.job.operations.iter().find(|op| op.id == id).unwrap();
    eprintln!("DIAG status {:?} {:?} tool {}", op.status, op.reason, op.calculated.as_ref().map(|c| c["tool"].clone()).unwrap_or_default());
    let staged = Planner::default().plan_with_final_stock(&part, planned.job.clone()).unwrap();
    let path = staged
        .programs
        .iter()
        .flat_map(|program| &program.toolpaths)
        .find(|path| path.op.0 == id)
        .unwrap()
        .clone();
    eprintln!("DIAG staged outcome {:?}", staged.operation_outcomes.iter().find(|op| op["id"] == id.as_str()).map(|o| (o["status"].clone(), o["reason"].clone())));
    use chipwise_stockview::StockView;
    let stock = staged
        .programs
        .iter()
        .find_map(|program| program.incoming_stock.get(&id))
        .expect("incoming stock");
    let rim = |p: Point3, r: f64| -> Vec<Point3> {
        let mut v = vec![p];
        for k in 0..12 {
            let a = k as f64 * std::f64::consts::TAU / 12.0;
            v.push(p + chipwise_geom::Vec3::new(r * a.cos(), r * a.sin(), 0.0));
        }
        v
    };
    let in_stock = |p: Point3| {
        stock
            .occupied_batch(&rim(p + chipwise_geom::Vec3::new(0.0, 0.0, 0.05), 2.9))
            .into_iter()
            .any(|o| o.is_ok_and(|o| o.inside))
    };
    let (mut ramp_air, mut ramp_stock) = (0.0f64, 0.0f64);
    let mut skins = [0usize; 6];
    let mut prev_kind = None;
    let mut piece_starts = Vec::new();
    let mut entries = std::collections::BTreeMap::<String, (usize, f64)>::new();
    let mut entry: Vec<(MoveKind, f64, Point3, Point3)> = Vec::new();
    let mut printed = 0;
    for span in &path.spans {
        let Span::ConstantAxis { moves, .. } = span else { continue };
        for m in moves {
            let (a, b) = (m.curve.start(), m.curve.end());
            match m.kind {
                MoveKind::Cut => {
                    if prev_kind != Some(MoveKind::Cut) {
                        piece_starts.push(a);
                        let key = entry.iter().map(|e| format!("{:?}", e.0)).collect::<Vec<_>>().join("+");
                        let len: f64 = entry.iter().map(|e| e.1).sum();
                        let slot = entries.entry(if key.is_empty() { "none".into() } else { key }).or_default();
                        slot.0 += 1;
                        slot.1 += len;
                        if entry.iter().any(|e| e.0 == MoveKind::Ramp) {
                            for e in entry.iter().filter(|e| e.0 == MoveKind::Ramp) {
                                let n = (e.1 / 0.5).ceil().max(1.0) as usize;
                                for k in 0..n {
                                    let t = (k as f64 + 0.5) / n as f64;
                                    let q = e.2 + (e.3 - e.2) * t;
                                    if in_stock(q) { ramp_stock += e.1 / n as f64 } else { ramp_air += e.1 / n as f64 }
                                }
                            }
                            // Stock standing over the cut start, within the cutter.
                            let mut top = 0.0;
                            for k in 1..=60 {
                                let h = k as f64 * 0.1;
                                if in_stock(a + chipwise_geom::Vec3::new(0.0, 0.0, h - 0.05)) { top = h; }
                            }
                            let bucket = [0.15, 0.5, 1.0, 2.0, 4.0].iter().position(|&b| top < b).unwrap_or(5);
                            skins[bucket] += 1;
                        }
                        if printed < 25 && entry.iter().any(|e| e.0 == MoveKind::Ramp) {
                            printed += 1;
                            eprintln!("DIAG ramp entry at {a:?}: {:?}", entry.iter().map(|e| (e.0, (e.1 * 100.).round() / 100., e.2.z, e.3.z)).collect::<Vec<_>>());
                        }
                        entry.clear();
                    }
                }
                MoveKind::Ramp | MoveKind::Plunge | MoveKind::Lead => entry.push((m.kind, m.curve.length(), a, b)),
                _ => entry.clear(),
            }
            prev_kind = Some(m.kind);
        }
    }
    eprintln!("DIAG entries {entries:?}");
    eprintln!("DIAG ramp length in air {ramp_air:.0} mm, in stock {ramp_stock:.0} mm; stock over ramped cut starts <0.15/<0.5/<1/<2/<4/more mm: {skins:?}");
    let jumps: Vec<f64> = piece_starts.windows(2).map(|w| ((w[1].x - w[0].x).powi(2) + (w[1].y - w[0].y).powi(2)).sqrt()).collect();
    eprintln!("DIAG pieces {} total jump {:.0} mm, jumps > 20 mm: {}", piece_starts.len(), jumps.iter().sum::<f64>(), jumps.iter().filter(|j| **j > 20.0).count());
    for (i, p) in piece_starts.iter().enumerate() {
        eprintln!("DIAG piece {i} {:.1} {:.1} {:.2}", p.x, p.y, p.z);
    }
}
