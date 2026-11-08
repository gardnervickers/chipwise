use serde_json::{Value,json};
use std::{fs,path::PathBuf};
use step2cam::{runtime,post};
fn fixture(path:&str)->Value {serde_json::from_str(&fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(path)).unwrap()).unwrap()}
fn prepared(with_fixtures:bool)->Value {
    let analysis=fixture("tests/fixtures/plate.analysis.json");let mesh=fixture("tests/fixtures/plate.mesh.json");
    let sample=fixture("tests/fixtures/browser-cam/vise-plate.json");
    let mut plan=fixture("tests/fixtures/rust-golden/plate.plan.json");
    if with_fixtures {plan["setups"][0]["fixtures"]=sample["setup"]["fixtures"].clone();}
    runtime::create_job(&analysis,&mesh,&fixture("examples/tools.example.json"),&json!({"plan":plan})).unwrap()
}
#[test]
fn shared_vise_scene_proves_clear_move_and_refuses_deliberate_jaw_contact_with_witness() {
    let job=prepared(true);let task=&job["tasks"][0];let sample=fixture("tests/fixtures/browser-cam/vise-plate.json");
    assert_eq!(task["manifest"]["verification"]["scene"]["scene"]["bodies"].as_array().unwrap().len(),3);
    for case in sample["verificationCases"].as_array().unwrap() {
        let motion=json!({"id":1,"operation":"fixture-probe","tool":case["toolId"],"kind":"cut","curve":{"kind":"line","start":case["startTipMm"],"end":case["endTipMm"]},"feed_mm_min":100.});
        let out=runtime::verify_motion(task,&motion).unwrap();
        assert_eq!(out["report"]["status"],case["expectedFixtureStatus"],"{out}");
        if case["expectedFixtureStatus"]=="violation" {
            assert_eq!(out["status"],"refused");
            let findings=out["report"]["findings"].as_array().unwrap();
            assert!(findings.iter().any(|finding|finding["object_id"]==case["expectedFixtureId"] && !finding["witness"].is_null() && !finding["part"].is_null()),"{out}");
        }
    }
}
#[test]
fn actual_fixture_limits_change_the_generated_roughing_route_and_scene_checks_all_motions() {
    let plain=prepared(false);let vise=prepared(true);
    let plain_program=runtime::run_task(&plain["tasks"][0]).unwrap();
    let vise_program=runtime::run_task(&vise["tasks"][0]).unwrap();
    assert_eq!(plain_program["status"],"complete","{} {}",plain_program["error"],plain_program["operationOutcomes"]);
    assert_eq!(vise_program["status"],"complete","{} {}",vise_program["error"],vise_program["operationOutcomes"]);
    assert_ne!(plain_program["program"]["nc"],vise_program["program"]["nc"]);
    assert_eq!(vise_program["program"]["verification"]["fixtureBodies"],3);
    assert_eq!(vise_program["program"]["verification"]["uncertainMotions"],0);
    assert!(vise_program["program"]["verification"]["clearMotions"].as_u64().unwrap()>0);
    assert!(vise_program["operationOutcomes"].as_array().unwrap().iter().all(|op|op["coverageScope"]=="fixture_constrained_remaining_material_unverified"));
}
#[test]
fn moved_fixture_changes_task_identity_and_tilted_box_is_refused() {
    let first=prepared(true);let mut setup=first["plan"]["setups"][0].clone();
    setup["fixtures"][0]["frame"]["origin"][1]=json!(-7.);
    let moved=step2cam::fixtures::prepare(&setup).unwrap();
    assert_ne!(moved.scene.as_ref().unwrap()["scene"]["revision"],first["tasks"][0]["manifest"]["verification"]["scene"]["scene"]["revision"]);
    setup["fixtures"][0]["frame"]["xAxis"]=json!([0.,0.,-1.]);setup["fixtures"][0]["frame"]["zAxis"]=json!([1.,0.,0.]);
    assert!(step2cam::fixtures::prepare(&setup).err().unwrap().contains("tilted"));
}
#[test]
fn an_unconstrained_unsafe_manifest_is_still_rejected_by_independent_fixture_scene() {
    let job=prepared(true);let mut manifest=job["tasks"][0]["manifest"].clone();
    manifest["operations"].as_array_mut().unwrap().retain(|op|op["kind"]=="facing");
    manifest["operations"][0].as_object_mut().unwrap().remove("limits");
    // Move the nominal jaw above the facing surface. This bypasses planner
    // avoidance deliberately, proving the independently configured scene acts.
    manifest["verification"]["scene"]["scene"]["bodies"][0]["z_max_mm"]=json!(1.);
    let machine:post::Machine=serde_json::from_value(job["tasks"][0]["machine"].clone()).unwrap();
    let refusal=post::post(&manifest.to_string(),machine).err().unwrap();
    let obstruction=refusal.obstruction.unwrap();
    assert!(obstruction["report"]["findings"].as_array().unwrap().iter().any(|finding|finding["object_id"]=="vise-fixed-jaw" && !finding["witness"].is_null()),"{obstruction}");
}
#[test]
fn configured_material_gouge_refuses_the_program_instead_of_only_attaching_a_report() {
    let job=prepared(false);let mut manifest=job["tasks"][0]["manifest"].clone();
    manifest["operations"].as_array_mut().unwrap().retain(|op|op["kind"]=="facing");
    manifest["verification"]["material"]=json!([{"after_operation":null,"target":{"version":1,"units":"mm","id":"retain-surface","revision":"1",
        "machining_region":{"version":1,"units":"mm","name":"retained","boundary_error_mm":0.,"source":null,"components":[{"outer":{"vertices":[[10.,10.,0.],[20.,10.,0.],[20.,20.,0.],[10.,20.,0.]]},"holes":[]}]},"floor_z_mm":0.,"floor_error_mm":0.}}]);
    let machine:post::Machine=serde_json::from_value(job["tasks"][0]["machine"].clone()).unwrap();
    let failure=post::post(&manifest.to_string(),machine).err().unwrap();
    assert!(failure.message.contains("definite target gouging"),"{}",failure.message);
    assert_eq!(failure.obstruction.unwrap()["report"]["gouge"]["assessment"],"definite_excess");
}
#[test]
fn shared_vise_with_browser_demo_tool_selection_has_positive_clearance_and_no_uncertain_tangencies() {
    let analysis=fixture("tests/fixtures/plate.analysis.json");let mesh=fixture("tests/fixtures/plate.mesh.json");
    let mut plan=prepared(true)["plan"].clone();
    // Browser chooses em12; the reference examples choose em6. Both must prove
    // clearance against the same immutable nominal vise, with the planner's
    // positive cutter keep-out margin rather than a looser checker tolerance.
    let library=fixture("demo/tools.json");
    for setup in plan["setups"].as_array_mut().unwrap() {for op in setup["operations"].as_array_mut().unwrap(){op.as_object_mut().unwrap().remove("id");}}
    let job=runtime::create_job(&analysis,&mesh,&library,&json!({"plan":plan})).unwrap();
    let out=runtime::run_task(&job["tasks"][0]).unwrap();
    assert_eq!(out["status"],"complete","{} {}",out["error"],out["operationOutcomes"]);
    assert_eq!(out["program"]["uncertain"],0);
    assert_eq!(out["program"]["verification"]["fixtureBodies"],3);
}
