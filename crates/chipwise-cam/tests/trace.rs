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
