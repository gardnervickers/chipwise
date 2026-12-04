//! Rotary operations on round bar held on a rotary that carries the part.

use serde_json::{Value, json};

use crate::{Part, spec::targets};

/// Largest cutter for a wrapped floor, as a fraction of its narrowest span,
/// leaving room for the rows and the wall passes on either side.
const TOOL_FIT: f64 = 0.75;

/// The largest cutter diameter that fits a coaxial cylindrical floor face:
/// within its narrowest span, and no more than its radius, which keeps the
/// cutter's end face on the floor across its width.
pub(crate) fn floor_tool_limit(part: &Part, face: u64) -> Option<f64> {
    let record = part.analysis["faces"]
        .as_array()?
        .iter()
        .find(|record| record["id"].as_u64() == Some(face))?;
    if record["kind"] != "cylinder" {
        return None;
    }
    let radius = record["radius"].as_f64()?;
    // A cylinder cut short around its axis is recognized with its sweep;
    // otherwise it runs all the way around. Its length follows from its area.
    let sweep = part.analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| feature["family"] == "cylindrical_profiles")
        .filter(|feature| {
            feature["faces"]
                .as_array()
                .is_some_and(|faces| faces.iter().any(|id| id.as_u64() == Some(face)))
        })
        .find_map(|feature| feature["record"]["sweep"].as_f64())
        .unwrap_or(std::f64::consts::TAU);
    let length = record["area"].as_f64()? / (sweep * radius);
    Some((TOOL_FIT * length.min(sweep * radius)).min(radius))
}

/// Give a wrapped pocket's target the largest cutter that fits its floor,
/// so the tool chosen for a picked floor can cut it.
pub(crate) fn fit_wrapped_tool(kind: &str, geometry: &mut Value, part: &Part) {
    if kind != targets::WRAPPED_POCKET || !geometry["max_tool_diameter"].is_null() {
        return;
    }
    let face = geometry["floor_face"].as_u64().or_else(|| {
        match geometry["faces"].as_array().map(Vec::as_slice) {
            Some([face]) => face.as_u64(),
            _ => None,
        }
    });
    if let Some(limit) = face.and_then(|face| floor_tool_limit(part, face)) {
        geometry["max_tool_diameter"] = json!(limit);
    }
}
