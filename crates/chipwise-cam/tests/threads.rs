//! Threads from Specify's answers, on the plate (its ⌀4.2 hole is holes:12, through, 10 deep).
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

fn fixture(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../cam/fixtures")
        .join(name);
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}
fn plate(answers: Value) -> Value {
    let mut analysis = fixture("plate.analysis.json");
    analysis["resume"] = json!({"answers": answers});
    analysis
}
fn plan_of(analysis: &Value) -> Value {
    chipwise_cam::plan::plan(analysis, None, &Default::default()).unwrap()
}
fn threads(plan: &Value) -> Vec<Value> {
    plan["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| {
            s["operations"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|o| o["kind"] == "thread")
                .cloned()
        })
        .collect()
}
fn blind(analysis: &mut Value, hole: &str) {
    let feature = analysis["features"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|f| f["id"] == hole)
        .unwrap();
    feature["record"]["bottom"] = json!("flat");
}

#[test]
fn a_tapped_answer_threads_its_hole() {
    let ops = threads(&plan_of(&plate(
        json!({"hole.function:holes:12": "tapped:M5"}),
    )));
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0]["spec"], "M5");
    assert_eq!(ops[0]["major"], 5.0);
    assert_eq!(ops[0]["pitch"], 0.8);
    assert_eq!(ops[0]["start_diameter"], 4.2);
    assert_eq!(ops[0]["through"], true);
    assert_eq!(ops[0]["features"], json!(["holes:12"]));
}

#[test]
fn a_pattern_answer_threads_every_member() {
    let analysis = fixture("plate.analysis.json");
    let pattern = analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["family"] == "hole_patterns")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let plan = plan_of(&plate(
        json!({format!("hole.function:{pattern}"): "tapped:M8"}),
    ));
    let ops = threads(&plan);
    assert_eq!(ops.len(), 1);
    assert!(ops[0]["features"].as_array().unwrap().len() > 1, "{ops:?}");
}

#[test]
fn a_fine_pitch_is_read() {
    let ops = threads(&plan_of(&plate(
        json!({"hole.function:holes:12": "tapped:M5x0.5"}),
    )));
    assert_eq!(ops[0]["spec"], "M5x0.5");
    assert_eq!(ops[0]["pitch"], 0.5);
}

#[test]
fn a_blind_thread_is_as_deep_as_asked_or_specify_cores_default() {
    let top_and_bottom = |answer: &str| {
        let mut analysis = plate(json!({"hole.function:holes:12": answer}));
        blind(&mut analysis, "holes:12");
        let op = threads(&plan_of(&analysis))[0].clone();
        op["top_z"].as_f64().unwrap() - op["bottom_z"].as_f64().unwrap()
    };
    // 10 deep, less three 0.8 pitches, rounded down to 0.5.
    assert_eq!(top_and_bottom("tapped:M5"), 7.5);
    assert_eq!(top_and_bottom("tapped:M5@5.5"), 5.5);
}

#[test]
fn answers_that_cannot_be_threaded_are_warnings() {
    for (answers, expected) in [
        (
            json!({"hole.function:holes:12": "tapped:UNC1/4"}),
            "not a metric size",
        ),
        (
            json!({"hole.function:holes:12": "tapped:M5@deep"}),
            "unreadable depth",
        ),
        (
            json!({"hole.function:holes:99": "tapped:M5"}),
            "no such feature",
        ),
    ] {
        let plan = plan_of(&plate(answers));
        assert!(threads(&plan).is_empty());
        assert!(
            plan["warnings"].to_string().contains(expected),
            "{}",
            plan["warnings"]
        );
    }
    let mut analysis = plate(json!({"hole.function:holes:12": "tapped:M5@50"}));
    blind(&mut analysis, "holes:12");
    let plan = plan_of(&analysis);
    assert!(threads(&plan).is_empty());
    assert!(
        plan["warnings"]
            .to_string()
            .contains("deeper than the hole"),
        "{}",
        plan["warnings"]
    );
}

#[test]
fn a_thread_another_tool_wrote_is_a_warning() {
    let mut analysis = fixture("plate.analysis.json");
    let faces = analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "holes:12")
        .unwrap()["faces"]
        .clone();
    analysis["existing"] = json!([{"type": "internal thread", "faces": faces}]);
    let plan = plan_of(&analysis);
    assert!(threads(&plan).is_empty());
    assert!(
        plan["warnings"].to_string().contains("states no size"),
        "{}",
        plan["warnings"]
    );
}
