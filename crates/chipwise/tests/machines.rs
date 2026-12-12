//! Host catalogs are immutable inputs to each engine, even for the same job.
use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl,
    machines::{self, MachineModel},
};

fn model(rpm: f64) -> MachineModel {
    let mut machine = chipwise_kinematics::profiles::named("xyz")
        .unwrap()
        .machine()
        .clone();
    machine.name = "host-mill".into();
    machine.min_rpm = rpm;
    machine.max_rpm = rpm;
    machine.peak_torque_rpm = rpm;
    MachineModel::from_machine(&machine).unwrap()
}

fn engine(rpm: f64, budget: Option<u64>) -> Engine {
    let mut options = EngineOptions::default();
    options.stock_cache_bytes = budget;
    options.machines = machines::catalog(vec![model(rpm)]).unwrap();
    Engine::new(options)
}

fn document() -> Document {
    let job: Job = serde_json::from_value(serde_json::json!({
        "machine":"host-mill", "material":"aluminum", "workholding":"none",
        "setups":[{"id":"top","suggest":false,"work_offset":"G54",
          "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},"origin":{"custom":[0.,0.,0.]}}],
        "operations":[{"id":"47c64c77-c46b-4f1d-94c1-b5fe700bb133","setup":"top","kind":"facing",
          "enabled":true,"targets":{},"overrides":{"tool":"em4"}}]
    })).unwrap();
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    Document::new(part, job)
}

#[test]
fn same_name_machines_are_isolated_through_planning_verification_and_post() {
    let document = document();
    let slow = engine(3000., Some(0));
    let fast = engine(6000., None);
    let plan = |engine: &Engine| engine.plan(&document, &PlanControl::default()).unwrap();
    let (a, b) = std::thread::scope(|scope| {
        let first = scope.spawn(|| plan(&slow));
        let second = plan(&fast);
        (first.join().unwrap(), second)
    });
    let post = |engine: &Engine, plan: &chipwise::Plan, rpm: u32| {
        assert_eq!(plan.job().machine_definition().unwrap().max_rpm, rpm as f64);
        let checked = engine.verify(&document, plan, &Default::default()).unwrap();
        let posted = engine
            .post(&document, plan, &checked, &Default::default())
            .unwrap();
        let code = &posted.files[0].text;
        let speed = format!("S{rpm}");
        assert!(code.split_whitespace().any(|word| word == speed), "{code}");
        code.clone()
    };
    let first = post(&slow, &a, 3000);
    let second = post(&fast, &b, 6000);
    assert_ne!(first, second);
    assert_eq!(first, post(&slow, &plan(&slow), 3000));
    assert_eq!(second, post(&fast, &plan(&fast), 6000));

    // Neither a loaded plan nor a serialized document exports a catalog.
    let bundled = Engine::new(EngineOptions::default());
    for other in [
        Document::new(document.part().clone(), a.job().clone()),
        Document::load(document.part().clone(), &document.save()).unwrap(),
    ] {
        let error = bundled.plan(&other, &Default::default()).err().unwrap();
        assert!(error.to_string().contains("host-mill"), "{error}");
    }
}

#[test]
fn a_host_catalog_rejects_duplicate_or_bundled_names() {
    let duplicate = machines::catalog(vec![model(3000.), model(6000.)]).unwrap_err();
    assert_eq!(duplicate.code(), "catalog");
    let bundled = chipwise_kinematics::profiles::named("xyz").unwrap();
    assert!(machines::catalog(vec![bundled]).is_err());
}
