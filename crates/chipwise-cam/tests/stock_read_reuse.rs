//! An edit replans only the edited operation and those whose incoming stock
//! answers a question they asked differently (#74).

use chipwise_cam::spec::OpKind;
use chipwise_cam::{
    Job, OperationPlanningSource, Planned, Planner, analyse_step, engine::NextRegistry,
};
use serde_json::{Value, json};

#[path = "support/wavefront.rs"]
mod wavefront;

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

/// One cold drilled plate plan, then two spot drill edits planned with its
/// cache: a feed edit replans the spot drill alone, and a deeper spot drill
/// replans it and the drill that follows it into the hole. Every result
/// reused for changed stock is checked against a fresh plan.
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
        .find(|op| op.kind == OpKind::Spot && op.enabled)
        .unwrap();
    let id = spot.id.clone();
    let feed = spot.calculated.as_ref().unwrap()["feed_mm_min"]
        .as_f64()
        .unwrap();

    // The rounded spindle speed is a published value, independent of
    // the positions and feed of this drill cycle.
    let mut job = cold.job.clone();
    let rpm = spot.calculated.as_ref().unwrap()["spindle_rpm"]
        .as_f64()
        .unwrap();
    set(&mut job, &id, "spindle_rpm", json!(rpm * 0.9));
    let sped = planner
        .plan_preview_with_registry(&part, job.clone(), registry)
        .unwrap();
    let fresh = Planner::without_plan_reuse()
        .plan_preview_with_registry(&part, job, registry)
        .unwrap();
    assert!(replanned(&sped).is_empty(), "{:?}", replanned(&sped));
    assert!(serde_json::to_vec(&sped).unwrap() == serde_json::to_vec(&fresh).unwrap());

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
    planner.verify_read_reuse_for_test(true);
    let deeper = planner.plan_preview_with_registry(&part, job, registry);
    planner.verify_read_reuse_for_test(false);
    let replanned = replanned(&deeper.unwrap());
    assert_eq!(replanned, [id.clone(), id.replace("-spot-", "-holes-")]);
}

/// Roughing edits on the flip coupon with Adaptive Wavefront, planned with
/// the toolpaths of its setup that are not themselves roughing. Its plan
/// is not keyed by the coolant, which publishing reads, nor by its spindle
/// speed and feeds, which it stamps by move kind. It chooses its links
/// with the actual rates, and an edit must preserve both those choices and
/// the grouping of equal feeds. Its one arrival has nothing before it, so
/// no cut feed reorders its ways (crossovers are checked on `Choice` and
/// in the operation cache); a cut at the entry rate joins two rates the
/// plan kept apart. Every reuse is checked against a fresh plan, and every
/// result against a plan made with every store off.
#[test]
fn flip_roughing_edits_replan_only_when_a_link_choice_changes() {
    let part = analyse_step(include_bytes!("../../../cam/fixtures/coupons/flip.step")).unwrap();
    let registry = wavefront::registry();
    let suggested = Planner::default()
        .with_suggested_setups(&part, Job::default())
        .unwrap();
    // Name the suggested toolpaths without planning any.
    let mut job = Planner::default()
        .plan_preview_with_registry(&part, suggested, &NextRegistry::default())
        .unwrap()
        .job;
    let roughing = job
        .operations
        .iter()
        .find(|op| op.kind == OpKind::Roughing && op.enabled)
        .unwrap();
    let (id, setup) = (roughing.id.clone(), roughing.setup.clone());
    for op in &mut job.operations {
        op.enabled &= op.setup == setup && (op.id == id || op.kind != OpKind::Roughing);
    }
    let mut planner = Planner::default();
    let cold = planner
        .plan_preview_with_registry(&part, job, registry)
        .unwrap();
    let planned = replanned(&cold);
    let after = planned.iter().skip_while(|op| **op != id).count();
    assert!(after > 1, "no toolpath follows roughing: {planned:?}");
    let roughing = cold.job.operations.iter().find(|op| op.id == id).unwrap();
    let cut = roughing.calculated.as_ref().unwrap();
    let number = |key: &str| cut[key].as_f64().unwrap();
    let (feed, plunge, rpm) = (
        number("feed_mm_min"),
        number("plunge_mm_min"),
        number("spindle_rpm"),
    );
    assert!(plunge < feed);
    for (edits, replans) in [
        (
            vec![
                ("coolant", json!("mist")),
                ("spindle_rpm", json!(rpm * 0.9)),
                ("feed_mm_min", json!(feed * 0.9)),
            ],
            false,
        ),
        // Re-entering the displayed 5000 coincides with the travel
        // rate, even though the original calculated feed is just below it.
        (vec![("feed_mm_min", json!(feed.round()))], false),
        // A cut at the entry rate joins two rates the plan kept apart.
        (vec![("feed_mm_min", json!(plunge))], true),
    ] {
        let mut job = cold.job.clone();
        for (key, value) in &edits {
            set(&mut job, &id, key, value.clone());
        }
        planner.verify_read_reuse_for_test(true);
        let warm = planner.plan_preview_with_registry(&part, job.clone(), registry);
        planner.verify_read_reuse_for_test(false);
        let warm = warm.unwrap();
        let fresh = Planner::without_plan_reuse()
            .plan_preview_with_registry(&part, job, registry)
            .unwrap();
        assert!(
            serde_json::to_vec(&warm).unwrap() == serde_json::to_vec(&fresh).unwrap(),
            "{edits:?}: differs from a plan made with an empty cache"
        );
        let expected: Vec<&str> = if replans { vec![&id] } else { Vec::new() };
        assert_eq!(replanned(&warm), expected, "{edits:?}");
        // Return the cache to the cold job for the next edit.
        let reverted = planner
            .plan_preview_with_registry(&part, cold.job.clone(), registry)
            .unwrap();
        assert!(
            replanned(&reverted).is_empty(),
            "{edits:?}: undo replanned roughing"
        );
        assert!(serde_json::to_vec(&reverted).unwrap() == serde_json::to_vec(&cold).unwrap());
    }
}

#[test]
fn facing_and_finishing_stamp_rates_when_the_link_choices_hold() {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let registry = wavefront::registry();
    let mut planner = Planner::default();
    let job = planner
        .with_suggested_setups(&part, Job::default())
        .unwrap();
    let cold = planner
        .plan_preview_with_registry(&part, job, registry)
        .unwrap();
    let mut job = cold.job.clone();
    let mut edited = Vec::new();
    for op in &cold.job.operations {
        if !op.enabled
            || !(matches!(op.kind, OpKind::Facing | OpKind::FlatFinish)
                || (op.kind == OpKind::OutsideProfile && op.name.starts_with("Finish ")))
        {
            continue;
        }
        let cut = op.calculated.as_ref().unwrap();
        let feed = cut["feed_mm_min"].as_f64().unwrap();
        let rpm = cut["spindle_rpm"].as_f64().unwrap();
        set(&mut job, &op.id, "feed_mm_min", json!(feed * 0.99));
        set(&mut job, &op.id, "spindle_rpm", json!(rpm * 0.99));
        edited.push(op.kind);
    }
    assert!(edited.contains(&OpKind::Facing));
    let warm = planner
        .plan_preview_with_registry(&part, job.clone(), registry)
        .unwrap();
    let fresh = Planner::without_plan_reuse()
        .plan_preview_with_registry(&part, job, registry)
        .unwrap();
    assert!(serde_json::to_vec(&warm).unwrap() == serde_json::to_vec(&fresh).unwrap());
    assert!(
        replanned(&warm).is_empty(),
        "{:?}, edited {edited:?}",
        replanned(&warm)
    );
}
