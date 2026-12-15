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

#[test]
fn swarf_intent_places_the_flank_outside_opposing_walls_and_stops_above_the_lower_edge() {
    use crate::{
        Job, OperationTargets, Setup, Stock, Workholding, analyse_step, engine::NextRegistry,
    };
    use chipwise_camcore::select::Target;
    use chipwise_geom::FaceId;
    use chipwise_toolpath::{MoveKind, Span};

    let part = analyse_step(include_bytes!(
        "../../../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let mut planner = crate::Planner::default();
    let mut template = planner
        .plan_preview_with_registry(
            &part,
            Job {
                machine: "generic-tcp-trunnion".into(),
                workholding: Some(Workholding::None),
                setups: vec![Setup::default()],
                stock: Stock::grown([0.; 3], [0.; 3]),
                ..Job::default()
            },
            &NextRegistry::default(),
        )
        .unwrap()
        .job;
    for operation in &mut template.operations {
        operation.enabled = false;
    }
    for (sign, x, allowance, floor) in [
        (-1., part.bbox.min[0], 0., 1.),
        (1., part.bbox.max[0], 0.25, 3.),
    ] {
        let wall = part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|face| face["kind"] == "plane" && face["direction"] == json!([sign, 0., 0.]))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let mut job = template.clone();
        let id = job
            .add_operation(
                "swarf",
                "top",
                OperationTargets {
                    faces: vec![wall],
                    ..Default::default()
                },
                None,
                serde_json::from_value(json!({
                    "tool":"em10", "max_segment_mm":2.,
                    "floor_offset_mm":floor, "radial_allowance_mm":allowance,
                }))
                .unwrap(),
            )
            .unwrap();
        let planned = planner.plan_preview(&part, job).unwrap();
        let path = NextRegistry::production()
            .plan_operation(&planned, &id)
            .unwrap();
        let outcome = planned
            .operation_outcomes
            .iter()
            .find(|outcome| outcome["id"] == id)
            .unwrap();
        let crate::intent::Target::Swarf(goal) = &outcome.intent().unwrap().target else {
            panic!()
        };
        assert_eq!(
            goal.selection.target,
            Target::Faces(vec![FaceId(wall as u32)])
        );
        assert_eq!(goal.options.floor_offset_mm, floor);
        assert_eq!(goal.radial_offset_mm, allowance);

        let mut tips = Vec::new();
        for span in &path.spans {
            match span {
                Span::ConstantAxis { moves, .. } => tips.extend(
                    moves
                        .iter()
                        .filter(|m| m.kind == MoveKind::Cut)
                        .flat_map(|m| [m.curve.start(), m.curve.end()]),
                ),
                Span::Simultaneous { samples, .. } => tips.extend(
                    samples
                        .iter()
                        .filter(|s| s.kind == MoveKind::Cut)
                        .map(|s| s.tip),
                ),
                _ => {}
            }
        }
        assert!(!tips.is_empty());
        let min_z = tips.iter().map(|tip| tip.z).reduce(f64::min).unwrap();
        assert!(
            (min_z - part.bbox.min[2] - goal.options.floor_offset_mm).abs() < 1e-6,
            "{min_z}"
        );
        for tip in tips {
            // The 10 mm flat end mill contacts this vertical plane along a generator.
            assert!(
                ((tip.x - x) * sign - 5. - goal.radial_offset_mm).abs() < 1e-6,
                "{tip:?}"
            );
        }
    }
}

#[test]
fn swarf_intent_pairs_part_guides_without_expanding_an_empty_face_selection() {
    use crate::engine::{
        NextPlanError, NextPlanInput, NextPlanner, PlanChain, PlannedOperation,
        next_floor::tests::plan_with_stub,
    };
    use chipwise_camcore::select::Target;
    use chipwise_ops_multiaxis::swarf::SwarfInput;

    struct Inspect;
    impl NextPlanner for Inspect {
        fn plan(
            &self,
            input: NextPlanInput<'_>,
            chain: &PlanChain<'_>,
        ) -> Result<PlannedOperation, NextPlanError> {
            Planner.plan(
                input.with_generator(|intent, _, _| {
                    let crate::intent::Target::Swarf(goal) = &intent.target else {
                        panic!()
                    };
                    let SwarfInput::Guides { lower, upper } = &goal.source else {
                        panic!()
                    };
                    assert_eq!(lower[1].to_array(), [7., 2., -4.]);
                    assert_eq!(upper[1].to_array(), [7., 3., 0.]);
                    Ok(Default::default())
                }),
                chain,
            )
        }
    }
    let operation = json!({"kind":native_kind("Swarf"), "calculated":{
        "feed_mm_min":100., "plunge_mm_min":50., "spindle_rpm":1000.
    }});
    let mut geometry = json!({
        "lower_guide":[[1.,2.,-5.],[7.,2.,-4.]],
        "upper_guide":[[1.,2.,0.],[7.,3.,0.]]
    });
    let resolve = |geometry: &serde_json::Value| {
        plan_with_stub(
            &Inspect,
            geometry,
            Some(&json!({"id":"endmill", "diameter":3.})),
            &operation,
            &|_, _| panic!("inspection precedes any generation"),
        )
    };
    let target = |plan: PlannedOperation| {
        let crate::intent::Target::Swarf(goal) = &plan.intent().unwrap().target else {
            panic!()
        };
        goal.selection.target.clone()
    };
    assert_eq!(target(resolve(&geometry).unwrap()), Target::WholePart);
    geometry["target_faces"] = json!([]);
    assert_eq!(target(resolve(&geometry).unwrap()), Target::Faces(vec![]));
    geometry["target_faces"] = json!("lost pick");
    assert!(resolve(&geometry).is_err());
}
