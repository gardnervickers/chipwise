//! The plastic finishing rule for an outside profile: one full-depth pass
//! and no spring passes. Calculated on the tall block coupon's outline, so
//! nothing is planned.

use super::*;
use crate::{Job, JobPreferences, Planner, analyse_step, engine::NextRegistry};

const TALL_BLOCK: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/tall-block.step");

/// What the calculation returned and the operation it updated.
struct Outcome {
    result: Result<Value, String>,
    operation: Operation,
    /// The wall's height: the target's top down to its floor.
    depth: f64,
}

/// Calculate the coupon's outside profile for a material and preferences,
/// with the given authored values.
fn outside_profile(material: &str, prefs: &JobPreferences, wanted: Value) -> Outcome {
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
    crate::normalize_operations(&mut normalized, &mut defaults.clone(), &part, Some(&tools))
        .unwrap();
    let setup = &outline.setup_geometry["setups"][0];
    let inputs = crate::cutting_setup(setup);
    let mut operation = outline
        .job
        .operations
        .iter()
        .find(|op| op.setup == setup["id"] && op.kind == OpKind::OutsideProfile)
        .expect("the block's outside profile")
        .clone();
    let target = normalized["setups"][0]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|target| target["id"] == operation.id)
        .expect("the outside profile's target");
    let depth = target["top_z"].as_f64().unwrap() - target["floor_z"].as_f64().unwrap();
    operation.overrides = wanted.as_object().unwrap().clone();
    let machine = cutting::machine_profile("generic-mill").unwrap();
    let coolant_details = json!({"source": "job"});
    let context = CutContext {
        calculator: None,
        choose_tools: true,
        tools: &tools,
        job_material: material,
        machine: &machine,
        rigid_tap: true,
        coolant: PostCoolant::Flood,
        coolant_details: &coolant_details,
        setup: &inputs,
        stickout_cap: defaults.tools.max_stickout,
        shortest_stickout: false,
        setup_stickouts: None,
        preferences: prefs,
        finish_tolerance_mm: defaults.finish_tolerance_mm,
        roughing_full_depth: false,
        facing_handoff: FacingHandoff::default(),
        previous_finish: None,
    };
    let result = context
        .calculate(&operation, target, &wanted)
        .map_err(|error| error.message().to_owned());
    context.update_operation(&mut operation, target);
    Outcome {
        result,
        operation,
        depth,
    }
}

fn default_prefs() -> JobPreferences {
    Job::default().prefs
}

fn full_depth_prefs() -> JobPreferences {
    JobPreferences {
        plastic_finish: Some(true),
        ..default_prefs()
    }
}

fn notes(result: &Value) -> Vec<&str> {
    result["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect()
}

#[test]
fn acetal_finishes_the_wall_in_one_full_depth_pass_with_no_spring_passes() {
    let acetal = outside_profile("acetal", &full_depth_prefs(), json!({}));
    let result = acetal.result.unwrap();
    assert_eq!(result["full_depth_finish"], true);
    assert_eq!(result["stepdown_mm"], acetal.depth);
    assert_eq!(
        acetal.operation.params["spring_passes"],
        json!({"value":0,"source":"job","valid":true})
    );

    // Another material searches for its depth and gets no spring pass default.
    let aluminum = outside_profile("aluminum", &default_prefs(), json!({}));
    let result = aluminum.result.unwrap();
    assert!(result["full_depth_finish"].is_null(), "{result}");
    assert!(aluminum.operation.params["spring_passes"].is_null());
}

#[test]
fn the_plastic_finish_preference_overrides_the_material() {
    let mut prefs = default_prefs();
    assert!(!prefs.full_depth_finish());
    prefs.plastic_finish = Some(false);
    let acetal = outside_profile("acetal", &prefs, json!({}));
    assert!(acetal.result.unwrap()["full_depth_finish"].is_null());
    assert!(acetal.operation.params["spring_passes"].is_null());

    prefs.plastic_finish = Some(true);
    let aluminum = outside_profile("aluminum", &prefs, json!({}));
    assert_eq!(aluminum.result.unwrap()["full_depth_finish"], true);
    assert_eq!(aluminum.operation.params["spring_passes"]["value"], 0);
}

#[test]
fn a_cutter_shorter_than_the_wall_is_refused_for_a_full_depth_finish() {
    // The 6 mm end mill's flute is shorter than the block's wall.
    let wanted = json!({"tool":"em6"});
    let aluminum = outside_profile("aluminum", &default_prefs(), wanted.clone());
    let stepdown = aluminum.result.unwrap()["stepdown_mm"].as_f64().unwrap();
    assert!(stepdown < aluminum.depth, "{stepdown}");

    let acetal = outside_profile("acetal", &full_depth_prefs(), wanted);
    let error = acetal.result.unwrap_err();
    assert!(
        error.starts_with(&format!(
            "Full-depth wall finishing needs {:.2} mm of axial engagement, but the selected tool has {stepdown:.2} mm",
            acetal.depth
        )),
        "{error}"
    );
    assert_eq!(acetal.operation.readouts["calculationNote"], error);
}

#[test]
fn an_authored_stepdown_turns_full_depth_off_and_keeps_the_wall_springless() {
    let acetal = outside_profile("acetal", &full_depth_prefs(), json!({"stepdown_mm":5.0}));
    let result = acetal.result.unwrap();
    assert!(result["full_depth_finish"].is_null(), "{result}");
    assert_eq!(result["stepdown_mm"], 5.0);
    assert_eq!(acetal.operation.params["spring_passes"]["value"], 0);
}

#[test]
fn authored_spring_passes_are_kept_in_plastic_with_a_rubbing_note() {
    let wanted = json!({"spring_passes":2});
    let acetal = outside_profile("acetal", &full_depth_prefs(), wanted.clone());
    let result = acetal.result.unwrap();
    assert_eq!(
        acetal.operation.params["spring_passes"],
        json!({"value":2,"source":"override","valid":true,"calc":0})
    );
    assert!(
        notes(&result)
            .iter()
            .any(|note| note.contains("0.0000 mm nominal chip thickness")
                && note.contains("may rub")),
        "{result}"
    );

    let aluminum = outside_profile("aluminum", &default_prefs(), wanted);
    let result = aluminum.result.unwrap();
    assert!(
        notes(&result).iter().all(|note| !note.contains("may rub")),
        "{result}"
    );
}
