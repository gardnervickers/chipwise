use serde_json::json;

use crate::engine::next_floor::tests::{assert_parameter_errors, native_kind};
use crate::engine::next_swarf::Planner;

#[test]
fn swarf_parameter_errors() {
    assert_parameter_errors(
        &Planner,
        &json!({"target_faces": [0]}),
        Some(&json!({"id": "test-tool", "diameter": 3.})),
        &json!({"kind": native_kind("Swarf"), "calculated": {
            "feed_mm_min": 100., "plunge_mm_min": 50.,
            "params": {"cut_direction": {"value": "climb"}}
        }}),
        &[
            (
                json!({"overrides": {"feed_mm_min": "bad"}}),
                "test-op: feed_mm_min must be a finite number",
            ),
            (
                json!({"overrides": {"feed_mm_min": 0}}),
                "test-op: feed_mm_min must be positive",
            ),
            (
                json!({"overrides": {"feed_mm_min": -1}}),
                "test-op: feed_mm_min must be positive",
            ),
            (
                json!({"calculated": {"feed_mm_min": "bad"}}),
                "test-op: feed_mm_min must be positive",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad", "plunge_mm_min": "bad"}}),
                "test-op: feed_mm_min must be a finite number",
            ),
            (
                json!({"overrides": {"feed_mm_min": null, "plunge_mm_min": "bad"}}),
                "test-op: plunge_mm_min must be a finite number",
            ),
            (
                json!({"overrides": {"plunge_mm_min": 0}}),
                "test-op: plunge_mm_min must be positive",
            ),
            (
                json!({"overrides": {"plunge_mm_min": -1}}),
                "test-op: plunge_mm_min must be positive",
            ),
            (
                json!({"calculated": {"plunge_mm_min": "bad"}}),
                "test-op: plunge_mm_min must be positive",
            ),
            (
                json!({"overrides": {"radial_allowance_mm": "bad"}}),
                "test-op: radial_allowance_mm must be a finite number",
            ),
            (
                json!({"overrides": {"radial_allowance_mm": -1}}),
                "test-op: Radial stock to leave must be nonnegative",
            ),
            (
                json!({"overrides": {"cut_direction": "bad"}}),
                "test-op: Swarf cutting direction must be climb or conventional",
            ),
            (
                json!({"overrides": {"cut_direction": true, "stepdown_mm": "bad"}}),
                "test-op: Swarf cutting direction must be climb or conventional",
            ),
            (
                json!({"overrides": {"cut_direction": null}, "calculated": {
                    "params": {"cut_direction": {"value": "bad"}}
                }}),
                "test-op: Swarf cutting direction must be climb or conventional",
            ),
            (
                json!({"overrides": {"stepdown_mm": "bad"}}),
                "test-op: stepdown_mm must be a finite number",
            ),
            (
                json!({"overrides": {"floor_offset_mm": "bad"}}),
                "test-op: floor_offset_mm must be a finite number",
            ),
            (
                json!({"overrides": {"max_segment_mm": "bad"}}),
                "test-op: max_segment_mm must be a finite number",
            ),
            (
                json!({"overrides": {"max_fanning_deg_per_mm": "bad"}}),
                "test-op: max_fanning_deg_per_mm must be a finite number",
            ),
            (
                json!({"overrides": {"max_tilt_deg": "bad"}}),
                "test-op: max_tilt_deg must be a finite number",
            ),
            (
                json!({"overrides": {"near_ruled_tolerance_mm": "bad"}}),
                "test-op: near_ruled_tolerance_mm must be a finite number",
            ),
        ],
    );
}

#[test]
fn swarf_tool_note_errors() {
    assert_parameter_errors(
        &Planner,
        &json!({"target_faces": [0]}),
        None,
        &json!({"kind": native_kind("Swarf")}),
        &[
            (
                json!({"calculated": {"notes": [false]}}),
                "test-op: Select a swarf cutter from the effective tool catalog.",
            ),
            (
                json!({"calculated": {"notes": ["The selected cutter cannot reach."]}}),
                "test-op: The selected cutter cannot reach.",
            ),
        ],
    );
}
