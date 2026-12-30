//! The fixture is wider than the stock. The stock encloses just the drilled
//! plate. All three solids belong to one STEP product and share a checksum.
use chipwise::{
    Document, Engine, EngineOptions, Error, Job, Part,
    job::{Bounds, OperationTargets, Stock},
};
use serde_json::json;

fn plate() -> Document {
    let part =
        Part::from_step(include_bytes!("../../../cam/fixtures/coupons/bodies.step")).unwrap();
    let mut job: Job = serde_json::from_value(json!({
        "schema_version":2,"material":"aluminum","machine":"generic-mill",
        "bodies":{"stock":"0.1","fixture":"0.2"},
        "setups":[{"id":"top","axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
         "work_offset":"G54","origin":{"custom":[6.,-3.,3.]}}],
        "workholding":"none"
    }))
    .unwrap();
    job.add_operation(
        "facing",
        "top",
        OperationTargets::default(),
        None,
        [("tool".into(), json!("em6"))].into_iter().collect(),
    )
    .unwrap();
    Document::new(part, job)
}

#[test]
fn stock_encloses_the_machined_body_and_fixture_remains_an_obstacle() {
    let mut doc = plate();
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    let job = plan.job();
    assert!(matches!(job.stock, Stock::Mesh { .. }));
    let target = Bounds {
        min: [-20., -15., 0.],
        max: [20., 15., 10.],
    };
    assert_eq!(
        job.stock.bounds(target).unwrap(),
        Bounds {
            min: [-22., -17., -1.],
            max: [22., 17., 11.]
        }
    );
    assert!(job.stock.bounds(doc.part().bounds()).is_err());
    assert_eq!(job.fixtures.boxes().len(), 1);
    let fixture = &job.fixtures.boxes()[0];
    assert!(fixture.mesh.is_some());
    assert_eq!(fixture.max[2], -1.);
    assert_eq!(plan.toolpaths("top").len(), 1);
    let sim = engine
        .simulate(&doc, &plan, "top", &Default::default())
        .unwrap();
    assert!(sim.posted());
    let verification = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let setup = &verification.setups()[0];
    assert!(setup.stock_chain_complete());
    assert_eq!(sim.replay().program, setup.replay().program);
    assert_eq!(setup.stock().summary.collisions, 0);
    let post = engine
        .post(&doc, &plan, &verification, &Default::default())
        .unwrap();
    assert_eq!(post.files.len(), 1);

    // The same stock enclosing a larger target really is too small.
    doc.edit(|job| job.bodies.fixture = None);
    assert!(matches!(
        engine.verify(&doc, &plan, &Default::default()),
        Err(Error::Stale)
    ));
    assert!(matches!(
        engine.post(&doc, &plan, &verification, &Default::default()),
        Err(Error::Stale)
    ));
    assert_eq!(
        engine.plan(&doc, &Default::default()).err(),
        Some(Error::Plan("stock must enclose the part".into()))
    );
}

#[test]
fn changing_explicit_targets_on_the_same_product_matches_fresh() {
    let mut doc = plate();
    let engine = Engine::new(EngineOptions::default());
    let run = |engine: &Engine, doc: &Document| {
        let plan = engine.plan(doc, &Default::default()).unwrap();
        let verification = engine.verify(doc, &plan, &Default::default()).unwrap();
        let posted = engine
            .post(doc, &plan, &verification, &Default::default())
            .unwrap();
        let setup = &verification.setups()[0];
        (posted.files, json!(setup.stock().summary))
    };
    // Keep the blank and work frame fixed while the active solid changes.
    doc.edit(|job| {
        job.bodies.stock = None;
        job.bodies.fixture = None;
        job.bodies.part = Some("0.0".into());
        job.stock = Stock::Bounds {
            min: [-23., -18., -2.],
            max: [23., 18., 12.],
        };
    });
    let first = run(&engine, &doc);
    doc.edit(|job| job.bodies.part = Some("0.1".into()));
    let changed = run(&engine, &doc);
    assert_ne!(first.0, changed.0);
    let fresh = Document::load(plate().part().clone(), &doc.save()).unwrap();
    assert_eq!(changed, run(&Engine::new(EngineOptions::default()), &fresh));
    doc.edit(|job| job.bodies.part = Some("0.0".into()));
    assert_eq!(first, run(&engine, &doc));
}

#[test]
fn an_overlapping_fixture_cannot_be_faced_as_stock() {
    let mut doc = plate();
    doc.edit(|job| {
        // Assign the surrounding block to workholding. Its upper face
        // at Z11 obstructs every facing pass on the plate at Z10.
        job.bodies.part = Some("0.0".into());
        job.bodies.fixture = job.bodies.stock.take();
        job.stock = Stock::Bounds {
            min: [-23., -18., -2.],
            max: [23., 18., 12.],
        };
    });
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &Default::default()).unwrap();
    assert_eq!(plan.job().fixtures.boxes()[0].max[2], 11.);
    let verified = engine.verify(&doc, &plan, &Default::default()).unwrap();
    let posted = engine
        .evaluate_post(&doc, &plan, &verified, &Default::default())
        .unwrap();
    assert!(posted.files.is_empty(), "{:?}", posted.decisions);
}
