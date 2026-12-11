//! Closed-form checks of the steady-cut model and the limits applied to it.
//! All inputs are local to this test or come from the bundled Rust catalog.
use chipwise_feeds::{
    calculator::{builtin_material, builtin_strategy, builtin_tool_family},
    engine::RESULTANT_FORCE_FACTOR,
    holemaking::{circular_engagement_deg, deep_hole_derating, pilot_plan},
    *,
};
use serde_json::json;
use std::f64::consts::PI;

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-10 * expected.abs().max(1.),
        "{actual} != {expected}"
    );
}

fn profiles(family: &str, strategy: &str) -> ProfileSnapshot {
    let drill = family.ends_with("drill");
    ProfileSnapshot {
        machine: serde_json::from_value(json!({
            "name":"bench", "min_rpm":75, "max_rpm":4000, "peak_torque_rpm":1000,
            "max_feed_mm_min":6000, "spindle_power_kw":0.746, "power_scale":0.9,
            "torque_scale":0.9, "surface_speed_scale":0.9, "chipload_scale":0.9
        }))
        .unwrap(),
        tool: serde_json::from_value(json!({
            "name":"test", "family":family, "tool_material":"carbide", "diameter_mm":6.35,
            "flutes":if drill {2} else {3}, "stickout_mm":if drill {60} else {25},
            "flute_length_mm":if drill {50} else {19}, "ballnose":family=="ball_endmill",
            "helix_angle_deg":30.0
        }))
        .unwrap(),
        material: builtin_material("aluminum").unwrap(),
        family: builtin_tool_family(family).unwrap(),
        strategy: builtin_strategy(strategy),
        provenance: Default::default(),
    }
}

fn low_torque_machine() -> MachineProfile {
    MachineProfile {
        min_rpm: 300.,
        max_rpm: 4250.,
        peak_torque_rpm: 3500.,
        ..profiles("flat_endmill", "standard").machine
    }
}

fn options(doc: f64, woc: f64) -> CalculationOptions {
    CalculationOptions {
        doc_mm: Range::fixed(doc),
        woc_mm: Range::fixed(woc),
        restarts: 8,
        ..Default::default()
    }
}

fn request(family: &str, doc: f64, woc: f64, speed: f64, chip: f64) -> RecommendationRequest {
    RecommendationRequest {
        profiles: profiles(family, "standard"),
        constraints: serde_json::from_value(json!({
            "doc_mm":Range::fixed(doc), "woc_mm":Range::fixed(woc),
            "surface_speed_m_min":Range::fixed(speed), "chipload_mm":Range::fixed(chip)
        }))
        .unwrap(),
        restarts: 8,
        initialization_tries: 20,
        seed: 0,
        workholding_mode: "normal".into(),
    }
}

fn cut(request: &RecommendationRequest) -> CutResult {
    let c = &request.constraints;
    evaluate_cut(
        request,
        &CutPoint {
            doc_mm: c.doc_mm.minimum,
            woc_mm: c.woc_mm.minimum,
            surface_speed_m_min: c.surface_speed_m_min.minimum,
            chipload_mm: c.chipload_mm.minimum,
        },
    )
}

#[test]
fn contact_diameter_and_axial_thinning_follow_the_edge_geometry() {
    let mut bull = request("bullnose_endmill", 0.5, 1., 60., 0.03);
    bull.profiles.tool.corner_radius_mm = Some(1.);
    let local = 0.75_f64.sqrt();
    close(cut(&bull).effective_diameter_mm, 6.35 - 2. + 2. * local);
    close(cut(&bull).axial_chip_thinning_factor, local);
    bull.constraints.doc_mm = Range::fixed(2.);
    close(cut(&bull).effective_diameter_mm, 6.35);
    close(cut(&bull).axial_chip_thinning_factor, 1.);

    let mut chamfer = request("chamfer_mill", 1., 1., 60., 0.03);
    chamfer.profiles.tool.tip_diameter_mm = Some(0.5);
    for angle in [60_f64, 90., 120.] {
        chamfer.profiles.tool.included_angle_deg = Some(angle);
        let half = angle.to_radians() / 2.;
        let result = cut(&chamfer);
        close(result.effective_diameter_mm, 0.5 + 2. * half.tan());
        close(result.axial_chip_thinning_factor, half.cos());
    }
    let ball = cut(&request("ball_endmill", 1., 1., 60., 0.03));
    close(ball.effective_diameter_mm, 2. * (6.35_f64 - 1.).sqrt());
}

#[test]
fn radial_thinning_follows_adaptive_unless_overridden() {
    let mut req = request("flat_endmill", 1., 0.635, PI * 6.35 * 2., 0.025);
    for (adaptive, override_value, enabled) in [
        (false, None, false),
        (true, None, true),
        (false, Some(true), true),
        (true, Some(false), false),
    ] {
        req.constraints.adaptive = adaptive;
        req.constraints.radial_chip_thinning = override_value;
        let result = cut(&req);
        assert!(result.valid, "{:?}", result.violations);
        // At 10% radial engagement sin(acos(0.8)) = 0.6.
        let feed = if enabled { 250. } else { 150. };
        close(result.rpm, 2000.);
        close(result.feed_mm_min, feed);
        close(result.mrr_cm3_min, feed * 0.635 / 1000.);
        let d = result.feed_diagnostics.unwrap();
        close(d.feed_per_tooth_mm.unwrap(), feed / 6000.);
        close(d.feed_per_revolution_mm, feed / 2000.);
        assert_eq!(d.radial_chip_thinning_enabled, enabled);
        close(
            d.radial_feed_multiplier,
            if enabled { 1. / 0.6 } else { 1. },
        );
        close(d.axial_feed_multiplier, 1.);
    }
    let selected = calculate(
        &req.profiles,
        &CalculationOptions {
            surface_speed: Some(req.constraints.surface_speed_m_min),
            chipload: Some(req.constraints.chipload_mm),
            radial_chip_thinning: Some(true),
            ..options(1., 0.635)
        },
    )
    .unwrap();
    assert!(!selected.request.constraints.adaptive);
    close(selected.result.unwrap().feed_mm_min, 250.);
}

#[test]
fn radial_option_rejects_truthy_non_booleans_on_the_wire() {
    let mut data = serde_json::to_value(request("flat_endmill", 1., 1., 60., 0.03)).unwrap();
    for bad in [json!("false"), json!("true"), json!(0), json!(1)] {
        data["constraints"]["radial_chip_thinning"] = bad;
        assert!(serde_json::from_value::<RecommendationRequest>(data.clone()).is_err());
    }
}

#[test]
fn radial_thinning_stops_continuously_at_half_diameter() {
    for fraction in [0.5 - 1e-7, 0.5, 0.5 + 1e-7, 1.] {
        let mut req = request("flat_endmill", 1., 6.35 * fraction, PI * 6.35 * 2., 0.025);
        req.constraints.radial_chip_thinning = Some(true);
        let result = cut(&req);
        assert!(result.valid, "{:?}", result.violations);
        close(result.feed_mm_min, 150.);
    }
}

#[test]
fn disabling_radial_correction_preserves_ball_axial_correction() {
    let mut req = request("ball_endmill", 1., 0.635, PI * 6.35 * 2., 0.025);
    req.constraints.radial_chip_thinning = Some(false);
    let result = cut(&req);
    assert!(result.valid, "{:?}", result.violations);
    let d = result.feed_diagnostics.unwrap();
    close(d.radial_feed_multiplier, 1.);
    assert!(d.axial_feed_multiplier > 1.);
    close(
        d.feed_per_tooth_mm.unwrap(),
        0.025 * d.axial_feed_multiplier,
    );
}

#[test]
fn helix_smooths_light_radial_engagement() {
    let diameter = 6.35;
    let width = diameter / 2. * (1. - 36_f64.to_radians().cos());
    let ratio = |lag: f64| {
        let mut req = request("flat_endmill", 3., width, 60., 0.03);
        req.profiles.tool.helix_angle_deg = (lag.to_radians() * diameter / 6.).atan().to_degrees();
        let r = cut(&req);
        r.peak_cutting_force_n / (r.cutting_force_n * RESULTANT_FORCE_FACTOR)
    };
    assert!(ratio(0.) > 5.);
    assert!(ratio(124.) > 1. && ratio(124.) < ratio(0.) / 3.);
    assert!(ratio(208.) < 1.25);
}

#[test]
fn thin_chips_cost_more_energy_up_to_the_rubbing_floor() {
    let thick = cut(&request("flat_endmill", 3., 6.35, 60., 0.2));
    let thin = cut(&request("flat_endmill", 3., 0.2, 60., 0.02));
    assert!(
        thin.specific_cutting_energy_kw_per_cm3_min > thick.specific_cutting_energy_kw_per_cm3_min
    );
    close(
        thin.specific_cutting_energy_kw_per_cm3_min,
        0.015017 * (1. - 0.01 * (30. - 14.)) * 1.25 * 5_f64.powf(0.25),
    );
    let mut req = request("flat_endmill", 3., 0.3, 60., 0.03);
    assert!(cut(&req).warnings.iter().any(|w| w.contains("rub")));
    req.constraints.radial_chip_thinning = Some(true);
    assert!(cut(&req).warnings.is_empty());
}

fn tip_compliance(tool: &ToolProfile) -> f64 {
    reach_plan(&ReachRequest {
        tool: tool.clone(),
        required_reach_mm: tool.stickout_mm,
        holder_clearance_mm: 0.,
        max_deflection_mm: tool.max_deflection_mm,
        max_stickout_mm: None,
    })
    .unwrap()
    .deflection_mm_per_n
}

fn inertia(d: f64) -> f64 {
    PI * d.powi(4) / 64.
}

#[test]
fn stepped_cantilever_lies_between_solid_and_fluted_sections() {
    let mut tool = profiles("flat_endmill", "standard").tool;
    tool.modulus_gpa = Some(517.);
    let stepped = tip_compliance(&tool);
    tool.flute_length_mm = Some(25.);
    let uniform = tip_compliance(&tool);
    let beam = |diameter| 25_f64.powi(3) / (3. * 517000. * inertia(diameter));
    close(uniform, beam(0.8 * 6.35));
    assert!(beam(6.35) < stepped && stepped < uniform);
}

#[test]
fn shoulder_and_shank_stiffen_micro_tools() {
    let mut tool = profiles("flat_endmill", "standard").tool;
    tool.diameter_mm = 0.8;
    tool.stickout_mm = 10.;
    tool.flute_length_mm = Some(3.);
    tool.modulus_gpa = Some(517.);
    let straight = tip_compliance(&tool);
    tool.shank_diameter_mm = Some(3.175);
    tool.shoulder_length_mm = Some(4.);
    let expected =
        (27. / inertia(0.64) + (64. - 27.) / inertia(0.8) + (1000. - 64.) / inertia(3.175))
            / (3. * 517000.);
    close(tip_compliance(&tool), expected);
    assert!(tip_compliance(&tool) < straight / 5.);
}

#[test]
fn deep_cut_load_acts_at_the_engagement_centroid() {
    let mut req = request("flat_endmill", 20., 1., 60., 0.03);
    req.profiles.tool.stickout_mm = 28.;
    req.profiles.tool.modulus_gpa = Some(517.);
    req.profiles.tool.flute_length_mm = Some(26.);
    let r = cut(&req);
    assert!(r.deflection_mm / r.peak_cutting_force_n < tip_compliance(&req.profiles.tool) / 2.);
    req.profiles.tool.flute_length_mm = Some(28.);
    let uniform = cut(&req);
    let arm = 28. - 20. / 2.;
    close(
        uniform.deflection_mm / uniform.peak_cutting_force_n,
        arm * arm * (3. * 28. - arm) / (6. * 517000. * inertia(0.8 * 6.35)),
    );
}

#[test]
fn report_policy_keeps_stress_and_explicit_deflection_caps() {
    let mut req = request("flat_endmill", 12., 2.2, 60., 0.06);
    req.profiles.tool.stickout_mm = 28.;
    req.profiles.tool.flute_length_mm = Some(26.);
    req.constraints.adaptive = true;
    assert!(cut(&req).violations.contains_key("deflection_max"));
    req.constraints.deflection_policy = "report".into();
    let free = cut(&req);
    assert!(
        free.valid
            && free.deflection_mm > req.profiles.tool.max_deflection_mm
            && free.bending_stress_mpa > 0.
    );
    req.constraints.max_deflection_mm = Some(free.deflection_mm / 2.);
    assert!(cut(&req).violations.contains_key("deflection_max"));
    req.constraints.max_deflection_mm = None;
    req.constraints.max_bending_stress_mpa = Some(100.);
    assert!(cut(&req).violations.contains_key("bending_stress_max"));
}

#[test]
fn roughing_and_finishing_choose_distinct_deflection_policies() {
    for name in [
        "adaptive_roughing",
        "standard",
        "slotting",
        "facing",
        "profile_finishing",
        "pocket_finishing",
    ] {
        let strategy = builtin_strategy(name).unwrap();
        let finishing = name.ends_with("finishing");
        assert_eq!(
            strategy.resolved_deflection_policy(),
            if finishing { "limit" } else { "report" }
        );
        close(
            strategy.resolved_deflection_scale(),
            if finishing { 1. } else { 4. },
        );
    }
    let mut custom: StrategyProfile =
        serde_json::from_value(json!({"name":"my_roughing"})).unwrap();
    close(custom.resolved_deflection_scale(), 4.);
    custom.name = "my_finishing".into();
    close(custom.resolved_deflection_scale(), 1.);
    custom.deflection_policy = Some("report".into());
    assert_eq!(custom.resolved_deflection_policy(), "report");
    custom.deflection_scale = Some(6.);
    close(custom.resolved_deflection_scale(), 6.);
}

#[test]
fn strategy_scales_the_tool_limit_only() {
    let mut p = profiles("flat_endmill", "adaptive_roughing");
    p.strategy.as_mut().unwrap().deflection_scale = Some(2.);
    let mut opts = options(3., 0.6);
    let resolved = calculate(&p, &opts).unwrap();
    close(
        resolved.request.constraints.max_deflection_mm.unwrap(),
        2. * p.tool.max_deflection_mm,
    );
    opts.max_deflection_mm = Some(0.01);
    assert_eq!(
        calculate(&p, &opts)
            .unwrap()
            .request
            .constraints
            .max_deflection_mm,
        Some(0.01)
    );
}

#[test]
fn tight_hss_catalog_limit_rejects_heavy_roughing() {
    let mut p = profiles("flat_endmill", "adaptive_roughing");
    p.machine = low_torque_machine();
    p.material = builtin_material("a36_hot_rolled").unwrap();
    p.tool=serde_json::from_value(json!({"name":"1/8 HSS","tool_material":"hss","diameter_mm":3.175,
        "flutes":2,"stickout_mm":18.0,"flute_length_mm":12.0,"helix_angle_deg":30.0,"max_deflection_mm":0.015})).unwrap();
    let outcome = calculate(&p, &options(3., 0.4)).unwrap();
    close(outcome.request.constraints.max_deflection_mm.unwrap(), 0.06);
    assert!(outcome.result.is_none());
    assert!(outcome
        .best_attempt
        .unwrap()
        .violations
        .contains_key("deflection_max"));
}

#[test]
fn spindle_caps_unavailable_surface_speed_and_reports_range_gaps() {
    let p = profiles("flat_endmill", "profile_finishing");
    let out = calculate(&p, &options(6., 0.3)).unwrap();
    close(out.result.unwrap().rpm, 4000.);
    assert!(out
        .warnings
        .iter()
        .any(|w| w.contains("limits cutting speed")));

    let mut req = request("flat_endmill", 3., 1., PI * 6.35 * 0.3, 0.03);
    req.profiles.machine = serde_json::from_value(json!({
        "name":"belt","min_rpm":100,"max_rpm":4000,"peak_torque_rpm":300,
        "max_feed_mm_min":3000,"spindle_power_kw":1.,
        "speed_ranges":[{"name":"low","min_rpm":100,"max_rpm":1000,"peak_torque_rpm":300},
                        {"name":"high","min_rpm":1500,"max_rpm":4000,"peak_torque_rpm":1500}]
    }))
    .unwrap();
    let low = cut(&req);
    assert_eq!(low.spindle_range.as_deref(), Some("low"));
    close(low.available_torque_nm, 30000. / (PI * 300.));
    req.constraints.surface_speed_m_min = Range::fixed(PI * 6.35 * 1.2);
    assert!(cut(&req).violations.contains_key("rpm_range_gap"));
}

#[test]
fn cusp_and_relative_life_bind_search() {
    let mut req = request("flat_endmill", 3., 1., 60., 0.03);
    req.constraints.max_cusp_height_mm = Some(1e-6);
    let result = cut(&req);
    assert!(result.violations.contains_key("cusp_max"));
    close(
        result.surface_diagnostics.unwrap()["feed_mark_height_mm"]
            .as_f64()
            .unwrap(),
        0.03_f64.powi(2) / (4. * 6.35),
    );
    req.constraints.surface_speed_m_min = Range::new(40., 80.).unwrap();
    req.constraints.min_relative_tool_life = Some(0.5);
    let fast = evaluate_cut(
        &req,
        &CutPoint {
            doc_mm: 3.,
            woc_mm: 1.,
            surface_speed_m_min: 80.,
            chipload_mm: 0.03,
        },
    );
    close(
        fast.surface_diagnostics.unwrap()["relative_tool_life"]
            .as_f64()
            .unwrap(),
        0.5_f64.powi(4),
    );
    assert!(fast.violations.contains_key("tool_life_min"));
    let p = profiles("flat_endmill", "adaptive_roughing");
    let opts = CalculationOptions {
        surface_speed: Some(req.constraints.surface_speed_m_min),
        min_relative_tool_life: Some(0.5),
        ..options(4., 0.6)
    };
    let speed = calculate(&p, &opts)
        .unwrap()
        .result
        .unwrap()
        .surface_speed_m_min;
    assert!((speed / (40. / 0.5_f64.powf(0.25)) - 1.).abs() < 1e-3);
}

#[test]
fn supported_materials_resolve_defaults_and_missing_hss_is_explained() {
    let mut p = profiles("flat_endmill", "standard");
    for name in [
        "steel_1018",
        "steel_4140",
        "titanium",
        "aluminum_cast_high_silicon",
    ] {
        p.material = builtin_material(name).unwrap();
        let outcome = calculate(&p, &options(1., 0.5)).unwrap();
        assert!(outcome.defaults["surface_speed"].final_range.maximum > 0.);
    }
    p.tool.tool_material = "hss".into();
    assert!(resolve_defaults(&p, &DefaultOptions::default())
        .unwrap_err()
        .message
        .contains("no hss cutting data"));
}

#[test]
fn drills_use_feed_per_revolution_and_full_disk_removal_at_any_depth() {
    for (family, d, depths) in [("drill", 6., [1., 10.]), ("spot_drill", 5., [0.1, 2.])] {
        let mut req = request(family, depths[0], d, 20., 0.05);
        req.profiles.tool.diameter_mm = d;
        req.constraints.adaptive = true;
        req.constraints.radial_chip_thinning = Some(true);
        let shallow = cut(&req);
        assert!(shallow.valid, "{:?}", shallow.violations);
        let diag = shallow.feed_diagnostics.unwrap();
        assert_eq!(diag.feed_per_tooth_mm, None);
        close(diag.feed_per_revolution_mm, 0.05);
        assert!(!diag.radial_chip_thinning_enabled);
        close(diag.radial_feed_multiplier, 1.);
        close(
            shallow.mrr_cm3_min,
            PI * d * d * shallow.feed_mm_min / 4000.,
        );
        if family == "drill" {
            close(shallow.mrr_cm3_min, 1.5);
        }
        req.constraints.doc_mm = Range::fixed(depths[1]);
        let deep = cut(&req);
        close(deep.mrr_cm3_min, shallow.mrr_cm3_min);
        close(deep.power_kw, shallow.power_kw);
        close(deep.torque_nm, shallow.torque_nm);
        req.profiles.machine.spindle_power_kw = shallow.power_kw / 2.;
        for depth in depths {
            req.constraints.doc_mm = Range::fixed(depth);
            assert!(cut(&req).violations.contains_key("power_max"));
        }
    }
}

#[test]
fn peripheral_milling_removal_scales_with_axial_depth() {
    let shallow = cut(&request("flat_endmill", 1., 1., 20., 0.05));
    let deep = cut(&request("flat_endmill", 2., 1., 20., 0.05));
    close(shallow.mrr_cm3_min, shallow.feed_mm_min / 1000.);
    close(deep.mrr_cm3_min, 2. * shallow.mrr_cm3_min);
}

#[test]
fn drilling_defaults_use_the_table_and_derate_only_implicit_inputs() {
    let p = profiles("drill", "standard");
    let defaults = resolve_defaults(&p, &DefaultOptions::default()).unwrap();
    let feed = &defaults["chipload"];
    assert_eq!(feed.label, "Feed per Revolution");
    assert_eq!(feed.input_source, "drill_feed_table");
    close(feed.base_range.minimum, 0.003 * 25.4 * 2.);
    let shallow = calculate(&p, &options(10., 6.35)).unwrap();
    assert!(shallow.request.constraints.surface_speed_m_min.maximum <= 121.92);
    assert!(shallow.result.unwrap().thrust_force_n.unwrap() > 0.);
    assert_eq!(deep_hole_derating(5., 2.).unwrap().surface_speed_scale, 1.);
    let derated = deep_hole_derating(8., 2.).unwrap();
    assert_eq!(
        (derated.surface_speed_scale, derated.feed_scale),
        (0.8, 0.9)
    );
    assert!(deep_hole_derating(20., 2.).unwrap().beyond_table);
    let deep = calculate(&p, &options(32., 6.35)).unwrap();
    close(
        deep.request.constraints.chipload_mm.maximum,
        0.8 * shallow.request.constraints.chipload_mm.maximum,
    );
    assert!(deep.warnings.iter().any(|w| w.contains("5.0xD")));
    let opts = CalculationOptions {
        chipload: Some(Range::new(0.05, 0.1).unwrap()),
        surface_speed: Some(Range::new(40., 60.).unwrap()),
        ..options(32., 6.35)
    };
    let explicit = calculate(&p, &opts).unwrap();
    assert_eq!(
        explicit.request.constraints.chipload_mm,
        opts.chipload.unwrap()
    );
    assert_eq!(
        explicit.request.constraints.surface_speed_m_min,
        opts.surface_speed.unwrap()
    );
}

fn steel_drill() -> RecommendationRequest {
    let mut req = request("drill", 20., 10., 20., 0.1);
    req.profiles.machine = low_torque_machine();
    req.profiles.material = builtin_material("a36_hot_rolled").unwrap();
    req.profiles.tool.diameter_mm = 10.;
    req.profiles.tool.tool_material = "hss".into();
    req.profiles.tool.stickout_mm = 120.;
    req
}

#[test]
fn pilot_reduces_removal_by_area_and_thrust_by_lip_length() {
    let mut req = steel_drill();
    let solid = cut(&req);
    req.constraints.pilot_diameter_mm = Some(6.);
    let opened = cut(&req);
    close(opened.torque_nm / solid.torque_nm, 0.64);
    close(opened.mrr_cm3_min / solid.mrr_cm3_min, 0.64);
    close(
        opened.thrust_force_n.unwrap() / solid.thrust_force_n.unwrap(),
        0.4,
    );
    assert_eq!(solid.rpm, opened.rpm);
}

#[test]
fn pilots_must_be_positive_smaller_and_for_twist_drills() {
    for (family, pilot, reason) in [
        (
            "drill",
            10.,
            "pilot_diameter_mm must be smaller than the drill",
        ),
        ("drill", 0., "pilot_diameter_mm must be finite and positive"),
        ("spot_drill", 3., "pilot_diameter_mm is for twist drills"),
    ] {
        let mut req = steel_drill();
        req.profiles.tool.family = family.into();
        req.profiles.family = builtin_tool_family(family).unwrap();
        req.constraints.pilot_diameter_mm = Some(pilot);
        assert!(recommend_cut(&req).unwrap_err().message.contains(reason));
    }
}

#[test]
fn pilot_bounds_respect_both_drills_torque_and_web_limits() {
    let mut m = low_torque_machine();
    // Independent torque available in the constant-torque region.
    let available = 0.746 * 0.9 * 30000. / (PI * 3500.);
    let plan = pilot_plan(&m, 10., available / 0.64, 1000., None, 4).unwrap();
    let expected = Some(Range::new(6., 8.).unwrap());
    assert_eq!(plan.pilot_range_mm, expected);
    assert_eq!(
        plan.text(),
        "drill a 6.0-8.0 mm pilot hole first and open it up with this drill"
    );
    let previous = pilot_plan(&m, 10., available / 0.64 * 0.84, 1000., Some(4.), 4).unwrap();
    assert_eq!(previous.pilot_range_mm, expected);
    assert!(pilot_plan(&m, 10., available * 0.99, 1000., None, 4).is_none());
    let web = pilot_plan(&m, 10., available * 1.01, 1000., None, 4).unwrap();
    assert_eq!(web.pilot_range_mm, Some(Range::new(1.5, 8.5).unwrap()));
    // Above base speed, the smaller pilot turns faster and loses torque.
    m.peak_torque_rpm = 500.;
    let available = 0.746 * 0.9 * 30000. / (PI * 1000.);
    let fast = pilot_plan(&m, 10., available / 0.64, 1000., None, 4).unwrap();
    assert_eq!(fast.pilot_range_mm, Some(Range::new(6., 6.4).unwrap()));
}

#[test]
fn calculator_recommends_and_accepts_a_stepped_drill() {
    let p = steel_drill().profiles;
    let mut opts = options(20., 10.);
    let solid = calculate(&p, &opts).unwrap();
    assert!(solid.result.is_none());
    assert!(solid.error.unwrap().ends_with("To drill it: drill a 6.0-8.0 mm pilot hole first and open it up with this drill, or use a smaller drill."));
    opts.pilot_diameter_mm = Some(6.);
    let opened = calculate(&p, &opts).unwrap();
    assert!(opened.result.unwrap().valid);
    assert_eq!(opened.request.constraints.pilot_diameter_mm, Some(6.));
    assert!(opened.warnings.iter().any(|w|w=="Drill opens a 6 mm pilot hole: torque and thrust are for the ring outside it, 64% of the solid hole's torque at the same feed."));
}

#[test]
fn tapping_synchronizes_pitch_and_matches_empirical_torque() {
    let p = profiles("drill", "standard");
    let opts = serde_json::from_value(json!({"nominal_diameter_mm":6.,"pitch_mm":1.})).unwrap();
    let tap = calculate_tapping(&p.machine, &p.material, &opts).unwrap();
    close(tap.feed_mm_min, tap.rpm);
    close(tap.surface_speed_m_min, 27.43);
    let chip = 0.5 / 9.; // pitch / (chamfer threads * flutes) * sin(30 degrees)
    let kc = p.material.unit_power_kw_per_cm3_min * 60000. * (0.1_f64 / chip).powf(0.25) * 1.25;
    assert!((tap.torque_nm / (6. * kc / 8000.) - 1.).abs() < 0.1);
}

#[test]
fn reaming_uses_two_to_three_times_the_drill_feed() {
    let material = builtin_material("aluminum").unwrap();
    let opts =
        serde_json::from_value(json!({"reamer_diameter_mm":6.,"pilot_diameter_mm":5.7})).unwrap();
    let r = calculate_reaming(&low_torque_machine(), &material, &opts).unwrap();
    let ratio = material.tooling["hss"].chipload_ratio;
    close(
        r.feed_per_rev_range_mm.minimum,
        ratio.minimum * 6. * 2. * 2.,
    );
    close(
        r.feed_per_rev_range_mm.maximum,
        ratio.maximum * 6. * 2. * 3.,
    );
    close(r.stock_per_side_mm, 0.15);
    assert!(r.valid);
}

#[test]
fn internal_engagement_exceeds_straight_and_external_is_smaller() {
    let straight = 0.75_f64.acos().to_degrees();
    let internal = circular_engagement_deg(5., 4.5, 4., true).unwrap();
    let external = circular_engagement_deg(4.5, 5., 4., false).unwrap();
    assert!(external < straight && straight < internal);
}

#[test]
fn thread_milling_splits_radial_passes_when_deflection_binds() {
    let mut p = profiles("flat_endmill", "standard");
    p.tool.diameter_mm = 4.5;
    p.tool.stickout_mm = 15.;
    p.tool.flute_length_mm = Some(2.);
    let opts = serde_json::from_value(json!({"major_diameter_mm":8.,"pitch_mm":1.25})).unwrap();
    let single = calculate_thread_milling(&p, &opts).unwrap();
    assert!(single.valid && single.radial_passes == 1);
    close(
        single.tool_center_feed_mm_min,
        single.contour_feed_mm_min * (8. - 4.5) / 8.,
    );
    p.tool.stickout_mm = 40.;
    p.tool.max_deflection_mm = 0.004;
    assert!(calculate_thread_milling(&p, &opts).unwrap().radial_passes > 1);
}
