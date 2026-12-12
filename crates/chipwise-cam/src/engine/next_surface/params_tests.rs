use serde_json::{Value, json};

use crate::engine::{
    next_floor::tests::{assert_parameter_errors, native_kind, plan_with_stub},
    next_surface::FinishingPlanner,
};

const TOOL_DIAMETER: f64 = 3.0;

fn baseline(library: &str) -> Value {
    let kind = native_kind(library);
    json!({
        "kind": kind,
        "calculated": {
            "operation_kind": kind.strip_suffix("_finish").unwrap(),
            "feed_mm_min": 100., "plunge_mm_min": 50., "spindle_rpm": 1000.,
            "stepover_mm": 1., "stepdown_mm": 0.5
        }
    })
}

fn finishing_errors(library: &str, cases: &[(Value, &str)]) {
    assert_parameter_errors(
        &FinishingPlanner,
        &Value::Null,
        Some(&json!({"id": "test-tool", "diameter": TOOL_DIAMETER})),
        &baseline(library),
        cases,
    );
}

#[test]
fn surface_shared_parameter_errors() {
    let cases = [
        (
            json!({"calculated": {"operation_kind": "unknown", "feed_mm_min": 0}}),
            "test-op: Select parallel, scallop or waterline finishing",
        ),
        (
            json!({"overrides": {"feed_mm_min": "bad", "spindle_rpm": "bad"}}),
            "test-op: feed_mm_min must be a number",
        ),
        (
            json!({"overrides": {"feed_mm_min": null}}),
            "test-op: feed_mm_min must be a number",
        ),
        (
            json!({"calculated": {"feed_mm_min": "bad"}}),
            "test-op: feed_mm_min must be positive",
        ),
        (
            json!({"overrides": {"feed_mm_min": 0}}),
            "test-op: feed_mm_min must be positive",
        ),
        (
            json!({"overrides": {"plunge_mm_min": "bad"}}),
            "test-op: plunge_mm_min must be a number",
        ),
        (
            json!({"calculated": {"plunge_mm_min": "bad"}}),
            "test-op: plunge_mm_min must be positive",
        ),
        (
            json!({"calculated": {"plunge_mm_min": -1}}),
            "test-op: plunge_mm_min must be positive",
        ),
        (
            json!({"overrides": {"spindle_rpm": "bad"}}),
            "test-op: spindle_rpm must be a number",
        ),
        (
            json!({"calculated": {"spindle_rpm": "bad"}}),
            "test-op: spindle_rpm must be positive",
        ),
        (
            json!({"calculated": {"spindle_rpm": 0}}),
            "test-op: spindle_rpm must be positive",
        ),
        (
            json!({"overrides": {"stock_to_leave_mm": "bad"}}),
            "test-op: stock_to_leave_mm must be a number",
        ),
        (
            json!({"overrides": {"spline_stay_down": "bad"}}),
            "test-op: Spline stay-down linking must be true or false.",
        ),
        (
            json!({"overrides": {"floor_z_mm": "bad"}, "calculated": {
                "params": {"floor_z_mm": {"value": -2}}
            }}),
            "test-op: floor_z_mm must be a number",
        ),
        (
            json!({"overrides": {"boundary": {}, "containment": {}}}),
            "test-op: Only one finishing boundary is supported.",
        ),
        (
            json!({"overrides": {"boundary": {"mode": "center", "source": {
                "kind": "rectangle", "minX": 2, "maxX": 1, "minY": 0, "maxY": 5
            }}}}),
            "test-op: Boundary rectangle needs ordered X and Y bounds.",
        ),
        (
            json!({"overrides": {"containment": "bad"}}),
            "test-op: Containment needs finite X and Y bounds in setup coordinates",
        ),
        (
            json!({"overrides": {"avoid": [{"name": "fixture", "faces": ["bad"]}]}}),
            "test-op: Avoid zone \"fixture\" has invalid face ID \"bad\".",
        ),
        (
            json!({"overrides": {"height": "bad"}}),
            "test-op: Supply one height object.",
        ),
        (
            json!({"overrides": {"slope_from_deg": "bad", "slope_to_deg": -1}}),
            "test-op: slope_from_deg must be in [0, 90] degrees",
        ),
        (
            json!({"overrides": {"slope_to_deg": "bad"}}),
            "test-op: slope_to_deg must be in [0, 90] degrees",
        ),
        (
            json!({"overrides": {"slope_from_deg": 91}}),
            "test-op: slope_from_deg must be in [0, 90] degrees",
        ),
        (
            json!({"overrides": {"slope_to_deg": -1}}),
            "test-op: slope_to_deg must be in [0, 90] degrees",
        ),
        (
            json!({"overrides": {"slope_from_deg": 60, "slope_to_deg": 30}}),
            "test-op: The minimum finishing slope exceeds the maximum",
        ),
    ];
    for library in ["Parallel", "Waterline", "Scallop"] {
        finishing_errors(library, &cases);
    }
}

#[test]
fn surface_parallel_parameter_errors() {
    finishing_errors(
        "Parallel",
        &[
            (
                json!({"overrides": {"pass_angle_deg": "bad", "stepover_mm": 0}}),
                "test-op: pass_angle_deg must be a number",
            ),
            (
                json!({"overrides": {"stepover_mm": "bad"}}),
                "test-op: stepover_mm must be a number",
            ),
            (
                json!({"calculated": {"stepover_mm": -1}}),
                "test-op: stepover_mm must be positive",
            ),
        ],
    );
}

#[test]
fn surface_parallel_parameter_fallbacks() {
    let mut operation = baseline("Parallel");
    operation["calculated"]["params"] = json!({
        "floor_z_mm": {"value": "bad"},
        "cut_direction": {"value": "unknown"}
    });
    // Rows cut both ways and step across to the next row unless one-way
    // rows are asked for. An unknown value is the default. Either way the
    // linker chooses how to go between rows.
    for (linking, one_way) in [("unknown", false), ("zigzag", false), ("oneWay", true)] {
        operation["overrides"] = json!({"linking": linking, "pattern": "unknown"});
        let planned = plan_with_stub(
            &FinishingPlanner,
            &json!({"floor_z": -2.}),
            Some(&json!({"id": "test-tool", "diameter": TOOL_DIAMETER})),
            &operation,
            &|input, links| {
                assert_eq!(input.depth, -2.0);
                assert!(!links.transfers.full_retract_between_pieces, "{linking}");
                assert_eq!(
                    links.transfers.cutting_step_max_length == 0.0,
                    one_way,
                    "{linking}"
                );
                Ok(Default::default())
            },
        )
        .unwrap();
        assert_eq!(planned.spindle_rpm, Some(1000.));
    }
}

#[test]
fn surface_waterline_parameter_errors() {
    finishing_errors(
        "Waterline",
        &[
            (
                json!({"overrides": {"stepdown_mm": "bad", "stepover_mm": "bad"}}),
                "test-op: stepdown_mm must be a number",
            ),
            (
                json!({"calculated": {"stepdown_mm": "bad"}}),
                "test-op: stepdown_mm must be positive",
            ),
            (
                json!({"overrides": {"stepdown_mm": 0}}),
                "test-op: stepdown_mm must be positive",
            ),
            (
                json!({"overrides": {"stepover_mm": "bad"}}),
                "test-op: stepover_mm must be a number",
            ),
            (
                json!({"overrides": {"stepover_mm": -1}}),
                "test-op: stepover_mm must be positive",
            ),
        ],
    );
}

#[test]
fn surface_scallop_parameter_errors() {
    finishing_errors(
        "Scallop",
        &[
            (
                json!({"overrides": {"max_cusp_height_mm": "bad", "scallop_spiral": "bad"}}),
                "test-op: max_cusp_height_mm must be a number",
            ),
            (
                json!({"overrides": {"max_cusp_height_mm": 0}}),
                "test-op: Enter a positive scallop cusp height in millimetres.",
            ),
            (
                json!({"overrides": {"stepover_mm": "bad"}}),
                "test-op: stepover_mm must be a number",
            ),
            (
                json!({"calculated": {"stepover_mm": 0}}),
                "test-op: stepover_mm must be positive",
            ),
            (
                json!({"overrides": {"scallop_seeds": {}, "scallop_spiral": "bad"}}),
                "test-op: Scallop needs setup-local XYZ seed points. invalid type: map, expected a sequence",
            ),
            (
                json!({"overrides": {"scallop_spiral": "bad"}}),
                "test-op: Scallop spiral must be true or false.",
            ),
        ],
    );
}

#[test]
fn surface_entries_ramp_at_the_finishing_angle_unless_the_toolpath_sets_one() {
    use chipwise_camcore::link::EntryStyle;

    let ramped = |entry: &[EntryStyle]| -> Vec<f64> {
        entry
            .iter()
            .filter_map(|style| match *style {
                EntryStyle::Helix { ramp_angle, .. }
                | EntryStyle::RampAlongPass { ramp_angle }
                | EntryStyle::RampBeforePass { ramp_angle }
                | EntryStyle::RampZigzag { ramp_angle }
                | EntryStyle::RampFollowingPass { ramp_angle } => Some(ramp_angle.to_degrees()),
                _ => None,
            })
            .collect()
    };
    for (overrides, angle) in [(json!({}), 10.0), (json!({"ramp_angle_deg": 5.0}), 5.0)] {
        for library in ["Parallel", "Waterline", "Scallop"] {
            let mut operation = baseline(library);
            // Both requested angles exceed the shallow-ramp model's domain.
            operation["calculated"]["ramp_capable"] = json!(true);
            operation["calculated"]["feed_mm_min"] = json!(5000.);
            operation["calculated"]["slotting_feed_mm_min"] = json!(3000.);
            operation["calculated"]["slotting_spindle_rpm"] = json!(1000.);
            operation["overrides"] = overrides.clone();
            plan_with_stub(
                &FinishingPlanner,
                &json!({"floor_z": -2.}),
                Some(&json!({"id": "test-tool", "diameter": TOOL_DIAMETER})),
                &operation,
                &|input, links| {
                    let angles = ramped(&links.entry.styles);
                    assert!(!angles.is_empty(), "{library}");
                    for entry in angles {
                        assert!((entry - angle).abs() < 1e-9, "{library}: {entry}");
                    }
                    let ramp = 50.0;
                    assert!(
                        (input.feeds.ramp - ramp).abs() < 1e-9,
                        "{library}: {}",
                        input.feeds.ramp
                    );
                    Ok(Default::default())
                },
            )
            .unwrap();
        }
    }
    finishing_errors(
        "Parallel",
        &[(
            json!({"overrides": {"ramp_angle_deg": 90}}),
            "test-op: Ramp angle must be greater than 0 and less than 90 degrees.",
        )],
    );
}

#[test]
fn surface_pieces_stay_on_their_feature_unless_the_toolpath_keeps_its_pattern_order() {
    use chipwise_camcore::link::OrderingMode;

    for (overrides, parallel, waterline) in [
        (
            json!({}),
            OrderingMode::ShortestLink,
            OrderingMode::ByRegion,
        ),
        (
            json!({"link_order": "pattern"}),
            OrderingMode::AsGiven,
            OrderingMode::ByDepth,
        ),
    ] {
        for (library, ordering) in [("Parallel", parallel), ("Waterline", waterline)] {
            let mut operation = baseline(library);
            operation["overrides"] = overrides.clone();
            plan_with_stub(
                &FinishingPlanner,
                &json!({"floor_z": -2.}),
                Some(&json!({"id": "test-tool", "diameter": TOOL_DIAMETER})),
                &operation,
                &|_, links| {
                    assert_eq!(links.schedule.ordering, ordering, "{library}");
                    Ok(Default::default())
                },
            )
            .unwrap();
        }
    }
}

// A waterline pass has no lead unless one is set. A set lead is offered to
// the linker ahead of the pass's own entry, with the record that says where
// it did not fit.
#[test]
fn surface_waterline_offers_a_set_lead_before_its_own_entry() {
    use chipwise_camcore::link::LeadStyle;

    for (overrides, leads) in [
        (json!({}), false),
        (json!({"lead_in_radius_mm": 1.5}), true),
    ] {
        let mut operation = baseline("Waterline");
        operation["overrides"] = overrides;
        plan_with_stub(
            &FinishingPlanner,
            &json!({"floor_z": -2.}),
            Some(&json!({"id": "test-tool", "diameter": TOOL_DIAMETER})),
            &operation,
            &|_, links| {
                for styles in [&links.leads.inbound, &links.leads.outbound] {
                    if leads {
                        let [
                            LeadStyle::Shape(lead),
                            LeadStyle::Shape(raised),
                            LeadStyle::None,
                        ] = styles.as_slice()
                        else {
                            panic!("{styles:?}");
                        };
                        assert_eq!((lead.radius, lead.vertical_radius), (1.5, 0.0));
                        // The same lead again, starting above the roughing steps.
                        assert_eq!(raised.radius, 1.5);
                        assert!(raised.vertical_radius >= 1.5);
                    } else {
                        assert_eq!(styles.as_slice(), [LeadStyle::None]);
                    }
                }
                assert_eq!(links.leads.cutting, leads);
                assert_eq!(links.runtime.lead_log.is_some(), leads);
                // One level it cannot enter does not refuse the others.
                assert!(links.schedule.allow_partial_coverage);
                Ok(Default::default())
            },
        )
        .unwrap();
    }
}

#[test]
fn every_surface_finish_keeps_the_passes_it_can_enter() {
    // A scallop over a dome after a deep-stepdown rough meets terraces it
    // cannot enter at a few rings; like the other finishes it leaves those
    // out with a note instead of refusing the whole surface.
    for library in ["Parallel", "Waterline", "Scallop"] {
        plan_with_stub(
            &FinishingPlanner,
            &json!({"floor_z": -2.}),
            Some(&json!({"id": "test-tool", "diameter": TOOL_DIAMETER})),
            &baseline(library),
            &|_, links| {
                assert!(links.schedule.allow_partial_coverage, "{library}");
                Ok(Default::default())
            },
        )
        .unwrap();
    }
}

#[test]
fn scallop_routes_independent_arcs_locally_and_keeps_authored_order() {
    use chipwise_camcore::link::{EntryStyle, OrderingMode};
    for (overrides, order) in [
        (json!({}), OrderingMode::ShortestLink),
        (
            json!({"scallop_seeds": [[1.0, 2.0, 0.0]]}),
            OrderingMode::AsGiven,
        ),
        (json!({"scallop_spiral": true}), OrderingMode::AsGiven),
    ] {
        let mut operation = baseline("Scallop");
        operation["overrides"] = overrides;
        plan_with_stub(
            &FinishingPlanner,
            &json!({"floor_z": -2.}),
            Some(&json!({"id": "test-tool", "diameter": TOOL_DIAMETER})),
            &operation,
            &|_, links| {
                assert_eq!(links.schedule.ordering, order);
                assert!(links.transfers.rapid_air_links);
                assert!(matches!(
                    links.entry.styles.first(),
                    Some(EntryStyle::FromOutsideStock { .. })
                ));
                assert!(
                    links
                        .entry
                        .styles
                        .iter()
                        .any(|entry| matches!(entry, EntryStyle::Helix { .. }))
                );
                Ok(Default::default())
            },
        )
        .unwrap();
    }
}
