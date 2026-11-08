//! Manual strategy requests select real native paths without changing Automatic.
use serde_json::{Value,json};
use std::{fs,path::PathBuf};
fn fixture(name:&str)->Value{serde_json::from_str(&fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(name)).unwrap()).unwrap()}
fn run(overrides:Value)->Value{
    let mut library=fixture("demo/tools.json");library["overrides"]=overrides;
    let input=library.clone();let out=step2cam::process(&fixture("tests/fixtures/plate.analysis.json"),&fixture("tests/fixtures/plate.mesh.json"),&library).unwrap();
    assert_eq!(library,input,"generation must not rewrite the request");out
}
fn posted(out:&Value)->&Value{out["programs"][0]["settings"].as_array().unwrap().iter().find(|row|row["id"]=="top-2-roughing").unwrap()}
fn editable(out:&Value)->&Value{out["operationSettings"].as_array().unwrap().iter().find(|row|row["id"]=="top-2-roughing").unwrap()}
fn complete(out:&Value){assert_eq!(out["status"],"complete","{}",out["post_error"]);assert_eq!(out["export"]["eligible"],true);}
fn ids(out:&Value)->Vec<&str>{out["operationOutcomes"].as_array().unwrap().iter().map(|row|row["id"].as_str().unwrap()).collect()}
#[test]
fn automatic_and_explicit_raster_keep_existing_nc_exactly(){
    let baseline=run(json!({}));complete(&baseline);
    assert_eq!(posted(&baseline)["strategy"],"automatic");assert_eq!(posted(&baseline)["effective_strategy"],"raster");
    for strategy in ["automatic","raster"] {
        let out=run(json!({"top-2-roughing":{"strategy":strategy}}));complete(&out);
        assert_eq!(out["programs"][0]["nc"],baseline["programs"][0]["nc"]);assert_eq!(ids(&out),ids(&baseline));assert_eq!(out["plan"],baseline["plan"]);
        assert_eq!(posted(&out)["strategy"],strategy);assert_eq!(posted(&out)["effective_strategy"],"raster");
    }
}
#[test]
fn offset_dispatch_is_genuine_and_changes_actual_nc(){
    let baseline=run(json!({}));let out=run(json!({"top-2-roughing":{"strategy":"offset"}}));complete(&out);
    assert_ne!(out["programs"][0]["nc"],baseline["programs"][0]["nc"]);assert_eq!(ids(&out),ids(&baseline));
    assert_eq!(posted(&out)["strategy"],"offset");assert_eq!(posted(&out)["effective_strategy"],"offset");
    let analysis=fixture("tests/fixtures/plate.analysis.json");let mesh=fixture("tests/fixtures/plate.mesh.json");let plan=step2cam::plan::plan(&analysis,Some(&mesh),&Default::default()).unwrap();
    let mut library=fixture("demo/tools.json");library["overrides"]=json!({"top-2-roughing":{"strategy":"offset"}});
    let (jobs,_)=step2cam::job::jobs(&plan,&library).unwrap();
    let op=jobs[0].manifest["operations"].as_array().unwrap().iter().find(|op|op["id"]=="top-2-roughing").unwrap();
    let mut payload=op.clone();payload.as_object_mut().unwrap().remove("kind");
    let typed:camlib::roughing::RoughingOperation=serde_json::from_value(payload).unwrap();
    assert!(matches!(typed.clearing,camlib::roughing::RoughingClearing::Offset{..}));
}
#[test]
fn manual_pattern_preserves_numeric_overrides_and_reset_removes_only_strategy(){
    let numbers=json!({"stepover_mm":2.5,"stepdown_mm":2.5,"feed_mm_min":777,"spindle_rpm":5555});
    let mut wanted=numbers.clone();wanted["strategy"]=json!("offset");let out=run(json!({"top-2-roughing":wanted}));complete(&out);
    for (key,value) in numbers.as_object().unwrap(){assert_eq!(posted(&out)[key].as_f64(),value.as_f64(),"{key}");}
    wanted.as_object_mut().unwrap().remove("strategy");let reset=run(json!({"top-2-roughing":wanted}));complete(&reset);
    assert_eq!(posted(&reset)["strategy"],"automatic");assert_eq!(posted(&reset)["effective_strategy"],"raster");assert_eq!(posted(&reset)["feed_mm_min"].as_f64(),Some(777.));
}
#[test]
fn invalid_or_incompatible_strategy_refuses_without_fallback_and_keeps_authored_value(){
    for value in [json!("adaptive"),json!("unknown"),json!(null),json!(7),json!({"kind":"offset"})] {
        let out=run(json!({"top-2-roughing":{"strategy":value}}));
        assert_eq!(out["status"],"refused");assert_eq!(out["export"]["eligible"],false);assert!(out["programs"].as_array().unwrap().is_empty());assert!(out["post_error"].as_str().unwrap().contains("unsupported roughing strategy"));
        assert_eq!(editable(&out)["strategy"],value);assert!(editable(&out)["effective_strategy"].is_null());assert_eq!(ids(&out).len(),5);
        assert_eq!(out["strategyCapabilities"]["operations"]["roughing"]["choices"].as_array().unwrap().len(),3);
    }
    let out=run(json!({"top-1-facing":{"strategy":"raster"}}));assert_eq!(out["export"]["eligible"],false);assert!(out["post_error"].as_str().unwrap().contains("only supported for roughing"));assert!(out["programs"].as_array().unwrap().is_empty());
    let out=run(json!({"top-2-roughing":{"strategy":"offset","stepover_mm":1000}}));assert_eq!(out["export"]["eligible"],false);assert_eq!(editable(&out)["strategy"],"offset");assert!(out["programs"].as_array().unwrap().is_empty());
}
