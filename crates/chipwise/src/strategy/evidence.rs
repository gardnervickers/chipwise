//! Gate evidence for the planners [defaults](super::defaults) registers
//! beyond the built-in library strategies.
//!
//! Each claim is what the planner did in the public [Engine](crate::Engine)
//! with the default registry, planned and lowered on small coupons for one
//! chart, axis mode and machine profile. `tests/provider_capabilities.rs`
//! observes every cell again and fails if any claim differs. Like the
//! library claims, a pass covers those coupons only.

use super::{
    AxisMode::Fixed,
    ChartKind::{Plane, Tilted},
    Expect::{Pass, RefuseCode},
    Machine::{Xyz, XyzaTable, XyzacTableTable},
    ProviderClaims,
};

/// The native Adaptive Roughing provider has its own gate coupons.
pub const ADAPTIVE_ROUGHING: ProviderClaims = ProviderClaims {
    provider: chipwise_cam::spec::adaptive::LABEL,
    claims: &[
        (Plane, Fixed, Xyz, Pass),
        (Plane, Fixed, XyzaTable, Pass),
        (Plane, Fixed, XyzacTableTable, Pass),
        // A 3-axis machine cannot hold the tool off its spindle axis.
        (Tilted, Fixed, Xyz, RefuseCode("plan.invalid_input")),
        (Tilted, Fixed, XyzaTable, Pass),
        (Tilted, Fixed, XyzacTableTable, Pass),
    ],
};
