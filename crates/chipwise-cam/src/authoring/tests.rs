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
fn a_native_spelling_is_only_valid_on_the_setting_that_implements_it() {
    use spec::OpKind::*;
    let problem = |kind, key: &str, value| {
        let mut op = Operation::new(kind);
        op.overrides.insert(key.to_string(), json!(value));
        option_problem(&op)
    };
    assert_eq!(problem(Facing, "pattern", "one-way"), None);
    assert_eq!(problem(Roughing, "strategy", "adaptive"), None);
    for old in ["offset", "zigzag", "one-way", "raster"] {
        assert!(problem(Roughing, "strategy", old).is_some(), "{old}");
    }
    assert!(problem(Rest, "finish_strategy", "scallop").is_some());
    assert!(problem(ParallelFinish, "cut_direction", "one-way").is_some());
}

#[test]
fn continuous_roughing_round_trips_native_and_method_only_jobs() {
    use adaptive::{CONTINUOUS_KIND, KIND};

    let mut job = read_job_value(json!({
        "setups": [{"id":"s1","work_offset":"G54"}],
        "operations": [
            {"id":"default","setup":"s1","kind":"roughing"},
            {"id":"native","setup":"s1","kind":"roughing","command":"clear_material","method":CONTINUOUS_KIND},
            {"id":"authored","setup":"s1","command":"clear_material","method":CONTINUOUS_KIND}
        ],
    })).unwrap();
    let picks = OperationTargets {
        faces: vec![1],
        ..Default::default()
    };
    let added = job
        .add_operation(CONTINUOUS_KIND, "s1", picks, None, Map::new())
        .unwrap();
    job.duplicate_operation(&added).unwrap();
    stamp_job(&mut job);
    let mut job = read_job_value(json!(job)).unwrap();
    for (index, op) in job.operations.iter().enumerate() {
        let method = if index == 0 { KIND } else { CONTINUOUS_KIND };
        assert_eq!(op.kind, spec::OpKind::Roughing);
        assert_eq!(op.method.as_deref(), Some(method));
        assert_eq!(derive_method(op).unwrap().1.id, method);
        assert_eq!(option_problem(op), None);
        assert!(op.overrides.is_empty());
    }
    let op = job.operations.last_mut().unwrap();
    op.overrides.insert("stepdown_mm".into(), json!(1.5));
    op.name = adaptive::CONTINUOUS_LABEL.into();
    for method in [KIND, CONTINUOUS_KIND] {
        assert!(change_method(op, CommandId::ClearMaterial, method).is_empty());
        assert_eq!(
            op.name,
            find_method(CommandId::ClearMaterial, method).unwrap().label
        );
        assert_eq!(derive_method(op).unwrap().1.id, method);
        assert_eq!(op.overrides["stepdown_mm"], 1.5);
        assert_eq!(op.targets.as_ref().unwrap().faces, [1]);
        assert_eq!(option_problem(op), None);
    }
    change_method(op, CommandId::FaceStock, "face");
    assert_eq!(op.method.as_deref(), Some("face"));
}

#[test]
fn continuous_roughing_refuses_invalid_conflicting_and_unavailable_choices() {
    use CommandId::{ClearMaterial, FaceStock};
    use adaptive::{CONTINUOUS_KIND, KIND, RoughingPlanner};
    let registry = crate::engine::NextRegistry::production();
    let mut op = Operation::new(spec::OpKind::Roughing);
    assert!(registry.planner_for(&op).is_ok());
    assert_eq!(RoughingPlanner::parse(None), Ok(RoughingPlanner::Wavefront));
    assert_eq!(
        RoughingPlanner::parse(Some(KIND)),
        Ok(RoughingPlanner::Wavefront)
    );
    change_method(&mut op, ClearMaterial, CONTINUOUS_KIND);
    let error = registry.planner_for(&op).err().unwrap().to_string();
    assert!(error.contains(adaptive::CONTINUOUS_UNAVAILABLE), "{error}");

    // Direct in-memory jobs and file imports must both refuse mismatches.
    for (command, method) in [
        (None, Some(CONTINUOUS_KIND)),
        (Some(ClearMaterial), None),
        (Some(FaceStock), Some(CONTINUOUS_KIND)),
        (Some(ClearMaterial), Some("Continuous")),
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
    change_method(&mut op, ClearMaterial, CONTINUOUS_KIND);
    op.kind = spec::OpKind::Facing;
    assert!(option_problem(&op).is_some());
    for (command, method) in [
        (ClearMaterial, KIND),
        (ClearMaterial, CONTINUOUS_KIND),
        (FaceStock, "face"),
    ] {
        change_method(&mut op, command, method);
        op.overrides
            .insert("roughing_planner".into(), json!(CONTINUOUS_KIND));
        assert!(option_problem(&op).unwrap().contains("Unknown option"));
        assert!(validate_options(command, method, &op.overrides).is_err());
    }
}
