//! Extrinsic edge equalization after Botsch and Kobbelt (2004).
//! Remeshing is a solver-private approximation of the working region.

use crate::{Field, Seeds, SurfaceField, heat};
use chipwise_geom::{Bvh, FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, TriMesh, Vec3};
use rayon::prelude::*;
use serde::Serialize;
use serde_json::json;
use std::{
    cmp::Ordering,
    collections::{BTreeSet, BinaryHeap},
    time::Instant,
};

const ROUNDS: usize = 4;
const TRIANGLE_LIMIT: usize = 800_000;
const SPLIT_RATIO: f64 = 4.0 / 3.0;
const COLLAPSE_RATIO: f64 = 4.0 / 5.0;
const INITIAL_COLLAPSE_RATIO: f64 = 0.7;
const SLIVER_ANGLE_RAD: f64 = 5.0 * std::f64::consts::PI / 180.0;
// An edge beyond this dihedral angle remains a piecewise-linear feature.
const CREASE_RAD: f64 = 35.0 * std::f64::consts::PI / 180.0;
const MOVE_NORMAL_COS: f64 = 0.5;
const DEVIATION_SAMPLES: usize = 8192;

type Edge = [u32; 2];
type Triangle = [u32; 3];

fn edge(a: u32, b: u32) -> Edge {
    [a.min(b), a.max(b)]
}

fn triangle_edges([a, b, c]: Triangle) -> [Edge; 3] {
    [edge(a, b), edge(b, c), edge(c, a)]
}

#[derive(Default, Serialize)]
struct Operations {
    splits: usize,
    collapses: usize,
    flips: usize,
    relaxed_vertices: usize,
    rejected_splits: usize,
    rejected_projection: usize,
}

#[derive(Clone, Copy, PartialEq)]
struct Split {
    edge: Edge,
    length: f64,
}

impl Eq for Split {}

impl PartialOrd for Split {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Split {
    fn cmp(&self, other: &Self) -> Ordering {
        self.length
            .total_cmp(&other.length)
            .then_with(|| other.edge.cmp(&self.edge))
    }
}

struct EditMesh {
    points: Vec<Vec3>,
    faces: Vec<Option<Triangle>>,
    incident: Vec<Vec<usize>>,
    fixed: Vec<bool>,
    protected: BTreeSet<Edge>,
    boundary: BTreeSet<Edge>,
    seeds: BTreeSet<Edge>,
    face_count: usize,
    stats: Operations,
}

impl EditMesh {
    fn new(mesh: &TriMesh, bvh: &Bvh<'_>, seeds: &Seeds) -> Result<Self, String> {
        let mut result = Self {
            points: mesh.vertices().to_vec(),
            faces: Vec::new(),
            incident: vec![Vec::new(); mesh.vertices().len()],
            fixed: vec![false; mesh.vertices().len()],
            protected: BTreeSet::new(),
            boundary: BTreeSet::new(),
            seeds: seeds.edges.iter().map(|&[a, b]| edge(a, b)).collect(),
            face_count: mesh.triangles().len(),
            stats: Operations::default(),
        };
        for &tri in mesh.triangles() {
            result.append_face(tri);
        }
        let min_cos = CREASE_RAD.cos();
        for e in mesh.edge_adjacency() {
            let protected = match e.uses.as_slice() {
                [left, right] => {
                    let cosine = mesh
                        .triangle_normal(left.triangle)
                        .zip(mesh.triangle_normal(right.triangle))
                        .map_or(-1.0, |(a, b)| a.get().dot(b.get()));
                    left.forward == right.forward || cosine < min_cos
                }
                [_] => {
                    result.boundary.insert(e.vertices);
                    true
                }
                _ => true,
            };
            if protected {
                result.pin(e.vertices);
            }
        }
        for &v in &seeds.vertices {
            *result.fixed.get_mut(v as usize).ok_or_else(|| {
                format!("remesh: source vertex {v} is outside the working mesh")
            })? = true;
        }
        for &[a, b] in &seeds.edges {
            if a == b
                || a as usize >= result.points.len()
                || b as usize >= result.points.len()
                || result.edge_faces([a, b]).is_empty()
            {
                return Err(format!("remesh: source edge [{a}, {b}] is absent"));
            }
            result.pin(edge(a, b));
        }
        for &p in &seeds.points {
            let hit = bvh
                .closest_point(p, f64::INFINITY)
                .ok_or("remesh: point source has no surface projection")?;
            // Keep its containing patch in place. The heat solver interprets
            // the point on the resulting surface, with its original position.
            for e in triangle_edges(mesh.triangles()[hit.triangle as usize]) {
                result.pin(e);
            }
        }
        Ok(result)
    }

    fn pin(&mut self, e: Edge) {
        self.protected.insert(e);
        for v in e {
            self.fixed[v as usize] = true;
        }
    }

    fn append_face(&mut self, tri: Triangle) {
        let slot = self.faces.len();
        self.faces.push(None);
        self.set_face(slot, Some(tri));
    }

    fn set_face(&mut self, slot: usize, tri: Option<Triangle>) {
        if let Some(old) = self.faces[slot] {
            for v in old {
                let uses = &mut self.incident[v as usize];
                let i = uses
                    .iter()
                    .position(|&i| i == slot)
                    .expect("face must exist in its vertex star");
                uses.swap_remove(i);
            }
        }
        if let Some(new) = tri {
            for v in new {
                self.incident[v as usize].push(slot);
            }
        }
        self.faces[slot] = tri;
    }

    fn edges(&self) -> Vec<Edge> {
        let mut edges: Vec<_> = self
            .faces
            .iter()
            .flatten()
            .flat_map(|&tri| triangle_edges(tri))
            .collect();
        edges.sort_unstable();
        edges.dedup();
        edges
    }

    fn edge_faces(&self, [a, b]: Edge) -> Vec<usize> {
        let (left, right) = if self.incident[a as usize].len() <= self.incident[b as usize].len() {
            (a, b)
        } else {
            (b, a)
        };
        self.incident[left as usize]
            .iter()
            .copied()
            .filter(|&i| self.faces[i].is_some_and(|tri| tri.contains(&right)))
            .collect()
    }

    fn neighbors(&self, v: u32) -> Vec<u32> {
        let mut neighbors: Vec<_> = self.incident[v as usize]
            .iter()
            .flat_map(|&i| self.faces[i].unwrap())
            .filter(|&w| w != v)
            .collect();
        neighbors.sort_unstable();
        neighbors.dedup();
        neighbors
    }

    fn edge_length(&self, [a, b]: Edge) -> f64 {
        self.points[a as usize].distance(self.points[b as usize])
    }

    fn queue_split(&self, pending: &mut BinaryHeap<Split>, e: Edge, limit: f64) {
        let length = self.edge_length(e);
        if length > limit {
            pending.push(Split { edge: e, length });
        }
    }

    fn split_long(&mut self, bvh: &Bvh<'_>, target: f64) -> Result<(), String> {
        let limit = target * SPLIT_RATIO;
        let mut pending = BinaryHeap::new();
        for e in self.edges() {
            self.queue_split(&mut pending, e, limit);
        }
        while let Some(Split { edge: e, .. }) = pending.pop() {
            let face_ids = self.edge_faces(e);
            if face_ids.is_empty() {
                continue;
            }
            let [a, b] = e;
            let middle = self.points[a as usize].lerp(self.points[b as usize], 0.5);
            let locked = self.protected.contains(&e);
            let surface_point = if locked {
                // Feature segments belong to the original piecewise-linear
                // trim/crease. A BVH tie may select the other sheet here.
                middle
            } else {
                let expected = face_ids.iter().fold(Vec3::ZERO, |normal, &id| {
                    normal + face_normal(self.coords(self.faces[id].unwrap())).normalize_or_zero()
                });
                let Some(p) = projection(bvh, middle, target, expected.normalize_or_zero()) else {
                    self.stats.rejected_projection += 1;
                    self.stats.rejected_splits += 1;
                    continue;
                };
                p
            };
            let children = face_ids
                .iter()
                .map(|&id| {
                    let tri = self.faces[id].unwrap();
                    let [u, v, w] = around_edge(tri, e);
                    let [p, q, r] = self.coords([u, v, w]);
                    let n = face_normal([p, q, r]);
                    (
                        id,
                        [u, v, w],
                        valid_normal(n, face_normal([p, surface_point, r]))
                            && valid_normal(n, face_normal([surface_point, q, r])),
                    )
                })
                .collect::<Vec<_>>();
            if children.iter().any(|row| !row.2) {
                self.stats.rejected_splits += 1;
                continue;
            }
            if self.face_count + children.len() > TRIANGLE_LIMIT {
                return Err(format!(
                    "remesh: target {target:.5} mm exceeded the {TRIANGLE_LIMIT} triangle limit during splitting ({} splits, {} queued edges)",
                    self.stats.splits,
                    pending.len()
                ));
            }
            let m = self.points.len() as u32;
            self.points.push(surface_point);
            self.incident.push(Vec::new());
            self.fixed.push(locked);
            let mut new_edges = vec![edge(a, m), edge(b, m)];
            for (id, [u, v, w], _) in children {
                self.set_face(id, Some([u, m, w]));
                self.append_face([m, v, w]);
                self.face_count += 1;
                new_edges.push(edge(m, w));
            }
            replace_edge(&mut self.protected, e, m);
            replace_edge(&mut self.boundary, e, m);
            replace_edge(&mut self.seeds, e, m);
            self.stats.splits += 1;
            new_edges.sort_unstable();
            new_edges.dedup();
            for e in new_edges {
                self.queue_split(&mut pending, e, limit);
            }
        }
        Ok(())
    }

    fn collapse_short(&mut self, bvh: &Bvh<'_>, target: f64, before_first_split: bool) {
        let ratio = if before_first_split {
            INITIAL_COLLAPSE_RATIO
        } else {
            COLLAPSE_RATIO
        };
        let lower = target * ratio;
        let upper = target * SPLIT_RATIO;
        let mut candidates: Vec<_> = self
            .edges()
            .into_iter()
            .filter_map(|edge| {
                let length = self.edge_length(edge);
                (length < lower).then_some(Split { edge, length })
            })
            .collect();
        candidates.sort_unstable_by(|left, right| {
            left.length
                .total_cmp(&right.length)
                .then_with(|| left.edge.cmp(&right.edge))
        });
        for Split { edge: e, .. } in candidates {
            let [mut keep, mut remove] = e;
            if self.fixed[remove as usize] {
                std::mem::swap(&mut keep, &mut remove);
            }
            if self.fixed[remove as usize] || self.edge_length(e) >= lower {
                continue;
            }
            let shared = self.edge_faces(e);
            let [left, right] = shared.as_slice() else {
                continue;
            };
            let tri_left = around_edge(self.faces[*left].unwrap(), e);
            let tri_right = around_edge(self.faces[*right].unwrap(), e);
            if tri_left[0] == tri_right[0] || tri_left[2] == tri_right[2] {
                continue;
            }
            let a_neighbors = self.neighbors(keep);
            let b_neighbors = self.neighbors(remove);
            let common: Vec<_> = a_neighbors
                .iter()
                .copied()
                .filter(|v| b_neighbors.binary_search(v).is_ok())
                .collect();
            let opposite = edge(tri_left[2], tri_right[2]);
            if common.as_slice() != opposite {
                continue;
            }

            let mut affected = self.incident[keep as usize].clone();
            affected.extend(self.incident[remove as usize].iter().copied());
            affected.sort_unstable();
            affected.dedup();
            let surface_point = if self.fixed[keep as usize] {
                self.points[keep as usize]
            } else {
                let middle = self.points[keep as usize].lerp(self.points[remove as usize], 0.5);
                let expected = affected.iter().fold(Vec3::ZERO, |normal, &id| {
                    normal + face_normal(self.coords(self.faces[id].unwrap()))
                });
                let Some(p) = projection(bvh, middle, target, expected.normalize_or_zero()) else {
                    self.stats.rejected_projection += 1;
                    continue;
                };
                p
            };
            // Before the first split, existing long edges can coexist with
            // very short sliver sides. Allow the collapse if the longest
            // incident edge cannot increase. Later rounds use the target bound.
            let limit = if before_first_split {
                [(keep, &a_neighbors), (remove, &b_neighbors)]
                    .into_iter()
                    .flat_map(|(endpoint, neighbors)| {
                        neighbors.iter().map(move |&v| edge(endpoint, v))
                    })
                    .map(|edge| self.edge_length(edge))
                    .fold(upper, f64::max)
                    + 1e-10
            } else {
                upper
            };
            if a_neighbors
                .iter()
                .chain(b_neighbors.iter())
                .copied()
                .filter(|&v| v != keep && v != remove)
                .any(|v| surface_point.distance(self.points[v as usize]) > limit)
            {
                continue;
            }

            let mut accepted = true;
            let mut updated = Vec::with_capacity(affected.len());
            let mut unique = BTreeSet::new();
            for i in affected {
                if shared.contains(&i) {
                    updated.push((i, None));
                    continue;
                }
                let old = self.faces[i].unwrap();
                let new = old.map(|v| if v == remove { keep } else { v });
                let mut key = new;
                key.sort_unstable();
                let new_geom = new.map(|v| {
                    if v == keep {
                        surface_point
                    } else {
                        self.points[v as usize]
                    }
                });
                if !unique.insert(key)
                    || !valid_normal(face_normal(self.coords(old)), face_normal(new_geom))
                {
                    accepted = false;
                    break;
                }
                updated.push((i, Some(new)));
            }
            if accepted {
                self.points[keep as usize] = surface_point;
                self.face_count -= shared.len();
                for (i, new) in updated {
                    self.set_face(i, new);
                }
                self.stats.collapses += 1;
            }
        }
    }

    fn flip_to_equalize(&mut self, target: f64) {
        let on_boundary: BTreeSet<_> = self.boundary.iter().flatten().copied().collect();
        let v_target = |v: u32| if on_boundary.contains(&v) { 4 } else { 6 };
        for e in self.edges() {
            if self.protected.contains(&e) {
                continue;
            }
            let face_ids = self.edge_faces(e);
            let [i, j] = face_ids.as_slice() else {
                continue;
            };
            let first = self.faces[*i].unwrap();
            let second = self.faces[*j].unwrap();
            let [a, b, c] = around_edge(first, e);
            let [rev_a, _, d] = around_edge(second, e);
            if rev_a != b
                || c == d
                || !self.edge_faces(edge(c, d)).is_empty()
                || self.edge_length(edge(c, d)) > target * SPLIT_RATIO
            {
                continue;
            }
            let new_left = [c, a, d];
            let new_right = [d, b, c];
            let first_geom = self.coords(first);
            let second_geom = self.coords(second);
            let left_geom = self.coords(new_left);
            let right_geom = self.coords(new_right);
            let expected = face_normal(first_geom).normalize_or_zero()
                + face_normal(second_geom).normalize_or_zero();
            if !valid_normal(expected, face_normal(left_geom))
                || !valid_normal(expected, face_normal(right_geom))
            {
                continue;
            }
            let before = triangle_angle(first_geom).min(triangle_angle(second_geom));
            let after = triangle_angle(left_geom).min(triangle_angle(right_geom));
            let change = [(a, -1), (b, -1), (c, 1), (d, 1)]
                .into_iter()
                .map(|(v, delta)| {
                    let error = self.neighbors(v).len() as i64 - v_target(v);
                    (error + delta).pow(2) - error.pow(2)
                })
                .sum::<i64>();
            let improves_valence = change < 0 && after >= before * 0.65;
            let improves_shape = change == 0 && after > 1.02 * before;
            if !improves_valence && !improves_shape {
                continue;
            }
            self.set_face(*i, Some(new_left));
            self.set_face(*j, Some(new_right));
            self.stats.flips += 1;
        }
    }

    fn relax(&mut self, bvh: &Bvh<'_>, target: f64) {
        // Compute each target from the current vertex star. Commit one move
        // at a time so adjacent proposals cannot jointly invert a triangle.
        for v in 0..self.points.len() {
            if self.fixed[v] || self.incident[v].is_empty() {
                continue;
            }
            let neighbors = self.neighbors(v as u32);
            let p = self.points[v];
            let avg = neighbors
                .iter()
                .fold(Vec3::ZERO, |sum, &w| sum + self.points[w as usize])
                / neighbors.len() as f64;
            let normal = self.incident[v]
                .iter()
                .fold(Vec3::ZERO, |sum, &i| {
                    sum + face_normal(self.coords(self.faces[i].unwrap()))
                })
                .normalize_or_zero();
            if normal == Vec3::ZERO {
                continue;
            }
            let toward = avg - p;
            let step = (toward - normal * toward.dot(normal)) * 0.5;
            let desired = p + step.clamp_length_max(target * 0.3);
            let Some(projected) = projection(bvh, desired, target, normal) else {
                self.stats.rejected_projection += 1;
                continue;
            };
            if p.distance_squared(projected) < 1e-24 {
                continue;
            }
            let valid = self.incident[v].iter().all(|&i| {
                let tri = self.faces[i].unwrap();
                let old = self.coords(tri);
                let new = tri.map(|w| {
                    if w as usize == v {
                        projected
                    } else {
                        self.points[w as usize]
                    }
                });
                valid_normal(face_normal(old), face_normal(new))
                    && triangle_angle(new) >= triangle_angle(old) * 0.5
            });
            if valid {
                self.points[v] = projected;
                self.stats.relaxed_vertices += 1;
            }
        }
    }

    fn coords(&self, tri: Triangle) -> [Vec3; 3] {
        tri.map(|v| self.points[v as usize])
    }
}

fn replace_edge(edges: &mut BTreeSet<Edge>, e: Edge, midpoint: u32) {
    if edges.remove(&e) {
        edges.insert(edge(e[0], midpoint));
        edges.insert(edge(e[1], midpoint));
    }
}

fn around_edge(tri: Triangle, e: Edge) -> Triangle {
    for i in 0..3 {
        if edge(tri[i], tri[(i + 1) % 3]) == e {
            return [tri[i], tri[(i + 1) % 3], tri[(i + 2) % 3]];
        }
    }
    unreachable!("edge must belong to face");
}

fn face_normal([a, b, c]: [Vec3; 3]) -> Vec3 {
    (b - a).cross(c - a)
}

fn valid_normal(old: Vec3, new: Vec3) -> bool {
    let length = new.length();
    length > 1e-20 && old.dot(new) >= MOVE_NORMAL_COS * old.length() * length
}

fn triangle_angle(tri: [Vec3; 3]) -> f64 {
    (0..3)
        .map(|i| {
            let a = tri[(i + 1) % 3] - tri[i];
            let b = tri[(i + 2) % 3] - tri[i];
            a.cross(b).length().atan2(a.dot(b))
        })
        .fold(f64::INFINITY, f64::min)
}

fn projection(bvh: &Bvh<'_>, point: Vec3, target: f64, normal: Vec3) -> Option<Vec3> {
    let hit = bvh.closest_point(point, target * 0.5)?;
    (normal == Vec3::ZERO || hit.normal.get().dot(normal) >= MOVE_NORMAL_COS).then_some(hit.point)
}

#[derive(Clone, Copy)]
struct Sample {
    vertices: Triangle,
    weights: [f64; 3],
    distance: f64,
}

impl Sample {
    fn vertex(index: u32) -> Self {
        Self {
            vertices: [index; 3],
            weights: [1.0, 0.0, 0.0],
            distance: 0.0,
        }
    }

    fn closest(bvh: &Bvh<'_>, p: Vec3) -> Result<Self, String> {
        use chipwise_geom::TriangleFeature;
        let hit = bvh
            .closest_point(p, f64::INFINITY)
            .ok_or("remesh: transfer has no surface projection")?;
        let vertices = bvh.mesh().triangles()[hit.triangle as usize];
        let points = vertices.map(|v| bvh.mesh().vertices()[v as usize]);
        let weights = match hit.feature {
            TriangleFeature::Vertex(i) => {
                return Ok(Self {
                    distance: hit.distance,
                    ..Self::vertex(vertices[i as usize])
                });
            }
            TriangleFeature::Edge(i) => {
                let i = i as usize;
                let j = (i + 1) % 3;
                let segment = points[j] - points[i];
                let t = ((hit.point - points[i]).dot(segment) / segment.length_squared())
                    .clamp(0.0, 1.0);
                let mut w = [0.0; 3];
                w[i] = 1.0 - t;
                w[j] = t;
                w
            }
            TriangleFeature::Face => {
                let normal = hit.normal.get();
                let doubled_area = face_normal(points).dot(normal);
                if doubled_area == 0.0 {
                    return Err("remesh: degenerate triangle when transferring field".to_owned());
                }
                let w: [f64; 3] = std::array::from_fn(|i| {
                    let a = points[(i + 1) % 3] - hit.point;
                    let b = points[(i + 2) % 3] - hit.point;
                    (a.cross(b).dot(normal) / doubled_area).clamp(0.0, 1.0)
                });
                let sum = w.iter().sum::<f64>();
                if !sum.is_finite() || sum == 0.0 {
                    return Err("remesh: invalid transfer weights".to_owned());
                }
                w.map(|v| v / sum)
            }
        };
        Ok(Self {
            vertices,
            weights,
            distance: hit.distance,
        })
    }

    fn interpolate(self, values: &[f64]) -> f64 {
        self.vertices
            .into_iter()
            .zip(self.weights)
            .filter(|&(_, w)| w > 0.0)
            .map(|(v, w)| values[v as usize] * w)
            .sum()
    }
}

#[derive(Serialize)]
struct RemeshInfo {
    target_mm: f64,
    rounds: usize,
    source_triangles: usize,
    initial_collapse_triangles: usize,
    triangles_after_split: [usize; ROUNDS],
    triangles_after_collapse: [usize; ROUNDS],
    remesh_triangles: usize,
    remesh_vertices: usize,
    mean_edge_mm: f64,
    edges_over_split_threshold: usize,
    triangles_below_1_degree: usize,
    triangles_below_5_degrees: usize,
    fixed_vertices: usize,
    protected_edges: usize,
    max_original_to_remesh_vertex_mm: f64,
    max_remesh_to_original_vertex_mm: f64,
    max_original_to_remesh_sampled_centroid_mm: f64,
    max_remesh_to_original_sampled_centroid_mm: f64,
    operations: Operations,
}

pub struct Remesh {
    mesh: TriMesh,
    seeds: Seeds,
    onto_remesh: Vec<Sample>,
    onto_original: Vec<Sample>,
    info: RemeshInfo,
    setup_ms: f64,
}

impl Remesh {
    pub fn new(mesh: &TriMesh, seeds: &Seeds, target: f64) -> Result<Self, String> {
        if !target.is_finite() || target <= 0.0 {
            return Err("remesh: target edge length must be positive".to_owned());
        }
        if mesh.triangles().is_empty() {
            return Err("remesh: empty working mesh".to_owned());
        }
        let start = Instant::now();
        let surface_area: f64 = (0..mesh.triangles().len() as u32)
            .filter_map(|i| mesh.triangle_area(i))
            .sum();
        let ideal_triangle_area = (target * SPLIT_RATIO).powi(2) * 3.0_f64.sqrt() / 4.0;
        if surface_area / ideal_triangle_area > TRIANGLE_LIMIT as f64 {
            return Err(format!(
                "remesh: target {target:.5} mm needs at least {:.0} triangles for {:.1} mm² (limit {TRIANGLE_LIMIT})",
                surface_area / ideal_triangle_area,
                surface_area,
            ));
        }
        let original_bvh = Bvh::new(mesh);
        let mut work = EditMesh::new(mesh, &original_bvh, seeds)?;
        let has_long_sliver = mesh.triangles().iter().any(|&tri| {
            triangle_edges(tri)
                .into_iter()
                .any(|e| work.edge_length(e) > target * SPLIT_RATIO)
                && triangle_angle(work.coords(tri)) < SLIVER_ANGLE_RAD
        });
        if has_long_sliver {
            work.collapse_short(&original_bvh, target, true);
        }
        let initial_collapse_triangles = work.face_count;
        let mut triangles_after_split = [0; ROUNDS];
        let mut triangles_after_collapse = [0; ROUNDS];
        for (after_split, after_collapse) in triangles_after_split
            .iter_mut()
            .zip(&mut triangles_after_collapse)
        {
            work.split_long(&original_bvh, target)?;
            *after_split = work.face_count;
            work.collapse_short(&original_bvh, target, false);
            *after_collapse = work.face_count;
            work.flip_to_equalize(target);
            work.relax(&original_bvh, target);
        }

        let mut old_to_new = vec![u32::MAX; work.points.len()];
        let mut new_to_old = Vec::with_capacity(work.points.len());
        let mut vertices = Vec::with_capacity(work.points.len());
        for (old, (&point, incidence)) in work.points.iter().zip(&work.incident).enumerate() {
            if !incidence.is_empty() {
                old_to_new[old] = vertices.len() as u32;
                new_to_old.push(old);
                vertices.push(point);
            }
        }
        let triangles: Vec<_> = work
            .faces
            .iter()
            .flatten()
            .map(|tri| tri.map(|v| old_to_new[v as usize]))
            .collect();
        let remesh = TriMesh::new(
            vertices,
            triangles,
            vec![FaceId(0); work.face_count],
            vec![FaceInfo {
                id: FaceId(0),
                hint: SurfaceHint::Freeform,
            }],
            MeshBuildOptions::default(),
        )
        .map_err(|error| format!("remesh: {error}"))?;
        let remesh_bvh = Bvh::new(&remesh);
        let remesh_seeds = Seeds {
            vertices: seeds
                .vertices
                .iter()
                .map(|&v| old_to_new[v as usize])
                .collect(),
            edges: work
                .seeds
                .iter()
                .map(|e| e.map(|v| old_to_new[v as usize]))
                .collect(),
            points: seeds.points.clone(),
        };
        if remesh_seeds.vertices.iter().any(|&v| v == u32::MAX) {
            return Err("remesh: source vertex has no incident triangle".to_owned());
        }
        let onto_remesh: Vec<_> = remesh
            .vertices()
            .par_iter()
            .zip(new_to_old.par_iter())
            .map(|(&p, &old)| {
                if mesh.vertices().get(old) == Some(&p) {
                    Ok(Sample::vertex(old as u32))
                } else {
                    Sample::closest(&original_bvh, p)
                }
            })
            .collect::<Vec<_>>()
            .into_iter()
            .collect::<Result<_, _>>()?;
        let onto_original: Vec<_> = mesh
            .vertices()
            .par_iter()
            .zip(old_to_new[..mesh.vertices().len()].par_iter())
            .map(|(&p, &new)| {
                if remesh.vertices().get(new as usize) == Some(&p) {
                    Ok(Sample::vertex(new))
                } else {
                    Sample::closest(&remesh_bvh, p)
                }
            })
            .collect::<Vec<_>>()
            .into_iter()
            .collect::<Result<_, _>>()?;

        let final_edges = work.edges();
        let mut edges_over = 0;
        let mut edge_sum = 0.0;
        for &e in &final_edges {
            let length = work.edge_length(e);
            edges_over += usize::from(length > target * SPLIT_RATIO);
            edge_sum += length;
        }
        let mut below_1 = 0;
        let mut below_5 = 0;
        for &tri in remesh.triangles() {
            let angle = triangle_angle(tri.map(|v| remesh.vertices()[v as usize])).to_degrees();
            below_1 += usize::from(angle < 1.0);
            below_5 += usize::from(angle < 5.0);
        }
        let sampled_centroid_deviation = |source: &TriMesh, destination: &Bvh<'_>| {
            let stride = source.triangles().len().div_ceil(DEVIATION_SAMPLES);
            (0..source.triangles().len())
                .step_by(stride)
                .filter_map(|i| source.triangle(i as u32))
                .filter_map(|[a, b, c]| destination.closest_point((a + b + c) / 3.0, f64::INFINITY))
                .map(|hit| hit.distance)
                .fold(0.0, f64::max)
        };
        let max_distance = |samples: &[Sample]| {
            samples
                .iter()
                .map(|sample| sample.distance)
                .fold(0.0, f64::max)
        };
        let info = RemeshInfo {
            target_mm: target,
            rounds: ROUNDS,
            source_triangles: mesh.triangles().len(),
            initial_collapse_triangles,
            triangles_after_split,
            triangles_after_collapse,
            remesh_triangles: remesh.triangles().len(),
            remesh_vertices: remesh.vertices().len(),
            mean_edge_mm: edge_sum / final_edges.len() as f64,
            edges_over_split_threshold: edges_over,
            triangles_below_1_degree: below_1,
            triangles_below_5_degrees: below_5,
            fixed_vertices: new_to_old.iter().filter(|&&v| work.fixed[v]).count(),
            protected_edges: work.protected.len(),
            max_original_to_remesh_vertex_mm: max_distance(&onto_original),
            max_remesh_to_original_vertex_mm: max_distance(&onto_remesh),
            max_original_to_remesh_sampled_centroid_mm: sampled_centroid_deviation(
                mesh,
                &remesh_bvh,
            ),
            max_remesh_to_original_sampled_centroid_mm: sampled_centroid_deviation(
                &remesh,
                &original_bvh,
            ),
            operations: work.stats,
        };
        Ok(Self {
            mesh: remesh,
            seeds: remesh_seeds,
            onto_remesh,
            onto_original,
            info,
            setup_ms: start.elapsed().as_secs_f64() * 1000.0,
        })
    }

    pub fn setup_ms(&self) -> f64 {
        self.setup_ms
    }

    /// Compare native distance error and the error caused by barycentric transfer alone.
    pub fn measure_unweighted(
        &self,
        original: &TriMesh,
        options: heat::HeatOptions,
        truth: impl Fn(Vec3) -> Option<f64>,
    ) -> Result<serde_json::Value, String> {
        if original.vertices().len() != self.onto_original.len() {
            return Err("remesh diagnostic: wrong original working mesh".into());
        }
        let sampling = |mesh: &TriMesh| -> Result<Vec<f64>, String> {
            mesh.vertices()
                .iter()
                .map(|&p| truth(p).ok_or_else(|| "remesh diagnostic: missing oracle value".into()))
                .collect()
        };
        let native_truth = sampling(&self.mesh)?;
        let original_truth = sampling(original)?;
        let native_field = heat::solve(
            SurfaceField {
                mesh: &self.mesh,
                seeds: &self.seeds,
                scale: None,
            },
            false,
            options,
        )?;
        let errors = |measured: &[f64], expected: &[f64]| {
            let mut error: Vec<_> = measured
                .iter()
                .zip(expected)
                .map(|(a, b)| (a - b).abs())
                .collect();
            error.sort_by(f64::total_cmp);
            let last = error.len() - 1;
            json!({
                "p50_mm": error[(0.50 * last as f64).ceil() as usize],
                "p95_mm": error[(0.95 * last as f64).ceil() as usize],
                "max_mm": error[last],
                "vertices": error.len()
            })
        };
        let lift = |values: &[f64]| {
            self.onto_original
                .iter()
                .map(|map| map.interpolate(values))
                .collect::<Vec<_>>()
        };
        let source_oracle_max = self
            .seeds
            .vertices
            .iter()
            .chain(self.seeds.edges.iter().flatten())
            .map(|&v| native_truth[v as usize].abs())
            .fold(0.0_f64, f64::max);
        Ok(json!({
            "native_explicit_source_oracle_max_mm": source_oracle_max,
            "native": errors(&native_field.values, &native_truth),
            "after_transfer": errors(&lift(&native_field.values), &original_truth),
            "transfer_oracle_only": errors(&lift(&native_truth), &original_truth),
            "heat": native_field.diagnostics,
            "remesh": self.info
        }))
    }

    pub fn solve(
        &self,
        scale: Option<&[f64]>,
        options: heat::HeatOptions,
        intrinsic: bool,
    ) -> Result<Field, String> {
        self.solve_with(scale, |input| heat::solve(input, intrinsic, options))
    }

    pub fn solve_with(
        &self,
        scale: Option<&[f64]>,
        solver: impl FnOnce(SurfaceField<'_>) -> Result<Field, String>,
    ) -> Result<Field, String> {
        let start = Instant::now();
        let scale = scale
            .map(|metric| {
                if metric.len() != self.onto_original.len() {
                    return Err("remesh: scale length does not match the working mesh".to_owned());
                }
                if metric
                    .iter()
                    .any(|&value| !value.is_finite() || value <= 0.0)
                {
                    return Err("remesh: scale values must be positive and finite".to_owned());
                }
                Ok(self
                    .onto_remesh
                    .iter()
                    .map(|&map| map.interpolate(metric))
                    .collect::<Vec<_>>())
            })
            .transpose()?;
        let metric_ms = start.elapsed().as_secs_f64() * 1000.0;
        let mut field = solver(SurfaceField {
            mesh: &self.mesh,
            seeds: &self.seeds,
            scale: scale.as_deref(),
        })?;
        let start = Instant::now();
        field.values = self
            .onto_original
            .iter()
            .map(|&map| map.interpolate(&field.values))
            .collect();
        field.timing.transfer_ms += metric_ms + start.elapsed().as_secs_f64() * 1000.0;
        field.diagnostics = json!({ "remesh": self.info, "heat": field.diagnostics });
        Ok(field)
    }
}

pub fn solve(
    input: SurfaceField<'_>,
    target: f64,
    options: heat::HeatOptions,
    intrinsic: bool,
) -> Result<Field, String> {
    let prepared = Remesh::new(input.mesh, input.seeds, target)?;
    let mut result = prepared.solve(input.scale, options, intrinsic)?;
    result.timing.setup_ms += prepared.setup_ms;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surface(points: &[[f64; 3]], triangles: &[[u32; 3]]) -> TriMesh {
        TriMesh::new(
            points.iter().copied().map(Vec3::from_array).collect(),
            triangles.to_vec(),
            vec![FaceId(0); triangles.len()],
            vec![FaceInfo {
                id: FaceId(0),
                hint: SurfaceHint::Freeform,
            }],
            MeshBuildOptions::default(),
        )
        .unwrap()
    }

    #[test]
    fn boundary_source_subdivides_and_affine_data_survives_transfer() {
        let mesh = surface(
            &[
                [0.0, 0.0, 0.0],
                [6.0, 0.0, 0.0],
                [6.0, 3.0, 0.0],
                [0.0, 3.0, 0.0],
                [2.0, 0.012, 0.0],
            ],
            &[[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]],
        );
        let seeds = Seeds {
            edges: vec![[0, 1]],
            ..Seeds::default()
        };
        let result = Remesh::new(&mesh, &seeds, 0.6).unwrap();
        assert!(result.info.operations.splits > 0);
        assert!(result.info.operations.collapses > 0);
        assert!(result.info.operations.flips > 0);
        assert!(result.info.operations.relaxed_vertices > 0);

        let boundary = result.mesh.boundary_edges();
        let mut length = 0.0;
        for &[a, b] in &result.seeds.edges {
            assert!(boundary.contains(&edge(a, b)));
            let [p, q] = [a, b].map(|v| result.mesh.vertices()[v as usize]);
            assert_eq!(p.y, 0.0);
            assert_eq!(q.y, 0.0);
            length += p.distance(q);
        }
        assert!((length - 6.0).abs() < 1e-12);

        let affine = |p: Vec3| 4.0 + 0.5 * p.x - 0.3 * p.y;
        let original: Vec<_> = mesh.vertices().iter().copied().map(affine).collect();
        let transferred: Vec<_> = result
            .onto_remesh
            .iter()
            .map(|&sample| sample.interpolate(&original))
            .collect();
        for (&p, &value) in result.mesh.vertices().iter().zip(&transferred) {
            assert!((value - affine(p)).abs() < 1e-12);
        }
        for (&sample, &value) in result.onto_original.iter().zip(&original) {
            assert!((sample.interpolate(&transferred) - value).abs() < 1e-12);
        }
    }

    #[test]
    fn right_angle_crease_stays_a_shared_edge_chain() {
        let mesh = surface(
            &[
                [0.0, 0.0, 0.0],
                [3.0, 0.0, 0.0],
                [3.0, 2.0, 0.0],
                [0.0, 2.0, 0.0],
                [0.0, 0.0, 2.0],
                [3.0, 0.0, 2.0],
            ],
            &[[0, 1, 2], [0, 2, 3], [1, 0, 4], [1, 4, 5]],
        );
        let result = Remesh::new(&mesh, &Seeds::default(), 0.75).unwrap();
        let mut crease_length = 0.0;
        for e in result.mesh.edge_adjacency() {
            let [a, b] = e.vertices.map(|v| result.mesh.vertices()[v as usize]);
            if a.y == 0.0 && b.y == 0.0 && a.z == 0.0 && b.z == 0.0 {
                assert_eq!(e.uses.len(), 2);
                crease_length += a.distance(b);
            }
        }
        assert!((crease_length - 3.0).abs() < 1e-12);
        assert!(result.info.max_remesh_to_original_sampled_centroid_mm < 1e-12);
    }
}
