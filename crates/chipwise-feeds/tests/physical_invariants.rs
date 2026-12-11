//! Known geometric limits and command invariants, independent of frozen expected outputs.
use chipwise_feeds::{
    evaluate_cut, recommend_cut, CutPoint, Range, RecommendationRequest, SpindleRange,
};
use serde_json::Value;
use std::f64::consts::PI;

fn fixture(name: &str, doc: f64, woc: f64, chip: f64) -> (RecommendationRequest, CutPoint) {
    let fixtures: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-feeds/evaluate_cut.json"
    ))
    .unwrap();
    let case = fixtures["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == name)
        .unwrap();
    let mut request: RecommendationRequest =
        serde_json::from_value(case["input"]["request"].clone()).unwrap();
    request.profiles.tool.diameter_mm = 10.;
    let constraints = &mut request.constraints;
    constraints.doc_mm = Range::fixed(doc);
    constraints.woc_mm = Range::fixed(woc);
    constraints.chipload_mm = Range::fixed(chip);
    constraints.surface_speed_m_min = Range::fixed(10. * PI);
    constraints.deflection_policy = "report".into();
    (
        request,
        CutPoint {
            doc_mm: doc,
            woc_mm: woc,
            chipload_mm: chip,
            surface_speed_m_min: 10. * PI,
        },
    )
}

#[test]
fn chip_floor_never_changes_ball_contact_or_load() {
    let (mut request, point) = fixture("geometry-ball_endmill", 1., 0.6, 0.05);
    for compensate in [false, true] {
        request.constraints.radial_chip_thinning = Some(compensate);
        request.constraints.enforce_min_chip_thickness = false;
        let free = evaluate_cut(&request, &point);
        request.constraints.enforce_min_chip_thickness = true;
        let limited = evaluate_cut(&request, &point);
        assert_eq!(free.feed_mm_min, limited.feed_mm_min);
        assert_eq!(free.rpm, limited.rpm);
        assert_eq!(free.feed_diagnostics, limited.feed_diagnostics);
        assert_eq!(free.power_kw, limited.power_kw);
        assert_eq!(free.peak_cutting_force_n, limited.peak_cutting_force_n);
        assert_eq!(free.deflection_mm, limited.deflection_mm);
        // At depth 1 on R5 the contact radius is 3. sin(acos(1 - 0.6/3)) = 0.6.
        let chip = free
            .feed_diagnostics
            .unwrap()
            .max_chip_thickness_mm
            .unwrap();
        assert!((chip - if compensate { 0.05 } else { 0.03 }).abs() < 1e-12);
        assert_eq!(
            limited.violations.contains_key("max_chip_thickness_min"),
            !compensate
        );
    }
}

#[test]
fn parallel_ball_passes_at_full_diameter_leave_a_radius_cusp() {
    let (mut request, point) = fixture("geometry-ball_endmill", 5., 10., 0.1);
    request.constraints.max_cusp_height_mm = Some(0.01);
    let cut = evaluate_cut(&request, &point);
    assert!(cut.violations.contains_key("cusp_max"));
    assert_eq!(cut.surface_diagnostics.unwrap()["max_cusp_height_mm"], 5.);
}

#[test]
fn bullnose_scallop_starts_where_the_flat_lands_stop_overlapping() {
    let (mut request, mut point) = fixture("geometry-bullnose_endmill", 2., 8., 0.03);
    request.profiles.tool.corner_radius_mm = Some(1.);
    request.constraints.max_cusp_height_mm = Some(0.01);
    let flat = evaluate_cut(&request, &point);
    assert_eq!(
        flat.surface_diagnostics.unwrap()["stepover_scallop_height_mm"],
        0.
    );
    point.woc_mm = 9.2;
    request.constraints.woc_mm = Range::fixed(9.2);
    let cut = evaluate_cut(&request, &point);
    assert!(cut.violations.contains_key("cusp_max"));
    let cusp = cut.surface_diagnostics.unwrap()["max_cusp_height_mm"]
        .as_f64()
        .unwrap();
    assert!((cusp - 0.2).abs() < 1e-12);
}

#[test]
fn adding_a_high_torque_range_cannot_remove_a_feasible_cut() {
    let (mut request, _) = fixture("flat-baseline", 4., 10., 0.35);
    let belt = |name: &str, power, base| SpindleRange {
        name: name.into(),
        min_rpm: 500.,
        max_rpm: 3000.,
        peak_torque_rpm: base,
        spindle_power_kw: Some(power),
    };
    let machine = &mut request.profiles.machine;
    machine.power_scale = 0.6;
    machine.torque_scale = 1.;
    machine.speed_ranges = vec![belt("B", 1.6, 2000.)];
    let reference = recommend_cut(&request).unwrap();
    // At 1000 rpm B is torque limited to 0.8 kW, A is power limited to 0.6.
    assert!(reference.power_kw > 0.6 && reference.power_kw < 0.8);
    request
        .profiles
        .machine
        .speed_ranges
        .insert(0, belt("A", 1., 1000.));
    let cut = recommend_cut(&request).unwrap();
    assert_eq!(cut.spindle_range.as_deref(), Some("B"));
    assert_eq!(
        cut.recommendation_diagnostics.unwrap()["limits"]["power"]["upper"],
        0.96
    );
}

#[test]
fn very_small_compensated_contact_preserves_mean_and_peak_chip() {
    let (mut request, point) = fixture("flat-baseline", 1., 1e-11, 0.03);
    request.constraints.radial_chip_thinning = Some(true);
    let cut = evaluate_cut(&request, &point);
    let expected = 2.0 * (point.woc_mm / 10.0).sqrt().asin();
    assert!((cut.tool_engagement_angle_deg.to_radians() / expected - 1.0).abs() < 1e-12);
    let diagnostics = cut.feed_diagnostics.unwrap();
    // In the thin limit sin(theta) is linear across the engaged tooth.
    assert!((diagnostics.max_chip_thickness_mm.unwrap() - 0.03).abs() < 1e-12);
    assert!((diagnostics.mean_chip_thickness_mm.unwrap() - 0.015).abs() < 1e-12);
}
