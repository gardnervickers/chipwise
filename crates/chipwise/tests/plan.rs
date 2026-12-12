//! A host plans a coupon through the library surface alone.

use chipwise::{Document, Engine, EngineOptions, Error, Job, Part, PlanControl};

/// A 40 x 30 x 10 plate with a closed 20 x 14 x 4 pocket, 3 mm corners.
const POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/pocket.step");

/// A job the host set up itself: one setup, top face up, with the
/// operations its features offer.
fn top_up() -> Job {
    let mut job = Job::default();
    job.setups = vec![chipwise::job::Setup::default()];
    job
}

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
    let mut other = Document::new(part.clone(), top_up());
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
fn a_job_with_one_setup_plans_and_the_plan_names_its_revision() {
    let engine = Engine::new(EngineOptions::default());
    let mut document = Document::new(Part::from_step(POCKET).unwrap(), top_up());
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
    let document = Document::new(Part::from_step(POCKET).unwrap(), top_up());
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

#[test]
fn a_plan_asked_to_record_stock_has_it_before_every_planned_operation() {
    let engine = Engine::new(EngineOptions::default());
    let document = Document::new(Part::from_step(POCKET).unwrap(), top_up());
    let operations = |plan: &chipwise::Plan| -> Vec<String> {
        plan.setups()
            .flat_map(|setup| plan.toolpaths(setup))
            .map(|path| path.op.0.clone())
            .collect()
    };

    let plain = engine.plan(&document, &PlanControl::default()).unwrap();
    assert!(!operations(&plain).is_empty());
    for operation in operations(&plain) {
        assert!(plain.stock_before(&operation).is_none(), "{operation}");
    }

    let mut record = PlanControl::default();
    record.record_stock = true;
    let recorded = engine.plan(&document, &record).unwrap();
    assert_eq!(operations(&recorded), operations(&plain));
    for operation in operations(&recorded) {
        assert!(recorded.stock_before(&operation).is_some(), "{operation}");
    }
    // Asking once does not leave the engine recording.
    let after = engine.plan(&document, &PlanControl::default()).unwrap();
    assert!(
        operations(&after)
            .iter()
            .all(|op| after.stock_before(op).is_none())
    );
}

#[test]
fn the_engine_plans_on_the_stock_model_the_host_gives_it() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use chipwise::Finding;
    use chipwise::stock::{Built, StockBlank, StockBuilder, stock_refusal};

    /// A host model that cannot hold any blank.
    struct Refusing(AtomicUsize);
    impl StockBuilder for Refusing {
        fn identity(&self) -> [u8; 32] {
            [7; 32]
        }
        fn build(&self, _: StockBlank, _: f64) -> Result<Built, Finding> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Err(stock_refusal("no_stock", "this host has no stock"))
        }
    }

    let builder = Arc::new(Refusing(AtomicUsize::new(0)));
    let mut options = EngineOptions::default();
    options.stock = Some(builder.clone());
    let engine = Engine::new(options);
    let document = Document::new(Part::from_step(POCKET).unwrap(), top_up());
    let toolpaths = match engine.plan(&document, &PlanControl::default()) {
        Ok(plan) => plan
            .setups()
            .map(|setup| plan.toolpaths(setup).len())
            .sum::<usize>(),
        Err(error) => {
            assert!(
                error.to_string().contains("this host has no stock"),
                "{error}"
            );
            0
        }
    };
    assert!(
        builder.0.load(Ordering::Relaxed) > 0,
        "the builder was asked"
    );
    assert_eq!(toolpaths, 0, "nothing is planned without stock");
}
