//! A host plans a coupon through the library surface alone.

use chipwise::{Document, Engine, EngineOptions, Error, Job, Part, PlanControl};

/// A 40 x 30 x 10 plate with a closed 20 x 14 x 4 pocket, 3 mm corners.
const POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/pocket.step");

fn assert_shared<T: Send + Sync>() {}

#[test]
fn an_engine_is_shared_between_threads() {
    assert_shared::<Engine>();
    assert_shared::<chipwise::Plan>();
}

#[test]
fn bytes_that_are_not_a_part_are_refused_as_an_invalid_part() {
    let error = Part::from_step(b"not a STEP file").err().unwrap();
    assert_eq!(error.code(), "invalid_part");
}

#[test]
fn a_job_saved_for_another_part_is_refused() {
    let part = Part::from_step(POCKET).unwrap();
    let mut other = Document::new(part.clone(), Job::default());
    other.edit(|job| job.material = "6061".into());
    let mut saved: Job = Document::load(part.clone(), &other.save())
        .unwrap()
        .job()
        .clone();
    assert_eq!(saved.material, "6061");
    saved.step.sha256 = "0".repeat(64);
    let bytes = serde_json::to_vec(&saved).unwrap();
    let error = Document::load(part, &bytes).err().unwrap();
    assert_eq!(error.code(), "invalid_job");
}

#[test]
fn the_default_job_plans_and_the_plan_names_its_revision() {
    let engine = Engine::new(EngineOptions::default());
    let mut document = Document::new(Part::from_step(POCKET).unwrap(), Job::default());
    let first = document.rev();

    let canceled = PlanControl::default();
    canceled.cancel.cancel();
    assert_eq!(
        engine.plan(&document, &canceled).err(),
        Some(Error::Canceled)
    );

    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    assert_eq!(plan.rev(), first);
    let setups: Vec<_> = plan.setups().collect();
    assert!(!setups.is_empty());
    assert!(setups.iter().any(|setup| !plan.toolpaths(setup).is_empty()));

    assert!(document.edit(|job| job.coolant = Default::default()) > first);
    assert_ne!(document.rev(), plan.rev());
}

#[test]
fn a_plan_hands_out_the_stock_its_last_toolpath_leaves_when_asked_to_keep_it() {
    let engine = Engine::new(EngineOptions::default());
    let document = Document::new(Part::from_step(POCKET).unwrap(), Job::default());
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    assert!(plan.final_stock().is_none());

    let mut keep = PlanControl::default();
    keep.keep_final_stock = true;
    let plan = engine.plan(&document, &keep).unwrap();
    let stock = plan.final_stock().expect("the final stock");
    // The pocket is open to the top after roughing: its middle, 2 mm
    // below the top face, holds no material, and the plate under it does.
    let bounds = document.part().bounds();
    let middle = [
        (bounds.min[0] + bounds.max[0]) / 2.,
        (bounds.min[1] + bounds.max[1]) / 2.,
    ];
    let inside = |z: f64| {
        stock
            .occupied([middle[0], middle[1], z].into())
            .unwrap()
            .inside
    };
    assert!(!inside(bounds.max[2] - 2.));
    assert!(inside(bounds.min[2] + 2.));
}
