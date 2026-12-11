use chipwise_feeds::{
    calculate_tapping, calibration::*, dispatch_result, evaluate_cut, CutPoint,
    RecommendationRequest, TappingOptions,
};
use serde_json::{json, Value};
use std::f64::consts::PI;

fn fixture() -> (RecommendationRequest, CutPoint) {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-feeds/evaluate_cut.json"
    ))
    .unwrap();
    let input = &cases["cases"][0]["input"];
    (
        serde_json::from_value(input["request"].clone()).unwrap(),
        serde_json::from_value(input["point"].clone()).unwrap(),
    )
}

fn near(value: f64, expected: f64) {
    assert!(
        (value - expected).abs() <= 1e-10 * expected.abs().max(1.0),
        "got {value}, expected {expected}"
    );
}

#[test]
fn calibration_targets_only_the_named_material_in_milling_and_tapping() {
    let (mut req, point) = fixture();
    let tap: TappingOptions =
        serde_json::from_value(json!({"nominal_diameter_mm":6,"pitch_mm":1})).unwrap();
    let base = evaluate_cut(&req, &point);
    let tapping = calculate_tapping(&req.profiles.machine, &req.profiles.material, &tap).unwrap();
    req.profiles.machine.energy_factors = vec![("aluminum".into(), 1.3)];
    let calibrated = evaluate_cut(&req, &point);
    near(calibrated.power_kw, 1.3 * base.power_kw);
    near(calibrated.torque_nm, 1.3 * base.torque_nm);
    near(calibrated.cutting_force_n, 1.3 * base.cutting_force_n);
    near(calibrated.deflection_mm, 1.3 * base.deflection_mm);
    let calibrated_tap =
        calculate_tapping(&req.profiles.machine, &req.profiles.material, &tap).unwrap();
    near(calibrated_tap.torque_nm, 1.3 * tapping.torque_nm);
    req.profiles.machine.energy_factors = vec![("steel_1018".into(), 1.3)];
    near(evaluate_cut(&req, &point).power_kw, base.power_kw);
}

#[test]
fn calibration_holder_compliance_adds_displacement_without_stress() {
    let (mut req, point) = fixture();
    let base = evaluate_cut(&req, &point);
    req.profiles.machine.holder_compliance_um_per_n = 0.5;
    let held = evaluate_cut(&req, &point);
    near(
        held.deflection_mm,
        base.deflection_mm + base.peak_cutting_force_n * 0.0005,
    );
    near(held.bending_stress_mpa, base.bending_stress_mpa);
}

fn power(chips: &[f64]) -> PowerInput {
    let mut profiles = fixture().0.profiles;
    profiles.machine.energy_factors = vec![("aluminum".into(), 2.0)];
    profiles.material.unit_power_kw_per_cm3_min = 0.015;
    profiles.material.chip_thickness_exponent = 0.25;
    profiles.tool.helix_angle_deg = 14.0;
    let woc_mm = profiles.tool.diameter_mm;
    let cuts = chips
        .iter()
        .map(|&chip| {
            // Full slot h_mean = 2 fz / pi. Synthetic sharp-tool measurements
            // are independent of the evaluator and its wear allowance.
            let feed = chip * PI / 2.0 * 4000.0 * profiles.tool.flutes as f64;
            let mrr = feed * woc_mm * 6.0 / 1000.0;
            let energy = 0.015 * (0.1 / chip).powf(0.25).max(1.0);
            (feed, 180.0 + 1000.0 * energy * mrr * 1.16 / 0.8)
        })
        .collect();
    PowerInput {
        machine: profiles.machine,
        material: profiles.material,
        tool: profiles.tool,
        rpm: 4000.0,
        doc_mm: 6.0,
        woc_mm,
        idle_w: 180.0,
        cuts,
        efficiency: 0.8,
    }
}

#[test]
fn calibration_exponent_respects_the_reference_plateau() {
    for chips in [[0.03, 0.05, 0.08], [0.05, 0.1, 0.2]] {
        let fit = calibrate_power(power(&chips)).unwrap();
        near(fit.measured_exponent.unwrap(), 0.25);
        near(fit.energy_factor, 1.16);
        for (r, chip) in fit.readings.iter().zip(chips) {
            near(r.chip_mm, chip);
            near(r.ratio, 1.16);
        }
    }
    for chips in [[0.1, 0.15, 0.2], [0.01, 0.05, 0.1]] {
        assert!(calibrate_power(power(&chips))
            .unwrap()
            .measured_exponent
            .is_none());
    }
}

#[test]
fn calibration_refuses_readings_at_or_below_idle() {
    for watts in [170.0, 180.0] {
        let mut input = power(&[0.05]);
        input.cuts[0].1 = watts;
        assert!(calibrate_power(input)
            .err()
            .unwrap()
            .message
            .contains("not above idle"));
    }
}

#[test]
fn calibration_recovers_holder_residual_against_uniform_beam() {
    // Uniform fluted beam, 8 mm effective section. Tip compliance L³/(3 EI).
    let tool = json!({"name":"test", "tool_material":"carbide", "diameter_mm":10.0,
                      "flutes":3, "stickout_mm":25.0, "modulus_gpa":500.0});
    let beam = 25.0_f64.powi(3) / (3.0 * 500000.0 * PI * 8.0_f64.powi(4) / 64.0);
    let holder = 0.21e-3;
    let readings = [49.0, 98.0].map(|f| (f, f * (beam + holder), f * holder));
    let response = dispatch_result(
        "calibrate_deflection",
        &json!({"tool":tool, "readings":readings}),
    )
    .unwrap();
    near(
        response["holder_compliance_um_per_n"].as_f64().unwrap(),
        0.21,
    );
    near(response["tool_ratio"].as_f64().unwrap(), 1.0);
    let stiff = dispatch_result(
        "calibrate_deflection",
        &json!({"tool":tool, "readings":[[50.0, 25.0*beam, null]]}),
    )
    .unwrap();
    assert_eq!(stiff["holder_compliance_um_per_n"], 0.0);
    assert!(stiff["tool_ratio"].is_null());
}
