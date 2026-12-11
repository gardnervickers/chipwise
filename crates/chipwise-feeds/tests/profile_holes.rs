//! Specialized profile controls retain physical geometry and legacy defaults.
use chipwise_feeds::holemaking::*;
use chipwise_feeds::*;
use serde_json::{json, Value};

fn case(id: &str) -> Value {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-feeds/holemaking.json"
    ))
    .unwrap();
    fixture["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == id)
        .unwrap()["input"]
        .clone()
}

#[test]
fn thread_force_cap_is_rechecked_by_native_geometry_and_feed_search() {
    let input = case("thread-internal");
    let profiles: ProfileSnapshot = serde_json::from_value(input["profiles"].clone()).unwrap();
    let mut options: ThreadMillOptions = serde_json::from_value(input["options"].clone()).unwrap();
    options.max_radial_passes = 16;
    let reference = calculate_thread_milling(&profiles, &options).unwrap();
    assert!(reference.valid);
    let reference_force = reference.power_kw * 60000.0 / reference.surface_speed_m_min;
    options.max_cutting_force_n = Some(reference_force * 0.35);
    let light = calculate_thread_milling(&profiles, &options).unwrap();
    assert!(light.valid, "{:?}", light.violations);
    let selected_force = light.power_kw * 60000.0 / light.surface_speed_m_min;
    assert!(selected_force <= reference_force * 0.35 * (1.0 + 1e-9));
    assert!(light.radial_passes >= reference.radial_passes);
    // Consumers receive the same mean tangential force used by the cap.
    for (cut, expected) in [(&reference, reference_force), (&light, selected_force)] {
        let wire = serde_json::to_value(cut).unwrap();
        assert!((wire["cutting_force_n"].as_f64().unwrap() - expected).abs() < 1e-10);
    }
}

#[test]
fn thread_force_cap_does_not_relax_the_chip_floor_when_impossible() {
    let input = case("thread-internal");
    let profiles: ProfileSnapshot = serde_json::from_value(input["profiles"].clone()).unwrap();
    let mut options: ThreadMillOptions = serde_json::from_value(input["options"].clone()).unwrap();
    options.max_radial_passes = 1;
    options.max_cutting_force_n = Some(1e-6);
    let out = calculate_thread_milling(&profiles, &options).unwrap();
    assert!(!out.valid);
    assert!(out.violations.contains_key("cutting_force_max"));
    assert_eq!(out.radial_passes, 1);
}

#[test]
fn thread_force_cap_requires_a_finite_positive_value() {
    let input = case("thread-internal");
    let profiles: ProfileSnapshot = serde_json::from_value(input["profiles"].clone()).unwrap();
    let mut options: ThreadMillOptions = serde_json::from_value(input["options"].clone()).unwrap();
    for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        options.max_cutting_force_n = Some(invalid);
        assert!(calculate_thread_milling(&profiles, &options).is_err());
    }
}

#[test]
fn reaming_default_fractions_retain_the_legacy_result() {
    let input = case("ream-normal");
    let machine: MachineProfile = serde_json::from_value(input["machine"].clone()).unwrap();
    let material: MaterialProfile = serde_json::from_value(input["material"].clone()).unwrap();
    let defaults: ReamingOptions = serde_json::from_value(input["options"].clone()).unwrap();
    let mut explicit = defaults.clone();
    explicit.speed_fraction = 1.0;
    explicit.feed_fraction = 0.5;
    assert_eq!(
        calculate_reaming(&machine, &material, &defaults).unwrap(),
        calculate_reaming(&machine, &material, &explicit).unwrap()
    );
}

#[test]
fn reaming_speed_control_changes_power_without_fake_torque_relief() {
    let input = case("ream-normal");
    let machine: MachineProfile = serde_json::from_value(input["machine"].clone()).unwrap();
    let material: MaterialProfile = serde_json::from_value(input["material"].clone()).unwrap();
    let high: ReamingOptions = serde_json::from_value(input["options"].clone()).unwrap();
    let mut low = high.clone();
    low.speed_fraction = 0.0;
    let high = calculate_reaming(&machine, &material, &high).unwrap();
    let low = calculate_reaming(&machine, &material, &low).unwrap();
    assert!(low.rpm < high.rpm);
    assert!(low.power_kw < high.power_kw);
    assert_eq!(low.feed_per_rev_mm, high.feed_per_rev_mm);
    assert!(low.feed_per_rev_mm >= low.feed_per_rev_range_mm.minimum);
    assert!((low.torque_nm - high.torque_nm).abs() < 1e-12);
    assert_eq!(low.stock_per_side_mm, high.stock_per_side_mm);
}

#[test]
fn reaming_fractions_refuse_out_of_range_controls() {
    let input = case("ream-normal");
    let machine: MachineProfile = serde_json::from_value(input["machine"].clone()).unwrap();
    let material: MaterialProfile = serde_json::from_value(input["material"].clone()).unwrap();
    for key in ["speed_fraction", "feed_fraction"] {
        for invalid in [-1.0, 1.1] {
            let mut values = input["options"].clone();
            values[key] = json!(invalid);
            let options: ReamingOptions = serde_json::from_value(values).unwrap();
            assert!(calculate_reaming(&machine, &material, &options).is_err());
        }
    }
}
