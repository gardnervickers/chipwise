use chipwise_cam::spec::OpKind;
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

#[path = "support/roughing.rs"]
mod roughing;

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

// AP242 reflectance can make the typed reader drop this representation and its styles.
const REFLECTIVE_APPEARANCE: &str = "\
#200=MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',(#201),#3);
#201=STYLED_ITEM('',(#202),#135);
#202=PRESENTATION_STYLE_ASSIGNMENT((#203));
#203=SURFACE_STYLE_USAGE(.BOTH.,#204);
#204=SURFACE_SIDE_STYLE('',(#205,#209));
#205=SURFACE_STYLE_FILL_AREA(#206);
#206=FILL_AREA_STYLE('',(#207));
#207=FILL_AREA_STYLE_COLOUR('',#208);
#208=COLOUR_RGB('',0.5,0.5,0.5);
#209=SURFACE_STYLE_RENDERING_WITH_PROPERTIES(.NORMAL_SHADING.,#208,(#210));
#210=SURFACE_STYLE_REFLECTANCE_AMBIENT_DIFFUSE_SPECULAR(0.2,0.,1.,128.,#208);
";

fn ap242_cube() -> String {
    std::str::from_utf8(MM).unwrap().replace(
        "AUTOMOTIVE_DESIGN",
        "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF {1 0 10303 442 1 1 4 }",
    )
}

fn append_step_entities(step: &str, entities: &str) -> String {
    step.replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        &format!("{entities}\nENDSEC;\nEND-ISO-10303-21;"),
    )
}

#[test]
fn step_unsupported_appearance_keeps_cube_geometry() {
    let step = ap242_cube();
    let plain = analyse_step(step.as_bytes()).unwrap();
    let styled = append_step_entities(&step, REFLECTIVE_APPEARANCE);
    let styled = analyse_step(styled.as_bytes()).unwrap();
    assert_eq!(plain.bbox, styled.bbox);
    assert_ne!(plain.sha256, styled.sha256);
    for field in ["positions", "indices", "faces", "edges", "face_wires"] {
        assert_eq!(
            plain.mesh[field].as_array().unwrap(),
            styled.mesh[field].as_array().unwrap(),
            "mesh {field}"
        );
    }
}

#[test]
fn step_unsupported_appearance_preserves_physical_validation() {
    let styled = append_step_entities(&ap242_cube(), REFLECTIVE_APPEARANCE);
    let mixed = append_step_entities(
        &styled,
        "#211=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.));\n\
         #212=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#211,#2)) \
         REPRESENTATION_CONTEXT('',''));",
    );
    let unknown = append_step_entities(
        &styled,
        "#213=UNKNOWN_PHYSICAL_REPRESENTATION('',(#135),#3);",
    );
    for (step, expected) in [
        (mixed, "disagree on their length unit"),
        (
            styled.replace("((#1,#2))", "((#1,#999))"),
            "unit/context entity",
        ),
        (
            styled.replace(".MILLI.", ".INVALID."),
            "uniform-file-units-v1",
        ),
        (
            styled.replace("(#201),#3)", "(#201),#999)"),
            "does not use a qualified context",
        ),
        (
            styled.replace("(#146,#139)", "(#146,#200)"),
            "dropped unit/context entity #200",
        ),
        (unknown, "dropped unit/context entity #213"),
    ] {
        let error = analyse_step(step.as_bytes()).err().expect("invalid STEP");
        assert!(
            error.contains(expected),
            "expected {expected:?}, got {error}"
        );
    }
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
            .find(|op| op.kind == OpKind::Facing)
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
        op.enabled = op.kind == OpKind::Facing;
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
            .find(|op| op.kind == OpKind::Facing)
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

/// An operation whose kind names no strategy is refused when the job is
/// read, naming the kinds there are.
#[test]
fn an_operation_of_an_unknown_kind_is_refused_on_reading() {
    let error = serde_json::from_value::<Operation>(json!({"kind": "test_unknown_operation"}))
        .unwrap_err()
        .to_string();
    assert!(error.contains("\"test_unknown_operation\""), "{error}");
    assert!(error.contains("expected one of facing,"), "{error}");
}

/// Every operation is a possible place to stop. Each stopped plan must leave the
/// planner with nothing but results an uninterrupted plan would also reach. On
/// the drilled plate: facing, roughing, a floor finish, a spot drill, a drill
/// and the outside profile, each a place to stop.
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
                roughing::registry(),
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
            roughing::registry(),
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
