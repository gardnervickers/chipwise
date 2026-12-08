#[path = "support/candidates.rs"]
mod candidates;
use chipwise_cam::{
    Job, Operation, OperationTargets, Planner, analyse_step, engine::NextRegistry, spec::targets,
};
use serde_json::json;

const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");

/// Planning resolves heights for its planners but returns only the pins
/// it was given: a host saving the planned job never pins a computed level
/// (#118).
#[test]
fn planning_returns_only_the_pins_it_was_given() {
    let part = analyse_step(BRACKET).unwrap();
    let mut planner = Planner::default();
    let authored = candidates::with_candidates(&part, Job::default(), |_| true);
    let suggested = planner.plan_preview(&part, authored).unwrap().job;
    assert!(
        suggested
            .operations
            .iter()
            .all(|op| op.overrides.is_empty()),
        "{:?}",
        suggested
            .operations
            .iter()
            .map(|op| (&op.id, &op.overrides))
            .find(|(_, overrides)| !overrides.is_empty())
    );
    let mut job = suggested;
    let facing = job
        .operations
        .iter_mut()
        .find(|op| op.kind == targets::FACING)
        .unwrap();
    let pin = json!({"clearance": {"from": "stockTop", "offset": 10}});
    facing.overrides.insert("heights".into(), pin.clone());
    let id = facing.id.clone();
    let planned = planner.plan_preview(&part, job).unwrap().job;
    let facing = planned.operations.iter().find(|op| op.id == id).unwrap();
    // The resolved clearance reached the planner and its readout...
    assert!(
        facing.readouts["heights"].is_object(),
        "{:?}",
        facing.readouts
    );
    // ...but the only pin is the one given.
    assert_eq!(
        serde_json::to_value(&facing.overrides).unwrap(),
        json!({"heights": pin})
    );
}

/// Picked chamfer edges and edited cutting values are kept through
/// replanning and through a save and reopen of the job.
#[test]
fn cube_chamfer_edge_and_cutting_edits_survive_replanning() {
    let part = analyse_step(CUBE).unwrap();
    let mut planner = Planner::default();
    let outline = planner
        .outline(&part, Job::default(), &NextRegistry::default())
        .unwrap();
    let edges: Vec<String> = candidates::candidates(&outline)
        .iter()
        .filter(|candidate| {
            candidate["kind"] == "edge_chamfer" && candidate["target_filter"] == "allOuterTopEdges"
        })
        .flat_map(|candidate| candidate["edge_ids"].as_array().unwrap().clone())
        .take(2)
        .map(|edge| edge.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(edges.len(), 2, "the cube offers its top edges");
    let mut job = outline.job.clone();
    let id = job
        .add_operation(
            "edge_chamfer",
            "top",
            OperationTargets {
                edges: vec![edges[0].clone()],
                ..Default::default()
            },
            None,
            Default::default(),
        )
        .unwrap();
    let id = id.as_str();
    let op = job.operations.iter_mut().find(|op| op.id == id).unwrap();
    op.overrides.insert("tool".into(), json!("cm6"));
    op.overrides.insert("width_mm".into(), json!(0.35));
    let selected = planner
        .plan_preview_with_registry(&part, job, NextRegistry::production())
        .unwrap();
    let outcome = selected
        .operation_outcomes
        .iter()
        .find(|op| op["id"] == id)
        .unwrap();
    assert!(matches!(
        outcome["status"].as_str(),
        Some("skipped" | "planned")
    ));
    let geometry = selected.plan["setups"][0]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == id)
        .unwrap();
    assert_eq!(geometry["edge_ids"], json!([edges[0]]));
    let mut job = selected.job;
    job.operations
        .iter_mut()
        .find(|op| op.id == id)
        .unwrap()
        .set_targets(OperationTargets {
            edges: edges.clone(),
            ..Default::default()
        });
    let edited = planner
        .plan_preview_with_registry(&part, job, NextRegistry::production())
        .unwrap();
    let reopened_job = serde_json::from_value(serde_json::to_value(&edited.job).unwrap()).unwrap();
    let reopened = planner
        .plan_preview_with_registry(&part, reopened_job, NextRegistry::production())
        .unwrap();
    for planned in [&edited, &reopened] {
        let op = planned
            .job
            .operations
            .iter()
            .find(|op| op.id == id)
            .unwrap();
        assert_eq!(op.overrides["width_mm"], 0.35);
        assert_eq!(op.overrides["tool"], "cm6");
        assert!(matches!(op.status.as_deref(), Some("skipped" | "planned")));
        assert_eq!(op.params["width_mm"]["value"], 0.35);
        let geometry = planned.plan["setups"][0]["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["id"] == id)
            .unwrap();
        assert_eq!(geometry["edge_ids"], json!(edges));
        let outcome = planned
            .operation_outcomes
            .iter()
            .find(|op| op["id"] == id)
            .unwrap();
        assert!(
            outcome["chamfer_notes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|note| note["edge"].as_str())
                .all(|edge| edge.is_empty() || edges.iter().any(|selected| selected == edge))
        );
    }
}

/// Picks a method change set aside are lost, not absent: the operation
/// refuses rather than widening to every candidate (#117).
#[test]
fn parked_picks_refuse_rather_than_widen_to_every_candidate() {
    let part = analyse_step(BRACKET).unwrap();
    let mut planner = Planner::default();
    let registry = NextRegistry::production();
    let facing = "00000000-0000-4000-8000-000000000117".to_owned();
    let mut job = Job::default();
    job.operations.push(Operation {
        id: facing.clone(),
        setup: "top".into(),
        kind: targets::FACING.into(),
        targets: Some(OperationTargets::default()),
        unresolved_targets: Some(OperationTargets {
            features: vec!["holes:16.35".into()],
            ..OperationTargets::default()
        }),
        ..Operation::default()
    });
    let outlined = planner.outline(&part, job, registry).unwrap();
    let geometry = outlined.plan["setups"][0]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == facing.as_str())
        .unwrap();
    assert!(
        geometry["refusal"]
            .as_str()
            .is_some_and(|reason| reason.contains("cannot use the previous selection")),
        "{geometry}"
    );
}
