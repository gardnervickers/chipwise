use chipwise_feeds::*;
use serde_json::{json, Value};

fn request_value() -> Value {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-feeds/evaluate_cut.json"
    ))
    .unwrap();
    fixture["cases"][0]["input"]["request"].clone()
}
fn request() -> RecommendationRequest {
    serde_json::from_value(request_value()).unwrap()
}
fn point() -> CutPoint {
    CutPoint {
        surface_speed_m_min: 60.0,
        chipload_mm: 0.03,
        woc_mm: 1.0,
        doc_mm: 3.0,
    }
}

#[test]
fn raw_snapshot_rejects_bad_calibration_and_range_values() {
    let mutations = [
        ("energy_factors", json!([["aluminum", -1.0]])),
        ("energy_factors", json!({"aluminum": -1.0})),
        ("holder_compliance_um_per_n", json!(-0.1)),
        ("max_thrust_n", json!(0)),
        ("max_accel_mm_s2", json!(-1)),
        (
            "speed_ranges",
            json!([{"name":"bad","min_rpm":500,"max_rpm":400,"peak_torque_rpm":400}]),
        ),
        (
            "speed_ranges",
            json!([{"name":"bad","min_rpm":100,"max_rpm":1000,"peak_torque_rpm":400,"spindle_power_kw":-1}]),
        ),
    ];
    for (key, value) in mutations {
        let mut input = request_value();
        input["machine"][key] = value;
        let request: RecommendationRequest = serde_json::from_value(input).unwrap();
        let cut = evaluate_cut(&request, &point());
        assert!(!cut.valid, "bad machine.{key} was accepted");
        assert!(!cut.violations.is_empty());
        assert!(recommend_cut(&request).is_err());
    }
}
#[test]
fn nonfinite_calibration_from_native_callers_is_refused() {
    let mut input = request();
    input.profiles.machine.holder_compliance_um_per_n = f64::NAN;
    assert!(!evaluate_cut(&input, &point()).valid);
    input.profiles.machine.holder_compliance_um_per_n = 0.0;
    input.profiles.machine.energy_factors = vec![("aluminum".into(), f64::INFINITY)];
    assert!(!evaluate_cut(&input, &point()).valid);
}
#[test]
fn finite_inputs_that_overflow_the_model_are_refused() {
    let mut input = request();
    input.constraints.surface_speed_m_min = Range::fixed(1e308);
    let cut = evaluate_cut(
        &input,
        &CutPoint {
            surface_speed_m_min: 1e308,
            ..point()
        },
    );
    assert!(!cut.valid);
    assert!(cut.violations.contains_key("numeric_range"));
    assert_eq!(cut.power_kw, 0.0);
    assert!(serde_json::to_value(cut).is_ok());
}
#[test]
fn profile_snapshot_is_explicit_and_not_modified_by_search() {
    let mut input = request();
    input.profiles.provenance.insert(
        "chipload_mm".into(),
        ValueProvenance {
            origin: ValueOrigin::User,
            basis: "explicit cutting data".into(),
            source: None,
            unit: Some("mm/tooth".into()),
        },
    );
    let before = input.clone();
    let _ = recommend_cut(&input);
    assert_eq!(input, before);
    let mut incomplete = request_value();
    incomplete.as_object_mut().unwrap().remove("family");
    assert!(serde_json::from_value::<RecommendationRequest>(incomplete).is_err());
}
#[test]
fn unknown_or_mismatched_family_is_refused() {
    let mut input = request();
    input.profiles.family.geometry = "unknown".into();
    assert!(!evaluate_cut(&input, &point()).valid);
    input.profiles.family.geometry = "flat".into();
    input.profiles.family.name = "foreign".into();
    assert!(!evaluate_cut(&input, &point()).valid);
}
#[test]
fn calculation_requires_explicit_engagement_bounds_in_json() {
    assert!(serde_json::from_value::<CalculationOptions>(json!({})).is_err());
    assert!(serde_json::from_value::<CalculationOptions>(
        json!({"doc_mm":{"minimum":1,"maximum":1}})
    )
    .is_err());
}
#[test]
fn default_resolution_refuses_invalid_profile_ranges_and_adjustments() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-feeds/calculator.json"
    ))
    .unwrap();
    let profiles: ProfileSnapshot =
        serde_json::from_value(fixture["cases"][0]["input"]["profiles"].clone()).unwrap();
    let mut bad = profiles.clone();
    bad.family.material_adjustments.insert(
        "aluminum".into(),
        ToolMaterialAdjustment {
            surface_speed_scale: -1.0,
            chipload_scale: 1.0,
        },
    );
    assert!(resolve_defaults(&bad, &DefaultOptions::default()).is_err());
    let mut bad = profiles.clone();
    bad.tool.material_overrides.insert(
        "aluminum".into(),
        ToolMaterialOverride {
            surface_speed_m_min: None,
            chipload_mm: Some(Range {
                minimum: 0.1,
                maximum: 0.01,
            }),
        },
    );
    assert!(resolve_defaults(&bad, &DefaultOptions::default()).is_err());
    let mut bad = profiles;
    bad.material
        .tooling
        .values_mut()
        .next()
        .unwrap()
        .chipload_ratio
        .minimum = -0.1;
    assert!(resolve_defaults(&bad, &DefaultOptions::default()).is_err());
}
#[test]
fn reversed_ranges_are_refused_at_json_boundary() {
    assert!(serde_json::from_value::<Range>(json!({"minimum":2,"maximum":1})).is_err());
}
#[test]
fn finite_scales_that_overflow_resolved_defaults_are_refused() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-feeds/calculator.json"
    ))
    .unwrap();
    let mut profiles: ProfileSnapshot =
        serde_json::from_value(fixture["cases"][0]["input"]["profiles"].clone()).unwrap();
    profiles.strategy.as_mut().unwrap().surface_speed_scale = 1e308;
    assert!(resolve_defaults(&profiles, &DefaultOptions::default()).is_err());
}
#[test]
fn json_dispatch_refuses_unknown_methods_and_malformed_payloads() {
    let unknown = dispatch("unregistered", &json!({}));
    assert_eq!(unknown["ok"], false);
    assert_eq!(unknown["error"]["type"], "UnsupportedOperation");
    let malformed = dispatch("calculate", &json!({"profiles":null,"options":{}}));
    assert_eq!(malformed["ok"], false);
    assert_eq!(malformed["error"]["type"], "ValueError");
}
#[test]
fn standalone_drill_table_refuses_malformed_tool_dimensions() {
    let mut tool = request().profiles.tool;
    tool.family = "drill".into();
    tool.diameter_mm = 0.0;
    assert!(generic_drill_feed(&tool, "aluminum").is_err());
    tool.diameter_mm = 6.0;
    tool.flutes = 0;
    assert!(generic_drill_feed(&tool, "aluminum").is_err());
    tool.flutes = 2;
    tool.diameter_mm = f64::MIN_POSITIVE * f64::EPSILON;
    assert!(generic_drill_feed(&tool, "aluminum").is_err());
}
#[test]
fn user_tool_and_automatic_provenance_survives_calculation() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-feeds/calculator.json"
    ))
    .unwrap();
    let mut profiles: ProfileSnapshot =
        serde_json::from_value(fixture["cases"][0]["input"]["profiles"].clone()).unwrap();
    for (key, origin) in [
        ("surface_speed_m_min", ValueOrigin::User),
        ("diameter_mm", ValueOrigin::Tool),
        ("chipload_mm", ValueOrigin::Automatic),
    ] {
        profiles.provenance.insert(
            key.into(),
            ValueProvenance {
                origin,
                basis: "declared test basis".into(),
                source: Some("fixture".into()),
                unit: None,
            },
        );
    }
    let outcome = calculate(
        &profiles,
        &CalculationOptions {
            doc_mm: Range::fixed(0.2),
            woc_mm: Range::fixed(0.2),
            surface_speed: Some(Range::fixed(40.0)),
            chipload: Some(Range::fixed(0.01)),
            ..CalculationOptions::default()
        },
    )
    .unwrap();
    assert_eq!(outcome.request.profiles.provenance, profiles.provenance);
    assert_eq!(
        outcome.request.constraints.surface_speed_m_min,
        Range::fixed(40.0)
    );
    assert_eq!(outcome.request.constraints.chipload_mm, Range::fixed(0.01));
}
