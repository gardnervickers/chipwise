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
                "test-op: Choose parallel, zigzag or offset floor finishing.",
            ),
            (
                json!({"overrides": {"linking": "unknown", "pass_angle_deg": "bad"}}),
                "test-op: Floor linking must be one-way or zigzag.",
            ),
            (
                json!({"calculated": {"pass_angle_deg": "bad"}}),
                "test-op: pass_angle_deg must be a finite number.",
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
                json!({"overrides": {"floor_entry": "helix"}}),
                "test-op: This floor entry is not available yet. Leave the entry on automatic.",
            ),
            (
                json!({"overrides": {"floor_entry": "sideways"}}),
                "test-op: Choose automatic, ramp, helix or vertical arc for the floor entry.",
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
    operation["overrides"] = json!({"pattern": 42, "linking": false, "cut_direction": []});
    operation["calculated"]["floor_skin_mm"] = json!("bad");
    let planned = plan_with_stub(
        &Planner,
        &json!({"floor_z": -3.}),
        Some(&json!({"id": "test-tool", "type": "end_mill", "diameter": 1.})),
        &operation,
        &|_, links| {
            assert!(links.full_retract_between_pieces);
            assert_eq!(links.finish_stock.unwrap().skin_mm, 0.2);
            Ok(PlannedOperation::default())
        },
    )
    .unwrap();
    assert_eq!(planned.spindle_rpm, Some(1000.));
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
