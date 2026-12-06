use chipwise_feeds::{
    calculator::{builtin_material, builtin_strategy},
    *,
};
use serde_json::{json, Value};

fn profiles(profile: &str) -> ProfileSnapshot {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-feeds/calculator.json"
    ))
    .unwrap();
    let mut p: ProfileSnapshot =
        serde_json::from_value(fixture["cases"][0]["input"]["profiles"].clone()).unwrap();
    let resolved = resolve_cut_profile("", "flat_endmill", profile).unwrap();
    let strategy = p.strategy.as_mut().unwrap();
    strategy.name = resolved["profile"]["strategy_profile"]
        .as_str()
        .unwrap()
        .into();
    strategy.adaptive = profile == "roughing";
    if profile.contains("finishing") {
        strategy.deflection_policy = Some("limit".into());
        strategy.deflection_scale = Some(1.0);
    }
    p
}

fn options(profile: &str) -> ProfiledOptions {
    ProfiledOptions {
        cutting_profile: profile.into(),
        restarts: 4,
        ..Default::default()
    }
}

#[test]
fn plastics_finish_respects_the_minimum_chip_at_light_radial_engagement() {
    let mut p = profiles("wall_finishing");
    p.strategy = builtin_strategy("profile_finishing");
    p.material = builtin_material("acetal").unwrap();
    p.tool.diameter_mm = 12.0;
    p.tool.flutes = 3;
    p.tool.max_deflection_mm = 0.05;
    p.tool.material_overrides.clear();
    p.machine.min_rpm = 3_000.0;
    p.machine.max_rpm = 24_000.0;
    p.machine.max_feed_mm_min = 3_500.0;
    p.machine.speed_ranges.clear();
    let inputs = ProfiledOptions {
        fixed_doc_mm: Some(5.0),
        fixed_woc_mm: Some(0.3),
        cut_load_percent: 100.0,
        ..options("wall_finishing")
    };
    let corrected = calculate_profiled(&p, &inputs).unwrap().calculation;
    let result = corrected
        .result
        .expect("slower compensated finish must fit");
    let floor = corrected.request.constraints.chipload_mm.minimum;
    let speed_floor_rpm = 305.0 * 1.05 * 1000.0 / (std::f64::consts::PI * p.tool.diameter_mm);
    let radial_ratio: f64 = 0.3 / 12.0;
    let thinning = 2.0 * (radial_ratio * (1.0 - radial_ratio)).sqrt();
    let max_chip = thinning * result.feed_mm_min / (result.rpm * f64::from(p.tool.flutes));
    assert!(result.rpm >= p.machine.min_rpm);
    assert!(result.rpm < speed_floor_rpm);
    assert!(result.feed_mm_min <= p.machine.max_feed_mm_min);
    assert!(max_chip >= floor - 1e-9, "{max_chip} < {floor}");
    assert!(
        (result
            .feed_diagnostics
            .unwrap()
            .max_chip_thickness_mm
            .unwrap()
            - max_chip)
            .abs()
            < 1e-9
    );
    assert!(corrected
        .warnings
        .iter()
        .all(|note| !note.contains("may rub")));

    p.machine.min_rpm = 9_000.0;
    let fallback = calculate_profiled(&p, &inputs).unwrap().calculation;
    let result = fallback
        .result
        .expect("an uncompensated finish can still fit");
    assert!(result.rpm >= p.machine.min_rpm);
    assert!(fallback
        .warnings
        .iter()
        .any(|note| note.contains("may rub")));
}

#[test]
fn profile_suggestions_are_context_only_and_overridable() {
    assert_eq!(
        resolve_cut_profile("adaptive2d", "flat_endmill", "auto").unwrap()["resolved"],
        "roughing"
    );
    assert_eq!(
        resolve_cut_profile("model_area_clearance", "flat_endmill", "auto").unwrap()["resolved"],
        "roughing"
    );
    assert_eq!(
        resolve_cut_profile("contour2d", "flat_endmill", "slotting").unwrap()["resolved"],
        "slotting"
    );
    assert_eq!(
        resolve_cut_profile("unknown", "flat_endmill", "auto").unwrap()["resolved"],
        "source_data"
    );
    assert!(resolve_cut_profile("contour2d", "ball_endmill", "slotting").is_err());
    assert!(resolve_cut_profile("contour2d", "flat_endmill", "missing").is_err());
    let catalog = cut_profile_catalog();
    assert_eq!(catalog["profiles"].as_array().unwrap().len(), 13);
    assert_eq!(catalog["load_control"]["default_percent"], 50);
}

#[test]
fn public_thread_profile_requires_a_declared_thread_mill() {
    for operation in ["thread", "thread_milling"] {
        for family in ["flat_endmill", "single_flute_endmill", "bullnose_endmill"] {
            assert_eq!(
                resolve_cut_profile(operation, family, "auto").unwrap()["resolved"],
                "source_data"
            );
            assert!(resolve_cut_profile(operation, family, "thread_milling").is_err());
        }
        assert_eq!(
            resolve_cut_profile(operation, "thread_mill", "auto").unwrap()["resolved"],
            "thread_milling"
        );
        assert_eq!(
            resolve_cut_profile(operation, "thread_mill", "thread_milling").unwrap()["resolved"],
            "thread_milling"
        );
    }
}

#[test]
fn shared_phase_force_budget_is_absolute_and_does_not_apply_slider_twice() {
    let p = profiles("slotting");
    let inputs = ProfiledOptions {
        fixed_doc_mm: Some(0.5),
        surface_speed: Some(Range::fixed(60.0)),
        cut_load_percent: 100.0,
        ..options("slotting")
    };
    let full = calculate_profiled(&p, &inputs).unwrap();
    let reference = full.calculation.result.as_ref().unwrap();
    let relaxed_budget = reference.cutting_force_n * 2.0;
    let shared = calculate_profiled(
        &p,
        &ProfiledOptions {
            shared_force_budget_n: Some(relaxed_budget),
            cut_load_percent: 0.0,
            ..inputs.clone()
        },
    )
    .unwrap();
    let result = shared.calculation.result.as_ref().unwrap();
    assert_eq!(result.feed_mm_min, reference.feed_mm_min);
    assert_eq!(shared.load_diagnostics["force_budget_n"], relaxed_budget);
    assert_eq!(
        shared.load_diagnostics["budget_basis"],
        "shared_operation_force_budget"
    );
    assert!(shared.load_diagnostics["budget_fraction"].is_null());
    let tight_budget = reference.cutting_force_n * 0.9;
    let tight = calculate_profiled(
        &p,
        &ProfiledOptions {
            shared_force_budget_n: Some(tight_budget),
            ..inputs.clone()
        },
    )
    .unwrap();
    let result = tight.calculation.result.as_ref().unwrap();
    assert!(result.cutting_force_n <= tight_budget);
    assert!(result.feed_mm_min < reference.feed_mm_min);
    assert_eq!(
        tight.calculation.request.constraints.chipload_mm,
        full.calculation.request.constraints.chipload_mm
    );
    let impossible = calculate_profiled(
        &p,
        &ProfiledOptions {
            shared_force_budget_n: Some(reference.cutting_force_n * 0.01),
            ..inputs.clone()
        },
    )
    .unwrap();
    assert!(impossible.calculation.result.is_none());
    assert_eq!(impossible.load_diagnostics["status"], "budget_infeasible");
    for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(calculate_profiled(
            &p,
            &ProfiledOptions {
                shared_force_budget_n: Some(invalid),
                ..inputs.clone()
            }
        )
        .is_err());
    }
}

#[test]
fn load_slider_has_versioned_normal_and_nested_force_budgets() {
    let p = profiles("roughing");
    let mut reference = None;
    let mut last_budget = 0.0;
    for (percent, fraction) in [(0.0, 0.35), (50.0, 0.75), (100.0, 1.0)] {
        let outcome = calculate_profiled(
            &p,
            &ProfiledOptions {
                cut_load_percent: percent,
                ..options("roughing")
            },
        )
        .unwrap();
        assert_eq!(outcome.load_diagnostics["budget_fraction"], fraction);
        let force = outcome.load_diagnostics["reference_force_n"]
            .as_f64()
            .unwrap();
        if let Some(old) = reference {
            assert_eq!(force, old);
        }
        reference = Some(force);
        let budget = outcome.load_diagnostics["force_budget_n"].as_f64().unwrap();
        assert!(budget > last_budget);
        last_budget = budget;
        let result = outcome
            .calculation
            .result
            .as_ref()
            .expect("roughing envelope should contain a feasible cut");
        assert!(result.cutting_force_n <= budget * (1.0 + 1e-9));
        assert!(result.chipload_mm >= outcome.calculation.request.constraints.chipload_mm.minimum);
        assert!(
            result.surface_speed_m_min
                >= outcome
                    .calculation
                    .request
                    .constraints
                    .surface_speed_m_min
                    .minimum
        );
        assert_eq!(outcome.load_diagnostics["peak_force_is_budgeted"], false);
    }
    assert!(cut_load_fraction(-1.0).is_err());
    assert!(cut_load_fraction(f64::NAN).is_err());
    assert!(cut_load_fraction(101.0).is_err());
}

#[test]
fn tool_reach_is_intersected_before_search_and_explicit_minimum_is_hard() {
    let mut p = profiles("wall_finishing");
    p.tool.flute_length_mm = Some(3.0);
    let o = calculate_profiled(
        &p,
        &ProfiledOptions {
            max_doc_mm: Some(80.0),
            cut_load_percent: 100.0,
            ..options("wall_finishing")
        },
    )
    .unwrap();
    assert_eq!(o.resolved_bounds["doc_mm"]["maximum"], 3.0);
    assert!(o.calculation.result.as_ref().unwrap().doc_mm <= 3.0);
    assert!(calculate_profiled(
        &p,
        &ProfiledOptions {
            min_doc_mm: Some(4.0),
            max_doc_mm: Some(80.0),
            ..options("wall_finishing")
        }
    )
    .is_err());
}

#[test]
fn no_native_width_control_is_reported_as_fixed_assumption() {
    let p = profiles("wall_finishing");
    let o = calculate_profiled(
        &p,
        &ProfiledOptions {
            optimize_woc: false,
            cut_load_percent: 100.0,
            ..options("wall_finishing")
        },
    )
    .unwrap();
    assert_eq!(o.resolved_bounds["woc_role"], "assumed_fixed");
    let width = o.calculation.request.constraints.woc_mm;
    assert!(width.is_fixed());
    assert_eq!(width.minimum, p.tool.diameter_mm * 0.04);
    let o = calculate_profiled(
        &p,
        &ProfiledOptions {
            fixed_doc_mm: Some(0.01),
            fixed_woc_mm: Some(0.01),
            cut_load_percent: 100.0,
            ..options("wall_finishing")
        },
    )
    .unwrap();
    assert_eq!(o.resolved_bounds["doc_role"], "user_fixed");
    assert_eq!(o.calculation.request.constraints.doc_mm, Range::fixed(0.01));
}

#[test]
fn slotting_never_optimizes_away_full_width_engagement() {
    let p = profiles("slotting");
    let o = calculate_profiled(
        &p,
        &ProfiledOptions {
            cut_load_percent: 100.0,
            ..options("slotting")
        },
    )
    .unwrap();
    assert_eq!(
        o.calculation.request.constraints.woc_mm,
        Range::fixed(p.tool.diameter_mm)
    );
    assert_eq!(o.resolved_bounds["woc_role"], "profile_fixed");
    assert!(calculate_profiled(
        &p,
        &ProfiledOptions {
            fixed_woc_mm: Some(0.2),
            ..options("slotting")
        }
    )
    .is_err());
}

#[test]
fn load_cannot_weaken_required_finish_or_escape_fixed_cut_constraints() {
    let p = profiles("wall_finishing");
    let o = calculate_profiled(
        &p,
        &ProfiledOptions {
            max_deflection_mm: Some(50.0),
            cut_load_percent: 100.0,
            ..options("wall_finishing")
        },
    )
    .unwrap();
    assert_eq!(
        o.calculation.request.constraints.max_deflection_mm,
        Some(p.tool.max_deflection_mm)
    );
    let fixed = ProfiledOptions {
        fixed_doc_mm: Some(1.0),
        fixed_woc_mm: Some(0.1),
        surface_speed: Some(Range::fixed(60.0)),
        chipload: Some(Range::fixed(0.02)),
        cut_load_percent: 0.0,
        ..options("wall_finishing")
    };
    let o = calculate_profiled(&p, &fixed).unwrap();
    assert!(o.calculation.result.is_none());
    assert_eq!(o.load_diagnostics["status"], "budget_infeasible");
    assert_eq!(
        o.calculation.request.constraints.chipload_mm,
        Range::fixed(0.02)
    );
    assert_eq!(
        o.calculation.request.constraints.surface_speed_m_min,
        Range::fixed(60.0)
    );
    let p = profiles("roughing");
    let o = calculate_profiled(
        &p,
        &ProfiledOptions {
            max_deflection_mm: Some(50.0),
            max_bending_stress_mpa: Some(5000.0),
            cut_load_percent: 100.0,
            ..options("roughing")
        },
    )
    .unwrap();
    assert_eq!(
        o.calculation.request.constraints.max_deflection_mm,
        Some(p.tool.max_deflection_mm * 4.0)
    );
    assert_eq!(
        o.calculation.request.constraints.max_bending_stress_mpa,
        Some(875.0)
    );
}

#[test]
fn face_mills_require_applicable_insert_limits_and_specialized_profiles_do_not_fake_milling() {
    let mut p = profiles("facing");
    p.tool.family = "face_mill".into();
    p.family.name = "face_mill".into();
    p.family.geometry = "face".into();
    assert!(calculate_profiled(&p, &options("facing"))
        .unwrap_err()
        .message
        .contains("facing limits"));
    let limits = json!({"chipload_mm":{"minimum":0.02,"maximum":0.1},"max_axial_doc_mm":1.2,"source":"test insert data","basis":"user_assumption"});
    let o = calculate_profiled(
        &p,
        &ProfiledOptions {
            surface_speed: Some(Range::fixed(60.0)),
            facing_limits: Some(limits),
            max_doc_mm: Some(50.0),
            cut_load_percent: 100.0,
            ..options("facing")
        },
    )
    .unwrap();
    assert_eq!(o.resolved_bounds["doc_mm"]["maximum"], 1.2);
    let p = profiles("roughing");
    let error = calculate_profiled(&p, &options("source_data")).unwrap_err();
    assert_eq!(error.kind, "UnsupportedOperation");
    assert!(calculate_profiled(&p, &options("wall_finishing"))
        .unwrap_err()
        .message
        .contains("strategy snapshot"));
}

#[test]
fn new_protocol_fields_do_not_change_legacy_options_defaults() {
    let old: CalculationOptions = serde_json::from_value(
        json!({"doc_mm":{"minimum":1,"maximum":2},"woc_mm":{"minimum":0.5,"maximum":1}}),
    )
    .unwrap();
    assert_eq!(old.workholding_mode, "normal");
    let new: ProfiledOptions = serde_json::from_value(json!({})).unwrap();
    assert_eq!(new.cut_load_percent, 50.0);
    assert!(new.optimize_doc && new.optimize_woc);
}

#[test]
fn shallow_ball_and_chamfer_cuts_use_actual_contact_diameter_for_rpm() {
    for (family, geometry, depth) in [
        ("ball_endmill", "ball", 0.2),
        ("chamfer_mill", "chamfer", 0.3),
    ] {
        let mut p = profiles("surface_finishing");
        p.tool.family = family.into();
        p.family.name = family.into();
        p.family.geometry = geometry.into();
        p.tool.ballnose = family == "ball_endmill";
        p.family.ballnose = p.tool.ballnose;
        p.tool.tip_diameter_mm = Some(0.5);
        p.tool.included_angle_deg = Some(90.0);
        let profile = if family == "ball_endmill" {
            "surface_finishing"
        } else {
            "chamfering"
        };
        let o = calculate_profiled(
            &p,
            &ProfiledOptions {
                fixed_doc_mm: Some(depth),
                fixed_woc_mm: Some(0.1),
                cut_load_percent: 100.0,
                ..options(profile)
            },
        )
        .unwrap();
        let result = o
            .calculation
            .result
            .expect("shallow contact should have a reachable automatic speed");
        assert!(result.effective_diameter_mm < p.tool.diameter_mm);
        assert!(result.rpm <= p.machine.max_rpm * (1.0 + 1e-9));
        assert_eq!(
            result.effective_diameter_mm,
            o.resolved_bounds["speed_cap_contact_diameter_mm"]
                .as_f64()
                .unwrap()
        );
    }
}

#[test]
fn chamfer_profiles_refuse_ambiguous_cone_geometry() {
    let mut p = profiles("surface_finishing");
    p.tool.family = "chamfer_mill".into();
    p.family.name = "chamfer_mill".into();
    p.family.geometry = "chamfer".into();
    let error = calculate_profiled(&p, &options("chamfering")).unwrap_err();
    assert!(error.message.contains("included_angle_deg"));
}

#[test]
fn indexable_face_auto_speed_resolves_before_defaults_and_explicit_bounds_win() {
    let mut p = profiles("facing");
    p.tool.family = "face_mill".into();
    p.family.name = "face_mill".into();
    p.family.geometry = "face".into();
    p.tool.diameter_mm = 50.0;
    p.tool.flutes = 4;
    let input = ProfiledOptions {
        max_doc_mm: Some(2.0),
        cut_load_percent: 100.0,
        facing_limits: Some(
            json!({"chipload_mm":{"minimum":0.1,"maximum":0.125},"max_axial_doc_mm":2.0,"source":"declared insert data","basis":"user_assumption"}),
        ),
        ..options("facing")
    };
    let automatic = calculate_profiled(&p, &input).unwrap();
    assert!(
        automatic.calculation.result.is_some(),
        "{:?}",
        automatic.calculation.error
    );
    assert_eq!(
        automatic.resolved_bounds["speed_resolution"]["source"],
        "generic_facing"
    );
    assert_eq!(
        automatic.calculation.defaults["surface_speed"].input_source,
        "generic_facing"
    );
    assert_eq!(
        automatic.calculation.request.constraints.chipload_mm,
        Range::new(0.1, 0.125).unwrap()
    );
    let explicit = calculate_profiled(
        &p,
        &ProfiledOptions {
            surface_speed: Some(Range::fixed(60.0)),
            ..input
        },
    )
    .unwrap();
    assert!(explicit.calculation.result.is_some());
    assert_eq!(
        explicit.calculation.request.constraints.surface_speed_m_min,
        Range::fixed(60.0)
    );
    assert!(explicit.resolved_bounds["speed_resolution"].is_null());
    assert_eq!(
        explicit.calculation.defaults["surface_speed"].input_source,
        "explicit"
    );
}

#[test]
fn drilling_uses_process_speed_source_without_generic_milling_speed_defaults() {
    let mut p = profiles("roughing");
    p.strategy.as_mut().unwrap().name = "standard".into();
    p.strategy.as_mut().unwrap().adaptive = false;
    p.tool.family = "drill".into();
    p.family.name = "drill".into();
    p.family.geometry = "drill".into();
    p.tool.flutes = 2;
    let automatic = calculate_profiled(
        &p,
        &ProfiledOptions {
            fixed_doc_mm: Some(5.0),
            cut_load_percent: 100.0,
            ..options("drilling")
        },
    )
    .unwrap();
    assert!(
        automatic.calculation.result.is_some(),
        "{:?}",
        automatic.calculation.error
    );
    assert_eq!(
        automatic.resolved_bounds["speed_resolution"]["source"],
        "generic_drilling"
    );
    assert_eq!(
        automatic.calculation.defaults["surface_speed"].input_source,
        "generic_drilling"
    );
}

#[test]
fn depth_preferred_face_solves_exact_maximum_under_each_actual_load_budget() {
    let mut p = profiles("facing");
    p.machine.min_rpm = 300.0;
    p.machine.max_rpm = 4250.0;
    p.machine.peak_torque_rpm = 3500.0;
    p.tool.family = "face_mill".into();
    p.family.name = "face_mill".into();
    p.family.geometry = "face".into();
    p.tool.diameter_mm = 50.0;
    p.tool.flutes = 4;
    p.tool.stickout_mm = 48.0;
    p.tool.flute_length_mm = Some(12.0);
    p.tool.helix_angle_deg = 14.0;
    p.tool.corner_radius_mm = Some(0.7874);
    let strategy = p.strategy.as_mut().unwrap();
    strategy.surface_speed_scale = 0.95;
    strategy.chipload_scale = 0.9;
    strategy.plunge_rate_scale = 0.5;
    for width in [None, Some(50.0)] {
        for load in [0.0, 50.0, 100.0] {
            let out=calculate_profiled(&p,&ProfiledOptions {
                min_doc_mm:Some(0.2),max_doc_mm:Some(2.0),max_woc_mm:width,cut_load_percent:load,restarts:16,
                facing_limits:Some(json!({"chipload_mm":{"minimum":0.1,"maximum":0.125},"max_axial_doc_mm":2.0,"source":"declared insert data","basis":"user_assumption"})),
                ..options("facing")
            }).unwrap();
            let result = out
                .calculation
                .result
                .as_ref()
                .expect("exact maximum boundary must be physically feasible");
            assert_eq!(result.doc_mm, 2.0, "load={load},width={width:?}");
            assert!(
                result.cutting_force_n <= out.load_diagnostics["force_budget_n"].as_f64().unwrap()
            );
            let checked = evaluate_cut(
                &out.calculation.request,
                &CutPoint {
                    surface_speed_m_min: result.surface_speed_m_min,
                    chipload_mm: result.chipload_mm,
                    woc_mm: result.woc_mm,
                    doc_mm: result.doc_mm,
                },
            );
            assert!(checked.valid, "{:?}", checked.violations);
            let diagnostics = result.recommendation_diagnostics.as_ref().unwrap();
            assert_eq!(diagnostics["maximum_depth_candidate"]["status"], "feasible");
            assert_eq!(diagnostics["limits"]["doc_mm"]["fixed"], false);
            assert!(diagnostics["optimized_variables"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "doc_mm"));
            assert_eq!(out.resolved_bounds["doc_role"], "optimized");
        }
    }
}

#[test]
fn exact_depth_boundary_is_general_and_never_replaces_an_infeasible_cut() {
    for profile in ["roughing", "wall_finishing"] {
        let p = profiles(profile);
        let out = calculate_profiled(
            &p,
            &ProfiledOptions {
                min_doc_mm: Some(0.1),
                max_doc_mm: Some(3.0),
                fixed_woc_mm: Some(0.1),
                cut_load_percent: 50.0,
                ..options(profile)
            },
        )
        .unwrap();
        let result = out
            .calculation
            .result
            .as_ref()
            .expect("light boundary is feasible");
        assert_eq!(result.doc_mm, 3.0, "profile={profile}");
        assert_eq!(
            result.recommendation_diagnostics.as_ref().unwrap()["maximum_depth_candidate"]
                ["status"],
            "feasible"
        );
    }
    let p = profiles("wall_finishing");
    let out = calculate_profiled(
        &p,
        &ProfiledOptions {
            min_doc_mm: Some(0.1),
            max_doc_mm: Some(19.0),
            fixed_woc_mm: Some(4.0),
            surface_speed: Some(Range::fixed(60.0)),
            chipload: Some(Range::fixed(0.02)),
            cut_load_percent: 100.0,
            ..options("wall_finishing")
        },
    )
    .unwrap();
    let result = out
        .calculation
        .result
        .as_ref()
        .expect("a shallower cut remains feasible");
    assert!(result.doc_mm < 19.0);
    assert_eq!(
        result.recommendation_diagnostics.as_ref().unwrap()["maximum_depth_candidate"]["status"],
        "no_feasible_candidate_found"
    );
}

#[test]
fn feeds_feel_keeps_automatic_speed_and_chip_in_its_part_of_the_range() {
    let mut p = profiles("roughing");
    // A spindle fast enough that the material, not the machine, sets the speed.
    p.machine.min_rpm = 1_000.0;
    p.machine.max_rpm = 30_000.0;
    p.machine.speed_ranges.clear();
    let at = |intent| {
        let options = ProfiledOptions {
            intent,
            ..options("roughing")
        };
        let calculation = calculate_profiled(&p, &options).unwrap().calculation;
        let constraints = calculation.request.constraints.clone();
        (calculation.result.expect("cut fits"), constraints)
    };
    let (gentle, gentle_bounds) = at(CutIntent::Conservative);
    let (normal, normal_bounds) = at(CutIntent::Normal);
    let (push, push_bounds) = at(CutIntent::Aggressive);
    assert!(gentle_bounds.chipload_mm.maximum < normal_bounds.chipload_mm.maximum);
    assert!(push_bounds.chipload_mm.minimum > normal_bounds.chipload_mm.minimum);
    assert!(gentle_bounds.surface_speed_m_min.maximum < push_bounds.surface_speed_m_min.minimum);
    assert!(
        gentle.feed_mm_min < normal.feed_mm_min,
        "{} < {}",
        gentle.feed_mm_min,
        normal.feed_mm_min
    );
    assert!(push.rpm > normal.rpm);
    // Push may meet the machine's feed limit, where Normal already sits.
    assert!(push.feed_mm_min >= normal.feed_mm_min * 0.99);
    // Normal is the calculation as it was before feeds feel existed.
    let plain = calculate_profiled(&p, &options("roughing"))
        .unwrap()
        .calculation;
    assert_eq!(plain.result.unwrap().feed_mm_min, normal.feed_mm_min);
}

#[test]
fn a_feel_that_leaves_no_valid_cut_runs_the_cut_as_normal() {
    let mut p = profiles("roughing");
    // A feed limit low enough that only the bottom of the chip range fits.
    let open = calculate_profiled(&p, &options("roughing"))
        .unwrap()
        .calculation;
    let chip = open.request.constraints.chipload_mm;
    let rpm = open.result.unwrap().rpm;
    let flutes = p.tool.flutes as f64;
    p.machine.max_feed_mm_min = rpm * flutes * (chip.minimum + chip.span() * 0.3);
    let normal = calculate_profiled(&p, &options("roughing"))
        .unwrap()
        .calculation;
    let push = calculate_profiled(
        &p,
        &ProfiledOptions {
            intent: CutIntent::Aggressive,
            ..options("roughing")
        },
    )
    .unwrap()
    .calculation;
    let normal = normal.result.expect("normal fits under the feed limit");
    let push = push.result.expect("push falls back to a valid cut");
    assert!(push.valid);
    assert_eq!(push.feed_mm_min, normal.feed_mm_min);
}
