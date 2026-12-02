use std::{cmp::Reverse, collections::BTreeMap, error::Error, fs, path::Path};

use serde::{Deserialize, Serialize};

use crate::{after_file, eval, level_files, read_json, read_level, render, section, write_json};

#[derive(Deserialize)]
struct AfterPath {
    after_path: section::Path,
    plan_wall_ms: f64,
    plan_threads: Option<usize>,
    plan_profile: Option<String>,
    stage_ms: Option<BTreeMap<String, f64>>,
    #[serde(default)]
    gaps: Vec<Gap>,
    #[serde(default)]
    fallbacks: Vec<Gap>,
    #[serde(default)]
    finish_stretches: Vec<eval::FinishStretch>,
    #[serde(default)]
    finish_stretch_mm: f64,
    spiral_revolutions: Option<usize>,
    reused_entry_chords: Option<usize>,
}

#[derive(Deserialize)]
struct DumpSummary {
    sample: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Gap {
    kind: String,
    location: section::Point,
    reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    area_mm2: Option<f64>,
}

#[derive(Default, Deserialize, Serialize)]
pub(super) struct KernelTiming {
    #[serde(skip_serializing_if = "Option::is_none")]
    kernel_threads: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kernel_profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kernel_level_scope: Option<String>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "snake_case")]
enum PlanTimeScope {
    #[default]
    Operation,
    Level,
    SumOfLevels,
}

#[derive(Default, Serialize)]
struct TimedMetrics {
    #[serde(flatten)]
    metrics: eval::Metrics,
    plan_wall_ms: Option<f64>,
    plan_wall_ms_scope: PlanTimeScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    plan_threads: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plan_profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    section_wall_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kernel_level_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kernel_total_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage_ms: Option<BTreeMap<String, f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gaps: Option<Vec<Gap>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fallbacks: Option<Vec<Gap>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    finish_stretches: Option<Vec<eval::FinishStretch>>,
    finish_stretch_mm: f64,
    finish_stretch_fraction: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    spiral_revolutions: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reused_entry_chords: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    verification: Option<eval::Verification>,
}

#[derive(Serialize)]
struct Comparison {
    before: TimedMetrics,
    after: TimedMetrics,
}

#[derive(Serialize)]
struct LevelComparison {
    level: usize,
    top: f64,
    depth: f64,
    #[serde(flatten)]
    comparison: Comparison,
}

#[derive(Serialize)]
struct Report {
    schema_version: u32,
    sample: String,
    #[serde(flatten)]
    kernel_timing: KernelTiming,
    levels: Vec<LevelComparison>,
    totals: Comparison,
    image_levels: Vec<usize>,
}

pub(super) fn run(input: &Path, out: &Path, requested: &[usize]) -> Result<(), Box<dyn Error>> {
    let files = level_files(input)?;
    for &level in requested {
        if !files.iter().any(|(index, _)| *index == level) {
            return Err(format!("{}: no dump for requested level {level}", input.display()).into());
        }
    }
    let summary = input.join("summary.json");
    let sample = if summary.try_exists()? {
        read_json::<DumpSummary>(&summary)?.sample
    } else {
        None
    }
    .filter(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    .unwrap_or_else(|| "bracket".into());
    let before_dir = out.join("before");
    let after_dir = out.join("after");
    fs::create_dir_all(&before_dir)?;
    fs::create_dir_all(&after_dir)?;

    let mut before_evaluations = Vec::with_capacity(files.len());
    let mut after_evaluations = Vec::with_capacity(files.len());
    let mut levels = Vec::with_capacity(files.len());
    let mut kernel_timing = None;
    for (index, file) in files {
        let dump = read_level(index, &file)?;
        kernel_timing.get_or_insert(dump.kernel_timing);
        let level = dump.level;
        let planned_file = after_file(out, index);
        let planned: AfterPath = read_json(&planned_file)?;
        let before = eval::evaluate(&level, &level.before_path)
            .map_err(|err| format!("{}: {err}", file.display()))?;
        let (after, verification) = eval::evaluate_after(
            &level,
            &planned.after_path,
            &planned.finish_stretches,
            planned.finish_stretch_mm,
        )
        .map_err(|err| format!("{}: {err}", planned_file.display()))?;
        render::render_pair(&level, &before, &after, &before_dir, &after_dir)?;
        levels.push(LevelComparison {
            level: index,
            top: level.top,
            depth: level.depth,
            comparison: Comparison {
                before: TimedMetrics {
                    metrics: before.metrics,
                    plan_wall_ms: dump.kernel_level_ms.or(dump.plan_wall_ms),
                    plan_wall_ms_scope: if dump.kernel_level_ms.is_some() {
                        PlanTimeScope::Level
                    } else {
                        PlanTimeScope::Operation
                    },
                    section_wall_ms: dump.section_wall_ms,
                    kernel_level_ms: dump.kernel_level_ms,
                    kernel_total_ms: dump.kernel_total_ms.or(dump.plan_wall_ms),
                    ..TimedMetrics::default()
                },
                after: TimedMetrics {
                    metrics: after.metrics,
                    plan_wall_ms: Some(planned.plan_wall_ms),
                    plan_wall_ms_scope: PlanTimeScope::Level,
                    plan_threads: planned.plan_threads,
                    plan_profile: planned.plan_profile,
                    stage_ms: planned.stage_ms,
                    gaps: Some(planned.gaps),
                    fallbacks: Some(planned.fallbacks),
                    finish_stretches: Some(planned.finish_stretches),
                    finish_stretch_mm: planned.finish_stretch_mm,
                    finish_stretch_fraction: fraction(
                        planned.finish_stretch_mm,
                        after.metrics.lateral_cut_mm,
                    ),
                    spiral_revolutions: planned.spiral_revolutions,
                    reused_entry_chords: planned.reused_entry_chords,
                    verification: Some(verification),
                    ..TimedMetrics::default()
                },
            },
        });
        before_evaluations.push(before);
        after_evaluations.push(after);
        println!("Compared level {index}");
    }
    let first_third = if levels.len() >= 3 {
        levels.len().div_ceil(3)
    } else {
        0
    };
    let mut ranked: Vec<_> = levels.iter().skip(first_third).collect();
    ranked.sort_by_key(|level| {
        let before = &level.comparison.before.metrics;
        (
            Reverse(before.in_cut_reversals),
            Reverse(before.station_returns),
            level.level,
        )
    });
    let mut image_levels: Vec<_> = ranked
        .iter()
        .map(|level| level.level)
        .filter(|index| !requested.contains(index))
        .take(2)
        .collect();
    for &level in requested {
        if !image_levels.contains(&level) {
            image_levels.push(level);
        }
    }
    for &level in &image_levels {
        let name = format!("level-{level}.png");
        render::side_by_side(
            &before_dir.join(&name),
            &after_dir.join(&name),
            &out.join(format!("{sample}-level-{level}-before-after.png")),
        )?;
    }
    let kernel_total_ms = levels
        .iter()
        .find_map(|level| level.comparison.before.kernel_total_ms);
    let after = eval::totals(&after_evaluations);
    let finish_stretch_mm = levels
        .iter()
        .map(|level| level.comparison.after.finish_stretch_mm)
        .sum();
    let totals = Comparison {
        before: TimedMetrics {
            metrics: eval::totals(&before_evaluations),
            plan_wall_ms: kernel_total_ms,
            kernel_total_ms,
            ..TimedMetrics::default()
        },
        after: TimedMetrics {
            metrics: after,
            plan_wall_ms: levels
                .iter()
                .map(|level| level.comparison.after.plan_wall_ms)
                .sum(),
            plan_wall_ms_scope: PlanTimeScope::SumOfLevels,
            finish_stretch_mm,
            finish_stretch_fraction: fraction(finish_stretch_mm, after.lateral_cut_mm),
            spiral_revolutions: levels
                .iter()
                .map(|level| level.comparison.after.spiral_revolutions)
                .sum(),
            reused_entry_chords: levels
                .iter()
                .map(|level| level.comparison.after.reused_entry_chords)
                .sum(),
            ..TimedMetrics::default()
        },
    };
    let report = Report {
        schema_version: 4,
        sample,
        kernel_timing: kernel_timing.unwrap_or_default(),
        levels,
        totals,
        image_levels,
    };
    write_json(&out.join("metrics.json"), &report)?;
    println!(
        "Wrote {} level comparisons to {}",
        report.levels.len(),
        out.display()
    );
    Ok(())
}

fn fraction(part: f64, whole: f64) -> f64 {
    if whole > 0.0 { part / whole } else { 0.0 }
}
