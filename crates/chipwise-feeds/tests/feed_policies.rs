//! Kinematic feed conversions, drill data, facing limits, and operation policies.
use chipwise_feeds::{
    calculator::{builtin_material, builtin_strategy, builtin_tool_family},
    drill_feeds::slowed_feed_reason,
    operation_modes::supported_modes,
    path_feed::*,
    ramp_feed::*,
    *,
};
use serde_json::{json, Value};
use std::f64::consts::PI;

const INVALID_POSITIVE: [f64; 4] = [0., -1., f64::NAN, f64::INFINITY];

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-6 * expected.abs(),
        "{actual} != {expected}"
    );
}

fn rejects(method: &str, mut input: Value, field: &str, bad: Value) {
    assert!(
        dispatch_result(method, &input).is_ok(),
        "bad control: {input}"
    );
    input[field] = bad;
    assert!(
        dispatch_result(method, &input).is_err(),
        "{method} accepted {input}"
    );
}

fn ramp() -> RampFeedInput {
    RampFeedInput {
        cutting_feed_ceiling_mm_min: 250.,
        axial_feed_ceiling_mm_min: 75.,
        ramp_angle_deg: 1.5,
        machine_feed_ceiling_mm_min: 1000.,
        tool_feed_ceiling_mm_min: None,
        tool_max_ramp_angle_deg: None,
    }
}

#[test]
fn ramp_resolves_cutting_axial_and_tied_limits() {
    let r = select_ramp_feed(&ramp()).unwrap();
    assert_eq!(r.path_feed_mm_min, 250.);
    close(r.axial_feed_mm_min, 6.544237);
    assert_eq!(r.limiting_factors, ["cutting"]);
    assert!(!r.entry_load_validated && !r.tool_angle_limit_checked);
    assert_eq!(json!(r)["path_feed_mm_min"], 250.);
    let r = select_ramp_feed(&RampFeedInput {
        ramp_angle_deg: 30.,
        ..ramp()
    })
    .unwrap();
    close(r.path_feed_mm_min, 150.);
    close(r.axial_feed_mm_min, 75.);
    close(r.cutting_feed_ratio, 0.6);
    assert_eq!(r.limiting_factors, ["axial"]);
    let r = select_ramp_feed(&RampFeedInput {
        machine_feed_ceiling_mm_min: 100.,
        tool_feed_ceiling_mm_min: Some(100.),
        ..ramp()
    })
    .unwrap();
    assert_eq!(r.path_feed_mm_min, 100.);
    assert_eq!(r.limiting_factors, ["machine", "tool"]);
}

#[test]
fn ramp_angle_boundaries_and_invalid_ceilings() {
    let mut input = ramp();
    input.ramp_angle_deg = 0.;
    assert_eq!(select_ramp_feed(&input).unwrap().axial_feed_mm_min, 0.);
    input = ramp();
    input.tool_max_ramp_angle_deg = Some(1.5);
    assert!(select_ramp_feed(&input).unwrap().tool_angle_limit_checked);
    input.tool_max_ramp_angle_deg = Some(1.);
    assert!(select_ramp_feed(&input)
        .unwrap_err()
        .message
        .contains("exceeds"));
    for angle in [-1., 90., f64::INFINITY, f64::NAN] {
        assert!(select_ramp_feed(&RampFeedInput {
            ramp_angle_deg: angle,
            ..ramp()
        })
        .is_err());
    }
    for angle in [0., -1., 90., f64::INFINITY, f64::NAN] {
        assert!(select_ramp_feed(&RampFeedInput {
            tool_max_ramp_angle_deg: Some(angle),
            ..ramp()
        })
        .is_err());
    }
    for v in INVALID_POSITIVE {
        for input in [
            RampFeedInput {
                cutting_feed_ceiling_mm_min: v,
                ..ramp()
            },
            RampFeedInput {
                axial_feed_ceiling_mm_min: v,
                ..ramp()
            },
            RampFeedInput {
                machine_feed_ceiling_mm_min: v,
                ..ramp()
            },
            RampFeedInput {
                tool_feed_ceiling_mm_min: Some(v),
                ..ramp()
            },
        ] {
            assert!(select_ramp_feed(&input).is_err());
        }
    }
    for field in [
        "cutting_feed_ceiling_mm_min",
        "axial_feed_ceiling_mm_min",
        "machine_feed_ceiling_mm_min",
        "tool_feed_ceiling_mm_min",
        "ramp_angle_deg",
        "tool_max_ramp_angle_deg",
    ] {
        rejects("select_ramp_feed", json!(ramp()), field, json!(true));
    }
}

#[test]
fn bore_ramp_applies_orbit_correction_once() {
    let h = helical_circular_feed(&HelicalFeedInput {
        feed_mm_min: 497.312156,
        input_reference: HelicalFeedReference::ContourXy,
        contour_diameter_mm: 12.4127,
        cutter_diameter_mm: 6.35,
        side: Side::Internal,
        axial_pitch_mm_per_orbit: 0.5,
        max_feed_mm_min: 1000.,
        max_axial_feed_mm_min: None,
    })
    .unwrap();
    let r = select_ramp_feed(&RampFeedInput {
        cutting_feed_ceiling_mm_min: h.tool_center_3d_feed_mm_min,
        axial_feed_ceiling_mm_min: 74.596823,
        ramp_angle_deg: (0.5 / (PI * h.tool_center_diameter_mm)).atan().to_degrees(),
        ..ramp()
    })
    .unwrap();
    close(r.path_feed_mm_min, 242.984454);
    close(r.axial_feed_mm_min, 497.312156 * 0.5 / (PI * 12.4127));
    assert!(r.path_feed_mm_min > 74.596823);
}

fn shallow() -> ShallowRampInput {
    ShallowRampInput {
        slotting_feed_mm_min: 250.,
        ramp_capable: Some(true),
        ramp_angle_deg: 1.5,
        axial_feed_ceiling_mm_min: 75.,
        machine_feed_ceiling_mm_min: 1000.,
        tool_feed_ceiling_mm_min: None,
        tool_max_ramp_angle_deg: None,
    }
}

#[test]
fn shallow_ramp_estimate_reports_its_basis_and_respects_caps() {
    let r = estimate_shallow_ramp_feed(&shallow()).unwrap();
    assert_eq!(r.path_feed_mm_min, 125.);
    assert_eq!(r.cutting_feed_ratio, 0.5);
    assert_eq!(r.slotting_feed_reference_mm_min, Some(250.));
    assert_eq!(r.slotting_feed_fraction, Some(0.5));
    assert!(r.ramp_capability_confirmed);
    assert_eq!(r.basis, "half_slotting_feed_heuristic");
    assert!(!r.entry_load_validated && !r.tool_angle_limit_checked);
    assert_eq!(json!(r)["path_feed_mm_min"], 125.);
    let r = estimate_shallow_ramp_feed(&ShallowRampInput {
        ramp_angle_deg: 3.,
        axial_feed_ceiling_mm_min: 1.,
        ..shallow()
    })
    .unwrap();
    close(r.axial_feed_mm_min, 1.);
    close(r.path_feed_mm_min, 1. / 3f64.to_radians().sin());
    assert!(r.cutting_feed_ratio < 0.5);
    assert_eq!(r.limiting_factors, ["axial"]);
    for (input, feed) in [
        (
            ShallowRampInput {
                tool_feed_ceiling_mm_min: Some(50.),
                ..shallow()
            },
            50.,
        ),
        (
            ShallowRampInput {
                machine_feed_ceiling_mm_min: 40.,
                ..shallow()
            },
            40.,
        ),
    ] {
        assert_eq!(
            estimate_shallow_ramp_feed(&input).unwrap().path_feed_mm_min,
            feed
        );
    }
    assert!(estimate_shallow_ramp_feed(&ShallowRampInput {
        tool_max_ramp_angle_deg: Some(1.),
        ..shallow()
    })
    .unwrap_err()
    .message
    .contains("exceeds"));
}

#[test]
fn shallow_ramp_requires_capability_known_angle_and_valid_reference() {
    for capable in [None, Some(false)] {
        assert!(estimate_shallow_ramp_feed(&ShallowRampInput {
            ramp_capable: capable,
            ..shallow()
        })
        .unwrap_err()
        .message
        .contains("preserve source"));
    }
    for angle in [0., -1., 3.01, 90., f64::NAN, f64::INFINITY] {
        assert!(estimate_shallow_ramp_feed(&ShallowRampInput {
            ramp_angle_deg: angle,
            ..shallow()
        })
        .unwrap_err()
        .message
        .contains("preserve source"));
    }
    for v in INVALID_POSITIVE {
        assert!(estimate_shallow_ramp_feed(&ShallowRampInput {
            slotting_feed_mm_min: v,
            ..shallow()
        })
        .is_err());
    }
    for (field, v) in [
        ("ramp_capable", json!(1)),
        ("ramp_capable", json!("true")),
        ("slotting_feed_mm_min", json!(true)),
        ("ramp_angle_deg", json!(true)),
    ] {
        rejects("estimate_shallow_ramp_feed", json!(shallow()), field, v);
    }
}

fn circle() -> PlanarFeedInput {
    PlanarFeedInput {
        feed_mm_min: 600.,
        input_reference: PlanarFeedReference::Contour,
        contour_diameter_mm: 20.,
        cutter_diameter_mm: 10.,
        side: Side::Internal,
        max_feed_mm_min: 6000.,
    }
}

#[test]
fn circular_feeds_preserve_orbit_time_in_both_directions() {
    for (side, d, f) in [(Side::Internal, 10., 300.), (Side::External, 30., 900.)] {
        let r = planar_circular_feed(&PlanarFeedInput { side, ..circle() }).unwrap();
        assert_eq!(r.tool_center_diameter_mm, d);
        assert_eq!(r.tool_center_feed_mm_min, f);
        close(PI * d / f, PI * 20. / 600.);
        assert!(r.within_feed_limit);
        let back = planar_circular_feed(&PlanarFeedInput {
            side,
            input_reference: PlanarFeedReference::ToolCenter,
            feed_mm_min: r.tool_center_feed_mm_min,
            ..circle()
        })
        .unwrap();
        assert_eq!(back.tool_center_feed_mm_min, f);
        close(back.contour_feed_mm_min, 600.);
        assert_eq!(back.applied_multiplier, 1.);
        assert_eq!(json!(back)["input_reference"], "tool_center");
    }
    let large = planar_circular_feed(&PlanarFeedInput {
        contour_diameter_mm: 1e9,
        ..circle()
    })
    .unwrap();
    assert!((large.tool_center_feed_mm_min - 600.).abs() <= 600. * 1e-7);
}

#[test]
fn circular_conversion_reports_final_feed_limit_without_clamping() {
    for cap in [700., 900.] {
        let r = planar_circular_feed(&PlanarFeedInput {
            side: Side::External,
            max_feed_mm_min: cap,
            ..circle()
        })
        .unwrap();
        assert_eq!(r.tool_center_feed_mm_min, 900.);
        assert_eq!(r.within_feed_limit, cap == 900.);
    }
}

#[test]
fn circular_conversion_rejects_ambiguous_conventions_invalid_geometry_and_overflow() {
    for d in [10., 9.] {
        assert!(planar_circular_feed(&PlanarFeedInput {
            contour_diameter_mm: d,
            ..circle()
        })
        .unwrap_err()
        .message
        .contains("exceed"));
    }
    for v in INVALID_POSITIVE {
        for input in [
            PlanarFeedInput {
                feed_mm_min: v,
                ..circle()
            },
            PlanarFeedInput {
                contour_diameter_mm: v,
                ..circle()
            },
            PlanarFeedInput {
                cutter_diameter_mm: v,
                ..circle()
            },
            PlanarFeedInput {
                max_feed_mm_min: v,
                ..circle()
            },
        ] {
            assert!(planar_circular_feed(&input)
                .unwrap_err()
                .message
                .contains("finite and positive"));
        }
    }
    for field in [
        "feed_mm_min",
        "contour_diameter_mm",
        "cutter_diameter_mm",
        "max_feed_mm_min",
    ] {
        rejects("planar_circular_feed", json!(circle()), field, json!(true));
    }
    rejects(
        "planar_circular_feed",
        json!(circle()),
        "side",
        json!("inside"),
    );
    rejects(
        "planar_circular_feed",
        json!(circle()),
        "input_reference",
        json!("auto"),
    );
    assert!(planar_circular_feed(&PlanarFeedInput {
        side: Side::External,
        contour_diameter_mm: 1e308,
        cutter_diameter_mm: 1e308,
        ..circle()
    })
    .unwrap_err()
    .message
    .contains("numeric range"));
}

fn profiles(tool: ToolProfile, material: &str, strategy: &str) -> ProfileSnapshot {
    ProfileSnapshot {
        machine: serde_json::from_value(json!({
            "name":"bench mill","min_rpm":300,"max_rpm":4250,"peak_torque_rpm":3500,
            "max_feed_mm_min":6000,"spindle_power_kw":0.746,"power_scale":0.9,"torque_scale":0.9,
            "surface_speed_scale":0.9,"chipload_scale":0.9
        }))
        .unwrap(),
        family: builtin_tool_family(&tool.family).unwrap(),
        tool,
        material: builtin_material(material).unwrap(),
        strategy: Some(builtin_strategy(strategy).unwrap()),
        provenance: Default::default(),
    }
}

fn drill(diameter: f64, material: &str, lips: i32) -> ToolProfile {
    serde_json::from_value(
        json!({"name":"twist drill","family":"drill","tool_material":material,
        "diameter_mm":diameter,"flutes":lips,"stickout_mm":10.*diameter+20.}),
    )
    .unwrap()
}

const INCH: f64 = 25.4;

#[test]
fn hss_diameter_bands_include_the_upper_endpoint() {
    for (d, band, low, high) in [
        (1.5875, "1/16-1/8 in", 0.001, 0.003),
        (3.175, "1/16-1/8 in", 0.001, 0.003),
        (3.2, "1/8-1/4 in", 0.003, 0.007),
        (6.35, "1/8-1/4 in", 0.003, 0.007),
        (6.36, "1/4-1/2 in", 0.005, 0.009),
        (12.7, "1/4-1/2 in", 0.005, 0.009),
        (19.05, "1/2-3/4 in", 0.008, 0.014),
        (25.4, "3/4-1 in", 0.011, 0.017),
        (26., "over 1 in", 0.015, 0.025),
    ] {
        let feed = generic_drill_feed(&drill(d, "hss", 2), "steel_1018").unwrap();
        close(feed.feed_per_rev_mm.minimum, low * INCH);
        close(feed.feed_per_rev_mm.maximum, high * INCH);
        assert!(feed
            .description
            .contains(&format!("{band} band, medium to heavy")));
        assert_eq!(
            feed.reference,
            "https://www.redlinetools.com/customer/docs/RedLineToolsDrillsTechInfo.pdf"
        );
    }
}

#[test]
fn hss_single_rate_and_small_diameter_scaling() {
    let feed = generic_drill_feed(&drill(6.35, "hss", 2), "steel_4140").unwrap();
    close(feed.feed_per_rev_mm.minimum, 0.003 * INCH);
    close(feed.feed_per_rev_mm.maximum, 0.005 * INCH);
    assert_eq!(feed.text(),"0.076-0.127 mm/rev (RedLine's HSS drill feeds for a 6.35 mm drill in steel_4140, 1/8-1/4 in band, medium)");
    let feed = generic_drill_feed(&drill(1., "hss", 2), "aluminum").unwrap();
    close(feed.feed_per_rev_mm.minimum, 0.001 * INCH / 1.5875);
    close(feed.feed_per_rev_mm.maximum, 0.003 * INCH / 1.5875);
    assert!(feed
        .description
        .contains("1/16-1/8 in band scaled down to the diameter"));
}

#[test]
fn carbide_interpolates_per_lip_and_holds_the_last_diameter() {
    for (d, material, ipr) in [
        (6.35, "steel_1018", 0.002),
        (12.7, "steel_4140", 0.003),
        (9.525, "steel_1018", 0.003),
        (1.5875, "steel_1018", 0.0005),
        (19.05, "aluminum", 0.005),
        (25.4, "aluminum", 0.005),
        (30., "cast_iron", 0.012),
    ] {
        let feed = generic_drill_feed(&drill(d, "carbide", 2), material).unwrap();
        assert!(feed.feed_per_rev_mm.is_fixed());
        close(feed.feed_per_rev_mm.minimum, ipr * INCH * 2.);
        assert_eq!(
            feed.description,
            format!(
                "RedLine's general-purpose carbide drill feed for a {d} mm drill in {material}"
            )
        );
    }
}

#[test]
fn drill_feed_per_revolution_scales_with_lip_count() {
    for (tool, material) in [("carbide", "steel_1018"), ("hss", "aluminum")] {
        let rate = |lips| {
            generic_drill_feed(&drill(10., tool, lips), material)
                .unwrap()
                .feed_per_rev_mm
        };
        close(rate(3).maximum, rate(2).maximum * 1.5);
    }
}

#[test]
fn drilling_speed_rows_have_feeds_and_missing_tables_fail_explicitly() {
    let speeds: Value =
        serde_json::from_str(include_str!("../src/tables/generic_drilling_speeds.json")).unwrap();
    for (material, row) in speeds["materials"].as_object().unwrap() {
        for tool in row.as_object().unwrap().keys() {
            generic_drill_feed(&drill(6., tool, 2), material).unwrap();
        }
    }
    let mut spot = drill(3., "hss", 2);
    spot.family = "spot_drill".into();
    for (tool, material, reason) in [
        (spot, "aluminum", "covers twist drills, not spot_drill"),
        (
            drill(6., "hss", 2),
            "aluminum_cast_high_silicon",
            "no generic drill feed for aluminum_cast_high_silicon with hss drills",
        ),
        (
            drill(6., "cobalt", 2),
            "aluminum",
            "no generic drill feed for aluminum with cobalt drills",
        ),
    ] {
        let e = generic_drill_feed(&tool, material).unwrap_err();
        assert_eq!(e.kind, "MissingDrillFeed");
        assert!(e.message.contains(reason));
    }
}

fn drill_cut(p: &ProfileSnapshot, depth: f64) -> CalculationOutcome {
    calculate(
        p,
        &CalculationOptions {
            doc_mm: Range::fixed(depth),
            woc_mm: Range::fixed(p.tool.diameter_mm),
            restarts: 8,
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn drill_table_provenance_and_exact_tool_override() {
    let mut p = profiles(drill(6.35, "hss", 2), "steel_1018", "standard");
    let defaults = resolve_defaults(&p, &DefaultOptions::default()).unwrap();
    let chip = &defaults["chipload"];
    assert_eq!(chip.input_source, "drill_feed_table");
    close(chip.base_range.minimum, 0.003 * INCH);
    let out = drill_cut(&p, 12.);
    assert!(out.result.is_some(), "{:?}", out.error);
    assert!(out.warnings.iter().any(|w|w=="Drill feed from 0.076-0.178 mm/rev (RedLine's HSS drill feeds for a 6.35 mm drill in steel_1018, 1/8-1/4 in band, medium to heavy)."));
    p.tool.material_overrides.insert(
        "steel_1018".into(),
        ToolMaterialOverride {
            chipload_mm: Some(Range::new(0.05, 0.06).unwrap()),
            ..Default::default()
        },
    );
    assert_eq!(
        resolve_defaults(&p, &DefaultOptions::default()).unwrap()["chipload"].input_source,
        "profile"
    );
}

#[test]
fn heavy_drill_slows_below_table_and_names_the_limiting_constraint() {
    let out = drill_cut(&profiles(drill(10., "hss", 2), "aluminum", "standard"), 20.);
    let mut cut = out.result.unwrap();
    assert!((0.0467 - 1e-6..0.127).contains(&cut.chipload_mm));
    let prefix=format!("Drill feed {:.3} mm/rev is below the 0.127 mm/rev its feed data starts at, to keep within the spindle's torque",cut.chipload_mm);
    assert!(out.warnings.iter().any(|w| w.starts_with(&prefix)));
    cut.torque_nm = 1.8;
    cut.available_torque_nm = 1.83;
    cut.power_kw = 0.75;
    cut.thrust_force_n = Some(640.);
    for (limits, why) in [
        (
            json!({"torque":1,"rpm":1}),
            "the spindle's torque (1.80 of 1.83 N m)",
        ),
        (
            json!({"power":0.995,"torque":0.9}),
            "the spindle's power (0.75 kW)",
        ),
        (
            json!({"thrust":1,"torque":0.5}),
            "the machine's thrust limit (640 N)",
        ),
        (json!({"rpm":1}), "the machine's limits"),
    ] {
        cut.constraint_utilization = serde_json::from_value(limits).unwrap();
        assert_eq!(slowed_feed_reason(&cut), format!("to keep within {why}"));
    }
}

fn facing() -> FacingLimitInput {
    FacingLimitInput {
        aggressiveness: 50.,
        requested_max_doc_mm: 9.6,
        facing_limits: json!({
            "chipload_mm":{"minimum":0.04,"maximum":0.1},"max_axial_doc_mm":2,
            "source":"Declared cutter / insert / aluminum data","basis":"user_assumption"
        }),
    }
}

#[test]
fn facing_aggression_only_changes_the_upper_bound() {
    for (level, upper) in [(0., 0.04), (50., 0.07), (100., 0.1)] {
        let r = resolve_facing_limits(&FacingLimitInput {
            aggressiveness: level,
            ..facing()
        })
        .unwrap();
        assert_eq!(r.chipload_mm.minimum, 0.04);
        close(r.chipload_mm.maximum, upper);
        assert_eq!(r.original_chipload_mm, Range::new(0.04, 0.1).unwrap());
        assert_eq!(
            (r.max_doc_mm, r.requested_max_doc_mm, r.max_axial_doc_mm),
            (2., 9.6, 2.)
        );
        assert_eq!(r.basis, "user_assumption");
        assert!(!r.insert_load_validated);
        assert_eq!(json!(r)["source"], facing().facing_limits["source"]);
    }
    let mut fixed = FacingLimitInput {
        requested_max_doc_mm: 0.5,
        aggressiveness: 100.,
        ..facing()
    };
    fixed.facing_limits["chipload_mm"]["maximum"] = json!(0.04);
    fixed.facing_limits["basis"] = json!("manufacturer");
    let r = resolve_facing_limits(&fixed).unwrap();
    assert_eq!(r.max_doc_mm, 0.5);
    assert_eq!(r.chipload_mm, Range::fixed(0.04));
    assert!(!r.insert_load_validated);
}

#[test]
fn facing_rejects_invalid_ranges_depth_and_provenance() {
    for field in ["minimum", "maximum"] {
        for v in [json!(0), json!(-1), json!(true), json!("0.04"), Value::Null] {
            let mut input = facing();
            input.facing_limits["chipload_mm"][field] = v;
            assert!(resolve_facing_limits(&input).is_err());
        }
    }
    for v in INVALID_POSITIVE {
        assert!(resolve_facing_limits(&FacingLimitInput {
            requested_max_doc_mm: v,
            ..facing()
        })
        .is_err());
    }
    for v in [json!(0), json!(-1), json!(true), Value::Null] {
        let mut input = facing();
        input.facing_limits["max_axial_doc_mm"] = v;
        assert!(resolve_facing_limits(&input).is_err());
    }
    for v in [-1., 101., f64::INFINITY, f64::NAN] {
        assert!(resolve_facing_limits(&FacingLimitInput {
            aggressiveness: v,
            ..facing()
        })
        .is_err());
    }
    for v in [json!(true), Value::Null] {
        rejects(
            "resolve_facing_limits",
            json!(facing()),
            "requested_max_doc_mm",
            v,
        );
    }
    for v in [json!(true), json!("50")] {
        rejects(
            "resolve_facing_limits",
            json!(facing()),
            "aggressiveness",
            v,
        );
    }
    for v in [Value::Null, json!({}), json!({"chipload_mm":{}})] {
        rejects("resolve_facing_limits", json!(facing()), "facing_limits", v);
    }
    for (field, v) in [
        ("source", json!(" ")),
        ("source", Value::Null),
        ("basis", json!("inferred_from_operation")),
        ("chipload_mm", json!({"minimum":0.1,"maximum":0.04})),
    ] {
        let mut input = facing();
        input.facing_limits[field] = v;
        assert!(resolve_facing_limits(&input).is_err());
    }
}

#[test]
fn facing_calculation_preserves_floor_even_if_power_makes_it_infeasible() {
    let tool = serde_json::from_value(
        json!({"name":"50mm Face Mill APKT1604","family":"face_mill",
        "tool_material":"carbide","diameter_mm":50,"flutes":4,"stickout_mm":29,
        "flute_length_mm":12,"helix_angle_deg":0,"max_deflection_mm":0.05}),
    )
    .unwrap();
    let mut p = profiles(tool, "aluminum", "facing");
    for (level, depth, power) in [(0., 0.5, 0.746), (100., 9.6, 1e-7)] {
        p.machine.spindle_power_kw = power;
        let r = resolve_facing_limits(&FacingLimitInput {
            aggressiveness: level,
            requested_max_doc_mm: depth,
            ..facing()
        })
        .unwrap();
        let out = calculate(
            &p,
            &CalculationOptions {
                doc_mm: Range::new(0.1, r.max_doc_mm).unwrap(),
                woc_mm: Range::fixed(20.),
                surface_speed: Some(Range::fixed(100.)),
                chipload: Some(r.chipload_mm),
                restarts: 0,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(out.request.constraints.chipload_mm, r.chipload_mm);
        assert_eq!(out.request.constraints.chipload_mm.minimum, 0.04);
        if level == 0. {
            let cut = out.result.unwrap();
            assert_eq!(cut.chipload_mm, 0.04);
            assert!(cut.doc_mm <= 0.5);
        } else {
            assert!(out.result.is_none());
            assert!(out.error.is_some());
        }
    }
}

fn mode(operation: &str) -> OperationModeInput {
    OperationModeInput {
        operation: operation.into(),
        cutter_family: "flat_endmill".into(),
        default_profile: "standard".into(),
        calculation_mode: "default".into(),
        radial_chip_thinning: None,
    }
}

#[test]
fn mode_choices_depend_on_native_operation_and_geometry() {
    for family in ["flat_endmill", "single_flute_endmill", "bullnose_endmill"] {
        assert_eq!(
            supported_modes("adaptive2d", family),
            ["default", "roughing", "hsm"]
        );
        assert_eq!(
            supported_modes("adaptive", family),
            supported_modes("adaptive2d", family)
        );
        let caps = operation_mode_capabilities("contour2d", family);
        assert_eq!(caps.supported_modes, ["default", "roughing", "finishing"]);
        assert!(caps.radial_chip_thinning_supported);
        assert_eq!(
            caps.radial_chip_thinning_choices,
            [None, Some(false), Some(true)]
        );
    }
    for op in [
        "face",
        "bore",
        "drill",
        "adaptive_roughing",
        "roughing",
        "unknown",
    ] {
        let caps = operation_mode_capabilities(op, "flat_endmill");
        assert_eq!(caps.supported_modes, ["default"]);
        assert!(!caps.radial_chip_thinning_supported);
        assert_eq!(caps.radial_chip_thinning_choices, [None]);
        for intent in ["roughing", "finishing", "hsm"] {
            let input = OperationModeInput {
                calculation_mode: intent.into(),
                ..mode(op)
            };
            assert!(resolve_operation_mode(&input)
                .unwrap_err()
                .message
                .contains("unsupported"));
        }
        for flag in [true, false] {
            let input = OperationModeInput {
                radial_chip_thinning: Some(flag),
                ..mode(op)
            };
            assert!(resolve_operation_mode(&input)
                .unwrap_err()
                .message
                .contains("only"));
        }
    }
    for family in ["face_mill", "ball_endmill", "chamfer_mill", "drill"] {
        assert_eq!(supported_modes("adaptive2d", family), ["default"]);
        let input = OperationModeInput {
            cutter_family: family.into(),
            calculation_mode: "hsm".into(),
            ..mode("adaptive2d")
        };
        assert!(resolve_operation_mode(&input)
            .unwrap_err()
            .message
            .contains("unsupported"));
    }
}

#[test]
fn operation_mode_and_correction_require_exact_types_and_values() {
    for v in [Value::Null, json!(true), json!(1)] {
        rejects(
            "resolve_operation_mode",
            json!(mode("adaptive2d")),
            "calculation_mode",
            v,
        );
    }
    for v in ["HSM", "chip_thinning", ""] {
        let input = OperationModeInput {
            calculation_mode: v.into(),
            ..mode("adaptive2d")
        };
        assert!(resolve_operation_mode(&input)
            .unwrap_err()
            .message
            .contains("calculation_mode"));
    }
    for v in [json!(0), json!(1), json!("true"), json!("false")] {
        rejects(
            "resolve_operation_mode",
            json!(mode("contour2d")),
            "radial_chip_thinning",
            v,
        );
    }
}

#[test]
fn hsm_intent_is_independent_of_feed_correction() {
    let r = resolve_operation_mode(&OperationModeInput {
        calculation_mode: "hsm".into(),
        radial_chip_thinning: Some(false),
        ..mode("adaptive2d")
    })
    .unwrap();
    assert_eq!(r.profile, "adaptive_roughing");
    assert_eq!(r.radial_chip_thinning, Some(false));
    assert_eq!(r.radial_policy, "disabled_cam_or_user_owned");
    assert_eq!(r.objective, "maximize_mrr");
    assert!(!r.finish_quality_validated && !r.transient_engagement_validated);
}

#[test]
fn automatic_drill_speed_reports_only_an_unreachable_range() {
    let mut p = profiles(drill(6.35, "hss", 2), "steel_1018", "standard");
    p.machine.min_rpm = 1.;
    let source = resolve_automatic_surface_speed(&p, &AutomaticSpeedOptions::default())
        .unwrap()
        .source_range_m_min;
    let threshold = source.minimum * 1000. / (PI * p.tool.diameter_mm);
    for factor in [0.9, 1.1] {
        p.machine.max_rpm = threshold * factor;
        let result = drill_cut(&p, 12.);
        let caps: Vec<_> = result
            .causes
            .iter()
            .filter(|cause| cause.code == CauseCode::SpindleTopSpeed)
            .collect();
        assert_eq!(caps.len(), usize::from(factor < 1.));
        if let [cap] = caps.as_slice() {
            close(cap.observed, source.minimum * factor);
            close(cap.limit, source.minimum);
        }
    }
}
