//! Deterministic broad phase over planar segments and other bounded features.

use super::contour::norm;
use super::{Region2, Seg2};
use crate::{Aabb2, Point2, Vec2};
use std::ops::Range;

const LEAF_SIZE: usize = 8;

#[derive(Debug)]
pub(super) struct BoundsIndex {
    entries: Vec<Entry>,
    nodes: Vec<Node>,
}

#[derive(Debug)]
struct Entry {
    bounds: Aabb2,
    index: usize,
}

#[derive(Debug)]
struct Node {
    bounds: Aabb2,
    children: Children,
}

#[derive(Debug)]
enum Children {
    Leaf(Range<usize>),
    Branch([usize; 2]),
}

impl BoundsIndex {
    pub(super) fn new(bounds: impl IntoIterator<Item = Aabb2>) -> Self {
        let mut entries: Vec<_> = bounds
            .into_iter()
            .enumerate()
            .map(|(index, bounds)| Entry { bounds, index })
            .collect();
        let mut nodes = Vec::new();
        if !entries.is_empty() {
            Self::build(&mut entries, 0, &mut nodes);
        }
        Self { entries, nodes }
    }

    fn build(entries: &mut [Entry], offset: usize, nodes: &mut Vec<Node>) -> usize {
        let bounds = entries
            .iter()
            .fold(Aabb2::empty(), |bounds, entry| bounds.union(&entry.bounds));
        let root = nodes.len();
        nodes.push(Node {
            bounds,
            children: Children::Leaf(offset..offset + entries.len()),
        });
        if entries.len() > LEAF_SIZE {
            let size = bounds.max - bounds.min;
            let axis = usize::from(size.y > size.x);
            let mid = entries.len() / 2;
            entries.select_nth_unstable_by(mid, |a, b| {
                let center =
                    |entry: &Entry| 0.5 * entry.bounds.min[axis] + 0.5 * entry.bounds.max[axis];
                center(a).total_cmp(&center(b)).then(a.index.cmp(&b.index))
            });
            let (left, right) = entries.split_at_mut(mid);
            let left = Self::build(left, offset, nodes);
            let right = Self::build(right, offset + mid, nodes);
            nodes[root].children = Children::Branch([left, right]);
        }
        root
    }

    pub(super) fn visit_overlaps(&self, bounds: Aabb2, visit: impl FnMut(usize) -> bool) -> bool {
        self.visit_where(|b| b.intersects(&bounds), visit)
    }

    // A horizontal band avoids pruning near a circular tangency on the basis
    // of a rounded x intersection. The original narrow-phase winding remains
    // authoritative, including its exact endpoint inclusion convention.
    pub(super) fn visit_band(&self, y: f64, visit: impl FnMut(usize) -> bool) {
        self.visit_where(|b| b.min.y <= y && y <= b.max.y, visit);
    }

    fn visit_where(
        &self,
        take: impl Fn(Aabb2) -> bool,
        mut visit: impl FnMut(usize) -> bool,
    ) -> bool {
        self.nodes.is_empty() || self.visit_node(0, &take, &mut visit)
    }

    fn visit_node(
        &self,
        index: usize,
        take: &impl Fn(Aabb2) -> bool,
        visit: &mut impl FnMut(usize) -> bool,
    ) -> bool {
        let node = &self.nodes[index];
        if !take(node.bounds) {
            return true;
        }
        match &node.children {
            Children::Leaf(entries) => self.entries[entries.clone()]
                .iter()
                .all(|entry| !take(entry.bounds) || visit(entry.index)),
            Children::Branch([left, right]) => {
                self.visit_node(*left, take, visit) && self.visit_node(*right, take, visit)
            }
        }
    }

    fn nearest_distance(&self, p: Point2, distance: impl Fn(usize) -> f64) -> f64 {
        let mut best = f64::INFINITY;
        if let Some(root) = self.nodes.first() {
            self.nearest_node(root, p, &distance, &mut best);
        }
        best
    }

    fn nearest_node(
        &self,
        node: &Node,
        p: Point2,
        distance: &impl Fn(usize) -> f64,
        best: &mut f64,
    ) {
        match &node.children {
            Children::Leaf(entries) => {
                for entry in &self.entries[entries.clone()] {
                    if lower_bound(entry.bounds, p) <= *best {
                        *best = best.min(distance(entry.index));
                    }
                }
            }
            Children::Branch(children) => {
                let nodes = children.map(|index| &self.nodes[index]);
                let bounds = nodes.map(|node| lower_bound(node.bounds, p));
                let near = usize::from(bounds[1] < bounds[0]);
                for i in [near, 1 - near] {
                    if bounds[i] <= *best {
                        self.nearest_node(nodes[i], p, distance, best);
                    }
                }
            }
        }
    }
}

fn lower_bound(bounds: Aabb2, p: Point2) -> f64 {
    let delta = (bounds.min - p).max(p - bounds.max).max(Vec2::ZERO);
    let squared = delta.length_squared();
    // This is only a pruning bound. Normal squared lengths can use sqrt
    // directly, with the same downward allowance for rounding. Keep the
    // scaled norm at exponent extremes and in the exact segment distance.
    let distance = if squared.is_normal() {
        squared.sqrt()
    } else {
        norm(delta)
    };
    distance * (1.0 - 8.0 * f64::EPSILON)
}

pub(super) fn segment_bounds(segment: Seg2) -> Aabb2 {
    let mut bounds = segment.bounds();
    // Protect cardinal and projected points evaluated via different formulas.
    // A shallow arc may have a center far from both endpoints.
    let scale = match segment {
        Seg2::Line { from, to } => from.abs().max(to.abs()).max_element(),
        Seg2::Arc {
            from, to, center, ..
        } => from
            .abs()
            .max(to.abs())
            .max(center.abs())
            .max_element()
            .max(norm(from - center)),
    };
    let pad = Vec2::splat((128.0 * f64::EPSILON) * scale);
    bounds.min -= pad;
    bounds.max += pad;
    bounds
}

#[derive(Debug)]
pub(super) struct ClearanceIndex {
    segments: Vec<(Seg2, usize)>,
    rings: Vec<(Aabb2, usize)>,
    index: BoundsIndex,
    components: usize,
}

impl ClearanceIndex {
    pub(super) fn new(region: &Region2) -> Self {
        let mut segments = Vec::new();
        let mut rings = Vec::new();
        for (i, component) in region.components().iter().enumerate() {
            for contour in std::iter::once(&component.outer).chain(&component.holes) {
                segments.extend(contour.segments().iter().map(|&s| (s, rings.len())));
                rings.push((contour.bounds(), i));
            }
        }
        let index = BoundsIndex::new(segments.iter().map(|&(s, _)| segment_bounds(s)));
        Self {
            segments,
            rings,
            index,
            components: region.components().len(),
        }
    }

    pub(super) fn clearance_and_component(&self, p: Point2) -> (f64, Option<usize>) {
        let distance = self
            .index
            .nearest_distance(p, |i| norm(self.segments[i].0.closest_point(p) - p));
        let mut local = [0; 8];
        let mut overflow;
        let winding = if self.components <= local.len() {
            &mut local[..self.components]
        } else {
            overflow = vec![0; self.components];
            &mut overflow
        };
        self.index.visit_band(p.y, |i| {
            let (segment, ring) = self.segments[i];
            let (bounds, component) = self.rings[ring];
            if bounds.contains_point(p) {
                winding[component] += segment.winding(p);
            }
            true
        });
        if let Some(label) = winding.iter().rposition(|n| *n > 0) {
            (distance, Some(label))
        } else {
            (-distance, None)
        }
    }
}
