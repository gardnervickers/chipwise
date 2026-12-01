//! CPU backend selection for ordered contact batches.
//!
//! Locators and scenes own backend selection. Operation strategies submit
//! independent queries in input order and get the same order of exact results.
//! The SIMD backend tests packets of triangle bounds in structure-of-arrays
//! storage. Within each query, the CPU visits survivors in the original
//! order and owns validation, witnesses, tie-breaking, and error reporting.
//!
//! A device implementation can implement [`crate::CandidateCull`], upload the
//! flat geometry and query buffers, and return ordered candidate slots.
//! The common CPU path rechecks surviving lanes in f64. Device arithmetic
//! must keep uncertain lanes, including those affected by conversion or
//! rounding. Exact searches and error reporting stay on the CPU.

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
