//! Leaf-order bounding boxes and exact candidate ordering.

use pulp::{Arch, Simd, WithSimd};

use super::{Bvh, Children, Primitive, SegmentBounds, pack_slab::BranchSlabs};
use crate::Aabb3;

pub(super) enum BoundsQuery<'a> {
    Box(&'a Aabb3),
    Segment {
        test: &'a SegmentBounds,
        bounds: &'a Aabb3,
    },
}

impl BoundsQuery<'_> {
    pub(super) fn bounds(&self) -> &Aabb3 {
        match self {
            Self::Box(bounds) => bounds,
            Self::Segment { bounds, .. } => bounds,
        }
    }

    #[inline]
    pub(super) fn overlaps(&self, bounds: &Aabb3) -> bool {
        overlaps_nonempty(self.bounds(), bounds) && self.refine(bounds)
    }

    #[inline]
    fn refine(&self, bounds: &Aabb3) -> bool {
        match self {
            Self::Box(_) => true,
            Self::Segment { test, .. } => test.overlaps_slabs(bounds),
        }
    }
}

#[inline]
pub(super) fn overlaps_nonempty(a: &Aabb3, b: &Aabb3) -> bool {
    a.min.cmple(b.max).all() && b.min.cmple(a.max).all()
}

impl BoundsQuery<'_> {
    fn aligned(&self) -> bool {
        matches!(self, Self::Segment { test, .. } if test.aligned())
    }

    #[inline]
    fn overlaps_node(&self, bounds: &Aabb3, aligned: bool) -> bool {
        // An axis-aligned enclosing box is already tight, up to outward
        // rounding. Refine the primitive boxes with the exact slabs.
        overlaps_nonempty(self.bounds(), bounds) && (aligned || self.refine(bounds))
    }
}

pub(super) fn visit_scalar(
    bvh: &Bvh<'_>,
    query: &BoundsQuery<'_>,
    index: usize,
    out: &mut Vec<u32>,
) {
    fn visit(
        bvh: &Bvh<'_>,
        query: &BoundsQuery<'_>,
        index: usize,
        aligned: bool,
        out: &mut Vec<u32>,
    ) {
        let node = &bvh.data.nodes[index];
        if !query.overlaps_node(&node.bounds, aligned) {
            return;
        }
        match node.children {
            Children::Branch { right } => {
                visit(bvh, query, index + 1, aligned, out);
                visit(bvh, query, right, aligned, out);
            }
            Children::Leaf { start, count } => {
                for p in &bvh.data.primitives[start..start + count] {
                    if query.overlaps(&p.bounds) {
                        out.push(p.triangle);
                    }
                }
            }
        }
    }

    visit(bvh, query, index, query.aligned(), out);
}

pub(super) fn sort_candidates(out: &mut [u32]) {
    // Sparse lists are cheaper to sort directly. Dense lists pass through
    // a bitmap spanning only the source IDs present in this query.
    if out.len() >= 128 {
        let (mut lo, mut hi) = (u32::MAX, 0);
        for &id in out.iter() {
            lo = lo.min(id);
            hi = hi.max(id);
        }
        let start = (lo / 64) as usize;
        let words = (hi / 64) as usize - start + 1;
        if words <= 2 * out.len() {
            thread_local! {
                static BITS: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
            }
            BITS.with_borrow_mut(|bits| {
                bits.resize(words, 0);
                for &id in out.iter() {
                    bits[(id / 64) as usize - start] |= 1_u64 << (id % 64);
                }
                let mut ids = out.iter_mut();
                for (word, bits) in bits.iter_mut().enumerate() {
                    while *bits != 0 {
                        let bit = bits.trailing_zeros();
                        *bits &= *bits - 1;
                        *ids.next().expect("one bit per BVH primitive") =
                            (64 * (start + word)) as u32 + bit;
                    }
                }
            });
            return;
        }
    }
    out.sort_unstable();
}

pub(super) struct LeafBounds {
    min: [Vec<f64>; 3],
    max: [Vec<f64>; 3],
}

impl LeafBounds {
    pub(super) fn buffer_bytes(&self) -> usize {
        self.min
            .iter()
            .chain(&self.max)
            .map(|v| v.capacity() * size_of::<f64>())
            .sum()
    }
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
            .data
            .leaf_bounds
            .get_or_init(|| LeafBounds::new(&self.bvh.data.primitives));
        let root = &self.bvh.data.nodes[0].bounds;
        if S::F64_LANES >= 2
            && let BoundsQuery::Segment { test, .. } = &self.query
            && !test.aligned()
            && let Some(slabs) = BranchSlabs::new(test, root)
        {
            if self.query.overlaps(root) {
                visit_branch_packet(self.bvh, &self.query, bounds, &slabs, simd, 0, self.out);
            }
            return;
        }
        // SAH is bounded to 48 splits, followed by median splits.
        let mut pending = [0; 48 + usize::BITS as usize];
        let mut depth = 0;
        let mut index = 0;
        let aligned = self.query.aligned();
        loop {
            let node = self.bvh.data.nodes[index];
            if self.query.overlaps_node(&node.bounds, aligned) {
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

#[inline(always)]
fn visit_branch_packet<S: Simd>(
    bvh: &Bvh<'_>,
    query: &BoundsQuery<'_>,
    bounds: &LeafBounds,
    slabs: &BranchSlabs,
    simd: S,
    index: usize,
    out: &mut Vec<u32>,
) {
    match bvh.data.nodes[index].children {
        Children::Leaf { start, count } => {
            visit_leaf(bvh, start..start + count, query, bounds, simd, out);
        }
        Children::Branch { right } => {
            let left = index + 1;
            let children = [&bvh.data.nodes[left].bounds, &bvh.data.nodes[right].bounds];
            let keep = slabs.children(simd, query.bounds(), children);
            if keep & 1 != 0 {
                visit_branch_packet(bvh, query, bounds, slabs, simd, left, out);
            }
            if keep & 2 != 0 {
                visit_branch_packet(bvh, query, bounds, slabs, simd, right, out);
            }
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
        let flags = simd.select_f64s_m64s(keep, simd.splat_f64s(1.0), simd.splat_f64s(0.0));
        let flags: &[f64] = pulp::bytemuck::cast_slice(std::slice::from_ref(&flags));
        for (lane, flag) in flags.iter().enumerate() {
            let primitive = &bvh.data.primitives[start + lane];
            if *flag != 0.0 && query.refine(&primitive.bounds) {
                out.push(primitive.triangle);
            }
        }
    }
    for primitive in &bvh.data.primitives[end..range.end] {
        if query.overlaps(&primitive.bounds) {
            out.push(primitive.triangle);
        }
    }
}
