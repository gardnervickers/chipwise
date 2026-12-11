use std::collections::BTreeSet;

use chipwise_cam::cutting::{calculate, default_library, machine_profile, resolve_tool};
use chipwise_camcore::feeds::{
    EngagementBounds, EngagementInput, FacingLimitBasis, FacingLimits, OperationClass,
    OperationInput, RadialEngagement, calculate_operation, calculate_operation_with_facing_limits,
    calculator_family,
};
use chipwise_feeds::CoolantMode;
use chipwise_toolpath::{Feed, MoveKind};
use serde_json::{Value, json};

fn number(value: &Value) -> f64 {
    value
        .as_f64()
        .unwrap_or_else(|| panic!("expected a number, got {value}"))
}

#[test]
fn fitted_bore_uses_axial_feed_with_no_tool_center_orbit() {
    let library = default_library();
    let tool = library["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == "em4")
        .unwrap();
    for diameter in [4.0, 4.05] {
        let cut = calculate(
            "aluminum",
            "generic-mill",
            tool,
            &json!({
                "kind": "bore",
                "diameter_mm": diameter,
                "engagement_doc_mm": 1.0,
                "bore_finish_allowance_mm": 0.0,
                "bore_fit_tolerance_mm": 0.1,
            }),
        )
        .unwrap();
        let plunge = number(&cut["plunge_mm_min"]);
        assert!(plunge > 0.0);
        compare(
            "fitted bore",
            "axial feed",
            number(&cut["feed_mm_min"]),
            plunge,
        );
    }
}

fn compare(relative_to: &str, field: &str, actual: f64, expected: f64) {
    let tolerance = 1e-9 * expected.abs();
    assert!(
        (actual - expected).abs() <= tolerance,
        "{relative_to} {field}: bridge {actual}, CAM {expected}"
    );
}

fn check_cut(
    operation: &Value,
    tool: &Value,
    material: &str,
    machine: &chipwise_feeds::MachineProfile,
    values: &Value,
) -> &'static str {
    let coolant = CoolantMode::Flood;
    let (family, _, profile) = resolve_tool(tool).unwrap();
    let kind = operation["kind"].as_str().unwrap();
    let floor_finish = kind == "flat"
        || (kind == "parallel"
            && operation["selected_finish_flat"] == true
            && matches!(
                family,
                "flat_endmill" | "single_flute_endmill" | "bullnose_endmill"
            ));
    let class = match kind {
        "facing" => OperationClass::Facing,
        "roughing" if operation["clearing"]["kind"] != "adaptive" => {
            OperationClass::FullWidthRoughing
        }
        "roughing" | "adaptive" => OperationClass::AdaptiveRoughing,
        "adaptive_pocket" => OperationClass::AdaptivePocket,
        "pocket" | "slot" => OperationClass::PocketOrSlot,
        "bore" => OperationClass::Bore {
            diameter_mm: number(&operation["diameter_mm"]),
            radial_allowance_mm: operation["radial_allowance_mm"].as_f64().unwrap_or(0.0),
            boundary_tolerance_mm: operation["boundary_tolerance_mm"].as_f64().unwrap_or(0.01),
        },
        "contour" => OperationClass::Contour,
        "flat" | "parallel" if floor_finish => OperationClass::FloorFinish,
        "parallel" | "waterline" | "scallop" => OperationClass::SurfaceFinish,
        "chamfer" => OperationClass::Chamfer {
            width_mm: number(&operation["width_mm"]),
        },
        "drilling" => OperationClass::Drilling,
        "thread_mill" => OperationClass::ThreadMilling {
            major_diameter_mm: number(&operation["diameter_mm"]),
            pitch_mm: number(&operation["pitch_mm"]),
            internal: operation["internal"].as_bool().unwrap_or(true),
        },
        "tapping" => OperationClass::Tapping {
            pitch_mm: operation["pitch_mm"]
                .as_f64()
                .unwrap_or_else(|| number(&tool["pitch_mm"])),
            tap_drill_mm: operation["tap_drill_mm"].as_f64(),
        },
        _ => panic!("missing operation class for {kind}"),
    };
    let top = operation["top_z_mm"].as_f64().unwrap_or(0.0);
    let depth_mm = operation["engagement_doc_mm"]
        .as_f64()
        .or_else(|| match class {
            OperationClass::Drilling => Some(top - number(&operation["depth_z_mm"])),
            OperationClass::FloorFinish | OperationClass::SurfaceFinish => None,
            _ => operation["floor_z_mm"]
                .as_f64()
                .map(|floor| top - floor)
                .filter(|depth| *depth > 0.0),
        });
    let input = OperationInput {
        class,
        engagement: EngagementInput::Search(EngagementBounds {
            depth_mm,
            axial_step_limit_mm: operation["axial_step_limit_mm"].as_f64(),
            radial_cap_mm: operation["clearing"]["max_radial_engagement_mm"]
                .as_f64()
                .or_else(|| operation["engagement_cap_mm"].as_f64()),
            fixed_radial: operation["engagement_woc_mm"]
                .as_f64()
                .map(RadialEngagement::WidthMm),
            full_depth_finish: operation["full_depth_finish"].as_bool().unwrap_or(false),
            exterior_entry: operation["profile_entry"].is_object(),
            authored_stepdown_mm: operation["authored_stepdown_mm"].as_f64(),
            authored_stepover_mm: operation["authored_stepover_mm"].as_f64(),
        }),
        material,
        machine,
        coolant,
        tool: &profile,
    };
    let label = format!(
        "{material}/{}/{} {kind} {}",
        machine.name, tool["id"], operation["id"]
    );
    let bridge = if let Some(limits) = tool.get("facing_limits") {
        calculate_operation_with_facing_limits(
            &input,
            &FacingLimits {
                chipload_mm: serde_json::from_value(limits["chipload_mm"].clone()).unwrap(),
                max_axial_doc_mm: number(&limits["max_axial_doc_mm"]),
                source: limits["source"].as_str().unwrap().to_owned(),
                basis: match limits["basis"].as_str().unwrap() {
                    "manufacturer" => FacingLimitBasis::Manufacturer,
                    "user_assumption" => FacingLimitBasis::UserAssumption,
                    other => panic!("unknown facing limit basis {other}"),
                },
            },
        )
    } else {
        calculate_operation(&input)
    }
    .unwrap_or_else(|err| panic!("{label}: {err}; engagement {operation}"));
    let programmed = |kind| match bridge.feed(kind) {
        Feed::PerMinute(rate) => rate,
        Feed::PerRevolution(rate) => rate * bridge.spindle_rpm,
        Feed::Rapid => panic!("{label}: rapid for {kind:?}"),
    };
    for (name, actual, expected) in [
        ("rpm", bridge.spindle_rpm, &values["spindle_rpm"]),
        (
            "cut feed",
            bridge.cutting_feed_mm_min,
            &values["feed_mm_min"],
        ),
        (
            "plunge feed",
            programmed(MoveKind::Plunge),
            &values["plunge_mm_min"],
        ),
        // STEP CAM uses the plunge value as the default entry/helix feed.
        (
            "ramp feed",
            programmed(MoveKind::Ramp),
            &values["plunge_mm_min"],
        ),
        (
            "chipload",
            bridge.readouts.chipload_mm,
            &values["readouts"]["chipLoad"],
        ),
        (
            "surface speed",
            bridge.readouts.surface_speed_m_min,
            &values["readouts"]["surfaceSpeed"],
        ),
        (
            "power",
            bridge.readouts.power_kw,
            &values["readouts"]["powerKw"],
        ),
    ] {
        compare(&label, name, actual, number(expected));
    }
    if let OperationClass::ThreadMilling {
        major_diameter_mm,
        pitch_mm,
        internal: true,
    } = class
    {
        let contour_xy =
            bridge.readouts.chipload_mm * f64::from(profile.flutes) * bridge.spindle_rpm;
        let center_xy = std::f64::consts::PI * (major_diameter_mm - profile.diameter_mm);
        compare(
            &label,
            "3D nominal thread feed",
            bridge.cutting_feed_mm_min,
            contour_xy * center_xy.hypot(pitch_mm) / (std::f64::consts::PI * major_diameter_mm),
        );
    }
    family
}

#[test]
fn feeds_bridge_matches_catalog_families_and_profiles() {
    let mut tools = default_library()["tools"].as_array().unwrap().clone();
    let short = tools.iter_mut().find(|tool| tool["id"] == "em6").unwrap();
    // Fixed input used by both calculator adapters.
    short["stickout"] = json!(24.0);
    let mut single = short.clone();
    single["id"] = json!("em6-single");
    single["number"] = json!(90);
    single["flutes"] = json!(1);
    tools.push(single);
    let typed = chipwise_tools::import_default(&json!({"tools":tools}).to_string(), None)
        .unwrap()
        .library;
    let mut families = BTreeSet::new();
    let mut verify = |material: &str, machine_id: &str, tool_id: &str, operation: Value| {
        let tool = tools.iter().find(|tool| tool["id"] == tool_id).unwrap();
        let machine = machine_profile(machine_id).unwrap();
        let values = calculate(material, machine_id, tool, &operation)
            .unwrap_or_else(|err| panic!("{material}/{machine_id}/{tool_id} {operation}: {err}"));
        let family = check_cut(&operation, tool, material, &machine, &values);
        let catalog_tool = typed.tools.iter().find(|tool| tool.id == tool_id).unwrap();
        assert_eq!(
            calculator_family(catalog_tool.kind, catalog_tool.geometry.flutes).unwrap(),
            family
        );
        families.insert(family);
    };
    for (tool, operation) in [
        ("fm25", json!({"kind":"facing","engagement_doc_mm":0.5})),
        ("em6", json!({"kind":"roughing","engagement_doc_mm":2.0})),
        (
            "em6",
            json!({"kind":"roughing","clearing":{"kind":"adaptive"},"engagement_doc_mm":2.0,"engagement_woc_mm":1.2}),
        ),
        (
            "em6",
            json!({"kind":"adaptive_pocket","engagement_doc_mm":2.0,"engagement_cap_mm":1.3}),
        ),
        ("em6", json!({"kind":"pocket","engagement_doc_mm":2.0})),
        ("em6", json!({"kind":"slot","engagement_doc_mm":2.0})),
        (
            "em6",
            json!({"kind":"bore","diameter_mm":8.0,"engagement_doc_mm":1.0}),
        ),
        ("bull6r1", json!({"kind":"flat","engagement_doc_mm":0.2})),
        ("bm6", json!({"kind":"scallop","engagement_doc_mm":0.2})),
        ("cm6", json!({"kind":"chamfer","width_mm":0.5})),
        ("drill4.2", json!({"kind":"drilling","depth_z_mm":-4.0})),
        ("spot1", json!({"kind":"drilling","depth_z_mm":-0.5})),
        (
            "tap-m5",
            json!({"kind":"tapping","pitch_mm":0.8,"tap_drill_mm":4.2}),
        ),
        (
            "tm3",
            json!({"kind":"thread_mill","diameter_mm":5.0,"pitch_mm":0.8}),
        ),
    ] {
        verify("aluminum", "generic-mill", tool, operation);
    }
    verify(
        "acetal",
        "generic-tcp-trunnion",
        "em6-single",
        json!({"kind":"contour","engagement_doc_mm":1.0,"engagement_woc_mm":0.3}),
    );
    verify(
        "titanium",
        "bt30-carousel-vmc",
        "em6",
        json!({"kind":"adaptive","engagement_doc_mm":2.0,"engagement_woc_mm":0.4}),
    );
    assert_eq!(
        families,
        BTreeSet::from([
            "ball_endmill",
            "bullnose_endmill",
            "chamfer_mill",
            "drill",
            "face_mill",
            "flat_endmill",
            "single_flute_endmill",
            "spot_drill",
        ])
    );
}

#[test]
fn contour_resolves_side_roughing_and_slotting_from_the_selected_tool() {
    let library = default_library();
    let mut tool = library["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == "em6")
        .unwrap()
        .clone();
    tool["stickout"] = json!(24.0);
    let solve = |operation| calculate("aluminum", "generic-mill", &tool, &operation).unwrap();
    let contour = solve(json!({"kind":"contour","top_z_mm":18.,"floor_z_mm":0.}));
    for (prefix, clearing) in [("roughing", "adaptive"), ("slotting", "offset")] {
        let reference = solve(json!({
            "kind":"roughing","clearing":{"kind":clearing},"top_z_mm":18.,"floor_z_mm":0.,
        }));
        for field in ["stepdown_mm", "feed_mm_min", "plunge_mm_min", "spindle_rpm"] {
            assert_eq!(contour[format!("{prefix}_{field}")], reference[field]);
        }
        if prefix == "roughing" {
            assert_eq!(contour["roughing_stepover_mm"], reference["stepover_mm"]);
        }
    }
    assert!(number(&contour["slotting_stepdown_mm"]) <= 0.35 * number(&tool["diameter"]));
}
