use serde_json::{Value, json};

use super::super::{
    ChainGeometry, JobInputs, NextPlanInput, NextPlanner, OperationChain, environment,
    frame::OperationFrame, stock::JobStock,
};
use crate::{Bounds, Job, Operation, Part, Setup};

pub(in crate::engine) fn assert_param_errors(
    planner: &dyn NextPlanner,
    geometry: &Value,
    baseline: &Value,
    cases: &[(Value, &str)],
) {
    let setup = Setup::default();
    let job = Job::default();
    let resolved_setup = json!({
        "origin_model": [0., 0., 0.],
        "rotation": [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        "stock": {"min": [0., 0., 0.], "max": [10., 10., 5.]},
        "part_bounds": {"min": [0., 0., 0.], "max": [10., 10., 5.]}
    });
    let (frame, axis) = environment::operation_frame(&resolved_setup).unwrap();
    let part = Part {
        model: None,
        sha256: String::new(),
        bbox: Bounds {
            min: [0., 0., 0.],
            max: [10., 10., 5.],
        },
        analysis: Value::Null,
        mesh: Value::Null,
    };
    let tool = json!({"id": "test-tool", "diameter": 3.});
    let machine = crate::cutting::machine_profile(&job.machine).unwrap();
    let machine_definition = crate::catalogs::machine_profile(&job.machine).unwrap();
    let chain_geometry = ChainGeometry::default();
    let job_stock = JobStock::new(part.bbox, job.finish_tolerance_mm);
    let inputs = JobInputs {
        part: &part,
        job: &job,
        stock_bounds: part.bbox,
        library: &Value::Null,
        machine: &machine,
        setup: &resolved_setup,
        operation_setup: None,
        index: None,
        chain_geometry: &chain_geometry,
        cache_scope: None,
        production: true,
        contact_backend: Default::default(),
        cancellation: &Default::default(),
    };

    for (patch, expected) in cases {
        let mut authored = baseline.clone();
        for (source, fields) in patch.as_object().unwrap() {
            for (key, value) in fields.as_object().unwrap() {
                authored[source][key] = value.clone();
            }
        }
        let operation = Operation {
            id: "test-op".into(),
            ..serde_json::from_value(crate::engine::next_floor::tests::with_planner_kind(
                planner, &authored,
            ))
            .unwrap()
        };
        let operation_chain = OperationChain {
            support_floor: f64::INFINITY,
            crest: None,
            reads: &crate::engine::stock_reads::Reads::new(),
            inputs,
            operation: crate::engine::PlanOperation::unrecorded(&operation),
            job_stock: &job_stock,
            seeds_rolling_stock: false,
            stock: None,
        };
        let input = NextPlanInput {
            resolution: Default::default(),
            job: &job,
            operation: crate::engine::PlanOperation::unrecorded(&operation),
            geometry,
            setup: &setup,
            resolved_setup: &resolved_setup,
            operation_setup: &resolved_setup,
            frame: Ok(OperationFrame { frame, axis }),
            part: &part,
            chain_geometry: &chain_geometry,
            stock: &job.stock,
            stock_bounds: part.bbox,
            tools: &[],
            tool: Some(&tool),
            machine: &machine,
            machine_definition,
            chain: &operation_chain,
            contact_backend: inputs.contact_backend,
        };
        let Err(error) = planner.plan(input, &|_, _| panic!("Unexpected chain call for {patch}"))
        else {
            panic!("Expected a parameter error for {patch}");
        };
        assert_eq!(error.to_string(), *expected, "{patch}");
    }
}

#[test]
fn trace_parameter_errors() {
    assert_param_errors(
        &super::Planner,
        &json!({"points": [[0., 0.], [5., 5.]]}),
        &json!({"calculated": {
            "floor_z_mm": -1., "feed_mm_min": 100., "plunge_mm_min": 50.,
            "spindle_rpm": 1000., "stepdown_mm": 1.
        }}),
        &[
            (
                json!({"calculated": {"floor_z_mm": "bad"}}),
                "test-op: Trace requires a finite floor_z_mm",
            ),
            (
                json!({"calculated": {"feed_mm_min": "bad"}}),
                "test-op: No feed is set for this toolpath. Set a feed or choose a tool with cut data.",
            ),
            (
                json!({"calculated": {
                    "feed_mm_min": null,
                    "notes": ["Requested stickout must be positive and at most 18.000 mm for this tool and job."]
                }}),
                "test-op: No cut data for this tool: Requested stickout must be positive and at most 18.000 mm for this tool and job.",
            ),
            (
                json!({"calculated": {"plunge_mm_min": "bad"}}),
                "test-op: Trace requires a finite plunge_mm_min",
            ),
            (
                json!({"calculated": {"spindle_rpm": "bad"}}),
                "test-op: Trace requires a finite spindle_rpm",
            ),
            (
                json!({"overrides":{"multiple_depths":true}, "calculated": {"stepdown_mm": "bad"}}),
                "test-op: Trace requires a finite stepdown_mm",
            ),
            (
                json!({"calculated": {"feed_mm_min": 0.}}),
                "test-op: Trace feeds and spindle speed must be positive",
            ),
            (
                json!({"calculated": {"plunge_mm_min": -1.}}),
                "test-op: Trace feeds and spindle speed must be positive",
            ),
            (
                json!({"calculated": {"spindle_rpm": 0.}}),
                "test-op: Trace feeds and spindle speed must be positive",
            ),
            (
                json!({"calculated": {"feed_mm_min": "bad", "spindle_rpm": "bad"}}),
                "test-op: No feed is set for this toolpath. Set a feed or choose a tool with cut data.",
            ),
            (
                json!({
                    "overrides": {"feed_mm_min": "bad"},
                    "params": {"feed_mm_min": {"value": 0.}},
                    "calculated": {"stepdown_mm": "bad"}
                }),
                "test-op: Trace feeds and spindle speed must be positive",
            ),
            (
                json!({
                    "overrides": {"feed_mm_min": "bad", "multiple_depths":true},
                    "params": {"feed_mm_min": {"value": "bad"}},
                    "calculated": {"stepdown_mm": "bad"}
                }),
                "test-op: Trace requires a finite stepdown_mm",
            ),
        ],
    );
}
