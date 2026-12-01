//! CPU backend selection for ordered contact batches.
//!
//! Locators and scenes own backend selection. Operation strategies submit
//! independent queries in input order and get the same order of exact results.
//! The SIMD backend tests packets of triangle bounds in structure-of-arrays
//! storage. Within each query, the CPU visits survivors in the original
//! order and owns validation, witnesses, tie-breaking, and error reporting.
//!
//! A GPU backend can upload the geometry bounds and flat query components
//! (guide/tip, axis, projection direction, interval) in separate buffers.
//! It can return an ordered keep mask per query and candidate packet. Any
//! float conversion and arithmetic must widen bounds, keeping uncertain
//! lanes, including lanes whose validation could fail. Typical WGSL f32
//! arithmetic cannot reproduce the f64 contact predicates. Even with f64,
//! preserving expression order and rounding across devices is required.
//! The CPU replays the exact filter and refinement on survivors, including
//! the same state-dependent pruning, before it emits reports.

use pulp::Arch;

/// Execution policy for contact batches over a prepared locator or scene.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ContactBackend {
    /// Run the original scalar candidate predicates and exact refinement.
    Scalar,
    /// Use runtime-detected SIMD where available and the scalar path elsewhere.
    #[default]
    Simd,
}

impl ContactBackend {
    /// Number of f64 lanes in the available backend, including scalar fallback.
    pub fn lanes(self) -> usize {
        use pulp::{Simd, WithSimd};

        struct Width;
        impl WithSimd for Width {
            type Output = usize;
            fn with_simd<S: Simd>(self, _: S) -> usize {
                S::F64_LANES
            }
        }
        self.arch().dispatch(Width)
    }

    pub(crate) fn arch(self) -> Arch {
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        if self == Self::Simd {
            return Arch::new();
        }
        Arch::Scalar
    }

    pub(crate) fn from_bvh(bvh: &chipwise_geom::Bvh<'_>) -> Self {
        if bvh.simd_candidates_enabled() {
            Self::Simd
        } else {
            Self::Scalar
        }
    }
}
