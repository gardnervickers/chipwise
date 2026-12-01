//! Conservative two-child segment slabs with exact leaf refinement.

use pulp::Simd;

use crate::{Aabb3, Vec3};

use super::SegmentBounds;

#[derive(Clone, Copy)]
struct Axis {
    inverse: f64,
    near_origin: f64,
    far_origin: f64,
    pad: f64,
}

/// Query constants for f64 SIMD branch traversal. Broad ranges with
/// potential overflow go through the reference traversal.
pub(super) struct BranchSlabs([Option<Axis>; 3]);

impl BranchSlabs {
    pub(super) fn new(segment: &SegmentBounds, root: &Aabb3) -> Option<Self> {
        let (origin, direction, margin) = segment.axes();
        const LIMIT: f64 = 1e100;
        let scale = root.min.abs().max(root.max.abs()) + origin.abs() + margin;
        if !scale.cmple(Vec3::splat(LIMIT)).all()
            || !direction.abs().cmple(Vec3::splat(LIMIT)).all()
            || direction
                .to_array()
                .iter()
                .any(|&d| d != 0.0 && d.abs() < 1.0 / LIMIT)
        {
            return None;
        }
        Some(Self(std::array::from_fn(|i| {
            let d = direction[i];
            if d == 0.0 {
                return None;
            }
            let inverse = d.recip();
            let oriented_margin = margin[i].copysign(d);
            Some(Axis {
                inverse,
                near_origin: origin[i] + oriented_margin,
                far_origin: origin[i] - oriented_margin,
                // Bound the error of both formulations in parameter space.
                // All intermediates are below 1e201. Each subtraction,
                // outward ulp, product and division costs at most one ulp
                // of its magnitude, bounded by scale (or scale / |d| after
                // division). The additive floor covers subnormal rounding
                // before division as well as after it.
                pad: 32.0 * f64::EPSILON * scale[i] * inverse.abs()
                    + f64::MIN_POSITIVE * inverse.abs().max(1.0),
            })
        })))
    }

    /// Returns a two-bit mask for the left and right child. The coarse
    /// enclosing box also handles stationary axes.
    #[inline(always)]
    pub(super) fn children<S: Simd>(&self, simd: S, coarse: &Aabb3, children: [&Aabb3; 2]) -> u8 {
        // Pulp loads/stores only the two supplied lanes, including when
        // the dispatched vector is wider. Traversal never calls this for Scalar.
        assert!(S::F64_LANES >= 2);
        let mut enter = simd.splat_f64s(0.0);
        let mut exit = simd.splat_f64s(1.0);
        let mut keep = simd.equal_f64s(enter, enter);
        for i in 0..3 {
            let lo = simd.partial_load_f64s(&[children[0].min[i], children[1].min[i]]);
            let hi = simd.partial_load_f64s(&[children[0].max[i], children[1].max[i]]);
            keep = simd.and_m64s(
                keep,
                simd.and_m64s(
                    simd.less_than_or_equal_f64s(lo, simd.splat_f64s(coarse.max[i])),
                    simd.less_than_or_equal_f64s(simd.splat_f64s(coarse.min[i]), hi),
                ),
            );
            if let Some(axis) = self.0[i] {
                let (near, far) = if axis.inverse > 0.0 {
                    (lo, hi)
                } else {
                    (hi, lo)
                };
                let inv = simd.splat_f64s(axis.inverse);
                let pad = simd.splat_f64s(axis.pad);
                let near =
                    simd.mul_f64s(simd.sub_f64s(near, simd.splat_f64s(axis.near_origin)), inv);
                let far = simd.mul_f64s(simd.sub_f64s(far, simd.splat_f64s(axis.far_origin)), inv);
                enter = simd.max_f64s(enter, simd.sub_f64s(near, pad));
                exit = simd.min_f64s(exit, simd.add_f64s(far, pad));
            }
        }
        let keep = simd.and_m64s(keep, simd.less_than_or_equal_f64s(enter, exit));
        let mut bits = [0.0; 2];
        simd.partial_store_f64s(
            &mut bits,
            simd.select_f64s_m64s(keep, simd.splat_f64s(1.0), simd.splat_f64s(0.0)),
        );
        bits[0] as u8 | ((bits[1] as u8) << 1)
    }
}
