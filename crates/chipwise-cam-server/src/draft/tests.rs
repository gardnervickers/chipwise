use super::*;

fn example_part() -> Part {
    Part {
        sha256: "test-part".into(),
        bbox: Bounds {
            min: [-60., -40., 0.],
            max: [60., 40., 25.],
        },
        analysis: json!({}),
        mesh: json!({}),
    }
}

#[test]
fn stock_frame_keepout_is_converted_once_before_planning() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft
        .edit(
            "settings",
            None,
            &json!({"wcs":"G55","stock":{"top":3.}}),
            None,
            &part,
        )
        .unwrap();
    draft
        .edit(
            "fixtures",
            None,
            &json!({"items":[{
                "id":"K1","kind":"keepout","center":[11.,10.],"size":[18.,16.],"appliesTo":"all"
            }]}),
            None,
            &part,
        )
        .unwrap();
    let native = draft.prepare(&part).unwrap();
    assert_eq!(native.setups[0].work_offset, "G55");
    let fixtures = serde_json::to_value(&native.fixtures).unwrap();
    assert_eq!(fixtures[0]["min"], json!([-60., -40., -1.]));
    assert_eq!(fixtures[0]["max"], json!([-42., -24., 28.]));
}

#[test]
fn invalid_overrides_are_preserved_without_reaching_native_cutting() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft.engine.operations.push(Operation {
        id: "facing".into(),
        kind: "facing".into(),
        ..Operation::default()
    });
    draft
        .edit(
            "edit",
            Some("facing"),
            &json!({"params":{
                "feed":{"value":2500,"source":"override"},"rpm":-5
            }}),
            None,
            &part,
        )
        .unwrap();
    assert_eq!(draft.ops["facing"].params["rpm"], -5);
    let native = draft.prepare(&part).unwrap();
    assert_eq!(native.operations[0].overrides["feed_mm_min"], 2500);
    assert!(!native.operations[0].overrides.contains_key("spindle_rpm"));
    draft
        .edit(
            "edit",
            Some("facing"),
            &json!({"reset":["feed"]}),
            None,
            &part,
        )
        .unwrap();
    assert!(
        draft
            .prepare(&part)
            .unwrap()
            .operations
            .iter()
            .all(|op| !op.overrides.contains_key("feed_mm_min"))
    );
}

#[test]
fn spindle_override_round_trips_and_readiness_reflects_engine_support() {
    let part = example_part();
    let mut draft = Draft::new("bracket.step", &part.sha256);
    draft
        .edit(
            "settings",
            None,
            &json!({"machine":{"powerKw":0.8}}),
            None,
            &part,
        )
        .unwrap();
    let draft: Draft = serde_json::from_value(serde_json::to_value(draft).unwrap()).unwrap();
    assert_eq!(draft.settings["machine"]["powerKw"], 0.8);
    let projected = serde_json::to_value(draft.prepare(&part).unwrap()).unwrap();
    let blocked = draft
        .limitations_details()
        .iter()
        .any(|issue| issue.field == "machine.powerKw");
    assert_eq!(blocked, projected["machine_overrides"]["powerKw"] != 0.8);
}
