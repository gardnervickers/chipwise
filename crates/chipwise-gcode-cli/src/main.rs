use chipwise_gcode::contract::{Finding, Limits, MachineConfig, Report, Severity, Tolerances};
use chipwise_gcode::{check, compare, linuxcnc, verify};
use chipwise_gcode_cli::{simulate_aligned_program, simulate_chain, simulate_program};
use serde::de::DeserializeOwned;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
Usage:
  chipwise-gcode interpret <file.ngc> [--machine <file>] [--json]
  chipwise-gcode check <file.ngc> --limits <file> [--machine <file>] [--json]
  chipwise-gcode compare <file.ngc> --planned <file> [--tol <file>] [--machine <file>] [--json]
  chipwise-gcode verify <file.ngc> --limits <file> --planned <file> [--tol <file>] [--machine <file>] [--json]
  chipwise-gcode sim <file.ngc> --machine <profile> --stock <box or JSON> [--part <STL or STEP>] [--json]
  chipwise-gcode sim <file.ngc> --machine <profile> --alignment <file> --setup <ID> [--stock <box or JSON>] [--part <STL or STEP>] [--json]
  chipwise-gcode sim-chain <file.ngc>... --machine <profile> --alignment <file> [--stock <box or JSON>] [--json]";

#[derive(Clone, Copy)]
enum Command {
    Interpret,
    Check,
    Compare,
    Verify,
    Sim,
    SimChain,
}

struct Args {
    command: Command,
    programs: Vec<PathBuf>,
    machine: Option<PathBuf>,
    limits: Option<PathBuf>,
    planned: Option<PathBuf>,
    tolerances: Option<PathBuf>,
    stock: Option<PathBuf>,
    part: Option<PathBuf>,
    alignment: Option<PathBuf>,
    setup: Option<String>,
    json: bool,
}

fn read_path(
    slot: &mut Option<PathBuf>,
    value: Option<OsString>,
    option: &str,
) -> Result<(), String> {
    if slot.is_some() {
        return Err(format!("{option} was supplied twice"));
    }
    let value = value
        .filter(|value| !value.as_encoded_bytes().starts_with(b"--"))
        .ok_or_else(|| format!("{option} requires a file path"))?;
    *slot = Some(value.into());
    Ok(())
}

fn parse_args() -> Result<Option<Args>, String> {
    let mut args = std::env::args_os().skip(1);
    let Some(command) = args.next() else {
        return Err("a command is required".into());
    };
    let command = match command.to_str() {
        Some("interpret") => Command::Interpret,
        Some("check") => Command::Check,
        Some("compare") => Command::Compare,
        Some("verify") => Command::Verify,
        Some("sim") => Command::Sim,
        Some("sim-chain") => Command::SimChain,
        Some("--help" | "-h" | "help") => return Ok(None),
        _ => return Err(format!("unknown command {}", command.to_string_lossy())),
    };
    let mut programs = Vec::new();
    let mut machine = None;
    let mut limits = None;
    let mut planned = None;
    let mut tolerances = None;
    let mut stock = None;
    let mut part = None;
    let mut alignment = None;
    let mut setup = None;
    let mut json = false;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") => return Ok(None),
            Some("--json") if !json => json = true,
            Some("--json") => return Err("--json was supplied twice".into()),
            Some("--machine") => read_path(&mut machine, args.next(), "--machine")?,
            Some("--limits") => read_path(&mut limits, args.next(), "--limits")?,
            Some("--planned") => read_path(&mut planned, args.next(), "--planned")?,
            Some("--tol") => read_path(&mut tolerances, args.next(), "--tol")?,
            Some("--stock") => read_path(&mut stock, args.next(), "--stock")?,
            Some("--part") => read_path(&mut part, args.next(), "--part")?,
            Some("--alignment") => read_path(&mut alignment, args.next(), "--alignment")?,
            Some("--setup") => read_path(&mut setup, args.next(), "--setup")?,
            _ if arg.as_encoded_bytes().starts_with(b"-") => {
                return Err(format!("unknown option {}", arg.to_string_lossy()));
            }
            _ => programs.push(arg.into()),
        }
    }
    let chain = matches!(command, Command::SimChain);
    if programs.is_empty() {
        return Err("a program file is required".into());
    }
    if !chain && programs.len() != 1 {
        return Err("this command accepts one program file".into());
    }
    let needs_limits = matches!(command, Command::Check | Command::Verify);
    let needs_plan = matches!(command, Command::Compare | Command::Verify);
    let sim = matches!(command, Command::Sim);
    for (required, supplied, option) in [
        (needs_limits, limits.is_some(), "--limits"),
        (needs_plan, planned.is_some(), "--planned"),
    ] {
        match (required, supplied) {
            (true, false) => return Err(format!("{option} is required for this command")),
            (false, true) => return Err(format!("{option} is unavailable for this command")),
            _ => {}
        }
    }
    if tolerances.is_some() && !needs_plan {
        return Err("--tol requires a comparison".into());
    }
    if (sim || chain) && machine.is_none() {
        return Err("--machine is required for simulation".into());
    }
    if !sim && !chain && (stock.is_some() || alignment.is_some()) {
        return Err("--stock and --alignment require simulation".into());
    }
    if chain && alignment.is_none() {
        return Err("--alignment is required for sim-chain".into());
    }
    if sim && alignment.is_none() && stock.is_none() {
        return Err("--stock or --alignment is required for sim".into());
    }
    if setup.is_some() != (sim && alignment.is_some()) {
        return Err("--setup is required with --alignment in sim".into());
    }
    let setup = setup
        .map(|id: PathBuf| {
            id.into_os_string()
                .into_string()
                .map_err(|_| "Invalid setup ID")
        })
        .transpose()?;
    if !sim && part.is_some() {
        return Err("--part requires simulation".into());
    }
    Ok(Some(Args {
        command,
        programs,
        machine,
        limits,
        planned,
        tolerances,
        stock,
        part,
        alignment,
        setup,
        json,
    }))
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
    let input = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_slice(&input).map_err(|error| format!("{}: {error}", path.display()))
}

fn read_or_default<T: DeserializeOwned + Default>(path: Option<&Path>) -> Result<T, String> {
    path.map(read_json)
        .transpose()
        .map(Option::unwrap_or_default)
}

fn run(args: &Args) -> Result<Report, String> {
    let machine: MachineConfig = read_or_default(args.machine.as_deref())?;
    let limits: Limits = read_or_default(args.limits.as_deref())?;
    let planned = args.planned.as_deref().map(read_json).transpose()?;
    let tolerances: Tolerances = read_or_default(args.tolerances.as_deref())?;
    let program = &args.programs[0];
    let source =
        fs::read_to_string(program).map_err(|error| format!("{}: {error}", program.display()))?;

    if matches!(args.command, Command::Verify) {
        return Ok(verify(
            &source,
            &machine,
            &limits,
            planned.as_ref(),
            &tolerances,
        ));
    }

    let mut report = Report::new(linuxcnc::interpret(&source, &machine));
    if matches!(args.command, Command::Check) {
        report.findings = Some(check::check(&report.program, &limits));
    }
    if let Some(planned) = planned.as_ref() {
        report.comparison = Some(compare::compare(&report.program, planned, &tolerances));
    }
    Ok(report)
}

fn write_finding(output: &mut impl Write, finding: &Finding) -> io::Result<()> {
    let severity = match finding.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };
    write!(output, "{severity} [{}]", finding.code)?;
    if let Some(line) = finding.line {
        write!(output, " line {line}")?;
    }
    writeln!(output, " — {}", finding.message)
}

fn write_summary(output: &mut impl Write, report: &Report) -> io::Result<()> {
    let totals = &report.program.totals;
    writeln!(
        output,
        "{} segments, {} events, {:.2} s estimated",
        report.program.segments.len(),
        report.program.events.len(),
        totals.estimated_seconds,
    )?;
    for usage in &totals.by_tool {
        match usage.tool {
            Some(tool) => write!(output, "  T{tool}")?,
            None => write!(output, "  No tool")?,
        }
        writeln!(
            output,
            " — {:.2} mm rapid, {:.2} mm feed",
            usage.rapid_mm, usage.feed_mm
        )?;
    }
    let findings = report
        .findings
        .as_deref()
        .unwrap_or(&report.program.diagnostics);
    if report.findings.is_some() || !findings.is_empty() {
        let errors = findings
            .iter()
            .filter(|item| item.severity == Severity::Error)
            .count();
        writeln!(
            output,
            "{errors} errors, {} warnings",
            findings.len() - errors
        )?;
        for finding in findings {
            write_finding(output, finding)?;
        }
    }
    if let Some(comparison) = &report.comparison {
        writeln!(
            output,
            "Plan {} ({:.4} mm max deviation, {} planned and {} posted motions unmatched)",
            if comparison.matches {
                "matches"
            } else {
                "diverged"
            },
            comparison.max_deviation_mm,
            comparison.unmatched_planned,
            comparison.unmatched_interpreted,
        )?;
        if let Some(divergence) = &comparison.first_divergence {
            write!(output, "  [{}]", divergence.code)?;
            if let Some(line) = divergence.line {
                write!(output, " line {line}")?;
            }
            if let Some(index) = divergence.planned_motion {
                write!(output, " planned motion {}", index + 1)?;
            }
            writeln!(output, " — {}", divergence.message)?;
        }
    }
    Ok(())
}

fn write_report(report: &Report, json: bool) -> io::Result<()> {
    let mut output = io::stdout().lock();
    if json {
        serde_json::to_writer_pretty(&mut output, report)?;
        writeln!(output)?;
    } else {
        write_summary(&mut output, report)?;
    }
    output.flush()
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(Some(args)) => args,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("{error}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if matches!(args.command, Command::Sim | Command::SimChain) {
        return run_simulation(&args);
    }
    match run(&args) {
        Ok(report) => {
            if let Err(error) = write_report(&report, args.json) {
                eprintln!("writing report: {error}");
                return ExitCode::from(2);
            }
            ExitCode::from(u8::from(report.has_errors()))
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}

fn run_simulation(args: &Args) -> ExitCode {
    let machine = args.machine.as_deref().expect("simulation machine");
    let stock = args.stock.as_deref();
    let part = args.part.as_deref();
    let result = match (args.alignment.as_deref(), args.setup.as_deref()) {
        (Some(alignment), Some(setup)) => {
            simulate_aligned_program(&args.programs[0], machine, alignment, setup, stock, part)
        }
        (Some(alignment), None) => simulate_chain(alignment, machine, &args.programs, stock),
        (None, _) => simulate_program(
            &args.programs[0],
            machine,
            stock.expect("simulation stock"),
            part,
            None,
        ),
    };
    let (report, errors) = match result {
        Ok(result) => result,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).expect("simulation report")
        );
    } else if matches!(args.command, Command::SimChain) {
        let summary = &report["summary"];
        println!(
            "{:.3} mm sampled final excess, {:.3} mm maximum gouge, {:.3} mm authorized gouge, {} collisions",
            summary["finalLeftoverMaxMm"].as_f64().unwrap_or_default(),
            summary["gougeMaxMm"].as_f64().unwrap_or_default(),
            summary["authorizedGougeMaxMm"].as_f64().unwrap_or_default(),
            summary["collisions"].as_u64().unwrap_or_default(),
        );
        for setup in report["perSetup"].as_array().into_iter().flatten() {
            println!(
                "  {}: {} ({:.3} mm excess after setup)",
                setup["setupId"].as_str().unwrap_or_default(),
                setup["status"].as_str().unwrap_or_default(),
                setup["summary"]["perSetupLeftoverMaxMm"]
                    .as_f64()
                    .unwrap_or_default(),
            );
            let fit = &setup["stockFit"];
            if let Some(status) = fit["status"].as_str().filter(|&status| status != "fits") {
                println!("    Incoming stock {status}: {}", fit);
            }
        }
    } else {
        let summary = &report["summary"];
        println!(
            "{:.2} s, {:.3} mm³ sampled remaining, {:.3} mm maximum excess, {:.3} mm maximum gouge, {:.3} mm authorized gouge, {} collisions",
            report["total"].as_f64().unwrap_or_default(),
            summary["remainingMm3"].as_f64().unwrap_or_default(),
            summary["leftoverMaxMm"].as_f64().unwrap_or_default(),
            summary["gougeMaxMm"].as_f64().unwrap_or_default(),
            summary["authorizedGougeMaxMm"].as_f64().unwrap_or_default(),
            summary["collisions"].as_u64().unwrap_or_default(),
        );
        for problem in report["problems"].as_array().into_iter().flatten() {
            let severity = problem["severity"].as_str().unwrap_or("warning");
            let message = problem["text"].as_str().unwrap_or_default();
            let mut location = String::new();
            if let Some(line) = problem["line"].as_u64().filter(|&line| line != 0) {
                location = format!("Line {line} ");
            }
            if let (Some(span), Some(index)) = (
                problem["source"]["span"].as_u64(),
                problem["source"]["index"].as_u64(),
            ) {
                location.push_str(&format!("Span {span}, move {index} "));
            }
            println!("{location}{severity}: {message}");
        }
    }
    ExitCode::from(u8::from(errors))
}
