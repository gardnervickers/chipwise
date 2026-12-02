//! Deterministic broad phase over planar segments and other bounded features.

use super::contour::{ArcWinding, LineProjection, norm};
use super::{Region2, Seg2};
use crate::{Aabb2, Point2, Vec2};
use std::ops::Range;

const LEAF_SIZE: usize = 8;

/// A deterministic spatial index over caller-supplied planar bounds.
#[derive(Debug)]
pub struct BoundsIndex {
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
    /// Indexes planar bounds in input order.
    pub fn new(bounds: impl IntoIterator<Item = Aabb2>) -> Self {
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

    /// Visits the original indices of overlapping entries. Return false to stop.
    pub fn visit_overlaps(&self, bounds: Aabb2, visit: impl FnMut(usize) -> bool) -> bool {
        self.visit_where(|b| b.intersects(&bounds), visit)
    }

    // A horizontal band avoids pruning near a circular tangency on the basis
    // of a rounded x intersection. The original narrow-phase winding remains
    // authoritative, including its exact endpoint inclusion convention.
    pub(super) fn visit_band(&self, y: f64, visit: impl FnMut(usize) -> bool) {
        self.visit_where(|b| b.min.y <= y && y <= b.max.y, visit);
    }

    fn visit_line_ray(&self, point: Point2, visit: impl FnMut(usize) -> bool) {
        self.visit_where(
            |bounds| bounds.min.y <= point.y && point.y <= bounds.max.y && point.x <= bounds.max.x,
            visit,
        );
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

    fn nearest_distance(&self, p: Point2, limit: f64, distance: impl Fn(usize) -> f64) -> f64 {
        let mut best = limit;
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
                    if within_distance(lower_bound_squared(entry.bounds, p), *best) {
                        *best = best.min(distance(entry.index));
                    }
                }
            }
            Children::Branch(children) => {
                let nodes = children.map(|index| &self.nodes[index]);
                let bounds = nodes.map(|node| lower_bound_squared(node.bounds, p));
                let near = usize::from(bounds[1] < bounds[0]);
                for i in [near, 1 - near] {
                    if within_distance(bounds[i], *best) {
                        self.nearest_node(nodes[i], p, distance, best);
                    }
                }
            }
        }
    }
}

fn lower_bound_squared(bounds: Aabb2, p: Point2) -> f64 {
    let delta = (bounds.min - p).max(p - bounds.max).max(Vec2::ZERO);
    // Round the squared bound down for subtraction, squaring and the
    // comparison with a squared winning distance. Only prune at normal scale.
    delta.length_squared() * (1.0 - 32.0 * f64::EPSILON)
}

fn within_distance(lower_squared: f64, best: f64) -> bool {
    let best_squared = best * best;
    !lower_squared.is_normal() || !best_squared.is_normal() || lower_squared <= best_squared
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
    prepared: Vec<PreparedSegment>,
    arc_windings: Vec<ArcWinding>,
    rings: Vec<(Aabb2, usize)>,
    index: BoundsIndex,
    winding_bands: Option<WindingBands>,
    components: usize,
}

#[derive(Debug)]
struct WindingBands {
    origin: f64,
    extent: f64,
    bins: Vec<Vec<usize>>,
}

impl WindingBands {
    fn new(bounds: &[Aabb2]) -> Option<Self> {
        if bounds.len() < 64 {
            return None;
        }
        let range = bounds
            .iter()
            .fold(Aabb2::empty(), |all, item| all.union(item));
        let extent = range.max.y - range.min.y;
        if !extent.is_normal() || extent <= 0.0 {
            return None;
        }
        let mut bands = Self {
            origin: range.min.y,
            extent,
            bins: vec![Vec::new(); 64],
        };
        let mut entries = 0;
        for (i, item) in bounds.iter().enumerate() {
            let first = bands.bin(item.min.y);
            let last = bands.bin(item.max.y);
            entries += last - first + 1;
            if entries > 8 * bounds.len() {
                return None;
            }
            for bin in &mut bands.bins[first..=last] {
                bin.push(i);
            }
        }
        Some(bands)
    }

    fn bin(&self, height: f64) -> usize {
        (((height - self.origin) / self.extent * self.bins.len() as f64) as usize)
            .min(self.bins.len() - 1)
    }
}

#[derive(Debug)]
enum PreparedSegment {
    Line(LineProjection),
    Arc(usize),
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
        let bounds: Vec<_> = segments.iter().map(|&(s, _)| segment_bounds(s)).collect();
        let index = BoundsIndex::new(bounds.iter().copied());
        let winding_bands = WindingBands::new(&bounds);
        // Dense queries revisit the same line projections and arc crossings.
        // Keep the larger crossing records in a separate arc-only array.
        let mut arc_windings = Vec::new();
        let prepared = segments
            .iter()
            .map(|&(segment, _)| match segment {
                Seg2::Line { from, to } => PreparedSegment::Line(LineProjection::new(from, to)),
                Seg2::Arc { center, ccw, .. } => {
                    let index = arc_windings.len();
                    arc_windings.push(ArcWinding::new(segment, center, ccw));
                    PreparedSegment::Arc(index)
                }
            })
            .collect();
        Self {
            segments,
            prepared,
            arc_windings,
            rings,
            index,
            winding_bands,
            components: region.components().len(),
        }
    }

    pub(super) fn clearance_and_component(&self, p: Point2, limit: f64) -> (f64, Option<usize>) {
        let distance = self.index.nearest_distance(p, limit, |i| {
            let closest = match self.prepared[i] {
                PreparedSegment::Line(line) => line.closest(p),
                PreparedSegment::Arc(_) => self.segments[i].0.closest_point(p),
            };
            norm(closest - p)
        });
        let mut local = [0; 8];
        let mut overflow;
        let winding = if self.components <= local.len() {
            &mut local[..self.components]
        } else {
            overflow = vec![0; self.components];
            &mut overflow
        };
        let mut count_crossing = |i: usize| {
            let (segment, ring) = self.segments[i];
            let (bounds, component) = self.rings[ring];
            if bounds.contains_point(p) {
                winding[component] += match self.prepared[i] {
                    PreparedSegment::Line(_) => segment.winding(p),
                    PreparedSegment::Arc(index) => self.arc_windings[index].at(segment, p),
                };
            }
            true
        };
        if let Some(bands) = &self.winding_bands {
            for &index in &bands.bins[bands.bin(p.y)] {
                count_crossing(index);
            }
        } else if self.arc_windings.is_empty() {
            self.index.visit_line_ray(p, &mut count_crossing);
        } else {
            self.index.visit_band(p.y, &mut count_crossing);
        }
        if let Some(label) = winding.iter().rposition(|n| *n > 0) {
            (distance, Some(label))
        } else {
            (-distance, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_pruning_bound_is_conservative_at_all_scales() {
        let bounds = Aabb2 {
            min: Vec2::ZERO,
            max: Vec2::ZERO,
        };
        for scale in [1e-300, 1e-160, 1e-150, 1.0, 1e150, 1e160, 1e300] {
            for direction in [Vec2::X, Vec2::new(0.75, -1.0)] {
                let point = direction * scale;
                let exact = norm(point);
                let bound = lower_bound_squared(bounds, point);
                assert!(within_distance(bound, exact));
                if bound.is_normal() {
                    assert!(!within_distance(bound, exact * 0.99));
                }
            }
        }
    }
}
