//! Bracket transitions along straight cutting edges. A floor may be
//! below the first midpoint, even when it spans several stock cells.
use super::{Prepared, Ring};
use chipwise_geom::Vec3;

impl Prepared {
    pub(super) fn extra_rings(&self) -> usize {
        let available = (2_000_000 / self.angles.len().max(1)).min(16_384);
        available
            .saturating_sub(self.rings.len())
            .min(8)
            .min(self.rings.len())
    }

    pub(super) fn pose_budget(&self) -> usize {
        (self.rings.len() + self.extra_rings()).max(1) * self.angles.len()
    }
}

impl Ring {
    /// One split per original band. Probe just inside both edges to avoid
    /// counting boundary tangencies. Recompute all angles on both children.
    pub(super) fn split_at_transition(
        self,
        angles: &[(f64, f64, f64)],
        leading: impl Fn(f64, f64) -> Option<Vec3>,
        occupied: impl Fn(f64, f64, Vec3) -> bool,
    ) -> Option<[Self; 2]> {
        let [lo, hi] = self.axial;
        let [r0, r1] = self.radial;
        let radius = |z| r0 + (r1 - r0) * ((z - lo) / (hi - lo));
        let inset = (hi - lo) * 1e-5;
        // Start near the feed direction. Check every sector at the base
        // of a straight edge, where a shallow cut may also be narrow.
        let stride = if self.straight_edge.is_some_and(|edge| edge[0] == lo) {
            1
        } else {
            angles.len().div_ceil(12)
        };
        for i in (0..angles.len()).step_by(stride) {
            let (_, sin, cos) = angles[(i + angles.len() / 2) % angles.len()];
            let Some(radial) = leading(sin, cos) else {
                continue;
            };
            let inside = |z| occupied(radius(z), z, radial);
            let (mut a, mut b) = (lo + inset, hi - inset);
            let low = inside(a);
            if inside(b) == low {
                continue;
            }
            for _ in 0..12 {
                let mid = a.midpoint(b);
                if inside(mid) == low {
                    a = mid;
                } else {
                    b = mid;
                }
            }
            let z = a.midpoint(b);
            if !(lo < z && z < hi) {
                return None;
            }
            let r = radius(z);
            return Some([
                Self {
                    axial: [lo, z],
                    radial: [r0, r],
                    z: lo.midpoint(z),
                    r: r0.midpoint(r),
                    ..self
                },
                Self {
                    axial: [z, hi],
                    radial: [r, r1],
                    z: z.midpoint(hi),
                    r: r.midpoint(r1),
                    ..self
                },
            ]);
        }
        None
    }
}
