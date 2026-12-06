use serde_json::{Value, json};

use super::*;

fn listed_client_kinds() -> impl Iterator<Item = &'static str> {
    spec::specs()
        .iter()
        .filter(|strategy| strategy.listed)
        .flat_map(|strategy| strategy.client_kinds)
        .map(|client| client.id)
}

#[test]
fn every_listed_kind_maps_to_one_method_and_back() {
    for kind in listed_client_kinds() {
        let (command, method) =
            method_for_client(kind).unwrap_or_else(|| panic!("{kind} has no command and method"));
        // The method's own kind plans with the same native strategy.
        let canonical = method.kind.expect("a mapped method has a kind");
        // Drilling keeps its own planner; it is offered as the drill method.
        if kind == "drilling" {
            continue;
        }
        assert_eq!(
            spec::spec_for_client(canonical).map(|strategy| strategy.native_kind),
            spec::spec_for_client(kind).map(|strategy| strategy.native_kind),
            "{kind} resolves to {}:{} through {canonical}",
            command.as_str(),
            method.id,
        );
        let owners = commands()
            .iter()
            .flat_map(|command| command.methods)
            .filter(|candidate| candidate.kind == Some(kind))
            .count();
        assert!(owners <= 1, "{kind} is the kind of {owners} methods");
    }
    for command in commands() {
        for method in command.methods {
            let Some(kind) = method.kind else {
                assert!(!method.available());
                continue;
            };
            assert!(
                listed_client_kinds().any(|listed| listed == kind),
                "{}:{} names unlisted kind {kind}",
                command.id.as_str(),
                method.id
            );
            let (owner, found) = method_for_client(kind).unwrap();
            assert_eq!(owner, command.id);
            assert!(std::ptr::eq(found, method));
        }
    }
}

#[test]
fn aliases_resolve_through_their_canonical_kind() {
    let resolved = |kind| method_for_client(kind).map(|(command, method)| (command, method.id));
    assert_eq!(resolved("face"), Some((CommandId::FaceStock, "face")));
    assert_eq!(
        resolved("pocket_roughing"),
        Some((CommandId::ClearMaterial, "pocket"))
    );
    assert_eq!(resolved("holes"), Some((CommandId::MachineHoles, "drill")));
    assert_eq!(
        resolved("spot_drill"),
        Some((CommandId::MachineHoles, "spot"))
    );
    assert_eq!(resolved("tapping"), Some((CommandId::Thread, "tap")));
    assert_eq!(
        resolved("thread_mill"),
        Some((CommandId::Thread, "thread_mill"))
    );
    assert_eq!(resolved("deburr"), Some((CommandId::Chamfer, "chamfer")));
    assert_eq!(
        resolved("rest-rough"),
        Some((CommandId::ClearMaterial, "rest"))
    );
    assert_eq!(
        resolved("rest_pocket"),
        Some((CommandId::FinishFaces, "rest"))
    );
}

#[test]
fn planar_trace_is_recorded_but_unavailable() {
    let planar = find_method(CommandId::Trace, "planar").unwrap();
    assert!(!planar.available());
    assert_eq!(kind_for(CommandId::Trace, "planar"), Some("trace"));
    let op = Operation {
        kind: "trace".into(),
        ..Operation::default()
    };
    assert_eq!(
        derive_method(&op).map(|(_, method)| method.id),
        Some("planar")
    );
}

#[test]
fn stored_kinds_derive_the_authored_choice() {
    let derive = |kind: &str, overrides: Value| {
        let op = Operation {
            kind: kind.into(),
            overrides: overrides.as_object().cloned().unwrap_or_default(),
            ..Operation::default()
        };
        derive_method(&op).map(|(command, method)| (command.as_str(), method.id))
    };
    assert_eq!(
        derive("roughing", json!({})),
        Some(("clear_material", "rough3d"))
    );
    assert_eq!(
        derive("roughing", json!({"strategy": "adaptive"})),
        Some(("clear_material", "adaptive"))
    );
    assert_eq!(
        derive(
            "roughing",
            json!({"strategy": spec::adaptive::EXPERIMENTAL})
        ),
        Some(("clear_material", "wavefront"))
    );
    assert_eq!(derive("holes", json!({})), Some(("machine_holes", "drill")));
    assert_eq!(
        derive("holes", json!({"peck_mm": 2})),
        Some(("machine_holes", "peck"))
    );
    assert_eq!(
        derive("holes", json!({"hole_method": "bore"})),
        Some(("machine_holes", "bore"))
    );
    assert_eq!(
        derive("drilling", json!({})),
        Some(("machine_holes", "drill"))
    );
    assert_eq!(derive("tapping", json!({})), Some(("thread", "tap")));
    assert_eq!(
        derive("rest_rough", json!({})),
        Some(("clear_material", "rest"))
    );
    assert_eq!(derive("rest", json!({})), Some(("finish_faces", "rest")));
    assert_eq!(
        derive("edge_chamfer", json!({})),
        Some(("chamfer", "chamfer"))
    );
}

fn job_file(operation: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "setups": [{"id": "s1", "work_offset": "G54"}],
        "operations": [operation],
    }))
    .unwrap()
}

#[test]
fn a_missing_version_reads_as_version_one_and_writes_the_current_one() {
    let job = read_job(&job_file(
        json!({"id": "a", "setup": "s1", "kind": "holes"}),
    ))
    .unwrap();
    assert_eq!(job.schema_version, SCHEMA_VERSION);
    let op = &job.operations[0];
    assert_eq!(op.command, Some(CommandId::MachineHoles));
    assert_eq!(op.method.as_deref(), Some("drill"));
    let written = serde_json::to_value(&job).unwrap();
    assert_eq!(written["schema_version"], SCHEMA_VERSION);
    assert_eq!(written["operations"][0]["command"], "machine_holes");
    assert_eq!(written["operations"][0]["method"], "drill");
}

#[test]
fn an_unsupported_version_is_its_own_error() {
    let mut file: Value =
        serde_json::from_slice(&job_file(json!({"id": "a", "kind": "holes"}))).unwrap();
    file["schema_version"] = json!(SCHEMA_VERSION + 1);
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
fn kind_is_derived_from_command_and_method_and_a_mismatch_is_refused() {
    let job = read_job(&job_file(json!({
        "id": "a", "setup": "s1", "command": "machine_holes", "method": "peck",
    })))
    .unwrap();
    assert_eq!(job.operations[0].kind, "holes");

    let error = read_job(&job_file(json!({
        "id": "b", "setup": "s1", "kind": "facing", "command": "machine_holes", "method": "drill",
    })))
    .unwrap_err();
    assert!(matches!(error, JobFileError::Malformed(ref reason) if reason.contains("operation b")));

    let error = read_job(&job_file(json!({
        "id": "c", "setup": "s1", "kind": "holes", "command": "machine_holes",
    })))
    .unwrap_err();
    assert!(matches!(error, JobFileError::Malformed(_)));
}

#[test]
fn pinned_options_round_trip_exactly_including_zero_and_false() {
    let file = job_file(json!({
        "id": "a", "setup": "s1", "kind": "holes",
        "overrides": {"peck_mm": 0, "dwell_s": 0.0, "stepover_mm": 1.5},
    }));
    let job = read_job(&file).unwrap();
    let written = serde_json::to_vec(&job).unwrap();
    let again = read_job(&written).unwrap();
    assert_eq!(serde_json::to_vec(&again).unwrap(), written);
    assert_eq!(
        Value::Object(again.operations[0].overrides.clone()),
        json!({"peck_mm": 0, "dwell_s": 0.0, "stepover_mm": 1.5})
    );
}

#[test]
fn invalid_options_are_kept_and_named_on_their_operation() {
    // The file still reads; the saved value is kept for the planner to
    // refuse that operation alone.
    let job = read_job(&job_file(json!({
        "id": "rough", "setup": "s1", "kind": "roughing",
        "overrides": {"stepover_mm": 0},
    })))
    .unwrap();
    let op = &job.operations[0];
    assert_eq!(op.overrides["stepover_mm"], 0);
    assert_eq!(
        option_problem(op).as_deref(),
        Some("Stepover: Enter a positive number.")
    );
    let options = |value: Value| value.as_object().cloned().unwrap();
    let check = |method, value| validate_options(CommandId::ClearMaterial, method, &options(value));
    assert!(check("adaptive", json!({"stepover": 1, "stepdown": "2"})).is_ok());
    let errors = check(
        "adaptive",
        json!({"stepover": "NaN", "peck": 1, "displayOnly": 2}),
    )
    .unwrap_err();
    let mut fields: Vec<_> = errors.iter().map(|error| error.field.as_str()).collect();
    fields.sort();
    assert_eq!(fields, ["peck", "stepover"]);
    assert!(check("adaptive", json!({"strategy": 3})).is_err());
    // Selection limits are left to finish_selection's local refusals.
    assert!(
        validate_options(
            CommandId::FinishFaces,
            "parallel",
            &options(json!({"slopeMin": 60, "slopeMax": 30})),
        )
        .is_ok()
    );
}

#[test]
fn changing_method_keeps_shared_pins_and_sets_aside_unusable_picks() {
    let mut op = Operation {
        id: "a".into(),
        kind: "holes".into(),
        command: Some(CommandId::MachineHoles),
        method: Some("drill".into()),
        overrides: json!({"peck_mm": 1.0, "spindle_rpm": 3000, "tool": "T1"})
            .as_object()
            .cloned()
            .unwrap(),
        targets: Some(OperationTargets {
            faces: vec![4],
            features: vec!["hole-1".into()],
            ..OperationTargets::default()
        }),
        ..Operation::default()
    };
    let removed = change_method(&mut op, CommandId::FaceStock, "face");
    assert_eq!(removed, ["peck_mm"]);
    assert_eq!(op.kind, "facing");
    assert_eq!(op.method.as_deref(), Some("face"));
    assert!(op.overrides.contains_key("spindle_rpm"));
    assert!(op.overrides.contains_key("tool"));
    let unresolved = op.unresolved_targets.as_ref().unwrap();
    assert_eq!(unresolved.features, ["hole-1"]);
    // Nothing is widened: the kept selection holds only what was picked.
    let kept = op.targets.as_ref().unwrap();
    assert_eq!(kept.faces, [4]);
    assert!(kept.features.is_empty() && kept.filter.is_none());
}

fn fixture(name: &str) -> &'static [u8] {
    match name {
        "drill" => include_bytes!("../../tests/fixtures/authoring/drill.job.json"),
        "roughing" => include_bytes!("../../tests/fixtures/authoring/roughing.job.json"),
        _ => unreachable!(),
    }
}

#[test]
fn drill_and_roughing_fixtures_round_trip_byte_stable() {
    for name in ["drill", "roughing"] {
        let source: Value = serde_json::from_slice(fixture(name)).unwrap();
        let job = read_job(fixture(name)).unwrap_or_else(|error| panic!("{name}: {error}"));
        let written = serde_json::to_vec_pretty(&job).unwrap();
        let again = serde_json::to_vec_pretty(&read_job(&written).unwrap()).unwrap();
        assert_eq!(
            String::from_utf8(written.clone()).unwrap(),
            String::from_utf8(again).unwrap(),
            "{name} is not stable"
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
            assert_eq!(op["overrides"], authored["overrides"], "{name}");
            assert!(
                op["command"].is_string() && op["method"].is_string(),
                "{op}"
            );
            for key in ["command", "method", "kind", "enabled"] {
                if !authored[key].is_null() {
                    assert_eq!(op[key], authored[key], "{name}: {key}");
                }
            }
            for (key, picks) in authored["targets"].as_object().into_iter().flatten() {
                assert_eq!(&op["targets"][key], picks, "{name}: targets.{key}");
            }
        }
    }
}
