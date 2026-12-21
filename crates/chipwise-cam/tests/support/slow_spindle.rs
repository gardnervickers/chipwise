//! A spindle too slow for the material: the cut may drop below the
//! material's speed range rather than refuse. Calculated on the tall block
//! coupon's roughing, so nothing is planned.

use super::*;
use crate::{Job, Planner, analyse_step, engine::NextRegistry};

const TALL_BLOCK: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/tall-block.step");

#[test]
fn a_12_mm_adaptive_on_the_tormach_slows_the_spindle_instead_of_refusing() {
    let tool_library = crate::catalogs::default_library();
    let tools = Library::new(&tool_library).unwrap();
    let part = analyse_step(TALL_BLOCK).unwrap();
    let mut planner = Planner::default();
    let defaults = planner
        .with_suggested_setups(&part, Job::default())
        .unwrap();
    let outline = planner
        .outline(&part, defaults.clone(), NextRegistry::production())
        .unwrap();
    let mut normalized = (*outline.setup_geometry).clone();
    crate::normalize_operations(
        &mut normalized,
        &mut defaults.clone(),
        &part,
        Some(&tools),
        None,
    )
    .unwrap();
    let inputs = crate::cutting_setup(&outline.setup_geometry["setups"][0]);
    let roughing = outline
        .job
        .operations
        .iter()
        .find(|op| op.kind == OpKind::Roughing)
        .expect("the block's roughing");
    let target = normalized["setups"][0]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|target| target["id"] == roughing.id)
        .expect("the roughing target");
    let machine = cutting::machine_profile("tormach_770").unwrap();
    let coolant_details = json!({"source": "job"});
    let context = CutContext {
        calculator: None,
        choose_tools: true,
        tools: &tools,
        job_material: "aluminum",
        machine: &machine,
        rigid_tap: false,
        coolant: PostCoolant::Flood,
        coolant_details: &coolant_details,
        setup: &inputs,
        stickout_cap: defaults.tools.max_stickout,
        shortest_stickout: false,
        setup_stickouts: None,
        preferences: &defaults.prefs,
        finish_tolerance_mm: defaults.finish_tolerance_mm,
        roughing_full_depth: false,
        facing_handoff: FacingHandoff::default(),
        previous_finish: None,
    };
    let cut = context
        .calculate(roughing, target, &json!({"tool": "em12"}))
        .unwrap();
    let rpm = cut["spindle_rpm"].as_f64().unwrap();
    assert!(rpm < machine.max_rpm && rpm >= 5020.0, "{cut}");
    assert!(cut["feed_mm_min"].as_f64().unwrap() <= machine.max_feed_mm_min + 1e-6);
}
