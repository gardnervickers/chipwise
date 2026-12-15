use serde_json::{Value, json};

use super::{assert_parameter_errors, native_kind, plan_with_stub};
use crate::engine::{PlannedOperation, next_floor::Planner};

fn floor_operation() -> Value {
    json!({
        "kind": native_kind("Floor"),
        "calculated": {
            "feed_mm_min": 120., "plunge_mm_min": 40., "spindle_rpm": 1000.,
            "stepover_mm": 0.5,
        }
    })
}

#[test]
fn floor_parameter_errors() {
    assert_parameter_errors(
        &Planner,
        &json!({"floor_z": -3.}),
        Some(&json!({"id": "test-tool", "type": "end_mill", "diameter": 1.})),
        &floor_operation(),
        &[
            (
                json!({"overrides": {"feed_mm_min": "bad", "spindle_rpm": "bad"}}),
                "test-op: feed_mm_min must be a finite number.",
            ),
            (
                json!({"overrides": {"feed_mm_min": 0.}}),
                "test-op: feed_mm_min must be positive.",
            ),
            (
                json!({
                    "overrides": {"feed_mm_min": null},
                    "params": {"feed_mm_min": {"value": 90.}}
                }),
                "test-op: feed_mm_min must be positive.",
            ),
            (
                json!({"params": {"plunge_mm_min": {"value": "bad"}}}),
                "test-op: plunge_mm_min must be a finite number.",
            ),
            (
                json!({"overrides": {"plunge_mm_min": -1.}}),
                "test-op: plunge_mm_min must be positive.",
            ),
            (
                json!({"calculated": {"spindle_rpm": "bad"}}),
                "test-op: spindle_rpm must be a finite number.",
            ),
            (
                json!({"overrides": {"spindle_rpm": 0.}}),
                "test-op: spindle_rpm must be positive.",
            ),
            (
                json!({"overrides": {"stepover_mm": "bad"}}),
                "test-op: stepover_mm must be a finite number.",
            ),
            (
                json!({"overrides": {"stepover_mm": 0.}}),
                "test-op: stepover_mm must be positive.",
            ),
            (
                json!({"overrides": {"stepover_mm": 1., "radial_allowance_mm": "bad"}}),
                "test-op: The finishing stepover must be greater than zero and at most 0.99 mm for the selected cutter.",
            ),
            (
                json!({"overrides": {"radial_allowance_mm": "bad"}}),
                "test-op: radial_allowance_mm must be a finite number.",
            ),
            (
                json!({"overrides": {"radial_allowance_mm": -1.}}),
                "test-op: radial_allowance_mm must be nonnegative.",
            ),
            (
                json!({"params": {"bottom_allowance_mm": {"value": "bad"}}}),
                "test-op: bottom_allowance_mm must be a finite number.",
            ),
            (
                json!({"overrides": {"bottom_allowance_mm": -1.}}),
                "test-op: bottom_allowance_mm must be nonnegative.",
            ),
            (
                json!({"overrides": {"cut_direction": "unknown", "pattern": "unknown"}}),
                "test-op: Floor cutting direction must be climb or conventional.",
            ),
            (
                json!({"overrides": {"pattern": "unknown", "linking": "unknown"}}),
                "test-op: Choose one-way, alternating or offset floor finishing.",
            ),
            (
                json!({"overrides": {"linking": "unknown", "pass_angle_deg": "bad"}}),
                "test-op: Floor linking must be one-way or zigzag.",
            ),
            (
                json!({"overrides": {"pattern": "zigzag", "linking": "one-way"}}),
                "test-op: Pattern and linking select different traversals. Set the pattern and clear linking.",
            ),
            (
                json!({"overrides": {"pattern": "offset", "linking": "one-way"}}),
                "test-op: Pattern and linking select different traversals. Set the pattern and clear linking.",
            ),
            (
                json!({"overrides": {"pattern": "offset-outside-in", "pass_angle_deg": 0.}}),
                "test-op: Pass angle applies only to rows. Clear it to use an offset floor pattern.",
            ),
            (
                json!({"overrides": {"cut_direction": []}}),
                "test-op: Floor cutting direction must be climb or conventional.",
            ),
            (
                json!({"overrides": {"pattern": 42}}),
                "test-op: Choose one-way, alternating or offset floor finishing.",
            ),
            (
                json!({"overrides": {"linking": false}}),
                "test-op: Floor linking must be one-way or zigzag.",
            ),
            (
                json!({"calculated": {"pass_angle_deg": "bad"}}),
                "test-op: Floor pass angle must be a finite number.",
            ),
            (
                json!({"overrides": {"slope_from_deg": 1., "boundary_cleanup": "bad"}}),
                "test-op: Floor finishing requires a slope range that includes horizontal faces.",
            ),
            (
                json!({"overrides": {"boundary_cleanup": "bad", "stepdown_mm": "bad"}}),
                "test-op: Choose whether to include a boundary cleanup pass.",
            ),
            (
                json!({"params": {"stepdown_mm": {"value": "bad"}}}),
                "test-op: stepdown_mm must be a finite number.",
            ),
            (
                json!({"overrides": {"floor_entry": "sideways"}}),
                "test-op: Choose automatic or ramp for the floor entry.",
            ),
            (
                json!({"overrides": {"stepdown_mm": 0.}}),
                "test-op: The finishing stepdown limit must be greater than zero and at most 0.60 mm.",
            ),
            (
                json!({"overrides": {"stepdown_mm": -1.}}),
                "test-op: The finishing stepdown limit must be greater than zero and at most 0.60 mm.",
            ),
            (
                json!({"calculated": {"stepdown_mm": 0.61}}),
                "test-op: The finishing stepdown limit must be greater than zero and at most 0.60 mm.",
            ),
        ],
    );
}

#[test]
fn floor_parameter_defaults_reach_the_chain() {
    let mut operation = floor_operation();
    operation["calculated"]["floor_skin_mm"] = json!("bad");
    let planned = plan_with_stub(
        &Planner,
        &json!({"floor_z": -3.}),
        Some(&json!({"id": "test-tool", "type": "end_mill", "diameter": 1.})),
        &operation,
        &|_, links| {
            // One-way rows leave the way between them to the linker.
            assert!(!links.transfers.full_retract_between_pieces);
            assert_eq!(links.stock.finish.unwrap().skin_mm, 0.2);
            Ok(PlannedOperation::default())
        },
    )
    .unwrap();
    assert_eq!(planned.spindle_rpm, Some(1000.));
}

#[test]
fn flat_floor_resolves_the_traversal_before_linking() {
    for (params, overrides, stays_down) in [
        (
            json!({}),
            json!({"pattern": "parallel", "pass_angle_deg": 45.}),
            false,
        ),
        (
            json!({}),
            json!({"pattern": "zigzag", "linking": "zigzag"}),
            true,
        ),
        (
            json!({"pattern": {"value": "zigzag"}}),
            json!({"linking": "oneWay"}),
            false,
        ),
        (
            json!({"pass_angle_deg": {"value": 90.}}),
            json!({"pattern": "offset"}),
            true,
        ),
    ] {
        let mut operation = floor_operation();
        operation["params"] = params;
        operation["overrides"] = overrides;
        plan_with_stub(
            &Planner,
            &json!({"floor_z": -3.}),
            Some(&json!({"id": "test-tool", "type": "end_mill", "diameter": 1.})),
            &operation,
            &|_, links| {
                assert_eq!(links.transfers.cutting_step_max_length > 0., stays_down);
                Ok(PlannedOperation::default())
            },
        )
        .unwrap();
    }
}

// A floor pass has no lead unless one is set. A set lead goes to the linker
// ahead of the pass's own entry: first as set, then, without a vertical arc
// of its own, on one that starts above the most stock a floor finish takes.
// A lead out set apart keeps its own shape.
#[test]
fn flat_finish_offers_a_set_lead_before_its_own_entry() {
    use chipwise_camcore::link::{LeadShape, LeadStyle};

    let arc = |radius, vertical_radius| {
        LeadStyle::Shape(LeadShape {
            radius,
            sweep: std::f64::consts::FRAC_PI_2,
            line_length: 0.0,
            perpendicular: false,
            vertical_radius,
        })
    };
    let line = LeadStyle::Shape(LeadShape {
        radius: 0.0,
        sweep: std::f64::consts::FRAC_PI_2,
        line_length: 2.0,
        perpendicular: true,
        vertical_radius: 0.0,
    });
    let lifted_line = LeadStyle::Shape(LeadShape {
        vertical_radius: 2.0,
        ..match line {
            LeadStyle::Shape(shape) => shape,
            _ => unreachable!(),
        }
    });
    for (overrides, lead_in, lead_out) in [
        (json!({}), vec![LeadStyle::None], vec![LeadStyle::None]),
        // A 0.3 mm arc lifts on the 0.5 mm stepdown limit.
        (
            json!({"lead_in_radius_mm": 0.3, "stepdown_mm": 0.5}),
            vec![arc(0.3, 0.0), arc(0.3, 0.5), LeadStyle::None],
            vec![arc(0.3, 0.0), arc(0.3, 0.5), LeadStyle::None],
        ),
        // A lead with its own vertical arc is offered as set only; a line
        // lifts on its own length.
        (
            json!({
                "lead_in_radius_mm": 1.0, "lead_in_vertical_radius_mm": 0.25,
                "lead_out_different": true, "lead_out_radius_mm": 0.0,
                "lead_out_line_mm": 2.0, "lead_out_perpendicular": true,
            }),
            vec![arc(1.0, 0.25), LeadStyle::None],
            vec![line, lifted_line, LeadStyle::None],
        ),
    ] {
        let mut operation = floor_operation();
        let leads = overrides
            .as_object()
            .unwrap()
            .keys()
            .any(|key| key.starts_with("lead"));
        operation["overrides"] = overrides;
        plan_with_stub(
            &Planner,
            &json!({"floor_z": -3.}),
            Some(&json!({"id": "test-tool", "type": "end_mill", "diameter": 1.})),
            &operation,
            &|_, links| {
                assert_eq!(links.leads.inbound, lead_in);
                assert_eq!(links.leads.outbound, lead_out);
                assert_eq!(links.leads.cutting, leads);
                assert_eq!(links.runtime.lead_log.is_some(), leads);
                Ok(PlannedOperation::default())
            },
        )
        .unwrap();
    }
    assert_parameter_errors(
        &Planner,
        &json!({"floor_z": -3.}),
        Some(&json!({"id": "test-tool", "type": "end_mill", "diameter": 1.})),
        &floor_operation(),
        &[(
            json!({"overrides": {"lead_in_sweep_deg": 0.}}),
            "test-op: Lead-in sweep angle must be more than 0° and at most 180°.",
        )],
    );
}

#[test]
fn floor_calculated_tool_notes() {
    assert_parameter_errors(
        &Planner,
        &Value::Null,
        None,
        &floor_operation(),
        &[
            (
                json!({"calculated": {"notes": [42]}}),
                "test-op: Select a flat or bull-nose end mill for floor finishing.",
            ),
            (
                json!({"calculated": {"notes": ["No compatible floor cutter."]}}),
                "test-op: No compatible floor cutter.",
            ),
        ],
    );
    assert_parameter_errors(
        &Planner,
        &Value::Null,
        Some(&json!({"id": "test-tool", "type": "end_mill"})),
        &floor_operation(),
        &[(
            json!({"calculated": {"notes": ["No compatible floor cutter."], "tool": null}}),
            "test-op: No compatible floor cutter.",
        )],
    );
}

#[test]
fn a_detected_flat_distinguishes_incoming_skin_from_remaining_stock() {
    let mut op = floor_operation();
    op["calculated"]["floor_skin_mm"] = json!(0.35);
    op["overrides"] =
        json!({"bottom_allowance_mm":0.125, "radial_allowance_mm":0.05, "stepdown_mm":0.25});
    let tool = json!({"id": "test-tool", "type": "end_mill", "diameter": 1.});
    let planned = plan_with_stub(
        &Planner,
        &json!({"floor_z":-0.001,"resolved_chains":[{"edges":["edge-5","edge-9"],"closed":false,"reversed":true}]}),
        Some(&tool),
        &op,
        &|_, links| {
            assert_eq!(links.stock.finish.unwrap().skin_mm, 0.25);
            Ok(PlannedOperation::default())
        },
    )
    .unwrap();
    let Some(crate::intent::Target::Floor(goal)) = planned.intent().map(|intent| &intent.target)
    else {
        panic!("expected a detected floor")
    };
    assert_eq!(goal.sources.resolved_chains[0].edges, ["edge-5", "edge-9"]);
    assert!(goal.sources.resolved_chains[0].reversed);
    assert_eq!(goal.detect_z, Some(-0.001));
    assert_eq!(goal.incoming_skin_mm, 0.25);
    assert_eq!(goal.wall_allowance_mm, 0.05);
    assert_eq!(goal.floor_allowance_mm, 0.125);
    let [plane] = &*goal.planes else {
        panic!("one selected level")
    };
    assert_eq!(plane.nominal_floor_z, 0.);
    assert_eq!(plane.cut_z, 0.125);

    for empty in [
        json!({"target_faces": [], "floor_z": 0.}),
        json!({"regions": [], "floor_z": 0.}),
    ] {
        assert!(
            plan_with_stub(&Planner, &empty, Some(&tool), &op, &|_, _| panic!(
                "empty picks cannot request the whole flat"
            ))
            .is_err()
        );
    }
}
