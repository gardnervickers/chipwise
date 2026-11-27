//! Frozen outputs from the original Python model, generated only from bundled
//! profiles and test machine fixtures. No Python process or machine config is
//! used when these Rust tests run.
use chipwise_feeds::dispatch;
use serde_json::Value;

fn difference(
    actual: &Value,
    expected: &Value,
    path: &str,
    relative: f64,
    absolute: f64,
) -> Option<String> {
    match (actual, expected) {
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            if (a - b).abs() <= absolute.max(relative * b.abs()) {
                None
            } else {
                Some(format!("{path}: actual {a:?}, expected {b:?}"))
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            if a.len() != b.len() {
                return Some(format!("{path}: array lengths {} != {}", a.len(), b.len()));
            }
            a.iter().zip(b).enumerate().find_map(|(index, (a, b))| {
                difference(a, b, &format!("{path}[{index}]"), relative, absolute)
            })
        }
        (Value::Object(a), Value::Object(b)) => {
            // Compare key membership independently of serde_json's map ordering.
            if a.len() != b.len() || a.keys().any(|key| !b.contains_key(key)) {
                return Some(format!(
                    "{path}: keys {:?} != {:?}",
                    a.keys().collect::<Vec<_>>(),
                    b.keys().collect::<Vec<_>>()
                ));
            }
            a.iter().find_map(|(key, a)| {
                difference(a, &b[key], &format!("{path}.{key}"), relative, absolute)
            })
        }
        _ if actual == expected => None,
        _ => Some(format!("{path}: actual {actual}, expected {expected}")),
    }
}

fn fixture_kinds(name: &str, kinds: &[&str]) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/rust-feeds")
        .join(format!("{name}.json"));
    let document: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let relative = document["tolerances"]["float_relative"].as_f64().unwrap();
    let absolute = document["tolerances"]["float_absolute"].as_f64().unwrap();
    let mut failures = vec![];
    for case in document["cases"].as_array().unwrap() {
        let kind = case["kind"].as_str().unwrap();
        if !kinds.is_empty() && !kinds.contains(&kind) {
            continue;
        }
        let actual = dispatch(kind, &case["input"]);
        if let Some(diff) = difference(&actual, &case["expected"], "result", relative, absolute) {
            failures.push(format!("{}: {diff}", case["id"].as_str().unwrap()));
        }
    }
    assert!(
        failures.is_empty(),
        "{} parity failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
fn fixture_file(name: &str) {
    fixture_kinds(name, &[])
}

#[test]
fn fixed_evaluation_parity() {
    fixture_file("evaluate_cut");
}
#[test]
fn path_reference_parity() {
    fixture_file("path_feed");
}
#[test]
fn ramp_ceiling_parity() {
    fixture_file("ramp_feed");
}
#[test]
fn recommendation_search_parity() {
    fixture_file("recommend_cut");
}
#[test]
fn calculator_default_policy_parity() {
    fixture_file("calculator");
}
#[test]
fn drilling_table_policy_parity() {
    fixture_kinds(
        "holemaking",
        &[
            "generic_drill_feed",
            "resolve_automatic_surface_speed",
            "deep_hole_derating",
        ],
    );
}
#[test]
fn facing_declared_limit_parity() {
    fixture_kinds("holemaking", &["resolve_facing_limits"]);
}
#[test]
fn operation_intent_parity() {
    fixture_file("operation_modes");
}
#[test]
fn specialized_holemaking_parity() {
    fixture_kinds(
        "holemaking",
        &[
            "calculate_tapping",
            "calculate_reaming",
            "calculate_thread_milling",
        ],
    );
}
