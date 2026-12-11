//! A twist drill's automatic speed in work-hardening stainless (#219), and
//! the drill a chosen Drill cycle takes on a flat-bottomed hole.

use chipwise_cam::spec::OpKind;
use chipwise_cam::{Job, OperationTargets, Planner, analyse_step, engine::NextRegistry};

#[test]
fn a_dry_hss_drill_in_stainless_keeps_the_tables_low_speed() {
    // RedLine prints 26 SFM (7.92 m/min) for HSS in austenitic stainless and
    // the table spans half that to it. A dry cut and the hole's depth
    // derate the speed, but not below 3.96 m/min, where the drill would rub.
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/coupons/drilled-plate.step"
    ))
    .unwrap();
    let mut job = Planner::default()
        .with_suggested_setups(&part, Job::default())
        .unwrap();
    job.material = "stainless_steel".into();
    job.machine = "pm728vt".into();
    let planned = Planner::default()
        .plan_preview_with_registry(&part, job, &NextRegistry::default())
        .unwrap();
    let drill = planned
        .job
        .operations
        .iter()
        .find(|op| op.kind == OpKind::Holes)
        .and_then(|op| op.calculated.clone())
        .unwrap();
    assert_eq!(drill["tool"], "drill5", "{drill}");
    let speed = drill["surface_speed_m_min"].as_f64().unwrap();
    assert!(speed >= 3.96, "{speed} m/min");
    let rpm = drill["spindle_rpm"].as_f64().unwrap();
    assert!(rpm >= 252.0, "{rpm} rpm");
}

/// A flat-bottomed Ø5 blind hole: left to choose, Machine holes bores it
/// with an end mill; a chosen Drill cycle takes the 5 mm drill instead.
#[test]
fn a_chosen_drill_cycle_takes_a_drill_on_a_flat_bottomed_hole() {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/coupons/blind-hole.step"
    ))
    .unwrap();
    let tool = |kind: &str| {
        let mut job = Planner::default()
            .with_suggested_setups(&part, Job::default())
            .unwrap();
        for operation in &mut job.operations {
            operation.enabled = false;
        }
        let setup = job.setups[0].id.clone();
        let picks = OperationTargets {
            features: vec!["holes:6".into()],
            ..Default::default()
        };
        let id = job
            .add_operation(kind, &setup, picks, None, Default::default())
            .unwrap();
        let planned = Planner::default().plan_preview(&part, job).unwrap();
        let op = planned
            .job
            .operations
            .into_iter()
            .find(|op| op.id == id)
            .unwrap();
        op.calculated.unwrap()["tool"].as_str().unwrap().to_owned()
    };
    assert_eq!(tool("drill"), "drill5");
    assert_ne!(tool("holes"), "drill5");
}

/// An operation's automatic tool depends on nothing after it: adding a
/// hole after the profile, whose vise check tries a small end mill, leaves
/// the profile's tool as it was.
#[test]
fn a_later_hole_leaves_the_profile_tool_alone() {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/coupons/blind-hole.step"
    ))
    .unwrap();
    let profile_tool = |with_hole: bool| {
        let mut job = Planner::default()
            .with_suggested_setups(&part, Job::default())
            .unwrap();
        for operation in &mut job.operations {
            operation.enabled = false;
        }
        let setup = job.setups[0].id.clone();
        let id = job
            .add_operation(
                "outside_profile",
                &setup,
                OperationTargets::default(),
                None,
                Default::default(),
            )
            .unwrap();
        if with_hole {
            let picks = OperationTargets {
                features: vec!["holes:6".into()],
                ..Default::default()
            };
            job.add_operation("holes", &setup, picks, None, Default::default())
                .unwrap();
        }
        let planned = Planner::default().plan_preview(&part, job).unwrap();
        let op = planned
            .job
            .operations
            .into_iter()
            .find(|op| op.id == id)
            .unwrap();
        op.calculated.unwrap()["tool"].as_str().unwrap().to_owned()
    };
    assert_eq!(profile_tool(true), profile_tool(false));
}
