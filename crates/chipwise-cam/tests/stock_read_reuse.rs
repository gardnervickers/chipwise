//! An edit replans only the edited operation and those whose incoming stock
//! answers a question they asked differently (#74).

use std::time::Instant;

use chipwise_cam::{
    Job, OperationPlanningSource, Planned, Planner, analyse_step,
    engine::verify_read_reuse_for_test,
};
use serde_json::{Value, json};

#[path = "support/wavefront.rs"]
mod wavefront;

const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");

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

fn set(job: &mut Job, id: &str, key: &str, value: Value) {
    job.operations
        .iter_mut()
        .find(|op| op.id == id)
        .unwrap()
        .overrides
        .insert(key.into(), value);
}

/// One cold Bracket plan, then two spot drill edits planned with its cache.
/// Every result reused for changed stock is replanned and must have the same
/// bytes, so each edited plan is the plan a cold planner would make: the
/// ops that do plan again are planned afresh on the same incoming stock.
#[test]
#[ignore = "plans the default bracket once and replans every reused toolpath once"]
fn bracket_spot_drill_edits_replan_only_what_cuts_its_holes() {
    let part = analyse_step(BRACKET).unwrap();
    let registry = wavefront::registry();
    let mut planner = Planner::default();
    let cold = planner
        .plan_preview_with_registry(
            &part,
            chipwise_cam::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            registry,
        )
        .unwrap();
    let spot = cold
        .job
        .operations
        .iter()
        .find(|op| op.kind == "spot" && op.enabled)
        .unwrap();
    let id = spot.id.clone();
    let feed = spot.calculated.as_ref().unwrap()["feed_mm_min"]
        .as_f64()
        .unwrap();

    // A feed edit changes no material, so no other toolpath sees new stock.
    let mut job = cold.job.clone();
    set(&mut job, &id, "feed_mm_min", json!(feed * 0.9));
    let start = Instant::now();
    let fed = planner
        .plan_preview_with_registry(&part, job, registry)
        .unwrap();
    eprintln!("feed edit {:.1?}", start.elapsed());
    assert_eq!(replanned(&fed), [id.clone()]);

    // A deeper spot drill changes the stock in its holes only. The slots,
    // pockets, counterbores, contours and the flip side keep their plans.
    let mut job = cold.job.clone();
    set(&mut job, &id, "depth_z_mm", json!(-1.5));
    verify_read_reuse_for_test(true);
    let start = Instant::now();
    let deeper = planner.plan_preview_with_registry(&part, job, registry);
    eprintln!("checked depth edit {:.1?}", start.elapsed());
    verify_read_reuse_for_test(false);
    let replanned = replanned(&deeper.unwrap());
    assert_eq!(replanned.len(), 3, "{replanned:?}");
    assert_eq!(
        replanned[..2],
        [id.clone(), id.replace("-spot-", "-holes-")]
    );
    assert!(replanned[2].contains("-thread-"), "{replanned:?}");
}

/// The same on the drilled plate: a feed edit to its spot drill replans the
/// spot drill alone, and a deeper spot drill replans it and the drill that
/// follows it into the hole, with every reused result checked against a
/// fresh plan.
#[test]
fn drilled_plate_spot_drill_edits_replan_only_what_cuts_its_hole() {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/coupons/drilled-plate.step"
    ))
    .unwrap();
    let registry = wavefront::registry();
    let mut planner = Planner::default();
    let cold = planner
        .plan_preview_with_registry(
            &part,
            chipwise_cam::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            registry,
        )
        .unwrap();
    let spot = cold
        .job
        .operations
        .iter()
        .find(|op| op.kind == "spot" && op.enabled)
        .unwrap();
    let id = spot.id.clone();
    let feed = spot.calculated.as_ref().unwrap()["feed_mm_min"]
        .as_f64()
        .unwrap();

    // A feed edit changes no material, so no other toolpath sees new stock.
    let mut job = cold.job.clone();
    set(&mut job, &id, "feed_mm_min", json!(feed * 0.9));
    let fed = planner
        .plan_preview_with_registry(&part, job, registry)
        .unwrap();
    assert_eq!(replanned(&fed), [id.clone()]);

    // A deeper spot drill changes the stock in its hole only.
    let mut job = cold.job.clone();
    set(&mut job, &id, "depth_z_mm", json!(-1.5));
    verify_read_reuse_for_test(true);
    let deeper = planner.plan_preview_with_registry(&part, job, registry);
    verify_read_reuse_for_test(false);
    let replanned = replanned(&deeper.unwrap());
    assert_eq!(replanned, [id.clone(), id.replace("-spot-", "-holes-")]);
}
