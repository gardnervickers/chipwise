//! Shared verification finding presentation rules.
pub use crate::problems::{can_accept, record_ids, stock_region_message, stock_review};
use serde_json::Value;

/// Describe residual stock associated with an interrupted cutting path.
pub fn fixture_leftover_message(fixture: &str) -> String {
    format!("Material left around fixture '{fixture}' where cutting was trimmed.")
}

/// Count outstanding stock regions with the same unit as the problem list:
/// the places the program leaves the part unfinished. Not counted, though
/// each is still listed: a roughing level's gap (`gapReason`), which the
/// toolpaths after it are there to clear, and the round an inside corner
/// keeps from the cutter's radius (`radiusMm`), which no program can cut
/// sharp.
pub fn leftover_count<'a>(problems: impl IntoIterator<Item = &'a Value>) -> usize {
    problems
        .into_iter()
        .filter(|issue| leaves_part_unfinished(issue) && issue["accepted"] != true)
        .count()
}

/// Whether a stock-left row is a place the program leaves the part
/// unfinished, as [leftover_count] counts them.
pub fn leaves_part_unfinished(issue: &Value) -> bool {
    issue["kind"] == "left" && issue["gapReason"].is_null() && issue["radiusMm"].is_null()
}

/// A hole of the part that is meant to carry a thread: its size and where
/// it is, in the model frame.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadedHole {
    pub feature: String,
    pub faces: Vec<usize>,
    /// Such as `M5×0.8`.
    pub designation: String,
    /// The centre of the hole's opening and the unit direction into it.
    pub mouth: [f64; 3],
    pub axis: [f64; 3],
    /// The modelled hole's diameter and the thread's major diameter, in mm.
    pub diameter: f64,
    pub major: f64,
    /// Usable thread length from the opening, in mm.
    pub depth: f64,
}

/// The part's holes that are meant to be threaded, read from the part alone:
/// a thread the STEP file authors, or a hole modelled at a tap drill's
/// diameter. A hole at a thread's nominal diameter may as well be a plain
/// bore and is not one. No toolpath is consulted, so a job is judged against
/// these whatever it cuts.
pub fn threaded_holes(part: &crate::Part) -> Vec<ThreadedHole> {
    use chipwise_part_insight::{ThreadBasis, ThreadGuess, recognize_thread_diameter};
    let point = |value: &Value| serde_json::from_value::<[f64; 3]>(value.clone()).ok();
    part.analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| feature["family"] == crate::spec::targets::HOLE_FEATURE_FAMILY)
        .filter_map(|feature| {
            let id = feature["id"].as_str()?;
            let record = &feature["record"];
            let (diameter, depth) = (record["diameter"].as_f64()?, record["depth"].as_f64()?);
            if record["interrupted"] == true {
                return None;
            }
            let guess = part.analysis["recognized_threads"]
                .get(id)
                .and_then(|guess| serde_json::from_value::<ThreadGuess>(guess.clone()).ok())
                .or_else(|| {
                    recognize_thread_diameter(diameter, depth, record["bottom"] == "through")
                })?;
            // A standard pilot can itself be a nominal bore size (e.g.
            // Ø12 for M14×2). Keep it pickable but require explicit intent
            // to report a missing thread on such an ambiguous diameter.
            if guess.basis == ThreadBasis::NominalMajorDiameter
                || (guess.basis == ThreadBasis::TapDrillDiameter
                    && chipwise_part_insight::near_nominal_metric(diameter))
            {
                return None;
            }
            let axis = point(&record["axis"])?;
            let length = axis.iter().map(|value| value * value).sum::<f64>().sqrt();
            let major = guess.major_diameter_mm.filter(|major| *major > diameter)?;
            Some(ThreadedHole {
                feature: id.to_owned(),
                faces: feature["faces"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|face| usize::try_from(face.as_u64()?).ok())
                    .collect(),
                designation: guess.designation,
                mouth: point(&record["location"])?,
                axis: axis.map(|value| value / length),
                diameter,
                major,
                depth: guess.thread_depth_mm.unwrap_or(depth).min(depth),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A roughing gap and a corner's round are listed but leave nothing
    /// unfinished; material a fixture kept the cutter off does.
    #[test]
    fn only_what_the_program_leaves_unfinished_is_counted() {
        let rows = [
            json!({"kind":"left","severity":"note","gapReason":"outside_tool_reach","areaMm2":0.25}),
            json!({"kind":"left","severity":"note","radiusMm":5.0,"remainingMm":2.07}),
            json!({"kind":"left","severity":"note","fixture":"clamp-1"}),
            // A piece the holder can't reach, left uncut: no corner radius.
            json!({"kind":"left","severity":"note","wallLeftover":"Wall band 1","radiusMm":null}),
            json!({"kind":"left","severity":"note","fixture":"clamp-2","accepted":true}),
            json!({"kind":"gouge","severity":"error"}),
        ];
        assert_eq!(leftover_count(&rows), 2);
    }
}
