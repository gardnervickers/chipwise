use std::{cmp::Reverse, collections::BTreeMap, env, error::Error, fs, path::Path};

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
    link_checks: Option<LinkChecks>,
}

#[derive(Deserialize)]
struct LinkChecks {
    uncertified_chords: Vec<usize>,
    #[serde(default)]
    omitted_cut_chords: usize,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
struct Cycle {
    cutting_s: f64,
    fed_links_s: f64,
    rapid_s: f64,
    entry_s: f64,
    other_s: f64,
}

impl Cycle {
    fn total(self) -> f64 {
        self.cutting_s + self.fed_links_s + self.rapid_s + self.entry_s + self.other_s
    }
}

#[derive(Clone, Copy, Deserialize)]
struct PostedLevel {
    level: usize,
    cycle_split: Cycle,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
struct PostedContact {
    wrong_direction_mm: f64,
    engaged_link_mm: f64,
    wrong_direction_moves: usize,
    engaged_link_moves: usize,
}

#[derive(Deserialize)]
struct ContactAtLevel {
    level: usize,
    #[serde(flatten)]
    contact: PostedContact,
}

#[derive(Deserialize)]
struct PostedComparison {
    cycle_split: Cycle,
    baseline_cycle_split: Cycle,
    cutting_quality: PostedContact,
    baseline_cutting_quality: PostedContact,
    levels: Vec<PostedLevel>,
    baseline_levels: Vec<PostedLevel>,
    chord_contacts: Vec<ContactAtLevel>,
}

impl PostedComparison {
    fn at_level(&self, level: usize) -> Option<(Cycle, Cycle, PostedContact)> {
        let before = self
            .baseline_levels
            .get(level)
            .filter(|row| row.level == level)?;
        let after = self.levels.get(level).filter(|row| row.level == level)?;
        let mut contact = PostedContact::default();
        for row in self.chord_contacts.iter().filter(|row| row.level == level) {
            contact.wrong_direction_mm += row.contact.wrong_direction_mm;
            contact.engaged_link_mm += row.contact.engaged_link_mm;
            contact.wrong_direction_moves += row.contact.wrong_direction_moves;
            contact.engaged_link_moves += row.contact.engaged_link_moves;
        }
        Some((before.cycle_split, after.cycle_split, contact))
    }
}

#[derive(Serialize)]
struct PostedMetrics {
    cycle: Cycle,
    total_s: f64,
    estimate_delta_s: f64,
    entry_estimate_delta_s: f64,
    contact: PostedContact,
}

impl PostedMetrics {
    fn new(cycle: Cycle, metrics: &eval::Metrics, contact: PostedContact) -> Self {
        Self {
            cycle,
            total_s: cycle.total(),
            estimate_delta_s: metrics.est_cycle_s - cycle.total(),
            entry_estimate_delta_s: metrics.est_entry_s - cycle.entry_s,
            contact,
        }
    }
}

#[derive(Deserialize)]
struct DumpSummary {
    sample: Option<String>,
    radial_allowance_mm: Option<f64>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    sliver_gate: Option<eval::slivers::Report>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wall_skin: Option<eval::wall_skin::Report>,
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
    evaluation_gap: Option<eval::EvaluationGap>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rapid_certificate_replay: Option<eval::RapidChecks>,
    #[serde(skip_serializing_if = "Option::is_none")]
    posted: Option<PostedMetrics>,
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
    legacy_gates_not_applicable: Vec<&'static str>,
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
    residue_data: bool,
) -> Result<(), Box<dyn Error>> {
    let files = level_files(input)?;
    let sliver_gate = env::var_os("S5_SLIVER_GATES").is_some_and(|value| value == "1");
    let replay_path = out.join("after-camcheck.json");
    let posted = replay_path
        .try_exists()?
        .then(|| read_json::<PostedComparison>(&replay_path))
        .transpose()?;
    for &level in requested {
        if !files.iter().any(|(index, _)| *index == level) {
            return Err(format!("{}: no dump for requested level {level}", input.display()).into());
        }
    }
    let summary_path = input.join("summary.json");
    let summary = summary_path
        .try_exists()?
        .then(|| read_json::<DumpSummary>(&summary_path))
        .transpose()?;
    let gates = sliver_gate.then(|| eval::ResidueGates {
        stock_to_leave_mm: summary
            .as_ref()
            .and_then(|summary| summary.radial_allowance_mm)
            .filter(|allowance| allowance.is_finite() && *allowance >= 0.0),
    });
    let sample = summary
        .and_then(|summary| summary.sample)
        .filter(|name| {
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        .unwrap_or_else(|| "bracket".into());
    let before_dir = out.join("before");
    let after_dir = out.join("after");
    fs::create_dir_all(&before_dir)?;
    fs::create_dir_all(&after_dir)?;
    let residue_dir = out.join("residue-data");
    if residue_data {
        fs::create_dir_all(&residue_dir)?;
    }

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
        let (mut before, before_gap) =
            match eval::evaluate_with_residue_gates(&level, &level.before_path, gates) {
                Ok(evaluation) => (evaluation, None),
                Err(reason) => (
                    Default::default(),
                    Some(eval::EvaluationGap::new(&level, reason)),
                ),
            };
        let (mut after, verification, after_gap) =
            match eval::evaluate_tagged_after_with_residue_gates(
                &level,
                &planned.after_path,
                &planned.finish_stretches,
                planned.finish_stretch_mm,
                &planned.pass_tags,
                &planned.lead_tags,
                &planned.path_exceptions,
                gates,
            ) {
                Ok((evaluation, verification)) => (evaluation, Some(verification), None),
                Err(reason) => (
                    Default::default(),
                    None,
                    Some(eval::EvaluationGap::new(&level, reason)),
                ),
            };
        let kernel_ms = dump.kernel_level_ms.or(dump.plan_wall_ms);
        if residue_data {
            let receipt = match (&before_gap, &after_gap) {
                (None, None) => eval::residue::receipt(&level, &before, &after)
                    .unwrap_or_else(|reason| serde_json::json!({ "gap": reason })),
                _ => serde_json::json!({ "kernel_gap": before_gap, "patched_gap": after_gap }),
            };
            write_json(&residue_dir.join(format!("level-{index}.json")), &receipt)?;
        }
        let posted_level = posted.as_ref().and_then(|replay| replay.at_level(index));
        let empty_scope =
            level.section.centre_domain_polylines.is_empty() && level.before_path.is_empty();
        let misses = if before_gap.is_none()
            && let Some(verification) = &verification
        {
            render::render_pair(&level, &before, &after, &before_dir, &after_dir)?;
            render::render_machinist(&level, &planned.after_path, &after, out)?;
            legacy_gate(
                &before.metrics,
                &after.metrics,
                dump.kernel_level_ms,
                &planned,
                kernel_timing.as_ref().unwrap(),
                verification,
                posted_level,
                empty_scope,
            )
        } else {
            vec!["evaluation gap"]
        };
        levels.push(LevelComparison {
            level: index,
            top: level.top,
            depth: level.depth,
            local_refinement: level.section.local_refinement,
            legacy_gate_misses: misses,
            legacy_gates_not_applicable: if empty_scope {
                vec!["lateral p95", "plan time"]
            } else {
                Vec::new()
            },
            comparison: Comparison {
                before: TimedMetrics {
                    posted: posted_level.map(|(cycle, _, _)| {
                        PostedMetrics::new(cycle, &before.metrics, PostedContact::default())
                    }),
                    metrics: before.metrics,
                    evaluation_gap: before_gap,
                    orderliness: Some(std::mem::take(&mut before.orderliness)),
                    sliver_gate: before.sliver_gate.take(),
                    wall_skin: before.wall_skin.take(),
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
                    posted: posted_level.map(|(_, cycle, contact)| {
                        PostedMetrics::new(cycle, &after.metrics, contact)
                    }),
                    metrics: after.metrics,
                    orderliness: Some(std::mem::take(&mut after.orderliness)),
                    sliver_gate: after.sliver_gate.take(),
                    wall_skin: after.wall_skin.take(),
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
                    rapid_certificate_replay: verification.as_ref().map(|v| v.rapid_checks),
                    verification,
                    evaluation_gap: after_gap,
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
    let has_images = |level: &LevelComparison| {
        level.comparison.before.evaluation_gap.is_none()
            && level.comparison.after.evaluation_gap.is_none()
    };
    let mut ranked: Vec<_> = levels
        .iter()
        .skip(first_third)
        .filter(|level| has_images(level))
        .collect();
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
        if !image_levels.contains(&level)
            && levels
                .iter()
                .any(|row| row.level == level && has_images(row))
        {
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
    let before = eval::totals(&before_evaluations);
    let totals = Comparison {
        before: TimedMetrics {
            posted: posted.as_ref().map(|replay| {
                PostedMetrics::new(
                    replay.baseline_cycle_split,
                    &before,
                    replay.baseline_cutting_quality,
                )
            }),
            metrics: before,
            plan_wall_ms: kernel_total_ms,
            kernel_total_ms,
            ..TimedMetrics::default()
        },
        after: TimedMetrics {
            posted: posted.as_ref().map(|replay| {
                PostedMetrics::new(replay.cycle_split, &after, replay.cutting_quality)
            }),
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
    posted: Option<(Cycle, Cycle, PostedContact)>,
    empty_scope: bool,
) -> Vec<&'static str> {
    [
        (after.in_cut_reversals != 0, "reversals"),
        (after.short_passes > before.short_passes / 2, "short passes"),
        (posted.is_none(), "posted replay unavailable"),
        (
            posted.is_some_and(|(b, a, _)| a.total() > b.total() * 0.8),
            "posted cycle",
        ),
        (
            posted.is_some_and(|(b, a, _)| a.entry_s > b.entry_s + 1e-6),
            "posted entry",
        ),
        (
            posted.is_some_and(|(_, _, c)| c.wrong_direction_mm > 0.0),
            "posted direction",
        ),
        (
            posted.is_some_and(|(_, _, c)| c.engaged_link_mm > 0.0),
            "posted fed-link contact",
        ),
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
            !empty_scope && (after.engagement_p95_deg - after.aim_deg).abs() > 5.0,
            "lateral p95",
        ),
        (
            !empty_scope && kernel_level_ms.is_none_or(|ms| plan.plan_wall_ms > ms),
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
        (
            plan.link_checks
                .as_ref()
                .is_some_and(|checks| checks.omitted_cut_chords > 0),
            "cut omitted after blocked arrival",
        ),
        (
            plan.link_checks
                .as_ref()
                .is_some_and(|checks| !checks.uncertified_chords.is_empty()),
            "uncertified stay-down travel",
        ),
    ]
    .into_iter()
    .filter_map(|(failed, name)| failed.then_some(name))
    .collect()
}

fn fraction(part: f64, whole: f64) -> f64 {
    if whole > 0.0 { part / whole } else { 0.0 }
}
