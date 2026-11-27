use chipwise_feeds::{
    deflection_at_force, deflection_limited_engagement, dispatch_result, reach_plan,
    DeflectionAtForceRequest, EngagementPlan, EngagementRequest, ForceDeflection, ReachPlan,
    ReachRequest,
};
use serde_json::{from_value, json, to_value, Value};

#[test]
fn reach_operations_round_trip_through_json() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-feeds/evaluate_cut.json"
    ))
    .unwrap();
    let recommendation = &fixture["cases"][0]["input"]["request"];
    let input = json!({
        "tool": recommendation["tool"],
        "required_reach_mm": 16.2,
        "holder_clearance_mm": 3.0,
        "max_deflection_mm": 0.025
    });
    let request: ReachRequest = from_value(input.clone()).unwrap();
    let plan: ReachPlan = from_value(dispatch_result("reach_plan", &input).unwrap()).unwrap();
    assert_eq!(plan, reach_plan(&request).unwrap());
    assert_eq!(plan.stickout_mm, 20.0);

    let input = DeflectionAtForceRequest {
        plan,
        radial_force_n: 100.0,
    };
    let returned: ForceDeflection =
        from_value(dispatch_result("deflection_at_force", &to_value(&input).unwrap()).unwrap())
            .unwrap();
    assert_eq!(returned, deflection_at_force(&input).unwrap());

    let input = json!({
        "request": recommendation,
        "doc_mm": 3.0,
        "surface_speed_m_min": 60.0,
        "chipload_mm": 0.03,
        "max_deflection_mm": 0.001,
        "max_woc_mm": 2.0
    });
    let request: EngagementRequest = from_value(input.clone()).unwrap();
    let plan: EngagementPlan =
        from_value(dispatch_result("deflection_limited_engagement", &input).unwrap()).unwrap();
    assert_eq!(plan, deflection_limited_engagement(&request).unwrap());
    assert!(plan.deflection_mm <= request.max_deflection_mm);
}
