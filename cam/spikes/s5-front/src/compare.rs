use std::{cmp::Reverse, collections::BTreeMap, error::Error, fs, path::Path};

use serde::{Deserialize, Serialize};

use crate::{after_file, eval, level_files, read_json, read_level, render, section, write_json};

#[derive(Deserialize)]
struct AfterPath {
    after_path: section::Path,
    #[serde(default)]
    pass_tags: Vec<section::PassTag>,
    #[serde(default)]
    lead_tags: Vec<section::LeadTag>,
    #[serde(default)]
    path_exceptions: Vec<section::PathException>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    orderliness: Option<eval::orderliness::Details>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    rapid_certificate_replay: Option<eval::RapidChecks>,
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
    local_refinement: bool,
    legacy_gate_misses: Vec<&'static str>,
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

pub(super) fn run(
    input: &Path,
    out: &Path,
    requested: &[usize],
    gate: bool,
) -> Result<(), Box<dyn Error>> {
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
        let mut before = eval::evaluate(&level, &level.before_path)
            .map_err(|err| format!("{}: {err}", file.display()))?;
        let (mut after, verification) = eval::evaluate_tagged_after(
            &level,
            &planned.after_path,
            &planned.finish_stretches,
            planned.finish_stretch_mm,
            &planned.pass_tags,
            &planned.lead_tags,
            &planned.path_exceptions,
        )
        .map_err(|err| format!("{}: {err}", planned_file.display()))?;
        render::render_pair(&level, &before, &after, &before_dir, &after_dir)?;
        render::render_machinist(&level, &planned.after_path, &after, out)?;
        let kernel_ms = dump.kernel_level_ms.or(dump.plan_wall_ms);
        let mut misses = legacy_gate(
            &before.metrics,
            &after.metrics,
            dump.kernel_level_ms,
            &planned,
            kernel_timing.as_ref().unwrap(),
            &verification,
        );
        if sample == "mold" && after.metrics.lifts > before.metrics.lifts {
            misses.push("Mold lifts");
        }
        levels.push(LevelComparison {
            level: index,
            top: level.top,
            depth: level.depth,
            local_refinement: level.section.local_refinement,
            legacy_gate_misses: misses,
            comparison: Comparison {
                before: TimedMetrics {
                    metrics: before.metrics,
                    orderliness: Some(std::mem::take(&mut before.orderliness)),
                    plan_wall_ms: kernel_ms,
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
                    orderliness: Some(std::mem::take(&mut after.orderliness)),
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
                    rapid_certificate_replay: Some(verification.rapid_checks),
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
        schema_version: 5,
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
    if gate {
        let failing: Vec<_> = report
            .levels
            .iter()
            .filter_map(|level| {
                let orderliness = level.comparison.after.orderliness.as_ref().unwrap();
                let failures = [
                    level.legacy_gate_misses.as_slice(),
                    orderliness.gate_misses.as_slice(),
                ]
                .concat();
                (!failures.is_empty())
                    .then(|| format!("L{} ({})", level.level, failures.join(", ")))
            })
            .collect();
        if !failing.is_empty() {
            return Err(format!("compare gates failed for {}", failing.join("; ")).into());
        }
    }
    Ok(())
}

fn legacy_gate(
    before: &eval::Metrics,
    after: &eval::Metrics,
    kernel_level_ms: Option<f64>,
    plan: &AfterPath,
    kernel_timing: &KernelTiming,
    verification: &eval::Verification,
) -> Vec<&'static str> {
    [
        (after.in_cut_reversals != 0, "reversals"),
        (after.short_passes > before.short_passes / 2, "short passes"),
        (after.est_cycle_s > before.est_cycle_s * 0.8, "cycle"),
        (
            after.reachable_residue_mm2 > before.reachable_residue_mm2 + 1e-8,
            "reachable residue",
        ),
        (
            after.enclosed_reachable_residue_mm2 > before.enclosed_reachable_residue_mm2 + 1e-8,
            "pocket residue",
        ),
        (
            after.total_residue_mm2 > before.total_residue_mm2 + 1e-8,
            "total residue",
        ),
        (
            (after.engagement_p95_deg - after.aim_deg).abs() > 5.0,
            "lateral p95",
        ),
        (
            kernel_level_ms.is_none_or(|ms| plan.plan_wall_ms > ms),
            "plan time",
        ),
        (
            kernel_timing.kernel_threads != Some(1)
                || kernel_timing.kernel_profile.as_deref() != Some("release")
                || plan.plan_threads != Some(1)
                || plan.plan_profile.as_deref() != Some("release"),
            "release, one thread",
        ),
        (!verification.passed(), "independent replay"),
    ]
    .into_iter()
    .filter_map(|(failed, name)| failed.then_some(name))
    .collect()
}

fn fraction(part: f64, whole: f64) -> f64 {
    if whole > 0.0 { part / whole } else { 0.0 }
}
