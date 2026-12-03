//! Read back the S5 prototype paths with the independent evaluator.

use std::{env, error::Error, path::PathBuf};

use serde::{Deserialize, Serialize};

use super::{EPS, Evaluation, FinishStretch, evaluate, evaluate_tagged_after};
use crate::{
    read_json, read_level,
    section::{LeadTag, PassFamily, PassTag, Path, PathException, Point},
    write_json,
};

#[derive(Deserialize)]
struct EmittedPath {
    after_path: Path,
    pass_tags: Vec<PassTag>,
    lead_tags: Vec<LeadTag>,
    path_exceptions: Vec<PathException>,
    finish_stretches: Vec<FinishStretch>,
    finish_stretch_mm: f64,
}

#[derive(Default)]
struct ChordLength {
    total: f64,
    below_half: f64,
    zero_engagement: f64,
}

#[derive(Serialize)]
struct AirPass {
    first_chord: usize,
    last_chord: usize,
    family: PassFamily,
    cut_mm: f64,
    below_half_aim_mm: f64,
    below_half_aim_fraction: f64,
    zero_engagement_mm: f64,
    zero_engagement_fraction: f64,
}

fn air_passes(evaluation: &Evaluation, emitted: &EmittedPath) -> Vec<AirPass> {
    let mut lengths = Vec::new();
    lengths.resize_with(emitted.after_path.len(), ChordLength::default);
    let half_aim = 0.5 * evaluation.metrics.aim_deg;
    for stroke in &evaluation.strokes {
        if !stroke.kind.is_cut_pass() {
            continue;
        }
        if let Some(engagement) = stroke.engagement_deg {
            let length = (stroke.to[0] - stroke.from[0]).hypot(stroke.to[1] - stroke.from[1]);
            let chord = &mut lengths[stroke.chord_index];
            chord.total += length;
            if engagement < half_aim {
                chord.below_half += length;
            }
            if engagement == 0.0 {
                chord.zero_engagement += length;
            }
        }
    }
    let mut ranges = emitted.pass_tags.clone();
    ranges.sort_by_key(|tag| tag.first_chord);
    let mut tagged = vec![false; lengths.len()];
    for tag in &ranges {
        for yes in &mut tagged[tag.first_chord..=tag.last_chord] {
            assert!(!*yes, "overlapping emitted pass tags");
            *yes = true;
        }
    }
    // Retain untagged cuts as runs so the table accounts for all scored cuts.
    let mut i = 1;
    while i < lengths.len() {
        if tagged[i] || !emitted.after_path[i].kind.is_cut_pass() {
            i += 1;
            continue;
        }
        let start = i;
        while i < lengths.len() && !tagged[i] && emitted.after_path[i].kind.is_cut_pass() {
            i += 1;
        }
        ranges.push(PassTag {
            first_chord: start,
            last_chord: i - 1,
            family: PassFamily::Unclassified,
        });
    }
    ranges.sort_by_key(|tag| tag.first_chord);
    ranges
        .into_iter()
        .filter_map(|tag| {
            let pass = &lengths[tag.first_chord..=tag.last_chord];
            let cut_mm: f64 = pass.iter().map(|chord| chord.total).sum();
            let below_half_aim_mm: f64 = pass.iter().map(|chord| chord.below_half).sum();
            let zero_engagement_mm: f64 = pass.iter().map(|chord| chord.zero_engagement).sum();
            (cut_mm > EPS).then_some(AirPass {
                first_chord: tag.first_chord,
                last_chord: tag.last_chord,
                family: tag.family,
                cut_mm,
                below_half_aim_mm,
                below_half_aim_fraction: below_half_aim_mm / cut_mm,
                zero_engagement_mm,
                zero_engagement_fraction: zero_engagement_mm / cut_mm,
            })
        })
        .collect()
}

#[derive(Serialize)]
struct Funnel {
    side: &'static str,
    window_mm: [Point; 2],
    kernel_reachable_mm2: f64,
    candidate_reachable_mm2: f64,
}

fn funnel_residue(before: &Evaluation, after: &Evaluation) -> [Funnel; 2] {
    // A fixed measurement window on the boss side of the west block wall.
    // Its west edge is the boss's east pole minus one cutter radius. Its
    // south and north edges are the ends of the block's straight west wall.
    let west = 38.370_414_724_127_06;
    let east = 56.669_535_817_877_06;
    let south = 2.000_156_250_000_003;
    let north = 81.999_843_75;
    let neck = 42.075_439_453_125;
    let clip = |evaluation: &Evaluation, [lo, hi]: [Point; 2]| {
        evaluation
            .reachable_residue_spans
            .iter()
            .map(|corners| {
                // The frozen stock is rectangular with a world-aligned
                // datum, so these footprints are axis-aligned rectangles.
                (0..2)
                    .map(|axis| {
                        let min = corners
                            .iter()
                            .map(|p| p[axis])
                            .fold(f64::INFINITY, f64::min);
                        let max = corners
                            .iter()
                            .map(|p| p[axis])
                            .fold(f64::NEG_INFINITY, f64::max);
                        (max.min(hi[axis]) - min.max(lo[axis])).max(0.0)
                    })
                    .product::<f64>()
            })
            .sum()
    };
    [("south", south, neck), ("north", neck, north)].map(|(side, low_y, high_y)| {
        let window_mm = [[west, low_y], [east, high_y]];
        Funnel {
            side,
            window_mm,
            kernel_reachable_mm2: clip(before, window_mm),
            candidate_reachable_mm2: clip(after, window_mm),
        }
    })
}

#[derive(Serialize)]
struct Evidence {
    level: usize,
    aim_deg: f64,
    air_passes: Vec<AirPass>,
    funnels: Option<[Funnel; 2]>,
}

#[test]
#[ignore = "requires the section dumps and emitted prototype paths"]
fn run14c_prototype_evidence() -> Result<(), Box<dyn Error>> {
    let dumps = PathBuf::from(env::var_os("S5_DUMP_ROOT").ok_or("set S5_DUMP_ROOT")?);
    let outputs = PathBuf::from(env::var_os("S5_RUN14C_DIR").ok_or("set S5_RUN14C_DIR")?);
    for (sample, index) in [("mold", 11), ("manifold", 5)] {
        let dump = read_level(
            index,
            &dumps.join(sample).join(format!("level-{index}.json")),
        )?;
        let output = outputs.join(sample);
        let emitted: EmittedPath = read_json(&output.join(format!("level-{index}-after.json")))?;
        let level = dump.level;
        let (after, _) = evaluate_tagged_after(
            &level,
            &emitted.after_path,
            &emitted.finish_stretches,
            emitted.finish_stretch_mm,
            &emitted.pass_tags,
            &emitted.lead_tags,
            &emitted.path_exceptions,
        )?;
        let funnels = if sample == "mold" {
            Some(funnel_residue(
                &evaluate(&level, &level.before_path)?,
                &after,
            ))
        } else {
            None
        };
        write_json(
            &output.join("prototype-evidence.json"),
            &Evidence {
                level: index,
                aim_deg: after.metrics.aim_deg,
                air_passes: air_passes(&after, &emitted),
                funnels,
            },
        )?;
    }
    Ok(())
}
