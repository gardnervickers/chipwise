//! Deterministic spatial queries over an immutable triangle mesh.

mod build;
mod pack_slab;
mod packet;
mod primitive;
mod section;
mod winding;

#[cfg(test)]
mod candidate_tests;

pub use section::SectionLoop;

use crate::mesh::{checked_range, norm};
use crate::{Aabb3, FaceId, GeomError, Point3, TriMesh, Unit3};
use rayon::prelude::*;
use serde::Serialize;
use std::sync::{Arc, OnceLock};

use build::{Children, Node, Primitive, build_node};
use packet::BoundsQuery;
use primitive::{Ray, SegmentBounds, box_distance_sq, closest_on_triangle, ray_box};

/// Intersection with one triangle. The normal follows triangle winding.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct RayHit {
    /// Parameter of origin + direction * t, in millimetres.
    pub t: f64,
    /// Index in the source mesh.
    pub triangle: u32,
    /// Source face identifier.
    pub face: FaceId,
    /// Intersection in the mesh frame.
    pub point: Point3,
    /// Unit triangle normal, without flipping toward the ray.
    pub normal: Unit3,
    /// Weights in the triangle's stored vertex order.
    pub barycentric: [f64; 3],
}

/// Feature on the closest triangle, using local winding-order indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TriangleFeature {
    /// The indexed local vertex (0, 1 or 2).
    Vertex(u8),
    /// The edge from local vertex i to (i + 1) % 3.
    Edge(u8),
    /// The face interior.
    Face,
}

/// Nearest point on a nondegenerate triangle.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ClosestHit {
    /// Index in the source mesh.
    pub triangle: u32,
    /// Source face identifier.
    pub face: FaceId,
    /// Nearest position in the mesh frame.
    pub point: Point3,
    /// Euclidean distance in millimetres.
    pub distance: f64,
    /// Unit normal from triangle winding, including on an edge or vertex.
    pub normal: Unit3,
    /// The feature that supplied the nearest position.
    pub feature: TriangleFeature,
}

impl ClosestHit {
    /// Returns a feature pseudonormal using incidences in the source mesh.
    ///
    /// At the face interior this is the triangle normal. At an edge or
    /// vertex, inconsistent normals can cancel, yielding None.
    pub fn pseudo_normal(&self, mesh: &TriMesh) -> Option<Unit3> {
        let vertices = mesh.triangles().get(self.triangle as usize)?;
        match self.feature {
            TriangleFeature::Vertex(i) => mesh.vertex_pseudo_normal(*vertices.get(i as usize)?),
            TriangleFeature::Edge(i) => mesh
                .edge_pseudo_normal([*vertices.get(i as usize)?, vertices[(i as usize + 1) % 3]]),
            TriangleFeature::Face => mesh.triangle_normal(self.triangle),
        }
    }
}

/// Flat bounding-volume hierarchy with a deterministic binned
/// surface-area-heuristic split (12 bins per axis).
///
/// A hierarchy borrows its validated mesh and can be shared across threads.
/// Batch methods use the current Rayon pool and collect in input order.
pub struct Bvh<'mesh> {
    mesh: &'mesh TriMesh,
    data: Arc<BvhData>,
    simd_candidates: bool,
}

// Clones of an immutable mesh can use the same spatial index. Cache
// population has no bearing on mesh equality or serialized geometry.
#[derive(Clone, Default)]
pub(crate) struct BvhCache(Arc<SharedIndex>);

#[derive(Default)]
struct SharedIndex {
    ready: OnceLock<Arc<BvhData>>,
    // Only serial ordinary builders wait here. A canceled caller must
    // never queue behind a full build when publishing its own result.
    serial: std::sync::Mutex<()>,
}

impl BvhCache {
    pub(crate) fn buffer_bytes(&self) -> usize {
        let Some(data) = self.0.ready.get() else {
            return 0;
        };
        data.primitives.capacity() * size_of::<Primitive>()
            + data.nodes.capacity() * size_of::<Node>()
            + data
                .winding
                .get()
                .map_or(0, |v| v.capacity() * size_of::<winding::Expansion>())
            + data
                .leaf_bounds
                .get()
                .map_or(0, packet::LeafBounds::buffer_bytes)
            + data
                .oriented_boundary
                .get()
                .map_or(0, |v| v.capacity() * size_of::<([u32; 2], usize)>())
    }
}

impl std::fmt::Debug for BvhCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BvhCache")
    }
}

impl PartialEq for BvhCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

struct BvhData {
    primitives: Vec<Primitive>,
    nodes: Vec<Node>,
    // These lazy initializers run on Rayon workers. They must finish
    // serially, without waiting for work from any other worker.
    winding: OnceLock<Vec<winding::Expansion>>,
    leaf_bounds: OnceLock<packet::LeafBounds>,
    oriented_boundary: OnceLock<Vec<([u32; 2], usize)>>,
}

impl BvhData {
    fn build(mesh: &TriMesh, leaf_size: usize, parallel: bool) -> Self {
        Self::build_until(mesh, leaf_size, parallel, &|| false).expect("uninterrupted build")
    }

    fn build_until(
        mesh: &TriMesh,
        leaf_size: usize,
        parallel: bool,
        stopped: &(impl Fn() -> bool + Sync),
    ) -> Option<Self> {
        let mut primitives: Vec<_> = mesh
            .triangles()
            .iter()
            .enumerate()
            .map(|(i, indices)| {
                let points = indices.map(|index| mesh.vertices()[index as usize]);
                let [a, b, c] = points;
                let bounds = Aabb3 {
                    min: a.min(b).min(c),
                    max: a.max(b).max(c),
                };
                Primitive {
                    bounds,
                    center: bounds.center(),
                    triangle: i as u32,
                }
            })
            .collect();
        let mut nodes = Vec::new();
        if !primitives.is_empty() {
            build_node(
                &mut nodes,
                &mut primitives,
                0,
                leaf_size,
                0,
                parallel,
                stopped,
            )?;
        }
        Some(Self {
            primitives,
            nodes,
            winding: OnceLock::new(),
            leaf_bounds: OnceLock::new(),
            oriented_boundary: OnceLock::new(),
        })
    }
}

impl<'mesh> Bvh<'mesh> {
    /// Default maximum number of triangles in a leaf.
    pub const DEFAULT_LEAF_SIZE: usize = 4;

    /// Builds the hierarchy with the default maximum leaf size.
    pub fn new(mesh: &'mesh TriMesh) -> Self {
        let cache = &mesh.bvh_cache.0.ready;
        let data = if let Some(data) = cache.get() {
            Arc::clone(data)
        } else if Self::can_build_in_parallel(mesh) {
            // Build outside the cache lock when the build can enter Rayon.
            // A caller that arrived on a worker may publish first. It builds
            // serially and cannot wait on work stolen by other cache callers.
            let built = Arc::new(BvhData::build(mesh, Self::DEFAULT_LEAF_SIZE, true));
            Arc::clone(cache.get_or_init(|| built))
        } else {
            let _guard = mesh
                .bvh_cache
                .0
                .serial
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(data) = cache.get() {
                Arc::clone(data)
            } else {
                let built = Arc::new(BvhData::build(mesh, Self::DEFAULT_LEAF_SIZE, false));
                Arc::clone(cache.get_or_init(|| built))
            }
        };
        Self {
            mesh,
            data,
            simd_candidates: true,
        }
    }

    fn can_build_in_parallel(mesh: &TriMesh) -> bool {
        mesh.triangles().len() >= 8_192
            && rayon::current_thread_index().is_none()
            && rayon::current_num_threads() > 1
    }

    /// As `new`, with cooperative cancellation during cold construction.
    /// A true poll abandons only this caller's work and returns `None`.
    /// Concurrent callers may build independently. Only complete trees
    /// are shared, and cancellation never invalidates another reader.
    pub fn new_until(mesh: &'mesh TriMesh, stopped: impl Fn() -> bool + Sync) -> Option<Self> {
        if stopped() {
            return None;
        }
        let cache = &mesh.bvh_cache.0.ready;
        if cache.get().is_none() {
            let data = BvhData::build_until(
                mesh,
                Self::DEFAULT_LEAF_SIZE,
                Self::can_build_in_parallel(mesh),
                &stopped,
            )?;
            if stopped() {
                return None;
            }
            cache.get_or_init(|| Arc::new(data));
        }
        Some(Self::new(mesh))
    }

    /// Builds the hierarchy with a positive maximum leaf size.
    pub fn with_leaf_size(mesh: &'mesh TriMesh, leaf_size: usize) -> Result<Self, GeomError> {
        checked_range("BVH leaf size", leaf_size as f64, 1.0, usize::MAX as f64)?;
        if leaf_size == Self::DEFAULT_LEAF_SIZE {
            return Ok(Self::new(mesh));
        }
        let data = Arc::new(BvhData::build(
            mesh,
            leaf_size,
            rayon::current_num_threads() > 1,
        ));
        Ok(Self {
            mesh,
            data,
            simd_candidates: true,
        })
    }

    /// Selects whether batch candidate queries may use the detected vector ISA.
    pub fn with_simd_candidates(mut self, enabled: bool) -> Self {
        self.simd_candidates = enabled;
        self
    }

    /// Whether consumers may dispatch SIMD kernels using this hierarchy.
    pub fn simd_candidates_enabled(&self) -> bool {
        self.simd_candidates
    }

    /// Returns the source mesh. Query indices refer to its triangle order.
    pub fn mesh(&self) -> &'mesh TriMesh {
        self.mesh
    }

    /// Edges with uncanceled winding incidence, ordered by vertex IDs.
    ///
    /// The multiplicity is the absolute difference between forward and
    /// reverse incidences of nondegenerate triangles. Repeated users of the
    /// immutable mesh share the cached list.
    pub fn oriented_boundary_edges(&self) -> &[([u32; 2], usize)] {
        self.data.oriented_boundary.get_or_init(|| {
            self.mesh
                .edge_adjacency()
                .into_iter()
                .filter_map(|edge| {
                    let incidence = edge
                        .uses
                        .iter()
                        .filter(|usage| self.mesh.triangle_normal(usage.triangle).is_some());
                    let (mut forward, mut reverse) = (0_usize, 0_usize);
                    for usage in incidence {
                        if usage.forward {
                            forward += 1;
                        } else {
                            reverse += 1;
                        }
                    }
                    let multiplicity = forward.abs_diff(reverse);
                    (multiplicity != 0).then_some((edge.vertices, multiplicity))
                })
                .collect()
        })
    }

    /// Casts a two-sided ray over the inclusive interval [0, max_t].
    ///
    /// Equal parameters favor the smallest triangle index. Coplanar triangles
    /// are skipped. A non-finite origin or negative/NaN limit yields no hit.
    /// A limit of positive infinity is allowed.
    pub fn ray_cast(&self, origin: Point3, dir: Unit3, max_t: f64) -> Option<RayHit> {
        let ray = Ray::new(origin, dir, max_t)?;
        let mut best = None;
        if !self.data.nodes.is_empty() {
            self.ray_nearest(0, &ray, max_t, &mut best);
        }
        best
    }

    fn ray_nearest(&self, index: usize, ray: &Ray, max_t: f64, best: &mut Option<RayHit>) {
        let node = self.data.nodes[index];
        if !ray_box(&node.bounds, ray, best.map_or(max_t, |hit| hit.t)) {
            return;
        }
        match node.children {
            Children::Branch { right } => {
                self.ray_nearest(index + 1, ray, max_t, best);
                self.ray_nearest(right, ray, max_t, best);
            }
            Children::Leaf { start, count } => {
                for primitive in &self.data.primitives[start..start + count] {
                    if let Some(hit) =
                        self.hit(ray, primitive.triangle, best.map_or(max_t, |hit| hit.t))
                        && best.is_none_or(|previous| {
                            hit.t < previous.t
                                || (hit.t == previous.t && hit.triangle < previous.triangle)
                        })
                    {
                        *best = Some(hit);
                    }
                }
            }
        }
    }

    /// Returns all ray hits sorted by parameter and then triangle index.
    ///
    /// On a shared edge or vertex, each intersected noncoplanar triangle may
    /// contribute a hit at the same parameter. Limits are as in ray_cast.
    pub fn ray_cast_all(&self, origin: Point3, dir: Unit3, max_t: f64) -> Vec<RayHit> {
        let Some(ray) = Ray::new(origin, dir, max_t) else {
            return Vec::new();
        };
        let mut hits = Vec::new();
        self.visit_candidates(
            |bounds| ray_box(bounds, &ray, max_t),
            |triangle| {
                hits.extend(self.hit(&ray, triangle, max_t));
            },
        );
        hits.sort_unstable_by(|a, b| a.t.total_cmp(&b.t).then(a.triangle.cmp(&b.triangle)));
        hits
    }

    fn hit(&self, ray: &Ray, triangle: u32, max_t: f64) -> Option<RayHit> {
        let normal = self.mesh.triangle_normal(triangle)?;
        let (t, barycentric) = ray.triangle(self.mesh.triangle(triangle)?, max_t)?;
        Some(RayHit {
            t,
            triangle,
            face: self.mesh.face_of()[triangle as usize],
            point: ray.dir.mul_add(Point3::splat(t), ray.origin),
            normal,
            barycentric,
        })
    }

    /// Casts rays in input order. Each tuple is (origin, direction, max_t).
    pub fn ray_cast_batch(&self, queries: &[(Point3, Unit3, f64)]) -> Vec<Option<RayHit>> {
        queries
            .par_iter()
            .map(|&(p, d, t)| self.ray_cast(p, d, t))
            .collect()
    }

    /// Returns all hits per ray in input order.
    pub fn ray_cast_all_batch(&self, queries: &[(Point3, Unit3, f64)]) -> Vec<Vec<RayHit>> {
        queries
            .par_iter()
            .map(|&(p, d, t)| self.ray_cast_all(p, d, t))
            .collect()
    }

    /// Finds the closest point on a nondegenerate triangle within max_dist.
    ///
    /// The limit is inclusive and may be positive infinity. A non-finite
    /// point or negative/NaN limit yields no hit. Equal distances favor the
    /// smallest triangle index.
    pub fn closest_point(&self, p: Point3, max_dist: f64) -> Option<ClosestHit> {
        if !p.is_finite() || max_dist.is_nan() || max_dist < 0.0 || self.data.nodes.is_empty() {
            return None;
        }
        let limit_sq = max_dist * max_dist;
        let mut query = Nearest {
            p,
            limit_sq,
            prune_sq: round_prune_limit(limit_sq),
            hit: None,
            max_dist,
        };
        let root_dist = box_distance_sq(&self.data.nodes[0].bounds, p);
        self.closest_node(0, root_dist, &mut query);
        let (triangle, point, feature) = query.hit?;
        Some(ClosestHit {
            triangle,
            face: self.mesh.face_of()[triangle as usize],
            point,
            distance: norm(p - point),
            normal: self.mesh.triangle_normal(triangle)?,
            feature,
        })
    }

    /// Closest point on the specified mesh triangle, including its edges.
    ///
    /// Returns no hit for a missing or degenerate triangle or a non-finite query.
    pub fn closest_point_on_triangle(&self, p: Point3, triangle: u32) -> Option<ClosestHit> {
        if !p.is_finite() {
            return None;
        }
        let normal = self.mesh.triangle_normal(triangle)?;
        let (point, feature) = closest_on_triangle(p, self.mesh.triangle(triangle)?, normal)?;
        Some(ClosestHit {
            triangle,
            face: *self.mesh.face_of().get(triangle as usize)?,
            point,
            distance: norm(p - point),
            normal,
            feature,
        })
    }

    fn closest_node(&self, index: usize, lower_sq: f64, query: &mut Nearest) {
        if lower_sq > query.prune_sq {
            return;
        }
        match self.data.nodes[index].children {
            Children::Branch { right } => {
                let left = index + 1;
                let a = box_distance_sq(&self.data.nodes[left].bounds, query.p);
                let b = box_distance_sq(&self.data.nodes[right].bounds, query.p);
                if a <= b {
                    self.closest_node(left, a, query);
                    self.closest_node(right, b, query);
                } else {
                    self.closest_node(right, b, query);
                    self.closest_node(left, a, query);
                }
            }
            Children::Leaf { start, count } => {
                for primitive in &self.data.primitives[start..start + count] {
                    let i = primitive.triangle;
                    if box_distance_sq(&primitive.bounds, query.p) <= query.prune_sq
                        && let Some(normal) = self.mesh.triangle_normal(i)
                        && let Some(triangle) = self.mesh.triangle(i)
                        && let Some((nearest, feature)) =
                            closest_on_triangle(query.p, triangle, normal)
                    {
                        query.consider(i, nearest, feature);
                    }
                }
            }
        }
    }

    /// Finds closest points in input order. Each tuple is (point, max_dist).
    pub fn closest_point_batch(&self, queries: &[(Point3, f64)]) -> Vec<Option<ClosestHit>> {
        queries
            .par_iter()
            .map(|&(p, d)| self.closest_point(p, d))
            .collect()
    }

    /// Replaces out with ascending indices of triangles whose AABBs overlap
    /// the query, including touching bounds. This is a conservative candidate
    /// query. Empty boxes return no candidates.
    pub fn triangles_in_aabb(&self, bounds: &Aabb3, out: &mut Vec<u32>) -> Result<(), GeomError> {
        self.triangles_in_aabb_with_simd(bounds, out, false)
    }

    /// Candidate query with programmatic scalar or detected SIMD selection.
    pub fn triangles_in_aabb_with_simd(
        &self,
        bounds: &Aabb3,
        out: &mut Vec<u32>,
        simd: bool,
    ) -> Result<(), GeomError> {
        out.clear();
        if !bounds.min.is_finite() || !bounds.max.is_finite() {
            return Err(GeomError::NonFinite {
                what: "BVH query box",
            });
        }
        self.collect_candidates(BoundsQuery::Box(bounds), out, simd);
        Ok(())
    }

    /// Tests whether any triangle's closed bounds intersect the query box.
    pub fn any_triangle_in_aabb(&self, bounds: &Aabb3) -> Result<bool, GeomError> {
        if !bounds.min.is_finite() || !bounds.max.is_finite() {
            return Err(GeomError::NonFinite {
                what: "BVH query box",
            });
        }
        Ok(!self.data.nodes.is_empty() && !bounds.is_empty() && self.any_node_in_aabb(0, bounds))
    }

    fn any_node_in_aabb(&self, index: usize, bounds: &Aabb3) -> bool {
        let node = &self.data.nodes[index];
        if !packet::overlaps_nonempty(bounds, &node.bounds) {
            return false;
        }
        match node.children {
            Children::Branch { right } => {
                self.any_node_in_aabb(index + 1, bounds) || self.any_node_in_aabb(right, bounds)
            }
            Children::Leaf { start, count } => self.data.primitives[start..start + count]
                .iter()
                .any(|p| packet::overlaps_nonempty(bounds, &p.bounds)),
        }
    }

    /// Returns bounding-box candidates per query in input order.
    pub fn triangles_in_aabb_batch(&self, queries: &[Aabb3]) -> Vec<Result<Vec<u32>, GeomError>> {
        queries
            .par_iter()
            .map(|bounds| {
                let mut out = Vec::new();
                self.triangles_in_aabb_with_simd(bounds, &mut out, self.simd_candidates)?;
                Ok(out)
            })
            .collect()
    }

    /// Replaces out with ascending triangle indices covering the swept
    /// radius around the closed segment a..b, in any direction.
    ///
    /// Every triangle at Euclidean distance at most radius from the segment
    /// is included (including the end balls). Uses segment intersection with
    /// expanded triangle boxes, so candidates require narrow-phase filtering.
    /// Equal endpoints are valid. Radius must be finite and nonnegative.
    pub fn triangles_near_segment_cylinder(
        &self,
        a: Point3,
        b: Point3,
        radius: f64,
        out: &mut Vec<u32>,
    ) -> Result<(), GeomError> {
        self.triangles_near_segment_cylinder_with_simd(a, b, radius, out, false)
    }

    /// Swept candidates with programmatic scalar or detected SIMD selection.
    pub fn triangles_near_segment_cylinder_with_simd(
        &self,
        a: Point3,
        b: Point3,
        radius: f64,
        out: &mut Vec<u32>,
        simd: bool,
    ) -> Result<(), GeomError> {
        out.clear();
        let segment = SegmentBounds::new(a, b, radius)?;
        self.collect_candidates(
            BoundsQuery::Segment {
                test: &segment,
                bounds: segment.coarse(),
            },
            out,
            simd,
        );
        Ok(())
    }

    /// Replace `out` with ascending indices of triangle boxes intersecting
    /// `bounds` and potentially within Euclidean `radius` of `core`.
    /// The two tests are independent and include touching. A point core
    /// queries a sphere. Empty boxes return no candidates.
    pub fn triangles_near_box_in_aabb(
        &self,
        core: &Aabb3,
        radius: f64,
        bounds: &Aabb3,
        out: &mut Vec<u32>,
    ) -> Result<(), GeomError> {
        out.clear();
        checked_range("BVH box radius", radius, 0.0, f64::MAX)?;
        if [core, bounds]
            .iter()
            .any(|b| !b.min.is_finite() || !b.max.is_finite())
        {
            return Err(GeomError::NonFinite {
                what: "BVH query box",
            });
        }
        if core.is_empty() || bounds.is_empty() {
            return Ok(());
        }
        // A gap uses one subtraction, a square and at most two additions.
        // Widen outward for those roundings and the radius square. At the
        // limits of squared arithmetic retain the whole clipped set.
        let limit = radius * radius;
        if !limit.is_normal() {
            return self.triangles_in_aabb(bounds, out);
        }
        let limit = limit * (1.0 + 16.0 * f64::EPSILON);
        self.visit_candidates(
            |b| {
                if !packet::overlaps_nonempty(bounds, b) {
                    return false;
                }
                let gap = (core.min - b.max).max(b.min - core.max).max(Point3::ZERO);
                gap.length_squared() <= limit
            },
            |index| out.push(index),
        );
        packet::sort_candidates(out);
        Ok(())
    }

    /// Swept candidates restricted to triangle boxes that also intersect `bounds`.
    ///
    /// This equals filtering the sorted swept candidates by box intersection.
    pub fn triangles_near_segment_in_aabb(
        &self,
        a: Point3,
        b: Point3,
        radius: f64,
        bounds: &Aabb3,
        out: &mut Vec<u32>,
    ) -> Result<(), GeomError> {
        out.clear();
        let segment = SegmentBounds::new(a, b, radius)?;
        if !bounds.min.is_finite() || !bounds.max.is_finite() {
            return Err(GeomError::NonFinite {
                what: "BVH query box",
            });
        }
        // A triangle can intersect both boxes even when the boxes are
        // disjoint. In that case use the two tests separately.
        let coarse = segment.coarse();
        let intersection = Aabb3 {
            min: bounds.min.max(coarse.min),
            max: bounds.max.min(coarse.max),
        };
        if intersection.is_empty() {
            self.visit_candidates(
                |triangle| {
                    bounds.intersects(triangle)
                        && coarse.intersects(triangle)
                        && segment.overlaps_slabs(triangle)
                },
                |i| out.push(i),
            );
            out.sort_unstable();
        } else {
            self.collect_candidates(
                BoundsQuery::Segment {
                    test: &segment,
                    bounds: &intersection,
                },
                out,
                true,
            );
        }
        Ok(())
    }

    fn collect_candidates(&self, query: BoundsQuery<'_>, out: &mut Vec<u32>, simd: bool) {
        if self.data.nodes.is_empty() || query.bounds().is_empty() {
            return;
        }
        let arch = if simd {
            packet::arch()
        } else {
            pulp::Arch::Scalar
        };
        if matches!(arch, pulp::Arch::Scalar) {
            packet::visit_scalar(self, &query, 0, out);
        } else {
            arch.dispatch(packet::Visit {
                bvh: self,
                query,
                out,
            });
        }
        packet::sort_candidates(out);
    }

    /// Returns swept-segment candidates per (a, b, radius) in input order.
    pub fn triangles_near_segment_cylinder_batch(
        &self,
        queries: &[(Point3, Point3, f64)],
    ) -> Vec<Result<Vec<u32>, GeomError>> {
        queries
            .par_iter()
            .map(|&(a, b, radius)| {
                let mut out = Vec::new();
                self.triangles_near_segment_cylinder_with_simd(
                    a,
                    b,
                    radius,
                    &mut out,
                    self.simd_candidates,
                )?;
                Ok(out)
            })
            .collect()
    }

    fn visit_candidates(&self, overlaps: impl Fn(&Aabb3) -> bool, mut visit: impl FnMut(u32)) {
        if !self.data.nodes.is_empty() {
            self.visit_node(0, &overlaps, &mut visit);
        }
    }

    fn visit_node(
        &self,
        index: usize,
        overlaps: &impl Fn(&Aabb3) -> bool,
        visit: &mut impl FnMut(u32),
    ) {
        let node = self.data.nodes[index];
        if !overlaps(&node.bounds) {
            return;
        }
        match node.children {
            Children::Branch { right } => {
                self.visit_node(index + 1, overlaps, visit);
                self.visit_node(right, overlaps, visit);
            }
            Children::Leaf { start, count } => {
                for primitive in &self.data.primitives[start..start + count] {
                    if overlaps(&primitive.bounds) {
                        visit(primitive.triangle);
                    }
                }
            }
        }
    }

    /// Computes the nearest distance with sign from generalized winding.
    /// Distances are negative inside and zero on a hit of zero magnitude.
    pub fn signed_distance(&self, p: Point3, max_dist: f64) -> Option<f64> {
        let distance = self.closest_point(p, max_dist)?.distance;
        Some(if distance > 0.0 && self.is_inside(p) {
            -distance
        } else {
            distance
        })
    }

    /// Computes signed distances in input order as (point, max_dist).
    pub fn signed_distance_batch(&self, queries: &[(Point3, f64)]) -> Vec<Option<f64>> {
        queries
            .par_iter()
            .map(|&(p, d)| self.signed_distance(p, d))
            .collect()
    }
}

struct Nearest {
    p: Point3,
    limit_sq: f64,
    prune_sq: f64,
    max_dist: f64,
    hit: Option<(u32, Point3, TriangleFeature)>,
}

fn round_prune_limit(limit_sq: f64) -> f64 {
    // Round the squared bound out to preserve triangle ties during pruning.
    (limit_sq * (1.0 + 16.0 * f64::EPSILON)).next_up()
}

impl Nearest {
    fn consider(&mut self, triangle: u32, point: Point3, feature: TriangleFeature) {
        let delta = self.p - point;
        let sq = delta.length_squared();
        let better = if sq < self.limit_sq {
            true
        } else if sq == self.limit_sq {
            let distance = norm(delta);
            self.hit.map_or_else(
                || distance.is_finite() && distance <= self.max_dist,
                |(old_index, old_point, _)| {
                    let old_distance = norm(self.p - old_point);
                    distance < old_distance || (distance == old_distance && triangle < old_index)
                },
            )
        } else {
            false
        };
        if better {
            self.limit_sq = sq;
            self.prune_sq = round_prune_limit(sq);
            self.hit = Some((triangle, point, feature));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scattered_mesh() -> TriMesh {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        for i in 0..33_000 {
            let x = f64::from((i * 47) % 507);
            let y = f64::from((i * 23) % 389);
            let z = f64::from((i * 31) % 233);
            let id = vertices.len() as u32;
            let z = if i % 7 == 0 { -0.0 } else { z };
            let origin = Point3::new(x, y, z);
            vertices.extend([origin, origin + Point3::X, origin + Point3::Y]);
            triangles.push([id, id + 1, id + 2]);
        }
        let face = FaceId(0);
        TriMesh::new(
            vertices,
            triangles,
            vec![face; 33_000],
            vec![crate::FaceInfo {
                id: face,
                hint: crate::SurfaceHint::Freeform,
            }],
            Default::default(),
        )
        .unwrap()
    }

    #[test]
    fn interrupted_build_publishes_only_complete_trees() {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        let mesh = scattered_mesh();
        let polls = AtomicUsize::new(0);
        Bvh::new_until(&mesh, || {
            polls.fetch_add(1, Relaxed);
            false
        })
        .unwrap();
        let count = polls.load(Relaxed);
        assert!(count > 4);
        for at in [1, count / 2, count] {
            let mesh = scattered_mesh();
            polls.store(0, Relaxed);
            assert!(Bvh::new_until(&mesh, || polls.fetch_add(1, Relaxed) + 1 >= at).is_none());
            assert!(mesh.bvh_cache.0.ready.get().is_none());
            let retry = Bvh::new_until(&mesh, || false).unwrap();
            assert!(Arc::ptr_eq(&retry.data, &Bvh::new(&mesh).data));
            assert!(Bvh::new_until(&mesh, || true).is_none());
        }
    }

    #[test]
    fn a_stopped_parallel_child_cannot_yield_a_publishable_tree() {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        let mesh = scattered_mesh();
        let leaf = Bvh::DEFAULT_LEAF_SIZE;
        // The root splits into two large subtrees. Run the parallel
        // builder explicitly even on hosts with one default worker.
        let serial = BvhData::build(&mesh, leaf, false);
        let Children::Branch { right } = serial.nodes[0].children else {
            panic!()
        };
        for nodes in [&serial.nodes[1..right], &serial.nodes[right..]] {
            let count: usize = nodes
                .iter()
                .map(|node| match node.children {
                    Children::Leaf { count, .. } => count,
                    Children::Branch { .. } => 0,
                })
                .sum();
            assert!(count >= 4096);
        }
        for workers in [1, 2] {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(workers)
                .build()
                .unwrap();
            let polls = AtomicUsize::new(0);
            let build = |stop| {
                pool.install(|| {
                    BvhData::build_until(&mesh, leaf, true, &|| {
                        polls.fetch_add(1, Relaxed) + 1 == stop
                    })
                })
            };
            let complete = build(0).unwrap();
            assert_eq!(complete.nodes.len(), serial.nodes.len());
            let total = polls.load(Relaxed);
            // A single true poll isolates one failure. The sibling can
            // complete and no later poll can mask a lost child failure.
            for stop in [2, total] {
                polls.store(0, Relaxed);
                assert!(build(stop).is_none());
                assert!(polls.load(Relaxed) > 2);
            }
        }
        // The public entry adds a preflight poll before the root.
        let polls = AtomicUsize::new(0);
        assert!(Bvh::new_until(&mesh, || polls.fetch_add(1, Relaxed) == 2).is_none());
        assert!(mesh.bvh_cache.0.ready.get().is_none());
        assert_eq!(Bvh::new(&mesh).data.nodes.len(), serial.nodes.len());
    }

    #[test]
    fn interruptible_reader_never_queues_behind_a_serial_builder() {
        let mesh = scattered_mesh();
        let _busy = mesh.bvh_cache.0.serial.lock().unwrap();
        let reader = Bvh::new_until(&mesh, || false).unwrap();
        assert!(Arc::ptr_eq(
            &reader.data,
            mesh.bvh_cache.0.ready.get().unwrap()
        ));
    }

    #[test]
    fn ordinary_reader_can_publish_during_an_interrupted_build() {
        let mesh = scattered_mesh();
        let ready = std::sync::Barrier::new(2);
        let first = std::sync::atomic::AtomicBool::new(true);
        std::thread::scope(|scope| {
            let stopped = scope.spawn(|| {
                Bvh::new_until(&mesh, || {
                    if first.swap(false, std::sync::atomic::Ordering::Relaxed) {
                        return false;
                    }
                    ready.wait();
                    ready.wait();
                    true
                })
            });
            ready.wait();
            let ordinary = Bvh::new(&mesh);
            ready.wait();
            assert!(stopped.join().unwrap().is_none());
            assert!(Arc::ptr_eq(
                &ordinary.data,
                &Bvh::new_until(&mesh, || false).unwrap().data
            ));
        });
    }

    #[test]
    fn parallel_sah_preserves_serial_tree_bits_and_primitive_order() {
        let mesh = scattered_mesh();
        let serial = BvhData::build(&mesh, Bvh::DEFAULT_LEAF_SIZE, false);
        let parallel = rayon::ThreadPoolBuilder::new()
            .num_threads(8)
            .build()
            .unwrap()
            .install(|| BvhData::build(&mesh, Bvh::DEFAULT_LEAF_SIZE, true));
        let bits = |p: Point3| p.to_array().map(f64::to_bits);
        let bounds = |b: Aabb3| (bits(b.min), bits(b.max));
        assert_eq!(serial.nodes.len(), parallel.nodes.len());
        for (a, b) in serial.nodes.iter().zip(&parallel.nodes) {
            assert_eq!(
                (bounds(a.bounds), a.children),
                (bounds(b.bounds), b.children)
            );
        }
        assert_eq!(serial.primitives.len(), parallel.primitives.len());
        for (a, b) in serial.primitives.iter().zip(&parallel.primitives) {
            assert_eq!(
                (a.triangle, bounds(a.bounds), bits(a.center)),
                (b.triangle, bounds(b.bounds), bits(b.center))
            );
        }

        let hierarchy = Bvh::new(&mesh);
        let cloned_mesh = mesh.clone();
        let other = Bvh::new(&cloned_mesh).with_simd_candidates(false);
        assert!(Arc::ptr_eq(&hierarchy.data, &other.data));
        assert!(hierarchy.data.winding.get().is_none());
        let point = Point3::new(-10.0, 0.0, 0.0);
        assert_eq!(
            hierarchy.winding_number(point).to_bits(),
            other.winding_number(point).to_bits()
        );
        assert!(hierarchy.data.winding.get().is_some());
    }
}
