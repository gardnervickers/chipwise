use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use chipwise_cam::{Job, Part, analyse_step};
use chipwise_cam_server::{plan_for_part, post_for_part, router, write_atomic};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "chipwise-cam",
    about = "Plan and check local STEP machining jobs"
)]
struct Cli {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Serve the CAM workbench and API on localhost.
    Serve {
        #[arg(long, default_value_t = 8790)]
        port: u16,
        #[arg(long)]
        open: bool,
        /// Save jobs to this directory.
        #[arg(long)]
        workspace: Option<PathBuf>,
    },
    /// Write the plan, operation outcomes and export eligibility as JSON.
    Plan {
        step: PathBuf,
        #[arg(long)]
        job: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    /// Export a checked file or one file per setup to a directory.
    Post {
        step: PathBuf,
        #[arg(long)]
        job: PathBuf,
        #[arg(long)]
        post: Option<String>,
        #[arg(long)]
        out: PathBuf,
    },
}

fn read_job(step: &Path, job: &Path) -> Result<(Part, String, Job), Box<dyn Error>> {
    let filename = step
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("Expected a UTF-8 STEP filename")?;
    let job = serde_json::from_slice(&fs::read(job)?)?;
    let part = analyse_step(&fs::read(step)?)?;
    Ok((part, filename.into(), job))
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

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    match Cli::parse().action {
        Action::Serve {
            port,
            open,
            workspace,
        } => {
            let routes = router(workspace)?;
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
            let url = format!("http://{}", listener.local_addr()?);
            println!("Chipwise CAM at {url}");
            if open {
                open_browser(&url);
            }
            axum::serve(listener, routes).await?;
        }
        Action::Plan { step, job, out } => {
            let (part, filename, job) = read_job(&step, &job)?;
            let planned = plan_for_part(&part, &filename, job)?;
            write_atomic(&out, &serde_json::to_vec_pretty(&planned)?)?;
        }
        Action::Post {
            step,
            job,
            post,
            out,
        } => {
            let (part, filename, mut job) = read_job(&step, &job)?;
            if let Some(post) = post {
                job.postprocessor = post;
            }
            let files = post_for_part(&part, &filename, job)?.files;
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
