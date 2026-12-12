use chipwise_feeds::{
    ProfileSnapshot,
    physics::{Contact, Limits, Motion},
};
use chipwise_loads::{Calculator, Policy, analyze, analyze_with_tools, plot};
use chipwise_toolpath::ToolpathDocument;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    process::ExitCode,
};

const HELP: &str =
    "chipwise-loads wall --profile FILE --stepdown MM --stepover MM --rpm RPM --feed MM/MIN
chipwise-loads path --profile FILE --stock FILE --path FILE [--tools FILE] [--plot NEW.html]

Both commands print JSON. Profile is a normalized Chipwise ProfileSnapshot.
Use path for milling and drilling. Wall requires a cylindrical edge.
Supply --tools with a serialized ToolTable to sweep explicit cutting profiles.
Options: --range NAME --min-chip MM --max-chip MM --max-force N
         --max-deflection MM --max-stress MPA --feed-cap MM/MIN
Use --max-chip and --feed-cap together to allow local feed increases.
Toolpath rates are advisory only. No changes are made to motion.";

struct Args(BTreeMap<String, String>);
impl Args {
    fn required(&mut self, key: &str) -> Result<String, String> {
        self.0.remove(key).ok_or_else(|| format!("missing {key}"))
    }
    fn number(&mut self, key: &str) -> Result<f64, String> {
        self.required(key)?
            .parse()
            .ok()
            .filter(|v: &f64| v.is_finite() && *v > 0.0)
            .ok_or_else(|| format!("{key} requires a positive finite number"))
    }
    fn optional(&mut self, key: &str) -> Result<Option<f64>, String> {
        self.0
            .contains_key(key)
            .then(|| self.number(key))
            .transpose()
    }
    fn file(&mut self, key: &str) -> Result<String, String> {
        let path = self.required(key)?;
        fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))
    }
    fn finish(self) -> Result<(), String> {
        if let Some(k) = self.0.keys().next() {
            return Err(format!("unexpected option {k}"));
        }
        Ok(())
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap_or_default();
    match mode.as_str() {
        "--help" | "-h" | "" => {
            println!("{HELP}");
            return Ok(());
        }
        "wall" | "path" => {}
        _ => return Err(HELP.into()),
    }
    let mut a = Args(BTreeMap::new());
    while let Some(k) = args.next() {
        let value = args
            .next()
            .filter(|s| !s.starts_with("--"))
            .ok_or_else(|| format!("missing value for {k}"))?;
        if a.0.insert(k.clone(), value).is_some() {
            return Err(format!("duplicate option {k}"));
        }
    }
    let profiles: ProfileSnapshot =
        serde_json::from_str(&a.file("--profile")?).map_err(|e| format!("profile: {e}"))?;
    let range = a.0.remove("--range");
    let policy = Policy {
        limits: Limits {
            min_chip_mm: a.optional("--min-chip")?,
            max_chip_mm: a.optional("--max-chip")?,
            max_force_n: a.optional("--max-force")?,
            max_deflection_mm: a.optional("--max-deflection")?,
            max_stress_mpa: a.optional("--max-stress")?,
        },
        feed_cap_mm_min: a.optional("--feed-cap")?,
    };
    let mut stdout = io::stdout().lock();
    if mode == "wall" {
        let calc = Calculator::new(&profiles, range.as_deref(), policy).map_err(|e| e.message)?;
        let depth_mm = a.number("--stepdown")?;
        let width_mm = a.number("--stepover")?;
        let motion = Motion {
            rpm: a.number("--rpm")?,
            center_mm_min: a.number("--feed")?,
        };
        a.finish()?;
        let reading = calc
            .evaluate(motion, Contact::StraightWall { width_mm, depth_mm })
            .map_err(|e| e.message)?;
        let result = serde_json::json!({
            "machine":profiles.machine.name,"tool":profiles.tool.name,"material":profiles.material.name,
            "stepdown_mm":depth_mm,"stepover_mm":width_mm,"rpm":motion.rpm,"feed_mm_min":motion.center_mm_min,
            "policy":calc.policy(),"reading":reading
        });
        serde_json::to_writer_pretty(&mut stdout, &result).map_err(|e| e.to_string())?;
    } else {
        let stock = serde_json::from_str(&a.file("--stock")?).map_err(|e| format!("stock: {e}"))?;
        let doc = ToolpathDocument::from_json_str(&a.file("--path")?).map_err(|e| e.to_string())?;
        let plot_path = a.0.remove("--plot");
        let tools = if a.0.contains_key("--tools") {
            Some(serde_json::from_str(&a.file("--tools")?).map_err(|e| format!("tools: {e}"))?)
        } else {
            None
        };
        a.finish()?;
        let report = match tools {
            Some(table) => {
                analyze_with_tools(&profiles, range.as_deref(), policy, &doc, stock, &table)
            }
            None => analyze(&profiles, range.as_deref(), policy, &doc, stock),
        }?
        .report;
        if let Some(path) = plot_path {
            fs::File::create_new(&path)
                .and_then(|mut f| f.write_all(plot::html(&report).as_bytes()))
                .map_err(|e| format!("{path}: {e}"))?;
        }
        serde_json::to_writer(&mut stdout, &report.with_summary()).map_err(|e| e.to_string())?;
    }
    writeln!(stdout).map_err(|e| e.to_string())
}
fn main() -> ExitCode {
    if let Err(e) = run() {
        eprintln!("chipwise-loads: {e}");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
