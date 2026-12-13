use chipwise_cutter::Assembly;
use chipwise_geom::{
    Aabb3, Bvh, FaceId, Point3, RemovalCylinder, TriMesh, Vec3, removal::RemovalVolumes,
};
use serde::{Deserialize, Serialize};
use std::{
    f64::consts::{PI, TAU},
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Mutex, OnceLock},
};

use super::{
    axial::AxialCache,
    removal_cylinder::{ClearColumn, headroom_columns, pilot_columns},
    support::{ContactError, candidate_triangles, invalid},
};

/// The rule applied to a scene obstacle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObstacleKind {
    /// Finished part geometry, optionally with stock-to-leave allowance.
    Part,
    /// Workholding or setup geometry.
    Fixture,
    /// In-process material that cutting surfaces may enter.
    Stock,
    /// A fixed machine body represented in the part frame.
    Machine,
}

/// A location on an obstacle boundary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoundaryPoint {
    /// Location in the part frame.
    pub point: Point3,
    /// Source face, when available.
    pub face_id: Option<FaceId>,
}

/// An exact planar boundary primitive supplied to the clearance narrow phase.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoundaryTriangle {
    /// The three vertices in the part frame.
    pub vertices: [Point3; 3],
    /// Source face, when available.
    pub face_id: Option<FaceId>,
}

/// Boundary and occupancy queries for one obstacle.
///
/// A source must cover its entire modeled boundary and supply candidates in a
/// stable order. The narrow phase treats each returned triangle as geometry.
/// Use a fixed snapshot for each query, including all poses in a sweep.
pub trait DistanceSource: Send + Sync {
    /// An enclosing box, or None for an empty obstacle.
    fn bounds(&self) -> Option<Aabb3>;

    /// A nearest boundary point, or None for an empty obstacle.
    fn nearest_boundary(&self, point: Point3) -> Option<BoundaryPoint>;

    /// As [Self::nearest_boundary], with cooperative cancellation. A stopped
    /// query returns [ContactError::Stopped], never an empty boundary or a
    /// partial answer. The default checks once before the ordinary query.
    fn nearest_boundary_until(
        &self,
        point: Point3,
        canceled: &std::sync::atomic::AtomicBool,
    ) -> Result<Option<BoundaryPoint>, ContactError> {
        if canceled.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(ContactError::Stopped { location: point });
        }
        Ok(self.nearest_boundary(point))
    }

    /// Nearest boundary points in input order.
    fn nearest_boundary_batch(&self, points: &[Point3]) -> Vec<Option<BoundaryPoint>> {
        points
            .iter()
            .map(|&point| self.nearest_boundary(point))
            .collect()
    }

    /// Visits all boundary triangles intersecting the box, allowing false positives.
    fn boundary_candidates(
        &self,
        bounds: &Aabb3,
        visit: &mut dyn FnMut(BoundaryTriangle),
    ) -> Result<(), ContactError>;

    /// Optional triangle index for oriented candidate gathering.
    ///
    /// The BVH must index the same complete boundary and face IDs that
    /// `boundary_candidates` supplies, in the same triangle order. The
    /// default keeps gathering candidates through `boundary_candidates`.
    fn boundary_bvh(&self) -> Option<&Bvh<'_>> {
        None
    }

    /// The full content of an obstacle whose queries are equivalent to
    /// [`MeshSource`]. Return None when occupancy or clearance bounds
    /// depend on anything beyond this mesh.
    fn fingerprint_mesh(&self) -> Option<&TriMesh> {
        None
    }

    /// Whether the point is in modeled material.
    fn contains(&self, point: Point3) -> bool;

    /// Material occupancy in input order.
    fn contains_batch(&self, points: &[Point3]) -> Vec<bool> {
        points.iter().map(|&point| self.contains(point)).collect()
    }

    /// Whether signed boundary distance is globally 1-Lipschitz.
    ///
    /// This holds for a coherently closed boundary whose occupancy changes
    /// only at that boundary. An open or approximate occupancy model should
    /// keep the default.
    fn signed_distance_is_lipschitz(&self) -> bool {
        false
    }

    /// A certified radius around a known exterior point in which occupancy stays exterior.
    ///
    /// Used for swept queries with open boundaries. Returning zero is safe
    /// and can make a move indeterminate. Distance is to the nearest triangle.
    fn outside_radius(&self, _point: Point3, _distance: f64) -> f64 {
        0.0
    }

    /// Classifies an open source's probe and returns its exterior radius.
    ///
    /// The probe must be off the boundary. The supplied distance is a
    /// nonnegative lower bound on its distance to the nearest triangle.
    fn open_probe(&self, point: Point3, distance: f64) -> (bool, f64) {
        let inside = self.contains(point);
        let radius = if inside {
            0.0
        } else {
            self.outside_radius(point, distance)
        };
        (inside, radius)
    }
}

impl DistanceSource for &dyn DistanceSource {
    fn bounds(&self) -> Option<Aabb3> {
        (**self).bounds()
    }

    fn nearest_boundary(&self, point: Point3) -> Option<BoundaryPoint> {
        (**self).nearest_boundary(point)
    }

    fn nearest_boundary_until(
        &self,
        point: Point3,
        canceled: &std::sync::atomic::AtomicBool,
    ) -> Result<Option<BoundaryPoint>, ContactError> {
        (**self).nearest_boundary_until(point, canceled)
    }

    fn nearest_boundary_batch(&self, points: &[Point3]) -> Vec<Option<BoundaryPoint>> {
        (**self).nearest_boundary_batch(points)
    }

    fn boundary_candidates(
        &self,
        bounds: &Aabb3,
        visit: &mut dyn FnMut(BoundaryTriangle),
    ) -> Result<(), ContactError> {
        (**self).boundary_candidates(bounds, visit)
    }

    fn boundary_bvh(&self) -> Option<&Bvh<'_>> {
        (**self).boundary_bvh()
    }

    fn fingerprint_mesh(&self) -> Option<&TriMesh> {
        (**self).fingerprint_mesh()
    }

    fn contains(&self, point: Point3) -> bool {
        (**self).contains(point)
    }

    fn contains_batch(&self, points: &[Point3]) -> Vec<bool> {
        (**self).contains_batch(points)
    }

    fn signed_distance_is_lipschitz(&self) -> bool {
        (**self).signed_distance_is_lipschitz()
    }

    fn outside_radius(&self, point: Point3, distance: f64) -> f64 {
        (**self).outside_radius(point, distance)
    }

    fn open_probe(&self, point: Point3, distance: f64) -> (bool, f64) {
        (**self).open_probe(point, distance)
    }
}

/// A triangle mesh and its owned BVH.
pub struct MeshSource<'mesh> {
    bvh: Bvh<'mesh>,
    // The oriented boundary chain after opposite edge uses cancel.
    edges: Vec<BoundaryEdge>,
    boundary_length: f64,
    probe_cache: Option<ProbeCache>,
}

const PROBE_CACHE_SIZE: usize = 2048;

struct ProbeCache {
    occupancy: Mutex<Box<[Option<ProbeSample>]>>,
    nearest: Mutex<Box<[Option<NearestSample>]>>,
}

#[derive(Clone, Copy)]
struct ProbeSample {
    key: [u64; 3],
    slack: f64,
    inside: bool,
    integral: Option<f64>,
}

#[derive(Clone, Copy)]
struct NearestSample {
    key: [u64; 3],
    point: Option<BoundaryPoint>,
}

fn probe_slot(key: [u64; 3]) -> usize {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    (hasher.finish() % PROBE_CACHE_SIZE as u64) as usize
}

impl<'mesh> MeshSource<'mesh> {
    /// Builds a BVH over a borrowed mesh.
    pub fn new(mesh: &'mesh TriMesh) -> Self {
        Self::with_backend(mesh, crate::ContactBackend::default())
    }

    /// Builds a BVH with the selected triangle-candidate backend.
    pub fn with_backend(mesh: &'mesh TriMesh, backend: crate::ContactBackend) -> Self {
        Self::from_bvh(Bvh::new(mesh).with_simd_candidates(backend == crate::ContactBackend::Simd))
    }

    /// Reuses an existing BVH.
    pub fn from_bvh(bvh: Bvh<'mesh>) -> Self {
        let mesh = bvh.mesh();
        let edges: Vec<_> = bvh
            .oriented_boundary_edges()
            .iter()
            .filter_map(|&(edge, multiplicity)| {
                let [start, end] = edge.map(|i| mesh.vertices()[i as usize]);
                let delta = end - start;
                let length = norm(delta);
                (length > 0.0).then(|| BoundaryEdge {
                    start,
                    dir: delta / length,
                    length,
                    multiplicity: multiplicity as f64,
                })
            })
            .collect();
        let boundary_length = edges
            .iter()
            .map(|edge| edge.length * edge.multiplicity)
            .sum();
        // Neighboring cutting chords share endpoints, often on different
        // Rayon workers. Cache a bounded set of exact probe queries per mesh.
        let probe_cache = (!edges.is_empty()).then(|| ProbeCache {
            occupancy: Mutex::new(vec![None; PROBE_CACHE_SIZE].into_boxed_slice()),
            nearest: Mutex::new(vec![None; PROBE_CACHE_SIZE].into_boxed_slice()),
        });
        Self {
            bvh,
            edges,
            boundary_length,
            probe_cache,
        }
    }
}

impl DistanceSource for MeshSource<'_> {
    fn bounds(&self) -> Option<Aabb3> {
        (!self.bvh.mesh().triangles().is_empty()).then(|| self.bvh.mesh().bounds())
    }

    fn nearest_boundary(&self, point: Point3) -> Option<BoundaryPoint> {
        let query = || {
            self.bvh
                .closest_point(point, f64::INFINITY)
                .map(|hit| BoundaryPoint {
                    point: hit.point,
                    face_id: Some(hit.face),
                })
        };
        let Some(cache) = &self.probe_cache else {
            return query();
        };
        let key = point.to_array().map(f64::to_bits);
        let index = probe_slot(key);
        if let Ok(samples) = cache.nearest.lock()
            && let Some(sample) = samples[index].filter(|sample| sample.key == key)
        {
            return sample.point;
        }
        let point = query();
        if let Ok(mut samples) = cache.nearest.lock() {
            samples[index] = Some(NearestSample { key, point });
        }
        point
    }

    fn boundary_candidates(
        &self,
        bounds: &Aabb3,
        visit: &mut dyn FnMut(BoundaryTriangle),
    ) -> Result<(), ContactError> {
        let mut indices = Vec::new();
        candidate_triangles(&self.bvh, bounds, &mut indices)
            .map_err(|error| invalid(bounds.center(), error.to_string()))?;
        let mesh = self.bvh.mesh();
        for index in indices {
            if let Some(vertices) = mesh.triangle(index) {
                visit(BoundaryTriangle {
                    vertices,
                    face_id: Some(mesh.face_of()[index as usize]),
                });
            }
        }
        Ok(())
    }

    fn boundary_bvh(&self) -> Option<&Bvh<'_>> {
        Some(&self.bvh)
    }

    fn fingerprint_mesh(&self) -> Option<&TriMesh> {
        Some(self.bvh.mesh())
    }

    fn contains(&self, point: Point3) -> bool {
        self.bvh.is_inside(point)
    }

    fn signed_distance_is_lipschitz(&self) -> bool {
        self.edges.is_empty()
    }

    fn outside_radius(&self, point: Point3, distance: f64) -> f64 {
        if distance <= 0.0 || !distance.is_finite() {
            return 0.0;
        }
        self.exterior_radius(point, distance, self.exterior_slack(point), &mut None)
    }

    fn open_probe(&self, point: Point3, distance: f64) -> (bool, f64) {
        if distance <= 0.0 || !distance.is_finite() {
            return (self.contains(point), 0.0);
        }
        let Some(cache) = &self.probe_cache else {
            return self.classify_open_probe(point, distance);
        };
        let key = point.to_array().map(f64::to_bits);
        let index = probe_slot(key);
        let cached = cache
            .occupancy
            .lock()
            .ok()
            .and_then(|samples| samples[index].filter(|sample| sample.key == key));
        let mut sample = cached.unwrap_or_else(|| {
            let slack = self.exterior_slack(point);
            ProbeSample {
                key,
                slack,
                inside: !(slack > 0.0 && slack.is_finite()) && self.contains(point),
                integral: None,
            }
        });
        // Winding and the ribbon integral depend only on the probe point.
        // Keep the caller's own distance bound when deriving the radius.
        let radius = self.exterior_radius(point, distance, sample.slack, &mut sample.integral);
        if cached.is_none_or(|old| old.integral.is_none() && sample.integral.is_some())
            && let Ok(mut samples) = cache.occupancy.lock()
        {
            samples[index] = Some(sample);
        }
        (sample.inside, radius)
    }
}

impl MeshSource<'_> {
    fn classify_open_probe(&self, point: Point3, distance: f64) -> (bool, f64) {
        let slack = self.exterior_slack(point);
        if slack > 0.0 && slack.is_finite() {
            // The same winding estimate proves the probe exterior and
            // budgets its variation. Close to the cutoff, the original
            // inside test retains its direct-sum fallback.
            (
                false,
                self.exterior_radius(point, distance, slack, &mut None),
            )
        } else {
            (self.contains(point), 0.0)
        }
    }

    fn exterior_slack(&self, point: Point3) -> f64 {
        0.5 - self.bvh.winding_number(point) - Bvh::DEFAULT_WINDING_ERROR - 0.005
    }

    fn exterior_radius(
        &self,
        point: Point3,
        distance: f64,
        slack: f64,
        integral: &mut Option<f64>,
    ) -> f64 {
        if !slack.is_finite() || slack <= 0.0 {
            return 0.0;
        }
        // Translate the surface by h while the point stays fixed. Within d/2
        // the surface cannot cross the point. The change in solid angle
        // equals the flux through the ribbons swept by the boundary edges.
        let half = distance / 2.0;
        let budget = slack * (2.0 * TAU);
        let coarse = (budget * (half / self.boundary_length) * half).min(half);
        if coarse == half {
            return coarse;
        }
        // Along an edge at perpendicular distance b, the integral of
        // 1/(b²+x²) over the entire line is π/b. The finite segment also
        // admits length/min_distance². A translation of at most d/2 can
        // decrease every distance to the edge by at most a factor of two.
        let integral = *integral.get_or_insert_with(|| {
            self.edges
                .iter()
                .map(|edge| edge.integral_bound(point))
                .sum()
        });
        if integral.is_finite() && integral > 0.0 {
            (budget / (4.0 * integral)).min(half).max(coarse)
        } else {
            coarse
        }
    }
}

struct BoundaryEdge {
    start: Point3,
    dir: Vec3,
    length: f64,
    multiplicity: f64,
}

impl BoundaryEdge {
    fn integral_bound(&self, point: Point3) -> f64 {
        let delta = point - self.start;
        let along = delta.dot(self.dir).clamp(0.0, self.length);
        #[cfg(test)]
        if super::axial::pruning_disabled() {
            let pad = 128.0 * f64::EPSILON * (1.0 + norm(delta) + self.length);
            let segment = (norm(delta - self.dir * along) - pad).max(0.0);
            let line = (norm(delta.cross(self.dir)) - pad).max(0.0);
            return (self.length / segment / segment).min(PI / line) * self.multiplicity;
        }
        let pad = 128.0 * f64::EPSILON * (1.0 + edge_norm(delta) + self.length);
        let segment = (edge_norm(delta - self.dir * along) - pad).max(0.0);
        let segment_squared = segment * segment;
        let segment_bound = if segment_squared.is_normal() {
            // Keep the rounded square a lower bound on the denominator.
            self.length / segment_squared.next_down()
        } else {
            self.length / segment / segment
        };
        // The line is at most as far away as the segment. For a short
        // edge the finite-segment bound already wins, even with slack
        // for rounding in the comparison.
        let bound = if self.length <= (PI / 2.0) * segment {
            segment_bound
        } else {
            let line = (edge_norm(delta.cross(self.dir)) - pad).max(0.0);
            segment_bound.min(PI / line)
        };
        bound * self.multiplicity
    }
}

fn edge_norm(value: Vec3) -> f64 {
    let squared = value.length_squared();
    if squared.is_normal() {
        squared.sqrt()
    } else {
        norm(value)
    }
}

fn norm(value: Vec3) -> f64 {
    chipwise_trig::hypot(chipwise_trig::hypot(value.x, value.y), value.z)
}

pub(super) struct Obstacle<'scene> {
    pub name: String,
    pub kind: ObstacleKind,
    pub source: Box<dyn DistanceSource + 'scene>,
    pub required_clearance: f64,
    pub allowance: f64,
    pub axial_cache: AxialCache,
    pub pilot_columns: Vec<ClearColumn>,
    pub headroom_columns: Vec<ClearColumn>,
    // Headroom for scenes whose removal was never prepared, built on first use.
    pub default_headroom: OnceLock<Vec<ClearColumn>>,
}

/// Ordered collection of fixed obstacles for a planning query.
#[derive(Default)]
pub struct ClearanceScene<'scene> {
    backend: crate::ContactBackend,
    pub(super) obstacles: Vec<Obstacle<'scene>>,
    pub(super) removal_cylinders: Vec<RemovalCylinder>,
    pub(super) authorized_removal: RemovalVolumes,
}

/// Read-only obstacle inputs in a clearance scene.
pub struct SceneObstacle<'a> {
    /// The name used in diagnostics.
    pub name: &'a str,
    /// Clearance rule applied to the obstacle.
    pub kind: ObstacleKind,
    /// Minimum required clearance in millimetres.
    pub required_clearance: f64,
    /// Cutting allowance in millimetres.
    pub allowance: f64,
    /// Source of the boundary and occupancy queries.
    pub source: &'a dyn DistanceSource,
}

impl<'scene> ClearanceScene<'scene> {
    /// Creates an empty scene. An empty scene has unbounded clearance.
    pub fn new() -> Self {
        Self::default()
    }

    /// Certify air around finite thread removals against the finished part.
    /// These local proofs cover pilots and headroom. Unresolved volumes
    /// fall back to the regular clearance query.
    pub fn prepare_removal_clearance(&mut self, assembly: &Assembly, tolerance: f64) {
        if self.removal_cylinders.is_empty() || !tolerance.is_finite() || tolerance <= 0.0 {
            return;
        }
        let simd = self.backend == crate::ContactBackend::Simd;
        for obstacle in &mut self.obstacles {
            if obstacle.kind == ObstacleKind::Part {
                obstacle.pilot_columns = pilot_columns(
                    obstacle.source.as_ref(),
                    assembly,
                    &self.removal_cylinders,
                    tolerance,
                    simd,
                );
                obstacle.headroom_columns = headroom_columns(
                    obstacle.source.as_ref(),
                    &self.removal_cylinders,
                    tolerance,
                    simd,
                );
            }
        }
    }

    /// Creates an empty scene with the specified contact backend.
    pub fn with_backend(backend: crate::ContactBackend) -> Self {
        Self {
            backend,
            ..Self::default()
        }
    }

    /// Backend used by the scene's mesh candidate queries.
    pub fn backend(&self) -> crate::ContactBackend {
        self.backend
    }

    fn mesh_source(&self, mesh: &'scene TriMesh) -> MeshSource<'scene> {
        MeshSource::with_backend(mesh, self.backend)
    }

    /// Set the closed volumes where cutting surfaces may enter the part.
    /// Fixtures, stock, and non-cutting surfaces retain their original rules.
    pub fn set_authorized_removal(&mut self, volumes: RemovalVolumes) {
        self.removal_cylinders = volumes.cylinders().copied().collect();
        self.authorized_removal = volumes;
        for obstacle in &mut self.obstacles {
            obstacle.pilot_columns.clear();
            obstacle.headroom_columns.clear();
            obstacle.default_headroom = OnceLock::new();
        }
    }

    /// Closed volumes where cutting surfaces may enter the part.
    pub fn authorized_removal(&self) -> &RemovalVolumes {
        &self.authorized_removal
    }

    /// Returns the boundary index for the supplied part mesh, if registered.
    pub fn part_bvh(&self, part: &TriMesh) -> Option<&Bvh<'_>> {
        self.obstacles
            .iter()
            .filter(|obstacle| obstacle.kind == ObstacleKind::Part)
            .filter_map(|obstacle| obstacle.source.boundary_bvh())
            .find(|bvh| std::ptr::eq(bvh.mesh(), part))
    }

    /// Visit obstacle inputs in insertion order, including tie-breaking order
    /// for otherwise identical clearance witnesses.
    pub fn obstacles(&self) -> impl ExactSizeIterator<Item = SceneObstacle<'_>> {
        self.obstacles.iter().map(|obstacle| SceneObstacle {
            name: &obstacle.name,
            kind: obstacle.kind,
            required_clearance: obstacle.required_clearance,
            allowance: obstacle.allowance,
            source: obstacle.source.as_ref(),
        })
    }

    /// Borrow the sources of the remaining bodies, preserving clearance rules
    /// and their insertion order.
    pub fn without_kind(&self, excluded: ObstacleKind) -> ClearanceScene<'_> {
        ClearanceScene {
            backend: self.backend,
            obstacles: self
                .obstacles()
                .filter(|body| body.kind != excluded)
                .map(|body| Obstacle {
                    name: body.name.to_owned(),
                    kind: body.kind,
                    source: Box::new(body.source),
                    required_clearance: body.required_clearance,
                    allowance: body.allowance,
                    axial_cache: AxialCache::default(),
                    pilot_columns: Vec::new(),
                    headroom_columns: Vec::new(),
                    default_headroom: OnceLock::new(),
                })
                .collect(),
            authorized_removal: self.authorized_removal.clone(),
            removal_cylinders: self.removal_cylinders.clone(),
        }
    }

    /// Adds a named mesh with the specified clearance and zero allowance.
    pub fn add_mesh(
        &mut self,
        name: impl Into<String>,
        kind: ObstacleKind,
        mesh: &'scene TriMesh,
        required_clearance: f64,
    ) -> Result<(), ContactError> {
        self.add_source(name, kind, self.mesh_source(mesh), required_clearance, 0.0)
    }

    /// Adds a part mesh with a separate cutting allowance.
    pub fn add_part(
        &mut self,
        name: impl Into<String>,
        mesh: &'scene TriMesh,
        required_clearance: f64,
        allowance: f64,
    ) -> Result<(), ContactError> {
        self.add_source(
            name,
            ObstacleKind::Part,
            self.mesh_source(mesh),
            required_clearance,
            allowance,
        )
    }

    /// Adds a custom boundary and occupancy source.
    ///
    /// Clearance must be finite and nonnegative. Only a part accepts a
    /// nonzero allowance. Negative allowances permit cutting into the design.
    pub fn add_source(
        &mut self,
        name: impl Into<String>,
        kind: ObstacleKind,
        source: impl DistanceSource + 'scene,
        required_clearance: f64,
        allowance: f64,
    ) -> Result<(), ContactError> {
        if !required_clearance.is_finite()
            || required_clearance < 0.0
            || !allowance.is_finite()
            || (kind != ObstacleKind::Part && allowance != 0.0)
        {
            return Err(invalid(
                Point3::ZERO,
                "Supply a finite, nonnegative clearance and a finite allowance for the part only",
            ));
        }
        self.obstacles.push(Obstacle {
            name: name.into(),
            kind,
            source: Box::new(source),
            required_clearance,
            allowance,
            axial_cache: AxialCache::default(),
            pilot_columns: Vec::new(),
            headroom_columns: Vec::new(),
            default_headroom: OnceLock::new(),
        });
        Ok(())
    }
}

impl MeshSource<'_> {
    // WP-11 also has to certify inside spans on a radial chart. Use the
    // same swept boundary-ribbon bound as the exterior occupancy query.
    pub(super) fn inside_radius(&self, point: Point3, distance: f64) -> f64 {
        if distance <= 0.0 || !distance.is_finite() {
            return 0.0;
        }
        let slack = self.bvh.winding_number(point) - 0.5 - Bvh::DEFAULT_WINDING_ERROR - 0.005;
        if !slack.is_finite() || slack <= 0.0 {
            return 0.0;
        }
        let half = distance / 2.0;
        let budget = slack * (2.0 * TAU);
        let coarse = (budget * (half / self.boundary_length) * half).min(half);
        if coarse == half {
            return coarse;
        }
        let integral: f64 = self
            .edges
            .iter()
            .map(|edge| edge.integral_bound(point))
            .sum();
        if integral.is_finite() && integral > 0.0 {
            (budget / (4.0 * integral)).min(half).max(coarse)
        } else {
            coarse
        }
    }
}
