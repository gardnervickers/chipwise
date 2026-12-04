//! Preview-only adaptive adapter pinned from the S5 spike.
#![cfg(feature = "prepared-native")]
// The spike retains alternate planning approaches for comparison.
#![allow(dead_code)]

#[path = "plan/entry/clearance.rs"]
mod clearance;
mod eval;
mod native;
mod plan;
mod section;
mod tolerance;

pub use clearance::{ClearedColumns, PostedModel};
pub use native::{LevelPlanner, LoadControl, NativeAdapter, Settings, Wavefront};
pub use plan::Planned;
pub use section::{LeadTag, Level, MoveKind, PassFamily, PassTag, PathPoint, Point, Section};
pub use tolerance::POSTED_TOLERANCE_MM;

fn write_json(path: &std::path::Path, value: &impl serde::Serialize) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|error| error.to_string())?;
    serde_json::to_writer(std::io::BufWriter::new(file), value).map_err(|error| error.to_string())
}

// The app preset is explicit. Spike-only environment experiments and
// diagnostic destinations have no effect on a registered planner.
fn spike_flag(_name: &str) -> Option<std::ffi::OsString> {
    None
}
