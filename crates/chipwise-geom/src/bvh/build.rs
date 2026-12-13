use crate::{Aabb3, Point3};

#[derive(Clone, Copy, Debug)]
pub(super) struct Primitive {
    pub bounds: Aabb3,
    pub center: Point3,
    pub triangle: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Children {
    Leaf { start: usize, count: usize },
    Branch { right: usize },
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Node {
    pub bounds: Aabb3,
    pub children: Children,
}

const BINS: usize = 12;

#[derive(Clone, Copy, Debug)]
struct Bin {
    bounds: Aabb3,
    count: usize,
}

impl Bin {
    const EMPTY: Self = Self {
        bounds: Aabb3::empty(),
        count: 0,
    };

    fn merge(self, other: Self) -> Self {
        Self {
            bounds: union(self.bounds, other.bounds),
            count: self.count + other.count,
        }
    }

    fn cost(self, scale: f64) -> f64 {
        let e = (self.bounds.max - self.bounds.min) * scale;
        self.count as f64 * (e.x * e.y + e.y * e.z + e.z * e.x)
    }
}

pub(super) fn build_node(
    nodes: &mut Vec<Node>,
    primitives: &mut [Primitive],
    start: usize,
    leaf_size: usize,
    depth: usize,
    parallel: bool,
    stopped: &(impl Fn() -> bool + Sync),
) -> Option<()> {
    if primitives.len() >= 1024 && stopped() {
        return None;
    }
    let mut bounds = Aabb3::empty();
    let mut centers = Aabb3::empty();
    for p in primitives.iter() {
        bounds = union(bounds, p.bounds);
        centers.min = centers.min.min(p.center);
        centers.max = centers.max.max(p.center);
    }
    let index = nodes.len();
    nodes.push(Node {
        bounds,
        children: Children::Leaf {
            start,
            count: primitives.len(),
        },
    });
    if primitives.len() <= leaf_size {
        return Some(());
    }
    let sizes = centers.max - centers.min;
    // The depth guard bounds stack depth on strongly unbalanced SAH inputs.
    // A median partition also handles identical centroids deterministically.
    let split = if depth < 48 {
        sah_split(
            primitives,
            &centers,
            (bounds.max - bounds.min).max_element(),
        )
    } else {
        None
    };
    let pivot = if let Some((axis, boundary)) = split {
        let bins = BinAxis::new(centers.min[axis], sizes[axis]);
        let mut pivot = 0;
        for i in 0..primitives.len() {
            if bins.index(primitives[i].center[axis]) <= boundary {
                primitives.swap(i, pivot);
                pivot += 1;
            }
        }
        pivot
    } else {
        let axis = if sizes.x >= sizes.y && sizes.x >= sizes.z {
            0
        } else if sizes.y >= sizes.z {
            1
        } else {
            2
        };
        let mid = primitives.len() / 2;
        primitives.select_nth_unstable_by(mid, |a, b| {
            a.center[axis]
                .total_cmp(&b.center[axis])
                .then(a.triangle.cmp(&b.triangle))
        });
        mid
    };
    let (left, right) = primitives.split_at_mut(pivot);
    const PARALLEL_MIN: usize = 4_096;
    if parallel && left.len() >= PARALLEL_MIN && right.len() >= PARALLEL_MIN {
        let (left_done, right_nodes) = rayon::join(
            || build_node(nodes, left, start, leaf_size, depth + 1, parallel, stopped),
            || {
                let mut subtree = Vec::new();
                build_node(
                    &mut subtree,
                    right,
                    start + pivot,
                    leaf_size,
                    depth + 1,
                    parallel,
                    stopped,
                )?;
                Some(subtree)
            },
        );
        left_done?;
        let mut right_nodes = right_nodes?;
        let offset = nodes.len();
        nodes[index].children = Children::Branch { right: offset };
        // The right subtree was built with local node offsets. The primitive
        // offsets were absolute from the start, and both splits ran on
        // disjoint primitive ranges after the exact serial partition.
        for node in &mut right_nodes {
            if let Children::Branch { right } = &mut node.children {
                *right += offset;
            }
        }
        nodes.append(&mut right_nodes);
    } else {
        build_node(nodes, left, start, leaf_size, depth + 1, parallel, stopped)?;
        nodes[index].children = Children::Branch { right: nodes.len() };
        build_node(
            nodes,
            right,
            start + pivot,
            leaf_size,
            depth + 1,
            parallel,
            stopped,
        )?;
    }
    Some(())
}

// Build-time boxes are finite and use the inverted empty sentinel. Union
// with that sentinel needs only componentwise min and max.
fn union(a: Aabb3, b: Aabb3) -> Aabb3 {
    Aabb3 {
        min: a.min.min(b.min),
        max: a.max.max(b.max),
    }
}

struct BinAxis {
    min: f64,
    extent: f64,
    inverse: f64,
}

impl BinAxis {
    fn new(min: f64, extent: f64) -> Self {
        Self {
            min,
            extent,
            inverse: extent.recip(),
        }
    }

    fn index(&self, value: f64) -> usize {
        let relative = value - self.min;
        let fraction = if self.inverse.is_finite() {
            relative * self.inverse
        } else {
            relative / self.extent
        };
        ((fraction * BINS as f64) as usize).min(BINS - 1)
    }
}

fn sah_split(primitives: &[Primitive], centers: &Aabb3, scale: f64) -> Option<(usize, usize)> {
    let mut best = None;
    let extent = centers.max - centers.min;
    let scale = scale.recip();
    if !scale.is_finite() {
        return None;
    }
    for axis in 0..3 {
        if extent[axis] == 0.0 {
            continue;
        }
        let mut bins = [Bin::EMPTY; BINS];
        let axis_bins = BinAxis::new(centers.min[axis], extent[axis]);
        for p in primitives {
            let i = axis_bins.index(p.center[axis]);
            bins[i].bounds = union(bins[i].bounds, p.bounds);
            bins[i].count += 1;
        }
        let mut suffix = [Bin::EMPTY; BINS];
        for i in (0..BINS - 1).rev() {
            suffix[i] = suffix[i + 1].merge(bins[i + 1]);
        }
        let mut prefix = Bin::EMPTY;
        for i in 0..BINS - 1 {
            // An empty bin leaves both partitions unchanged from the
            // preceding boundary. The earlier boundary already won the tie.
            if bins[i].count == 0 {
                continue;
            }
            prefix = prefix.merge(bins[i]);
            if suffix[i].count == 0 {
                continue;
            }
            let cost = prefix.cost(scale) + suffix[i].cost(scale);
            // Equal costs use the first axis and bin boundary encountered.
            if best.is_none_or(|(previous, _, _)| cost < previous) {
                best = Some((cost, axis, i));
            }
        }
    }
    best.map(|(_, axis, boundary)| (axis, boundary))
}
