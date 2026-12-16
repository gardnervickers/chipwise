//! Compose operation planners for one [Engine](crate::Engine).
//!
//! Start with [defaults], register a planner under an existing [OpKind], then
//! set [EngineOptions::strategies](crate::EngineOptions::strategies). Plain
//! [Registry::register] recomputes the operation. Opt into reuse only if
//! the implementation satisfies the corresponding registry contract.
//!
//! For a new generator with the same machining objective, pass
//! [StrategyInput::with_generator] to [builtin]. The replacement receives
//! [crate::intent::MachiningIntent] before the built-in constructs passes. It
//! supplies motion, feeds and spindle speed through the original [PlanChain].
//! [crate::Plan::intent] returns the objective retained for that candidate.
//!
//! A planner can also delegate to [builtin] with a wrapped [PlanChain] to change
//! one stage while retaining the operation's authored settings and linking.
//! Use [OpInput::with_pattern] to keep the operation’s geometry selection.
//! For a different surface, use [OpInput::with_frame] before replacing the
//! pattern. Express its region and depths in the new chart. The strategy
//! supplies the geometry and desired axes. The chain still checks the actual
//! machine motion, links, and removal against the current job.
//!
//! Each registered planner carries the gate evidence of that registration
//! ([Registry::evidence]). A provider declares its own observations with
//! [Strategy::evidence] or [Registry::declare_evidence]; registering a kind
//! again drops them, so a replacement never inherits another's claims.

pub use chipwise_cam::{
    engine::{
        Cell, Claim, Expect, NextPlanError as StrategyError, NextPlanInput as StrategyInput,
        NextPlanner as Strategy, NextRegistry as Registry, PlanChain, PlannedOperation,
        ProviderClaims, ProviderEvidence,
    },
    spec::{AxisMode, ChartKind, Machine, OpKind},
};
/// Kernel contracts used when implementing a custom strategy.
pub use chipwise_camcore::{axis, chart, link, pattern, pipeline, select};
pub use chipwise_geom as geom;
pub use chipwise_toolpath as toolpath;

pub use chipwise_camcore::{
    axis::AxisPolicy,
    chart::Chart,
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{OpInput, PlanError},
};

/// An independently editable copy of the workbench strategy configuration.
pub fn defaults() -> Registry {
    use chipwise_s5_adapter::{NativeAdapter, Settings};
    let mut registry = Registry::with_builtin_strategies();
    registry.register_recorded_strategy(
        OpKind::Roughing,
        NativeAdapter::built_in(Settings::default()),
        evidence::POLYGON_FLOW.provider,
    );
    // These gate coupons exercise the default Wavefront method only.
    registry
        .declare_evidence(OpKind::Roughing.as_str(), evidence::POLYGON_FLOW)
        .expect("roughing was just registered");
    registry
}

/// The default planner for a kind, even when the caller has replaced it.
pub fn builtin(kind: OpKind) -> &'static dyn Strategy {
    crate::plan::registry()
        .planner(kind.as_str())
        .expect("every operation kind has a built-in strategy")
}

pub mod boundary;
pub mod curvature;
pub mod evidence;
pub mod flank;
