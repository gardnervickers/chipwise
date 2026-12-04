#[path = "plan/entry/clearance.rs"]
mod clearance;
mod compare;
mod coupons;
mod eval;
mod plan;
mod render;
mod section;
mod tolerance;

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

const USAGE: &str = "Usage:\n  s5 plan <dump-dir> <out-dir> [--fronts run9|harmonic|poisson|harmonic-trial|poisson-trial|distance|field|wavefront]\n  s5 compare <dump-dir> <out-dir> [--levels <n[,n,...]>] [--gate] [--residue-data]\n  s5 eval <dump-dir> [out-dir]\n  s5 side-by-side <before.png> <after.png> <comparison.png>";

#[derive(Deserialize)]
struct LevelDump {
    #[serde(flatten)]
    level: Level,
    /// The dump repeats the entire operation's planner time in each level.
    plan_wall_ms: Option<f64>,
    section_wall_ms: Option<f64>,
    section_source: Option<String>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    evaluation_gap: Option<eval::EvaluationGap>,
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
        [command, options @ ..] if command == Path::new("coupons") => coupons::run(options),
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
                "wavefront" => mode.wavefront = true,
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
            let mut residue_data = false;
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
                    Some("--residue-data") if !residue_data => residue_data = true,
                    _ => return Err(USAGE.into()),
                }
            }
            compare::run(input, out, &requested, gate, residue_data)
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

fn plan_directory(
    input: &Path,
    out: &Path,
    mut mode: plan::FrontMode,
) -> Result<(), Box<dyn Error>> {
    let files = level_files(input)?;
    fs::create_dir_all(out)?;
    #[derive(Deserialize)]
    struct ReplayModel {
        planner_model: clearance::PostedModel,
    }
    let model = env::var_os("S5_POST_MODEL")
        .map(|file| read_json::<ReplayModel>(Path::new(&file)).map(|m| m.planner_model))
        .transpose()?;
    mode.schedule_arrivals = mode.inspect_incomplete && model.is_some();
    let mut stock = None;
    let mut preceding_departure = None;
    let mut deepest_prior = f64::INFINITY;
    for (index, file) in &files {
        let mut dump = read_level(*index, file)?;
        if stock.is_none()
            && let Some(model) = model
        {
            stock = Some(
                clearance::ClearedColumns::new(&dump.level, model)
                    .ok_or("posted stock model exceeds the clearance raster limits")?,
            );
        }
        let preparation = std::time::Instant::now();
        let transfer_stock = preceding_departure.and(stock.as_ref()).cloned();
        let unswept_entry_cavities =
            if stock.is_some() && dump.section_source.as_deref() == Some("floor") {
                clearance::admit_unswept_entry_cavities(&mut dump.level, deepest_prior)
            } else {
                0
            };
        let plan = |level: &Level, mode, stock: Option<&clearance::ClearedColumns>| {
            eval::with_posted_model(model, || match stock {
                Some(stock) => plan::plan_with_stock(level, mode, Some(stock)),
                None => plan::plan_with_fronts(level, mode),
            })
            .map_err(|err| format!("{}: {err}", file.display()))
        };
        let retry_stock = stock
            .as_ref()
            .filter(|stock| {
                dump.section_source.as_deref() == Some("floor")
                    && clearance::can_approach_open_floor(&dump.level, stock.model, deepest_prior)
            })
            .cloned();
        let preparation_ms = preparation.elapsed().as_secs_f64() * 1000.0;
        let mut planned = if let Some(probes) = env::var_os("S5_ORIENTATION_PROBES") {
            let probes = read_json(Path::new(&probes))?;
            let trace = out.join(format!("level-{index}-orientation.json"));
            plan::orientation_trace::write(probes, &trace, || {
                plan(&dump.level, mode, stock.as_ref())
            })??
        } else {
            plan(&dump.level, mode, stock.as_ref())?
        };
        let mut link_checks = stock
            .as_mut()
            .map(|stock| planned.certify_links(&dump.level, stock))
            .transpose()?;
        if mode.wavefront
            && !planned.tracks_levels()
            && let Some(checks) = &link_checks
            && checks.omitted_cut_chords > 0
            && let Some(mut prior) = transfer_stock
                .clone()
                .or_else(|| clearance::ClearedColumns::new(&dump.level, model?))
        {
            let mut retry = plan(
                &dump.level,
                plan::FrontMode {
                    schedule_arrivals: true,
                    ..mode
                },
                Some(&prior),
            )?;
            let checked = retry.certify_links(&dump.level, &mut prior)?;
            if checked.omitted_cut_chords < checks.omitted_cut_chords
                && checked.omitted_entry_chords <= checks.omitted_entry_chords
            {
                planned = retry;
                link_checks = Some(checked);
                stock = Some(prior);
            }
        }
        let mut open_floor_stock_admitted = false;
        let mut discarded_plan_ms = 0.0;
        if !planned.tracks_levels()
            && planned.uses_schedule_arrivals()
            && link_checks.as_ref().is_some_and(|checks| {
                checks.omitted_cut_chords > 0 || checks.omitted_entry_chords > 0
            })
            && let Some(mut prior) = transfer_stock
                .clone()
                .or_else(|| clearance::ClearedColumns::new(&dump.level, model?))
        {
            // The deferred starts are provisional until the schedule can
            // certify them all. Replay the locally checked fallback from the
            // same incoming stock, before advancing the schedule.
            let mut fallback = plan(
                &dump.level,
                plan::FrontMode {
                    schedule_arrivals: false,
                    ..mode
                },
                Some(&prior),
            )?;
            let checks = fallback.certify_links(&dump.level, &mut prior)?;
            discarded_plan_ms += planned.plan_wall_ms();
            planned = fallback;
            link_checks = Some(checks);
            stock = Some(prior);
        }
        let blocked_stepper = retry_stock.is_some() && planned.stepper_access_blocked();
        let blocked_tracker = retry_stock.is_some() && planned.tracker_needs_open_floor();
        if let Some(mut prior_stock) = retry_stock
            && let Some(current) = &link_checks
            && (blocked_stepper
                || blocked_tracker
                || (current.omitted_cut_mm > dump.level.tool_radius
                    && current.omitted_cut_chords * 9
                        > planned
                            .after_path
                            .iter()
                            .filter(|p| p.kind.is_cut_pass())
                            .count()))
        {
            // Keep the frozen front input unless stock prevents access to a
            // substantial part of its output or the stepper has no approach.
            let retry = std::time::Instant::now();
            clearance::admit_open_floor_stock(&mut dump.level, prior_stock.model);
            let mut alternate = plan(
                &dump.level,
                plan::FrontMode {
                    schedule_arrivals: false,
                    open_floor_retry: blocked_tracker,
                    ..mode
                },
                Some(&prior_stock),
            )?;
            let alternate_checks = alternate.certify_links(&dump.level, &mut prior_stock)?;
            let retry_ms = retry.elapsed().as_secs_f64() * 1000.0;
            let improves_access = if blocked_tracker {
                !alternate.tracker_needs_open_floor() && alternate_checks.omitted_cut_chords == 0
            } else if blocked_stepper {
                alternate_checks.omitted_cut_chords == 0
            } else {
                alternate_checks.omitted_cut_mm < current.omitted_cut_mm
            };
            if improves_access
                && alternate_checks.omitted_entry_chords == 0
                && alternate.after_path.iter().any(|p| p.kind.is_cut_pass())
            {
                discarded_plan_ms += planned.plan_wall_ms();
                alternate.add_preparation_time((retry_ms - alternate.plan_wall_ms()).max(0.0));
                planned = alternate;
                link_checks = Some(alternate_checks);
                stock = Some(prior_stock);
                open_floor_stock_admitted = true;
            } else {
                discarded_plan_ms += retry_ms;
            }
        }
        if mode.tracks_levels()
            && !planned.has_floor_cut()
            && !dump.level.section.centre_domain_polylines.is_empty()
        {
            // Posting can eliminate all source cuts. Test the default on
            // the same committed stock prefix before keeping either plan.
            let before = transfer_stock
                .clone()
                .or_else(|| clearance::ClearedColumns::new(&dump.level, model?));
            let fallback_started = std::time::Instant::now();
            let mut default_mode = plan::FrontMode {
                default_wavefront: true,
                open_floor_retry: false,
                ..mode
            };
            loop {
                let mut prefix = before.clone();
                let mut fallback = plan(&dump.level, default_mode, prefix.as_ref())?;
                let checks = prefix
                    .as_mut()
                    .map(|prefix| fallback.certify_links(&dump.level, prefix))
                    .transpose()?;
                let complete = checks.as_ref().is_none_or(|checks| {
                    checks.omitted_cut_chords == 0 && checks.omitted_entry_chords == 0
                });
                if !complete && !default_mode.schedule_arrivals {
                    default_mode.schedule_arrivals = true;
                    continue;
                }
                if complete && fallback.has_floor_cut() {
                    discarded_plan_ms += planned.plan_wall_ms();
                    fallback.record_tracker_empty_fallback();
                    fallback.add_preparation_time(
                        (fallback_started.elapsed().as_secs_f64() * 1000.0
                            - fallback.plan_wall_ms())
                            .max(0.0),
                    );
                    planned = fallback;
                    link_checks = checks;
                    stock = prefix;
                } else {
                    discarded_plan_ms += fallback_started.elapsed().as_secs_f64() * 1000.0;
                }
                break;
            }
        }
        planned.add_preparation_time(preparation_ms + discarded_plan_ms);
        let transfer_started = std::time::Instant::now();
        let incoming = transfer_stock
            .as_ref()
            .zip(preceding_departure)
            .and_then(|(stock, departure)| planned.incoming_transfer(stock, departure))
            .map(serde_json::to_value)
            .transpose()?;
        if let Some(departure) = planned.departure_station() {
            preceding_departure = Some(departure);
        }
        let transfer_ms = transfer_started.elapsed().as_secs_f64() * 1000.0;
        planned.add_preparation_time(transfer_ms);
        let preparation_ms = preparation_ms + transfer_ms;
        for point in &planned.after_path {
            if point.kind.is_entry() || point.kind.is_cut_pass() {
                deepest_prior = deepest_prior.min(point.z_chart_depth);
            }
        }
        let uncertified = link_checks
            .as_ref()
            .map_or(&[][..], |checks| &checks.uncertified_chords);
        let boundary_fed = link_checks
            .as_ref()
            .map_or(&[][..], |checks| &checks.boundary_fed_chords);
        let link_tags = classify_links(
            &planned.after_path,
            &planned.lead_tags,
            dump.level.depth,
            link_checks.is_some(),
            uncertified,
            boundary_fed,
            planned.link_margin_mm,
        );
        let link_checks = link_checks.map(serde_json::to_value).transpose()?;
        write_json(
            &after_file(out, *index),
            &PlanArtifact {
                planned,
                link_tags,
                link_checks,
                replay_source_entries: model.is_some(),
                swept_link_certificate_required: model.is_some(),
                incoming,
                unswept_entry_cavities,
                open_floor_stock_admitted,
                preparation_ms,
                discarded_plan_ms,
            },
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
    #[serde(skip_serializing_if = "Option::is_none")]
    link_checks: Option<serde_json::Value>,
    replay_source_entries: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    swept_link_certificate_required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    incoming: Option<serde_json::Value>,
    unswept_entry_cavities: usize,
    open_floor_stock_admitted: bool,
    preparation_ms: f64,
    discarded_plan_ms: f64,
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

#[derive(PartialEq, Serialize)]
struct LinkCertificate {
    checker: &'static str,
    stock_margin_mm: f64,
}

fn classify_links(
    path: &[PathPoint],
    leads: &[LeadTag],
    depth: f64,
    physical: bool,
    uncertified: &[usize],
    boundary_fed: &[usize],
    link_margin_mm: f64,
) -> Vec<LinkTag> {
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
            MoveKind::Link => LinkKind::Lift,
            _ => continue,
        };
        let certified = (kind == LinkKind::StayDownRapid
            || (physical && matches!(pair[1].kind, MoveKind::Link | MoveKind::Lead)))
            && uncertified.binary_search(&chord).is_err();
        let boundary = boundary_fed.binary_search(&chord).is_ok();
        let certificate = certified.then_some(LinkCertificate {
            checker: if boundary {
                "committed_swept_strip_exact_retrace_or_exterior_face"
            } else if physical {
                "centre_chord_and_committed_cutter_sweeps"
            } else {
                "centre_chord_and_planar_live_stock_capsule"
            },
            stock_margin_mm: if boundary { 0.0 } else { link_margin_mm },
        });
        if let Some(tag) = tags.last_mut().filter(|tag| {
            tag.kind == kind && tag.last_chord + 1 == chord && tag.certificate == certificate
        }) {
            tag.last_chord = chord;
        } else {
            tags.push(LinkTag {
                first_chord: chord,
                last_chord: chord,
                kind,
                certificate,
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
        let (evaluation, gap) = match eval::evaluate(&level, &level.before_path) {
            Ok(evaluation) => {
                render::render_level(&level, &evaluation, out)?;
                (evaluation, None)
            }
            Err(reason) => (
                Default::default(),
                Some(eval::EvaluationGap::new(&level, reason)),
            ),
        };
        headers.push((level.level, level.top, level.depth, gap));
        evaluations.push(evaluation);
    }
    let report = MetricsReport {
        schema_version: 3,
        levels: headers
            .into_iter()
            .zip(&evaluations)
            .map(|((level, top, depth, gap), evaluation)| LevelMetrics {
                level,
                top,
                depth,
                metrics: &evaluation.metrics,
                orderliness: &evaluation.orderliness,
                evaluation_gap: gap,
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
