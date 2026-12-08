//! A host installs its own machine and plans on it. The catalog is one per
//! process, so this file holds one test.

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl,
    job::Setup,
    machines::{self, MachineModel},
};

/// A 40 x 30 x 10 plate with a closed 20 x 14 x 4 pocket, 3 mm corners.
const POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/pocket.step");

#[test]
fn a_host_plans_on_a_machine_it_installed_and_the_catalog_is_then_fixed() {
    let mut machine = chipwise_kinematics::profiles::named("xyz")
        .unwrap()
        .machine()
        .clone();
    machine.name = "host-mill".into();
    let model = MachineModel::from_machine(&machine).unwrap();
    machines::install(vec![model.clone()]).unwrap();

    let mut options = EngineOptions::default();
    options.stock_cache_bytes = Some(64 * 1024 * 1024);
    let engine = Engine::new(options);
    let mut job = Job::default();
    job.machine = "host-mill".into();
    job.plan_every_face = false;
    job.setups = vec![Setup::default()];
    let document = Document::new(Part::from_step(POCKET).unwrap(), job);
    let plan = engine.plan(&document, &PlanControl::default()).unwrap();
    assert!(plan.setups().any(|setup| !plan.toolpaths(setup).is_empty()));

    let again = machines::install(vec![model]).err().unwrap();
    assert_eq!(again.code(), "catalog");
}
