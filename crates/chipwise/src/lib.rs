//! The Chipwise CAM library a host links and drives in process.
//!
//! One module per layer; each layer's types are usable without the layers
//! above it. The workbench server is one client of this crate.
//!
//! ```no_run
//! use chipwise::{Document, Engine, EngineOptions, Job, Part, PlanControl};
//! # fn main() -> Result<(), chipwise::Error> {
//! # let bytes = Vec::new();
//! let engine = Engine::new(EngineOptions::default());
//! let document = Document::new(Part::from_step(&bytes)?, Job::default());
//! let plan = engine.plan(&document, &PlanControl::default())?;
//! let verification = engine.verify(&document, &plan, &Default::default())?;
//! for finding in verification.findings() {
//!     println!("{}", finding.text());
//! }
//! let posted = engine.post(&document, &plan, &verification, &Default::default())?;
//! # drop(posted);
//! # Ok(())
//! # }
//! ```

pub mod brep;
pub mod config;
pub mod error;
pub mod finishing;
pub mod job;
pub mod machines;
pub mod output;
pub mod plan;
pub mod release;
pub mod stock;
pub mod strategy;
mod threads;
pub mod verify;
// Program assembly and posting as the server calls them today. The typed
// surface over them comes with the replay.
#[doc(hidden)]
pub mod frame;
#[doc(hidden)]
pub mod mesh;
#[doc(hidden)]
pub mod post;
#[doc(hidden)]
pub mod program;
#[doc(hidden)]
pub mod replay;
#[doc(hidden)]
pub mod setup_context;

pub use chipwise_cam::{freeform, intent};
pub use chipwise_finding::Finding;
pub use error::Error;
pub use job::{Document, Job, Part, Rev};
pub use output::{HeldSetup, PostRequest, Posted, ProgramFile};
pub use plan::{
    CancellationToken, DraftGeometry, Engine, EngineOptions, Plan, PlanBuilt, PlanControl, Progress,
};
pub use verify::{SimControl, Simulation, Verification};
