//! A second host of the library, unlike the workbench: one batch run with
//! no session, no proposals shown to anyone and no web shapes.
//!
//! It takes a STEP file, keeps a facing and a roughing toolpath, replays the
//! posted program against the stock, prints what the replay found and writes
//! the NC file.
//!
//! ```text
//! cargo run -p chipwise-doc --example coupon -- part.step out-dir
//! ```

use std::{error::Error, fs, path::Path};

use chipwise_doc::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, PostRequest, ProgramFile, SimControl,
    Verification,
};

/// The toolpaths this host makes.
const KINDS: [&str; 2] = ["facing", "roughing"];

/// What one run made.
pub struct Run {
    pub verification: Verification,
    pub files: Vec<ProgramFile>,
}

pub fn run(step: &[u8], name: &str) -> Result<Run, chipwise_doc::Error> {
    let engine = Engine::new(EngineOptions::default());
    let mut job = Job::default();
    job.step.filename = name.to_owned();
    let mut document = Document::new(Part::from_step(step)?, job);
    // The first plan resolves the job: its setups and the operations the
    // part offers. This host keeps two of them.
    let offered = engine.plan(&document, &PlanControl::default())?;
    document.edit(|job| {
        *job = offered.job().clone();
        for operation in &mut job.operations {
            operation.enabled &= KINDS.contains(&operation.kind.as_str());
        }
    });
    let plan = engine.plan(&document, &PlanControl::default())?;
    let verification = engine.verify(&document, &plan, &SimControl::default())?;
    let files = engine.post(&document, &plan, &verification, &PostRequest::default())?;
    Ok(Run {
        verification,
        files,
    })
}

#[allow(dead_code)]
fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args().skip(1);
    let (Some(step), Some(out)) = (arguments.next(), arguments.next()) else {
        return Err("usage: coupon <part.step> <out-dir>".into());
    };
    let name = Path::new(&step)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("part.step");
    let run = run(&fs::read(&step)?, name)?;
    for simulation in run.verification.setups() {
        let removed: f64 = simulation.stock().removed_volume_by_line().values().sum();
        println!("{}: removed {removed:.0} mm3", simulation.setup());
    }
    for finding in run.verification.findings() {
        println!("{:?} {}", finding.severity, finding.text());
    }
    for file in &run.files {
        fs::write(Path::new(&out).join(&file.name), &file.text)?;
        println!("wrote {}", file.name);
    }
    Ok(())
}
