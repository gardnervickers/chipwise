use serde_json::{Value, json};

use super::{NextPlanInput, NextPlanner, Planner};
use crate::{
    Bounds, Job, Operation, Part, Setup,
    engine::{
        ChainGeometry, JobInputs, OperationChain, environment, frame::OperationFrame, spec,
        stock::JobStock,
    },
};

pub(in crate::engine) fn assert_parameter_errors(
    planner: &dyn NextPlanner,
    geometry: &Value,
    tool: Option<&Value>,
    baseline: &Value,
    cases: &[(Value, &str)],
) {
    let setup = Setup::default();
    let job = Job {
        rigid_tap: true,
        ..Default::default()
    };
    let resolved_setup = json!({
        "origin_model": [0., 0., 0.],
        "rotation": [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        "stock": {"min": [0., 0., -10.], "max": [10., 10., 0.]}
    });
    let (frame, axis) = environment::operation_frame(&resolved_setup).unwrap();
    let part = Part {
        model: None,
        sha256: String::new(),
        bbox: Bounds {
            min: [0., 0., -10.],
            max: [10., 10., 0.],
        },
        analysis: Value::Null,
        mesh: Value::Null,
    };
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
            tool,
            machine: &machine,
            machine_definition,
            chain: &operation_chain,
            contact_backend: inputs.contact_backend,
        };
        let Err(error) = planner.plan(input, &|_, _| panic!("Unexpected chain call for {patch}"))
        else {
            panic!(
                "Expected a parameter error for {} with {patch}",
                operation.kind
            );
        };
        assert_eq!(
            error.to_string(),
            *expected,
            "{} with {patch}",
            operation.kind
        );
    }
}

fn hole_errors(label: &str, tool_type: &str, cases: &[(Value, &str)]) {
    let kind = spec::specs()
        .iter()
        .find(|spec| spec.ui_kinds[0].label == label)
        .unwrap()
        .native_kind;
    assert_parameter_errors(
        &Planner,
        &json!({
            "centers": [[2., 2.]], "diameter": 4., "top_z": 0., "bottom_z": -4.,
            "start_diameter": 3., "thread_depth_mm": 3., "pitch": 1.
        }),
        Some(&json!({"id": "test-tool", "diameter": 3., "type": tool_type})),
        &json!({
            "kind": kind,
            "calculated": {"feed_mm_min": 100., "spindle_rpm": 1000.}
        }),
        cases,
    );
}

#[test]
fn hole_parameter_errors() {
    hole_errors(
        "Drill",
        "drill",
        &[
            (
                json!({"overrides": {"selection": {"target": {"faces":[1]}}}}),
                "test-op: Invalid hole selection: Choose cutting geometry with operation targets.",
            ),
            (
                json!({"overrides": {"selection": {"avoid": "bad"}, "spindle_rpm": "bad"}}),
                "test-op: Invalid hole selection: invalid type: string \"bad\", expected a sequence",
            ),
            (
                json!({"overrides": {"spindle_rpm": "bad", "feed_mm_min": "bad"}}),
                "test-op: Supply a finite spindle_rpm.",
            ),
            (
                json!({"overrides": {"spindle_rpm": 0}}),
                "test-op: Supply a positive spindle_rpm for hole making.",
            ),
            (
                json!({"overrides": {"spindle_rpm": -1}}),
                "test-op: Supply a positive spindle_rpm for hole making.",
            ),
            (
                json!({"overrides": {"spindle_rpm": 0.4, "feed_mm_min": "bad"}}),
                "test-op: Spindle speed rounds to zero RPM.",
            ),
            (
                json!({"overrides": {"spindle_rpm": null}, "params": {"spindle_rpm": {"value": 600}}}),
                "test-op: Supply a positive spindle_rpm for hole making.",
            ),
            (
                json!({"params": {"feed_mm_min": {"value": "bad"}}}),
                "test-op: Supply a finite feed_mm_min.",
            ),
            (
                json!({"overrides": {"feed_mm_min": "bad"}, "params": {"feed_mm_min": {"value": 0}}}),
                "test-op: Supply a finite feed_mm_min.",
            ),
            (
                json!({"calculated": {"feed_mm_min": 0}}),
                "test-op: Supply a positive feed_mm_min for hole making.",
            ),
            (
                json!({"calculated": {"feed_mm_min": -1}}),
                "test-op: Supply a positive feed_mm_min for hole making.",
            ),
            (
                json!({"calculated": {"plunge_mm_min": "bad"}}),
                "test-op: Supply a finite plunge_mm_min.",
            ),
            (
                json!({"calculated": {"dwell_s": "bad"}}),
                "test-op: Supply a finite dwell_s.",
            ),
            (
                json!({"overrides": {"dwell_s": 1, "dwell": "bad"}}),
                "test-op: Supply a finite dwell.",
            ),
            (
                json!({"overrides": {"peck_mm": "bad"}}),
                "test-op: Supply a finite peck_mm.",
            ),
            (
                json!({"overrides": {"chip_break_mm": "bad", "cycle": "unknown"}}),
                "test-op: Supply a finite chip_break_mm.",
            ),
            (
                json!({"overrides": {"cycle": 42}}),
                "test-op: Supply a cycle name such as G81 or G83.",
            ),
            (
                json!({"overrides": {"cycle": "unknown"}}),
                "test-op: Cycle \"unknown\" does not apply to drilling.",
            ),
            (
                json!({"overrides": {"cycle": "g83", "peck_mm": 0}}),
                "test-op: \"g83\" requires a peck distance.",
            ),
            (
                json!({"overrides": {"clearance_z_mm": "bad"}}),
                "test-op: Supply a finite clearance_z_mm.",
            ),
            (
                json!({"overrides": {"breakthrough_mm": "bad"}}),
                "test-op: Supply a finite breakthrough_mm.",
            ),
            (
                json!({"overrides": {"bottom_allowance_mm": "bad"}}),
                "test-op: Supply a finite bottom_allowance_mm.",
            ),
            (
                json!({"overrides": {"radial_allowance_mm": "bad"}}),
                "test-op: Supply a finite radial_allowance_mm.",
            ),
            (
                json!({"overrides": {"bottom_allowance_mm": 0, "stock_to_leave_mm": "bad", "radial_allowance_mm": "bad"}}),
                "test-op: Supply a finite stock_to_leave_mm.",
            ),
            (
                json!({"overrides": {"floor_z_mm": "bad", "depth_z_mm": "bad"}}),
                "test-op: Supply a finite floor_z_mm.",
            ),
            (
                json!({"overrides": {"depth_z_mm": "bad"}, "params": {"floor_z_mm": {"value": "bad"}}}),
                "test-op: Supply a finite depth_z_mm.",
            ),
            (
                json!({"overrides": {"pilot_diameter_mm": "bad"}}),
                "test-op: Supply a finite pilot_diameter_mm.",
            ),
            (
                json!({"overrides": {"retract_mm": "bad"}}),
                "test-op: Supply a finite retract_mm.",
            ),
        ],
    );
}

#[test]
fn spot_parameter_errors() {
    hole_errors(
        "Spot drill",
        "spot_tool",
        &[
            (
                json!({"overrides": {"spot_diameter_mm": "bad"}}),
                "test-op: Supply a finite spot_diameter_mm.",
            ),
            (
                json!({"overrides": {"cycle": "G83", "peck_mm": 1}}),
                "test-op: Cycle \"G83\" does not apply to spot.",
            ),
        ],
    );
}

#[test]
fn reaming_parameter_errors() {
    hole_errors(
        "Ream",
        "reamer",
        &[(
            json!({"overrides": {"cycle": "G89", "dwell_s": 0}}),
            "test-op: \"G89\" requires dwell seconds.",
        )],
    );
}

#[test]
fn tapping_parameter_errors() {
    hole_errors(
        "Tap",
        "tap_tool",
        &[
            (
                json!({"overrides": {"pitch_mm": "bad"}}),
                "test-op: Supply a finite pitch_mm.",
            ),
            (
                json!({"overrides": {"pitch_mm": 0}}),
                "test-op: The requested pitch differs from the recognized thread pitch.",
            ),
            (
                json!({"overrides": {"tap_lead_mm": "bad"}}),
                "test-op: Supply a finite tap_lead_mm.",
            ),
            (
                json!({"overrides": {"tap_mode": "unknown"}}),
                "test-op: Unsupported Tap mode. Choose rigid tapping or add a Thread mill operation.",
            ),
            (
                json!({"overrides": {"tap_mode": 42}}),
                "test-op: Unsupported Tap mode. Choose rigid tapping or add a Thread mill operation.",
            ),
            (
                json!({"overrides": {"tap_mode": "threadMill"}}),
                "test-op: Unsupported Tap mode. Choose rigid tapping or add a Thread mill operation.",
            ),
            (
                json!({"overrides": {"tap_mode": "G84"}}),
                "test-op: LinuxCNC G84 uses a floating holder. Change the cycle to G33.1 for rigid tapping.",
            ),
            (
                json!({"overrides": {"tap_mode": "rigid", "cycle": "g84"}}),
                "test-op: LinuxCNC G84 uses a floating holder. Change the cycle to G33.1 for rigid tapping.",
            ),
            (
                json!({"overrides": {"tap_mode": "rigid", "tapMode": "G84"}}),
                "test-op: LinuxCNC G84 uses a floating holder. Change the cycle to G33.1 for rigid tapping.",
            ),
        ],
    );
}

/// A plug tap's lead comes from its tool library entry when the operation
/// sets none, so its tip travels past the last full thread by that lead.
#[test]
fn tap_lead_comes_from_the_tool_library() {
    assert_eq!(super::tool_lead(&json!({"type": "tap_tool"})), Ok(None));
    assert_eq!(
        super::tool_lead(&json!({"type": "tap_tool", "lead_mm": null})),
        Ok(None)
    );
    assert_eq!(
        super::tool_lead(&json!({"type": "tap_tool", "lead_mm": 4.0})),
        Ok(Some(4.0))
    );
    let kind = spec::specs()
        .iter()
        .find(|spec| spec.ui_kinds[0].label == "Tap")
        .unwrap()
        .native_kind;
    assert_parameter_errors(
        &Planner,
        &json!({
            "centers": [[2., 2.]], "diameter": 4., "top_z": 0., "bottom_z": -4.,
            "start_diameter": 3., "thread_depth_mm": 3., "pitch": 1.
        }),
        Some(&json!({"id": "test-tool", "diameter": 3., "type": "tap_tool", "lead_mm": -1.0})),
        &json!({
            "kind": kind,
            "calculated": {"feed_mm_min": 100., "spindle_rpm": 1000.}
        }),
        &[(
            json!({}),
            "test-op: The tap's lead_mm in the tool library must be a finite length of zero or more.",
        )],
    );
}

#[test]
fn thread_milling_parameter_errors() {
    hole_errors(
        "Thread mill",
        "thread_mill_tool",
        &[
            (
                json!({"overrides": {"radial_passes": "bad", "spring_passes": "bad", "spindle_rpm": "bad"}}),
                "test-op: Supply a whole number for radial_passes.",
            ),
            (
                json!({"overrides": {"radial_passes": 1.0}}),
                "test-op: Supply a whole number for radial_passes.",
            ),
            (
                json!({"overrides": {"radial_passes": -1}}),
                "test-op: Supply a whole number for radial_passes.",
            ),
            (
                json!({"overrides": {"spring_passes": "bad"}}),
                "test-op: Supply a whole number for spring_passes.",
            ),
            (
                json!({"overrides": {"spring_passes": -1}}),
                "test-op: Supply a whole number for spring_passes.",
            ),
            (
                json!({"params": {"thread_direction": {"value": "unknown"}}}),
                "test-op: Supply bottom_up or top_down for thread_direction.",
            ),
            (
                json!({"overrides": {"thread_hand": "unknown"}}),
                "test-op: Supply right or left for thread_hand.",
            ),
            (
                json!({"overrides": {"thread_hand": "right", "threadHand": "left"}}),
                "test-op: Conflicting values for thread_hand.",
            ),
            (
                json!({"overrides": {"pitch_mm": "bad"}}),
                "test-op: Supply a finite pitch_mm.",
            ),
            (
                json!({"overrides": {"floor_z_mm": 0}}),
                "test-op: The selected depth is outside the recognized thread length.",
            ),
        ],
    );
}

#[test]
fn counterbore_parameter_errors() {
    hole_errors(
        "Counterbore",
        "end_mill",
        &[
            (
                json!({"overrides": {"cycle": "G82", "dwell": 0}}),
                "test-op: Cycle \"G82\" does not apply to counterbore.",
            ),
            (
                json!({"overrides": {"dwell": 0.1}}),
                "test-op: Helical boring does not use peck, chip-break lift or dwell.",
            ),
        ],
    );
}

#[test]
fn boring_parameter_errors() {
    hole_errors(
        "Helical bore",
        "end_mill",
        &[
            (
                json!({"overrides": {"stepover_mm": 0.5}}),
                "test-op: Bore stepover is unsupported. Remove the stepover override.",
            ),
            (
                json!({"overrides": {"cycle": "G85"}}),
                "test-op: Cycle \"G85\" does not apply to bore.",
            ),
            (
                json!({"overrides": {"helix_pitch_mm": "bad"}}),
                "test-op: Supply a finite helix_pitch_mm.",
            ),
            (
                json!({"overrides": {"helix_pitch_mm": 1}, "calculated": {"stepdown_mm": "bad"}}),
                "test-op: Supply a finite stepdown_mm.",
            ),
            (
                json!({"overrides": {"bore_finish_allowance_mm": "bad"}}),
                "test-op: Supply a finite bore_finish_allowance_mm.",
            ),
        ],
    );
}

#[test]
fn inferred_hole_kind_parameter_errors() {
    hole_errors(
        "Drill or bore holes",
        "drill",
        &[(
            json!({"overrides": {"cycle": "G86"}}),
            "test-op: Cycle \"G86\" does not apply to holes.",
        )],
    );
    hole_errors(
        "Drill or bore holes",
        "end_mill",
        &[
            (
                json!({"overrides": {"cycle": "G81"}}),
                "test-op: Cycle \"G81\" does not apply to holes.",
            ),
            (
                json!({"overrides": {"hole_method": "drill"}}),
                "test-op: Select a drill for this holemaking process.",
            ),
        ],
    );
}

#[test]
fn drill_refuses_a_group_with_an_incompatible_selected_center() {
    let geometry = |x, diameter| {
        json!({
            "centers": [[x, 2.]], "diameter": diameter, "top_z": 0., "bottom_z": -4.
        })
    };
    assert_parameter_errors(
        &Planner,
        &json!({"regions": [geometry(2., 3.), geometry(6., 4.)]}),
        Some(&json!({"id": "drill", "diameter": 3., "type": "drill"})),
        &json!({
            "kind": "drilling",
            "calculated": {"feed_mm_min": 100., "spindle_rpm": 1000.}
        }),
        &[(
            json!({}),
            "test-op (Selection): The selected drill does not fit every selected hole. Use separate toolpaths for different drill sizes. at [6, 2, 0] mm",
        )],
    );
}

#[test]
fn hole_tool_note_errors() {
    assert_parameter_errors(
        &Planner,
        &json!({"centers": [[2., 2.]]}),
        None,
        &json!({}),
        &[
            (
                json!({"calculated": {"notes": [42]}}),
                "test-op: Select a tool compatible with the hole geometry.",
            ),
            (
                json!({"calculated": {"notes": ["No compatible cutter."]}}),
                "test-op: No compatible cutter.",
            ),
        ],
    );
}
