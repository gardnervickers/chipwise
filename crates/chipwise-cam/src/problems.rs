//! User-facing problem records, numerical presentation and repair patches.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn display_mm(value: f64) -> f64 {
    (value * 1000.).round() / 1000. + 0.
}

/// The shared identity of the confirmed stock being reviewed in one setup.
pub fn stock_review(problem: &Value) -> Option<&str> {
    if problem["kind"] == "left" && problem["blocksPost"] == true {
        problem["stockReview"].as_str()
    } else {
        None
    }
}

/// Describe the bounds of a verified residual stock region in work coordinates.
pub fn stock_region_message(
    description: &str,
    feature: Option<&str>,
    [x, y, z]: [f64; 3],
    [width, length, _]: [f64; 3],
    depth: f64,
) -> String {
    let description = description.trim_end_matches('.');
    let location = feature.map_or_else(
        || "Region centred".into(),
        |name| format!("Region near {name} centred"),
    );
    let [x, y, z, width, length, depth] = [x, y, z, width, length, depth].map(display_mm);
    format!(
        "{description}. {location} at X {x}, Y {y}, Z {z} mm, about {width} by {length} mm with up to {depth} mm of confirmed excess."
    )
}

/// Notes and confirmed leftover warnings can be acknowledged by the operator.
pub fn can_accept(problem: &Value) -> bool {
    problem["severity"] == "note"
        || problem["severity"] == "warning"
            && problem["kind"] == "left"
            && (problem["blocksPost"] != true || stock_review(problem).is_some())
}

pub(crate) fn acceptance_key(problem: &Value, id: &str) -> String {
    stock_review(problem).map_or_else(|| id.to_owned(), |review| format!("stock:{review}"))
}

pub fn record_ids(setup: &str, problems: &mut [Value], accepted: &[String]) {
    for issue in problems {
        let mut hash = Sha256::new();
        hash.update(setup.as_bytes());
        hash.update(issue.to_string().as_bytes());
        let digest = format!("{:x}", hash.finalize());
        issue["setup"] = json!(setup);
        issue["id"] = json!(digest);
        issue["accepted"] =
            json!(can_accept(issue) && accepted.contains(&acceptance_key(issue, &digest)));
    }
}
