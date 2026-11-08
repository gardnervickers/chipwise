use serde_json::{Value,json};
use std::{fs,path::PathBuf};
fn fixture(path:&str)->Value {serde_json::from_str(&fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(path)).unwrap()).unwrap()}
fn inputs()->(Value,Value) {
    let cases=fixture("tests/fixtures/rust-feeds/evaluate_cut.json");
    let request=cases["cases"].as_array().unwrap().iter().find(|case|case["id"]=="flat-baseline").unwrap()["input"]["request"].clone();
    let mut library=fixture("examples/tools.example.json");
    library["tools"][0]["diameter"]=request["tool"]["diameter_mm"].clone();library["tools"][0]["stickout"]=request["tool"]["stickout_mm"].clone();
    library["tools"][0]["flute_length"]=request["tool"]["flute_length_mm"].clone();library["tools"][0]["stepdown_mm"]=json!(3.);library["tools"][0]["stepover_mm"]=json!(1.);
    let mut plan=fixture("tests/fixtures/rust-golden/plate.plan.json");
    plan["setups"][0]["operations"].as_array_mut().unwrap().retain(|op|op["kind"]=="roughing");
    plan["setups"][0]["operations"][0]["id"]=json!("rough-with-feeds");plan["setups"][0]["operations"][0]["toolId"]=json!("em6");
    plan["setups"][0]["operations"][0]["feeds"]=request;(plan,library)
}
#[test]
fn roughing_models_actual_nested_raster_engagement_without_reconstructing_fixed_auto_inputs() {
    let (plan,library)=inputs();let (jobs,notes)=step2cam::job::jobs(&plan,&library).unwrap();
    assert_eq!(jobs.len(),1,"{notes:?}");
    assert_eq!(jobs[0].manifest["operations"][0]["clearing"]["stepover_mm"],1.);
    assert_eq!(jobs[0].cutting_data[0]["diagnostics"]["result"]["woc_mm"],1.);
    assert_eq!(jobs[0].cutting_data[0]["diagnostics"]["result"]["surface_speed_m_min"],60.);
    let mut unsafe_plan=plan.clone();unsafe_plan["setups"][0]["operations"][0]["feeds"]["engagement_mm"]=json!(0.1);
    let (jobs,notes)=step2cam::job::jobs(&unsafe_plan,&library).unwrap();
    assert!(jobs.is_empty());assert!(notes.join(";").contains("actual generated stepover"));
}
#[test]
fn explicit_rpm_override_retains_original_tool_life_reference() {
    let (mut plan,library)=inputs();let op=&mut plan["setups"][0]["operations"][0];
    op["feeds"]["constraints"]["surface_speed_m_min"]["maximum"]=json!(120.);
    op["feeds"]["constraints"]["min_relative_tool_life"]=json!(0.8);
    op["spindle_rpm"]=json!(4000.);op["feed_mm_min"]=json!(4000.*3.*0.03);
    let (jobs,notes)=step2cam::job::jobs(&plan,&library).unwrap();
    assert!(jobs.is_empty());let notes=notes.join(";");assert!(notes.contains("tool_life"),"{notes}");
}
#[test]
fn mismatched_cutter_model_and_malformed_mesh_are_refused_without_panicking() {
    let (mut plan,library)=inputs();plan["setups"][0]["operations"][0]["feeds"]["family"]["geometry"]=json!("ball");
    let (jobs,notes)=step2cam::job::jobs(&plan,&library).unwrap();assert!(jobs.is_empty());assert!(notes.join(";").contains("flat end mill"));
    let (mut plan,library)=inputs();plan["setups"][0]["operations"][0]["indices"][0]=json!(u64::MAX);
    assert!(step2cam::job::jobs(&plan,&library).err().unwrap().contains("in-range"));
}

#[test]
fn an_explicit_oversize_drill_or_endmill_cannot_bypass_hole_fit_checks() {
    let analysis=fixture("tests/fixtures/plate.analysis.json");let mesh=fixture("tests/fixtures/plate.mesh.json");let library=fixture("examples/tools.example.json");
    let mut plan=fixture("tests/fixtures/rust-golden/plate.plan.json");
    plan["setups"][0]["operations"].as_array_mut().unwrap().retain(|op|op["kind"]=="holes"&&op["diameter"]==4.2);
    assert_eq!(plan["setups"][0]["operations"].as_array().unwrap().len(),1);
    plan["setups"][0]["operations"][0]["id"]=json!("corrected-four-point-two-hole");
    for selected in ["drill6.6","em6","drill4.2","em3"] {
        let mut requested=plan.clone();requested["setups"][0]["operations"][0]["toolId"]=json!(selected);
        let job=step2cam::runtime::create_job(&analysis,&mesh,&library,&json!({"plan":requested})).unwrap();
        let results:Vec<_>=job["tasks"].as_array().unwrap().iter().map(|task|step2cam::runtime::run_task(task).unwrap()).collect();
        let out=step2cam::runtime::finish_job(&job,&results).unwrap();
        if ["drill6.6","em6"].contains(&selected) {
            assert_eq!(out["operationOutcomes"][0]["status"],"refused","{selected}: {out}");assert_eq!(out["export"]["eligible"],false);assert!(out["programs"].as_array().unwrap().is_empty());
        } else {
            assert_eq!(out["operationOutcomes"][0]["status"],"generated","{selected}: {}",out["operationOutcomes"]);
            assert_eq!(out["programs"][0]["operations"][0]["id"],"corrected-four-point-two-hole");
            assert_eq!(job["tasks"][0]["manifest"]["operations"][0]["tool"],selected);
        }
    }
}
