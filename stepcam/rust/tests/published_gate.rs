//! Complete requested programs either post once or return a retained refusal.
use serde_json::{Value,json};
use std::{fs,path::PathBuf};
fn fixture(name:&str)->Value {serde_json::from_str(&fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(name)).unwrap()).unwrap()}
fn run(overrides:Value)->Value {
    let mut library=fixture("demo/tools.json");library["overrides"]=overrides;
    let before=library.clone();
    let result=step2cam::process(&fixture("tests/fixtures/plate.analysis.json"),&fixture("tests/fixtures/plate.mesh.json"),&library).unwrap();
    assert_eq!(library,before,"refusal must not change authored inputs");result
}
fn ids(value:&Value)->Vec<String>{value["operationOutcomes"].as_array().unwrap().iter().map(|op|op["id"].as_str().unwrap().to_string()).collect()}
fn blocked(out:&Value){assert_eq!(out["status"],"refused","{out}");assert_eq!(out["export"]["eligible"],false);assert!(out["programs"].as_array().unwrap().is_empty());assert!(out["post_error"].is_string());}
#[test]
fn native_post_refusal_keeps_every_requested_operation_and_no_partial_nc(){
    let baseline=run(json!({}));assert_eq!(baseline["status"],"complete","{}",baseline["post_error"]);assert_eq!(baseline["export"]["eligible"],true);
    let rejected=run(json!({"top-2-roughing":{"feed_mm_min":999999}}));blocked(&rejected);assert_eq!(ids(&rejected),ids(&baseline));
    assert_eq!(rejected["plan"],baseline["plan"],"a refused operation must not be removed or renumbered");
    assert!(rejected["operationOutcomes"].as_array().unwrap().iter().any(|op|op["id"]=="top-2-roughing"&&op["status"]=="refused"));
    assert_eq!(rejected["operationSettings"].as_array().unwrap().iter().find(|op|op["id"]=="top-2-roughing").unwrap()["feed_mm_min"],999999);
}
#[test]
fn rejected_explicit_values_never_turn_into_an_automatic_cut(){
    for wanted in [json!({"tool":"drill6.6"}),json!({"tool":"absent"}),json!({"feed_mm_min":-5}),json!({"feed_mm_min":0}),json!({"feed_mm_min":"NaN"}),json!({"colour":3}),json!({"radial_passes":1.5})] {
        let out=run(json!({"top-2-roughing":wanted}));blocked(&out);assert_eq!(ids(&out).len(),5);assert_eq!(out["operationSettings"][1]["id"],"top-2-roughing");
    }
}
#[test]
fn unsupported_requested_operation_blocks_the_remainder(){
    let mut library=fixture("demo/tools.json");library["tools"].as_array_mut().unwrap().retain(|tool|tool["type"]=="drill");
    let result=step2cam::process(&fixture("tests/fixtures/plate.analysis.json"),&fixture("tests/fixtures/plate.mesh.json"),&library).unwrap();
    blocked(&result);assert_eq!(ids(&result).len(),5);assert!(result["operationOutcomes"].as_array().unwrap().iter().any(|op|op["id"]=="top-1-facing"&&op["status"]=="refused"));
}
#[test]
fn stale_override_id_is_not_ignored(){blocked(&run(json!({"top-99-roughing":{"feed_mm_min":100}})));}

#[test]
fn a_later_setup_refusal_discards_previously_successful_programs(){
    let mut library=fixture("demo/tools.json");library["plan"]=json!({"rough_from":"front"});
    let (analysis,mesh)=(fixture("tests/fixtures/plate.analysis.json"),fixture("tests/fixtures/plate.mesh.json"));
    let baseline=step2cam::process(&analysis,&mesh,&library).unwrap();
    assert_eq!(baseline["status"],"complete");assert_eq!(baseline["programs"].as_array().unwrap().len(),2);
    library["overrides"]=json!({"top-1-holes":{"feed_mm_min":999999}});
    let out=step2cam::process(&analysis,&mesh,&library).unwrap();blocked(&out);assert_eq!(ids(&out),ids(&baseline));assert_eq!(out["plan"],baseline["plan"]);
}
