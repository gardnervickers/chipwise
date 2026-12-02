//! Direct native API boundary checks complement the frozen compatibility cases.
use chipwise_feeds::holemaking::*;
use chipwise_feeds::*;
use serde_json::{json, Value};

fn profiles() -> ProfileSnapshot {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-feeds/calculator.json"
    ))
    .unwrap();
    serde_json::from_value(fixture["cases"][0]["input"]["profiles"].clone()).unwrap()
}
#[test]
fn default_resolution_refuses_overflowing_scale_products() {
    let mut p = profiles();
    p.family.material_adjustments.insert(
        "aluminum".into(),
        ToolMaterialAdjustment {
            surface_speed_scale: 1e308,
            chipload_scale: 1.0,
        },
    );
    assert!(resolve_defaults(&p, &DefaultOptions::default()).is_err());
}
#[test]
fn face_defaults_refuse_invalid_explicit_bounds() {
    let mut p = profiles();
    p.tool.family = "face_mill".into();
    p.family.name = "face_mill".into();
    p.family.geometry = "face".into();
    let options = DefaultOptions {
        surface_speed: Some(Range::fixed(0.0)),
        chipload: Some(Range::fixed(0.05)),
    };
    assert!(resolve_defaults(&p, &options).is_err());
}
#[test]
fn spindle_cap_note_distinguishes_trimming_the_range_from_falling_below_it() {
    let mut p = profiles();
    p.machine.max_rpm = 36_000.0;
    p.tool.diameter_mm = 5.2;
    let source_range = Range::new(272.2, 544.4).unwrap();
    p.tool.material_overrides.insert(
        p.material.name.clone(),
        ToolMaterialOverride {
            surface_speed_m_min: Some(source_range),
            ..Default::default()
        },
    );
    let mut options = CalculationOptions {
        rpm_cap: Some(24_000.0),
        chipload: Some(Range::fixed(0.01)),
        radial_chip_thinning: Some(false),
        ..Default::default()
    };

    let within = calculate(&p, &options).unwrap();
    let surface = within.request.constraints.surface_speed_m_min;
    assert_eq!(surface.minimum, source_range.minimum);
    assert!(surface.maximum < source_range.maximum);
    assert_eq!(
        within.request.constraints.chipload_mm,
        options.chipload.unwrap()
    );
    assert_eq!(
        within.warnings.first().unwrap(),
        "Spindle maximum 24000 rpm lowers the profile's upper cutting speed bound from 544.4 to 392.1 m/min."
    );
    assert!(within
        .warnings
        .iter()
        .any(|warning| warning.contains("below the chipload range minimum")));

    options.rpm_cap = Some(12_000.0);
    let below = calculate(&p, &options).unwrap();
    let surface = below.request.constraints.surface_speed_m_min;
    assert!(surface.is_fixed());
    assert!(surface.maximum < source_range.minimum);
    assert_eq!(
        below.warnings.first().unwrap(),
        "Spindle maximum 12000 rpm limits cutting speed to 196.0 m/min, below the profile minimum of 272.2 m/min."
    );
}
#[test]
fn calculate_requires_declared_engagement_bounds() {
    assert!(serde_json::from_value::<CalculationOptions>(json!({})).is_err());
    assert!(serde_json::from_value::<DefaultOptions>(json!({})).is_ok());
}
#[test]
fn deep_hole_ratio_refuses_overflow() {
    assert!(deep_hole_derating(f64::MAX, f64::MIN_POSITIVE).is_err());
}
#[test]
fn pilot_planning_refuses_invalid_machine_without_panicking() {
    let mut machine = profiles().machine;
    machine.min_rpm = machine.max_rpm + 1.0;
    assert!(pilot_plan(&machine, 12.0, 3.0, 500.0, None, 4).is_none());
    machine.min_rpm = f64::NAN;
    assert!(pilot_plan(&machine, 12.0, 3.0, 500.0, None, 4).is_none());
}
#[test]
fn specialized_calls_refuse_nonphysical_or_overflowing_inputs() {
    let p = profiles();
    let tapping: TappingOptions =
        serde_json::from_value(json!({"nominal_diameter_mm":6.0,"pitch_mm":1.0})).unwrap();
    let mut machine = p.machine.clone();
    machine.max_feed_mm_min = 0.0;
    assert!(calculate_tapping(&machine, &p.material, &tapping).is_err());
    let mut tapping = tapping;
    tapping.nominal_diameter_mm = f64::MAX;
    tapping.tap_drill_mm = Some(5.0);
    assert!(calculate_tapping(&p.machine, &p.material, &tapping).is_err());
    let reaming: ReamingOptions =
        serde_json::from_value(json!({"reamer_diameter_mm":6.0,"pilot_diameter_mm":5.7})).unwrap();
    assert!(calculate_reaming(&machine, &p.material, &reaming).is_err());
    let thread: ThreadMillOptions = serde_json::from_value(
        json!({"major_diameter_mm":12.0,"pitch_mm":1.0,"engaged_length_mm":0.0}),
    )
    .unwrap();
    assert!(calculate_thread_milling(&p, &thread).is_err());
}
