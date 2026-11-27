use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use chipwise_part_insight::{Options, ToolLibrary, diff, diff_text, report_file, report_text};

const HELP: &str = "\
Usage:
  chipwise-insight report X.step [--tools tools.json] [--json out.json] [--text]
  chipwise-insight diff A.step B.step [--json out.json] [--text]

Report options:
  --thin-wall-mm N    Warn below N mm (default 3)
  --thin-floor-mm N   Warn below N mm (default 2)

By default, JSON goes to stdout. --json writes JSON to a file. --text prints the shop summary.
";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn next(args: &mut impl Iterator<Item = OsString>, what: &str) -> Result<OsString> {
    args.next().ok_or_else(|| format!("Missing {what}").into())
}

fn write<T: serde::Serialize>(
    value: &T,
    render: impl FnOnce(&T) -> String,
    output: Option<PathBuf>,
    text: bool,
) -> Result<()> {
    if let Some(path) = &output {
        let mut data = serde_json::to_vec_pretty(value)?;
        data.push(b'\n');
        std::fs::write(path, data)?;
    }
    if text {
        print!("{}", render(value));
    } else if output.is_none() {
        println!("{}", serde_json::to_string_pretty(value)?);
    }
    Ok(())
}

fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let command = next(&mut args, "command")?;
    if command == "--help" || command == "-h" {
        print!("{HELP}");
        return Ok(());
    }
    let compare = if command == "report" {
        false
    } else if command == "diff" {
        true
    } else {
        return Err(format!("Unknown command {:?}", command).into());
    };
    let a = PathBuf::from(next(&mut args, "STEP file")?);
    let b = if compare {
        Some(PathBuf::from(next(&mut args, "second STEP file")?))
    } else {
        None
    };
    let mut tools = None;
    let mut output = None;
    let mut text = false;
    let mut options = Options::default();
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--tools") if !compare => {
                tools = Some(PathBuf::from(next(&mut args, "tool library")?))
            }
            Some("--json") => output = Some(PathBuf::from(next(&mut args, "JSON destination")?)),
            Some("--text") => text = true,
            Some("--thin-wall-mm") if !compare => {
                options.thin_wall_below_mm = next(&mut args, "thin-wall limit")?
                    .to_string_lossy()
                    .parse()?;
            }
            Some("--thin-floor-mm") if !compare => {
                options.thin_floor_below_mm = next(&mut args, "thin-floor limit")?
                    .to_string_lossy()
                    .parse()?;
            }
            _ => return Err(format!("Unknown option {:?}", flag).into()),
        }
    }
    let load_tools = |path: &Path| -> Result<ToolLibrary> {
        let json = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(ToolLibrary::from_json(&json)?)
    };
    let library = tools.as_deref().map(load_tools).transpose()?;
    let first = report_file(&a, library.as_ref(), options)?;
    if let Some(b) = b {
        let second = report_file(&b, None, options)?;
        write(&diff(&first, &second), diff_text, output, text)
    } else {
        write(&first, report_text, output, text)
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("chipwise-insight: {error}");
            ExitCode::FAILURE
        }
    }
}
