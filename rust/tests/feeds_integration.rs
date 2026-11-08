use camlib::motion::{Curve,Motion,MoveKind};
use serde_json::{Value,json};
use std::{fs,path::PathBuf};
use step2cam::{post::PostObserver,runtime};

fn read(path:&str)->Value {serde_json::from_str(&fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(path)).unwrap()).unwrap()}

/// Bind the same explicit asset fields as the browser's pure snapshot binder;
/// this helper performs no feeds physics, search, or path conversion.
fn inputs()->(Value,Value,Value,Value) {
    let sample=read("tests/fixtures/browser-cam/feeds-vise-plate.json");
    assert_eq!(sample["baseSample"],"vise-plate.json");
    let base=read("tests/fixtures/browser-cam/vise-plate.json");
    let profiles=read("tests/fixtures/browser-cam/feeds-vise-profiles.json");
    let mut library=profiles["library"].clone();library["fixture_clearance_mm"]=base["fixture_clearance_mm"].clone();
    let mut plan=read("tests/fixtures/rust-golden/plate.plan.json");
    for setup in plan["setups"].as_array_mut().unwrap() {
        assert_eq!(runtime::fingerprint(&setup["stock"]),runtime::fingerprint(&base["setup"]["stock"]));
        setup["fixtures"]=base["setup"]["fixtures"].clone();
        for (index,op) in setup["operations"].as_array_mut().unwrap().iter_mut().enumerate() {
            op["id"]=json!(format!("sample-op-{index}"));
            let rule=sample["operationRules"].as_array().unwrap().iter().find(|rule|rule["kind"]==op["kind"] && (rule.get("diameter").is_none() || rule["diameter"].as_f64()==op["diameter"].as_f64())).unwrap();
            if rule["enabled"]==false {op["enabled"]=json!(false);continue;}
            bind(op,&profiles,rule["toolId"].as_str().unwrap(),rule["strategy"].as_str().unwrap());
        }
        setup["operations"].as_array_mut().unwrap().retain(|op|op["enabled"]!=false);
    }
    (read("tests/fixtures/plate.analysis.json"),read("tests/fixtures/plate.mesh.json"),plan,library)
}
fn bind(op:&mut Value,profiles:&Value,tool:&str,strategy:&str) {
    let frozen=&profiles["tools"][tool];
    op["toolId"]=json!(tool);
    op["feeds"]=json!({"input_reference":"peripheral","profiles":{"machine":profiles["machine"],"material":profiles["material"],"family":profiles["families"][frozen["tool"]["family"].as_str().unwrap()],"strategy":profiles["strategies"][strategy],"tool":frozen["tool"],"provenance":frozen["provenance"]},"options":frozen["options"],"profile_binding":{"id":profiles["id"],"toolId":tool,"strategy":strategy,"illustrative":true}});
    if tool.starts_with("em") && op["kind"]=="holes" {op["feeds"]["path_feed_reference"]=json!("peripheral_contour_xy");}
}
fn job(plan:&Value,library:&Value)->Value {
    runtime::create_job(&read("tests/fixtures/plate.analysis.json"),&read("tests/fixtures/plate.mesh.json"),library,&json!({"plan":plan})).unwrap()
}
#[derive(Default)]
struct Capture(Vec<Motion>);
impl PostObserver for Capture {fn motion(&mut self,m:&Motion,_:Option<camlib::verification::Status>)->Result<(),String>{self.0.push(m.clone());Ok(())}}
fn complete(job:&Value,capture:&mut Capture)->Value {
    assert_eq!(job["tasks"].as_array().unwrap().len(),1,"{}",job["operationOutcomes"]);
    let result=runtime::run_task_observed(&job["tasks"][0],Some(capture)).unwrap();
    assert_eq!(result["status"],"complete","{} {}",result["error"],result["operationOutcomes"]);
    assert_eq!(result["program"]["uncertain"],0);
    assert_eq!(result["program"]["verification"]["fixtureBodies"],3);
    result
}
fn nc_number_present(nc:&str,letter:char,value:f64)->bool {
    nc.split_whitespace().filter_map(|word|word.strip_prefix(letter)).filter_map(|word|word.parse::<f64>().ok()).any(|posted|(posted-value).abs()<=0.000500001)
}

#[test]
fn canonical_vise_sample_uses_operation_specific_rust_recommendations_in_actual_nc() {
    let (_,_,plan,library)=inputs();let prepared=job(&plan,&library);let mut capture=Capture::default();let result=complete(&prepared,&mut capture);
    let rows=result["cuttingData"].as_array().unwrap();assert_eq!(rows.len(),4);
    let nc=result["program"]["nc"].as_str().unwrap();
    assert!(nc.split_whitespace().filter_map(|word|word.strip_prefix('F')).filter_map(|word|word.parse::<f64>().ok()).all(|feed|feed>1.),"a static compatibility seed leaked into profile NC");
    for row in rows {
        assert_eq!(row["diagnostics"]["source"],"chipwise-feeds");assert_eq!(row["diagnostics"]["result"]["valid"],true);
        assert_eq!(row["diagnostics"]["profileBinding"]["id"],"portable-feeds-vise-v1");assert_eq!(row["diagnostics"]["profileBinding"]["toolId"],row["toolId"]);
        assert_eq!(row["diagnostics"]["request"]["machine"]["name"],"illustrative-portable-0746kw");
        assert!(row["diagnostics"]["request"]["provenance"]["machine"]["basis"].as_str().unwrap().contains("illustrative"));
        assert!(row["feed_mm_min"].as_f64().unwrap()>1.);assert!(row["spindle_rpm"].as_f64().unwrap()>100.);
        assert!(nc_number_present(nc,'S',row["spindle_rpm"].as_f64().unwrap()));
        assert!(nc_number_present(nc,'F',row["feed_mm_min"].as_f64().unwrap()));
    }
    let operations=prepared["tasks"][0]["manifest"]["operations"].as_array().unwrap();
    assert!(!operations.iter().any(|op|op["kind"]=="roughing")); // explicitly outside this bounded sample
    let facing_data=&rows[0];assert_eq!(facing_data["diagnostics"]["result"]["doc_mm"],1.); // only one mm is actually removed
    assert_eq!(facing_data["diagnostics"]["result"]["woc_mm"],6.); // first row is not limited to nominal stepover
    assert_eq!(facing_data["diagnostics"]["engagementBasis"],"maximum_axial_layer_and_full_width_lateral_proxy");
    for op in operations.iter().filter(|op|op["kind"]=="drilling") {
        let row=rows.iter().find(|row|row["operationId"]==op["id"]).unwrap();
        let deepest=capture.0.iter().filter(|motion|motion.operation==op["id"].as_str().unwrap()).map(|motion|motion.curve.end()[2]).fold(0.,f64::min);
        let modeled=row["diagnostics"]["result"]["doc_mm"].as_f64().unwrap();
        assert!((modeled+deepest).abs()<1e-8,"modeled tip depth {modeled}, actual {deepest}");
    }
    if let Ok(path)=std::env::var("CHIPWISE_FEEDS_EVIDENCE") {
        fs::write(path,serde_json::to_vec_pretty(&json!({"sample":"feeds-vise-plate.json","profile":"feeds-vise-profiles.json","task":prepared["tasks"][0],"result":result,"acceptance":"native implementation evidence only; illustrative inputs; no physical machine acceptance"})).unwrap()).unwrap();
    }
    let merged=runtime::finish_job(&prepared,&[result]).unwrap();assert_eq!(merged["export"]["eligible"],true);
}

#[test]
fn actual_bore_arcs_and_helixes_apply_one_equal_time_conversion_and_post_the_result() {
    // This tests kinematics only, independently of unavailable automatic bore
    // load selection. The explicit peripheral input is not called a feasible cut.
    let (_,_,mut plan,mut library)=inputs();plan["setups"][0]["operations"].as_array_mut().unwrap().retain(|op|op["diameter"]==8.);
    let op=&mut plan["setups"][0]["operations"][0];op["toolId"]=json!("em6");op.as_object_mut().unwrap().remove("feeds");let op_id=op["id"].clone();
    library["cutting_data_mode"]=json!("static_library");
    let tool=library["tools"].as_array_mut().unwrap().iter_mut().find(|tool|tool["id"]=="em6").unwrap();tool["feed_mm_min"]=json!(500.);tool["plunge_mm_min"]=json!(100.);tool["spindle_rpm"]=json!(3000.);
    let prepared=job(&plan,&library);let task=&prepared["tasks"][0];let mut capture=Capture::default();
    let data=json!([{"operationId":op_id,"motionFeedPolicy":{"reference":"peripheral_contour_xy","geometry":"internal_bore","cutterDiameterMm":6.,"maxAxialFeedMmMin":100.}}]);
    let program=step2cam::post::post_observed_with_cutting(&task["manifest"].to_string(),serde_json::from_value(task["machine"].clone()).unwrap(),&data,Some(&mut capture)).unwrap();
    let result=json!({"program":{"nc":program.nc,"motionFeedAdjustments":program.motion_feed_adjustments}});
    let input=500.;let plunge=100.;
    let nc=result["program"]["nc"].as_str().unwrap();let(mut arcs,mut helices)=(0,0);
    for motion in &capture.0 {
        match &motion.curve {
            Curve::Arc{start,center,..}|Curve::Helix{start,center,..}=>{
                let radius=(start[0]-center[0]).hypot(start[1]-center[1]);
                let (pitch,helical)=match &motion.curve {Curve::Helix{start,end,sweep_rad,..}=>((end[2]-start[2])*std::f64::consts::TAU/sweep_rad.abs(),true),_ =>(0.,false)};
                // Independent equal-orbit-time formula: source contour XY circumference
                // divided by input feed; output uses centerline 3D orbit length.
                let expected=input*((2.*std::f64::consts::PI*radius).hypot(pitch))/(std::f64::consts::PI*(2.*radius+6.));
                assert!((motion.feed_mm_min.unwrap()-expected).abs()<1e-9);
                assert!(nc_number_present(nc,'F',expected));
                if helical {helices+=1;}else{arcs+=1;}
            },
            Curve::Line{..} if motion.kind==MoveKind::Plunge=>assert_eq!(motion.feed_mm_min,Some(plunge)),
            Curve::Line{..} if matches!(motion.kind,MoveKind::Cut|MoveKind::Link)=>assert_eq!(motion.feed_mm_min,Some(input)),
            _=>{},
        }
    }
    assert!(arcs>0&&helices>0);assert!(!result["program"]["motionFeedAdjustments"][0]["examples"].as_array().unwrap().is_empty());
    let posted_curved:Vec<f64>=nc.lines().filter(|line|matches!(line.split_whitespace().next(),Some("G2"|"G3"))).map(|line|line.split_whitespace().find_map(|word|word.strip_prefix('F').and_then(|value|value.parse().ok())).unwrap()).collect();
    let source_curved:Vec<f64>=capture.0.iter().filter(|motion|matches!(motion.curve,Curve::Arc{..}|Curve::Helix{..})).map(|motion|motion.feed_mm_min.unwrap()).collect();
    assert_eq!(posted_curved.len(),source_curved.len());
    for (posted,source) in posted_curved.iter().zip(source_curved) {assert!((posted-source).abs()<=0.000500001);}
    // The independent frozen path oracle includes the nonzero-pitch case.
    for case in read("tests/fixtures/rust-feeds/path_feed.json")["cases"].as_array().unwrap().iter().filter(|case|["planar-internal-contour","helix-internal-contour_xy--3"].contains(&case["id"].as_str().unwrap())) {
        let mut motion:Motion=serde_json::from_value(json!({"id":1,"operation":"oracle","tool":"em6","kind":if case["kind"]=="planar_circular_feed"{"cut"}else{"lead"},"curve":{"kind":if case["kind"]=="planar_circular_feed"{"arc"}else{"helix"},"start":[2.,0.,0.],"end":[2.,0.,if case["kind"]=="planar_circular_feed"{0.}else{-3.}],"center":[0.,0.,0.],"plane":"xy","sweep_rad":-std::f64::consts::TAU},"feed_mm_min":500.})).unwrap();
        let policy=step2cam::motion_feed::Policy{reference:"peripheral_contour_xy".into(),geometry:"internal_bore".into(),cutter_diameter_mm:6.,max_axial_feed_mm_min:100.};
        step2cam::motion_feed::apply(&policy,&mut motion,6.,600.).unwrap();
        let expected=case["expected"]["result"].get("tool_center_3d_feed_mm_min").unwrap_or(&case["expected"]["result"]["tool_center_feed_mm_min"]).as_f64().unwrap();
        assert!((motion.feed_mm_min.unwrap()-expected).abs()<1e-9);
    }
}

#[test]
fn override_reset_tool_change_and_missing_profile_are_explicit_at_the_native_boundary() {
    let (_,_,mut plan,library)=inputs();plan["setups"][0]["operations"].as_array_mut().unwrap().retain(|op|op["kind"]=="facing");
    let baseline=complete(&job(&plan,&library),&mut Capture::default());let original=baseline["cuttingData"][0].clone();
    let auto=original["automaticRecommendation"]["feed_mm_min"].as_f64().unwrap();
    plan["setups"][0]["operations"][0]["feed_mm_min"]=json!(auto*0.9);plan["setups"][0]["operations"][0]["fieldOrigins"]=json!({"feed_mm_min":"user"});
    let changed=complete(&job(&plan,&library),&mut Capture::default());
    assert_eq!(changed["cuttingData"][0]["diagnostics"]["origins"]["feedMmMin"],"user");assert_eq!(changed["cuttingData"][0]["feed_mm_min"],auto*0.9);
    assert!(nc_number_present(changed["program"]["nc"].as_str().unwrap(),'F',auto*0.9));
    plan["setups"][0]["operations"][0].as_object_mut().unwrap().remove("feed_mm_min");
    let reset=complete(&job(&plan,&library),&mut Capture::default());assert_eq!(reset["program"]["nc"],baseline["program"]["nc"]);
    bind(&mut plan["setups"][0]["operations"][0],&read("tests/fixtures/browser-cam/feeds-vise-profiles.json"),"em3","facing");
    let smaller=complete(&job(&plan,&library),&mut Capture::default());assert_eq!(smaller["cuttingData"][0]["toolId"],"em3");
    assert_eq!(smaller["cuttingData"][0]["diagnostics"]["request"]["tool"]["diameter_mm"],3.);
    assert_eq!(smaller["cuttingData"][0]["diagnostics"]["result"]["woc_mm"],3.);
    assert_ne!(smaller["cuttingData"][0]["diagnostics"]["request"],original["diagnostics"]["request"]);
    assert_ne!(smaller["program"]["nc"],baseline["program"]["nc"]);assert!(smaller["program"]["nc"].as_str().unwrap().contains("T2\n"));
    plan["setups"][0]["operations"][0]["feeds"]["profiles"]["tool"]["diameter_mm"]=json!(6.);
    let refused=job(&plan,&library);assert!(refused["tasks"].as_array().unwrap().is_empty());assert!(refused["operationOutcomes"][0]["reason"].as_str().unwrap().contains("geometry differs"));
    plan["setups"][0]["operations"][0].as_object_mut().unwrap().remove("feeds");
    let missing=job(&plan,&library);assert!(missing["tasks"].as_array().unwrap().is_empty());assert!(missing["operationOutcomes"][0]["reason"].as_str().unwrap().contains("missing inputs cannot fall back"));
}

#[test]
fn automatic_bore_reports_model_scope_refusal_while_manual_centerline_feeds_remain_usable() {
    let (_,_,mut plan,mut library)=inputs();plan["setups"][0]["operations"].as_array_mut().unwrap().retain(|op|op["diameter"]==8.);
    bind(&mut plan["setups"][0]["operations"][0],&read("tests/fixtures/browser-cam/feeds-vise-profiles.json"),"em6","standard");
    let refused=job(&plan,&library);assert!(refused["tasks"].as_array().unwrap().is_empty());assert!(refused["operationOutcomes"][0]["reason"].as_str().unwrap().contains("steady peripheral model does not establish virgin helical-entry loads"));
    plan["setups"][0]["operations"][0].as_object_mut().unwrap().remove("feeds");library["cutting_data_mode"]=json!("static_library");
    let manual=complete(&job(&plan,&library),&mut Capture::default());assert!(manual["program"]["motionFeedAdjustments"].as_array().unwrap().is_empty());
}

#[test]
fn unsupported_curved_phases_or_plane_and_converted_feed_caps_refuse_without_clamping() {
    let policy=step2cam::motion_feed::Policy{reference:"peripheral_contour_xy".into(),geometry:"internal_bore".into(),cutter_diameter_mm:6.,max_axial_feed_mm_min:10.};
    let motion:Motion=serde_json::from_value(json!({"id":1,"operation":"probe","tool":"em6","kind":"lead","curve":{"kind":"helix","start":[2.,0.,0.],"end":[2.,0.,-3.],"center":[0.,0.,0.],"plane":"xy","sweep_rad":-std::f64::consts::TAU},"feed_mm_min":500.})).unwrap();
    let mut capped=motion.clone();assert!(step2cam::motion_feed::apply(&policy,&mut capped,6.,600.).unwrap_err().contains("axial-feed limit"));assert_eq!(capped.feed_mm_min,Some(500.));
    let mut wrong_phase=motion.clone();wrong_phase.kind=MoveKind::Retract;assert!(step2cam::motion_feed::apply(&policy,&mut wrong_phase,6.,600.).unwrap_err().contains("unsupported curved phase"));
    let mut wrong_plane=motion;if let Curve::Helix{plane,..}=&mut wrong_plane.curve {*plane=camlib::motion::Plane::Xz;}
    assert!(step2cam::motion_feed::apply(&policy,&mut wrong_plane,6.,600.).unwrap_err().contains("unsupported curved phase or plane"));
}

#[test]
fn a_changed_frozen_machine_envelope_changes_the_recommendation_and_posted_spindle() {
    let (_,_,mut plan,mut library)=inputs();plan["setups"][0]["operations"].as_array_mut().unwrap().retain(|op|op["kind"]=="facing");
    let baseline=job(&plan,&library);
    library["machine"]["max_spindle_rpm"]=json!(2500.);
    plan["setups"][0]["operations"][0]["feeds"]["profiles"]["machine"]["max_rpm"]=json!(2500.);
    let capped=job(&plan,&library);assert_ne!(baseline["tasks"][0]["taskFingerprint"],capped["tasks"][0]["taskFingerprint"]);
    let result=complete(&capped,&mut Capture::default());
    assert!((result["cuttingData"][0]["spindle_rpm"].as_f64().unwrap()-2500.).abs()<1e-8);
    assert!(nc_number_present(result["program"]["nc"].as_str().unwrap(),'S',2500.));
}
