use std::{cmp::Reverse, error::Error, fs, path::Path};

use serde::{Deserialize, Serialize};

use crate::{after_file, eval, level_files, read_json, read_level, render, section, write_json};

#[derive(Deserialize)]
struct AfterPath {
    after_path: section::Path,
    plan_wall_ms: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum PlanTimeScope {
    Operation,
    Level,
    SumOfLevels,
}

#[derive(Serialize)]
struct TimedMetrics {
    #[serde(flatten)]
    metrics: eval::Metrics,
    plan_wall_ms: Option<f64>,
    plan_wall_ms_scope: PlanTimeScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    section_wall_ms: Option<f64>,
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
    levels: Vec<LevelComparison>,
    totals: Comparison,
    image_levels: Vec<usize>,
}

pub(super) fn run(input: &Path, out: &Path) -> Result<(), Box<dyn Error>> {
    let files = level_files(input)?;
    let before_dir = out.join("before");
    let after_dir = out.join("after");
    fs::create_dir_all(&before_dir)?;
    fs::create_dir_all(&after_dir)?;

    let mut before_evaluations = Vec::with_capacity(files.len());
    let mut after_evaluations = Vec::with_capacity(files.len());
    let mut levels = Vec::with_capacity(files.len());
    for (index, file) in files {
        let dump = read_level(index, &file)?;
        let level = dump.level;
        let planned_file = after_file(out, index);
        let planned: AfterPath = read_json(&planned_file)?;
        let before = eval::evaluate(&level, &level.before_path)
            .map_err(|err| format!("{}: {err}", file.display()))?;
        let after = eval::evaluate(&level, &planned.after_path)
            .map_err(|err| format!("{}: {err}", planned_file.display()))?;
        render::render_pair(&level, &before, &after, &before_dir, &after_dir)?;
        levels.push(LevelComparison {
            level: index,
            top: level.top,
            depth: level.depth,
            comparison: Comparison {
                before: TimedMetrics {
                    metrics: before.metrics,
                    plan_wall_ms: dump.plan_wall_ms,
                    plan_wall_ms_scope: PlanTimeScope::Operation,
                    section_wall_ms: dump.section_wall_ms,
                },
                after: TimedMetrics {
                    metrics: after.metrics,
                    plan_wall_ms: Some(planned.plan_wall_ms),
                    plan_wall_ms_scope: PlanTimeScope::Level,
                    section_wall_ms: None,
                },
            },
        });
        before_evaluations.push(before);
        after_evaluations.push(after);
        println!("Compared level {index}");
    }
    let mut ranked: Vec<_> = levels.iter().skip(levels.len().div_ceil(3)).collect();
    ranked.sort_by_key(|level| {
        let before = &level.comparison.before.metrics;
        (
            Reverse(before.in_cut_reversals),
            Reverse(before.station_returns),
            level.level,
        )
    });
    let image_levels: Vec<_> = ranked.iter().take(3).map(|level| level.level).collect();
    for &level in &image_levels {
        let name = format!("level-{level}.png");
        render::side_by_side(
            &before_dir.join(&name),
            &after_dir.join(&name),
            &out.join(format!("bracket-level-{level}-before-after.png")),
        )?;
    }
    let totals = Comparison {
        before: TimedMetrics {
            metrics: eval::totals(&before_evaluations),
            plan_wall_ms: levels
                .iter()
                .find_map(|level| level.comparison.before.plan_wall_ms),
            plan_wall_ms_scope: PlanTimeScope::Operation,
            section_wall_ms: None,
        },
        after: TimedMetrics {
            metrics: eval::totals(&after_evaluations),
            plan_wall_ms: levels
                .iter()
                .map(|level| level.comparison.after.plan_wall_ms)
                .sum(),
            plan_wall_ms_scope: PlanTimeScope::SumOfLevels,
            section_wall_ms: None,
        },
    };
    let report = Report {
        schema_version: 1,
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
