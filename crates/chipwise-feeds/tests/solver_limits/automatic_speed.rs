//! Automatic surface-speed selection, including explicit data and machine limits.
use super::*;
use chipwise_feeds::drill_feeds::drill_feed_floor;

fn inputs(family: &str) -> ProfileSnapshot {
    let mut p = request().profiles;
    let drill = family.ends_with("drill");
    p.strategy = builtin_strategy(if drill { "standard" } else { "facing" });
    p.family = builtin_tool_family(family).unwrap();
    p.tool = serde_json::from_value(if drill {
        json!({"name":"6 mm drill", "family":family, "tool_material":"hss", "diameter_mm":6,
            "flutes":2, "stickout_mm":70, "flute_length_mm":70, "max_deflection_mm":0.08})
    } else {
        json!({"name":"APKT1604", "family":family, "tool_material":"carbide", "diameter_mm":50,
            "flutes":4,"stickout_mm":29,"flute_length_mm":12,"helix_angle_deg":0,"max_deflection_mm":0.05})
    }).unwrap();
    p
}

fn range(min: f64, max: f64) -> Range {
    Range::new(min, max).unwrap()
}
fn resolve(
    p: &ProfileSnapshot,
    surface_speed: Option<Range>,
    rpm_cap: Option<f64>,
) -> Result<AutomaticSpeedResolution, FeedsError> {
    resolve_automatic_surface_speed(
        p,
        &AutomaticSpeedOptions {
            surface_speed,
            rpm_cap,
        },
    )
}

#[test]
fn generic_speed_tables_cover_drills_and_face_mills() {
    for family in ["drill", "spot_drill", "face_mill"] {
        let mut p = inputs(family);
        p.machine.min_rpm = 10.;
        for material in [
            "aluminum",
            "a36_hot_rolled",
            "brass",
            "cast_iron",
            "stainless_steel",
            "acetal",
            "machinable_wax",
        ] {
            p.material = builtin_material(material).unwrap();
            for substrate in ["hss", "carbide"] {
                p.tool.tool_material = substrate.into();
                let r = resolve(&p, None, None).unwrap();
                assert_eq!(
                    r.source,
                    if family == "face_mill" {
                        "generic_facing"
                    } else {
                        "generic_drilling"
                    }
                );
                assert!(!r.warnings.is_empty());
                assert!(r.surface_speed_m_min.minimum > 0.);
                assert!(r.surface_speed_m_min.maximum >= r.surface_speed_m_min.minimum);
                assert_eq!(r.max_rpm, p.machine.max_rpm);
                assert_eq!(r.machine_surface_speed_scale, p.machine.surface_speed_scale);
            }
        }
    }
}

#[test]
fn explicit_speed_is_optimized_up_to_independent_rpm_cap() {
    for family in ["drill", "spot_drill", "face_mill"] {
        let mut p = inputs(family);
        p.machine.surface_speed_scale = 0.1;
        let diameter = p.tool.diameter_mm;
        let (speed, cap, width) = if family == "face_mill" {
            (range(100., 300.), 1600., 10.)
        } else {
            (range(20., 60.), 2500., diameter)
        };
        for rpm_cap in [None, Some(cap)] {
            let r = resolve(&p, Some(speed), rpm_cap).unwrap();
            assert_eq!(r.source, "explicit");
            assert_eq!(r.source_range_m_min, speed);
            assert_eq!(r.strategy_scale, 1.);
            assert_eq!(r.machine_surface_speed_scale, 1.);
            assert_eq!(r.rpm_cap, rpm_cap);
            let options = CalculationOptions {
                doc_mm: Range::fixed(0.1),
                woc_mm: Range::fixed(width),
                surface_speed: Some(r.surface_speed_m_min),
                chipload: Some(Range::fixed(0.01)),
                rpm_cap,
                restarts: 0,
                ..Default::default()
            };
            let cut = calculate(&p, &options).unwrap().result.unwrap();
            let expected = (speed.maximum * 1000. / (PI * diameter))
                .min(p.machine.max_rpm)
                .min(rpm_cap.unwrap_or(p.machine.max_rpm));
            assert!(cut.valid && (cut.rpm - expected).abs() < expected * 1e-5);
            if family != "face_mill" {
                assert!((cut.feed_mm_min / cut.rpm - 0.01).abs() < 1e-10);
                assert!(cut.feed_diagnostics.unwrap().feed_per_tooth_mm.is_none());
            }
        }
    }
}

#[test]
fn caps_must_be_positive_finite_and_overlap_the_supplied_speed() {
    let p = inputs("drill");
    let error = |cap| {
        resolve(&p, Some(range(20., 60.)), Some(cap))
            .unwrap_err()
            .message
    };
    for cap in [0., -1., f64::NAN, f64::INFINITY] {
        assert!(error(cap).contains("finite and positive"));
    }
    assert!(error(500.).contains("does not overlap"));
}

#[test]
fn end_mill_speed_resolver_only_supports_facing() {
    for family in ["flat_endmill", "single_flute_endmill", "bullnose_endmill"] {
        let mut p = inputs(family);
        let speed = range(100., 200.);
        let explicit = resolve(&p, Some(speed), None).unwrap();
        assert_eq!(explicit.source, "explicit");
        assert_eq!(explicit.surface_speed_m_min, speed);
        assert_eq!(resolve(&p, None, None).unwrap().source, "generic_facing");
        p.strategy = builtin_strategy("standard");
        assert!(resolve(&p, Some(speed), None)
            .unwrap_err()
            .message
            .contains("supports"));
    }
}

#[test]
fn drill_speed_calibration_only_scales_upper_end_and_preserves_table_attribution() {
    let mut p = inputs("drill");
    p.machine.max_rpm = 10000.;
    let reference = "https://www.redlinetools.com/customer/docs/RedLineToolsDrillsTechInfo.pdf";
    for (substrate, top_sfm) in [("hss", 300.), ("carbide", 400.)] {
        p.tool.tool_material = substrate.into();
        let r = resolve(&p, None, None).unwrap();
        assert!((r.source_range_m_min.minimum - 150. * 0.3048).abs() < 1e-10);
        assert!(
            (r.source_range_m_min.maximum - top_sfm * 0.3048 * p.machine.surface_speed_scale).abs()
                < 1e-10
        );
        assert_eq!(r.basis, "generic_drill_technical_table");
        assert!(!r.reference_urls.is_empty());
        if substrate == "carbide" {
            assert_eq!(r.reference_urls, [reference]);
        }
    }
    p.tool.tool_material = "hss".into();
    p.material = builtin_material("titanium").unwrap();
    let titanium = resolve(&p, None, None).unwrap();
    assert_eq!(titanium.reference_urls, [reference]);
    assert!(titanium
        .warnings
        .iter()
        .any(|w| w.contains("start alloys at the low end")));
    p.material = builtin_material("machinable_wax").unwrap();
    let wax = resolve(&p, None, None).unwrap();
    assert_eq!(wax.basis, "generic_plastics_proxy");
    assert!(wax.warnings.iter().any(|w| w.contains("plastics")));
}

#[test]
fn only_generic_sources_allow_spindle_speed_below_the_table() {
    let mut p = inputs("drill");
    p.machine.max_rpm = 1000.;
    let r = resolve(&p, None, None).unwrap();
    assert_eq!(r.surface_speed_m_min, Range::fixed(PI * p.tool.diameter_mm));
    assert!(r.below_source_minimum && r.machine_limited);
    assert!(r.warnings.iter().any(|w| w.contains("below")));
    let speed = Some(range(45.72, 91.44));
    assert!(resolve(&p, speed, None)
        .unwrap_err()
        .message
        .contains("does not overlap"));
    p.tool.material_overrides.insert(
        "aluminum".into(),
        ToolMaterialOverride {
            surface_speed_m_min: speed,
            ..Default::default()
        },
    );
    assert!(resolve(&p, None, None)
        .unwrap_err()
        .message
        .contains("does not overlap"));
}

#[test]
fn generic_speed_cannot_exceed_table_maximum_to_reach_spindle_minimum() {
    let mut p = inputs("drill");
    p.machine.min_rpm = 15000.;
    p.machine.max_rpm = 16000.;
    let err = resolve(&p, None, None).unwrap_err();
    assert!(err.message.contains("does not overlap"));
    let mut p = inputs("drill");
    p.material = builtin_material("stainless_steel").unwrap();
    p.tool.diameter_mm = 16.;
    p.tool.stickout_mm = 140.;
    let options = CalculationOptions {
        doc_mm: Range::fixed(32.),
        woc_mm: Range::fixed(16.),
        chipload: Some(range(0.05, 0.1)),
        restarts: 4,
        ..Default::default()
    };
    let outcome = calculate(&p, &options).unwrap();
    assert!(outcome.result.is_none());
    assert!(outcome.error.unwrap().contains("minimum is 300 rpm"));
}

#[test]
fn aluminum_drill_speed_is_chosen_from_diameter_and_spindle_limit() {
    for (family, diameter, rpm) in [("spot_drill", 4., 4250.), ("drill", 6.5, 4030.09698)] {
        let mut p = inputs(family);
        p.tool.diameter_mm = diameter;
        let r = resolve(&p, None, None).unwrap();
        let options = CalculationOptions {
            doc_mm: Range::fixed(0.1),
            woc_mm: Range::fixed(diameter),
            surface_speed: Some(r.surface_speed_m_min),
            chipload: Some(Range::fixed(0.025)),
            restarts: 0,
            ..Default::default()
        };
        let cut = calculate(&p, &options).unwrap().result.unwrap();
        assert!(cut.valid && (cut.rpm - rpm).abs() < rpm * 1e-5);
        assert!((cut.feed_mm_min / cut.rpm - 0.025).abs() < 1e-10);
    }
}

#[test]
fn small_drills_round_trip_exactly_at_the_spindle_limit() {
    for (diameter, substrate) in [(1., "hss"), (2., "hss"), (2., "carbide")] {
        let mut p = inputs("drill");
        p.tool.diameter_mm = diameter;
        p.tool.tool_material = substrate.into();
        p.tool.stickout_mm = 30.;
        p.tool.flute_length_mm = None;
        let options = CalculationOptions {
            doc_mm: Range::fixed(2. * diameter),
            woc_mm: Range::fixed(diameter),
            restarts: 4,
            ..Default::default()
        };
        let outcome = calculate(&p, &options).unwrap();
        assert!(outcome.error.is_none());
        assert_eq!(outcome.result.unwrap().rpm, 4250.);
    }
}

#[test]
fn feed_floor_is_twenty_microns_per_lip_at_the_point_angle() {
    let mut tool = inputs("drill").tool;
    tool.diameter_mm = 10.;
    assert!((drill_feed_floor(&tool) - 0.0467).abs() < 1e-4);
    tool.included_angle_deg = Some(140.);
    assert!((drill_feed_floor(&tool) - 0.04 / 70_f64.to_radians().sin()).abs() < 1e-10);
}

#[test]
fn face_mill_needs_both_inputs_and_preserves_explicit_baseline() {
    let p = inputs("face_mill");
    let mut opts = DefaultOptions::default();
    assert!(resolve_defaults(&p, &opts)
        .unwrap_err()
        .message
        .contains("generic end-mill"));
    opts.surface_speed = Some(Range::fixed(300.));
    assert!(resolve_defaults(&p, &opts)
        .unwrap_err()
        .message
        .contains("chipload"));
    let options = CalculationOptions {
        doc_mm: Range::fixed(0.5),
        woc_mm: Range::fixed(25.),
        surface_speed: Some(Range::fixed(PI * 50. * 2000. / 1000.)),
        chipload: Some(Range::fixed(0.0375)),
        ..Default::default()
    };
    let outcome = calculate(&p, &options).unwrap();
    let cut = outcome.result.unwrap();
    assert!(cut.valid);
    assert!((cut.rpm - 2000.).abs() < 1e-8);
    assert!((cut.feed_mm_min - 300.).abs() < 1e-8);
    assert_eq!(outcome.defaults["chipload"].input_source, "explicit");
    assert_eq!(outcome.defaults["chipload"].strategy_scale, 1.);
}

#[test]
fn explicit_face_inputs_override_stored_data_without_body_diameter_scaling() {
    let mut p = inputs("face_mill");
    p.tool.material_overrides.insert(
        "aluminum".into(),
        ToolMaterialOverride {
            surface_speed_m_min: Some(range(100., 200.)),
            chipload_mm: Some(Range::fixed(0.1)),
        },
    );
    let stored = resolve(&p, None, None).unwrap();
    assert_eq!(stored.source, "tool_material_override");
    assert_eq!(stored.surface_speed_m_min, range(95., 190.));
    let explicit = resolve(&p, Some(range(120., 210.)), None).unwrap();
    assert_eq!(explicit.surface_speed_m_min, range(120., 210.));
    assert_eq!(explicit.source, "explicit");
    p.tool
        .material_overrides
        .get_mut("aluminum")
        .unwrap()
        .surface_speed_m_min = Some(Range::fixed(300.));
    let defaults = resolve_defaults(&p, &DefaultOptions::default()).unwrap();
    let chip = defaults["chipload"].final_range;
    assert!((chip.minimum - 0.09).abs() < 1e-10);
    p.tool.diameter_mm = 100.;
    assert_eq!(
        resolve_defaults(&p, &DefaultOptions::default()).unwrap()["chipload"].final_range,
        chip
    );
    let opts = DefaultOptions {
        chipload: Some(Range::fixed(0.0375)),
        ..Default::default()
    };
    let data = resolve_defaults(&p, &opts).unwrap();
    assert_eq!(data["chipload"].final_range, opts.chipload.unwrap());
    assert_eq!(data["surface_speed"].final_range, Range::fixed(285.));
}

#[test]
fn t14_torque_failure_preserves_requested_engagement() {
    // Reproduce the historical T14 classification and dimensions. Current
    // Fusion imports use face_mill and require explicit cutting data.
    let mut p = inputs("bullnose_endmill");
    p.tool.corner_radius_mm = Some(0.7874);
    p.tool.stickout_mm = 48.;
    p.tool.helix_angle_deg = 30.;
    p.machine.power_scale *= 0.75;
    p.machine.torque_scale *= 0.75;
    let chip = resolve_defaults(&p, &DefaultOptions::default()).unwrap()["chipload"].final_range;
    let mut options = CalculationOptions {
        doc_mm: Range::fixed(1.),
        woc_mm: range(17.5, 25.),
        chipload: Some(range(chip.minimum, chip.midpoint())),
        restarts: 0,
        ..Default::default()
    };
    let fixed = calculate(&p, &options).unwrap();
    assert!(fixed.result.is_none());
    let error = fixed.error.unwrap();
    assert!(
        error.contains("torque_max") && error.contains("2.689 N m required, 1.374 N m available"),
        "{error}"
    );
    let violations = fixed.best_attempt.unwrap().violations;
    assert_eq!(
        violations.keys().collect::<Vec<_>>(),
        ["power_max", "torque_max"]
    );
    assert_eq!(fixed.request.constraints.doc_mm, Range::fixed(1.));
    options.doc_mm = Range::fixed(0.4);
    let shallow = calculate(&p, &options).unwrap().result.unwrap();
    assert!(shallow.valid && shallow.doc_mm == 0.4);
}
