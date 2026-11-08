//! Declared profile limits must change actual native jobs and emitted NC.
use serde_json::{Value,json};
use std::{fs,path::PathBuf};
fn fixture(name:&str)->Value{serde_json::from_str(&fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(name)).unwrap()).unwrap()}
fn run(library:&Value)->Value{step2cam::process(&fixture("tests/fixtures/plate.analysis.json"),&fixture("tests/fixtures/plate.mesh.json"),library).unwrap()}
fn block(result:&Value,reason:&str){assert_eq!(result["export"]["eligible"],false,"{result}");assert!(result["programs"].as_array().unwrap().is_empty());assert!(result["post_error"].as_str().unwrap().contains(reason),"{}",result["post_error"]);}
fn configured()->Value{let mut library=fixture("demo/tools.json");library["machine"]["max_spindle_rpm"]=json!(4250);library["machine"]["max_feed_mm_min"]=json!(350);for tool in library["tools"].as_array_mut().unwrap(){tool["spindle_rpm"]=json!(4000);tool["feed_mm_min"]=json!(350);}library}
#[test]
fn native_4250_rpm_and_feed_caps_refuse_actual_overrides_without_clamping(){
  let mut library=fixture("demo/tools.json");library["machine"]["max_spindle_rpm"]=json!(4250);block(&run(&library),"above the machine's limit");
  let mut valid=configured();let result=run(&valid);assert_eq!(result["export"]["eligible"],true,"{}",result["post_error"]);let nc=result["programs"][0]["nc"].as_str().unwrap();assert!(nc.contains("S4000"));assert!(nc.contains("F350"));
  valid["overrides"]=json!({"top-1-facing":{"spindle_rpm":4251}});block(&run(&valid),"above the machine's limit");
  valid["overrides"]=json!({"top-1-facing":{"feed_mm_min":351}});block(&run(&valid),"above the machine's limit");
}
#[test]
fn per_setup_profile_and_work_offset_are_used_by_the_correct_program(){
  let mut library=fixture("demo/tools.json");library["plan"]=json!({"rough_from":"front"});let mut top=configured();top["work_offset"]=json!(2);library["setup_profiles"]=json!({"top":top});
  let result=run(&library);assert_eq!(result["export"]["eligible"],true,"{}",result["post_error"]);
  let programs=result["programs"].as_array().unwrap();let front=programs.iter().find(|p|p["setup"]=="front").unwrap();let top=programs.iter().find(|p|p["setup"]=="top").unwrap();
  assert!(front["nc"].as_str().unwrap().lines().any(|line|line=="G54"));assert!(top["nc"].as_str().unwrap().lines().any(|line|line=="G55"));assert!(top["nc"].as_str().unwrap().contains("S4000"));assert_eq!(top["machine"]["max_spindle_rpm"],4250);
  library["setup_profiles"]["not-a-current-setup"]=configured();block(&run(&library),"no longer exists");
}
#[test]
fn coolant_toolchange_minrpm_and_nominal_span_constraints_are_consumed(){
  for (key,value,reason) in [("flood",json!(false),"coolant mode"),("tool_changes",json!(false),"tool changes"),("min_spindle_rpm",json!(7000),"minimum running"),("travel_mm",json!([1,1,1]),"toolpath span")] {
    let mut library=fixture("demo/tools.json");library["machine"][key]=value;block(&run(&library),reason);
  }
  let mut library=fixture("demo/tools.json");library["machine"]["travel_mm"]=json!([1000,1000,1000]);assert_eq!(run(&library)["export"]["eligible"],true);
}
#[test]
fn duplicate_t_numbers_and_explicit_h_limits_refuse_without_renumbering(){
  let mut library=fixture("demo/tools.json");library["tools"][1]["number"]=library["tools"][0]["number"].clone();block(&run(&library),"T numbers");
  library=fixture("demo/tools.json");library["tools"][0]["length_register"]=json!(100);block(&run(&library),"length register");
  library["tools"][0]["length_register"]=json!(1);assert_eq!(run(&library)["export"]["eligible"],true);
}
#[test]
fn declared_cutter_geometry_and_flutes_material_reach_the_native_manifest(){
  let (analysis,mesh)=(fixture("tests/fixtures/plate.analysis.json"),fixture("tests/fixtures/plate.mesh.json"));
  let plan=step2cam::plan::plan(&analysis,Some(&mesh),&Default::default()).unwrap();let mut library=fixture("demo/tools.json");library["tools"][0]["flutes"]=json!(4);library["tools"][0]["tool_material"]=json!("hss");
  let(jobs,_)=step2cam::job::jobs(&plan,&library).unwrap();let cutter=&jobs[0].manifest["tools"].as_array().unwrap().iter().find(|tool|tool["id"]=="em12").unwrap()["cutter"];
  assert_eq!(cutter["flutes"],4);assert_eq!(cutter["material"],"hss");assert_eq!(cutter["diameter_mm"].as_f64(),Some(12.));
}
