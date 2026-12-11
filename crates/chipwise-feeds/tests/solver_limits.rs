//! Solver behavior at machine and input boundaries, independent of the CLI.
use chipwise_feeds::{
    calculator::{builtin_material, builtin_strategy, builtin_tool_family, slowed_surface_speed},
    *,
};
use serde_json::json;
use std::f64::consts::PI;

const CUT: CutPoint = CutPoint {
    doc_mm: 2.,
    woc_mm: 1.,
    surface_speed_m_min: 70.,
    chipload_mm: 0.025,
};

// Fixed machine and tool dimensions from the mill-config test catalog.
fn request() -> RecommendationRequest {
    serde_json::from_value(json!({
        "machine": {"name":"mymill", "min_rpm":300, "max_rpm":4250, "peak_torque_rpm":3500,
            "max_feed_mm_min":6000, "spindle_power_kw":0.746, "power_scale":0.9,
            "torque_scale":0.9, "surface_speed_scale":0.9, "chipload_scale":0.9},
        "tool": {"name":"1/4 carbide", "tool_material":"carbide", "diameter_mm":6.35,
            "flutes":3, "stickout_mm":20, "flute_length_mm":19.05,
            "helix_angle_deg":45, "max_deflection_mm":0.02},
        "family": builtin_tool_family("flat_endmill").unwrap(),
        "material": builtin_material("aluminum").unwrap(),
        "strategy": builtin_strategy("adaptive_roughing").unwrap(),
        "constraints": {"doc_mm":Range::fixed(CUT.doc_mm), "woc_mm":Range::fixed(CUT.woc_mm),
            "surface_speed_m_min":Range::fixed(CUT.surface_speed_m_min),
            "chipload_mm":Range::fixed(CUT.chipload_mm), "adaptive":true}
    }))
    .unwrap()
}

#[test]
fn rejects_nonphysical_cut_coordinates_and_search_bounds() {
    for bad in [-0.025, 0., f64::NAN, f64::INFINITY] {
        for field in ["surface_speed_m_min", "chipload_mm", "woc_mm", "doc_mm"] {
            let mut r = request();
            let mut point = CUT;
            let c = &mut r.constraints;
            let (coordinate, bounds) = match field {
                "surface_speed_m_min" => {
                    (&mut point.surface_speed_m_min, &mut c.surface_speed_m_min)
                }
                "chipload_mm" => (&mut point.chipload_mm, &mut c.chipload_mm),
                "woc_mm" => (&mut point.woc_mm, &mut c.woc_mm),
                _ => (&mut point.doc_mm, &mut c.doc_mm),
            };
            *coordinate = bad;
            *bounds = Range::fixed(bad);
            let cut = evaluate_cut(&request(), &point);
            assert!(!cut.valid && cut.violations.contains_key(field));
            let err = recommend_cut(&r).unwrap_err();
            assert!(
                err.message.contains("invalid input") && err.message.contains(field),
                "{err:?}"
            );
        }
    }
}

#[test]
fn rejects_nonphysical_profile_inputs_before_computing_power() {
    let check = |r: RecommendationRequest, key: &str| {
        let cut = evaluate_cut(&r, &CUT);
        assert!(
            !cut.valid && cut.violations.contains_key(key),
            "{key}: {:?}",
            cut.violations
        );
        assert_eq!(cut.power_kw, 0.);
    };
    for bad in [-1., 90., 118., f64::NAN, f64::INFINITY] {
        let mut r = request();
        r.profiles.tool.helix_angle_deg = bad;
        check(r, "helix_angle");
    }
    // Flute count is integral, so NaN and infinity are unrepresentable.
    for bad in [-1, 0] {
        let mut r = request();
        r.profiles.tool.flutes = bad;
        check(r, "tool.flutes");
    }
    for bad in [-1., 0., f64::NAN, f64::INFINITY] {
        let mut r = request();
        r.profiles.material.unit_power_kw_per_cm3_min = bad;
        check(r, "unit_power");
        let mut r = request();
        r.profiles.tool.diameter_mm = bad;
        check(r, "tool.diameter_mm");
        let mut r = request();
        r.profiles.tool.stickout_mm = bad;
        check(r, "tool.stickout_mm");
        let mut r = request();
        r.profiles.tool.modulus_gpa = Some(bad);
        check(r, "tool.modulus_gpa");
        let mut r = request();
        r.profiles.tool.flute_length_mm = Some(bad);
        check(r, "tool.flute_length_mm");
        let mut r = request();
        r.profiles.machine.peak_torque_rpm = bad;
        check(r, "machine.peak_torque_rpm");
        let mut r = request();
        r.profiles.machine.max_feed_mm_min = bad;
        check(r, "machine.max_feed_mm_min");
        let mut r = request();
        r.profiles.machine.power_scale = bad;
        check(r, "machine.power_scale");
        let mut r = request();
        r.constraints.max_deflection_mm = Some(bad);
        check(r, "constraints.max_deflection_mm");
    }
}

#[test]
fn no_random_starts_needed_for_a_microscopic_feasible_speed_interval() {
    for ball in [false, true] {
        let mut r = request();
        r.restarts = 0;
        let t = &mut r.profiles.tool;
        t.ballnose = ball;
        if ball {
            t.family = "ball_endmill".into();
            r.profiles.family = builtin_tool_family("ball_endmill").unwrap();
        }
        let diameter = if ball {
            2. * (CUT.doc_mm * (t.diameter_mm - CUT.doc_mm)).sqrt()
        } else {
            t.diameter_mm
        };
        let m = &r.profiles.machine;
        let speed = |rpm| PI * diameter * rpm / 1000.;
        for bounds in [
            Range::new(1., speed(m.min_rpm) + 1e-6).unwrap(),
            Range::new(speed(m.max_rpm) - 1e-6, 200.).unwrap(),
        ] {
            r.constraints.surface_speed_m_min = bounds;
            let cut = recommend_cut(&r).unwrap();
            assert!(cut.valid && (m.min_rpm..=m.max_rpm).contains(&cut.rpm));
            assert!(bounds.contains(cut.surface_speed_m_min));
        }
        r.constraints.surface_speed_m_min = Range::new(200., 300.).unwrap();
        assert_eq!(recommend_cut(&r).unwrap_err().kind, "NoValidCutError");
    }
}

#[test]
fn derating_does_not_raise_maximum_removal_rate() {
    let mut r = request();
    r.profiles.machine = MachineProfile {
        name: "tormach_770".into(),
        min_rpm: 525.,
        max_rpm: 10350.,
        peak_torque_rpm: 5020.,
        max_feed_mm_min: 3429.,
        ..r.profiles.machine
    };
    r.profiles.tool = serde_json::from_value(json!({"name":"3/8 HSS","tool_material":"hss",
        "diameter_mm":9.525,"flutes":3,"stickout_mm":22.86,"flute_length_mm":19.05,"modulus_gpa":186})).unwrap();
    r.constraints.doc_mm = Range::new(2., 8.).unwrap();
    r.constraints.woc_mm = Range::new(3., 9.525).unwrap();
    r.constraints.surface_speed_m_min = Range::new(60., 182.88).unwrap();
    r.constraints.chipload_mm = Range::new(0.02, 0.05842).unwrap();
    r.constraints.adaptive = false;
    r.seed = 7;
    r.restarts = 24;
    let balanced = recommend_cut(&r).unwrap();
    let m = &mut r.profiles.machine;
    m.power_scale = 1.;
    m.torque_scale = 1.;
    m.surface_speed_scale = 1.;
    m.chipload_scale = 1.;
    let raw = recommend_cut(&r).unwrap();
    assert!(balanced.valid && raw.valid && balanced.mrr_cm3_min <= raw.mrr_cm3_min);
}

#[test]
fn ball_family_reduces_generic_aluminum_defaults() {
    let mut p = request().profiles;
    p.tool.family = "ball_endmill".into();
    p.tool.ballnose = true;
    p.tool.flutes = 2;
    p.family = builtin_tool_family("ball_endmill").unwrap();
    p.strategy = Some(builtin_strategy("standard").unwrap());
    let defaults = resolve_defaults(&p, &DefaultOptions::default()).unwrap();
    assert!(defaults["surface_speed"].final_range.maximum < 700.);
    assert!(defaults["chipload"].final_range.maximum < 0.06);
}

#[test]
fn adaptive_strategy_increases_cutting_feed_and_reduces_plunge() {
    let cut = |strategy: &str| {
        let mut r = request();
        let s: StrategyProfile = builtin_strategy(strategy).unwrap();
        r.constraints.adaptive = s.adaptive;
        r.constraints.plunge_rate_scale = s.plunge_rate_scale;
        r.profiles.strategy = Some(s);
        r.constraints.doc_mm = Range::fixed(6.);
        recommend_cut(&r).unwrap()
    };
    let standard = cut("standard");
    let adaptive = cut("adaptive_roughing");
    assert!(standard.valid && adaptive.valid);
    assert!(adaptive.feed_mm_min > standard.feed_mm_min);
    assert!(adaptive.plunge_mm_min < standard.plunge_mm_min);
}

fn pm728vt_a36() -> RecommendationRequest {
    let mut r = request();
    r.profiles.machine = MachineProfile {
        name: "pm728vt".into(),
        min_rpm: 75.,
        max_rpm: 4000.,
        peak_torque_rpm: 1000.,
        ..r.profiles.machine
    };
    r.profiles.material = builtin_material("a36_hot_rolled").unwrap();
    r
}

#[test]
fn drills_use_feed_per_revolution() {
    let mut r = pm728vt_a36();
    r.profiles.tool = serde_json::from_value(json!({"name":"6 mm drill","family":"drill",
        "tool_material":"hss","diameter_mm":6,"flutes":2,"stickout_mm":70,
        "flute_length_mm":70,"max_deflection_mm":0.08}))
    .unwrap();
    r.profiles.family = builtin_tool_family("drill").unwrap();
    r.profiles.strategy = Some(builtin_strategy("standard").unwrap());
    r.constraints.adaptive = false;
    r.constraints.doc_mm = Range::fixed(10.);
    r.constraints.woc_mm = Range::fixed(6.);
    r.constraints.surface_speed_m_min = Range::fixed(16.0221);
    r.constraints.chipload_mm = Range::fixed(0.08235);
    let cut = recommend_cut(&r).unwrap();
    assert!(cut.valid);
    assert!((cut.rpm - 850.).abs() < 0.1);
    assert!((cut.feed_mm_min - 70.).abs() < 0.1);
    assert!((cut.plunge_mm_min - 70.).abs() < 0.1);
}

#[test]
fn small_hss_in_a36_is_deflection_limited_despite_adequate_feed() {
    let mut p = pm728vt_a36().profiles;
    p.tool = serde_json::from_value(json!({"name":"1/8 HSS","tool_material":"hss",
        "diameter_mm":3.175,"flutes":2,"stickout_mm":18,"flute_length_mm":12,"max_deflection_mm":0.015})).unwrap();
    let mut options = CalculationOptions {
        doc_mm: Range::fixed(1.5),
        woc_mm: Range::fixed(0.4),
        seed: 7,
        restarts: 64,
        ..Default::default()
    };
    let outcome = calculate(&p, &options).unwrap();
    let c = &outcome.request.constraints;
    let top = evaluate_cut(
        &outcome.request,
        &CutPoint {
            surface_speed_m_min: c.surface_speed_m_min.maximum,
            chipload_mm: c.chipload_mm.maximum,
            doc_mm: 1.5,
            woc_mm: 0.4,
        },
    );
    assert!(top.feed_mm_min >= 90.);
    assert_eq!(c.max_deflection_mm, Some(4. * 0.015));
    assert!(outcome.result.is_none());
    assert!(outcome
        .best_attempt
        .unwrap()
        .violations
        .contains_key("deflection_max"));
    options.max_deflection_mm = Some(1.);
    let loose = calculate(&p, &options).unwrap().result.unwrap();
    assert!(loose.valid && loose.feed_mm_min >= 90.);
}

fn carbide_three_eighths() -> ProfileSnapshot {
    let mut p = request().profiles;
    p.tool = serde_json::from_value(json!({"name":"3/8 carbide","tool_material":"carbide",
        "diameter_mm":9.525,"flutes":3,"stickout_mm":30,"flute_length_mm":22.2,"helix_angle_deg":45})).unwrap();
    p
}

fn belt(name: &str, min_rpm: f64, max_rpm: f64, peak_torque_rpm: f64) -> SpindleRange {
    SpindleRange {
        name: name.into(),
        min_rpm,
        max_rpm,
        peak_torque_rpm,
        spindle_power_kw: None,
    }
}

#[test]
fn slowdown_extends_unreachable_catalog_speeds_to_peak_torque() {
    let mut p = carbide_three_eighths();
    let m = &mut p.machine;
    let high = Range::new(300., 600.).unwrap();
    let speed = |rpm| PI * 9.525 * rpm / 1000.;
    let slowed = slowed_surface_speed(high, &p.tool, m).unwrap();
    assert!((slowed.minimum - speed(3500.)).abs() < 1e-10);
    assert!((slowed.maximum - speed(4250.)).abs() < 1e-10);
    assert!(slowed_surface_speed(Range::new(40., 100.).unwrap(), &p.tool, m).is_none());
    m.peak_torque_rpm = 4250.;
    assert!(slowed_surface_speed(high, &p.tool, m).is_none());
    m.speed_ranges = vec![
        belt("low", 300., 1500., 600.),
        belt("high", 1000., 4250., 3500.),
    ];
    let slowed = slowed_surface_speed(high, &p.tool, m).unwrap();
    assert!((slowed.minimum - speed(600.)).abs() < 1e-10);
}

#[test]
fn failed_limited_range_retries_at_lower_speed() {
    let mut p = carbide_three_eighths();
    p.machine.power_scale *= 0.75;
    p.machine.torque_scale *= 0.75;
    let options = CalculationOptions {
        doc_mm: Range::fixed(19.05),
        woc_mm: Range::fixed(1.43),
        chipload: Some(Range::new(0.066, 0.092).unwrap()),
        restarts: 8,
        ..Default::default()
    };
    let outcome = calculate(&p, &options).unwrap();
    assert!((3500. * 0.99..4250.).contains(&outcome.result.unwrap().rpm));
    assert!(outcome
        .warnings
        .iter()
        .any(|s| s.contains("may drop to 3500 rpm")));
}

fn m6_tap(tap_drill_mm: Option<f64>) -> TappingOptions {
    TappingOptions {
        nominal_diameter_mm: 6.,
        pitch_mm: 1.,
        tap_drill_mm,
        metric_v_thread: false,
        tap_flutes: 3,
        chamfer_threads: 3.,
        rpm_cap: None,
        surface_speed: None,
        speed_fraction: 0.,
    }
}

#[test]
fn tapping_alternative_requires_both_torque_and_power() {
    use chipwise_feeds::holemaking::tapping_alternative;
    let mut machine = request().profiles.machine;
    machine.speed_ranges = vec![
        belt("high", 300., 4250., 3500.),
        belt("low", 100., 500., 300.),
    ];
    let steel = builtin_material("steel_1018").unwrap();
    let tap = calculate_tapping(&machine, &steel, &m6_tap(None)).unwrap();
    assert!(!tap.valid && tap.rpm > 500. && tap.violations.contains_key("torque_max"));
    let (name, rpm, torque) = tapping_alternative(&machine, &tap).unwrap().unwrap();
    assert_eq!(name, "low");
    assert_eq!(rpm, 500.);
    assert!((torque - 12.82).abs() < 0.005);
    machine.power_scale = 0.01;
    assert!(tapping_alternative(&machine, &tap).unwrap().is_none());
}

#[test]
fn larger_tap_drill_lowers_torque_by_area_and_chip_thickness() {
    let p = request().profiles;
    let tap = |drill| calculate_tapping(&p.machine, &p.material, &m6_tap(drill)).unwrap();
    let standard = tap(None);
    assert!(
        (standard.power_kw - standard.torque_nm * standard.rpm * 2. * PI / 60000.).abs() < 1e-12
    );
    let larger = tap(Some(5.2));
    assert!(standard.valid && larger.valid);
    assert_eq!(tap(Some(5.)).torque_nm, standard.torque_nm);
    assert!(larger.torque_nm < standard.torque_nm);
    let area_ratio = (36. - 5.2_f64.powi(2)) / (36. - 25.);
    let expected = area_ratio * 0.8_f64.powf(-0.25);
    assert!((larger.torque_nm / standard.torque_nm - expected).abs() < 1e-6);
}

#[path = "solver_limits/automatic_speed.rs"]
mod automatic_speed;

#[test]
fn holemaking_respects_a_tighter_power_derating_than_torque() {
    let mut p = request().profiles;
    p.machine.power_scale = 0.01;
    let tap = calculate_tapping(&p.machine, &p.material, &m6_tap(None)).unwrap();
    assert!(tap.power_kw > p.machine.power_scale * p.machine.spindle_power_kw);
    assert!(!tap.valid && tap.violations.contains_key("power_max"));
    // 64% of the solid-drill torque fits by power. At fixed surface speed
    // pilot power scales with diameter, giving a 6.0 to 6.4 mm window.
    let power = p.machine.power_scale * p.machine.spindle_power_kw;
    let demand = power * 30000. / (PI * 1000. * 0.64);
    let plan = holemaking::pilot_plan(&p.machine, 10., demand, 1000., None, 4).unwrap();
    assert_eq!(plan.pilot_range_mm, Some(Range::new(6., 6.4).unwrap()));
}
