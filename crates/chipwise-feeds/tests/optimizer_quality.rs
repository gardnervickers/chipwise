//! Grid comparisons measure search quality independently of the physics model.
use chipwise_feeds::{
    calculate,
    calculator::{builtin_strategy, builtin_tool_family},
    evaluate_cut, recommend_cut, CalculationOptions, CutPoint, Range, RecommendationRequest,
};
use serde_json::{json, Value};
use std::f64::consts::PI;

fn range(minimum: f64, maximum: f64) -> Range {
    Range::new(minimum, maximum).unwrap()
}

fn request() -> RecommendationRequest {
    // Match the 6.35 mm carbide cutter and mill envelope in the test catalog.
    let input: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-feeds/evaluate_cut.json"
    ))
    .unwrap();
    let mut data = input["cases"][0]["input"]["request"].clone();
    data.as_object_mut().unwrap().remove("workholding_mode");
    let mut r: RecommendationRequest = serde_json::from_value(data).unwrap();
    let m = &mut r.profiles.machine;
    m.min_rpm = 300.;
    m.max_rpm = 4250.;
    m.peak_torque_rpm = 3500.;
    let tool = &mut r.profiles.tool;
    tool.stickout_mm = 20.;
    tool.flute_length_mm = Some(19.05);
    tool.helix_angle_deg = 45.;
    tool.max_deflection_mm = 0.02;
    let c = &mut r.constraints;
    c.doc_mm = range(0.2, 6.);
    c.woc_mm = range(0.2, 2.);
    c.surface_speed_m_min = range(35., 80.);
    c.chipload_mm = range(0.01, 0.06);
    c.adaptive = true;
    r.restarts = 4;
    r
}

fn grid(bounds: Range) -> impl Iterator<Item = f64> {
    let steps = if bounds.is_fixed() { 0 } else { 8 };
    (0..=steps).map(move |i| bounds.minimum + bounds.span() * f64::from(i) / 8.)
}

#[test]
fn optimizer_matches_or_beats_dense_feasible_grid() {
    for kind in [
        "adaptive",
        "feed",
        "deflection",
        "slotting",
        "facing",
        "power",
    ] {
        let mut r = request();
        let c = &mut r.constraints;
        match kind {
            "adaptive" => (),
            "feed" => r.profiles.machine.max_feed_mm_min = 250.,
            "deflection" => c.max_deflection_mm = Some(0.001),
            "slotting" => {
                c.woc_mm = Range::fixed(r.profiles.tool.diameter_mm);
                c.adaptive = false;
            }
            "facing" => {
                c.doc_mm = range(0.1, 0.5);
                c.woc_mm = range(2., 5.);
                c.adaptive = false;
            }
            "power" => {
                r.profiles.machine.spindle_power_kw = 0.08;
                r.profiles.machine.power_scale = 0.5;
            }
            _ => unreachable!(),
        }
        let c = &r.constraints;
        let mut best = 0_f64;
        for doc_mm in grid(c.doc_mm) {
            for woc_mm in grid(c.woc_mm) {
                for surface_speed_m_min in grid(c.surface_speed_m_min) {
                    for chipload_mm in grid(c.chipload_mm) {
                        let cut = evaluate_cut(
                            &r,
                            &CutPoint {
                                doc_mm,
                                woc_mm,
                                surface_speed_m_min,
                                chipload_mm,
                            },
                        );
                        if cut.valid {
                            best = best.max(cut.mrr_cm3_min);
                        }
                    }
                }
            }
        }
        assert!(best > 0., "grid has no feasible {kind} cut");
        let result = recommend_cut(&r).unwrap();
        assert!(
            result.valid && result.mrr_cm3_min >= 0.98 * best,
            "{kind} achieved {} vs grid {best}",
            result.mrr_cm3_min
        );
        if kind == "feed" {
            let feed = &result.recommendation_diagnostics.unwrap()["limits"]["feed"];
            assert_eq!(feed["near_upper_bound"], true);
            assert_eq!(feed["value"], result.feed_mm_min);
            assert_eq!(feed["upper"], 250.);
            assert_eq!(feed["unit"], "mm/min");
        }
    }
}

fn family(r: &mut RecommendationRequest, name: &str) {
    r.profiles.tool.family = name.into();
    r.profiles.tool.ballnose = name == "ball_endmill";
    r.profiles.family = builtin_tool_family(name).unwrap();
}

fn fixed(r: &mut RecommendationRequest, doc: f64, width: f64, speed: f64, chip: f64) -> CutPoint {
    let c = &mut r.constraints;
    c.adaptive = false;
    c.doc_mm = Range::fixed(doc);
    c.woc_mm = Range::fixed(width);
    c.surface_speed_m_min = Range::fixed(speed);
    c.chipload_mm = Range::fixed(chip);
    CutPoint {
        doc_mm: doc,
        woc_mm: width,
        surface_speed_m_min: speed,
        chipload_mm: chip,
    }
}

#[test]
fn ballnose_feasible_seed_in_one_rpm_window_without_random_restarts() {
    let mut r = request();
    family(&mut r, "ball_endmill");
    r.profiles.machine.min_rpm = 2000.;
    r.profiles.machine.max_rpm = 2001.;
    r.restarts = 0;
    let depth = 0.7;
    let speed = PI * 2. * (depth * (r.profiles.tool.diameter_mm - depth)).sqrt() * 2000.5 / 1000.;
    let point = fixed(&mut r, depth, 0.2, speed, 0.01);
    r.constraints.doc_mm = range(0.1, 3.);
    assert!(evaluate_cut(&r, &point).valid);
    let result = recommend_cut(&r).unwrap();
    assert!(result.valid && (result.doc_mm - depth).abs() < 0.001);
}

#[test]
fn geometry_limits_distinct_from_requested_bounds() {
    let mut r = request();
    r.restarts = 0;
    r.profiles.tool.flute_length_mm = Some(0.5);
    r.constraints.doc_mm = range(0.1, 100.);
    r.constraints.woc_mm = range(0.2, 100.);
    let result = recommend_cut(&r).unwrap();
    assert!(result.valid && result.doc_mm <= 0.5 && result.woc_mm <= r.profiles.tool.diameter_mm);
    let limits = &result.recommendation_diagnostics.unwrap()["limits"];
    assert_eq!(limits["doc_mm"]["upper"], 100.);
    assert_eq!(limits["doc_vs_flute_length"]["upper"], 0.5);
    r.constraints.doc_mm = Range::fixed(100.);
    assert!(recommend_cut(&r)
        .unwrap_err()
        .best_attempt
        .unwrap()
        .recommendation_diagnostics
        .is_none());
}

#[test]
fn fixed_cut_reports_phase_provenance_without_claiming_binding_limits() {
    let mut r = request();
    let point = fixed(&mut r, 0.2, 0.2, 40., 0.01);
    let d = recommend_cut(&r)
        .unwrap()
        .recommendation_diagnostics
        .unwrap();
    assert_eq!(d["optimized_variables"], json!([]));
    assert_eq!(d["fixed_variables"].as_array().unwrap().len(), 4);
    assert_eq!(d["search_method"], "fixed_evaluation");
    assert_eq!(d["global_optimality_proven"], false);
    assert_eq!(d["scope"], "steady_cut_only");
    assert_eq!(d["phase_feed_basis"]["plunge"], "strategy_scaled_heuristic");
    assert_eq!(d["phase_feed_basis"]["ramp"], "not_modeled");
    assert_eq!(d["limits"]["doc_mm"]["fixed"], true);
    for limit in ["doc_mm", "power"] {
        assert_eq!(d["limits"][limit]["near_upper_bound"], false);
    }
    assert!(evaluate_cut(&r, &point)
        .recommendation_diagnostics
        .is_none());
    family(&mut r, "drill");
    r.profiles.tool.diameter_mm = 6.;
    r.profiles.tool.flutes = 2;
    fixed(&mut r, 1., 6., 40., 0.01);
    let drill = recommend_cut(&r).unwrap();
    assert_eq!(
        drill.recommendation_diagnostics.unwrap()["phase_feed_basis"]["plunge"],
        "drill_feed_per_revolution"
    );
    assert_eq!(drill.feed_diagnostics.unwrap().feed_per_tooth_mm, None);
}

fn workholding_request() -> RecommendationRequest {
    let mut r = request();
    r.restarts = 0;
    r.constraints.doc_mm = range(0.05, 6.);
    r.constraints.woc_mm = range(0.05, 2.);
    r.constraints.chipload_mm = range(0.02, 0.06);
    r
}

#[test]
fn workholding_caps_load_without_relaxing_floors_or_raising_motion() {
    let mut r = workholding_request();
    let normal = recommend_cut(&r).unwrap();
    r.workholding_mode = "normal".into();
    assert_eq!(normal, recommend_cut(&r).unwrap());
    assert_eq!(
        normal.workholding_diagnostics,
        Some(json!({"mode":"normal","applied":false}))
    );
    assert!(!normal.constraint_utilization.contains_key("cutting_force"));
    assert!(normal.recommendation_diagnostics.unwrap()["limits"]
        .get("cutting_force")
        .is_none());
    let mut previous = (normal.cutting_force_n, normal.mrr_cm3_min);
    for (mode, fraction) in [("gentle", 0.60), ("very_gentle", 0.35)] {
        r.workholding_mode = mode.into();
        let result = recommend_cut(&r).unwrap();
        assert!(result.valid);
        assert!(result.cutting_force_n <= normal.cutting_force_n * fraction);
        assert!(result.deflection_mm <= normal.deflection_mm * fraction);
        assert!(result.rpm <= normal.rpm && result.feed_mm_min <= normal.feed_mm_min);
        assert!(result.chipload_mm >= r.constraints.chipload_mm.minimum);
        assert!(result.surface_speed_m_min >= r.constraints.surface_speed_m_min.minimum);
        assert!(result.mrr_cm3_min > 0.);
        assert!(result.cutting_force_n < previous.0 && result.mrr_cm3_min < previous.1);
        previous = (result.cutting_force_n, result.mrr_cm3_min);
        let d = result.workholding_diagnostics.as_ref().unwrap();
        assert_eq!(d["force_budget_fraction"], fraction);
        assert!(d["force_ratio"].as_f64().unwrap() <= fraction);
        assert!(d["deflection_ratio"].as_f64().unwrap() <= fraction);
        assert_eq!(d["mrr_ratio"], result.mrr_cm3_min / normal.mrr_cm3_min);
        assert_eq!(d["baseline"]["doc_mm"], normal.doc_mm);
        assert_eq!(d["workholding_capacity_verified"], false);
        assert_eq!(d["scope"], "steady_milling_only");
        assert_eq!(
            result.recommendation_diagnostics.as_ref().unwrap()["limits"]["cutting_force"]["upper"],
            d["max_cutting_force_n"]
        );
        let encoded = serde_json::to_value(&result).unwrap();
        assert_eq!(
            serde_json::from_value::<chipwise_feeds::CutResult>(encoded).unwrap(),
            result
        );
    }
}

#[test]
fn workholding_rejects_locked_cuts_and_unsupported_geometry() {
    let mut r = workholding_request();
    fixed(&mut r, 1., 0.5, 40., 0.02);
    assert!(recommend_cut(&r).unwrap().valid);
    r.workholding_mode = "gentle".into();
    assert!(recommend_cut(&r)
        .unwrap_err()
        .message
        .contains("allow a smaller DOC/WOC"));
    for name in ["drill", "spot_drill", "ball_endmill", "chamfer_mill"] {
        family(&mut r, name);
        assert!(recommend_cut(&r)
            .unwrap_err()
            .message
            .contains("modeled milling only"));
    }
}

#[test]
fn workholding_force_cap_and_invalid_requests() {
    let mut r = workholding_request();
    let point = CutPoint {
        doc_mm: 1.,
        woc_mm: 0.5,
        surface_speed_m_min: 40.,
        chipload_mm: 0.02,
    };
    let force = evaluate_cut(&r, &point).cutting_force_n;
    r.constraints.max_cutting_force_n = Some(force / 2.);
    let cut = evaluate_cut(&r, &point);
    assert!(!cut.valid && cut.violations.contains_key("cutting_force_max"));
    assert_eq!(cut.constraint_utilization["cutting_force"], 2.);
    for cap in [0., -1., f64::NAN, f64::INFINITY] {
        r.constraints.max_cutting_force_n = Some(cap);
        assert!(recommend_cut(&r)
            .unwrap_err()
            .message
            .contains("max_cutting_force_n"));
    }
    let mut data = serde_json::to_value(&r).unwrap();
    data["constraints"]["max_cutting_force_n"] = json!(true);
    assert!(serde_json::from_value::<RecommendationRequest>(data).is_err());
    r.constraints.max_cutting_force_n = None;
    r.workholding_mode = "quiet".into();
    assert!(recommend_cut(&r)
        .unwrap_err()
        .message
        .contains("workholding_mode"));
}

#[test]
fn high_level_calculator_preserves_workholding_mode() {
    let mut r = workholding_request();
    r.profiles.strategy = builtin_strategy("adaptive_roughing");
    let options = CalculationOptions {
        doc_mm: r.constraints.doc_mm,
        woc_mm: r.constraints.woc_mm,
        surface_speed: Some(r.constraints.surface_speed_m_min),
        chipload: Some(r.constraints.chipload_mm),
        restarts: 0,
        workholding_mode: "gentle".into(),
        ..Default::default()
    };
    let outcome = calculate(&r.profiles, &options).unwrap();
    let result = outcome.result.unwrap();
    assert!(result.valid);
    assert_eq!(result.workholding_diagnostics.unwrap()["mode"], "gentle");
    assert_eq!(outcome.request.workholding_mode, "gentle");
}
