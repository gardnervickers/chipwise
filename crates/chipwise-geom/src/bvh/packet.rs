//! Leaf-order bounding boxes. The tree and the exact segment slabs stay scalar.

use pulp::{Arch, Simd, WithSimd};

use super::{Bvh, Children, Primitive, SegmentBounds};
use crate::Aabb3;

pub(super) enum BoundsQuery<'a> {
    Box(&'a Aabb3),
    Segment {
        test: &'a SegmentBounds,
        bounds: &'a Aabb3,
    },
}

impl BoundsQuery<'_> {
    fn bounds(&self) -> &Aabb3 {
        match self {
            Self::Box(bounds) => bounds,
            Self::Segment { bounds, .. } => bounds,
        }
    }

    #[inline]
    pub(super) fn overlaps(&self, bounds: &Aabb3) -> bool {
        self.bounds().intersects(bounds) && self.refine(bounds)
    }

    #[inline]
    fn refine(&self, bounds: &Aabb3) -> bool {
        match self {
            Self::Box(_) => true,
            Self::Segment { test, .. } => test.overlaps_slabs(bounds),
        }
    }
}

pub(super) struct LeafBounds {
    min: [Vec<f64>; 3],
    max: [Vec<f64>; 3],
}

impl LeafBounds {
    fn new(primitives: &[Primitive]) -> Self {
        Self {
            min: std::array::from_fn(|i| primitives.iter().map(|p| p.bounds.min[i]).collect()),
            max: std::array::from_fn(|i| primitives.iter().map(|p| p.bounds.max[i]).collect()),
        }
    }
}

pub(super) struct Visit<'a, 'mesh> {
    pub bvh: &'a Bvh<'mesh>,
    pub query: BoundsQuery<'a>,
    pub out: &'a mut Vec<u32>,
}

impl WithSimd for Visit<'_, '_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) {
        let bounds = self
            .bvh
            .leaf_bounds
            .get_or_init(|| LeafBounds::new(&self.bvh.primitives));
        // SAH is bounded to 48 splits, followed by median splits.
        let mut pending = [0; 48 + usize::BITS as usize];
        let mut depth = 0;
        let mut index = 0;
        loop {
            let node = self.bvh.nodes[index];
            if self.query.overlaps(&node.bounds) {
                match node.children {
                    Children::Branch { right } => {
                        pending[depth] = right;
                        depth += 1;
                        index += 1;
                        continue;
                    }
                    Children::Leaf { start, count } => {
                        visit_leaf(
                            self.bvh,
                            start..start + count,
                            &self.query,
                            bounds,
                            simd,
                            self.out,
                        );
                    }
                }
            }
            if depth == 0 {
                break;
            }
            depth -= 1;
            index = pending[depth];
        }
    }
}

pub(super) fn arch() -> Arch {
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    {
        Arch::new()
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        Arch::Scalar
    }
}

#[inline(always)]
fn visit_leaf<S: Simd>(
    bvh: &Bvh<'_>,
    range: std::ops::Range<usize>,
    query: &BoundsQuery<'_>,
    leaf: &LeafBounds,
    simd: S,
    out: &mut Vec<u32>,
) {
    let lanes = S::F64_LANES;
    let bounds = query.bounds();
    let lo: [_; 3] = std::array::from_fn(|i| simd.splat_f64s(bounds.min[i]));
    let hi: [_; 3] = std::array::from_fn(|i| simd.splat_f64s(bounds.max[i]));
    let end = range.end - range.len() % lanes;
    for start in (range.start..end).step_by(lanes) {
        let test = |i: usize| {
            let min = simd.partial_load_f64s(&leaf.min[i][start..start + lanes]);
            let max = simd.partial_load_f64s(&leaf.max[i][start..start + lanes]);
            simd.and_m64s(
                simd.less_than_or_equal_f64s(min, hi[i]),
                simd.less_than_or_equal_f64s(lo[i], max),
            )
        };
        let keep = simd.and_m64s(test(0), simd.and_m64s(test(1), test(2)));
        let mut flags = [0.0; 4];
        simd.partial_store_f64s(
            &mut flags[..lanes],
            simd.select_f64s_m64s(keep, simd.splat_f64s(1.0), simd.splat_f64s(0.0)),
        );
        for (lane, flag) in flags[..lanes].iter().enumerate() {
            let primitive = &bvh.primitives[start + lane];
            if *flag != 0.0 && query.refine(&primitive.bounds) {
                out.push(primitive.triangle);
            }
        }
    }
    for primitive in &bvh.primitives[end..range.end] {
        if query.overlaps(&primitive.bounds) {
            out.push(primitive.triangle);
        }
    }
}
