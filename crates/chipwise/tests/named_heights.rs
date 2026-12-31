//! With stock beyond both walls the deepest Adaptive cut must reach
//! the requested limit plus the floor allowance, even below the last feature.
use chipwise::{
    Document, Engine, Job, Part,
    job::{Origin, OriginZ, Setup, Stock, Workholding},
};
use serde_json::json;

#[test]
fn named_heights_drive_adaptive_to_model_bottom_plus_the_allowance_once() {
    let setup = Setup {
        origin: Origin {
            z: OriginZ::Custom,
            custom: Some([0.; 3]),
            ..Default::default()
        },
        ..Default::default()
    };
    let id = setup.id.clone();
    let mut job = Job {
        machine: "xyzac-table-table".into(),
        setups: vec![setup],
        stock: Stock::grown([2., 2., 0.], [2., 2., 1.]),
        workholding: Some(Workholding::None),
        ..Default::default()
    };
    let pins = json!({
        "tool":"em6","stepdown_mm":4.0,"fine_stepdown_mm":4.0,
        "stepover_mm":1.5,"max_engagement_pct":35.0,"radial_allowance_mm":0.3,
        "bottom_allowance_mm":0.2
    });
    job.add_operation(
        "adaptive",
        &id,
        Default::default(),
        None,
        pins.as_object().unwrap().clone(),
    )
    .unwrap();
    let engine = Engine::new(Default::default());
    let plan = |job: Job| {
        let part =
            Part::from_step(include_bytes!("../../../cam/fixtures/coupons/bores.step")).unwrap();
        let doc = Document::new(part, job);
        let plan = engine.plan(&doc, &Default::default()).unwrap();
        let outcome = &plan.planned().operation_outcomes[0];
        assert_eq!(outcome["status"], "planned", "{outcome:?}");
        let op = &plan.planned().job.operations[0];
        assert!(!op.overrides.contains_key("floor_z_mm"));
        op.readouts["heights"].clone()
    };
    for offset in [0., 2., 0.] {
        if offset == 0. {
            job.operations[0].overrides.remove("heights");
        } else {
            job.operations[0].overrides.insert(
                "heights".into(),
                json!({"bottom":{"from":"modelBottom","offset":offset}}),
            );
        }
        let levels = plan(job.clone());
        eprintln!("Adaptive offset {offset}: {levels}");
        assert_eq!(levels["bottom"]["defaultFrom"], "modelBottom");
        assert_eq!(levels["levels"]["modelBottom"], 0.);
        assert_eq!(levels["bottom"]["z"], offset);
        assert!((levels["used"]["bottom"]["z"].as_f64().unwrap() - (offset + 0.2)).abs() < 0.001);
    }
}
