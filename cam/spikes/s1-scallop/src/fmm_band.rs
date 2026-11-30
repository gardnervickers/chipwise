//! Cartesian fast marching in the union of triangle distance tubes. Closest
//! triangle projections provide metric extension and source initialization.

use crate::fmm_mesh::{Entry, relax};
use crate::{Field, SurfaceField, Timing};
use chipwise_geom::{Bvh, TriMesh, TriangleFeature, Vec3};
use serde_json::json;
use std::collections::{BTreeSet, BinaryHeap, HashMap};
use std::time::Instant;

const NODE_CAP: usize = 2_500_000;
const MISSING: u32 = u32::MAX;
const SIDES: usize = 6;
type Key = [i32; 3];

#[derive(Clone, Copy, Debug)]
pub struct BandOptions {
    pub h: f64,
    pub width: f64,
    pub second_order: bool,
}

#[derive(Clone, Copy)]
struct Node {
    key: Key,
    triangle: u32,
    distance_squared: f64,
    bary: [f32; 2],
}

/// Geometry and adjacency of a fixed lattice phase, mesh and tube width.
/// Source initialization and slowness projection run afresh on each solve.
pub struct BandGrid<'a> {
    mesh: &'a TriMesh,
    h: f64,
    width: f64,
    nodes: Vec<Node>,
    indices: HashMap<Key, u32>,
    neighbors: Vec<[u32; SIDES]>,
}

impl<'a> BandGrid<'a> {
    pub fn build(mesh: &'a TriMesh, h: f64, width: f64) -> Result<Self, String> {
        if !h.is_finite() || !width.is_finite() || width <= 0.0 || h <= 0.0 || width > 16.0 * h {
            return Err("band requires finite h and width with 0 < width <= 16h".into());
        }
        let bounds = mesh.bounds();
        let lattice_limit = (bounds.min.abs().max(bounds.max.abs()).max_element() + width) / h;
        if lattice_limit >= (i32::MAX / 2) as f64 || !lattice_limit.is_finite() {
            return Err("band lattice coordinates exceed index range".into());
        }
        let mut grid = Self {
            mesh,
            h,
            width,
            nodes: Vec::new(),
            indices: HashMap::new(),
            neighbors: Vec::new(),
        };
        for (triangle, indices) in mesh.triangles().iter().enumerate() {
            let points = indices.map(|i| mesh.vertices()[i as usize]);
            grid.raster_triangle(triangle as u32, points)?;
        }
        if grid.nodes.is_empty() {
            return Err("band contains no lattice nodes at the requested width".into());
        }
        grid.neighbors = grid
            .nodes
            .iter()
            .map(|node| {
                std::array::from_fn(|side| {
                    grid.indices
                        .get(&step(node.key, side))
                        .copied()
                        .unwrap_or(MISSING)
                })
            })
            .collect();
        Ok(grid)
    }

    fn raster_triangle(&mut self, triangle: u32, p: [Vec3; 3]) -> Result<(), String> {
        let cross = (p[1] - p[0]).cross(p[2] - p[0]);
        let area2 = cross.length();
        if area2 == 0.0 {
            return Ok(());
        }
        let normal = cross / area2;
        let k = (0..3)
            .max_by(|&i, &j| normal[i].abs().total_cmp(&normal[j].abs()))
            .unwrap();
        let i = (k + 1) % 3;
        let j = (k + 2) % 3;
        let width = self.width;
        let h = self.h;
        let min = p[0].min(p[1]).min(p[2]) - width;
        let max = p[0].max(p[1]).max(p[2]) + width;
        let (low, high) = (lattice_ceil(min[i], h), lattice_floor(max[i], h));
        let project = Projection::new(p, normal, area2);
        for row in low..=high {
            let x = f64::from(row) * h;
            // Bound the projection of triangle rows intersecting the expanded
            // strip. Long CAD diagonals never rasterize their full 3-D box.
            let [j_min, j_max] = strip_span(p, [i, j], x - width, x + width);
            let first_col = lattice_ceil(j_min - width, h);
            let last_col = lattice_floor(j_max + width, h);
            for col in first_col..=last_col {
                let y = f64::from(col) * h;
                let z =
                    p[0][k] - (normal[i] * (x - p[0][i]) + normal[j] * (y - p[0][j])) / normal[k];
                let depth = width / normal[k].abs();
                let first_layer = lattice_ceil((z - depth).max(min[k]), h);
                let last_layer = lattice_floor((z + depth).min(max[k]), h);
                for layer in first_layer..=last_layer {
                    let mut key = [0, 0, 0];
                    key[i] = row;
                    key[j] = col;
                    key[k] = layer;
                    let point = Vec3::from_array(key.map(|index| f64::from(index) * h));
                    let (distance_squared, bary) = project.closest(point);
                    if distance_squared > width * width * (1.0 + 1e-12) {
                        continue;
                    }
                    let bary = bary.map(|b| b as f32);
                    if let Some(&index) = self.indices.get(&key) {
                        let node = &mut self.nodes[index as usize];
                        if distance_squared < node.distance_squared {
                            *node = Node {
                                key,
                                triangle,
                                distance_squared,
                                bary,
                            };
                        }
                        continue;
                    }
                    if self.nodes.len() == NODE_CAP {
                        return Err(format!(
                            "band exceeds the {NODE_CAP} node memory cap at h={h} mm, width={width} mm"
                        ));
                    }
                    self.indices.insert(key, self.nodes.len() as u32);
                    self.nodes.push(Node {
                        key,
                        triangle,
                        distance_squared,
                        bary,
                    });
                }
            }
        }
        Ok(())
    }

    pub fn solve(&self, input: SurfaceField<'_>, second_order: bool) -> Result<Field, String> {
        if !std::ptr::eq(self.mesh, input.mesh) {
            return Err("band grid was built on a different working mesh".into());
        }
        let start = Instant::now();
        if input.scale.is_some_and(|s| {
            s.len() != self.mesh.vertices().len() || s.iter().any(|n| !n.is_finite() || *n <= 0.0)
        }) {
            return Err("band needs finite positive slowness at every vertex".into());
        }
        let seed_bins = SeedBins::new(&input, self.h)?;
        let mut values = vec![f64::INFINITY; self.nodes.len()];
        let mut slowness = vec![1.0; self.nodes.len()];
        let mut accepted = vec![false; self.nodes.len()];
        let mut heap = BinaryHeap::new();
        for (i, node) in self.nodes.iter().enumerate() {
            let ids = self.mesh.triangles()[node.triangle as usize].map(|v| v as usize);
            let [b, c] = node.bary.map(f64::from);
            let total = (b + c).max(1.0);
            let [b, c] = [b / total, c / total];
            let a = (1.0 - b - c).max(0.0);
            if let Some(scale) = input.scale {
                slowness[i] = scale[ids[0]] * a + scale[ids[1]] * b + scale[ids[2]] * c;
            }
            let [p, q, r] = ids.map(|v| self.mesh.vertices()[v]);
            let projected = p * a + q * b + r * c;
            if let Some(distance) = seed_bins.distance(projected) {
                relax(&mut heap, &mut values, i, distance * slowness[i]);
            }
        }
        let seed_nodes = heap.len();
        if seed_nodes == 0 {
            return Err("no band nodes project within one voxel diagonal of a source".into());
        }

        let mut max_queue = heap.len();
        let mut accepted_count = 0;
        while let Some(Entry { value, index }) = heap.pop() {
            if accepted[index] || values[index] != value {
                continue;
            }
            accepted[index] = true;
            accepted_count += 1;
            for &neighbor in &self.neighbors[index] {
                let id = neighbor as usize;
                if neighbor == MISSING || accepted[id] {
                    continue;
                }
                let trial = self.eikonal(id, &values, &accepted, slowness[id], second_order);
                relax(&mut heap, &mut values, id, trial);
            }
            max_queue = max_queue.max(heap.len());
        }
        let solve_ms = start.elapsed().as_secs_f64() * 1000.0;

        let start = Instant::now();
        let mut interpolated = Vec::with_capacity(self.mesh.vertices().len());
        let mut partial = 0;
        let mut nearest = 0;
        let mut unavailable = 0;
        for (vertex, &p) in self.mesh.vertices().iter().enumerate() {
            let s = input.scale.map_or(1.0, |s| s[vertex]);
            let (value, mode) = self.interpolate(p, s, &values);
            interpolated.push(value);
            match mode {
                Interpolation::Full => {}
                Interpolation::Partial => partial += 1,
                Interpolation::Nearest => nearest += 1,
                Interpolation::Missing => unavailable += 1,
            }
        }
        for &vertex in input
            .seeds
            .vertices
            .iter()
            .chain(input.seeds.edges.iter().flatten())
            .chain(&seed_bins.point_vertices)
        {
            interpolated[vertex as usize] = 0.0;
        }
        let unreachable = interpolated.iter().filter(|v| !v.is_finite()).count();

        Ok(Field {
            values: interpolated,
            timing: Timing {
                solve_ms,
                transfer_ms: start.elapsed().as_secs_f64() * 1000.0,
                ..Default::default()
            },
            diagnostics: json!({
                "voxel_mm": self.h,
                "half_width_mm": self.width,
                "order": if second_order { 2 } else { 1 },
                "active_nodes": self.nodes.len(),
                "reached_nodes": accepted_count,
                "source_nodes": seed_nodes,
                "partial_interpolation_vertices": partial,
                "nearest_interpolation_vertices": nearest,
                "missing_interpolation_vertices_before_source_clamp": unavailable,
                "unreached_vertices": unreachable,
                "heap_peak_entries": max_queue,
                "node_cap": NODE_CAP,
            }),
        })
    }

    fn eikonal(
        &self,
        id: usize,
        values: &[f64],
        accepted: &[bool],
        slowness: f64,
        second_order: bool,
    ) -> f64 {
        let mut axes = [Axis::ABSENT; 3];
        for (axis, result) in axes.iter_mut().enumerate() {
            let side = (2 * axis..2 * axis + 2)
                .filter_map(|side| {
                    let first = self.neighbors[id][side];
                    (first != MISSING && accepted[first as usize])
                        .then(|| (side, values[first as usize]))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let Some((side, value)) = side else { continue };
            let first = self.neighbors[id][side] as usize;
            *result = Axis {
                near: value,
                base: value,
                factor: 1.0,
            };
            if second_order {
                let far = self.neighbors[first][side];
                if far != MISSING && accepted[far as usize] && values[far as usize] <= value {
                    *result = Axis {
                        near: value,
                        base: value + (value - values[far as usize]) / 3.0,
                        factor: 2.25,
                    };
                }
            }
        }
        let rhs = self.h * slowness;
        let candidate = quadratic(axes, rhs);
        if axes
            .iter()
            .any(|axis| candidate >= axis.near && candidate < axis.base)
        {
            // The extrapolated intercept suppressed a visible first-order
            // direction. Rebuild locally rather than accepting an unsupported
            // second-order update at a kink or source.
            let first = axes.map(|a| Axis {
                near: a.near,
                base: a.near,
                factor: 1.0,
            });
            quadratic(first, rhs)
        } else {
            candidate
        }
    }

    fn interpolate(&self, p: Vec3, slowness: f64, values: &[f64]) -> (f64, Interpolation) {
        let relative = p / self.h;
        let low = relative.floor();
        let base = low.to_array().map(|x| x as i32);
        let r = (relative - low).to_array();
        let mut full = true;
        let mut sum = 0.0;
        let mut weights = 0.0;
        for code in 0..8 {
            let offset: [i32; 3] = std::array::from_fn(|d| ((code >> d) & 1) as i32);
            let key: Key = std::array::from_fn(|d| base[d] + offset[d]);
            let weight = (0..3)
                .map(|d| if offset[d] == 0 { 1.0 - r[d] } else { r[d] })
                .product::<f64>();
            if weight == 0.0 {
                continue;
            }
            if let Some(value) = self.grid_value(key, values) {
                weights += weight;
                sum += value * weight;
            } else {
                full = false;
            }
        }
        if weights > 1e-12 {
            let mode = if full {
                Interpolation::Full
            } else {
                Interpolation::Partial
            };
            return (sum / weights, mode);
        }

        let mut best = (f64::INFINITY, f64::INFINITY);
        for dx in -1..=2 {
            for dy in -1..=2 {
                for dz in -1..=2 {
                    let key = [base[0] + dx, base[1] + dy, base[2] + dz];
                    if let Some(value) = self.grid_value(key, values) {
                        let position = Vec3::from_array(key.map(|k| f64::from(k) * self.h));
                        let distance = position.distance(p);
                        if distance < best.0 {
                            best = (distance, value);
                        }
                    }
                }
            }
        }
        if best.0.is_finite() {
            (best.1 + best.0 * slowness, Interpolation::Nearest)
        } else {
            (f64::INFINITY, Interpolation::Missing)
        }
    }

    fn grid_value(&self, key: Key, values: &[f64]) -> Option<f64> {
        let i = *self.indices.get(&key)? as usize;
        values[i].is_finite().then_some(values[i])
    }
}

#[derive(Clone, Copy)]
struct Axis {
    near: f64,
    base: f64,
    factor: f64,
}

impl Axis {
    const ABSENT: Self = Self {
        near: f64::INFINITY,
        base: f64::INFINITY,
        factor: 1.0,
    };
}

fn quadratic(mut axes: [Axis; 3], rhs: f64) -> f64 {
    if axes[0].base > axes[1].base {
        axes.swap(0, 1);
    }
    if axes[1].base > axes[2].base {
        axes.swap(1, 2);
    }
    if axes[0].base > axes[1].base {
        axes.swap(0, 1);
    }
    let origin = axes[0].base;
    let mut a = 0.0;
    let mut b = 0.0;
    let mut c = -rhs * rhs;
    let mut result = f64::INFINITY;
    for axis in axes {
        if !axis.base.is_finite() || result <= axis.base {
            break;
        }
        let offset = axis.base - origin;
        a += axis.factor;
        b += axis.factor * offset;
        c += axis.factor * offset * offset;
        result = origin + (b + (b * b - a * c).max(0.0).sqrt()) / a;
    }
    result
}

enum Interpolation {
    Full,
    Partial,
    Nearest,
    Missing,
}

fn step(mut key: Key, side: usize) -> Key {
    key[side / 2] += if side % 2 == 0 { -1 } else { 1 };
    key
}

// Values exactly on a tube bound remain included after floating-point
// division or the projected-plane calculation round by a few ulps.
fn lattice_ceil(x: f64, h: f64) -> i32 {
    ((x / h) - 1e-9).ceil() as i32
}

fn lattice_floor(x: f64, h: f64) -> i32 {
    ((x / h) + 1e-9).floor() as i32
}

fn strip_span(p: [Vec3; 3], [i, j]: [usize; 2], low: f64, high: f64) -> [f64; 2] {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for k in 0..3 {
        let mut a = p[k];
        let mut b = p[(k + 1) % 3];
        if a[i] > b[i] {
            std::mem::swap(&mut a, &mut b);
        }
        if a[i] > high || b[i] < low {
            continue;
        }
        if a[i] == b[i] {
            min = min.min(a[j]).min(b[j]);
            max = max.max(a[j]).max(b[j]);
            continue;
        }
        let from = ((low - a[i]) / (b[i] - a[i])).max(0.0);
        let to = ((high - a[i]) / (b[i] - a[i])).min(1.0);
        let y1 = a[j] + from * (b[j] - a[j]);
        let y2 = a[j] + to * (b[j] - a[j]);
        min = min.min(y1).min(y2);
        max = max.max(y1).max(y2);
    }
    [min, max]
}

struct Projection {
    origin: Vec3,
    edges: [Vec3; 3],
    inv_lengths_squared: [f64; 3],
    normal: Vec3,
    area2: f64,
}

impl Projection {
    fn new([a, b, c]: [Vec3; 3], normal: Vec3, area2: f64) -> Self {
        let edges = [b - a, c - b, a - c];
        Self {
            origin: a,
            edges,
            inv_lengths_squared: edges.map(|v| 1.0 / v.length_squared()),
            normal,
            area2,
        }
    }

    fn closest(&self, p: Vec3) -> (f64, [f64; 2]) {
        let x = p - self.origin;
        let ab = self.edges[0];
        let ac = -self.edges[2];
        let b = x.cross(ac).dot(self.normal) / self.area2;
        let c = ab.cross(x).dot(self.normal) / self.area2;
        if b >= 0.0 && c >= 0.0 && b + c <= 1.0 {
            return (x.dot(self.normal).powi(2), [b, c]);
        }
        let from = [x, x - ab, x - ac];
        let mut result = (f64::INFINITY, [0.0; 2]);
        for (i, offset) in from.into_iter().enumerate() {
            let t = (offset.dot(self.edges[i]) * self.inv_lengths_squared[i]).clamp(0.0, 1.0);
            let distance_squared = (offset - t * self.edges[i]).length_squared();
            if distance_squared < result.0 {
                let weights = match i {
                    0 => [t, 0.0],
                    1 => [1.0 - t, t],
                    _ => [0.0, 1.0 - t],
                };
                result = (distance_squared, weights);
            }
        }
        result
    }
}

struct SeedBins {
    segments: Vec<[Vec3; 2]>,
    point_vertices: Vec<u32>,
    bins: HashMap<Key, Vec<usize>>,
    cell: f64,
    radius_squared: f64,
}

impl SeedBins {
    fn new(input: &SurfaceField<'_>, h: f64) -> Result<Self, String> {
        let vertex = |id: u32| {
            input
                .mesh
                .vertices()
                .get(id as usize)
                .copied()
                .ok_or_else(|| format!("band source index {id} is outside the mesh"))
        };
        let mut segments = Vec::with_capacity(
            input.seeds.edges.len() + input.seeds.points.len() + input.seeds.vertices.len(),
        );
        let mut seen = BTreeSet::new();
        let mut point_vertices = Vec::new();
        for &[a, b] in &input.seeds.edges {
            segments.push([vertex(a)?, vertex(b)?]);
            seen.extend([a, b]);
        }
        for &p in &input.seeds.vertices {
            if seen.insert(p) {
                segments.push([vertex(p)?; 2]);
            }
        }
        if !input.seeds.points.is_empty() {
            let bvh = Bvh::new(input.mesh);
            for &p in &input.seeds.points {
                let hit = bvh
                    .closest_point(p, f64::INFINITY)
                    .ok_or("band cannot project the source point")?;
                segments.push([hit.point; 2]);
                if let TriangleFeature::Vertex(local) = hit.feature {
                    point_vertices
                        .push(input.mesh.triangles()[hit.triangle as usize][local as usize]);
                }
            }
        }
        if segments.is_empty() {
            return Err("band received no sources".into());
        }
        let cell = 4.0 * h;
        let mut bins: HashMap<Key, Vec<usize>> = HashMap::new();
        for (id, &[a, b]) in segments.iter().enumerate() {
            let steps = (a.distance(b) / (cell * 0.5)).ceil().max(1.0) as usize;
            for i in 0..=steps {
                let key = Self::cell_key(a.lerp(b, i as f64 / steps as f64), cell);
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        for dz in -1..=1 {
                            let indices = bins
                                .entry([key[0] + dx, key[1] + dy, key[2] + dz])
                                .or_default();
                            if indices.last() != Some(&id) {
                                indices.push(id);
                            }
                        }
                    }
                }
            }
        }
        Ok(Self {
            segments,
            point_vertices,
            bins,
            cell,
            radius_squared: 3.0 * h * h,
        })
    }

    fn cell_key(p: Vec3, cell: f64) -> Key {
        (p / cell).floor().to_array().map(|x| x as i32)
    }

    fn distance(&self, p: Vec3) -> Option<f64> {
        let candidates = self.bins.get(&Self::cell_key(p, self.cell))?;
        let mut nearest = f64::INFINITY;
        for &id in candidates {
            let [a, b] = self.segments[id];
            let ab = b - a;
            let t = if a == b {
                0.0
            } else {
                ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
            };
            nearest = nearest.min((p - a - t * ab).length_squared());
        }
        (nearest <= self.radius_squared).then(|| nearest.sqrt())
    }
}

pub fn solve(input: SurfaceField<'_>, options: BandOptions) -> Result<Field, String> {
    let start = Instant::now();
    let grid = BandGrid::build(input.mesh, options.h, options.width)?;
    let setup_ms = start.elapsed().as_secs_f64() * 1000.0;
    let mut output = grid.solve(input, options.second_order)?;
    output.timing.setup_ms = setup_ms;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planar_update_converges_upwind() {
        let axis = Axis {
            near: 2.0,
            base: 2.0,
            factor: 1.0,
        };
        let t = quadratic([axis, axis, Axis::ABSENT], 1.0);
        assert!((t - 2.0 - 1.0 / 2.0_f64.sqrt()).abs() < 1e-12);
        let second = Axis {
            near: 2.0,
            base: 7.0 / 3.0,
            factor: 2.25,
        };
        assert_eq!(quadratic([second, Axis::ABSENT, Axis::ABSENT], 1.0), 3.0);
    }

    #[test]
    fn includes_triangle_face_and_edge_distance() {
        let proj = Projection::new([Vec3::ZERO, Vec3::X, Vec3::Y], Vec3::Z, 1.0);
        let (d, w) = proj.closest(Vec3::new(0.25, 0.25, 2.0));
        assert_eq!((d, w), (4.0, [0.25, 0.25]));
        let (d, w) = proj.closest(Vec3::new(0.75, 0.75, 2.0));
        assert_eq!((d, w), (4.125, [0.5, 0.5]));
    }

    #[test]
    fn wider_band_crosses_a_one_mm_fin() {
        use crate::{Seeds, fmm_mesh};
        use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, SurfaceHint};

        // Three rectangular faces form an open U. The last edge is 9 mm
        // away along the surface and 1 mm away in ambient space.
        let vertices = vec![
            Vec3::new(0., 0., 0.),
            Vec3::new(0., 2., 0.),
            Vec3::new(4., 0., 0.),
            Vec3::new(4., 2., 0.),
            Vec3::new(4., 0., 1.),
            Vec3::new(4., 2., 1.),
            Vec3::new(0., 0., 1.),
            Vec3::new(0., 2., 1.),
        ];
        let mesh = TriMesh::new(
            vertices,
            vec![
                [0, 2, 1],
                [1, 2, 3],
                [2, 4, 3],
                [3, 4, 5],
                [4, 6, 5],
                [5, 6, 7],
            ],
            vec![FaceId(0); 6],
            vec![FaceInfo {
                id: FaceId(0),
                hint: SurfaceHint::Freeform,
            }],
            MeshBuildOptions::default(),
        )
        .unwrap();
        let seeds = Seeds {
            edges: vec![[0, 1]],
            ..Default::default()
        };
        let input = SurfaceField {
            mesh: &mesh,
            seeds: &seeds,
            scale: None,
        };
        let distance = |width| {
            solve(
                input,
                BandOptions {
                    h: 0.25,
                    width,
                    second_order: false,
                },
            )
            .unwrap()
            .values[7]
        };
        assert!((fmm_mesh::solve(input).unwrap().values[7] - 9.0).abs() < 1e-12);
        assert!((distance(0.225) - 9.0).abs() < 1e-12);
        assert!(distance(0.62) < 1.0);
    }
}
