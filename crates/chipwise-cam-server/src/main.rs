use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use chipwise_cam::{
    Job, Part, StepReference, analyse_step_product, analyse_step_product_with_mesh_limit,
};
use chipwise_cam_server::{
    plan_for_part, post_for_part, post_job_file_for_part, read_job_file, router_with_event_log,
    write_aligned_job_parts, write_atomic,
};
use clap::{Parser, Subcommand};

const DEFAULT_JOB_HELP: &str = "Path to a Chipwise job JSON file. If omitted, use 6061 aluminum, \
    the generic LinuxCNC mill profile, stock extending 2 mm on each X/Y side and 1 mm on each \
    Z side of the part, automatic setups starting from the top, and the LinuxCNC post.";

#[derive(Parser)]
#[command(
    name = "chipwise-cam",
    about = "Plan and check local STEP machining jobs",
    long_about = "Plan and check local machining jobs from STEP models. Use a saved job JSON \
        file to configure the job, or omit --job to use the built-in defaults.",
    after_long_help = "Examples:\n  chipwise-cam plan bracket.step --out bracket-plan.json\n  \
        chipwise-cam post bracket.step --out bracket.ngc"
)]
struct Cli {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Serve the CAM workbench and API on localhost.
    Serve {
        #[arg(long, default_value_t = 8737)]
        port: u16,
        #[arg(long, default_value = "127.0.0.1", value_parser = ["127.0.0.1", "localhost"])]
        host: String,
        #[arg(long)]
        open: bool,
        /// Save jobs to this directory.
        #[arg(long)]
        workspace: Option<PathBuf>,
        /// Write session event logs here. Use "off" to disable. Overrides CHIPWISE_CAM_EVENT_LOG_DIR.
        #[arg(long, value_name = "DIR")]
        event_log_dir: Option<PathBuf>,
    },
    /// Write the plan, operation outcomes and export eligibility as JSON.
    #[command(
        long_about = "Plan machining operations for a STEP part and write the job, operation \
            outcomes, and export eligibility as JSON.",
        after_long_help = "Examples:\n  chipwise-cam plan bracket.step --out bracket-plan.json\n  \
            chipwise-cam plan bracket.step --job bracket.job.json --out bracket-plan.json"
    )]
    Plan {
        /// Input part model in .step or .stp format.
        step: PathBuf,
        /// Job JSON file. Omit to use the default job.
        #[arg(long, value_name = "JOB_JSON", long_help = DEFAULT_JOB_HELP)]
        job: Option<PathBuf>,
        /// Destination file for the plan JSON.
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
    },
    /// Write work-frame part STLs and setup metadata for posted stock replay.
    AlignedPart {
        /// Input part model in .step or .stp format.
        step: PathBuf,
        /// Job JSON file, including a saved workbench job.
        #[arg(long, value_name = "JOB_JSON")]
        job: PathBuf,
        /// Destination directory for the setup STLs and alignment.json.
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
    },
    /// Export a checked file or one file per setup to a directory.
    #[command(
        long_about = "Plan a STEP machining job, replay each setup program and export \
            controller programs with the selected postprocessor. Findings that block \
            export in the workbench block it here, with the same reasons.",
        after_long_help = "Examples:\n  chipwise-cam post bracket.step --out bracket.ngc\n  \
            chipwise-cam post bracket.step --job bracket.job.json --post linuxcnc --out ./programs/"
    )]
    Post {
        /// Input part model in .step or .stp format.
        step: PathBuf,
        /// Job JSON file. Omit to use the default job.
        #[arg(long, value_name = "JOB_JSON", long_help = DEFAULT_JOB_HELP)]
        job: Option<PathBuf>,
        /// Override the job's postprocessor ID (linuxcnc for a default job).
        #[arg(long, value_name = "ID")]
        post: Option<String>,
        /// Destination file for one program or an existing directory for setup programs.
        #[arg(long, value_name = "FILE_OR_DIR")]
        out: PathBuf,
    },
}

fn read_part(step: &Path, job: Option<&[u8]>) -> Result<(Part, String), Box<dyn Error>> {
    let filename = step
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("Expected a UTF-8 STEP filename")?;
    // Load the product named by the saved job before interpreting its picks.
    // The versioned reader still validates the complete job against that part.
    let file = job
        .map(serde_json::from_slice::<serde_json::Value>)
        .transpose()?;
    let reference = file.as_ref().and_then(|file| {
        let job = if file["engine"].is_object() {
            &file["engine"]
        } else {
            file
        };
        job.get("step").filter(|step| !step.is_null())
    });
    let product = reference
        .and_then(|step| step["product"].as_u64())
        .map(usize::try_from)
        .transpose()?;
    let mesh_limit = reference
        .and_then(|step| step.get("mesh_limit_mm"))
        .filter(|limit| !limit.is_null())
        .map(|limit| serde_json::from_value::<f64>(limit.clone()))
        .transpose()?;
    StepReference::validate_mesh_limit(mesh_limit)?;
    let bytes = fs::read(step)?;
    let part = match mesh_limit {
        Some(limit) => analyse_step_product_with_mesh_limit(&bytes, product, limit)?,
        None => analyse_step_product(&bytes, product)?,
    };
    Ok((part, filename.into()))
}

fn open_browser(url: &str) {
    let command = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(error) = Command::new(command).arg(url).spawn() {
        eprintln!("Open {url} in a browser ({command}: {error})");
    }
}

// Planning runs on the runtime's blocking threads. A stack overflow aborts
// the whole server with every open job, so they get room to spare over the
// 2 MiB default; the reservation is virtual until touched.
const WORKER_STACK_BYTES: usize = 32 * 1024 * 1024;

fn main() -> Result<(), Box<dyn Error>> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(WORKER_STACK_BYTES)
        .build()?
        .block_on(run())
}

async fn run() -> Result<(), Box<dyn Error>> {
    match Cli::parse().action {
        Action::Serve {
            port,
            host,
            open,
            workspace,
            event_log_dir,
        } => {
            let routes = router_with_event_log(workspace, event_log_dir)?;
            let listener = tokio::net::TcpListener::bind((host.as_str(), port)).await?;
            let url = format!("http://{}", listener.local_addr()?);
            println!("Chipwise CAM at {url}");
            if open {
                open_browser(&url);
            }
            axum::serve(listener, routes).await?;
        }
        Action::Plan { step, job, out } => {
            let job = job.map(fs::read).transpose()?;
            let (part, filename) = read_part(&step, job.as_deref())?;
            let job = match job {
                Some(bytes) => read_job_file(&part, &bytes)?,
                None => Job::default(),
            };
            let planned = plan_for_part(&part, &filename, job)?;
            write_atomic(&out, &serde_json::to_vec_pretty(&planned)?)?;
        }
        Action::AlignedPart { step, job, out } => {
            let job = fs::read(job)?;
            let (part, filename) = read_part(&step, Some(&job))?;
            write_aligned_job_parts(&part, &filename, &job, &out)?;
        }
        Action::Post {
            step,
            job,
            post,
            out,
        } => {
            let job = job.map(fs::read).transpose()?;
            let (part, filename) = read_part(&step, job.as_deref())?;
            let posted = match job {
                Some(bytes) => post_job_file_for_part(&part, &filename, &bytes, post.as_deref())?,
                None => {
                    let mut job = Job::default();
                    if let Some(post) = post {
                        job.postprocessor = post;
                    }
                    post_for_part(&part, &filename, job)?
                }
            };
            // What the program was posted past, one line each.
            for warning in &posted.warnings {
                eprintln!("warning: {warning}");
            }
            let files = posted.files;
            if out.is_dir() {
                for file in files {
                    write_atomic(&out.join(file.name), file.text.as_bytes())?;
                }
            } else if let [file] = files.as_slice() {
                write_atomic(&out, file.text.as_bytes())?;
            } else {
                return Err(
                    "For several setup programs, --out must be an existing directory".into(),
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_and_post_accept_an_omitted_job() {
        let plan = Cli::try_parse_from([
            "chipwise-cam",
            "plan",
            "bracket.step",
            "--out",
            "bracket-plan.json",
        ])
        .unwrap();
        assert!(matches!(plan.action, Action::Plan { job: None, .. }));

        let post = Cli::try_parse_from([
            "chipwise-cam",
            "post",
            "bracket.step",
            "--out",
            "bracket.ngc",
        ])
        .unwrap();
        assert!(matches!(
            post.action,
            Action::Post {
                job: None,
                post: None,
                ..
            }
        ));
    }
}
