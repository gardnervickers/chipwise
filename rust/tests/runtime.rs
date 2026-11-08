//! The project boundary keeps intent immutable through refusal and stale work.
use serde_json::{Value,json};
use std::{fs,path::PathBuf};
use step2cam::{runtime,post};
fn fixture(path:&str)->Value { serde_json::from_str(&fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(path)).unwrap()).unwrap() }
fn inputs()->(Value,Value,Value) { (fixture("tests/fixtures/plate.analysis.json"),fixture("tests/fixtures/plate.mesh.json"),fixture("examples/tools.example.json")) }
fn hole_plan()->Value {
    let mut plan=fixture("tests/fixtures/rust-golden/plate.plan.json");
    plan["setups"][0]["operations"].as_array_mut().unwrap().retain(|op|op["kind"]=="holes");
    for (index,op) in plan["setups"][0]["operations"].as_array_mut().unwrap().iter_mut().enumerate() { op["id"]=json!(format!("durable-hole-{index}")); }
    plan
}
#[test]
fn a_project_plan_keeps_its_ids_and_stamps_through_generation() {
    let (analysis,mesh,library)=inputs(); let plan=hole_plan();
    let job=runtime::create_job(&analysis,&mesh,&library,&json!({"plan":plan,"stamp":{"requestId":"r1","projectId":"p","projectRevision":4,"sourceHash":"sha256-source","planFingerprint":"project-fingerprint"}})).unwrap();
    let results:Vec<_>=job["tasks"].as_array().unwrap().iter().map(|task|runtime::run_task(task).unwrap()).collect();
    let out=runtime::finish_job(&job,&results).unwrap();
    assert_eq!(out["plan"],plan);
    assert_eq!(out["stamp"]["projectRevision"],4);
    assert_eq!(out["programs"][0]["operations"][0]["id"],"durable-hole-0");
    assert_eq!(out["programs"][0]["checks"]["restricted_linuxcnc_modal_readback"],"passed");
    assert_eq!(out["programs"][0]["checks"]["general_whole_program_intent"],"unavailable_python_decoder");
}
#[test]
fn refusal_preserves_all_requested_operations_and_blocks_the_unknown_stock_suffix() {
    let (analysis,mesh,mut library)=inputs();let plan=hole_plan();
    library["machine"]["max_feed_mm_min"]=json!(100.);
    let job=runtime::create_job(&analysis,&mesh,&library,&json!({"plan":plan})).unwrap();
    let results:Vec<_>=job["tasks"].as_array().unwrap().iter().map(|task|runtime::run_task(task).unwrap()).collect();
    let out=runtime::finish_job(&job,&results).unwrap();
    assert_eq!(out["plan"],plan);
    let outcomes=out["operationOutcomes"].as_array().unwrap();
    assert_eq!(outcomes.len(),plan["setups"][0]["operations"].as_array().unwrap().len());
    assert_eq!(outcomes[0]["status"],"refused"); assert_eq!(outcomes[1]["status"],"blocked");
    assert_eq!(out["export"]["eligible"],false);
}
#[test]
fn preparation_refusal_does_not_run_an_unproven_stock_suffix() {
    let (analysis,mesh,library)=inputs();let mut plan=hole_plan();
    plan["setups"][0]["operations"].as_array_mut().unwrap().insert(0,json!({"id":"missing-preparation","kind":"unsupported-strategy"}));
    let job=runtime::create_job(&analysis,&mesh,&library,&json!({"plan":plan})).unwrap();
    assert!(job["tasks"].as_array().unwrap().is_empty());
    let out=runtime::finish_job(&job,&[]).unwrap();
    assert_eq!(out["plan"],plan);
    assert_eq!(out["operationOutcomes"][0]["status"],"refused");
    assert_eq!(out["operationOutcomes"][1]["status"],"blocked");
}
#[test]
fn changed_task_inputs_are_rejected() {
    let (analysis,mesh,library)=inputs();let job=runtime::create_job(&analysis,&mesh,&library,&json!({"plan":hole_plan()})).unwrap();
    let mut task=job["tasks"][0].clone();task["machine"]["max_feed_mm_min"]=json!(100.);
    assert!(runtime::run_task(&task).unwrap_err().contains("fingerprint"));
}
#[test]
fn stale_result_is_rejected_even_if_it_was_rehashed() {
    let (analysis,mesh,library)=inputs();let job=runtime::create_job(&analysis,&mesh,&library,&json!({"plan":hole_plan()})).unwrap();
    let mut result=runtime::run_task(&job["tasks"][0]).unwrap();
    result["stamp"]["projectRevision"]=json!(999);
    result.as_object_mut().unwrap().remove("resultFingerprint");result["resultFingerprint"]=json!(runtime::fingerprint(&result));
    assert!(runtime::finish_job(&job,&[result]).unwrap_err().contains("stale"));
}
#[test]
fn detector_ids_survive_reordering() {
    let mut plan=hole_plan();for op in plan["setups"][0]["operations"].as_array_mut().unwrap() {op.as_object_mut().unwrap().remove("id");}
    runtime::identify_operations(&mut plan).unwrap();let first=plan["setups"][0]["operations"][0]["id"].clone();
    plan["setups"][0]["operations"].as_array_mut().unwrap().reverse();
    for op in plan["setups"][0]["operations"].as_array_mut().unwrap() {op.as_object_mut().unwrap().remove("id");}
    runtime::identify_operations(&mut plan).unwrap();let last=plan["setups"][0]["operations"].as_array().unwrap().len()-1;assert_eq!(plan["setups"][0]["operations"][last]["id"],first);
}
#[test]
fn machine_dialect_and_units_do_not_assume_pathpilot() {
    let (_,_,library)=inputs();let mut machine:post::Machine=serde_json::from_value(library["machine"].clone()).unwrap();
    machine.dialect="pathpilot".into();assert!(machine.validate().is_err());
    machine.dialect="linuxcnc".into();machine.output_units="inch".into();assert!(machine.validate().is_err());
}
fn browser_numbers(value:&mut Value) {
    match value {
        Value::Number(number)=>{let n=number.as_f64().unwrap();if n.fract()==0. && n.abs()<(1u64<<53) as f64 {*value=json!(n as i64);}},
        Value::Array(values)=>for value in values {browser_numbers(value)},
        Value::Object(values)=>for value in values.values_mut() {browser_numbers(value)},
        _=>{}
    }
}
#[test]
fn browser_json_numeric_roundtrip_preserves_bound_task_and_result_identity() {
    assert_eq!(runtime::fingerprint(&json!([1.,-0.0,2.5])),runtime::fingerprint(&json!([1,0,2.5])));
    let (analysis,mesh,library)=inputs();let mut job=runtime::create_job(&analysis,&mesh,&library,&json!({"plan":hole_plan()})).unwrap();
    browser_numbers(&mut job);
    let mut result=runtime::run_task(&job["tasks"][0]).unwrap();browser_numbers(&mut result);
    let out=runtime::finish_job(&job,&[result]).unwrap();assert_eq!(out["status"],"complete");
}
