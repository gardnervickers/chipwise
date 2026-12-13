//! Shared verification finding presentation rules.
pub use crate::problems::{stock_region_message, stock_review};
use serde_json::Value;

/// A cycle's canonical motion intent, shared by stock reports and playback.
pub fn cycle_phase(kind: chipwise_toolpath::MoveKind) -> Option<chipwise_finding::CyclePhase> {
    use chipwise_finding::CyclePhase;
    use chipwise_toolpath::MoveKind;
    Some(match kind {
        MoveKind::Rapid => CyclePhase::Rapid,
        MoveKind::Link => CyclePhase::Link,
        MoveKind::Plunge => CyclePhase::Plunge,
        MoveKind::Retract => CyclePhase::Retract,
        _ => return None,
    })
}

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
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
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
/// those the plan threads whether or not they are picked. A Specify answer,
/// a thread the STEP file authors or a sample's known tap drill makes one.
/// A hole that only has a tap drill's diameter is a thread candidate to
/// pick, and may as well be plain: it is not one. No toolpath is consulted,
/// so a job is judged against these whatever it cuts.
pub fn threaded_holes(part: &crate::Part) -> Vec<ThreadedHole> {
    let threads = crate::plan::threads(&part.analysis, &mut Vec::new());
    hole_features(part)
        .filter_map(|feature| {
            let thread = threads
                .get(feature["id"].as_str()?)
                .filter(|thread| !thread.optional)?;
            let record = &feature["record"];
            let depth = thread.full_depth.filter(|depth| *depth > 0.).or_else(|| {
                chipwise_part_insight::inferred_thread_depth(
                    record["depth"].as_f64()?,
                    thread.pitch,
                    record["bottom"] == "through",
                )
            });
            threaded_hole(feature, &thread.designation, thread.major, depth)
        })
        .collect()
}

/// The holes the job's own thread and tap toolpaths were picked to thread,
/// with the sizes `plan` resolved for them. A pick is intent even on a hole
/// the part leaves optional; a suggested toolpath, or a copy of one, is
/// not. A toolpath resolved to several regions threads each to that
/// region's own size. Toolpaths switched off, refused or refused regions add
/// nothing.
pub fn picked_threaded_holes(
    part: &crate::Part,
    job: &crate::Job,
    plan: &Value,
) -> Vec<ThreadedHole> {
    use crate::{OperationTargets, operation_targets::WORKBENCH_TARGETS, spec::OpKind};
    let picks = |targets: &OperationTargets| {
        !targets.features.is_empty()
            || !targets.faces.is_empty()
            || targets.has_geometry_references()
    };
    let picked = |op: &crate::Operation| {
        op.targets.as_ref().is_some_and(picks)
            || op
                .overrides
                .get(WORKBENCH_TARGETS)
                .and_then(|targets| {
                    serde_json::from_value::<OperationTargets>(targets["selection"].clone()).ok()
                })
                .is_some_and(|targets| picks(&targets))
    };
    let resolved: Vec<&Value> = plan["setups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|setup| setup["operations"].as_array().into_iter().flatten())
        .collect();
    let features: Vec<&Value> = hole_features(part).collect();
    job.operations
        .iter()
        .filter(|op| op.enabled && matches!(op.kind, OpKind::Thread | OpKind::Tap) && picked(op))
        .filter_map(|op| {
            resolved
                .iter()
                .copied()
                .find(|geometry| geometry["id"] == op.id.as_str())
        })
        .flat_map(|geometry| {
            geometry["regions"]
                .as_array()
                .map_or(std::slice::from_ref(geometry), Vec::as_slice)
        })
        .filter(|region| !region["refusal"].is_string())
        .flat_map(|region| {
            let designation = region["designation"].as_str();
            let major = region["major"].as_f64();
            let depth = region["thread_depth_mm"].as_f64();
            region["features"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| {
                    let feature = features.iter().find(|feature| feature["id"] == *id)?;
                    threaded_hole(feature, designation?, major?, depth)
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn hole_features(part: &crate::Part) -> impl Iterator<Item = &Value> {
    part.analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| feature["family"] == crate::spec::targets::HOLE_FEATURE_FAMILY)
}

/// A hole feature threaded to `major` for `depth`, or its whole length when
/// that is unknown. None for an interrupted hole, or one already at the
/// major diameter, where the stock around it shows no thread.
fn threaded_hole(
    feature: &Value,
    designation: &str,
    major: f64,
    depth: Option<f64>,
) -> Option<ThreadedHole> {
    let point = |value: &Value| serde_json::from_value::<[f64; 3]>(value.clone()).ok();
    let record = &feature["record"];
    let (diameter, length) = (record["diameter"].as_f64()?, record["depth"].as_f64()?);
    if record["interrupted"] == true || major <= diameter {
        return None;
    }
    let axis = point(&record["axis"])?;
    let norm = axis.iter().map(|value| value * value).sum::<f64>().sqrt();
    Some(ThreadedHole {
        feature: feature["id"].as_str()?.to_owned(),
        faces: feature["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|face| usize::try_from(face.as_u64()?).ok())
            .collect(),
        designation: designation.to_owned(),
        mouth: point(&record["location"])?,
        axis: axis.map(|value| value / norm),
        diameter,
        major,
        depth: depth.unwrap_or(length).min(length),
    })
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

    const HOLES: &[u8] = include_bytes!("../../../cam/fixtures/coupons/holes.step");

    /// The coupon's plain hole of this diameter.
    fn id_of(part: &crate::Part, diameter: f64) -> String {
        part.analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                f["family"] == "holes"
                    && f["record"]["diameter"] == diameter
                    && !f["record"]["cbore"].is_object()
            })
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// A tap drill's diameter alone, coarse or fine, is a thread candidate
    /// to pick, not a thread the part asks for. A sample's known tap drill,
    /// a Specify answer and a thread the STEP names do ask for one, on any
    /// hole the thread fits.
    #[test]
    fn only_explicit_intent_means_a_hole_is_threaded() {
        let thread = |part: &crate::Part, id: &str| {
            threaded_holes(part)
                .into_iter()
                .find(|hole| hole.feature == id)
                .map(|hole| (hole.designation, hole.depth))
        };
        let mut part = crate::analyse_step(HOLES).unwrap();
        // The Ø4.2 × 8 blind hole, M5×0.8's tap drill, and a Ø5 through
        // hole, M5's nominal diameter.
        let (blind, through) = (id_of(&part, 4.2), id_of(&part, 5.));
        assert_eq!(thread(&part, &blind), None);
        assert_eq!(thread(&part, &through), None);

        let binding = part.analysis["binding"]["source_sha256"].take();
        part.analysis["binding"]["source_sha256"] =
            json!("118a654a7f4e7d6e785a3ad91130f636d32a9db59b8e359142c476f12139bbaf");
        let sample = thread(&part, &blind).expect("a sample's M5 tap drill");
        assert_eq!(sample.0, "M5×0.8");
        part.analysis["binding"]["source_sha256"] = binding;

        // Ø3.5 and Ø4.5, the fine M4×0.5 and M5×0.5 tap drills, are also
        // common plain hole sizes.
        for diameter in [3.5, 4.5] {
            for feature in part.analysis["features"].as_array_mut().unwrap() {
                if feature["id"] == blind.as_str() {
                    feature["record"]["diameter"] = json!(diameter);
                }
            }
            part.analysis["recognized_threads"][blind.as_str()] = json!(null);
            assert_eq!(thread(&part, &blind), None, "Ø{diameter}");
        }

        // Specify answers, on that Ø4.5 hole and on the Ø5 through hole that
        // was no candidate at all.
        let answers = &mut part.analysis["resume"]["answers"];
        answers[format!("hole.function:{blind}").as_str()] = json!("tapped:M5x0.5@3");
        answers[format!("hole.function:{through}").as_str()] = json!("tapped:M6");
        assert_eq!(thread(&part, &blind), Some(("M5×0.5".to_owned(), 3.)));
        assert_eq!(thread(&part, &through).unwrap().0, "M6");

        // The Ø4.2 hole's wall named as a cosmetic thread, as CAD exports one.
        let named = String::from_utf8(HOLES.to_vec()).unwrap().replace(
            "#579 = ADVANCED_FACE('',",
            "#579 = ADVANCED_FACE('THREAD: M5x0.8 @ 5',",
        );
        assert_ne!(named.as_bytes(), HOLES);
        let part = crate::analyse_step(named.as_bytes()).unwrap();
        assert_eq!(thread(&part, &blind), Some(("M5×0.8".to_owned(), 5.)));
    }

    /// A thread or tap toolpath picked onto a hole the part leaves optional
    /// means that hole is threaded, at the size its plan resolved, whether
    /// as one geometry or per region. A suggested one does not until it is
    /// picked; nor does one switched off, refused, or of another kind, nor a
    /// refused region.
    #[test]
    fn a_picked_thread_toolpath_means_its_holes_are_threaded() {
        use crate::{Operation, OperationTargets, spec::OpKind};
        let part = crate::analyse_step(HOLES).unwrap();
        let (blind, through) = (id_of(&part, 4.2), id_of(&part, 5.));
        assert!(threaded_holes(&part).is_empty());
        let op = |id: &str, kind: OpKind, pick: Option<&String>, enabled: bool| Operation {
            id: id.into(),
            enabled,
            targets: pick.map(|feature| OperationTargets {
                features: vec![feature.clone()],
                ..Default::default()
            }),
            ..Operation::new(kind)
        };
        let mut job = crate::Job {
            operations: vec![
                op("picked", OpKind::Thread, Some(&blind), true),
                op("suggested", OpKind::Tap, None, true),
                op("off", OpKind::Tap, Some(&through), false),
                op("refused", OpKind::Tap, Some(&through), true),
                op("drill", OpKind::Drilling, Some(&through), true),
            ],
            ..Default::default()
        };
        // Sizes unlike the part's own M5×0.8 guess, so they can only have
        // come from the plan.
        let resolved = |id: &str, feature: &str, designation: &str, major: f64, depth: f64| {
            json!({"id": id, "features": [feature], "designation": designation,
                "major": major, "thread_depth_mm": depth})
        };
        let mut refused = resolved("refused", &through, "M6", 6., 3.);
        refused["refusal"] = json!("No holes picked.");
        let plan = json!({"setups": [{"operations": [
            {"id": "picked",
                "regions": [resolved("", &blind, "M5×0.5", 5., 6.), refused.clone()]},
            resolved("suggested", &through, "M6", 6., 3.),
            resolved("off", &through, "M6", 6., 3.),
            refused,
            resolved("drill", &through, "M6", 6., 3.),
        ]}]});
        let picked = |job: &crate::Job| {
            picked_threaded_holes(&part, job, &plan)
                .into_iter()
                .map(|hole| (hole.feature, hole.designation, hole.major, hole.depth))
                .collect::<Vec<_>>()
        };
        assert_eq!(picked(&job), [(blind.clone(), "M5×0.5".to_owned(), 5., 6.)]);

        // The suggestion picked in the workbench, onto the Ø5 through hole.
        job.operations[1].set_targets(OperationTargets {
            features: vec![through.clone()],
            ..Default::default()
        });
        assert_eq!(
            picked(&job),
            [
                (blind, "M5×0.5".to_owned(), 5., 6.),
                (through, "M6".to_owned(), 6., 3.)
            ]
        );
    }
}
