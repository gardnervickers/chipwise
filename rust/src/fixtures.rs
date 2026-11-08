//! Declared setup-local fixture boxes -> cutter keep-outs and an independent
//! continuous full-assembly verification scene. These are modeled solids, not a
//! reconstruction of a physical vise. Tilted boxes are deliberately refused.
use camlib::motion::WorkFrame;
use serde_json::{Value,json};
use std::collections::BTreeSet;

fn valid_id(id:&str)->bool { !id.is_empty() && id.len()<=128 && id.bytes().all(|c|c.is_ascii_alphanumeric() || matches!(c,b'-'|b'_'|b'.'|b':')) }

pub struct FixtureScene {
    pub scene: Option<Value>,
    pub avoid: Vec<Value>,
    pub top_mm: Option<f64>,
    pub ids: Vec<String>,
}

fn vector(value:&Value,label:&str)->Result<[f64;3],String> {
    let values=value.as_array().filter(|values|values.len()==3).ok_or_else(||format!("fixture {label} must have three coordinates"))?;
    let mut point=[0.;3];
    for (index,value) in values.iter().enumerate() {point[index]=value.as_f64().filter(|n|n.is_finite()&&n.abs()<=1e6).ok_or_else(||format!("fixture {label} must be finite and bounded"))?;}
    Ok(point)
}

pub fn prepare(setup:&Value)->Result<FixtureScene,String> {prepare_with_clearance(setup,0.)}

pub fn prepare_with_clearance(setup:&Value,clearance_mm:f64)->Result<FixtureScene,String> {
    if !clearance_mm.is_finite() || clearance_mm<0. {return Err("fixture planning clearance must be finite and nonnegative".into());}
    let mut bodies=vec![];let mut avoid=vec![];let mut top:Option<f64>=None;let mut ids=vec![];let mut unique=BTreeSet::new();
    let Some(fixtures)=setup.get("fixtures") else {return Ok(FixtureScene{scene:None,avoid,top_mm:None,ids});};
    let fixtures=fixtures.as_array().ok_or("setup.fixtures must be an array")?;
    if fixtures.len()>256 {return Err("at most 256 fixture solids are supported per setup".into());}
    for fixture in fixtures {
        let id=fixture["id"].as_str().filter(|id|valid_id(id)).ok_or("fixture needs a valid durable id")?;
        if !unique.insert(id.to_string()) {return Err(format!("duplicate fixture id {id}"));}
        if fixture["shape"]["kind"]!="box" {return Err(format!("fixture {id}: only explicit box solids are supported"));}
        let size=vector(&fixture["shape"]["size"],"size")?;
        if size.iter().any(|n|*n<=0.) {return Err(format!("fixture {id}: box dimensions must be positive full extents"));}
        let frame=&fixture["frame"];
        let frame=WorkFrame{origin_mm:vector(&frame["origin"],"frame.origin")?,x:vector(&frame["xAxis"],"frame.xAxis")?,y:vector(&frame["yAxis"],"frame.yAxis")?,z:vector(&frame["zAxis"],"frame.zAxis")?};
        frame.validate().map_err(|error|format!("fixture {id}: {error}"))?;
        if frame.z[0].abs()>1e-12 || frame.z[1].abs()>1e-12 || (frame.z[2].abs()-1.).abs()>1e-12 {
            return Err(format!("fixture {id}: tilted boxes require an explicit conservative envelope; only Z-aligned prisms are supported"));
        }
        let mut corners=vec![];
        for (x,y) in [(-1.,-1.),(1.,-1.),(1.,1.),(-1.,1.)] {
            let point=frame.to_design([x*size[0]/2.,y*size[1]/2.,0.]);corners.push(json!([point[0],point[1],0.]));
        }
        if frame.z[2]<0. {corners.reverse();}
        let z_min=frame.origin_mm[2]-size[2]/2.;let z_max=frame.origin_mm[2]+size[2]/2.;
        let footprint=json!({"version":1,"units":"mm","name":id,"boundary_error_mm":0.0,"source":{"fixtureId":id,"definition":fixture},
            "components":[{"outer":{"vertices":corners},"holes":[]}]});
        let role=if fixture["role"]=="protected_target" {"protected_target"}else{"fixture"};
        bodies.push(json!({"id":id,"role":role,"footprint":footprint,"z_min_mm":z_min,"z_max_mm":z_max,"z_error_mm":0.0}));
        let mut avoid_corners=vec![];
        for (x,y) in [(-1.,-1.),(1.,-1.),(1.,1.),(-1.,1.)] {
            let point=frame.to_design([x*(size[0]/2.+clearance_mm),y*(size[1]/2.+clearance_mm),0.]);avoid_corners.push(json!([point[0],point[1],0.]));
        }
        if frame.z[2]<0. {avoid_corners.reverse();}
        let mut keepout=footprint.clone();keepout["components"][0]["outer"]["vertices"]=json!(avoid_corners);
        keepout["source"]["planning_clearance_mm"]=json!(clearance_mm);
        avoid.push(json!({"region":keepout,"top_z_mm":z_max+clearance_mm}));top=Some(top.map_or(z_max,|current|current.max(z_max)));ids.push(id.to_string());
    }
    let scene=if bodies.is_empty(){None}else{Some(json!({"scene":{"version":1,"units":"mm","id":format!("fixtures-{}",setup["id"].as_str().unwrap_or("setup")),
        "revision":crate::runtime::fingerprint(&json!(fixtures)),"work_to_machine":{"origin_mm":[0.,0.,0.],"x":[1.,0.,0.],"y":[0.,1.,0.],"z":[0.,0.,1.]},"bodies":bodies,"machine":null},
        "options":{"tolerance_mm":0.00001,"spatial_resolution_mm":0.001,"max_nodes":200000,"max_boundary_tests":10000000,"max_findings":128}}))};
    Ok(FixtureScene{scene,avoid,top_mm:top,ids})
}
