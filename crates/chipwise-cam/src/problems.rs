//! User-facing problem records, numerical presentation and repair patches.
use serde_json::Value;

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
