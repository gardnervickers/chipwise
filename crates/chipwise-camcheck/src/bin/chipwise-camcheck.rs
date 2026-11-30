//! Command-line entry point for reference coupon verification.
#![forbid(unsafe_code)]

use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs, io,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Instant,
};

use chipwise_camcheck::{Case, RunOptions, Tier, cases, run_case};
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
    let mut tier = Tier::Fast;
    let mut selected = BTreeSet::new();
    let mut out = None;
    let mut baseline = false;
    while let Some(flag) = args.next() {
        match (cmd.as_str(), flag.as_str()) {
            ("run", "--tier") => {
                tier = match args.next().as_deref() {
                    Some("fast") => Tier::Fast,
                    Some("full") => Tier::Full,
                    _ => return Err(usage()),
                };
            }
            ("run", "--baseline") => baseline = true,
            ("run" | "export", "--case") => {
                if !selected.insert(args.next().ok_or_else(usage)?) {
                    return Err(usage());
                }
            }
            ("run" | "export", "--out") if out.is_none() => {
                out = Some(PathBuf::from(args.next().ok_or_else(usage)?));
            }
            _ => return Err(usage()),
        }
    }
    let mut cases = cases();
    match cmd.as_str() {
        "list" => {
            for case in cases {
                println!("{}\t{}", case.id, case.title);
            }
            Ok(true)
        }
        "run" => {
            if !selected.is_empty() {
                if let Some(unknown) = selected
                    .iter()
                    .find(|id| !cases.iter().any(|case| &case.id == *id))
                {
                    return Err(format!("Unknown case {unknown}").into());
                }
                cases.retain(|case| selected.contains(&case.id));
            }
            run(&cases, tier, out.as_deref(), baseline)
        }
        "export" if selected.len() == 1 => {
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
            let bundle = case.display_bundle()?;
            write_json(&out.join("display.json"), &bundle)?;
            Ok(true)
        }
        _ => Err(usage()),
    }
}

fn usage() -> Box<dyn std::error::Error> {
    "usage: chipwise-camcheck list | run [--tier fast|full] [--case ID]... [--out DIR] [--baseline] | export --case ID --out DIR".into()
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
    error: Option<String>,
}

fn run(cases: &[Case], tier: Tier, out: Option<&Path>, baseline: bool) -> CliResult<bool> {
    let start = Instant::now();
    let mut entries = Vec::new();
    let mut timings = BTreeMap::new();
    let options = RunOptions {
        tier,
        include_timing: true,
        ..RunOptions::default()
    };
    for case in cases {
        let mut entry = Entry {
            case_id: case.id.clone(),
            report: None,
            passed: false,
            failed_gates: Vec::new(),
            failed_mutations: Vec::new(),
            failed_transforms: Vec::new(),
            error: None,
        };
        match run_case(case, &options) {
            Ok(report) => {
                entry.passed = report.passed;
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
                if baseline && let Some(timing) = report.timing {
                    timings.insert(case.id.clone(), timing);
                }
            }
            Err(err) => entry.error = Some(err.to_string()),
        }
        entries.push(entry);
    }
    let summary = Summary {
        schema_version: chipwise_camcheck::report::REPORT_VERSION,
        tier,
        passed: entries.iter().all(|e| e.passed),
        cases: entries,
        timing: SummaryTiming {
            elapsed_s: (start.elapsed().as_secs_f64() * 1e6).round() / 1e6,
        },
    };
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
