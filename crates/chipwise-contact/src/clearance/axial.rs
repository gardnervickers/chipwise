//! A mesh's projection on the tool axis encloses every boundary triangle,
//! since projection is linear over each triangle. A gap between that range
//! and the tool's support is a lower bound on boundary clearance. A ray hit
//! provides a point on the mesh and thus an upper bound. The distance query
//! can skip the triangle scan when those bounds agree within its tolerance.
//! The burial and swept occupancy checks still apply.
//!
//! The geometry BVH's nodes are private. A compact, contact-local hierarchy
//! over the mesh vertices answers support queries by descending the boxes
//! with the highest projection first. Including any unreferenced vertices
//! only widens the range. One cached range per obstacle avoids repeated
//! traversals at fixed axes. Both hits and misses return the same extrema.

use std::sync::Mutex;

use chipwise_geom::{Aabb3, Bvh, Point3, Unit3, Vec3};

use super::{
    scene::{BoundaryPoint, DistanceSource},
    solid::{MAX_COORDINATE, PlacedTool, Solid},
};

#[derive(Default)]
pub(super) struct AxialCache(Mutex<Option<CachedSupport>>);

struct CachedSupport {
    mesh_id: usize,
    tree: SupportTree,
    recent: Option<AxialBounds>,
}

#[derive(Clone, Copy)]
pub(super) struct AxialBounds {
    axis: Unit3,
    min: f64,
    max: f64,
    scale: f64,
}

impl AxialCache {
    pub(super) fn get(
        &self,
        source: &dyn DistanceSource,
        placed: &PlacedTool,
    ) -> Option<AxialBounds> {
        #[cfg(test)]
        if pruning_disabled() {
            return None;
        }
        let axis = placed.axis();
        let abs = axis.abs();
        // The Cartesian path already has the bounds for these directions.
        if abs == Vec3::X || abs == Vec3::Y || abs == Vec3::Z {
            return None;
        }
        let mesh = source.boundary_bvh()?.mesh();
        let Aabb3 { min, max } = mesh.bounds();
        let tip = placed.tip();
        let reach = (min - tip).abs().max((max - tip).abs()).max_element();
        if reach > MAX_COORDINATE / 2.0 || mesh.triangles().is_empty() {
            return None;
        }
        // A custom source can provide a different mesh snapshot on a later query.
        let mesh_id = std::ptr::from_ref(mesh).addr();
        let mut cache = self.0.lock().ok()?;
        if cache.as_ref().is_none_or(|entry| entry.mesh_id != mesh_id) {
            *cache = Some(CachedSupport {
                mesh_id,
                tree: SupportTree::new(mesh.vertices()),
                recent: None,
            });
        }
        let entry = cache.as_mut()?;
        let axis = Unit3::from_unit(axis)?;
        if let Some(bounds) = entry.recent.filter(|bounds| {
            bounds.axis.get().to_array().map(f64::to_bits)
                == axis.get().to_array().map(f64::to_bits)
        }) {
            #[cfg(test)]
            super::profile::count_support_hit();
            return Some(bounds);
        }
        #[cfg(test)]
        let clock = super::profile::clock();
        let bounds = AxialBounds {
            axis,
            min: -entry.tree.support(-axis.get()),
            max: entry.tree.support(axis.get()),
            scale: min.abs().max(max.abs()).max_element(),
        };
        #[cfg(test)]
        super::profile::record(clock, |stats, elapsed| {
            stats.support_queries += 1;
            stats.support += elapsed;
        });
        entry.recent = Some(bounds);
        Some(bounds)
    }
}

struct SupportTree {
    points: Vec<Point3>,
    nodes: Vec<Node>,
}

struct Node {
    bounds: Aabb3,
    children: Children,
}

enum Children {
    Branch { right: usize },
    Leaf { start: usize, end: usize },
}

impl SupportTree {
    const LEAF_SIZE: usize = 16;

    fn new(points: &[Point3]) -> Self {
        let mut points = points.to_vec();
        let mut nodes = Vec::new();
        Self::build(&mut points, 0, &mut nodes);
        Self { points, nodes }
    }

    fn build(points: &mut [Point3], start: usize, nodes: &mut Vec<Node>) {
        let mut min = Point3::splat(f64::INFINITY);
        let mut max = Point3::splat(f64::NEG_INFINITY);
        for &point in points.iter() {
            min = min.min(point);
            max = max.max(point);
        }
        let index = nodes.len();
        nodes.push(Node {
            bounds: Aabb3 { min, max },
            children: Children::Leaf {
                start,
                end: start + points.len(),
            },
        });
        if points.len() > Self::LEAF_SIZE {
            let axis = (max - min).max_position();
            let mid = points.len() / 2;
            points.select_nth_unstable_by(mid, |a, b| a[axis].total_cmp(&b[axis]));
            let (left, right) = points.split_at_mut(mid);
            Self::build(left, start, nodes);
            let right_index = nodes.len();
            Self::build(right, start + mid, nodes);
            nodes[index].children = Children::Branch { right: right_index };
        }
    }

    fn support(&self, direction: Vec3) -> f64 {
        let signs = direction.cmpge(Vec3::ZERO);
        // This dot product uses the same operations as the vertex dot.
        // Each corner term is at least the matching term at every vertex.
        let upper = |bounds: &Aabb3| Vec3::select(signs, bounds.max, bounds.min).dot(direction);
        let mut best = f64::NEG_INFINITY;
        self.visit(0, direction, &upper, &mut best);
        best
    }

    fn visit(&self, index: usize, direction: Vec3, upper: &impl Fn(&Aabb3) -> f64, best: &mut f64) {
        match self.nodes[index].children {
            Children::Branch { right } => {
                let left = index + 1;
                let a = upper(&self.nodes[left].bounds);
                let b = upper(&self.nodes[right].bounds);
                let [(first, high), (second, low)] = if a >= b {
                    [(left, a), (right, b)]
                } else {
                    [(right, b), (left, a)]
                };
                if high > *best {
                    self.visit(first, direction, upper, best);
                }
                if low > *best {
                    self.visit(second, direction, upper, best);
                }
            }
            Children::Leaf { start, end } => {
                for &point in &self.points[start..end] {
                    *best = best.max(point.dot(direction));
                }
            }
        }
    }
}

impl AxialBounds {
    pub(super) fn local_range(&self, placed: &PlacedTool, solid: &Solid) -> [f64; 2] {
        let pad = solid.roundoff(self.scale(placed.tip()));
        let tip = placed.tip().dot(self.axis.get());
        [self.min - tip - pad, self.max - tip + pad]
    }

    pub(super) fn toward(&self, point: Point3) -> (Unit3, f64) {
        let projection = point.dot(self.axis.get());
        if projection >= self.min.midpoint(self.max) {
            (-self.axis, -self.max)
        } else {
            (self.axis, self.min)
        }
    }

    pub(super) fn scale(&self, point: Point3) -> f64 {
        self.scale.max(point.abs().max_element())
    }

    pub(super) fn ray_witness(
        &self,
        bvh: &Bvh<'_>,
        point: Point3,
        direction: Unit3,
        plane: f64,
        tolerance: f64,
    ) -> Option<(BoundaryPoint, f64)> {
        let gap = plane - point.dot(direction.get());
        let guard = 64.0 * f64::EPSILON * (1.0 + self.scale(point));
        let lower = gap - guard;
        if lower <= 0.0 {
            return None;
        }
        let hit = bvh.ray_cast(point, direction, gap + guard + tolerance)?;
        // A face need not attain the support. A nearby ray hit can still
        // supply the upper bound; the caller checks its actual tool distance.
        let [a, b, c] = bvh.mesh().triangle(hit.triangle)?;
        let [u, v, w] = hit.barycentric;
        let point = a * u + b * v + c * w;
        Some((
            BoundaryPoint {
                point,
                face_id: Some(hit.face),
            },
            lower,
        ))
    }
}

#[cfg(test)]
thread_local! {
    static DISABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(super) fn pruning_disabled() -> bool {
    DISABLED.get()
}

#[cfg(test)]
pub(super) fn without_pruning<T>(run: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            DISABLED.set(self.0);
        }
    }
    let _restore = Restore(DISABLED.replace(true));
    run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearance::test_support::mold::{Seed, mold};

    #[test]
    fn support_tree_matches_a_vertex_scan_on_the_mold() {
        let mesh = mold();
        let tree = SupportTree::new(mesh.vertices());
        let mut seed = Seed(0xe61b_dead_53c9_0fba);
        for direction in
            [Vec3::X, Vec3::Y, Vec3::Z]
                .into_iter()
                .chain((0..96).map(|_| {
                    Vec3::new(seed.uniform(), seed.uniform(), seed.uniform()) - Vec3::splat(0.5)
                }))
        {
            let axis = Unit3::new(direction).unwrap().get();
            for axis in [axis, -axis] {
                let reference = mesh
                    .vertices()
                    .iter()
                    .map(|point| point.dot(axis))
                    .fold(f64::NEG_INFINITY, f64::max);
                assert_eq!(tree.support(axis), reference, "axis {axis}");
            }
        }
    }
}
