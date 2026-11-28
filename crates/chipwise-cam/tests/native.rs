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
fn setup_work_offset_sources_survive_replanning() {
    let part = analyse_step(MM).unwrap();
    let job = serde_json::from_value(json!({
        "post_options":{"work_offset":"G55"},
        "setups":[{"id":"top","side":"top"},
            {"id":"flip","side":"bottom","work_offset":"G57"},
            {"id":"front","side":"front"}],
    }))
    .unwrap();
    let planned = plan(&part, job).unwrap();
    let offsets = |planned: &chipwise_cam::Planned| -> Value {
        json!(planned.job.setups.iter().map(|setup| {
            json!([setup.work_offset, setup.work_offset_source])
        }).collect::<Vec<_>>())
    };
    assert_eq!(
        offsets(&planned),
        json!([["G55", "job"], ["G57", "override"], ["G58", "auto"]])
    );
    assert!(planned.effective_post_options.work_offset.is_none());
    let mut job: Job = serde_json::from_value(serde_json::to_value(planned.job).unwrap()).unwrap();
    job.post_options.work_offset = None;
    job.wcs = Some(chipwise_post::WorkOffset::G59);
    let replanned = plan(&part, job).unwrap();
    assert_eq!(
        offsets(&replanned),
        json!([["G59", "job"], ["G57", "override"], ["G58", "auto"]])
    );
    let post = chipwise_post::lookup("linuxcnc").unwrap();
    for setup in &replanned.programs {
        let posted = post
            .post(&setup.program, &replanned.effective_post_options)
            .unwrap();
        assert!(posted.text.contains(&format!("(Work offset = {})", setup.work_offset)));
        assert!(posted.text.lines().any(|line| line == setup.work_offset));
    }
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
        problems.iter().any(|problem| {
            matches!(problem["kind"].as_str(), Some("collision" | "fixture"))
                && problem["fix"].is_object()
        }),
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

#[test]
fn deep_user_facing_reports_gouge_in_setup_without_roughing() {
    let part = analyse_step(MM).unwrap();
    let operation_id = "4a3ba338-04d7-4c5f-b158-2058de9fa410";
    let job = serde_json::from_value(json!({
        "setups": [
            {"id":"top", "side":"top"},
            {"id":"flip", "side":"bottom", "work_offset":"G55",
             "origin":{"reference":"part", "xy":"center"}},
            {"id":"front", "side":"front", "work_offset":"G56"},
        ],
        "operations": [
            {"id": operation_id, "setup":"flip", "kind":"facing", "geometry":{"floor_z":-2.}}
        ],
    }))
    .unwrap();
    let planned = plan(&part, job).unwrap();
    let operation = planned
        .operation_outcomes
        .iter()
        .find(|op| op["id"] == operation_id)
        .unwrap();
    assert_eq!(operation["status"], "generated", "{operation}");
    assert_eq!(
        planned.plan["setups"][1]["operations"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let simulation = simulate(&planned);
    let flip = &simulation["setups"][1];
    assert_eq!(flip["setup"], "flip");
    assert_eq!(
        flip["leftover"]["status"], "compared",
        "{}",
        flip["leftover"]
    );
    assert!(
        flip["leftover"]["gouge"]["definite_cells"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(
        flip["problems"].as_array().unwrap().iter().any(|problem| {
            problem["kind"] == "gouge"
                && problem["depth_mm"].as_f64().is_some_and(|depth| depth > 1.)
                && problem["xyz"][0].as_f64().is_some_and(|x| x < 0.)
                && problem["xyz"][1].as_f64().is_some_and(|y| y < 0.)
        }),
        "expected a localized gouge in the centered setup frame"
    );
    assert!(
        planned
            .export
            .blocking_reasons
            .iter()
            .any(|reason| reason.contains("setup flip:") && reason.contains("gouging"))
    );

    let uncut = &simulation["setups"][2];
    assert_eq!(uncut["setup"], "front");
    assert_eq!(uncut["removed_material_timeline"], json!([]));
    assert_eq!(
        uncut["leftover"]["status"], "compared",
        "{}",
        uncut["leftover"]
    );
    assert_eq!(uncut["leftover"]["gouge"]["definite_cells"], 0);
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
    for (settings, expected_mode, source, command) in [
        (json!({}), "flood", "auto", Some("M8")),
        (
            json!({"machine":"compact-er11-router"}),
            "air",
            "auto",
            Some("M7"),
        ),
        (json!({"material":"acetal"}), "air", "auto", Some("M7")),
        (json!({"coolant":"off"}), "off", "job", None),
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
        let post = chipwise_post::lookup("linuxcnc").unwrap();
        let program = result.programs.first().expect("facing was generated");
        let code = post
            .post(&program.program, &result.effective_post_options)
            .unwrap();
        let activations: Vec<_> = code
            .text
            .lines()
            .filter(|line| matches!(*line, "M7" | "M8"))
            .collect();
        assert_eq!(activations, command.into_iter().collect::<Vec<_>>());
    }
}
