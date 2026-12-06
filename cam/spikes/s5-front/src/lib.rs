//! Adaptive Wavefront: stock certification and the prepared native roughing planner.
#![cfg(feature = "prepared-native")]

mod certification;
#[path = "plan/entry/clearance.rs"]
mod clearance;
mod native;
mod plan;
mod polygon_flow;
mod section;
mod tolerance;

pub use clearance::{ClearedColumns, PostedModel};
pub use native::{LevelPlanner, LoadControl, NativeAdapter, Settings};
pub use plan::Planned;
pub use polygon_flow::{ClassicFlow, PolygonFlow};
pub use section::{LeadTag, Level, MoveKind, PassFamily, PassTag, PathPoint, Point, Section};
pub use tolerance::POSTED_TOLERANCE_MM;
