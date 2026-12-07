//! An edit replans only the edited operation and those whose incoming stock
//! answers a question they asked differently (#74). Every reused result is
//! checked against a fresh plan, and the edited plan against a cold one.

use std::time::Instant;

use chipwise_cam::{
    Job, OperationPlanningSource, Planned, Planner, analyse_step,
    engine::verify_read_reuse_for_test,
};
use serde_json::{Value, json};

#[path = "support/wavefront.rs"]
mod wavefront;

const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");
const MANIFOLD: &[u8] = include_bytes!("../../../cam/samples/manifold.step");
const MOLD: &[u8] = include_bytes!("../../../cam/samples/mold.step");

fn bytes(plan: &Planned) -> Vec<u8> {
    serde_json::to_vec(plan).unwrap()
}

fn replanned(plan: &Planned) -> Vec<String> {
    plan.operation_outcomes
        .iter()
        .filter(|outcome| {
            outcome
                .planning
                .is_some_and(|planning| planning.source == OperationPlanningSource::Planned)
        })
        .map(|outcome| outcome["id"].as_str().unwrap().to_owned())
        .collect()
}

/// Plans `edit` of the cold job with the cold plan's cache, checking every
/// reuse, and requires the bytes of a cold plan of the edited job.
fn edited(
    sample: &str,
    step: &[u8],
    edit: impl FnOnce(&mut Job) -> String,
) -> (String, Vec<String>) {
    let part = analyse_step(step).unwrap();
    let registry = wavefront::registry();
    let mut planner = Planner::default();
    let start = Instant::now();
    let cold = planner
        .plan_preview_with_registry(&part, Job::default(), registry)
        .unwrap();
    let cold_s = start.elapsed().as_secs_f64();
    let mut job = cold.job.clone();
    let id = edit(&mut job);

    verify_read_reuse_for_test(true);
    let start = Instant::now();
    let warm = planner.plan_preview_with_registry(&part, job.clone(), registry);
    let warm_s = start.elapsed().as_secs_f64();
    verify_read_reuse_for_test(false);
    let warm = warm.unwrap();
    let fresh = Planner::default()
        .plan_preview_with_registry(&part, job, registry)
        .unwrap();
    let replanned = replanned(&warm);
    eprintln!(
        "{sample}: cold {cold_s:.1}s, edit of {id} replans {} of {} in {warm_s:.1}s (checked): {replanned:?}",
        replanned.len(),
        warm.operation_outcomes
            .iter()
            .filter(|op| op.planning.is_some())
            .count(),
    );
    assert!(
        bytes(&warm) == bytes(&fresh),
        "{sample}: the edited plan differs from a cold plan"
    );
    (id, replanned)
}

fn set(job: &mut Job, id: &str, key: &str, value: Value) {
    job.operations
        .iter_mut()
        .find(|op| op.id == id)
        .unwrap()
        .overrides
        .insert(key.into(), value);
}

fn first(job: &Job, kind: &str) -> String {
    job.operations
        .iter()
        .find(|op| op.kind == kind && op.enabled)
        .unwrap_or_else(|| panic!("no {kind}"))
        .id
        .clone()
}

#[test]
#[ignore = "plans the default bracket three times"]
fn a_bracket_spot_drill_feed_edit_replans_only_the_spot_drill() {
    let (id, replanned) = edited("Bracket feed", BRACKET, |job| {
        let id = first(job, "spot");
        let op = job.operations.iter().find(|op| op.id == id).unwrap();
        let feed = op.calculated.as_ref().unwrap()["feed_mm_min"]
            .as_f64()
            .unwrap();
        set(job, &id, "feed_mm_min", json!(feed * 0.9));
        id
    });
    assert_eq!(replanned, [id]);
}

#[test]
#[ignore = "plans the default bracket three times"]
fn a_bracket_spot_drill_depth_edit_replans_what_cuts_its_holes() {
    let (id, replanned) = edited("Bracket depth", BRACKET, |job| {
        let id = first(job, "spot");
        set(job, &id, "depth_z_mm", json!(-1.5));
        id
    });
    // The spot drill, the drill through the same three holes and the
    // thread mill that finishes them. The slots, pockets, counterbores,
    // contours and the flip side keep their plans.
    let holes = id.replace("-spot-", "-holes-");
    assert_eq!(replanned.len(), 3, "{replanned:?}");
    assert_eq!(replanned[..2], [id, holes]);
    assert!(replanned[2].contains("-thread-"), "{replanned:?}");
}

#[test]
#[ignore = "plans the default manifold three times"]
fn a_manifold_spot_drill_depth_edit_matches_a_cold_plan() {
    edited("Manifold depth", MANIFOLD, |job| {
        let id = first(job, "spot");
        set(job, &id, "depth_z_mm", json!(-1.5));
        id
    });
}

#[test]
#[ignore = "plans the default mold three times"]
fn a_mold_floor_finish_stepover_edit_matches_a_cold_plan() {
    edited("Mold stepover", MOLD, |job| {
        let id = first(job, "flat_finish");
        set(job, &id, "stepover_mm", json!(3.0));
        id
    });
}
