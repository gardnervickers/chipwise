use chipwise_tools::{
    candidates, export_chipwise, export_fusion, export_linuxcnc, find_machine, import_chipwise,
    import_default, import_fusion, import_linuxcnc, load_machines, tool_fits_machine_with_holder,
    validate_machine, Error, FeatureQuery, Issue, Library, Machine, Result, Severity,
    SCHEMA_VERSION,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    env, fs,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

const MACHINE_DIR: &str = "mymill_feeds/profiles/machines";
const COMMANDS: &[&str] = &[
    "import",
    "export",
    "validate",
    "query",
    "machines",
    "machine show",
];

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let mut command = args.next().unwrap_or_default();
    if command == "machine" {
        let subcommand = args.next().unwrap_or_default();
        command = format!("machine {subcommand}");
    }

    let outcome = run(&command, args);
    let (mut output, ok) = match outcome {
        Ok(output) => output,
        Err(error) => (json!({ "error": { "message": error.to_string() } }), false),
    };
    output["ok"] = json!(ok);
    output["command"] = json!(command);
    output["schema_version"] = json!(SCHEMA_VERSION);
    let mut stdout = io::stdout().lock();
    if serde_json::to_writer_pretty(&mut stdout, &output).is_err() || writeln!(stdout).is_err() {
        return ExitCode::FAILURE;
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn run(command: &str, args: impl Iterator<Item = String>) -> Result<(Value, bool)> {
    match command {
        "import" => {
            let args = Args::parse(args, &["--from", "--out"], true)?;
            let format = args.required("--from")?;
            let path = args.file()?;
            let input = read(path)?;
            let report = match format {
                "fusion" => import_fusion(&input, Some(path))?,
                "linuxcnc" => import_linuxcnc(&input, Some(path))?,
                "chipwise" => import_chipwise(&input)?,
                "default" => import_default(&input, Some(path))?,
                _ => return Err(Error::Invalid(format!("Unknown import format '{format}'."))),
            };
            let ok = no_errors(&report.issues);
            let output = args.get("--out").filter(|_| ok);
            if let Some(path) = output {
                write(
                    path,
                    &format!("{}\n", serde_json::to_string_pretty(&report.library)?),
                )?;
            }
            Ok((
                json!({
                    "library": report.library, "issues": report.issues, "out": output,
                }),
                ok,
            ))
        }
        "export" => {
            let args = Args::parse(args, &["--to", "--out"], true)?;
            let format = args.required("--to")?;
            let library = read_library(args.file()?)?;
            require_version(&library)?;
            let data = match format {
                "fusion" => export_fusion(&library)?,
                "linuxcnc" => Value::String(export_linuxcnc(&library)?),
                "chipwise" => export_chipwise(&library)?,
                _ => return Err(Error::Invalid(format!("Unknown export format '{format}'."))),
            };
            let output = args.get("--out");
            if let Some(path) = output {
                let content = match &data {
                    Value::String(content) => content.clone(),
                    json => format!("{}\n", serde_json::to_string_pretty(json)?),
                };
                write(path, &content)?;
            }
            Ok((json!({"format": format, "data": data, "out": output}), true))
        }
        "validate" => {
            let args = Args::parse(args, &["--machine"], true)?;
            let input = read(args.file()?)?;
            let report = import_chipwise(&input)?;
            let mut issues = report.issues;
            if let Some(machine) = get_machine(&args)? {
                let machine_issues = validate_machine(&machine);
                if no_errors(&machine_issues) {
                    for tool in &report.library.tools {
                        let holder = report.library.holder_for(tool);
                        issues.extend(tool_fits_machine_with_holder(tool, holder, &machine));
                    }
                }
                issues.extend(machine_issues);
            }
            let ok = no_errors(&issues);
            Ok((json!({"issues": issues}), ok))
        }
        "query" => {
            let args = Args::parse(args, &["--feature", "--machine"], true)?;
            let feature: FeatureQuery = serde_json::from_str(args.required("--feature")?)?;
            feature.validate()?;
            let library = read_library(args.file()?)?;
            require_version(&library)?;
            let machine = get_machine(&args)?;
            if let Some(machine) = &machine {
                let issues = validate_machine(machine);
                if !no_errors(&issues) {
                    return Ok((
                        json!({"issues": issues, "candidates": [], "rejections": []}),
                        false,
                    ));
                }
            }
            let report = candidates(&library, &feature, machine.as_ref());
            Ok((serde_json::to_value(report)?, true))
        }
        "machines" => {
            let args = Args::parse(args, &["--dir"], false)?;
            let directory = args.get("--dir").unwrap_or(MACHINE_DIR);
            let machines = load_machines(Path::new(directory))?;
            let issues: Vec<_> = machines.iter().flat_map(validate_machine).collect();
            let ok = no_errors(&issues);
            Ok((json!({"machines": machines, "issues": issues}), ok))
        }
        "machine show" => {
            let args = Args::parse(args, &[], true)?;
            let machine = find_machine(args.file()?, Path::new(MACHINE_DIR))?;
            let issues = validate_machine(&machine);
            let ok = no_errors(&issues);
            Ok((json!({"machine": machine, "issues": issues}), ok))
        }
        "--help" | "-h" | "help" => Ok((json!({"commands": COMMANDS}), true)),
        _ => Err(Error::Invalid(format!(
            "Choose a command: {}. Use --help to list commands.",
            COMMANDS.join(", ")
        ))),
    }
}

fn no_errors(issues: &[Issue]) -> bool {
    issues.iter().all(|issue| issue.severity != Severity::Error)
}

fn get_machine(args: &Args) -> Result<Option<Machine>> {
    args.get("--machine")
        .map(|name| find_machine(name, Path::new(MACHINE_DIR)))
        .transpose()
}

fn require_version(library: &Library) -> Result<()> {
    if library.schema_version == SCHEMA_VERSION {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "Tool library version {} is unsupported.",
            library.schema_version
        )))
    }
}

fn read(path: &str) -> Result<String> {
    fs::read_to_string(path)
        .map_err(|error| Error::Invalid(format!("Could not read '{path}' ({error}).")))
}

fn read_library(path: &str) -> Result<Library> {
    Ok(serde_json::from_str(&read(path)?)?)
}

fn write(path: &str, content: &str) -> Result<()> {
    fs::write(path, content)
        .map_err(|error| Error::Invalid(format!("Could not write '{path}' ({error}).")))
}

struct Args {
    positional: Option<String>,
    options: HashMap<String, String>,
}

impl Args {
    fn parse(
        mut input: impl Iterator<Item = String>,
        allowed: &[&str],
        takes_positional: bool,
    ) -> Result<Self> {
        let mut parsed = Self {
            positional: None,
            options: HashMap::new(),
        };
        while let Some(arg) = input.next() {
            if arg.starts_with("--") {
                if !allowed.contains(&arg.as_str()) {
                    return Err(Error::Invalid(format!("Unknown option '{arg}'.")));
                }
                let value = input
                    .next()
                    .filter(|value| !value.starts_with("--"))
                    .ok_or_else(|| Error::Invalid(format!("Enter a value for {arg}.")))?;
                if parsed.options.insert(arg.clone(), value).is_some() {
                    return Err(Error::Invalid(format!("Use {arg} only once.")));
                }
            } else if !takes_positional || parsed.positional.replace(arg.clone()).is_some() {
                return Err(Error::Invalid(format!("Unexpected argument '{arg}'.")));
            }
        }
        Ok(parsed)
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.options.get(name).map(String::as_str)
    }

    fn required(&self, name: &str) -> Result<&str> {
        self.get(name)
            .ok_or_else(|| Error::Invalid(format!("Enter {name} and its value.")))
    }

    fn file(&self) -> Result<&str> {
        self.positional
            .as_deref()
            .ok_or_else(|| Error::Invalid("Enter an input file or machine name.".to_owned()))
    }
}
