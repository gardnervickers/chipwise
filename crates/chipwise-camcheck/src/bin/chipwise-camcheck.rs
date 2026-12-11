//! Command-line entry point for reference coupon verification.
#![forbid(unsafe_code)]

use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    time::Instant,
};

use chipwise_camcheck::{
    Case, Error, L4Options, RunOptions, Tier, cases, coupon::selectable_cases, lab,
    metrics::CollisionKind, posted::post_case, run_case, run_case_with_l4, sweep::Level,
};
use serde::Serialize;

type CliResult<T> = Result<T, Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    match execute(env::args().skip(1)) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(err) => {
            eprintln!("chipwise-camcheck: {err}");
            ExitCode::FAILURE
        }
    }
}

fn execute(mut args: impl Iterator<Item = String>) -> CliResult<bool> {
    let cmd = args.next().ok_or_else(usage)?;
    let mut options = RunOptions {
        include_timing: true,
        ..RunOptions::default()
    };
    let mut machine = None;
    let mut dialect = None;
    let mut setup = None;
    let mut native_splines = false;
    let mut selected = BTreeSet::new();
    let mut out = None;
    let mut lab_out = None;
    let mut baseline = false;
    while let Some(flag) = args.next() {
        match (cmd.as_str(), flag.as_str()) {
            ("run" | "lab", "--tier") => {
                options.tier = match args.next().as_deref() {
                    Some("fast") => Tier::Fast,
                    Some("full") => Tier::Full,
                    _ => return Err(usage()),
                };
            }
            ("run", "--baseline") => baseline = true,
            ("run", "--lab") if lab_out.is_none() => {
                lab_out = Some(PathBuf::from(args.next().ok_or_else(usage)?));
            }
            ("run", "--level") => {
                options.level = match args.next().as_deref() {
                    Some("l3") => Level::L3,
                    Some("l4") => Level::L4,
                    _ => return Err(usage()),
                };
            }
            ("run" | "post", "--machine") => machine = Some(args.next().ok_or_else(usage)?),
            ("run" | "post", "--dialect") => dialect = Some(args.next().ok_or_else(usage)?),
            ("run" | "post", "--setup") => setup = Some(args.next().ok_or_else(usage)?),
            ("run" | "post", "--native-splines") => native_splines = true,
            ("run" | "export" | "post" | "lab" | "stl", "--case") => {
                if !selected.insert(args.next().ok_or_else(usage)?) {
                    return Err(usage());
                }
            }
            ("run" | "export" | "post" | "lab" | "stl", "--out") if out.is_none() => {
                out = Some(PathBuf::from(args.next().ok_or_else(usage)?));
            }
            _ => return Err(usage()),
        }
    }
    if native_splines && (machine.is_none() || cmd == "run" && options.level != Level::L4) {
        return Err("--native-splines requires a posted run and a machine profile".into());
    }
    let l4 = machine.as_deref().map(|machine| L4Options {
        machine,
        dialect: dialect.as_deref().unwrap_or("iso-tcp"),
        setup: setup.as_deref(),
        native_splines,
    });
    let mut cases = if selected.is_empty() && cmd != "lab" {
        cases()
    } else {
        selectable_cases()
    };
    match cmd.as_str() {
        "list" => {
            for case in cases {
                println!("{}\t{}", case.id, case.title);
            }
            Ok(true)
        }
        "run" | "lab" => {
            if !selected.is_empty() {
                if let Some(unknown) = selected
                    .iter()
                    .find(|id| !cases.iter().any(|case| &case.id == *id))
                {
                    return Err(format!("Unknown case {unknown}").into());
                }
                cases.retain(|case| selected.contains(&case.id));
            }
            if cmd == "lab" {
                lab::export(
                    &out.ok_or_else(usage)?,
                    &cases,
                    options.tier,
                    &lab::metrics_root(),
                )?;
                Ok(true)
            } else {
                run(
                    &cases,
                    &options,
                    l4,
                    out.as_deref(),
                    lab_out.as_deref(),
                    baseline,
                )
            }
        }
        "export" | "post" | "stl" if selected.len() == 1 => {
            let out = out.ok_or_else(usage)?;
            let case = cases
                .iter()
                .find(|case| selected.contains(&case.id))
                .ok_or_else(|| {
                    format!(
                        "Unknown case {}",
                        selected.first().map_or("", String::as_str)
                    )
                })?;
            match cmd.as_str() {
                "post" => {
                    let posted = post_case(case, l4.ok_or(Error::LevelUnavailable)?)?;
                    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
                        fs::create_dir_all(parent)?;
                    }
                    fs::write(out, posted.program.text)?;
                }
                "stl" => {
                    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
                        fs::create_dir_all(parent)?;
                    }
                    let mut output = io::BufWriter::new(fs::File::create(out)?);
                    chipwise_geom::mesh::io::write_binary_stl(&case.part, &mut output)?;
                    output.flush()?;
                }
                _ => write_json(&out.join("display.json"), &case.display_bundle()?)?,
            }
            Ok(true)
        }
        _ => Err(usage()),
    }
}

fn usage() -> Box<dyn std::error::Error> {
    "usage: chipwise-camcheck list | run [--tier fast|full] [--level l3|l4] [--machine PROFILE] [--dialect ID] [--setup NAME] [--native-splines] [--case ID]... [--out DIR] [--baseline] [--lab DIR] | export --case ID --out DIR | post --case ID --machine PROFILE [--dialect ID] [--setup NAME] [--native-splines] --out FILE | lab --out DIR [--case ID]... [--tier fast|full] | stl --case ID --out FILE".into()
}

#[derive(Serialize)]
struct Summary {
    schema_version: u32,
    tier: Tier,
    passed: bool,
    cases: Vec<Entry>,
    timing: SummaryTiming,
}

#[derive(Serialize)]
struct SummaryTiming {
    elapsed_s: f64,
}

#[derive(Serialize)]
struct Entry {
    case_id: String,
    report: Option<PathBuf>,
    passed: bool,
    failed_gates: Vec<String>,
    failed_mutations: Vec<String>,
    failed_transforms: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    machine_collision: Option<String>,
    error: Option<String>,
}

fn run(
    cases: &[Case],
    options: &RunOptions,
    l4: Option<L4Options<'_>>,
    out: Option<&Path>,
    lab_out: Option<&Path>,
    baseline: bool,
) -> CliResult<bool> {
    let start = Instant::now();
    let mut entries = Vec::new();
    let mut lab_entries = Vec::new();
    let mut timings = BTreeMap::new();
    for case in cases {
        let mut entry = Entry {
            case_id: case.id.clone(),
            report: None,
            passed: false,
            failed_gates: Vec::new(),
            failed_mutations: Vec::new(),
            failed_transforms: Vec::new(),
            machine_collision: None,
            error: None,
        };
        let report = match (options.level, l4) {
            (Level::L4, Some(l4)) => run_case_with_l4(case, options, l4),
            _ => run_case(case, options),
        };
        match report {
            Ok(report) => {
                entry.passed = report.passed;
                entry.machine_collision = report.metrics.as_ref().and_then(|metrics| {
                    let hit = metrics
                        .collisions
                        .iter()
                        .find(|hit| hit.kind == CollisionKind::MachineBody)?;
                    let detail = if hit.unresolved {
                        "Unresolved machine clearance"
                    } else {
                        "Machine collision or clearance violation"
                    };
                    Some(format!(
                        "{detail} between {:?} and {:?} on NC line {}",
                        hit.component,
                        hit.fixture.as_deref().unwrap_or("unknown"),
                        hit.line
                    ))
                });
                entry.failed_gates = report
                    .gates
                    .iter()
                    .filter(|g| !g.pass)
                    .map(|g| g.name.clone())
                    .collect();
                entry.failed_mutations = report
                    .mutations
                    .iter()
                    .filter(|m| !m.passed)
                    .map(|m| m.name.clone())
                    .collect();
                entry.failed_transforms = report
                    .transforms
                    .iter()
                    .filter(|t| !t.passed)
                    .map(|t| t.name.clone())
                    .collect();
                if let Some(out) = out {
                    let name = if baseline {
                        let name = PathBuf::from("cases").join(format!("{}.json", case.id));
                        write_bytes(&out.join(&name), report.baseline_json()?)?;
                        name
                    } else {
                        let name = PathBuf::from(&case.id).with_extension("json");
                        write_json(&out.join(&name), &report)?;
                        name
                    };
                    entry.report = Some(name);
                }
                if baseline && let Some(timing) = report.timing.clone() {
                    timings.insert(case.id.clone(), timing);
                }
                // The Lab's files for this case, from this run's report, are
                // written and checked as part of the run.
                if let Some(lab_out) = lab_out {
                    match lab::export_case(lab_out, case, report, options.tier, &lab::metrics_root())
                    {
                        Ok(lab_entry) => lab_entries.push(lab_entry),
                        Err(err) => {
                            entry.passed = false;
                            entry.error = Some(err.to_string());
                        }
                    }
                }
            }
            Err(err) => entry.error = Some(err.to_string()),
        }
        entries.push(entry);
    }
    let summary = Summary {
        schema_version: chipwise_camcheck::report::REPORT_VERSION,
        tier: options.tier,
        passed: entries.iter().all(|e| e.passed),
        cases: entries,
        timing: SummaryTiming {
            elapsed_s: (start.elapsed().as_secs_f64() * 1e6).round() / 1e6,
        },
    };
    if let Some(lab_out) = lab_out {
        lab::write_index(lab_out, options.tier, lab_entries)?;
    }
    if let Some(out) = out {
        if baseline {
            write_json(&out.join("timings.json"), &timings)?;
        }
        write_json(&out.join("summary.json"), &summary)?;
    }
    serde_json::to_writer_pretty(io::stdout().lock(), &summary)?;
    println!();
    Ok(summary.passed)
}

fn write_json(path: &Path, data: &impl Serialize) -> CliResult<()> {
    write_bytes(path, serde_json::to_vec_pretty(data)?)
}

fn write_bytes(path: &Path, mut contents: Vec<u8>) -> CliResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    contents.push(b'\n');
    fs::write(path, contents)?;
    Ok(())
}
