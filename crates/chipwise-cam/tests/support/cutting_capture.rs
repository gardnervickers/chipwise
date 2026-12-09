//! Capture cutting results at the job and standalone calculator entry points.

use std::{collections::BTreeSet, path::Path};

use super::*;
use crate::{Job, Planner, analyse_step, engine::NextRegistry, spec::specs};

const SAMPLES: [(&str, &[u8]); 3] = [
    (
        "bracket",
        include_bytes!("../../../../cam/samples/bracket.step"),
    ),
    (
        "manifold",
        include_bytes!("../../../../cam/samples/manifold.step"),
    ),
    ("mold", include_bytes!("../../../../cam/samples/mold.step")),
];
const MATERIALS: [&str; 3] = ["aluminum", "steel_1018", "acetal"];
const MACHINES: [&str; 2] = ["generic-mill", "tormach_770"];

#[path = "stable_json.rs"]
mod stable_json;

/// Cases whose summary sums differ on aarch64 because their target is the
/// mold top flat finish, which follows platform-dependent curved-face
/// triangulation (see the cross-platform triangulation and flat-finish
/// investigation). Only their summary `sum` and `absSum` are skipped.
const KNOWN_CROSS_PLATFORM: &[&str] = &[
    "mold/top/acetal/generic-mill/default/top-flat_finish-c4c5dd7eb1aa8c2b",
    "mold/top/acetal/tormach_770/default/top-flat_finish-c4c5dd7eb1aa8c2b",
    "mold/top/aluminum/generic-mill/default/top-flat_finish-c4c5dd7eb1aa8c2b",
    "mold/top/aluminum/tormach_770/default/top-flat_finish-c4c5dd7eb1aa8c2b",
    "mold/top/steel_1018/generic-mill/default/top-flat_finish-c4c5dd7eb1aa8c2b",
    "mold/top/steel_1018/tormach_770/default/top-flat_finish-c4c5dd7eb1aa8c2b",
];

// Results are recorded as values (small) or summaries (large) and compared
// within a tolerance, so the golden holds on every platform.
fn outcome(result: Result<Value, String>) -> Value {
    match result {
        Ok(values) => stable_json::record(&values),
        Err(error) => json!({"error": error}),
    }
}

#[derive(Default)]
struct Capture(Vec<Value>);

impl Capture {
    fn job_case(
        &mut self,
        name: String,
        context: CutContext<'_>,
        operation: &Operation,
        target: &Value,
    ) {
        let wanted = Value::Object(operation.overrides.clone());
        let calculated = context.calculate(operation, target, &wanted);
        let mut updated = operation.clone();
        context.update_operation(&mut updated, target);
        context.record_tool(&updated);
        self.0.push(json!({
            "case": name,
            "kind": operation.kind,
            "overrides": wanted,
            "target": stable_json::record(target),
            "roughingFullDepth": context.roughing_full_depth,
            "calculate": outcome(calculated),
            "update": {
                "result": stable_json::record(&json!([updated.calculated, updated.params, updated.readouts, updated.regions])),
                "calculationNote": updated.readouts["calculationNote"],
            },
        }));
    }

    fn check(self) {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cutting_capture.json");
        stable_json::check_golden(&path, "cutting", &self.0, KNOWN_CROSS_PLATFORM);
    }
}

fn operation(kind: &str, overrides: Value) -> Operation {
    Operation {
        id: "capture".into(),
        kind: kind.into(),
        overrides: overrides.as_object().unwrap().clone(),
        ..Operation::default()
    }
}

fn tool_target(target: &Value, tool: &Value) -> Value {
    let mut target = target.clone();
    // Exercise size-matched selection for each catalog tool even when the part
    // has no recognized hole at that diameter or pitch.
    let diameter = diameter(tool);
    match tool["type"].as_str() {
        Some("drill" | "reamer" | "boring_bar" | "counterbore") => {
            target["diameter"] = json!(diameter);
        }
        Some("tap") => {
            target["major"] = json!(diameter);
            target["pitch"] = tool["pitch_mm"].clone();
            target["start_diameter"] = json!(diameter - 1.0);
        }
        Some("thread_mill") => {
            target["major"] = json!(diameter + 4.0);
            target["pitch"] = json!(1.0);
            target["start_diameter"] = json!(diameter + 3.5);
        }
        Some("end_mill") if target["diameter"].is_number() => {
            target["diameter"] = json!(diameter + 3.0);
        }
        _ => {}
    }
    target
}

fn registry_cases(
    capture: &mut Capture,
    prefix: &str,
    context: CutContext<'_>,
    templates: &[Value],
    catalog_tools: &[Value],
) {
    let top = context.setup["stock"]["max"][2].as_f64().unwrap() - 1.0;
    let fallback = json!({
        "top_z": top, "rim_z": top, "floor_z": top - 2.0,
        "feature_floor_z": top - 1.0, "bottom_z": top - 2.0, "bottom": "flat",
        "width": 6.0, "major": 6.0, "diameter": 5.0, "start_diameter": 5.0, "pitch": 1.0,
    });
    for strategy in specs() {
        let template = templates
            .iter()
            .filter(|target| target["kind"] == strategy.native_kind)
            .flat_map(|target| {
                target["regions"]
                    .as_array()
                    .map_or_else(|| std::slice::from_ref(target), Vec::as_slice)
            })
            .find(|target| !target["refusal"].is_string())
            .unwrap_or(&fallback);
        for spelling in strategy.ui_kinds {
            let kind = spelling.kind;
            let name = format!("{prefix}/registry/{kind}");
            capture.job_case(
                format!("{name}/auto"),
                context,
                &operation(kind, json!({})),
                template,
            );
            for tool in catalog_tools {
                let tool_id = id(tool);
                let target = tool_target(template, tool);
                let wanted = json!({"tool": tool_id});
                capture.job_case(
                    format!("{name}/{tool_id}"),
                    context,
                    &operation(kind, wanted),
                    &target,
                );
                if matches!(kind, "tap" | "tapping") && tool["type"] == "thread_mill" {
                    let wanted = json!({"tool": tool_id, "tap_mode": "threadMill"});
                    capture.job_case(
                        format!("{name}/{tool_id}/threadMill"),
                        context,
                        &operation(kind, wanted),
                        &target,
                    );
                }
            }
        }
    }
}

fn authored_cases(capture: &mut Capture, prefix: &str, context: CutContext<'_>) {
    let top = context.setup["stock"]["max"][2].as_f64().unwrap() - 1.0;
    let target = json!({
        "top_z": top, "floor_z": top - 4.0, "bottom_z": top - 4.0,
        "feature_floor_z": top - 2.0, "diameter": 5.0, "bottom": "flat",
        "target_key": "outside", "major": 6.0, "pitch": 1.0, "start_diameter": 5.0,
    });
    for (label, kind, wanted) in [
        (
            "dimensions",
            "roughing",
            json!({"tool":"em6", "stepdown_mm":1.0, "stepover_mm":0.6}),
        ),
        ("full-depth", "roughing", json!({"tool":"em6"})),
        ("rigid", "tap", json!({"tool":"tap-m6", "tap_mode":"rigid"})),
        (
            "threadMill",
            "tap",
            json!({"tool":"tm3", "tap_mode":"threadMill"}),
        ),
        (
            "drill-shallow",
            "drilling",
            json!({"tool":"drill5", "depth_z_mm":top - 10.0}),
        ),
        (
            "drill-deep",
            "drilling",
            json!({"tool":"drill5", "depth_z_mm":top - 15.0}),
        ),
        (
            "chamfer-spot",
            "edge_chamfer",
            json!({"tool":"spot1", "width_mm":0.3}),
        ),
        (
            "chamfer-drill",
            "edge_chamfer",
            json!({"tool":"drill5", "width_mm":0.3}),
        ),
        (
            "parallel-flat",
            "parallel_finish",
            json!({"tool":"em6", "finish_strategy":"parallel"}),
        ),
        (
            "waterline-override",
            "parallel_finish",
            json!({"tool":"bm6", "finish_strategy":"waterline"}),
        ),
        (
            "scallop-override",
            "rest",
            json!({"tool":"bm6", "finish_strategy":"scallop"}),
        ),
        (
            "outside",
            "outside_profile",
            json!({"tool":"em6", "spring_passes":1}),
        ),
        ("wall", "wall_finish", json!({"tool":"em6"})),
        ("client-only", "rest_pocket", json!({"tool":"bm6"})),
        ("unknown-auto", "unknown-operation", json!({})),
        (
            "unknown-explicit",
            "unknown-operation",
            json!({"tool":"em6"}),
        ),
        (
            "unknown-tool",
            "unknown-operation",
            json!({"tool":"missing"}),
        ),
        ("malformed-tool", "unknown-operation", json!({"tool":6})),
    ] {
        let mut target = target.clone();
        if label == "parallel-flat" {
            target["selected_finish_flat"] = json!(true);
        }
        if label == "threadMill" {
            target["start_diameter"] = json!(5.5);
        }
        let context = CutContext {
            roughing_full_depth: label == "full-depth",
            ..context
        };
        capture.job_case(
            format!("{prefix}/authored/{label}"),
            context,
            &operation(kind, wanted),
            &target,
        );
    }
}

fn standalone_cases(capture: &mut Capture, tools: &[Value], material: &str, machine: &str) {
    for (label, tool_id, input) in [
        ("facing", "fm25", json!({"kind":"facing"})),
        (
            "roughing",
            "em6",
            json!({"kind":"roughing", "floor_z_mm":-5.0}),
        ),
        (
            "roughing-clearing",
            "em6",
            json!({"kind":"roughing", "clearing":{"kind":"adaptive"}}),
        ),
        (
            "adaptive",
            "em6",
            json!({"kind":"adaptive", "authored_stepdown_mm":1.0, "authored_stepover_mm":0.5}),
        ),
        ("adaptive-pocket", "em6", json!({"kind":"adaptive_pocket"})),
        ("pocket", "em6", json!({"kind":"pocket"})),
        ("slot", "em6", json!({"kind":"slot"})),
        ("bore", "em6", json!({"kind":"bore", "diameter_mm":10.0})),
        (
            "contour-full-depth",
            "em6",
            json!({"kind":"contour", "floor_z_mm":-5.0, "full_depth_finish":true}),
        ),
        (
            "contour-too-deep",
            "em6",
            json!({"kind":"contour", "floor_z_mm":-80.0, "full_depth_finish":true}),
        ),
        ("swarf", "bm6", json!({"kind":"swarf"})),
        ("flat", "em6", json!({"kind":"flat"})),
        (
            "parallel-flat",
            "em6",
            json!({"kind":"parallel", "selected_finish_flat":true}),
        ),
        ("parallel", "bm6", json!({"kind":"parallel"})),
        ("waterline", "bm6", json!({"kind":"waterline"})),
        ("scallop", "bm6", json!({"kind":"scallop"})),
        (
            "spot-chamfer",
            "spot1",
            json!({"kind":"chamfer", "width_mm":0.25}),
        ),
        (
            "drill-chamfer",
            "drill5",
            json!({"kind":"chamfer", "width_mm":0.25}),
        ),
        (
            "drill-tip-shallow",
            "drill5",
            json!({"kind":"drilling", "depth_z_mm":-14.0, "depth_reference":"tip"}),
        ),
        (
            "drill-diameter-peck",
            "drill5",
            json!({"kind":"drilling", "depth_z_mm":-14.0, "depth_reference":"full_diameter"}),
        ),
        (
            "drill-tip-peck",
            "drill5",
            json!({"kind":"drilling", "depth_z_mm":-15.0, "depth_reference":"tip"}),
        ),
        (
            "reaming",
            "drill5",
            json!({"kind":"reaming", "depth_z_mm":-15.0}),
        ),
        (
            "boring-cycle",
            "drill5",
            json!({"kind":"boring_cycle", "depth_z_mm":-15.0}),
        ),
        (
            "tapping",
            "tap-m6",
            json!({"kind":"tapping", "pitch_mm":1.0, "diameter_mm":6.0, "tap_drill_mm":5.0, "depth_z_mm":-5.0}),
        ),
        (
            "thread-mill",
            "tm3",
            json!({"kind":"thread_mill", "pitch_mm":1.0, "diameter_mm":6.0}),
        ),
        ("unknown-kind", "em6", json!({"kind":"unknown-cut"})),
        ("nonstring-kind", "em6", json!({"kind":0})),
        (
            "unknown-kind-invalid-tool",
            "",
            json!({"kind":"unknown-cut"}),
        ),
        ("nonstring-kind-invalid-tool", "", json!({"kind":0})),
    ] {
        let tool = tools
            .iter()
            .find(|tool| id(tool) == tool_id)
            .cloned()
            .unwrap_or_else(|| json!({}));
        capture.0.push(json!({
            "case": format!("standalone/{material}/{machine}/{label}"),
            "tool": tool_id, "input": input,
            "result": outcome(cutting::calculate(material, machine, &tool, &input)),
        }));
    }
}

#[test]
fn cutting_matches_the_golden() {
    let catalog = cutting::catalog();
    let tool_library = crate::catalogs::default_library();
    let catalog_tools = tool_library["tools"].as_array().unwrap();
    let tools = Library::new(&tool_library).unwrap();
    let registry = NextRegistry::production();
    let defaults = Job::default();
    let coolant_details = json!({"source": "job"});
    let mut capture = Capture::default();
    for (material, machine_id) in MATERIALS
        .into_iter()
        .flat_map(|material| MACHINES.map(|machine| (material, machine)))
    {
        assert!(
            catalog["materials"]
                .as_array()
                .unwrap()
                .iter()
                .any(|profile| profile["name"] == material)
        );
        assert!(
            catalog["machines"]
                .as_array()
                .unwrap()
                .iter()
                .any(|profile| profile["name"] == machine_id)
        );
        standalone_cases(&mut capture, catalog_tools, material, machine_id);
    }
    for (sample, bytes) in SAMPLES {
        let part = analyse_step(bytes).unwrap();
        let outline = Planner::default()
            .outline(
                &part,
                crate::Planner::default()
                    .with_suggested_setups(&part, defaults.clone())
                    .unwrap(),
                registry,
            )
            .unwrap();
        // The planner binds default operations to normalized targets, including
        // floor-rest targets generated from the setup and tool library.
        let mut normalized = (*outline.setup_geometry).clone();
        crate::normalize_operations(&mut normalized, &mut defaults.clone(), &part, Some(&tools))
            .unwrap();
        let setups = outline.setup_geometry["setups"].as_array().unwrap();
        let normalized_setups = normalized["setups"].as_array().unwrap();
        let mut captured_defaults = BTreeSet::new();
        for (index, setup) in setups.iter().enumerate() {
            let setup_id = setup["id"].as_str().unwrap();
            let inputs = crate::cutting_setup(setup);
            let templates = setup["operations"].as_array().unwrap();
            let targets = normalized_setups
                .iter()
                .find(|setup| setup["id"] == setup_id)
                .unwrap()["operations"]
                .as_array()
                .unwrap();
            let operations: Vec<_> = outline
                .job
                .operations
                .iter()
                .filter(|op| op.setup == setup_id)
                .collect();
            for (material, machine_id) in MATERIALS
                .into_iter()
                .flat_map(|material| MACHINES.map(|machine| (material, machine)))
            {
                let machine = cutting::machine_profile(machine_id).unwrap();
                let context = CutContext {
                    tools: &tools,
                    job_material: material,
                    machine: &machine,
                    rigid_tap: true,
                    coolant: PostCoolant::Flood,
                    coolant_details: &coolant_details,
                    setup: &inputs,
                    stickout_cap: defaults.tools.max_stickout,
                    shortest_stickout: false,
                    setup_stickouts: None,
                    preferences: &defaults.prefs,
                    finish_tolerance_mm: defaults.finish_tolerance_mm,
                    roughing_full_depth: false,
                    facing_handoff: FacingHandoff::default(),
                };
                let prefix = format!("{sample}/{setup_id}/{material}/{machine_id}");
                for op in &operations {
                    let target = targets
                        .iter()
                        .find(|target| target["id"] == op.id && target["kind"] == op.kind)
                        .unwrap_or_else(|| panic!("missing template for {sample}/{}", op.id));
                    capture.job_case(format!("{prefix}/default/{}", op.id), context, op, target);
                    captured_defaults.insert(&op.id);
                }
                if index == 0 {
                    if (material, machine_id) == (MATERIALS[0], MACHINES[0]) {
                        registry_cases(&mut capture, &prefix, context, templates, catalog_tools);
                    }
                    authored_cases(&mut capture, &prefix, context);
                }
            }
        }
        assert_eq!(
            captured_defaults.len(),
            outline.job.operations.len(),
            "{sample}"
        );
    }
    capture.check();
}
