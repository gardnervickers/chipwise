//! Trace on a coupon's top edge: cut data for the cutters it accepts, and
//! what it asks for when nothing is picked, and the tool a new chamfer takes.

use chipwise_cam::{Job, OperationTargets, Planner, analyse_step, engine::NextRegistry};
use serde_json::{Value, json};

const PROFILE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/profile.step");
const ANGLED_HOLE: &[u8] = include_bytes!("../../../cam/fixtures/coupons/angled-hole.step");

/// The coupon's suggested job with every operation switched off.
fn quiet_job(part: &chipwise_cam::Part) -> Job {
    let mut job = Planner::default()
        .plan_preview_with_registry(
            part,
            Planner::default()
                .with_suggested_setups(part, Job::default())
                .unwrap(),
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    for operation in &mut job.operations {
        operation.enabled = false;
    }
    job
}

#[test]
fn a_chamfer_mill_trace_gets_its_cut_data() {
    let part = analyse_step(PROFILE).unwrap();
    let mut job = quiet_job(&part);
    // Edge 6 is one of the top rim's corner arcs.
    let id = job
        .add_operation(
            "trace",
            "top",
            OperationTargets {
                edges: vec!["6".into()],
                ..Default::default()
            },
            None,
            serde_json::from_value(json!({"tool": "cm4-long", "trace_depth_mm": 0.2})).unwrap(),
        )
        .unwrap();
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let trace = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    let calculated = trace.calculated.as_ref().unwrap_or(&Value::Null);
    for key in ["feed_mm_min", "plunge_mm_min", "spindle_rpm", "stepdown_mm"] {
        assert!(
            calculated[key].as_f64().is_some_and(|value| value > 0.0),
            "{key}: {calculated}"
        );
    }
    let outcomes = serde_json::to_value(&planned.operation_outcomes).unwrap();
    let outcome = outcomes
        .as_array()
        .unwrap()
        .iter()
        .find(|outcome| outcome["id"] == id.as_str())
        .unwrap();
    assert_eq!(outcome["status"], "planned", "{outcome}");
}

#[test]
fn a_trace_with_nothing_picked_asks_for_edges() {
    let part = analyse_step(PROFILE).unwrap();
    let mut job = quiet_job(&part);
    let reason = match job.add_operation(
        "trace",
        "top",
        OperationTargets::default(),
        None,
        Default::default(),
    ) {
        Err(reason) => reason,
        Ok(id) => {
            let planned = Planner::default().plan_preview(&part, job).unwrap();
            let outcomes = serde_json::to_value(&planned.operation_outcomes).unwrap();
            outcomes
                .as_array()
                .unwrap()
                .iter()
                .find(|outcome| outcome["id"] == id.as_str())
                .unwrap()["reason"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        }
    };
    assert!(reason.contains("No edges picked."), "{reason}");
    assert!(!reason.contains("swarf"), "{reason}");
}

#[test]
fn a_new_chamfer_picks_its_own_chamfer_tool() {
    let part = analyse_step(PROFILE).unwrap();
    // Edge 6 picked, and nothing picked yet.
    for edges in [vec!["6".to_string()], vec![]] {
        let picked_edge = !edges.is_empty();
        let mut job = quiet_job(&part);
        let id = job
            .add_operation(
                "chamfer",
                "top",
                OperationTargets {
                    edges,
                    ..Default::default()
                },
                None,
                Default::default(),
            )
            .unwrap();
        let planned = Planner::default().plan_preview(&part, job).unwrap();
        let chamfer = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == id)
            .unwrap();
        let outcome = planned
            .operation_outcomes
            .iter()
            .find(|op| op["id"] == id.as_str());
        let tool = chamfer
            .calculated
            .as_ref()
            .and_then(|cut| cut["tool"].as_str());
        // The default library's chamfer mills and spot drills.
        assert!(
            tool.is_some_and(
                |tool| ["cm6", "cm10", "cm4-long", "spot1", "spot-long"].contains(&tool)
            ),
            "{tool:?} {outcome:?} {:?}",
            chamfer.calculated
        );
        if picked_edge {
            let target = planned.plan["setups"][0]["operations"]
                .as_array()
                .unwrap()
                .iter()
                .find(|target| target["id"] == id.as_str())
                .unwrap();
            assert_eq!(target["resolved_chains"][0]["edges"], json!(["edge-6"]));
        }
    }
}

/// The angled-hole coupon's 30° face reads as an 8 mm modeled chamfer, wider
/// than any cone in the library. It no longer leaves a new chamfer without
/// a tool for the rim it can deburr.
#[test]
fn a_chamfer_too_wide_for_every_cone_keeps_the_tool() {
    let part = analyse_step(ANGLED_HOLE).unwrap();
    let mut job: Job =
        serde_json::from_value(json!({"machine": "generic-mill", "setups": [{"id": "top"}]}))
            .unwrap();
    let id = job
        .add_operation(
            "chamfer",
            "top",
            OperationTargets::default(),
            None,
            serde_json::from_value(json!({"tool":"cm10"})).unwrap(),
        )
        .unwrap();
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let chamfer = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    let tool = chamfer
        .calculated
        .as_ref()
        .and_then(|cut| cut["tool"].as_str());
    assert!(tool == Some("cm10"), "{:?}", chamfer.calculated);
}

/// Fusion's tangential extension: a trace along an open chain runs on past
/// both of its ends by the set distance.
#[test]
fn a_tangential_extension_runs_a_trace_past_both_ends() {
    let part = analyse_step(PROFILE).unwrap();
    let cut_length = |extension: Option<f64>| {
        let mut job = quiet_job(&part);
        let mut settings = json!({"tool": "em2", "trace_depth_mm": 0.2});
        if let Some(mm) = extension {
            settings["tangential_extension_mm"] = json!(mm);
        }
        let id = job
            .add_operation(
                "trace",
                "top",
                OperationTargets {
                    chains: vec![chipwise_cam::GeometryChain {
                        edges: vec!["edge-6".into()],
                        closed: false,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                None,
                serde_json::from_value(settings).unwrap(),
            )
            .unwrap();
        let planned = Planner::default().plan_preview(&part, job).unwrap();
        let path = planned
            .programs
            .iter()
            .flat_map(|program| &program.toolpaths)
            .find(|path| path.op.0 == id)
            .unwrap_or_else(|| panic!("{:?}", planned.operation_outcomes));
        path.cutting_length()
    };
    let (plain, extended) = (cut_length(None), cut_length(Some(3.0)));
    assert!(extended - plain > 5.9, "{plain} mm, extended {extended} mm");
}

/// With the shortest stickout, a shallow chamfer trace still mounts its tool
/// so the holder stands at least 1 mm above both the flutes and the stock
/// top over the cut. The cm6 chamfer mill has 3 mm of flute, and the rim
/// edge lies 1 mm under the stock top, cut 0.5 mm deep.
#[test]
fn a_shortest_stickout_trace_keeps_its_holder_above_the_stock() {
    let part = analyse_step(PROFILE).unwrap();
    let mut job = quiet_job(&part);
    job.tools.shortest_stickout = Some(true);
    let id = job
        .add_operation(
            "trace",
            "top",
            OperationTargets {
                edges: vec!["6".into()],
                ..Default::default()
            },
            None,
            serde_json::from_value(json!({"tool": "cm6", "trace_depth_mm": 0.5})).unwrap(),
        )
        .unwrap();
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let op = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .unwrap();
    let calculated = op.calculated.as_ref().unwrap();
    let stickout = calculated["stickout_mm"].as_f64().unwrap();
    let flutes: f64 = 3.0;
    let below_stock_top = 1.0 + 0.5;
    assert!(
        stickout >= flutes.max(below_stock_top) + 1.0 - 1e-6,
        "stickout {stickout} mm: {calculated}"
    );
}

/// A trace depth picked as a point on the part cuts down to that point's
/// height, as the same depth typed below the edge does (#83).
#[test]
fn a_trace_depth_picked_as_a_point_cuts_to_its_height() {
    let part = analyse_step(PROFILE).unwrap();
    let top = part.bbox.max[2];
    let deepest = |settings: Value| {
        let mut job = quiet_job(&part);
        let id = job
            .add_operation(
                "trace",
                "top",
                OperationTargets {
                    edges: vec!["6".into()],
                    ..Default::default()
                },
                None,
                serde_json::from_value(settings).unwrap(),
            )
            .unwrap();
        let planned = Planner::default().plan_preview(&part, job).unwrap();
        let path = planned
            .programs
            .iter()
            .flat_map(|program| &program.toolpaths)
            .find(|path| path.op.0 == id)
            .unwrap_or_else(|| panic!("{:?}", planned.operation_outcomes));
        path.bounds().min.z
    };
    let typed = deepest(json!({"tool": "em2", "trace_depth_mm": 0.4}));
    let picked = deepest(json!({"tool": "em2", "trace_depth_to": [0.0, 0.0, top - 0.4]}));
    assert!(
        (typed - picked).abs() < 1e-6,
        "typed Z{typed}, picked Z{picked}"
    );
}

#[test]
fn projected_trace_only_engraves_the_selected_stroke_on_the_receiver() {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/coupons/underside-pocket.step"
    ))
    .unwrap();
    let face = |z: f64| {
        part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["kind"] == "plane" && (f["centroid"][2].as_f64().unwrap() - z).abs() < 1e-6)
            .and_then(|f| f["id"].as_u64())
            .unwrap()
    };
    let guide = part.face_chains(face(4.) as usize).unwrap().remove(0);
    let mut job = quiet_job(&part);
    let id = job
        .add_operation(
            "trace",
            "top",
            OperationTargets {
                faces: vec![face(10.)],
                chains: vec![guide],
                ..Default::default()
            },
            None,
            serde_json::from_value(
                json!({"tool":"em2", "depth_from":"surface", "trace_depth_mm":0.2}),
            )
            .unwrap(),
        )
        .unwrap();
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let path = planned
        .programs
        .iter()
        .flat_map(|s| &s.toolpaths)
        .find(|p| p.op.0 == id)
        .unwrap_or_else(|| {
            panic!(
                "{}",
                serde_json::to_value(&planned.operation_outcomes).unwrap()
            )
        });
    let mut length = 0.;
    for span in &path.spans {
        if let chipwise_toolpath::Span::ConstantAxis { moves, .. } = span {
            for step in moves
                .iter()
                .filter(|step| step.kind == chipwise_toolpath::MoveKind::Cut)
            {
                let p = step.curve.end();
                assert!(
                    (p.z - 9.8).abs() < 1e-6 && p.x.abs() <= 10.001 && p.y.abs() <= 7.001,
                    "{p:?}"
                );
                length += step.curve.start().distance(p);
            }
        }
    }
    assert!(
        (length - (44. + 6. * std::f64::consts::PI)).abs() < 0.2,
        "{length}"
    );
}

#[test]
fn projected_trace_follows_the_crown_between_xy_picks() {
    let part = analyse_step(include_bytes!("../../../cam/fixtures/coupons/dome.step")).unwrap();
    let crown = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["centroid"][2].as_f64().is_some_and(|z| z > 10.))
        .unwrap_or_else(|| panic!("{}", part.analysis["faces"]))["id"]
        .as_u64()
        .unwrap();
    let mut job = quiet_job(&part);
    job.setups[0].origin =
        serde_json::from_value(json!({"reference":"part","x":"center","y":"center","z":"partTop"}))
            .unwrap();
    let id = job
        .add_operation(
            "trace",
            "top",
            OperationTargets {
                faces: vec![crown],
                trace_guide: vec![[-6., 0.], [6., 0.]],
                ..Default::default()
            },
            None,
            serde_json::from_value(
                json!({"tool":"em2","depth_from":"surface","trace_depth_mm":0.2}),
            )
            .unwrap(),
        )
        .unwrap();
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let path = planned
        .programs
        .iter()
        .flat_map(|s| &s.toolpaths)
        .find(|p| p.op.0 == id)
        .unwrap_or_else(|| {
            panic!(
                "{}",
                serde_json::to_value(&planned.operation_outcomes).unwrap()
            )
        });
    let mut points = 0;
    for span in &path.spans {
        if let chipwise_toolpath::Span::ConstantAxis { moves, .. } = span {
            for step in moves
                .iter()
                .filter(|step| step.kind == chipwise_toolpath::MoveKind::Cut)
            {
                let p = step.curve.end();
                let error = p.z + 7.2 - (400. - p.x * p.x - p.y * p.y).sqrt();
                assert!(error.abs() < 0.05, "{p:?} error {error}");
                points += 1;
            }
        }
    }
    assert!(points > 2);
}

fn add_projection(
    job: &mut Job,
    targets: OperationTargets,
    tool: &str,
    depth: f64,
    ramp: f64,
) -> String {
    let settings = json!({
        "tool":tool,
        "depth_from":"surface",
        "trace_depth_mm":depth,
        "ramp_angle_deg":ramp
    });
    job.add_operation(
        "trace",
        "top",
        targets,
        None,
        serde_json::from_value(settings).unwrap(),
    )
    .unwrap()
}

fn projected_outcome(part: &chipwise_cam::Part, face: u64, guide: Vec<[f64; 2]>) -> Value {
    let mut job = quiet_job(part);
    job.setups[0].origin =
        serde_json::from_value(json!({"reference":"part","x":"center","y":"center","z":"partTop"}))
            .unwrap();
    let targets = OperationTargets {
        faces: vec![face],
        trace_guide: guide,
        ..Default::default()
    };
    let id = add_projection(&mut job, targets, "em2", 0.25, 35.);
    let result = Planner::default().plan_preview(part, job).unwrap();
    serde_json::to_value(&result.operation_outcomes)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == id.as_str())
        .unwrap()
        .clone()
}

#[test]
fn projected_trace_rejects_openings_and_the_flank_touching_a_protected_neighbor() {
    let plate = analyse_step(include_bytes!(
        "../../../cam/fixtures/coupons/drilled-plate.step"
    ))
    .unwrap();
    let top = plate.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["kind"] == "plane" && (f["centroid"][2].as_f64().unwrap() - 10.).abs() < 1e-8)
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let run = |y| projected_outcome(&plate, top, vec![[-5., y], [5., y]]);
    // The cutter is 2 mm wide. Both endpoints lie over solid material.
    let gap = run(0.);
    assert!(gap.to_string().contains("opening"), "{gap}");
    let wall = run(3.);
    assert!(
        wall.to_string()
            .contains("outside the tool-facing receiver"),
        "{wall}"
    );
    let supported = run(4.);
    assert_eq!(supported["status"], "planned", "{supported}");

    // The sphere meets an unselected plane at x = sqrt(111). End the
    // centreline on the sphere where the uphill lip of the cut is valid
    // but its low side would also engrave the land.
    let dome = analyse_step(include_bytes!("../../../cam/fixtures/coupons/dome.step")).unwrap();
    let line = |x| projected_outcome(&dome, 6, vec![[0., 0.], [x, 0.]]);
    let lip = line(10.35);
    assert!(
        lip.to_string().contains("outside the tool-facing receiver"),
        "{lip}"
    );
    let shorter = line(9.);
    assert_eq!(shorter["status"], "planned", "{shorter}");
}

#[test]
fn projected_trace_preserves_open_pick_direction_and_rejects_competing_guides() {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/coupons/underside-pocket.step"
    ))
    .unwrap();
    let face = |z: f64| {
        part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["kind"] == "plane" && (f["centroid"][2].as_f64().unwrap() - z).abs() < 1e-6)
            .unwrap()["id"]
            .as_u64()
            .unwrap()
    };
    let edge = part.face_chains(face(4.) as usize).unwrap()[0].edges[0].clone();
    let run = |reversed: bool, extra: Vec<[f64; 2]>| {
        let mut job = quiet_job(&part);
        let targets = OperationTargets {
            chains: vec![chipwise_cam::GeometryChain {
                edges: vec![edge.clone()],
                closed: false,
                reversed,
                ..Default::default()
            }],
            faces: vec![face(10.)],
            trace_guide: extra,
            ..Default::default()
        };
        let id = add_projection(&mut job, targets, "cm4-long", 0.2, 20.);
        let planned = Planner::default().plan_preview(&part, job).unwrap();
        let Some(path) = planned
            .programs
            .iter()
            .flat_map(|p| &p.toolpaths)
            .find(|p| p.op.0 == id)
        else {
            return Err(serde_json::to_string(&planned.operation_outcomes).unwrap());
        };
        let mut tips = Vec::new();
        for span in &path.spans {
            if let chipwise_toolpath::Span::ConstantAxis { moves, .. } = span {
                for step in moves
                    .iter()
                    .filter(|m| m.kind == chipwise_toolpath::MoveKind::Cut)
                {
                    if tips.is_empty() {
                        tips.push(step.curve.start());
                    }
                    tips.push(step.curve.end());
                }
            }
        }
        assert!(tips.len() >= 2 && tips[0].distance(*tips.last().unwrap()) > 0.5);
        assert!(tips.iter().all(|p| (p.z - 9.8).abs() < 1e-6));
        Ok(tips)
    };
    let forward = run(false, vec![]).unwrap();
    let reverse = run(true, vec![]).unwrap();
    assert_eq!(forward.len(), reverse.len());
    assert!(
        forward
            .iter()
            .zip(reverse.iter().rev())
            .all(|(a, b)| a.distance(*b) < 1e-7)
    );
    let conflict = run(true, vec![[0., 0.], [1., 1.]]).unwrap_err();
    assert!(conflict.contains("one trace guide source"), "{conflict}");
}

/// The same 0.25 mm depth as a wrapped groove only coincides with radial
/// depth where the locked axis is radial. Cross the cylinder's top seam.
#[test]
fn projected_trace_stays_axial_over_a_round_bar() {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/coupons/bar-flat.step"
    ))
    .unwrap();
    let faces = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["kind"] == "cylinder")
        .map(|f| f["id"].as_u64().unwrap())
        .collect::<Vec<_>>();
    assert!(!faces.is_empty());
    let mut job = quiet_job(&part);
    job.setups[0].origin =
        serde_json::from_value(json!({"reference":"part","x":"center","y":"center","z":"partTop"}))
            .unwrap();
    let targets = OperationTargets {
        faces,
        trace_guide: vec![[0., -4.], [0., 4.]],
        ..Default::default()
    };
    let id = add_projection(&mut job, targets, "em2", 0.25, 35.);
    let planned = Planner::default().plan_preview(&part, job).unwrap();
    let path = planned
        .programs
        .iter()
        .flat_map(|p| &p.toolpaths)
        .find(|p| p.op.0 == id)
        .unwrap_or_else(|| panic!("{:?}", planned.operation_outcomes));
    let mut center = false;
    let mut end = false;
    for span in &path.spans {
        if let chipwise_toolpath::Span::ConstantAxis { moves, .. } = span {
            for step in moves
                .iter()
                .filter(|m| m.kind == chipwise_toolpath::MoveKind::Cut)
            {
                let p = step.curve.end();
                assert!((p.x - 12.).abs() < 1e-5, "{p:?}");
                let radial = 6. - p.y.hypot(p.z);
                let axial = (36. - p.y * p.y).sqrt() - p.z;
                assert!((axial - 0.25).abs() < 0.045, "{p:?} depth {axial}");
                if p.y.abs() < 1e-5 {
                    center = true;
                    assert!((radial - 0.25).abs() < 1e-5);
                }
                if (p.y - 4.).abs() < 1e-5 {
                    end = true;
                    assert!(radial < 0.225);
                    eprintln!("R6 crosswise at Y=4 mm: axial {axial:.5} radial {radial:.5}");
                }
            }
        }
    }
    assert!(center && end);
}
