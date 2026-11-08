//! Pure, synchronous feeds and speeds calculations in millimetres, minutes,
//! newtons and kilowatts. Inputs are explicit snapshots: this crate never reads
//! machine files, tool catalogs or process-global configuration.
//!
//! A feasible modeled steady cut does not establish physical machining safety,
//! workholding capacity, transient engagement or entry-load validity. Diagnostic
//! fields retain those boundaries for adapters and user interfaces.

pub mod calculator;
pub mod cut_profiles;
pub mod cutting_speed;
pub mod drill_feeds;
pub mod engine;
pub mod facing_limits;
pub mod holemaking;
pub mod models;
pub mod operation_modes;
pub mod operations;
pub mod path_feed;
pub mod ramp_feed;

pub use calculator::{
    calculate, resolve_defaults, CalculationOptions, CalculationOutcome, DefaultOptions,
    DefaultResolution,
};
pub use cut_profiles::{
    calculate_profiled, cut_load_fraction, cut_profile_catalog, resolve_cut_profile,
    ProfiledOptions, ProfiledOutcome,
};
pub use cutting_speed::{
    resolve_automatic_surface_speed, AutomaticSpeedOptions, AutomaticSpeedResolution,
};
pub use drill_feeds::{generic_drill_feed, DrillFeed};
pub use engine::{evaluate_cut, recommend_cut};
pub use facing_limits::{resolve_facing_limits, FacingLimitInput, FacingLimitResolution};
pub use holemaking::{
    calculate_reaming, calculate_tapping, calculate_thread_milling, ReamingOptions, ReamingResult,
    TappingOptions, TappingResult, ThreadMillOptions, ThreadMillResult,
};
pub use models::*;
pub use operation_modes::{
    operation_mode_capabilities, resolve_operation_mode, OperationModeInput,
    OperationModeResolution,
};
pub use operations::{dispatch, dispatch_result};
