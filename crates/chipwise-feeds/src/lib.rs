//! Pure, synchronous feeds and speeds calculations in millimetres, minutes,
//! newtons and kilowatts. Inputs are explicit snapshots: this crate never reads
//! machine files, tool catalogs or process-global configuration.
//!
//! A feasible modeled steady cut does not establish physical machining safety,
//! workholding capacity, transient engagement or entry-load validity. Diagnostic
//! fields retain those boundaries for adapters and user interfaces.
#![forbid(unsafe_code)]

pub mod calculator;
pub mod calibration;
pub mod coolant;
pub mod cut_profiles;
pub mod cutting_speed;
pub mod cycle_time;
pub mod drill_feeds;
pub mod engine;
pub mod explain;
pub mod facing_limits;
pub mod holemaking;
pub mod intent;
pub mod models;
pub mod operation_modes;
pub mod operations;
pub mod path_feed;
pub mod physics;
mod programmed;
pub mod ramp_feed;
pub mod reach;
pub mod surface_finish;
pub mod surface_rates;

pub use calculator::{
    calculate, resolve_defaults, CalculationOptions, CalculationOutcome, DefaultOptions,
    DefaultResolution,
};
pub use coolant::{
    coolant_effect, is_plastics, CoolantEffect, CoolantMode, CoolantNote, CoolantSeverity,
};
pub use cut_profiles::{
    calculate_profiled, calculate_profiled_with_cam_defaults, calculate_profiled_with_coolant,
    cut_load_fraction, cut_profile_catalog, plastic_finish_profile, resolve_cut_profile,
    ProfiledOptions, ProfiledOutcome,
};
pub use cutting_speed::{
    resolve_automatic_surface_speed, AutomaticSpeedOptions, AutomaticSpeedResolution,
};
pub use cycle_time::{
    estimate_cycle_time, ArcPlane, CycleTime, CycleTimeRequest, CycleTimeTotals, MachineKinematics,
    Motion, OperationCycleTime, Position, RapidRates,
};
pub use drill_feeds::{generic_drill_feed, DrillFeed};
pub use engine::{evaluate_cut, recommend_cut};
pub use explain::{explain_cut, ExplainRequest, Explanation, LimitKind};
pub use facing_limits::{resolve_facing_limits, FacingLimitInput, FacingLimitResolution};
pub use holemaking::{
    calculate_reaming, calculate_tapping, calculate_thread_milling, ReamingOptions, ReamingResult,
    TappingOptions, TappingResult, ThreadMillOptions, ThreadMillResult,
};
pub use intent::{
    apply_intent, calculate_with_intent, CutIntent, IntentAdjustment, IntentOutcome, IntentRequest,
};
pub use models::*;
pub use operation_modes::{
    operation_mode_capabilities, resolve_operation_mode, OperationModeInput,
    OperationModeResolution,
};
pub use operations::{dispatch, dispatch_result};
pub use programmed::{evaluate_programmed_cut, CommandStatus, ProgrammedCut};
pub use reach::{
    deflection_at_force, deflection_limited_engagement, reach_plan, DeflectionAtForceRequest,
    EngagementPlan, EngagementRequest, ForceDeflection, ReachPlan, ReachRequest, StickoutSeverity,
};
pub use surface_finish::{
    clamp_cut_for_ra, ra_for_stepover, stepover_for_ra, FinishSurface, RaClampRequest,
    RaClampResult, RaLimit, RaPrediction, RaPredictionRequest, RaRequest, RaResult, RaToolGeometry,
};
pub use surface_rates::{surface_rates, SurfaceRates, SurfaceRatesInput};
