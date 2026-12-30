use serde_json::{Value, json};

use super::*;

/// A stored kind taken from the command table, not spelled here.
fn some_kind() -> &'static str {
    commands()[0].methods[0]
        .strategy()
        .unwrap()
        .native_kind
        .as_str()
}

#[test]
fn swarf_uses_automatic_clearance_and_refuses_saved_plane_heights() {
    let command = CommandId::FinishFaces;
    let kind = spec::OpKind::SwarfFinish;
    let support = spec::heights::HeightSupport::for_spec(kind.spec());
    assert!(!support.clearance);
    assert!(support.feed && support.retract);
    assert!(
        !owned_settings(command, "swarf")
            .iter()
            .any(|setting| names(setting, "clearance"))
    );
    let mut operation = Operation::new(kind);
    assert_eq!(option_problem(&operation), None);
    for pin in [
        json!({"clearance":0}),
        json!({"clearance_z_mm":12}),
        json!({"heights":{"clearance":{"from":"stockTop","offset":5}}}),
    ] {
        operation.overrides = serde_json::from_value(pin).unwrap();
        assert!(validate_options(command, "swarf", &operation.overrides).is_err());
        let refusal = option_problem(&operation).unwrap();
        assert!(
            refusal.contains("Clearance") && refusal.contains("Swarf"),
            "{refusal}"
        );
    }
}

#[test]
fn an_unsupported_version_is_its_own_error() {
    let file = json!({
        "schema_version": SCHEMA_VERSION + 1,
        "setups": [{"id": "s1", "work_offset": "G54"}],
        "operations": [{"id": "a", "setup": "s1", "kind": some_kind()}],
    });
    let error = read_job(&serde_json::to_vec(&file).unwrap()).unwrap_err();
    assert_eq!(
        error,
        JobFileError::UnsupportedVersion {
            found: u64::from(SCHEMA_VERSION + 1),
            supported: SCHEMA_VERSION
        }
    );
    assert!(error.to_string().contains("Update Chipwise"));
    // Plain deserialization refuses it too, so no unrouted load can accept it.
    assert!(serde_json::from_value::<Job>(file).is_err());
    assert!(matches!(read_job(b"{"), Err(JobFileError::Malformed(_))));
}

#[test]
fn a_method_change_parks_a_chain_side_the_new_kind_cannot_use() {
    use spec::OpKind;
    let placed = crate::GeometryChain {
        edges: vec!["edge-1".into()],
        closed: true,
        side: Some(crate::ChainSide::Outside),
        offset: 1.5,
        ..Default::default()
    };
    let plain = crate::GeometryChain {
        edges: vec!["edge-2".into()],
        closed: true,
        ..Default::default()
    };
    let targets = OperationTargets {
        chains: vec![placed.clone(), plain.clone()],
        ..Default::default()
    };
    let split =
        |kind: OpKind| split_targets(targets.clone(), Some(&kind.spec().targets), kind.as_str());
    let (kept, parked) = split(OpKind::OutsideProfile);
    assert_eq!(kept.chains, [placed.clone(), plain.clone()]);
    assert!(parked.is_none());
    let (kept, parked) = split(OpKind::Trace);
    assert_eq!(kept.chains, [plain]);
    assert_eq!(parked.unwrap().chains, [placed]);
}

#[test]
fn every_kind_in_the_table_reads_and_writes_its_command_and_method() {
    for command in commands() {
        for method in command.methods {
            let Some(kind) = kind_for(command.id, method.id) else {
                continue;
            };
            let file = json!({
                "setups": [{"id": "s1", "work_offset": "G54"}],
                "operations": [{"id": "a", "setup": "s1", "command": command.id, "method": method.id}],
            });
            let job = read_job(&serde_json::to_vec(&file).unwrap()).unwrap();
            assert_eq!(job.operations[0].kind, kind);
            let written = serde_json::to_value(&job).unwrap();
            assert_eq!(written["schema_version"], SCHEMA_VERSION);
            assert_eq!(written["operations"][0]["command"], json!(command.id));
            assert_eq!(written["operations"][0]["method"], method.id);
        }
    }
}

/// The drill and roughing job fixtures.
const FIXTURES: [&[u8]; 2] = [
    include_bytes!("../../tests/fixtures/authoring/drill.job.json"),
    include_bytes!("../../tests/fixtures/authoring/roughing.job.json"),
];

#[test]
fn drill_and_roughing_fixtures_round_trip_byte_stable() {
    for (name, fixture) in FIXTURES.into_iter().enumerate() {
        let source: Value = serde_json::from_slice(fixture).unwrap();
        let job = read_job(fixture).unwrap_or_else(|error| panic!("fixture {name}: {error}"));
        let written = serde_json::to_vec_pretty(&job).unwrap();
        let again = serde_json::to_vec_pretty(&read_job(&written).unwrap()).unwrap();
        assert_eq!(
            String::from_utf8(written.clone()).unwrap(),
            String::from_utf8(again).unwrap(),
            "fixture {name} is not stable"
        );
        let written: Value = serde_json::from_slice(&written).unwrap();
        assert_eq!(written["schema_version"], SCHEMA_VERSION);
        for (op, authored) in written["operations"]
            .as_array()
            .unwrap()
            .iter()
            .zip(source["operations"].as_array().unwrap())
        {
            // Pins, including 0, 0.0 and false, come back exactly as authored.
            assert_eq!(op["overrides"], authored["overrides"], "fixture {name}");
            assert!(
                op["command"].is_string() && op["method"].is_string(),
                "{op}"
            );
            for key in ["command", "method", "kind", "enabled"] {
                if !authored[key].is_null() {
                    assert_eq!(op[key], authored[key], "fixture {name}: {key}");
                }
            }
            for (key, picks) in authored["targets"].as_object().into_iter().flatten() {
                assert_eq!(&op["targets"][key], picks, "fixture {name}: targets.{key}");
            }
        }
    }
}

#[test]
fn withdrawn_methods_stay_readable_without_reinterpreting_the_cut() {
    use spec::OpKind::*;
    for kind in [RestRough, SteepShallowFinish, ScallopFinish, RotaryRough] {
        let file = json!({
            "setups": [{"id":"s","work_offset":"G54"}],
            "operations": [
                {"id":"old","setup":"s","kind":kind},
                {"id":"next","setup":"s","kind":ParallelFinish}
            ]
        });
        let job = read_job(&serde_json::to_vec(&file).unwrap()).unwrap();
        assert_eq!(job.operations[0].kind, kind);
        assert!(
            option_problem(&job.operations[0])
                .unwrap()
                .contains("withdrawn")
        );
        assert_eq!(option_problem(&job.operations[1]), None);
    }
}

#[test]
fn saved_and_edited_pins_obey_the_same_withdrawals_in_both_spellings() {
    use spec::OpKind::*;
    for (kind, setting, value) in [
        (EdgeChamfer, &settings::CHAMFER_ANGLE, json!(60)),
        (EdgeChamfer, &settings::CUT_DIRECTION, json!("climb")),
        (Trace, &settings::LEAD_OVERLAP, json!(0)),
        (WaterlineFinish, &settings::LEAD_OVERLAP, json!(0)),
        (Trace, &settings::CUT_DIRECTION, json!("conventional")),
        (WaterlineFinish, &settings::CUT_DIRECTION, json!("climb")),
        (Slot, &settings::STEPOVER, json!(0.4)),
        (Spot, &settings::PECK, json!(2)),
    ] {
        for key in [setting.native, setting.client] {
            let op: Operation = serde_json::from_value(json!({
                "id":"a","setup":"s","kind":kind,"overrides":{(key):value}
            }))
            .unwrap();
            let (command, method) = derive_method(&op).unwrap();
            assert!(
                validate_options(command, method.id, &op.overrides).is_err(),
                "{kind} {key}"
            );
            assert!(
                option_problem(&op).unwrap().contains("not supported"),
                "{kind} {key}"
            );
        }
    }
    let valid: Operation = serde_json::from_value(json!({
        "id":"a","setup":"s","kind":ParallelFinish,"overrides":{"stepover_mm":0.4}
    }))
    .unwrap();
    assert_eq!(option_problem(&valid), None);
}

#[test]
fn scallop_height_round_trips_and_leaves_with_an_incompatible_method() {
    let setting = &settings::SCALLOP_HEIGHT;
    for (kind, method) in [
        (spec::OpKind::ParallelFinish, "parallel"),
        (spec::OpKind::GuidedFinish, "guided"),
        (spec::OpKind::WaterlineFinish, "waterline"),
    ] {
        for key in [setting.native, setting.client] {
            let read = |value| {
                let job = read_job_value(json!({
                    "setups": [{"id": "s", "work_offset": "G54"}],
                    "operations": [{
                        "id":"finish", "setup":"s", "kind":kind, "overrides":{(key):value}
                    }]
                }))
                .unwrap();
                read_job_value(json!(job)).unwrap().operations.remove(0)
            };

            let mut op = read(json!(0.005));
            assert_eq!(op.overrides[key], 0.005);
            assert_eq!(option_problem(&op), None);
            assert!(validate_options(CommandId::FinishFaces, method, &op.overrides).is_ok());
            for invalid in [json!(0), json!(-0.005), json!("bad height")] {
                assert!(
                    option_problem(&read(invalid))
                        .unwrap()
                        .contains("Scallop height")
                );
            }
            assert!(option_problem(&read(Value::Null)).is_none());

            assert_eq!(
                change_method(&mut op, CommandId::FinishFaces, "swarf"),
                [key]
            );
            assert!(!op.overrides.contains_key(key));
            op.overrides.insert(key.into(), json!(0.005));
            assert!(option_problem(&op).unwrap().contains("Parallel finish"));
        }
    }
}

#[test]
fn a_native_spelling_is_only_valid_on_the_setting_that_implements_it() {
    use spec::OpKind::*;
    let problem = |kind, key: &str, value| {
        let mut op = Operation::new(kind);
        op.overrides.insert(key.to_string(), json!(value));
        option_problem(&op)
    };
    assert_eq!(problem(Facing, "pattern", "one-way"), None);
    for old in ["adaptive", "offset", "zigzag", "one-way", "raster"] {
        assert!(problem(Roughing, "strategy", old).is_some(), "{old}");
    }
    assert!(problem(Rest, "finish_strategy", "scallop").is_some());
    assert!(problem(ParallelFinish, "cut_direction", "one-way").is_some());
}

#[test]
fn adaptive_roughing_round_trips_native_and_method_only_jobs() {
    use adaptive::KIND;

    let mut job = read_job_value(json!({
        "setups": [{"id":"s1","work_offset":"G54"}],
        "operations": [
            {"id":"default","setup":"s1","kind":"roughing"},
            {"id":"native","setup":"s1","kind":"roughing","command":"clear_material","method":KIND},
            {"id":"authored","setup":"s1","command":"clear_material","method":KIND}
        ],
    }))
    .unwrap();
    let picks = OperationTargets {
        faces: vec![1],
        ..Default::default()
    };
    let added = job
        .add_operation(KIND, "s1", picks, None, Map::new())
        .unwrap();
    job.duplicate_operation(&added).unwrap();
    stamp_job(&mut job);
    let job = read_job_value(json!(job)).unwrap();
    for op in &job.operations {
        assert_eq!(op.kind, spec::OpKind::Roughing);
        assert_eq!(op.method.as_deref(), Some(KIND));
        assert_eq!(derive_method(op).unwrap().1.id, KIND);
        assert_eq!(option_problem(op), None);
        assert!(op.overrides.is_empty());
    }
    assert_eq!(
        job.operations
            .last()
            .unwrap()
            .targets
            .as_ref()
            .unwrap()
            .faces,
        [1]
    );
}

#[test]
fn roughing_accepts_only_the_registered_adaptive_method() {
    use CommandId::{ClearMaterial, FaceStock};
    use adaptive::KIND;
    let registry = crate::engine::NextRegistry::production();
    let mut op = Operation::new(spec::OpKind::Roughing);
    assert!(registry.planner_for(&op).is_ok());
    stamp(&mut op, None);
    assert!(registry.planner_for(&op).is_ok());
    let methods = methods_for_kind(op.kind.as_str());
    assert_eq!(methods.len(), 1);
    assert_eq!(methods[0].1.id, KIND);
    assert_eq!(methods[0].1.label, adaptive::LABEL);

    // Direct in-memory jobs and file imports must both refuse mismatches.
    for (command, method) in [
        (None, Some(KIND)),
        (Some(ClearMaterial), None),
        (Some(FaceStock), Some(KIND)),
        (Some(ClearMaterial), Some("continuous")),
        (Some(ClearMaterial), Some("rest")),
    ] {
        op.command = command;
        op.method = method.map(String::from);
        stamp(&mut op, None);
        assert!(derive_method(&op).is_none());
        assert!(option_problem(&op).is_some());
        assert!(registry.planner_for(&op).is_err());
        assert!(read_job_value(json!({"operations":[op]})).is_err());
    }
    change_method(&mut op, ClearMaterial, KIND);
    op.kind = spec::OpKind::Facing;
    assert!(option_problem(&op).is_some());
    assert!(registry.planner_for(&op).is_err());
}

#[test]
fn obsolete_planner_overrides_cannot_be_ignored_as_display_values() {
    for key in ["roughing_planner", "strategy"] {
        let mut op = Operation::new(spec::OpKind::Roughing);
        op.overrides.insert(key.into(), json!("automatic"));
        assert!(option_problem(&op).unwrap().contains("Unknown option"));
        assert!(validate_options(CommandId::ClearMaterial, adaptive::KIND, &op.overrides).is_err());
    }
}

#[test]
fn finish_link_pins_are_typed_and_belong_only_to_surface_methods() {
    let command = CommandId::FinishFaces;
    let valid = json!({"finish_start":[1,2,3],"finish_end":[3,2,1],"allow_finish_ramps":false,"finish_leads":"none"});
    for method in super::command(command).methods {
        let supports_pin = |key: &str| match method.id {
            "parallel" | "waterline" | "steep_shallow" | "scallop" => true,
            "guided" => matches!(key, "allow_finish_ramps" | "finish_leads"),
            _ => false,
        };
        let pins: Map<String, Value> = valid
            .as_object()
            .unwrap()
            .iter()
            .filter(|(key, _)| supports_pin(key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        if !pins.is_empty() {
            let saved = json!({"operations":[{"id":"a", "setup":"top", "command": command, "method": method.id, "overrides":pins}]});
            let job = read_job_value(saved).unwrap();
            let reopened = read_job(&serde_json::to_vec(&job).unwrap()).unwrap();
            let op = &reopened.operations[0];
            assert_eq!(op.overrides, pins);
            assert_eq!(pinned_problem(op), None);
        }
        for (key, value) in valid.as_object().unwrap() {
            let pin = Map::from_iter([(key.clone(), value.clone())]);
            assert_eq!(
                validate_options(command, method.id, &pin).is_ok(),
                supports_pin(key),
                "{} {key}",
                method.id
            );
        }
    }
    for pin in [
        json!({"finish_start":[0,1]}),
        json!({"finishEnd":{"point":[0,null,2]}}),
        json!({"finish_end":{"point":[0,1,2]}}),
        json!({"allowFinishRamps":"yes"}),
        json!({"finish_leads":"on"}),
    ] {
        assert!(
            validate_options(command, "parallel", pin.as_object().unwrap()).is_err(),
            "{pin}"
        );
    }
}
