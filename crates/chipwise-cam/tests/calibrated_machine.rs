//! Isolate the one-shot external machine catalog in its own test binary.
use chipwise_cam::{cutting::machine_profile, install_machines};
use chipwise_feeds::{CutPoint, RecommendationRequest, evaluate_cut};
use chipwise_kinematics::MachineModel;
use chipwise_tools::Machine;
use serde_json::Value;

#[test]
fn yaml_energy_map_reaches_the_native_cut_once() {
    let machine = Machine::from_yaml(
        "name: calibration-coupon
axes: [X, Y, Z]
min_rpm: 100
max_rpm: 10000
peak_torque_rpm: 2000
max_feed_mm_min: 6000
spindle_power_kw: 2
energy_factors:
  steel_1018: 0.9
  aluminum: 1.2",
    )
    .unwrap();
    install_machines(vec![MachineModel::from_machine(&machine).unwrap()]).unwrap();
    let profile = machine_profile("calibration-coupon").unwrap();
    assert_eq!(profile.energy_factor("brass"), 1.0);
    assert_eq!(profile.energy_factor("steel_1018"), 0.9);

    let fixtures: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-feeds/evaluate_cut.json"
    ))
    .unwrap();
    let input = &fixtures["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == "flat-baseline")
        .unwrap()["input"];
    let mut request: RecommendationRequest =
        serde_json::from_value(input["request"].clone()).unwrap();
    let point: CutPoint = serde_json::from_value(input["point"].clone()).unwrap();
    request.profiles.machine = profile;
    let calibrated = evaluate_cut(&request, &point);
    request.profiles.machine.energy_factors.clear();
    let base = evaluate_cut(&request, &point);
    assert!(base.valid && calibrated.valid);
    assert!((calibrated.power_kw / base.power_kw - 1.2).abs() < 1e-12);
}
