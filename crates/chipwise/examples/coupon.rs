//! A second host of the library, unlike the workbench: one batch run with
//! no session, no proposals shown to anyone and no web shapes.
//!
//! It takes a STEP file and sets the job up through the configuration layer
//! the workbench also uses: one setup top face up, 2 mm of stock on top, a
//! facing and a roughing toolpath. It replays the posted program against the
//! stock, prints what the replay found and writes the NC file.
//!
//! ```text
//! cargo run -p chipwise --example coupon -- part.step out-dir
//! ```

use std::{error::Error, fs, path::Path};

use chipwise::{
    Document, Engine, EngineOptions, Part, PlanControl, PostRequest, ProgramFile, SimControl,
    Verification, config::Draft,
};
use serde_json::json;

/// The toolpaths this host makes.
const KINDS: [&str; 2] = ["facing", "roughing"];

/// Stock this host leaves on top of the part, in millimetres.
pub const STOCK_TOP_MM: f64 = 2.0;

/// What one run made.
pub struct Run {
    pub document: Document,
    pub verification: Verification,
    pub files: Vec<ProgramFile>,
}

pub fn run(step: &[u8], name: &str) -> Result<Run, chipwise::Error> {
    let engine = Engine::new(EngineOptions::default());
    let part = Part::from_step(step)?;
    // The host says how the part is held, one setup top face up, and how
    // much stock is on top, as settings. Nothing is planned for faces it
    // did not ask for.
    let mut draft = Draft::new(name, part.sha256());
    config(draft.add_setup("top", None))?;
    draft.every_face = false;
    config(draft.edit(
        "settings",
        None,
        &json!({"stock":{"top":STOCK_TOP_MM}}),
        None,
        part.inner(),
    ))?;
    // The first plan lists the operations the setup's features offer. This
    // host deletes all but two of them, as an operator would.
    let offered = engine.plan(
        &Document::new(part.clone(), config(draft.prepare(part.inner()))?),
        &PlanControl::default(),
    )?;
    draft.reconcile(offered.planned());
    let others: Vec<_> = draft
        .engine
        .operations
        .iter()
        .filter(|operation| !KINDS.contains(&operation.kind.as_str()))
        .map(|operation| operation.id.clone())
        .collect();
    for id in others {
        config(draft.edit("delete", Some(&id), &json!({}), None, part.inner()))?;
    }
    let document = Document::new(part.clone(), config(draft.prepare(part.inner()))?);
    let plan = engine.plan(&document, &PlanControl::default())?;
    let verification = engine.verify(&document, &plan, &SimControl::default())?;
    let files = engine
        .post(&document, &plan, &verification, &PostRequest::default())?
        .files;
    Ok(Run {
        document,
        verification,
        files,
    })
}

/// A settings edit the configuration layer refused.
fn config<T>(result: Result<T, String>) -> Result<T, chipwise::Error> {
    result.map_err(chipwise::Error::InvalidJob)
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
