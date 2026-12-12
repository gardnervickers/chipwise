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

/// Adaptive Wavefront's PolygonFlow roughing with its default settings.
/// It is not a library strategy; no gate coupon of the library backs it.
pub const POLYGON_FLOW: ProviderClaims = ProviderClaims {
    provider: "Wavefront PolygonFlow default settings",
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
