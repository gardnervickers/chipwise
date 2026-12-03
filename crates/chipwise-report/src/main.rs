use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chipwise_report::{
    build_model, render_html, render_json, render_text, ReportInput, SheetModel,
};
use lexopt::prelude::*;
use serde::de::DeserializeOwned;

const USAGE: &str = "\
Usage: chipwise-report setup-sheet --job FILE --out DIR [OPTIONS]
       chipwise-report setup-sheet --server URL --job-id ID --out DIR [OPTIONS]

  --post FILE           Saved post result (local mode)
  --program FILE        Posted NC for readback when metadata is missing (repeatable)
  --verify FILE         Saved verification result (local mode)
  --tools FILE          Saved tool library (local mode)
  --machines FILE       Machine library
  --materials FILE      Material library
  --generated-at TIME   Timestamp as it should appear on the sheet
  --format LIST         Comma-separated formats (default: html,txt,json)
  --post-now            POST the server job before rendering
  -h, --help            Show this help";

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Default)]
struct Args {
    job: Option<PathBuf>,
    post: Option<PathBuf>,
    programs: Vec<PathBuf>,
    verify: Option<PathBuf>,
    tools: Option<PathBuf>,
    machines: Option<PathBuf>,
    materials: Option<PathBuf>,
    generated_at: String,
    out: Option<PathBuf>,
    formats: Option<Vec<Format>>,
    server: Option<String>,
    job_id: Option<String>,
    post_now: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Html,
    Text,
    Json,
}

impl Format {
    const ALL: [Self; 3] = [Self::Html, Self::Text, Self::Json];

    fn parse(value: OsString) -> Result<Vec<Self>> {
        let mut formats = Vec::new();
        for format in string(value)?.split(',') {
            let format = match format.trim() {
                "html" => Self::Html,
                "txt" => Self::Text,
                "json" => Self::Json,
                other => {
                    return Err(format!(
                        "unknown output format {other:?}; expected html, txt, or json"
                    )
                    .into())
                }
            };
            if !formats.contains(&format) {
                formats.push(format);
            }
        }
        Ok(formats)
    }

    fn output(self, model: &SheetModel) -> (&'static str, String) {
        match self {
            Self::Html => ("html", render_html(model)),
            Self::Text => ("txt", render_text(model)),
            Self::Json => ("json", render_json(model)),
        }
    }
}

fn string(value: OsString) -> Result<String> {
    value
        .into_string()
        .map_err(|_| "expected a UTF-8 argument".into())
}

fn parse_args() -> Result<Option<Args>> {
    let mut parser = lexopt::Parser::from_env();
    match parser.next()? {
        Some(Value(value)) if value == "setup-sheet" => {}
        None | Some(Short('h') | Long("help")) => return Ok(None),
        Some(argument) => return Err(argument.unexpected().into()),
    }
    let mut args = Args::default();
    while let Some(argument) = parser.next()? {
        match argument {
            Long("job") => args.job = Some(parser.value()?.into()),
            Long("post") => args.post = Some(parser.value()?.into()),
            Long("program") => args.programs.push(parser.value()?.into()),
            Long("verify") => args.verify = Some(parser.value()?.into()),
            Long("tools") => args.tools = Some(parser.value()?.into()),
            Long("machines") => args.machines = Some(parser.value()?.into()),
            Long("materials") => args.materials = Some(parser.value()?.into()),
            Long("generated-at") => args.generated_at = string(parser.value()?)?,
            Long("out") => args.out = Some(parser.value()?.into()),
            Long("format") => args.formats = Some(Format::parse(parser.value()?)?),
            Long("server") => args.server = Some(string(parser.value()?)?),
            Long("job-id") => args.job_id = Some(string(parser.value()?)?),
            Long("post-now") => args.post_now = true,
            Short('h') | Long("help") => return Ok(None),
            _ => return Err(argument.unexpected().into()),
        }
    }
    Ok(Some(args))
}

fn json_file<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("{}: {error}", path.display()).into())
}

fn optional_file<T: DeserializeOwned>(path: Option<&Path>) -> Result<Option<T>> {
    path.map(json_file).transpose()
}

fn json_response<T: DeserializeOwned>(
    response: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    url: &str,
) -> Result<Option<T>> {
    let mut response = response.map_err(|error| format!("{url}: {error}"))?;
    if response.status().as_u16() == 404 {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(format!("{url}: HTTP {}", response.status()).into());
    }
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|error| format!("{url}: {error}"))?;
    serde_json::from_str(&body)
        .map(Some)
        .map_err(|error| format!("{url}: {error}").into())
}

fn get<T: DeserializeOwned>(agent: &ureq::Agent, url: &str) -> Result<Option<T>> {
    json_response(agent.get(url).call(), url)
}

fn server_input(server: &str, args: &Args) -> Result<ReportInput> {
    if args.job.is_some() || args.verify.is_some() || args.tools.is_some() || args.post.is_some() {
        return Err("--server cannot be combined with --job, --post, --verify, or --tools".into());
    }
    let id = args
        .job_id
        .as_deref()
        .filter(|id| !matches!(*id, "" | "." | ".."))
        .ok_or("--server requires --job-id ID")?;
    let server = server.trim_end_matches('/');
    if !server.starts_with("http://") {
        return Err("--server requires an http:// URL".into());
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into();
    let id = chipwise_report::input::encode_segment(id);
    let url = format!("{server}/api/jobs/{id}");
    let job: chipwise_report::input::Job =
        get(&agent, &url)?.ok_or_else(|| format!("{url}: job not found"))?;
    let verify = get(&agent, &format!("{url}/verify"))?;
    let tools = get(&agent, &format!("{server}/api/tools"))?.unwrap_or_default();
    let post = if args.post_now {
        let post_url = format!("{url}/post");
        let request = agent
            .post(&post_url)
            .header("Content-Type", "application/json")
            .send(job.post_request().to_string());
        json_response(request, &post_url)?
    } else {
        None
    };
    Ok(ReportInput {
        job,
        post,
        verify,
        tools,
        ..ReportInput::default()
    })
}

fn local_input(args: &Args) -> Result<ReportInput> {
    if args.post_now || args.job_id.is_some() {
        return Err("--post-now and --job-id require --server".into());
    }
    let path = args
        .job
        .as_deref()
        .ok_or("--job FILE or --server URL is required")?;
    Ok(ReportInput {
        job: json_file(path)?,
        post: optional_file(args.post.as_deref())?,
        verify: optional_file(args.verify.as_deref())?,
        tools: optional_file(args.tools.as_deref())?.unwrap_or_default(),
        ..ReportInput::default()
    })
}

fn run() -> Result<()> {
    let Some(args) = parse_args()? else {
        println!("{USAGE}");
        return Ok(());
    };
    let out = args.out.as_deref().ok_or("--out DIR is required")?;
    let machines = optional_file(args.machines.as_deref())?.unwrap_or_default();
    let materials = optional_file(args.materials.as_deref())?.unwrap_or_default();
    let mut input = match &args.server {
        Some(server) => server_input(server, &args)?,
        None => local_input(&args)?,
    };
    input.machines = machines;
    input.materials = materials;
    input.generated_at = args.generated_at;
    for path in &args.programs {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("{}: expected a UTF-8 program filename", path.display()))?;
        let text =
            fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        if input.programs.insert(name.into(), text).is_some() {
            return Err(format!("duplicate --program filename {name:?}").into());
        }
    }
    let model = build_model(&input);
    let stem = if model.stem.is_empty() {
        "job"
    } else {
        &model.stem
    };
    fs::create_dir_all(out).map_err(|error| format!("{}: {error}", out.display()))?;
    for format in args.formats.as_deref().unwrap_or(&Format::ALL) {
        let (ext, text) = format.output(&model);
        let path = out.join(format!("{stem}-setup-sheet.{ext}"));
        fs::write(&path, text).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("chipwise-report: {error}");
        std::process::exit(1);
    }
}
