use std::sync::{Arc, Mutex};

use chipwise_cam::{
    CancellationToken, Job, Operation, PLAN_CANCELED, Part, Planned, Planner, analyse_step,
    engine::NextRegistry,
};

/// Plan a job on the setups the part calls for.
fn plan(part: &Part, job: Job) -> Result<Planned, String> {
    chipwise_cam::plan(part, Planner::default().with_suggested_setups(part, job)?)
}
use chipwise_toolpath::{CoolantMode, MachineEvent, Span};
use serde_json::json;

#[path = "support/wavefront.rs"]
mod wavefront;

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
fn saved_machine_alias_migrates_and_rigid_tap_reaches_operation_params() {
    let part = analyse_step(MM).unwrap();
    for rigid_tap in [false, true] {
        let job = serde_json::from_value(json!({
            "machine":"generic-vmc-linuxcnc",
            "machine_overrides":{"rigidTap":rigid_tap}
        }))
        .unwrap();
        let planned = plan(&part, job).unwrap();
        assert_eq!(planned.job.machine, "generic-mill");
        let facing = planned
            .job
            .operations
            .iter()
            .find(|op| op.kind == "facing")
            .unwrap();
        let expected = json!({"value":rigid_tap,"source":"job","valid":true});
        assert_eq!(facing.params["rigidTap"], expected);
        assert_eq!(
            planned.plan["setups"][0]["operations"][0]["params"]["rigidTap"],
            expected
        );
    }
}

#[test]
fn automatic_coolant_uses_the_material_and_machine_and_preserves_explicit_off() {
    let part = analyse_step(MM).unwrap();
    let initial = plan(&part, Job::default()).unwrap();
    assert_eq!(
        serde_json::to_value(&initial.job).unwrap()["coolant"],
        "auto"
    );
    let mut job = initial.job;
    for op in &mut job.operations {
        op.enabled = op.kind == "facing";
    }
    for (settings, expected_mode, coolant, source) in [
        (json!({}), "flood", CoolantMode::Flood, "auto"),
        (
            json!({"machine":"compact-er11-router"}),
            "off",
            CoolantMode::Off,
            "auto",
        ),
        (
            json!({"material":"acetal"}),
            "off",
            CoolantMode::Off,
            "auto",
        ),
        (
            json!({"material":"acetal","post_options":{"air_via_m7":true}}),
            "air",
            CoolantMode::Air,
            "auto",
        ),
        (json!({"coolant":"off"}), "off", CoolantMode::Off, "job"),
    ] {
        let mut request = serde_json::to_value(&job).unwrap();
        request
            .as_object_mut()
            .unwrap()
            .extend(settings.as_object().unwrap().clone());
        let result = plan(&part, serde_json::from_value(request).unwrap()).unwrap();
        let setting = &result.plan["job_settings"]["coolant"];
        assert_eq!(setting["value"], expected_mode);
        assert_eq!(setting["source"], source);
        let facing = result
            .job
            .operations
            .iter()
            .find(|op| op.kind == "facing")
            .unwrap();
        assert_eq!(
            facing.params["coolant"]["value"], expected_mode,
            "{:?}",
            result.operation_outcomes
        );
        assert_eq!(facing.params["coolant"]["source"], source);
        if source == "auto" {
            let reason = setting["reason"].as_str().unwrap();
            assert!(reason.contains("material profile"));
            if settings["machine"] == "compact-er11-router" {
                assert_eq!(setting["recommended"], "flood");
                assert!(reason.contains("compact-er11-router"));
            }
            assert_eq!(facing.params["coolant"]["reason"], reason);
        }
        let path = NextRegistry::production()
            .plan_operation(&result, &facing.id)
            .unwrap();
        assert!(
            path.spans
                .contains(&Span::Event(MachineEvent::Coolant(coolant)))
        );
    }
}

#[test]
fn operations_without_a_strategy_block_export_until_disabled() {
    let part = analyse_step(MM).unwrap();
    let defaults = plan(&part, Job::default()).unwrap();
    assert!(defaults.has_toolpaths());
    assert!(defaults.export.eligible);
    let mut job = defaults.job;
    let unsupported = "3c1275d1-1008-407e-ba03-abb216640731";
    job.operations.push(Operation {
        id: unsupported.into(),
        setup: job.setups[0].id.clone(),
        kind: "test_unknown_operation".into(),
        targets: Some(Default::default()),
        ..Default::default()
    });
    let planned = plan(&part, job).unwrap();
    assert!(!planned.export.eligible);
    assert_eq!(planned.readiness["state"], "blocked");
    let blocked: Vec<_> = planned.readiness["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|blocker| blocker["kind"] == "unavailable")
        .map(|blocker| blocker["target"]["op"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(blocked, [unsupported]);

    let mut job = planned.job;
    job.operations
        .iter_mut()
        .find(|op| op.id == unsupported)
        .unwrap()
        .enabled = false;
    let planned = plan(&part, job).unwrap();
    assert!(
        planned.export.eligible,
        "{:?}",
        planned.export.blocking_reasons
    );
    assert_eq!(planned.readiness["state"], "ready");
}

/// Every operation is a possible place to stop. Each stopped plan must leave the
/// planner with nothing but results an uninterrupted plan would also reach.
#[test]
fn a_canceled_plan_stops_without_changing_the_next_one() {
    canceled_plans_leave_the_next_one_alone(include_bytes!("../../../cam/samples/bracket.step"));
}

/// [a_canceled_plan_stops_without_changing_the_next_one] on the drilled
/// plate: facing, roughing, a floor finish, a spot drill, a drill and the
/// outside profile, each a place to stop.
#[test]
fn a_canceled_plan_of_the_drilled_plate_stops_without_changing_the_next_one() {
    canceled_plans_leave_the_next_one_alone(include_bytes!(
        "../../../cam/fixtures/coupons/drilled-plate.step"
    ));
}

/// Stop the suggested job's plan at each operation in turn, then plan it
/// through, and require the same outcomes as a plan that was never stopped.
fn canceled_plans_leave_the_next_one_alone(step: &[u8]) {
    let part = analyse_step(step).unwrap();
    let outcomes = |planner: &mut Planner| {
        let planned = planner
            .plan_preview_with_registry(
                &part,
                chipwise_cam::Planner::default()
                    .with_suggested_setups(&part, Job::default())
                    .unwrap(),
                wavefront::registry(),
            )
            .unwrap();
        planned
            .operation_outcomes
            .iter()
            .map(|outcome| {
                let mut outcome = json!(outcome);
                outcome.as_object_mut().unwrap().remove("planning");
                outcome
            })
            .collect::<Vec<_>>()
    };
    let expected = outcomes(&mut Planner::default());

    let mut planner = Planner::default();
    let mut stops = 0;
    loop {
        let token = CancellationToken::default();
        let started = Arc::new(Mutex::new(Vec::new()));
        planner.set_cancellation(token.clone());
        planner.set_progress(Some(Box::new({
            let started = started.clone();
            move |progress| {
                let mut started = started.lock().unwrap();
                started.push(progress.operation.to_owned());
                if started.len() > stops {
                    token.cancel();
                }
            }
        })));
        let result = planner.plan_preview_with_registry(
            &part,
            chipwise_cam::Planner::default()
                .with_suggested_setups(&part, Job::default())
                .unwrap(),
            wavefront::registry(),
        );
        let Err(error) = result else { break };
        assert_eq!(error, PLAN_CANCELED);
        stops += 1;
        assert_eq!(started.lock().unwrap().len(), stops, "stopped at once");
    }
    assert!(stops >= expected.len().min(3), "{stops}");
    planner.set_progress(None);
    planner.set_cancellation(CancellationToken::default());
    assert_eq!(outcomes(&mut planner), expected);
}
