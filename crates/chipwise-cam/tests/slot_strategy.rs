use chipwise_cam::spec::OpKind;
use chipwise_cam::{
    Job, Operation, OperationPlanningSource, Planner, analyse_step, engine::NextRegistry,
};
use chipwise_camcheck::benchmark::report_plan_budget;
use chipwise_toolpath::{MachineEvent, Span, SpindleDirection};
use serde_json::json;

#[path = "support/wavefront.rs"]
mod wavefront;

const BRACKET: &[u8] = include_bytes!("../../../cam/samples/bracket.step");

/// The slot coupons' default slots are recognized with the sizes they were
/// made with and each plans a path. Their positions are in the setup frame,
/// whose origin is the stock's -X, -Y, top corner: the stock is the part
/// grown 2 mm at the sides and 1 mm on top.
#[test]
fn slot_strategy_plans_the_coupons_step_slots_on_default_stock() {
    let registry = wavefront::registry();
    let cases = [
        (
            "slots",
            include_bytes!("../../../cam/fixtures/coupons/slots.step").as_slice(),
            vec![
                // Round-ended, 24 long overall, its ends' centres at x -9 and
                // 9 on y 10, 4 deep.
                json!({"width": 6.0, "length": 24.0, "a": [13.0, 32.0], "b": [31.0, 32.0],
                    "floor_z": -5.0, "ends": null}),
                // Open at the plate's -X edge and square at x 8: 28 long, on
                // y -8, 11 deep.
                json!({"width": 12.0, "length": 28.0, "a": [2.0, 14.0], "b": [30.0, 14.0],
                    "floor_z": -12.0, "ends": ["open", "square"]}),
            ],
        ),
        (
            "filleted-slot",
            include_bytes!("../../../cam/fixtures/coupons/filleted-slot.step").as_slice(),
            // 33 long overall from x -16.5 to 16.5 on y 0, 5 deep, with
            // 4 mm fillets in its square ends' corners.
            vec![
                json!({"width": 10.0, "length": 33.0, "a": [10.5, 17.0], "b": [43.5, 17.0],
                "floor_z": -6.0, "ends": [{"filleted": 4.0}, {"filleted": 4.0}]}),
            ],
        ),
    ];
    for (coupon, step, expected) in cases {
        let part = analyse_step(step).unwrap();
        let job = chipwise_cam::Planner::default()
            .with_suggested_setups(&part, Job::default())
            .unwrap();
        let mut planner = Planner::default();
        let outlined = planner.outline(&part, job.clone(), registry).unwrap();
        let mut targets: Vec<_> = outlined.plan["setups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|setup| setup["operations"].as_array().unwrap())
            .filter(|target| target["kind"] == "slot")
            .collect();
        targets.sort_by(|a, b| {
            a["width"]
                .as_f64()
                .unwrap()
                .total_cmp(&b["width"].as_f64().unwrap())
        });
        assert_eq!(targets.len(), expected.len(), "{coupon}");
        let planned = planner
            .plan_preview_with_registry(&part, job, registry)
            .unwrap();
        for (target, expected) in targets.into_iter().zip(&expected) {
            for (field, value) in expected.as_object().unwrap() {
                assert_eq!(&target[field], value, "{coupon} {field}: {target}");
            }
            let id = target["id"].as_str().unwrap();
            let outcome = planned
                .operation_outcomes
                .iter()
                .find(|outcome| outcome["id"] == id)
                .unwrap();
            assert_eq!(outcome["status"], "planned", "{coupon}: {outcome:?}");
            let timing = outcome.planning.unwrap();
            assert_eq!(timing.source, OperationPlanningSource::Planned);
            report_plan_budget(
                &format!("{coupon} {} mm slot", target["width"]),
                timing.time_ms,
                5_000.0,
            );
            let path = registry.plan_operation(&planned, id).unwrap();
            assert!(path.cutting_length() > 0.0, "{coupon}: {id}");
            assert!(matches!(
                path.spans[0],
                Span::Event(MachineEvent::Spindle {
                    rpm,
                    direction: SpindleDirection::Cw,
                }) if rpm > 0.0
            ));
        }
    }
}

#[test]
fn slot_strategy_keeps_the_open_pocket_floor_in_saved_jobs() {
    let part = analyse_step(BRACKET).unwrap();
    let id = "top-flat_finish-016296e3242698e0";
    let mut job = Job::default();
    job.operations.push(Operation {
        id: id.into(),
        setup: "top".into(),
        enabled: false,
        ..Operation::new(OpKind::FlatFinish)
    });
    let outlined = Planner::default()
        .outline(
            &part,
            chipwise_cam::Planner::default()
                .with_suggested_setups(&part, job)
                .unwrap(),
            NextRegistry::production(),
        )
        .unwrap();
    let targets = outlined.plan["setups"][0]["operations"].as_array().unwrap();
    let floor = targets.iter().find(|target| target["id"] == id).unwrap();
    assert_eq!(floor["status"], "disabled");
    assert_eq!(floor["sharp_pocket"]["width"], json!(12.0));
    assert!(
        !targets
            .iter()
            .any(|target| { target["kind"] == "slot" && target["width"] == json!(12.0) })
    );
}

/// The keyway is underneath a turned bar. Its two ends climb to the crown,
/// while the sides stop lower on the cylinder. Pick only the floor.
#[test]
fn a_picked_square_keyway_on_a_round_journal_plans_as_a_slot() {
    let part = analyse_step(include_bytes!(
        "../../../cam/fixtures/coupons/bar-flat-keyway.step"
    ))
    .unwrap();
    let floor = part.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            f["kind"] == "plane"
                && f["centroid"][2]
                    .as_f64()
                    .is_some_and(|z| (z + 5.).abs() < 1e-6)
        })
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let mut setup = chipwise_cam::Setup::default();
    setup.axes.z = chipwise_cam::SetupAxis::along([0., 0., -1.]);
    let op = Operation {
        id: "f822f54b-2018-44ff-9469-068484b99af8".into(),
        setup: setup.id.clone(),
        targets: Some(chipwise_cam::OperationTargets {
            faces: vec![floor],
            ..Default::default()
        }),
        overrides: [("tool".into(), json!("em2"))].into_iter().collect(),
        ..Operation::new(OpKind::Slot)
    };
    let job = Job {
        workholding: Some(chipwise_cam::Workholding::None),
        setups: vec![setup],
        operations: vec![op],
        ..Job::default()
    };
    let registry = wavefront::registry();
    let planned = Planner::default()
        .plan_preview_with_registry(&part, job, registry)
        .unwrap();
    let slot = &planned.plan["setups"][0]["operations"][0];
    assert_eq!(slot["ends"], json!(["square", "square"]), "{slot}");
    assert_eq!(slot["target_faces"], json!([floor]));
    assert!((slot["width"].as_f64().unwrap() - 3.).abs() < 1e-5);
    assert!((slot["length"].as_f64().unwrap() - 8.).abs() < 1e-5);
    let depth = slot["rim_z"].as_f64().unwrap() - slot["floor_z"].as_f64().unwrap();
    let tolerance = part.mesh["deflection_mm"].as_f64().unwrap();
    assert!(
        (1. - 1e-6..=1. + tolerance + 1e-6).contains(&depth),
        "{depth} ±{tolerance}, {slot}"
    );
    let result = &planned.operation_outcomes[0];
    assert_eq!(result["status"], "planned", "{result:?}");
    assert!(
        registry
            .plan_operation(&planned, slot["id"].as_str().unwrap())
            .unwrap()
            .cutting_length()
            > 0.
    );
}
