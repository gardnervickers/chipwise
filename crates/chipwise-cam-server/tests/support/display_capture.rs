//! Capture the names, calculated parameters, and readouts presented by the workbench.

use std::path::Path;

use super::*;

#[path = "../../../chipwise-cam/tests/support/stable_json.rs"]
mod stable_json;

#[derive(Default)]
struct Capture(Vec<Value>);

impl Capture {
    fn operation(
        &mut self,
        case: &str,
        draft: &Draft,
        op: &Operation,
        setup: &Value,
        geometry: &Value,
    ) {
        let calculated = op.calculated.as_ref().unwrap_or(&Value::Null);
        let tool = calculated["tool"]
            .as_str()
            .and_then(|id| tool_entry(&draft.engine, id))
            .unwrap_or(&Value::Null);
        let view = operation_view(
            draft,
            &Value::Null,
            op,
            setup,
            geometry,
            &Value::Null,
            1,
            0.,
            true,
            &DiagnosticLabels::new(Some(draft), None),
            &mut Vec::new(),
        );
        self.0.push(json!({
            "case": case,
            "displayKindId": display_kind_id(&op.kind),
            "displayKind": display_kind(op, calculated),
            "operationName": operation_name(&op.kind, geometry),
            "resolvedKindName": operation_name(display_kind(op, calculated), geometry),
            "operationDisplayName": operation_display_name(Some(draft), op, geometry),
            "calculatedParams": stable_json::record(&json!(calculated_params(op, setup, geometry, calculated, tool))),
            "clientParams": stable_json::record(&json!(client_params(op.params.as_object().unwrap_or(&Map::new())))),
            "viewKind": view["kind"],
            "viewParams": stable_json::record(&view["params"]),
            "readouts": stable_json::record(&view["readouts"]),
            "planFaces": view.get("planFaces"),
        }));
    }
}

fn samples(capture: &mut Capture) {
    for (sample, bytes) in [
        (
            "bracket",
            include_bytes!("../../../../cam/samples/bracket.step").as_slice(),
        ),
        (
            "manifold",
            include_bytes!("../../../../cam/samples/manifold.step").as_slice(),
        ),
        (
            "mold",
            include_bytes!("../../../../cam/samples/mold.step").as_slice(),
        ),
    ] {
        let part = chipwise_cam::analyse_step(bytes).unwrap();
        let outline = chipwise_cam::Planner::default()
            .outline(&part, Job::default(), NextRegistry::production())
            .unwrap();
        let mut draft = Draft::new(sample, "");
        draft.engine = outline.job;
        for op in &draft.engine.operations {
            let setup = rows(&outline.plan["setups"])
                .find(|setup| setup["id"] == op.setup)
                .unwrap();
            let geometry = rows(&setup["operations"])
                .find(|geometry| geometry["id"] == op.id)
                .unwrap_or(&Value::Null);
            capture.operation(
                &format!("sample/{sample}/{}", op.id),
                &draft,
                op,
                setup,
                geometry,
            );
        }
    }
}

fn registry(capture: &mut Capture) {
    let draft = Draft::new("synthetic.step", "");
    let mut kinds = BTreeSet::from(["unknown_kind", ""]);
    let mut keys = BTreeSet::from(["unknownSetting", ""]);
    for strategy in spec::specs() {
        kinds.insert(strategy.native_kind);
        kinds.extend(strategy.native_display_aliases);
        kinds.extend(strategy.ui_kinds.iter().map(|ui| ui.kind));
        kinds.extend(strategy.client_kinds.iter().map(|client| client.id));
        keys.extend(strategy.overrides.iter().map(|(key, _)| *key));
        keys.extend(strategy.parameter_condition.iter().map(|(key, _)| *key));
        for client in strategy.client_kinds {
            keys.extend(client.overrides.iter().map(|(key, _)| *key));
        }
    }
    for kind in kinds {
        let op = Operation {
            kind: kind.into(),
            ..Default::default()
        };
        for (case, geometry) in [
            ("empty", Value::Null),
            (
                "geometry",
                json!({"kind":kind,"diameter":6.351,"floor_z":-3.125,"width":0.35,
                "bore_top_z":1.0,"bottom_z":-8.0,"top_z":2.0,"pitch":1.25,
                "spec":"M8x1.25","thread_depth_mm":7.0,"target_faces":[7]}),
            ),
        ] {
            capture.operation(
                &format!("registry/{kind}/{case}"),
                &draft,
                &op,
                &Value::Null,
                &geometry,
            );
        }
    }

    // The setting declarations include legacy and inspector-only keys outside
    // the public mapped settings iterator. Cover both spellings of every key.
    let settings = include_str!("../../../chipwise-cam/src/engine/spec/settings.rs");
    for line in settings.lines() {
        if let Some((_, definition)) = line.split_once(" = (\"") {
            let mut strings = definition.split('"');
            keys.insert(strings.next().unwrap());
            assert_eq!(strings.next(), Some(", "));
            keys.insert(strings.next().unwrap());
        }
    }
    assert!(
        fields::mapped()
            .all(|setting| keys.contains(setting.client) && keys.contains(setting.native))
    );
    for key in keys {
        capture
            .0
            .push(json!({"case":format!("unit/{key}"),"unit":unit(key)}));
    }
}

fn calculated_cases(capture: &mut Capture) {
    let draft = Draft::new("synthetic.step", "");
    let setup = json!({"stock":{"min":[0,0,-10],"max":[10,10,4]}});
    let cases = [
        ("drill", "holes", "drilling", json!({"peck_mm":0})),
        ("peck", "holes", "drilling", json!({"peck_mm":1.25})),
        (
            "peck-method-fallback",
            "holes",
            "peck",
            json!({"peck_mm":1.25}),
        ),
        ("spot", "holes", "spot", json!({})),
        ("bore", "holes", "bore", json!({})),
        (
            "bore-counterbore",
            "holes",
            "bore",
            json!({"geometryKind":"counterbore"}),
        ),
        ("tap", "holes", "tapping", json!({})),
        ("counterbore", "holes", "counterbore", json!({})),
        ("rigid-tap", "tap", "tapping", json!({})),
        (
            "thread-mill-tap",
            "tap",
            "thread_mill",
            json!({"tap_mode":"threadMill"}),
        ),
        ("thread-mill", "thread", "thread_mill", json!({})),
        ("per-tooth-precedence", "tap", "bore", json!({})),
        ("per-rev-precedence", "thread", "drilling", json!({})),
        ("facing", "facing", "facing", json!({})),
        (
            "facing-explicit-pattern",
            "facing",
            "facing",
            json!({"pattern":"zigzag", "pass_angle_deg":32.6,"linking":"one-way"}),
        ),
        ("roughing-default", "roughing", "roughing", json!({})),
        (
            "roughing-raster",
            "roughing",
            "roughing",
            json!({"effective_strategy":"raster"}),
        ),
        (
            "roughing-adaptive",
            "roughing",
            "roughing",
            json!({"effective_strategy":"adaptive"}),
        ),
        (
            "parallel",
            "parallel_finish",
            "parallel",
            json!({"surface_finish":{"stepover_mm":0.75}}),
        ),
        (
            "waterline",
            "waterline_finish",
            "waterline",
            json!({"surface_finish":{"stepover_mm":0.75}}),
        ),
        (
            "scallop",
            "scallop_finish",
            "scallop",
            json!({"surface_finish":{}}),
        ),
        ("rest", "rest", "rest", json!({})),
        ("rest-rough", "rest_rough", "rest_rough", json!({})),
        ("pencil", "pencil", "pencil", json!({})),
        (
            "outside",
            "outside_profile",
            "outside_profile",
            json!({"side":"outside"}),
        ),
        (
            "inside",
            "outside_profile",
            "outside_profile",
            json!({"side":"inside"}),
        ),
        (
            "on",
            "outside_profile",
            "outside_profile",
            json!({"side":"on"}),
        ),
        ("chamfer", "edge_chamfer", "edge_chamfer", json!({})),
    ];
    let tool = &cutting::default_library()["tools"][0]["id"];
    for (case, kind, method, extra) in cases {
        let mut calculated = json!({"operation_kind":method,"tool":tool,"spindle_rpm":3000.4,
            "feed_mm_min":500.12345,"plunge_mm_min":150.56789,"stepover_mm":0.785,"stepdown_mm":1.874,
            "radial_allowance_mm":0.125,"bottom_allowance_mm":0.25,"radial_passes":3,"spring_passes":2,
            "clearance_z_mm":7.2,"retract_z_mm":5.25,"ra_um":1.66,"radial_engagement_pct":27.28,
            "fixtureParams":{"floor_z_mm":{"value":-5.5,"source":"fixture","note":"Fixture floor"},
                "clearance_z_mm":{"value":8,"source":"job"},"retract_z_mm":{"value":6,"source":"override"}}});
        calculated
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let geometry = json!({"kind":extra["geometryKind"].as_str().unwrap_or(kind),"side":extra["side"],
            "diameter":6.356,"floor_z":-3.125,"width":0.35,"bore_top_z":1.0,"bottom_z":-8.0,"top_z":2.0,
            "pitch":1.257,"spec":"M8x1.25","designation":"M8 × 1.25","thread_depth_mm":7.0,
            "target_faces":[7,12],"slope_from_deg":12.5,"slope_to_deg":75.5});
        let mut op = Operation {
            id: case.into(),
            kind: kind.into(),
            calculated: Some(calculated),
            params: json!({"tool":{"value":"ignored"},"tap_mode":{"value":extra["tap_mode"]},
                "cut_direction":{"value":"climb","calc":"conventional","suggested":"climb","source":"override"},
                "slope_from_deg":{"value":14.5,"source":"override"},
                "tabs":{"value":{"width":2.125,"height":1.5,"positions":[[2.0,3.0]]},"source":"override"}}),
            overrides: Map::from_iter([
                ("feed_mm_min".into(), json!(510.242)),
                ("stepdown_mm".into(), json!(1.15)),
                ("stepover_mm".into(), json!(0.725)),
            ]),
            ..Default::default()
        };
        // Keep the tag absent except when it carries an explicit tap mode.
        if extra["tap_mode"].is_null() {
            op.params.as_object_mut().unwrap().remove("tap_mode");
        }
        capture.operation(
            &format!("calculated/{case}"),
            &draft,
            &op,
            &setup,
            &geometry,
        );
    }

    let mut draft = draft;
    let mut op = Operation {
        id: "rename".into(),
        kind: "facing".into(),
        ..Default::default()
    };
    draft.ops.entry(op.id.clone()).or_default().kind = Some("contour".into());
    capture.operation("draft/kind", &draft, &op, &setup, &Value::Null);
    op.name = "Saved name".into();
    capture.operation("draft/saved-name", &draft, &op, &setup, &Value::Null);
    draft.ops.get_mut(&op.id).unwrap().name = Some("Edited name".into());
    capture.operation("draft/edited-name", &draft, &op, &setup, &Value::Null);
}

#[test]
fn display_capture_matches_the_golden() {
    let mut capture = Capture::default();
    samples(&mut capture);
    registry(&mut capture);
    calculated_cases(&mut capture);
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/display_capture.json");
    stable_json::check_golden(&path, "display", &capture.0, &[]);
}
