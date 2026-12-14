//! TEMP, not for landing: the bearing block's default plan on the PM728's rotary.

#[path = "support/wavefront.rs"]
mod wavefront;

#[test]
fn tmp_bearing() {
    let part = chipwise_cam::analyse_step(include_bytes!("../../../cam/samples/bearing-block.step")).unwrap();
    let job = chipwise_cam::Job {
        machine: "pm728vt".into(),
        ..Default::default()
    };
    let job = chipwise_cam::Planner::default().with_suggested_setups(&part, job).unwrap();
    let start = std::time::Instant::now();
    let planned = chipwise_cam::Planner::default()
        .plan_preview_with_registry(&part, job, wavefront::registry())
        .unwrap();
    eprintln!("BEARING planned in {:.1?}", start.elapsed());
    for outcome in &planned.operation_outcomes {
        eprintln!(
            "BEARING op {} {} {}",
            outcome["id"],
            outcome["status"],
            outcome["reason"].as_str().unwrap_or("").chars().take(160).collect::<String>()
        );
    }
}
