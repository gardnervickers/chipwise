mod compare;
mod eval;
mod plan;
mod render;
mod section;

use std::{
    env,
    error::Error,
    fs::{self, File},
    io::{BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    eval::Metrics,
    section::{LeadTag, Level, MoveKind, PathPoint},
};

const USAGE: &str = "Usage:\n  s5 plan <dump-dir> <out-dir> [--fronts run9|harmonic|poisson|harmonic-trial|poisson-trial|distance|field]\n  s5 compare <dump-dir> <out-dir> [--levels <n[,n,...]>] [--gate]\n  s5 eval <dump-dir> [out-dir]\n  s5 side-by-side <before.png> <after.png> <comparison.png>";

#[derive(Deserialize)]
struct LevelDump {
    #[serde(flatten)]
    level: Level,
    /// The dump repeats the entire operation's planner time in each level.
    plan_wall_ms: Option<f64>,
    section_wall_ms: Option<f64>,
    kernel_level_ms: Option<f64>,
    kernel_total_ms: Option<f64>,
    #[serde(flatten)]
    kernel_timing: compare::KernelTiming,
}

#[derive(Serialize)]
struct MetricsReport<'a> {
    schema_version: u32,
    levels: Vec<LevelMetrics<'a>>,
    totals: Metrics,
}

#[derive(Serialize)]
struct LevelMetrics<'a> {
    level: usize,
    top: f64,
    depth: f64,
    #[serde(flatten)]
    metrics: &'a Metrics,
    orderliness: &'a eval::orderliness::Details,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("s5: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args_os().skip(1).map(PathBuf::from).collect();
    match args.as_slice() {
        [command, input] if command == Path::new("eval") => {
            let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("out");
            evaluate_directory(input, &out)
        }
        [command, input, out] if command == Path::new("eval") => evaluate_directory(input, out),
        [command, input, out] if command == Path::new("plan") => {
            plan_directory(input, out, plan::FrontMode::default())
        }
        [command, input, out, flag, mode]
            if command == Path::new("plan") && flag == Path::new("--fronts") =>
        {
            let name = mode.to_str().ok_or(USAGE)?;
            let mut mode = plan::FrontMode::run9();
            match name {
                "run9" => {}
                "harmonic" | "laplace" => mode.solved = Some(plan::Equation::Laplace),
                "poisson" => mode.solved = Some(plan::Equation::Poisson),
                "harmonic-trial" | "poisson-trial" => {
                    mode.solved = Some(if name == "harmonic-trial" {
                        plan::Equation::Laplace
                    } else {
                        plan::Equation::Poisson
                    });
                    mode.inspect_incomplete = true;
                }
                "distance" | "field" | "run8-poisson" | "run8-harmonic" => {
                    mode.legacy = true;
                    mode.poisson = matches!(name, "field" | "run8-poisson");
                    mode.harmonic = matches!(name, "field" | "run8-harmonic");
                }
                _ => return Err(USAGE.into()),
            }
            plan_directory(input, out, mode)
        }
        [command, input, out, options @ ..] if command == Path::new("compare") => {
            let mut options = options.iter();
            let mut requested = Vec::new();
            let mut gate = false;
            while let Some(flag) = options.next() {
                match flag.to_str() {
                    Some("--levels") if requested.is_empty() => {
                        let levels = options
                            .next()
                            .and_then(|value| value.to_str())
                            .ok_or("--levels expects a comma-separated list of level indices")?;
                        requested = levels
                            .split(',')
                            .map(|level| {
                                level
                                    .parse::<usize>()
                                    .map_err(|_| format!("invalid level index {level:?}"))
                            })
                            .collect::<Result<_, _>>()?;
                    }
                    Some("--gate") if !gate => gate = true,
                    _ => return Err(USAGE.into()),
                }
            }
            compare::run(input, out, &requested, gate)
        }
        [command, before, after, output] if command == Path::new("side-by-side") => {
            render::side_by_side(before, after, output)
        }
        [command] if command == Path::new("--help") || command == Path::new("-h") => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn plan_directory(input: &Path, out: &Path, mode: plan::FrontMode) -> Result<(), Box<dyn Error>> {
    let files = level_files(input)?;
    fs::create_dir_all(out)?;
    for (index, file) in &files {
        let dump = read_level(*index, file)?;
        let planned = plan::plan_with_fronts(&dump.level, mode)
            .map_err(|err| format!("{}: {err}", file.display()))?;
        let link_tags = classify_links(&planned.after_path, &planned.lead_tags, dump.level.depth);
        write_json(
            &after_file(out, *index),
            &PlanArtifact { planned, link_tags },
        )?;
        println!("Planned level {index}");
    }
    println!("Wrote {} level plans to {}", files.len(), out.display());
    Ok(())
}

#[derive(Serialize)]
struct PlanArtifact {
    #[serde(flatten)]
    planned: plan::Planned,
    link_tags: Vec<LinkTag>,
}

#[derive(Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum LinkKind {
    TangentLead,
    StayDownFed,
    StayDownRapid,
    Lift,
}

#[derive(Serialize)]
struct LinkTag {
    first_chord: usize,
    last_chord: usize,
    kind: LinkKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    certificate: Option<LinkCertificate>,
}

#[derive(Serialize)]
struct LinkCertificate {
    checker: &'static str,
    stock_margin_mm: f64,
}

fn classify_links(path: &[PathPoint], leads: &[LeadTag], depth: f64) -> Vec<LinkTag> {
    let mut lead_chords = vec![false; path.len()];
    for lead in leads {
        lead_chords[lead.first_chord..=lead.last_chord].fill(true);
    }
    let mut tags: Vec<LinkTag> = Vec::new();
    for (index, pair) in path.windows(2).enumerate() {
        let chord = index + 1;
        let at_floor = pair.iter().all(|p| (p.z_chart_depth - depth).abs() <= 1e-8);
        let kind = match pair[1].kind {
            MoveKind::Rapid if at_floor => LinkKind::StayDownRapid,
            MoveKind::Rapid | MoveKind::Retract => LinkKind::Lift,
            _ if lead_chords[chord] => LinkKind::TangentLead,
            MoveKind::Link | MoveKind::Lead if at_floor => LinkKind::StayDownFed,
            _ => continue,
        };
        if let Some(tag) = tags
            .last_mut()
            .filter(|tag| tag.kind == kind && tag.last_chord + 1 == chord)
        {
            tag.last_chord = chord;
        } else {
            tags.push(LinkTag {
                first_chord: chord,
                last_chord: chord,
                kind,
                certificate: (kind == LinkKind::StayDownRapid).then_some(LinkCertificate {
                    checker: "planner_centre_chord_and_live_stock_capsule",
                    stock_margin_mm: plan::LINK_MARGIN,
                }),
            });
        }
    }
    tags
}

fn after_file(out: &Path, index: usize) -> PathBuf {
    out.join(format!("level-{index}-after.json"))
}

fn evaluate_directory(input: &Path, out: &Path) -> Result<(), Box<dyn Error>> {
    let files = level_files(input)?;
    fs::create_dir_all(out)?;
    let mut headers = Vec::with_capacity(files.len());
    let mut evaluations = Vec::with_capacity(files.len());
    for (index, file) in files {
        let level = read_level(index, &file)?.level;
        let evaluation = eval::evaluate(&level, &level.before_path)
            .map_err(|err| format!("{}: {err}", file.display()))?;
        render::render_level(&level, &evaluation, out)?;
        headers.push((level.level, level.top, level.depth));
        evaluations.push(evaluation);
    }
    let report = MetricsReport {
        schema_version: 3,
        levels: headers
            .into_iter()
            .zip(&evaluations)
            .map(|((level, top, depth), evaluation)| LevelMetrics {
                level,
                top,
                depth,
                metrics: &evaluation.metrics,
                orderliness: &evaluation.orderliness,
            })
            .collect(),
        totals: eval::totals(&evaluations),
    };
    write_json(&out.join("metrics.json"), &report)?;
    println!(
        "Evaluated {} levels in {}",
        report.levels.len(),
        out.display()
    );
    Ok(())
}

fn read_level(index: usize, file: &Path) -> Result<LevelDump, Box<dyn Error>> {
    let dump: LevelDump = read_json(file)?;
    if dump.level.level != index {
        return Err(format!(
            "{}: expected level {index}, got {}",
            file.display(),
            dump.level.level
        )
        .into());
    }
    Ok(dump)
}

fn read_json<T: DeserializeOwned>(file: &Path) -> Result<T, Box<dyn Error>> {
    let reader = File::open(file).map_err(|err| format!("{}: {err}", file.display()))?;
    serde_json::from_reader(BufReader::new(reader))
        .map_err(|err| format!("{}: {err}", file.display()).into())
}

fn write_json(file: &Path, value: &impl Serialize) -> Result<(), Box<dyn Error>> {
    let mut writer = BufWriter::new(File::create(file)?);
    serde_json::to_writer_pretty(&mut writer, value)?;
    writeln!(writer)?;
    writer.flush()?;
    Ok(())
}

fn level_files(dir: &Path) -> Result<Vec<(usize, PathBuf)>, Box<dyn Error>> {
    let mut levels = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(index) = name
            .to_str()
            .and_then(|name| name.strip_prefix("level-"))
            .and_then(|name| name.strip_suffix(".json"))
        else {
            continue;
        };
        if index.ends_with("-after") {
            continue;
        }
        let index: usize = index
            .parse()
            .map_err(|err| format!("{}: {err}", entry.path().display()))?;
        levels.push((index, entry.path()));
    }
    levels.sort_unstable_by_key(|&(index, _)| index);
    if levels.is_empty() {
        return Err(format!("{}: no level-<n>.json files", dir.display()).into());
    }
    if let Some(duplicate) = levels.windows(2).find(|pair| pair[0].0 == pair[1].0) {
        return Err(format!("{}: duplicate level {}", dir.display(), duplicate[0].0).into());
    }
    Ok(levels)
}
