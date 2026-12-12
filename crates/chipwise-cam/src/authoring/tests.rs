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
