//! A batch host that authors a job with the public Chipwise library.
//!
//! Give it a STEP file and the zero-based face slot of the pocket floor in
//! that import. The host translates the pick to an importer-issued face
//! reference, faces 2 mm of stock, and roughs only the selected pocket.
//! It records the stock between operations, verifies the NC and writes it.
//!
//! ```sh
//! mkdir -p out-dir
//! cargo run -p chipwise --example coupon -- cam/fixtures/coupons/pocket.step 14 out-dir
//! ```

use std::{fs, path::Path, sync::Arc};

use chipwise::{
    Document, Engine, EngineOptions, Error, Job, Part, PlanControl, PostRequest, Posted,
    SimControl, Verification,
    job::{OperationTargets, Setup, Stock, ToolSelection},
    stock::StockView,
};

/// Stock this host adds on top of the part, in millimetres.
pub const STOCK_TOP_MM: f64 = 2.0;

/// What one run made.
pub struct Run {
    pub document: Document,
    pub stock_after_facing: Arc<dyn StockView>,
    pub final_stock: Arc<dyn StockView>,
    pub verification: Verification,
    pub posted: Posted,
}

pub fn run(step: &[u8], name: &str, floor_face: usize) -> Result<Run, Error> {
    let part = Part::from_step(step)?;
    let floor = part.face_reference(floor_face).ok_or_else(|| {
        Error::InvalidJob(format!("Pocket floor face {floor_face} is unresolved."))
    })?;
    let setup = Setup {
        suggest: false,
        ..Setup::default()
    };
    let setup_id = setup.id.clone();
    let mut job = Job {
        stock: Stock::Relative {
            x_min: 0.0,
            x_max: 0.0,
            y_min: 0.0,
            y_max: 0.0,
            z_min: 0.0,
            z_max: STOCK_TOP_MM,
        },
        setups: vec![setup],
        tools: ToolSelection {
            restrict: true,
            allowed: vec!["em8".into()],
            ..ToolSelection::default()
        },
        ..Job::default()
    };
    job.step.filename = name.into();
    let facing = job
        .add_operation(
            "facing",
            &setup_id,
            Default::default(),
            None,
            Default::default(),
        )
        .map_err(Error::InvalidJob)?;
    let roughing = job
        .add_operation(
            "roughing",
            &setup_id,
            OperationTargets {
                face_references: vec![floor],
                ..OperationTargets::default()
            },
            Some(&facing),
            Default::default(),
        )
        .map_err(Error::InvalidJob)?;

    let document = Document::new(part, job);
    let engine = Engine::new(EngineOptions::default());
    let mut control = PlanControl::default();
    control.record_stock = true;
    control.keep_final_stock = true;
    let plan = engine.plan(&document, &control)?;
    let verification = engine.verify(&document, &plan, &SimControl::default())?;
    let posted = engine.post(&document, &plan, &verification, &PostRequest::default())?;
    if let Some(omitted) = posted
        .decisions
        .iter()
        .flat_map(|decision| &decision.operations)
        .find(|operation| operation.requested && !operation.emitted)
    {
        let name = if omitted.id == facing {
            "Facing"
        } else {
            "Pocket roughing"
        };
        let reason = omitted.reason.as_deref().unwrap_or("no motion was emitted");
        return Err(Error::Plan(format!("{name} was omitted: {reason}")));
    }
    let stock_after_facing = plan
        .stock_before(&roughing)
        .ok_or_else(|| Error::Plan("No stock checkpoint before pocket roughing.".into()))?;
    let final_stock = plan
        .final_stock()
        .ok_or_else(|| Error::Plan("No final stock checkpoint.".into()))?;
    Ok(Run {
        document,
        stock_after_facing,
        final_stock,
        verification,
        posted,
    })
}

#[allow(dead_code)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let (Some(step), Some(floor), Some(out), None) = (
        arguments.next(),
        arguments.next(),
        arguments.next(),
        arguments.next(),
    ) else {
        return Err("usage: coupon <part.step> <pocket-floor-face> <out-dir>".into());
    };
    let name = Path::new(&step)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("part.step");
    let run = run(&fs::read(&step)?, name, floor.parse()?)?;
    for simulation in run.verification.setups() {
        let removed: f64 = simulation.stock().removed_volume_by_line().values().sum();
        println!("{}: removed {removed:.0} mm3", simulation.setup());
    }
    for finding in run.verification.findings() {
        println!("{:?} {}", finding.severity, finding.text());
    }
    for file in &run.posted.files {
        fs::write(Path::new(&out).join(&file.name), &file.text)?;
        println!("wrote {}", file.name);
    }
    Ok(())
}
