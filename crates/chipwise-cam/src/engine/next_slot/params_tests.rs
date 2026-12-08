use serde_json::{Value, json};

use super::Planner;
use crate::engine::holes::params_tests::assert_parameter_errors;

fn slot_errors(tool: Option<&Value>, cases: &[(Value, &str)]) {
    assert_parameter_errors(
        &Planner,
        &json!({"a": [2., 2.], "b": [7., 2.], "width": 4., "top_z": 0., "floor_z": -3.}),
        tool,
        &json!({"calculated": {
            "stepdown_mm": 1., "stepover_mm": 1., "feed_mm_min": 100.,
            "plunge_mm_min": 50., "spindle_rpm": 1000.
        }}),
        cases,
    );
}

#[test]
fn slot_parameter_errors() {
    slot_errors(
        Some(&json!({"id": "test-tool", "diameter": 3.})),
        &[
            (
                json!({"overrides": {"floor_z_mm": "bad", "chip_clearance": "bad"}}),
                "test-op: floor_z_mm must be finite.",
            ),
            (
                json!({"overrides": {"chip_clearance": "bad", "stepdown_mm": "bad"}}),
                "test-op: Slot chip clearance must be true or false.",
            ),
            (
                json!({"overrides": {"stepdown_mm": "bad"}}),
                "test-op: stepdown_mm must be finite.",
            ),
            (
                json!({"overrides": {"stepdown_mm": 0}}),
                "test-op: stepdown_mm must be positive.",
            ),
            (
                json!({"overrides": {"stepdown_mm": -1}}),
                "test-op: stepdown_mm must be positive.",
            ),
            (
                json!({"overrides": {"stepover_mm": "bad"}}),
                "test-op: stepover_mm must be finite.",
            ),
            (
                json!({"overrides": {"stepover_mm": 0}}),
                "test-op: stepover_mm must be positive.",
            ),
            (
                json!({"overrides": {"stepover_mm": -1}}),
                "test-op: stepover_mm must be positive.",
            ),
            (
                json!({"overrides": {"radial_allowance_mm": "bad"}}),
                "test-op: radial_allowance_mm must be finite.",
            ),
            (
                json!({"params": {"bottom_allowance_mm": {"value": "bad"}}}),
                "test-op: bottom_allowance_mm must be finite.",
            ),
            (
                json!({"calculated": {"clearance_z_mm": "bad"}}),
                "test-op: clearance_z_mm must be finite.",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad", "spindle_rpm": "bad"}}),
                "test-op: feed_mm_min must be finite.",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad"}, "params": {"feed_mm_min": {"value": 0}}}),
                "test-op: feed_mm_min must be finite.",
            ),
            (
                json!({"overrides": {"feed_mm_min": 0}}),
                "test-op: feed_mm_min must be positive.",
            ),
            (
                json!({"overrides": {"feed_mm_min": -1}}),
                "test-op: feed_mm_min must be positive.",
            ),
            (
                json!({"params": {"plunge_mm_min": {"value": "bad"}}}),
                "test-op: plunge_mm_min must be finite.",
            ),
            (
                json!({"overrides": {"plunge_mm_min": 0}}),
                "test-op: plunge_mm_min must be positive.",
            ),
            (
                json!({"calculated": {"plunge_mm_min": -1}}),
                "test-op: plunge_mm_min must be positive.",
            ),
            (
                json!({"calculated": {"spindle_rpm": "bad"}}),
                "test-op: spindle_rpm must be finite.",
            ),
            (
                json!({"overrides": {"spindle_rpm": null}, "params": {"spindle_rpm": {"value": 600}}}),
                "test-op: spindle_rpm must be positive.",
            ),
            (
                json!({"overrides": {"spindle_rpm": 0}}),
                "test-op: spindle_rpm must be positive.",
            ),
            (
                json!({"overrides": {"spindle_rpm": -1}}),
                "test-op: spindle_rpm must be positive.",
            ),
        ],
    );
}

#[test]
fn slot_tool_note_errors() {
    slot_errors(
        None,
        &[
            (
                json!({"calculated": {"notes": [42]}}),
                "test-op: Select a flat end mill that fits the slot.",
            ),
            (
                json!({"calculated": {"notes": ["No compatible cutter."]}}),
                "test-op: No compatible cutter.",
            ),
        ],
    );
}

/// Each corner the cutter could not reach is named in cut order and
/// reported where it is in the setup, with what it leaves.
#[test]
fn slot_corner_readouts_are_numbered_and_placed_in_the_setup() {
    use chipwise_geom::Point3;
    use chipwise_ops_prismatic::slot::CornerLeftover;

    let corners = [36.0, 48.0].map(|y| CornerLeftover {
        at: Point3::new(33.0, y, -11.0),
        radius_mm: 4.0,
        remaining_mm: 1.65,
    });
    // The setup origin is 10 mm along X and 2 mm above the chart's.
    let readouts = super::corner_readouts(corners.iter(), |at| [at.x - 10.0, at.y, at.z - 2.0]);
    assert_eq!(
        readouts,
        [
            json!({
                "name": "Slot corner 1", "xyz": [23.0, 36.0, -13.0],
                "radiusMm": 4.0, "remainingMm": 1.65,
                "text": "Slot corner 1 at setup X23.000, Y36.000, Z-13.000 mm leaves a 4.000 mm radius and 1.650 mm of material at the corner.",
            }),
            json!({
                "name": "Slot corner 2", "xyz": [23.0, 48.0, -13.0],
                "radiusMm": 4.0, "remainingMm": 1.65,
                "text": "Slot corner 2 at setup X23.000, Y48.000, Z-13.000 mm leaves a 4.000 mm radius and 1.650 mm of material at the corner.",
            }),
        ]
    );
    assert!(super::corner_readouts([].iter(), |at| at.to_array()).is_empty());
}
