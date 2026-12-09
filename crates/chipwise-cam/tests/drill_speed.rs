//! A twist drill's automatic speed in work-hardening stainless (#219).

use chipwise_cam::{Job, Planner, analyse_step, engine::NextRegistry};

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
        .find(|op| op.kind == "holes")
        .and_then(|op| op.calculated.clone())
        .unwrap();
    assert_eq!(drill["tool"], "drill5", "{drill}");
    let speed = drill["surface_speed_m_min"].as_f64().unwrap();
    assert!(speed >= 3.96, "{speed} m/min");
    let rpm = drill["spindle_rpm"].as_f64().unwrap();
    assert!(rpm >= 252.0, "{rpm} rpm");
}
