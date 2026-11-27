use chipwise_cam::{Job, analyse_step, plan, simulate};
use serde_json::{Value, json};

const MM: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
const CM: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-cm.step");
const MISSING_UNITS: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-missing.step");

#[test]
fn physical_units_normalize_before_planning() {
    let millimetres = analyse_step(MM).unwrap();
    let centimetres = analyse_step(CM).unwrap();
    assert_eq!(millimetres.bbox, centimetres.bbox);
    assert_ne!(millimetres.sha256, centimetres.sha256);
    assert!(analyse_step(MISSING_UNITS).is_err());
}

#[test]
fn override_round_trip_preserves_ids_precedence_and_partial_programs() {
    let part = analyse_step(MM).unwrap();
    let baseline = plan(&part, Job::default()).unwrap();
    let mut job = baseline.job;
    let facing = job
        .operations
        .iter()
        .find(|op| op.kind == "facing")
        .unwrap()
        .id
        .clone();
    let roughing = job
        .operations
        .iter()
        .find(|op| op.kind == "roughing")
        .unwrap()
        .id
        .clone();
    let face = job
        .operations
        .iter_mut()
        .find(|op| op.id == facing)
        .unwrap();
    let recommended = face.calculated.as_ref().unwrap()["feed_mm_min"]
        .as_f64()
        .unwrap();
    face.overrides
        .insert("feed_mm_min".into(), json!(recommended / 2.));
    let rough = job
        .operations
        .iter_mut()
        .find(|op| op.id == roughing)
        .unwrap();
    rough.overrides.insert("tool".into(), json!("missing-tool"));
    let job: Job = serde_json::from_str(&serde_json::to_string(&job).unwrap()).unwrap();
    let result = plan(&part, job).unwrap();
    assert!(!result.export.eligible);
    assert_eq!(
        result
            .operation_outcomes
            .iter()
            .find(|op| op["id"] == roughing)
            .unwrap()["status"],
        "refused"
    );
    assert!(
        result
            .programs
            .iter()
            .flat_map(|setup| &setup.motions)
            .any(
                |motion| motion.operation == facing && motion.feed_mm_min == Some(recommended / 2.)
            )
    );
    assert_eq!(
        result
            .job
            .operations
            .iter()
            .find(|op| op.id == facing)
            .unwrap()
            .calculated
            .as_ref()
            .unwrap()["feed_mm_min"],
        recommended
    );
    let mut job = result.job;
    let face = job
        .operations
        .iter_mut()
        .find(|op| op.id == facing)
        .unwrap();
    face.overrides.clear();
    let rough = job
        .operations
        .iter_mut()
        .find(|op| op.id == roughing)
        .unwrap();
    rough.enabled = false;
    let reset = plan(&part, job).unwrap();
    assert_eq!(
        reset
            .operation_outcomes
            .iter()
            .find(|op| op["id"] == roughing)
            .unwrap()["status"],
        "disabled"
    );
    assert!(
        reset
            .programs
            .iter()
            .flat_map(|setup| &setup.motions)
            .any(|motion| motion.operation == facing && motion.feed_mm_min == Some(recommended))
    );
    assert_eq!(reset.job.post_options.coolant, None);
}

#[test]
fn fixtures_appear_in_checked_motion_diagnostics() {
    let part = analyse_step(MM).unwrap();
    let min = part.bbox.min.map(|axis| axis - 30.);
    let max = part.bbox.max.map(|axis| axis + 30.);
    let job = serde_json::from_value(
        json!({"fixtures":[{"kind":"keepout","label":"Blocked blank","min":min,"max":max}]}),
    )
    .unwrap();
    let result = plan(&part, job).unwrap();
    assert!(!result.export.eligible);
    let simulation = simulate(&result);
    let problems = simulation["setups"][0]["problems"].as_array().unwrap();
    assert!(
        problems
            .iter()
            .any(|problem| matches!(problem["kind"].as_str(), Some("fixture" | "holder"))),
        "{simulation}"
    );
}

#[test]
fn parameterized_user_operation_gets_a_uuid() {
    let part = analyse_step(MM).unwrap();
    let job = serde_json::from_value(json!({"operations":[
        {"setup":"top","kind":"facing","geometry":{"floor_z":-1.0},"enabled":false}
    ]}))
    .unwrap();
    let result = plan(&part, job).unwrap();
    let operation = result
        .job
        .operations
        .iter()
        .find(|op| op.geometry.is_some())
        .unwrap();
    assert!(uuid::Uuid::parse_str(&operation.id).is_ok());
    let saved: Value = serde_json::to_value(&result.job).unwrap();
    let rerun = plan(&part, serde_json::from_value(saved).unwrap()).unwrap();
    assert!(rerun.job.operations.iter().any(|op| op.id == operation.id));
}
