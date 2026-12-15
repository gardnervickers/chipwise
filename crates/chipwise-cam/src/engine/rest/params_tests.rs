use serde_json::{Value, json};

use crate::engine::{
    PlannedOperation,
    next_floor::tests::{assert_parameter_errors, native_kind, plan_with_stub},
    rest::RestPlanner,
};

fn rest_operation(library: &str) -> Value {
    json!({
        "kind": native_kind(library),
        "calculated": {"feed_mm_min": 100.0, "plunge_mm_min": 50.0}
    })
}

fn rest_tool() -> Value {
    json!({"id": "test-tool", "diameter": 3.0})
}

fn rest_errors(library: &str, cases: &[(Value, &str)]) {
    assert_parameter_errors(
        &RestPlanner,
        &Value::Null,
        Some(&rest_tool()),
        &rest_operation(library),
        cases,
    );
}

#[test]
fn residual_objectives_preserve_source_and_limits_even_before_any_remaining_stock_is_found() {
    use crate::intent::{FinishPattern, RestMode, RestSource, Target};
    for kind in ["RestRough", "Rest", "Pencil"] {
        let mut op = rest_operation(kind);
        op["calculated"]["spindle_rpm"] = json!(10000.);
        op["overrides"] = json!({
            "stock_to_leave_mm": 0.1, "rest_tolerance_mm": 0.04,
            "minimum_rest_volume_mm3": 0.25, "rest_overlap_mm": 0.3,
            "floor_z_mm": -3.0, "stepover_mm": 0.6,
        });
        match kind {
            "RestRough" => op["overrides"]["stepdown_mm"] = json!(1.5),
            "Pencil" => op["overrides"]["offset_passes"] = json!(2),
            _ => {
                op["overrides"]["rest_source"] = json!("reference_tool");
                op["overrides"]["reference_diameter_mm"] = json!(8.);
                op["overrides"]["reference_corner_radius_mm"] = json!(0.75);
                op["overrides"]["reference_allowance_mm"] = json!(0.4);
                op["overrides"]["finish_strategy"] = json!("parallel");
            }
        }
        let planned = plan_with_stub(
            &RestPlanner,
            &Value::Null,
            Some(&rest_tool()),
            &op,
            &|input, _| {
                assert_eq!(input.depth, -3.);
                assert_eq!(input.allowance, 0.1);
                Ok(PlannedOperation::default())
            },
        )
        .unwrap();
        let Target::Rest(goal) = &planned.intent().unwrap().target else {
            panic!()
        };
        assert_eq!(goal.floor_z, -3.);
        assert_eq!(goal.settings.allowance_mm, 0.1);
        assert_eq!(goal.settings.tolerance_mm, 0.04);
        assert_eq!(goal.settings.min_volume_mm3, 0.25);
        assert_eq!(goal.settings.overlap_mm, 0.3);
        assert_eq!(goal.stepover_mm, 0.6);
        match (kind, goal.mode, goal.settings.source) {
            (
                "Rest",
                RestMode::Finish {
                    pattern: FinishPattern::Parallel,
                    ..
                },
                RestSource::Reference(reference),
            ) => {
                assert_eq!(reference.diameter_mm, 8.);
                assert_eq!(reference.corner_radius_mm, 0.75);
                assert_eq!(reference.allowance_mm, 0.4);
            }
            ("RestRough", RestMode::Rough { stepdown_mm: 1.5 }, RestSource::InProcess)
            | ("Pencil", RestMode::Pencil { offset_passes: 2 }, RestSource::InProcess) => {}
            _ => panic!("unexpected objective: {goal:?}"),
        }
    }
}

#[test]
fn rest_common_parameter_errors() {
    rest_errors(
        "Rest",
        &[
            (
                json!({"overrides": {"rest_source": "bad", "feed_mm_min": "bad"}}),
                "test-op: Choose in-process stock or a reference tool.",
            ),
            (
                json!({"overrides": {"rest_source": 3}}),
                "test-op: Choose in-process stock or a reference tool.",
            ),
            (
                json!({"overrides": {"rest_source": "reference_tool"}}),
                "test-op: Enter the previous cutter diameter.",
            ),
            (
                json!({"overrides": {"rest_source": "reference_tool", "reference_diameter_mm": "bad"}}),
                "test-op: reference_diameter_mm must be a finite number",
            ),
            (
                json!({"overrides": {"rest_source": "reference_tool", "reference_diameter_mm": 0}}),
                "test-op: The rest cutter must be smaller than the reference cutter.",
            ),
            (
                json!({"overrides": {"rest_source": "reference_tool", "reference_diameter_mm": -1}}),
                "test-op: The rest cutter must be smaller than the reference cutter.",
            ),
            (
                json!({"overrides": {"rest_source": "reference_tool", "reference_diameter_mm": 3}}),
                "test-op: The rest cutter must be smaller than the reference cutter.",
            ),
            (
                json!({"overrides": {"rest_source": "reference_tool", "reference_diameter_mm": 6, "reference_corner_radius_mm": "bad"}}),
                "test-op: reference_corner_radius_mm must be a finite number",
            ),
            (
                json!({"overrides": {"rest_source": "reference_tool", "reference_diameter_mm": 6, "reference_allowance_mm": "bad"}}),
                "test-op: reference_allowance_mm must be a finite number",
            ),
            (
                json!({"overrides": {"stock_to_leave_mm": "bad"}}),
                "test-op: stock_to_leave_mm must be a finite number",
            ),
            (
                json!({"overrides": {"rest_tolerance_mm": "bad"}}),
                "test-op: rest_tolerance_mm must be a finite number",
            ),
            (
                json!({"overrides": {"minimum_rest_volume_mm3": "bad"}}),
                "test-op: minimum_rest_volume_mm3 must be a finite number",
            ),
            (
                json!({"overrides": {"rest_overlap_mm": "bad"}}),
                "test-op: rest_overlap_mm must be a finite number",
            ),
            (
                json!({"overrides": {"floor_z_mm": "bad"}, "calculated": {"params": {"floor_z_mm": {"value": -1}}}}),
                "test-op: floor_z_mm must be a finite number",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad", "plunge_mm_min": "bad"}}),
                "test-op: feed_mm_min must be a finite number",
            ),
            (
                json!({"overrides": {"feed_mm_min": 0}}),
                "test-op: feed_mm_min must be positive",
            ),
            (
                json!({"calculated": {"feed_mm_min": -1}}),
                "test-op: feed_mm_min must be positive",
            ),
            (
                json!({"calculated": {"feed_mm_min": "bad", "notes": [1]}}),
                "test-op: feed_mm_min must be positive",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad"}, "calculated": {"notes": ["Rest cut unavailable."]}}),
                "test-op: Rest cut unavailable.",
            ),
            (
                json!({"overrides": {"plunge_mm_min": "bad"}}),
                "test-op: plunge_mm_min must be a finite number",
            ),
            (
                json!({"overrides": {"plunge_mm_min": -1}}),
                "test-op: plunge_mm_min must be positive",
            ),
            (
                json!({"calculated": {"plunge_mm_min": 0}}),
                "test-op: plunge_mm_min must be positive",
            ),
            (
                json!({"overrides": {"stepover_mm": "bad"}}),
                "test-op: stepover_mm must be a finite number",
            ),
            (
                json!({"overrides": {"stepover_mm": 0}}),
                "test-op: stepover_mm must be positive",
            ),
            (
                json!({"calculated": {"stepover_mm": -1}}),
                "test-op: stepover_mm must be positive",
            ),
            (
                json!({"overrides": {"clearance_z_mm": "bad"}}),
                "test-op: clearance_z_mm must be a finite number",
            ),
            (
                json!({"overrides": {"clearance_z_mm": -1}}),
                "test-op: Clearance height must be at or above the blank.",
            ),
        ],
    );
}

#[test]
fn rest_finish_parameter_errors() {
    rest_errors(
        "Rest",
        &[
            (
                json!({"overrides": {"finish_strategy": "bad", "stepdown_mm": "bad"}}),
                "test-op: Choose automatic, parallel or waterline rest finishing.",
            ),
            (
                json!({"overrides": {"rest_slope_deg": "bad"}}),
                "test-op: rest_slope_deg must be a finite number",
            ),
            (
                json!({"overrides": {"stepdown_mm": "bad"}}),
                "test-op: stepdown_mm must be a finite number",
            ),
            (
                json!({"overrides": {"stepdown_mm": 0}}),
                "test-op: stepdown_mm must be positive",
            ),
            (
                json!({"calculated": {"stepdown_mm": -1}}),
                "test-op: stepdown_mm must be positive",
            ),
            (
                json!({"overrides": {"pass_angle_deg": "bad"}}),
                "test-op: pass_angle_deg must be a finite number",
            ),
        ],
    );
}

#[test]
fn rest_rough_parameter_errors() {
    rest_errors(
        "RestRough",
        &[
            (
                json!({"overrides": {"stepdown_mm": "bad", "clearance_z_mm": "bad"}}),
                "test-op: stepdown_mm must be a finite number",
            ),
            (
                json!({"overrides": {"stepdown_mm": -1}}),
                "test-op: stepdown_mm must be positive",
            ),
            (
                json!({"calculated": {"stepdown_mm": 0}}),
                "test-op: stepdown_mm must be positive",
            ),
        ],
    );
}

#[test]
fn pencil_parameter_errors() {
    rest_errors(
        "Pencil",
        &[
            (
                json!({"overrides": {"offset_passes": "bad", "clearance_z_mm": "bad"}}),
                "test-op: Choose zero to 64 pencil offsets per side.",
            ),
            (
                json!({"overrides": {"offset_passes": null}}),
                "test-op: Choose zero to 64 pencil offsets per side.",
            ),
            (
                json!({"overrides": {"offset_passes": -1}}),
                "test-op: Choose zero to 64 pencil offsets per side.",
            ),
            (
                json!({"overrides": {"offset_passes": 1.0}}),
                "test-op: Choose zero to 64 pencil offsets per side.",
            ),
            (
                json!({"overrides": {"offset_passes": 65}}),
                "test-op: Choose zero to 64 pencil offsets per side.",
            ),
        ],
    );
}

#[test]
fn rest_malformed_values_that_use_defaults_reach_the_chain() {
    let mut operation = rest_operation("Rest");
    operation["overrides"] = json!({"finish_strategy": 3, "floor_z_mm": -2});
    operation["calculated"] = json!({
        "params": {"floor_z_mm": {"value": "bad"}},
        "feed_mm_min": 100.0,
        "spindle_rpm": 10000.0,
        "plunge_mm_min": "bad",
        "stepover_mm": "bad",
        "stepdown_mm": "bad"
    });
    plan_with_stub(
        &RestPlanner,
        &Value::Null,
        Some(&rest_tool()),
        &operation,
        &|input, _| {
            assert_eq!(input.depth, -2.0);
            assert_eq!(input.feeds.plunge, 100.0);
            Ok(PlannedOperation::default())
        },
    )
    .unwrap();
}

#[test]
fn rest_uses_the_last_finish_profile_and_refuses_equal_diameter_before_linking() {
    use crate::{
        catalogs,
        job::Library,
        operation_settings::{Settings, resolve_rest},
        spec::OpKind,
    };
    let tools = catalogs::default_library();
    let library = Library::new(&tools).unwrap();
    let previous = library.finish_reference(OpKind::ParallelFinish, "bm3", 0.125);
    assert!(
        library
            .finish_reference(OpKind::Drilling, "bm3", 0.0)
            .is_none()
    );
    let resolve = |kind, wanted: Value| {
        let mut settings = Settings::default();
        resolve_rest(&mut settings, &wanted, kind, previous);
        settings.report(&Value::Null, &wanted)
    };
    let params = resolve(OpKind::Rest, json!({}));
    assert_eq!(params["rest_source"]["value"], "reference_tool");
    assert_eq!(params["reference_diameter_mm"]["value"], 3.0);
    assert_eq!(params["reference_corner_radius_mm"]["value"], 1.5);
    assert_eq!(params["reference_allowance_mm"]["value"], 0.125);
    rest_errors(
        "Rest",
        &[(
            json!({"params": params}),
            "test-op: The previous finish used a 3 mm cutter. Select a smaller rest cutter or choose In-process stock.",
        )],
    );

    // Pinning in-process still permits clearing areas the previous finish skipped.
    let wanted = json!({"rest_source":"in_process"});
    let mut op = rest_operation("Rest");
    op["params"] = resolve(OpKind::Rest, wanted.clone());
    assert_eq!(op["params"]["rest_source"]["value"], "in_process");
    op["overrides"] = wanted;
    op["calculated"]["spindle_rpm"] = json!(10000.0);
    plan_with_stub(
        &RestPlanner,
        &Value::Null,
        Some(&rest_tool()),
        &op,
        &|_, links| {
            assert!(
                !links
                    .entry
                    .styles
                    .iter()
                    .any(|style| matches!(style, super::EntryStyle::RampZigzag { .. }))
            );
            Ok(PlannedOperation::default())
        },
    )
    .unwrap();
    for kind in [OpKind::Pencil, OpKind::RestRough] {
        assert_eq!(
            resolve(kind, json!({}))["rest_source"]["value"],
            "in_process"
        );
    }
}
