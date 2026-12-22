//! Actual machine clearance can force a different canonical connection.
use chipwise::{Document, Engine, EngineOptions, machines};
use chipwise_cam_server::{plan_for_part, post_for_part};
use chipwise_kinematics::{MachineModel, profiles};
use serde_json::json;

const OP: &str = "40000000-0000-4000-8000-000000000001";

fn facing() -> Document {
    Document::new(
        chipwise::Part::from_step(include_bytes!("../../../cam/fixtures/coupons/small-pocket.step")).unwrap(),
        serde_json::from_value(json!({
            "schema_version":2, "machine":"travel-stop", "material":"aluminum","workholding":"none",
            "stock":{"kind":"relative","xMin":0.0,"xMax":0.0,"yMin":0.0,"yMax":0.0,"zMin":0.0,"zMax":0.5},
            "setups":[{"id":"top","work_offset":"G54",
                "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
                "origin":{"reference":"part","x":"center","y":"center","z":"partTop"}}],
            "operations":[{"id":OP,"setup":"top","kind":"facing","enabled":true,
                "orientation":{"kind":"rotary","a":0.0},"targets":{},"overrides":{"tool":"em4"}}]
        })).unwrap(),
    )
}

fn catalog(stop: Option<[f64; 3]>, size: f64) -> machines::Catalog {
    let mut model = profiles::named("xyza-table").unwrap().machine().clone();
    model.rotaries[0].winding_limit_deg = Some(270.);
    model.name = "travel-stop".into();
    let mut profile = serde_json::to_value(model).unwrap();
    profile["body_collision_exclusions"] = json!([]);
    profile["bodies"] = match stop {
        None => json!([]),
        Some(point) => json!([
            {"name":"Moving ear","mount":"Z","shape":"box","center":[300.,0.,0.],"size":[0.2,0.2,0.2]},
            {"name":"Travel stop","mount":"fixed","shape":"box","center":point,"size":[size,size,0.2]}
        ]),
    };
    machines::catalog(vec![MachineModel::from_json(&profile.to_string()).unwrap()]).unwrap()
}

const SECOND: &str = "40000000-0000-4000-8000-000000000002";

fn two_sides(next: f64) -> Document {
    let mut job = serde_json::to_value(facing().job()).unwrap();
    job["stock"] =
        json!({"kind":"relative","xMin":0., "xMax":0., "yMin":1., "yMax":1., "zMin":1., "zMax":1.});
    job["operations"][0]["orientation"]["a"] = json!(180.);
    let mut side = job["operations"][0].clone();
    side["orientation"]["a"] = json!(next);
    side["id"] = json!(SECOND);
    job["operations"].as_array_mut().unwrap().push(side);
    Document::new(
        chipwise::Part::from_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap(),
        serde_json::from_value(job).unwrap(),
    )
}

#[test]
fn cli_and_engine_report_and_replay_the_same_signed_winding() {
    let doc = two_sides(-90.);
    let part = doc.part().inner();
    let mut job = doc.job().clone();
    let mut model = profiles::named("xyza-table").unwrap().machine().clone();
    model.rotaries[0].winding_limit_deg = Some(210.);
    model.name = "travel-stop".into();
    job.machine_catalog =
        Some(machines::catalog(vec![MachineModel::from_machine(&model).unwrap()]).unwrap());
    let planned = plan_for_part(part, "cube.step", job.clone()).unwrap();
    let first = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == OP)
        .unwrap();
    assert_eq!(first.readouts["rotaryIndex"]["A"], -180.);
    assert_eq!(planned.rotary_index("top", OP).unwrap()[3], -180.);
    assert_eq!(
        planned.plan["setups"][0]["operations"][0]["readouts"]["rotaryIndex"]["A"],
        -180.
    );
    let preview = planned.axis_preview(first, first.orientation).unwrap();
    assert_eq!(preview["angles"]["A"], -180.);
    assert_eq!(preview["previousAngles"]["A"], -180.);
    // An authored direction is retained even if the chosen turn differs.
    assert_eq!(first.orientation, doc.job().operations[0].orientation);
    let result = post_for_part(part, "cube.step", job).unwrap();
    assert!(result.files[0].text.contains("G0 A-180"));
}

#[test]
fn app_and_cli_recover_a_late_arrival_refusal() {
    let original = facing();
    let mut j = serde_json::to_value(original.job()).unwrap();
    j["operations"][0]["kind"] = json!("outside_profile");
    j["operations"][0]["overrides"]["floor_z_mm"] = json!(-1.);
    j["operations"][0]["overrides"]["multiple_depths"] = json!(false);
    j["operations"][0]["params"] = json!({"floor_z_mm":{"value":-1.}});
    j["stock"] = json!({"kind":"relative","xMin":0.1,"xMax":0.1,"yMin":0.1,"yMax":0.1,"zMin":0.0,"zMax":0.1});
    let job: chipwise::Job = serde_json::from_value(j).unwrap();
    let doc = Document::new(original.part().clone(), job);
    let part = doc.part().inner();
    let mut options = EngineOptions::default();
    options.machines = catalog(None, 0.2);
    let baseline = Engine::new(options.clone())
        .plan(&doc, &Default::default())
        .unwrap();
    let start = baseline.toolpaths("top")[0].start_pose().unwrap().tip;
    // The work coordinate origin is at the top of the part. A moving
    // ear is 300 mm to the right of the 53 mm gauge tool. The fixed
    // stop crosses the machine entry above all the linker's motion.
    options.machines = catalog(Some([300. + start.x, start.y, 78.]), 0.2);
    let mut constrained = doc.job().clone();
    constrained.machine_catalog = Some(options.machines.clone());
    let engine = Engine::new(options);
    let selected = engine.plan(&doc, &Default::default()).unwrap();
    let mut cli = plan_for_part(part, "profile.step", constrained.clone()).unwrap();
    assert_ne!(
        cli.programs[0].toolpaths[0].start_pose().unwrap().tip,
        start
    );
    assert_eq!(&cli.programs[0].toolpaths[..], selected.toolpaths("top"));
    let posted = post_for_part(part, "profile.step", constrained).unwrap();
    assert_eq!(posted.files.len(), 1);
    let verified = engine.verify(&doc, &selected, &Default::default()).unwrap();
    let expected = engine
        .post(&doc, &selected, &verified, &Default::default())
        .unwrap();
    let moves = |s: &str| {
        s.lines()
            .filter(|line| line.starts_with('G'))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert!(!moves(&posted.files[0].text).is_empty());
    assert_eq!(moves(&posted.files[0].text), moves(&expected.files[0].text));

    // Deserializing paths or changing only the catalog cannot silently
    // discard the accepted route and lower again under a different setup.
    use chipwise::program::LoweredSetup;
    let saved = serde_json::to_vec(&cli).unwrap();
    let mut restored: chipwise_cam::Planned = serde_json::from_slice(&saved).unwrap();
    restored.job.machine_catalog = cli.job.machine_catalog.clone();
    assert!(LoweredSetup::build(part, &restored, &restored.programs[0], None).is_err());
    cli.job.machine_catalog = Some(catalog(None, 0.2));
    assert!(LoweredSetup::build(part, &cli, &cli.programs[0], None).is_err());

    // A broader stop cuts across every legal approach.
    let mut blocked = doc.job().clone();
    blocked.machine_catalog = Some(catalog(Some([300., 0., 78.]), 100.));
    let Err(held) = post_for_part(part, "profile.step", blocked) else {
        panic!("expected machine arrival hold")
    };
    assert!(held.contains("Travel stop"), "{held}");
}
