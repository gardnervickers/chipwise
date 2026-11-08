//! Explicit, opt-in feed-reference conversion at the actual source-motion boundary.
//! Static library feeds retain their historical tool-center mm/min meaning.
use camlib::motion::{Curve, Motion, MoveKind, Plane};
use chipwise_feeds::path_feed::{
    HelicalFeedInput, HelicalFeedReference, PlanarFeedInput, PlanarFeedReference, Side,
    helical_circular_feed, planar_circular_feed,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
pub struct Policy {
    pub reference: String,
    pub geometry: String,
    pub cutter_diameter_mm: f64,
    pub max_axial_feed_mm_min: f64,
}

pub type Policies = BTreeMap<String, Policy>;

pub fn policies(cutting_data:&Value)->Result<Policies,String> {
    let mut result=Policies::new();
    if !cutting_data.is_null() && !cutting_data.is_array() {return Err("cutting data must be an array of operation records".into());}
    for row in cutting_data.as_array().into_iter().flatten() {
        if let Some(raw)=row.get("motionFeedPolicy").filter(|value|!value.is_null()) {
            let id=row["operationId"].as_str().filter(|id|!id.is_empty()).ok_or("motion feed policy needs an operation ID")?;
            let policy:Policy=serde_json::from_value(raw.clone()).map_err(|error|format!("motion feed policy: {error}"))?;
            if policy.reference!="peripheral_contour_xy" || policy.geometry!="internal_bore" {
                return Err("unsupported motion feed reference or geometry".into());
            }
            if !policy.cutter_diameter_mm.is_finite() || policy.cutter_diameter_mm<=0. || !policy.max_axial_feed_mm_min.is_finite() || policy.max_axial_feed_mm_min<=0. {
                return Err("motion feed policy dimensions and axial limit must be finite and positive".into());
            }
            if result.insert(id.to_string(),policy).is_some(){return Err("duplicate operation motion feed policy".into());}
        }
    }
    Ok(result)
}

/// Convert only the curved cutting phases of the supported bore generator.
/// Entry/plunge/link/retract and straight radial cuts keep their own linear or
/// tool-center feed semantics. The caller records this motion in the same
/// authoritative stream that is checked and posted.
pub fn apply(policy:&Policy,motion:&mut Motion,actual_cutter_diameter_mm:f64,max_feed_mm_min:f64)->Result<Option<Value>,String> {
    if policy.reference!="peripheral_contour_xy" || policy.geometry!="internal_bore" {return Err("unsupported motion feed reference or geometry".into());}
    if !policy.cutter_diameter_mm.is_finite() || policy.cutter_diameter_mm<=0. || !policy.max_axial_feed_mm_min.is_finite() || policy.max_axial_feed_mm_min<=0. {return Err("motion feed policy dimensions and axial limit must be finite and positive".into());}
    if (policy.cutter_diameter_mm-actual_cutter_diameter_mm).abs()>1e-9 {return Err("motion feed policy cutter differs from the selected assembly".into());}
    let (start,end,center,sweep,helical)=match (&motion.curve,motion.kind) {
        (Curve::Arc{start,end,center,plane:Plane::Xy,sweep_rad},MoveKind::Cut)=>(*start,*end,*center,*sweep_rad,false),
        (Curve::Helix{start,end,center,plane:Plane::Xy,sweep_rad},MoveKind::Lead)=>(*start,*end,*center,*sweep_rad,true),
        (Curve::Arc{..}|Curve::Helix{..},_)=>return Err("profiled bore contains an unsupported curved phase or plane".into()),
        _=>return Ok(None),
    };
    let radius=(start[0]-center[0]).hypot(start[1]-center[1]);
    let end_radius=(end[0]-center[0]).hypot(end[1]-center[1]);
    if !radius.is_finite() || radius<=1e-9 || (radius-end_radius).abs()>1e-7 || !sweep.is_finite() || sweep.abs()<=1e-9 {
        return Err("profiled bore requires a finite constant positive centerline radius and sweep".into());
    }
    let input=motion.feed_mm_min.ok_or("profiled bore cutting motion has no feed")?;
    let contour_diameter=2.*radius+actual_cutter_diameter_mm;
    let pitch=(end[2]-start[2])*std::f64::consts::TAU/sweep.abs();
    let (feed,details)=if helical {
        let result=helical_circular_feed(&HelicalFeedInput{feed_mm_min:input,input_reference:HelicalFeedReference::ContourXy,contour_diameter_mm:contour_diameter,cutter_diameter_mm:actual_cutter_diameter_mm,side:Side::Internal,axial_pitch_mm_per_orbit:pitch,max_feed_mm_min,max_axial_feed_mm_min:Some(policy.max_axial_feed_mm_min)}).map_err(|error|error.to_string())?;
        if !result.within_feed_limit || result.within_axial_feed_limit==Some(false) {return Err("converted bore helical feed exceeds the machine or modeled axial-feed limit".into());}
        (result.tool_center_3d_feed_mm_min,serde_json::to_value(result).map_err(|error|error.to_string())?)
    }else {
        let result=planar_circular_feed(&PlanarFeedInput{feed_mm_min:input,input_reference:PlanarFeedReference::Contour,contour_diameter_mm:contour_diameter,cutter_diameter_mm:actual_cutter_diameter_mm,side:Side::Internal,max_feed_mm_min}).map_err(|error|error.to_string())?;
        if !result.within_feed_limit {return Err("converted bore circular feed exceeds the machine feed limit".into());}
        (result.tool_center_feed_mm_min,serde_json::to_value(result).map_err(|error|error.to_string())?)
    };
    motion.feed_mm_min=Some(feed);
    Ok(Some(json!({"sourceMotionId":motion.id.to_string(),"phase":if helical{"helical_lead"}else{"circular_cut"},"owner":"chipwise-post","inputReference":"peripheral_contour_xy","outputReference":"tool_center_3d","inputFeedMmMin":input,"programmedFeedMmMin":feed,"centerRadiusMm":radius,"axialPitchMmPerOrbit":pitch,"conversion":details})))
}
