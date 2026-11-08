//! Changes someone makes on the page ride in the tool library as `overrides`, by operation id,
//! and land in the camlib job and the G-code.
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

fn fixture(path: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(path);
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}
fn plate(overrides: Value) -> Value {
    let mut library = fixture("demo/tools.json");
    library["overrides"] = overrides;
    step2cam::process(&fixture("tests/fixtures/plate.analysis.json"), &fixture("tests/fixtures/plate.mesh.json"), &library).unwrap()
}
fn setting<'a>(out: &'a Value, id: &str) -> &'a Value {
    out["programs"].as_array().unwrap().iter().flat_map(|p| p["settings"].as_array().unwrap()).find(|s| s["id"] == id).unwrap()
}

#[test]
fn every_operation_reports_what_it_was_cut_with() {
    let out = plate(json!({}));
    let rough = setting(&out, "top-2-roughing");
    assert_eq!(rough["tool"], "em12");
    for key in ["stepdown_mm", "stepover_mm", "radial_allowance_mm", "bottom_allowance_mm", "spindle_rpm", "feed_mm_min", "plunge_mm_min"] {
        assert!(rough[key].is_number(), "{key}: {rough}");
    }
    let holes = setting(&out, "top-4-holes");
    assert!(holes["peck_mm"].is_number(), "{holes}");
}

#[test]
fn numbers_set_for_an_operation_reach_its_g_code() {
    let base = plate(json!({}));
    let out = plate(json!({"top-2-roughing": {"stepdown_mm": 2.5, "feed_mm_min": 777, "spindle_rpm": 5555.4}}));
    assert!(out["post_error"].is_null(), "{}", out["post_error"]);
    let rough = setting(&out, "top-2-roughing");
    assert_eq!(rough["stepdown_mm"], 2.5);
    assert_eq!(rough["feed_mm_min"], 777.0);
    assert_eq!(rough["spindle_rpm"], 5555);
    let nc = out["programs"][0]["nc"].as_str().unwrap();
    assert!(nc.contains("F777"), "no F777");
    assert!(nc.contains("S5555"), "no S5555");
    // A shallower stepdown means more passes, so a longer program.
    assert!(nc.len() > base["programs"][0]["nc"].as_str().unwrap().len());
    // Facing kept the library's numbers.
    assert_eq!(setting(&out, "top-1-facing")["feed_mm_min"], setting(&base, "top-1-facing")["feed_mm_min"]);
}

#[test]
fn a_chosen_tool_replaces_the_librarys_pick() {
    let out = plate(json!({"top-2-roughing": {"tool": "em8"}}));
    assert!(out["post_error"].is_null(), "{}", out["post_error"]);
    assert_eq!(setting(&out, "top-2-roughing")["tool"], "em8");
    assert_eq!(setting(&out, "top-1-facing")["tool"], "em12");
}

#[test]
fn a_tool_that_cannot_cut_the_operation_blocks_the_requested_program() {
    let out = plate(json!({"top-2-roughing": {"tool": "drill6.6"}, "top-4-holes": {"tool": "nope"}}));
    assert_eq!(out["status"],"refused");
    assert_eq!(out["export"]["eligible"],false);
    assert!(out["programs"].as_array().unwrap().is_empty());
    assert!(out["post_error"].as_str().unwrap().contains("cannot cut this operation"));
}

#[test]
fn a_hole_can_be_bored_with_a_chosen_end_mill() {
    let out = plate(json!({"top-5-holes": {"tool": "em6"}}));
    assert!(out["post_error"].is_null(), "{}", out["post_error"]);
    let s = setting(&out, "top-5-holes");
    assert_eq!(s["kind"], "bore", "{s}");
    assert_eq!(s["tool"], "em6");
}

#[test]
fn an_unsupported_setting_blocks_instead_of_being_ignored() {
    let out=plate(json!({"top-4-holes":{"stepover_mm":1,"colour":3},"top-1-facing":{"feed_mm_min":-5}}));
    assert_eq!(out["status"],"refused");
    assert_eq!(out["export"]["eligible"],false);
    assert!(out["post_error"].is_string());
    assert!(out["programs"].as_array().unwrap().is_empty());
}

#[test]
fn the_roughing_side_rides_in_the_librarys_plan_options() {
    let mut library = fixture("demo/tools.json");
    library["plan"] = json!({"rough_from": "front", "margin": 5});
    let out = step2cam::process(&fixture("tests/fixtures/plate.analysis.json"), &fixture("tests/fixtures/plate.mesh.json"), &library).unwrap();
    let setups: Vec<&str> = out["plan"]["setups"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(setups[0], "front", "{setups:?}");
    let front = &out["plan"]["setups"][0];
    assert_eq!(front["zero"], "stock");
    assert!(front["operations"].as_array().unwrap().iter().any(|o| o["kind"] == "roughing"));
}
