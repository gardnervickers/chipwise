//! Crane, Weischedel and Wardetzky's heat method with a lumped mass matrix.
//! H2 uses intrinsic hinge unfolding (Sharp, Soliman and Crane, 2019) and
//! the intrinsic edge-length mollifier of Sharp and Crane (2020), §4.5.

use crate::{Field, Seeds, SurfaceField, Timing};
use chipwise_geom::{Bvh, TriMesh, Vec2};
use faer::prelude::*;
use faer::sparse::linalg::solvers::Llt;
use faer::sparse::{SparseColMat, Triplet};
use faer::{Col, Side};
use serde_json::json;
use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
pub enum Boundary {
    Neumann,
    Dirichlet,
    Average,
}

#[derive(Clone, Copy, Debug)]
pub struct HeatOptions {
    pub m: f64,
    /// Common diffusion time in the current metric, or use m times the solver edge length squared.
    pub time: Option<f64>,
    pub boundary: Boundary,
}

type Edge = [u32; 2];
type Triangle = [u32; 3];
type Sparse = SparseColMat<usize, f64>;

#[derive(Debug)]
struct Hinge {
    length: f64,
    faces: Vec<usize>,
}

fn key(a: u32, b: u32) -> Edge {
    [a.min(b), a.max(b)]
}

fn triangle_edges([a, b, c]: Triangle) -> [Edge; 3] {
    [key(a, b), key(b, c), key(c, a)]
}

struct Topology {
    faces: Vec<Triangle>,
    edges: BTreeMap<Edge, Hinge>,
    mean_length: f64,
}

impl Topology {
    fn new(mesh: &TriMesh) -> Self {
        let mut edges: BTreeMap<Edge, Hinge> = BTreeMap::new();
        for (face, &triangle) in mesh.triangles().iter().enumerate() {
            for [a, b] in triangle_edges(triangle) {
                edges
                    .entry([a, b])
                    .or_insert_with(|| Hinge {
                        length: mesh.vertices()[a as usize].distance(mesh.vertices()[b as usize]),
                        faces: Vec::with_capacity(2),
                    })
                    .faces
                    .push(face);
            }
        }
        let mean_length = edges.values().map(|e| e.length).sum::<f64>() / edges.len() as f64;
        Self {
            faces: mesh.triangles().to_vec(),
            edges,
            mean_length,
        }
    }

    fn length(&self, a: u32, b: u32) -> f64 {
        self.edges[&key(a, b)].length
    }

    fn mollify(&mut self) -> f64 {
        let delta = 1e-5 * self.mean_length;
        let mut epsilon = 0.0_f64;
        for &[a, b, c] in &self.faces {
            let [ab, bc, ca] = [self.length(a, b), self.length(b, c), self.length(c, a)];
            epsilon = epsilon
                .max(delta + ab - bc - ca)
                .max(delta + bc - ca - ab)
                .max(delta + ca - ab - bc);
        }
        if epsilon > 0.0 {
            for edge in self.edges.values_mut() {
                edge.length += epsilon;
            }
        }
        epsilon
    }

    fn intrinsic_basis(&self, [a, b, c]: Triangle) -> Result<Basis, String> {
        let ab = self.length(a, b);
        let bc = self.length(b, c);
        let ca = self.length(c, a);
        let Some([x, y]) = unfold(ab, ca, bc) else {
            return Err(format!("non-Euclidean intrinsic triangle [{a}, {b}, {c}]"));
        };
        Basis::new(ab, x, y)
    }

    fn delaunay(&mut self) -> Result<FlipStats, String> {
        let non_manifold = self.edges.values().filter(|e| e.faces.len() > 2).count();
        if non_manifold > 0 {
            return Err(format!(
                "H2 needs manifold edges. Found {non_manifold} edges with more than two incident triangles."
            ));
        }
        let epsilon = self.mollify();
        let mut pending: VecDeque<_> = self.edges.keys().copied().collect();
        let mut flips = 0;
        // Protect against pathologically cycling near ties in floating point.
        let limit = self.edges.len() * 64;
        while let Some(edge) = pending.pop_front() {
            let Some(hinge) = self.hinge(edge)? else {
                continue;
            };
            if hinge.cot_sum >= -1e-10 || !hinge.flippable(self, edge) {
                continue;
            }
            if flips >= limit {
                return Err(format!("H2 exceeded an intrinsic flip budget of {limit}"));
            }
            self.flip(edge, hinge, &mut pending);
            flips += 1;
        }
        let mut illegal = 0;
        let mut negative_boundary = 0;
        for (&edge, incidence) in &self.edges {
            match self.hinge(edge)? {
                Some(h) => illegal += usize::from(h.cot_sum < -1e-10),
                None if incidence.faces.len() == 1 => {
                    let [a, b] = edge;
                    let c = opposite(self.faces[incidence.faces[0]], edge);
                    let [x, y] = unfold(incidence.length, self.length(a, c), self.length(b, c))
                        .ok_or_else(|| "invalid intrinsic boundary triangle".to_string())?;
                    negative_boundary += usize::from(cotangent(incidence.length, x, y) < -1e-10);
                }
                None => {}
            }
        }
        Ok(FlipStats {
            epsilon,
            flips,
            illegal,
            negative_boundary,
        })
    }

    fn hinge(&self, [a, b]: Edge) -> Result<Option<UnfoldedHinge>, String> {
        let Some(edge) = self.edges.get(&[a, b]) else {
            return Ok(None);
        };
        let [f, g] = edge.faces.as_slice() else {
            return Ok(None);
        };
        let c = opposite(self.faces[*f], [a, b]);
        let d = opposite(self.faces[*g], [a, b]);
        let ab = edge.length;
        let [x, y] = unfold(ab, self.length(a, c), self.length(b, c))
            .ok_or_else(|| format!("invalid unfolded intrinsic triangle [{a}, {b}, {c}]"))?;
        let [u, v] = unfold(ab, self.length(a, d), self.length(b, d))
            .ok_or_else(|| format!("invalid unfolded intrinsic triangle [{a}, {b}, {d}]"))?;
        let cot_sum = cotangent(ab, x, y) + cotangent(ab, u, v);
        Ok(Some(UnfoldedHinge {
            faces: [*f, *g],
            opposite: [c, d],
            x,
            y,
            u,
            v,
            cot_sum,
        }))
    }

    fn flip(&mut self, [a, b]: Edge, hinge: UnfoldedHinge, pending: &mut VecDeque<Edge>) {
        let [c, d] = hinge.opposite;
        let [f, g] = hinge.faces;
        let new_edge = key(c, d);
        let new_length = (hinge.x - hinge.u).hypot(hinge.y + hinge.v);
        let old_f = self.faces[f];
        let old_g = self.faces[g];
        let a_index = old_f
            .iter()
            .position(|&i| i == a)
            .expect("hinge contains a");
        let (new_f, new_g) = if old_f[(a_index + 1) % 3] == b {
            ([c, d, b], [d, c, a])
        } else {
            ([d, c, b], [c, d, a])
        };
        for (slot, triangle) in [(f, old_f), (g, old_g)] {
            for edge in triangle_edges(triangle) {
                self.edges
                    .get_mut(&edge)
                    .expect("old edge")
                    .faces
                    .retain(|&i| i != slot);
            }
        }
        self.edges.remove(&[a, b]);
        self.edges.insert(
            new_edge,
            Hinge {
                length: new_length,
                faces: Vec::with_capacity(2),
            },
        );
        for (slot, triangle) in [(f, new_f), (g, new_g)] {
            self.faces[slot] = triangle;
            for edge in triangle_edges(triangle) {
                self.edges
                    .get_mut(&edge)
                    .expect("new edge")
                    .faces
                    .push(slot);
                if edge != new_edge {
                    pending.push_back(edge);
                }
            }
        }
    }
}

fn opposite(triangle: Triangle, edge: Edge) -> u32 {
    triangle
        .into_iter()
        .find(|v| !edge.contains(v))
        .expect("triangle contains hinge")
}

struct FlipStats {
    epsilon: f64,
    flips: usize,
    illegal: usize,
    negative_boundary: usize,
}

/// The opposite vertices are at (x, y) and (u, -v), with positive y and v.
struct UnfoldedHinge {
    faces: [usize; 2],
    opposite: [u32; 2],
    x: f64,
    y: f64,
    u: f64,
    v: f64,
    cot_sum: f64,
}

impl UnfoldedHinge {
    fn flippable(&self, topology: &Topology, edge: Edge) -> bool {
        let [c, d] = self.opposite;
        let cross = (self.x * self.v + self.u * self.y) / (self.y + self.v);
        c != d
            && !topology.edges.contains_key(&key(c, d))
            && cross > 0.0
            && cross < topology.edges[&edge].length
    }
}

fn cotangent(ab: f64, x: f64, y: f64) -> f64 {
    ((x - ab) * x + y * y) / (ab * y)
}

// Sorted Heron product avoids the subtraction of two nearly equal squares.
fn unfold(base: f64, left: f64, right: f64) -> Option<[f64; 2]> {
    let mut lengths = [base, left, right];
    lengths.sort_unstable_by(|a, b| b.total_cmp(a));
    let [a, b, c] = lengths;
    let product = (a + (b + c)) * (c - (a - b)) * (c + (a - b)) * (a + (b - c));
    if product <= 0.0 || !product.is_finite() {
        return None;
    }
    let x = 0.5 * (base + (left - right) * (left + right) / base);
    Some([x, 0.5 * product.sqrt() / base])
}

struct Basis {
    area: f64,
    gradients: [Vec2; 3],
}

impl Basis {
    fn new(base: f64, x: f64, height: f64) -> Result<Self, String> {
        let area = 0.5 * base * height;
        if !area.is_finite() || area <= 0.0 {
            return Err("zero or invalid area in heat operator".into());
        }
        let g_b = Vec2::new(1.0 / base, -x / (base * height));
        let g_c = Vec2::new(0.0, 1.0 / height);
        Ok(Self {
            area,
            gradients: [-g_b - g_c, g_b, g_c],
        })
    }

    fn extrinsic(mesh: &TriMesh, triangle: Triangle) -> Result<Self, String> {
        let [a, b, c] = triangle.map(|i| mesh.vertices()[i as usize]);
        let base = (b - a).length();
        let x = (b - a).dot(c - a) / base;
        let height = (b - a).cross(c - a).length() / base;
        Self::new(base, x, height)
    }

    fn heat_direction(&self, [a, b, c]: [f64; 3]) -> Vec2 {
        let x = b - a;
        let y = c - a;
        let scale = x.abs().max(y.abs());
        if scale == 0.0 {
            return Vec2::ZERO;
        }
        // Normalize differences before computing the gradient so highly
        // attenuated heat doesn't underflow when the vector is squared.
        let gradient = self.gradients[1] * (x / scale) + self.gradients[2] * (y / scale);
        -gradient.normalize_or_zero()
    }
}

struct Element {
    ids: [usize; 3],
    basis: Basis,
    scale: f64,
}

struct Loads {
    force: Vec<f64>,
    fixed: Vec<bool>,
}

fn make_load(input: &SurfaceField<'_>) -> Result<Loads, String> {
    let size = input.mesh.vertices().len();
    let mut force = vec![0.0; size];
    let mut fixed = vec![false; size];
    for &v in &input.seeds.vertices {
        let i = v as usize;
        if i >= size {
            return Err(format!("vertex source {v} is outside working mesh"));
        }
        force[i] += 1.0;
        fixed[i] = true;
    }
    for &[a, b] in &input.seeds.edges {
        let [a, b] = [a as usize, b as usize];
        if a >= size || b >= size {
            return Err(format!("edge source [{a}, {b}] is outside working mesh"));
        }
        let scale = input.scale.map_or(1.0, |scale| 0.5 * (scale[a] + scale[b]));
        let half_length = 0.5 * input.mesh.vertices()[a].distance(input.mesh.vertices()[b]) * scale;
        for i in [a, b] {
            force[i] += half_length;
            fixed[i] = true;
        }
    }
    if !input.seeds.points.is_empty() {
        let bvh = Bvh::new(input.mesh);
        for &point in &input.seeds.points {
            let hit = bvh
                .closest_point(point, f64::MAX)
                .ok_or_else(|| "could not project a point source".to_string())?;
            let ids = input.mesh.triangles()[hit.triangle as usize];
            let [a, b, c] = ids.map(|i| input.mesh.vertices()[i as usize]);
            let p = hit.point;
            let normal = (b - a).cross(c - a);
            let area2_squared = normal.length_squared();
            let w = [
                (b - p).cross(c - p).dot(normal) / area2_squared,
                (c - p).cross(a - p).dot(normal) / area2_squared,
                (a - p).cross(b - p).dot(normal) / area2_squared,
            ]
            .map(|value| value.clamp(0.0, 1.0));
            let sum = w.iter().sum::<f64>();
            if !sum.is_finite() || sum == 0.0 {
                return Err("invalid barycentrics for point source".into());
            }
            for (vertex, weight) in ids.into_iter().zip(w) {
                force[vertex as usize] += weight / sum;
            }
        }
    }
    Ok(Loads { force, fixed })
}

struct Components {
    roots: Vec<usize>,
    count: usize,
}

impl Components {
    fn new(size: usize, topology: &Topology) -> Self {
        let mut roots: Vec<_> = (0..size).collect();
        fn root(roots: &mut [usize], mut a: usize) -> usize {
            while roots[a] != a {
                roots[a] = roots[roots[a]];
                a = roots[a];
            }
            a
        }
        for &[a, b] in topology.edges.keys() {
            let a = root(&mut roots, a as usize);
            let b = root(&mut roots, b as usize);
            roots[a.max(b)] = a.min(b);
        }
        for i in 0..size {
            roots[i] = root(&mut roots, i);
        }
        let count = roots.iter().enumerate().filter(|&(i, &r)| i == r).count();
        Self { roots, count }
    }

    fn check_seeded(&self, load: &[f64]) -> Result<(), String> {
        let mut seeded = vec![false; self.roots.len()];
        for (i, &source) in load.iter().enumerate() {
            seeded[self.roots[i]] |= source > 0.0;
        }
        let unseeded = self
            .roots
            .iter()
            .enumerate()
            .filter(|&(i, &r)| i == r && !seeded[i])
            .count();
        if unseeded > 0 {
            return Err(format!(
                "{unseeded} of {} mesh components have no heat source",
                self.count
            ));
        }
        Ok(())
    }
}

struct Operators {
    diagonal: Vec<f64>,
    off_diagonal: Vec<Triplet<usize, usize, f64>>,
    mass: Vec<f64>,
}

impl Operators {
    fn assemble(size: usize, elements: &[Element]) -> Self {
        let mut diagonal = vec![0.0; size];
        let mut mass = vec![0.0; size];
        let mut off_diagonal = Vec::with_capacity(elements.len() * 3);
        for element in elements {
            let area = element.basis.area;
            let gradient = element.basis.gradients;
            for (r, &row) in element.ids.iter().enumerate() {
                mass[row] += area * element.scale.powi(2) / 3.0;
                for (c, &col) in element.ids.iter().enumerate().skip(r + 1) {
                    // Conformal scaling cancels from the stiffness in two
                    // dimensions, while mass scales with the squared factor.
                    let entry = area * gradient[r].dot(gradient[c]);
                    diagonal[row] -= entry;
                    diagonal[col] -= entry;
                    off_diagonal.push(Triplet::new(row.max(col), row.min(col), entry));
                }
            }
        }
        Self {
            diagonal,
            off_diagonal,
            mass,
        }
    }

    fn matrix(&self, fixed: &[bool], stiffness: f64, use_mass: bool) -> Result<Sparse, String> {
        let size = self.diagonal.len();
        let mut lower = Vec::with_capacity(size + self.off_diagonal.len());
        for (i, (&diag, &clamp)) in self.diagonal.iter().zip(fixed).enumerate() {
            let value = if clamp {
                1.0
            } else {
                stiffness * diag + if use_mass { self.mass[i] } else { 0.0 }
            };
            lower.push(Triplet::new(i, i, value));
        }
        for entry in &self.off_diagonal {
            if !fixed[entry.row] && !fixed[entry.col] {
                lower.push(Triplet::new(entry.row, entry.col, stiffness * entry.val));
            }
        }
        Sparse::try_new_from_triplets(size, size, &lower)
            .map_err(|err| format!("sparse matrix assembly failed: {err:?}"))
    }
}

pub struct PreparedHeat<'a> {
    input: SurfaceField<'a>,
    initial_load: Loads,
    working_edges: Vec<Edge>,
    boundary_vertices: Vec<bool>,
    dirichlet_fixed: Vec<bool>,
    components: Components,
    pin: Vec<bool>,
    constrain_sources: bool,
    elements: Vec<Element>,
    factor_n: Option<Llt<usize, f64>>,
    factor_d: Option<Llt<usize, f64>>,
    factor_p: Llt<usize, f64>,
    diagnostics: serde_json::Value,
    setup_ms: f64,
    factor_ms: f64,
}

pub fn solve(
    input: SurfaceField<'_>,
    intrinsic: bool,
    options: HeatOptions,
) -> Result<Field, String> {
    prepare(input, intrinsic, options)?.solve_initial()
}

/// Diagnostic variant imposing the explicit sources as zero constraints on
/// the Poisson projection. An interior point needs a barycentric equality
/// constraint, so this variant requires vertex and edge sources.
pub fn solve_source_constrained(
    input: SurfaceField<'_>,
    intrinsic: bool,
    options: HeatOptions,
) -> Result<Field, String> {
    if !input.seeds.points.is_empty() {
        return Err("source-constrained Poisson requires vertex or edge sources".into());
    }
    prepare_impl(input, intrinsic, options, true)?.solve_initial()
}

/// Prepare the matrices for the given mesh, metric and heat configuration.
/// An absorbing heat boundary also fixes the boundary source mask at preparation.
pub fn prepare<'a>(
    input: SurfaceField<'a>,
    intrinsic: bool,
    options: HeatOptions,
) -> Result<PreparedHeat<'a>, String> {
    prepare_impl(input, intrinsic, options, false)
}

fn prepare_impl<'a>(
    input: SurfaceField<'a>,
    intrinsic: bool,
    options: HeatOptions,
    constrain_sources: bool,
) -> Result<PreparedHeat<'a>, String> {
    let started = Instant::now();
    let size = input.mesh.vertices().len();
    if size == 0 || input.mesh.triangles().is_empty() {
        return Err("empty working mesh".into());
    }
    if !options.m.is_finite() || options.m <= 0.0 {
        return Err("heat step multiplier must be positive and finite".into());
    }
    if input
        .scale
        .is_some_and(|s| s.len() != size || s.iter().any(|v| !v.is_finite() || *v <= 0.0))
    {
        return Err("heat metric must have one positive finite scale per vertex".into());
    }
    let mut topology = Topology::new(input.mesh);
    let working_edges: Vec<_> = topology.edges.keys().copied().collect();
    let initial_load = load_on_edges(&input, &working_edges)?;
    let components = Components::new(size, &topology);
    components.check_seeded(&initial_load.force)?;
    let flips = intrinsic.then(|| topology.delaunay()).transpose()?;
    let mut boundary_vertices = vec![false; size];
    for (&[a, b], edge) in &topology.edges {
        if edge.faces.len() == 1 {
            boundary_vertices[a as usize] = true;
            boundary_vertices[b as usize] = true;
        }
    }
    // Vanishing heat at an explicit boundary source would extinguish
    // the forcing. The boundary source remains a free degree of freedom.
    let dirichlet_fixed: Vec<_> = boundary_vertices
        .iter()
        .zip(&initial_load.force)
        .map(|(&boundary, &force)| boundary && force == 0.0)
        .collect();
    let pin: Vec<_> = if constrain_sources {
        // Every seeded component has an explicit source because projected
        // points are unsupported by the constrained diagnostic.
        initial_load.fixed.clone()
    } else {
        components
            .roots
            .iter()
            .enumerate()
            .map(|(i, &r)| i == r)
            .collect()
    };
    let no_fixed = vec![false; size];
    let mut elements = Vec::with_capacity(topology.faces.len());
    for &triangle in &topology.faces {
        let basis = if intrinsic {
            topology.intrinsic_basis(triangle)?
        } else {
            Basis::extrinsic(input.mesh, triangle)?
        };
        let ids = triangle.map(|i| i as usize);
        // A piecewise-constant conformal metric scales all intrinsic edge
        // lengths of each triangle by the same number. Edge scales may
        // differ across the interface. The cotans stay unchanged and the
        // gradient in the scaled triangle is the original divided by scale.
        let scale = input.scale.map_or(1.0, |metric| {
            ids.iter().map(|&v| metric[v]).sum::<f64>() / 3.0
        });
        elements.push(Element { ids, basis, scale });
    }
    let mut edge_length_total = 0.0;
    let mut metric_jumps = Vec::new();
    for edge in topology.edges.values() {
        let mean_scale =
            edge.faces.iter().map(|&f| elements[f].scale).sum::<f64>() / edge.faces.len() as f64;
        edge_length_total += edge.length * mean_scale;
        if let [a, b] = edge.faces.as_slice()
            && input.scale.is_some()
        {
            let a = elements[*a].scale;
            let b = elements[*b].scale;
            metric_jumps.push(a.max(b) / a.min(b) - 1.0);
        }
    }
    metric_jumps.sort_unstable_by(f64::total_cmp);
    let rank = (metric_jumps.len() as f64 * 0.95).ceil() as usize;
    let metric_jump_p95 = metric_jumps.get(rank.saturating_sub(1));
    let step_length = edge_length_total / topology.edges.len() as f64;
    let time = options
        .time
        .unwrap_or_else(|| options.m * step_length.powi(2));
    if !time.is_finite() || time <= 0.0 {
        return Err("heat step computed from the working metric is invalid".into());
    }
    let operators = Operators::assemble(size, &elements);
    let neumann = matches!(options.boundary, Boundary::Neumann | Boundary::Average)
        .then(|| operators.matrix(&no_fixed, time, true))
        .transpose()?;
    let dirichlet = matches!(options.boundary, Boundary::Dirichlet | Boundary::Average)
        .then(|| operators.matrix(&dirichlet_fixed, time, true))
        .transpose()?;
    let poisson = operators.matrix(&pin, 1.0, false)?;
    drop(operators);
    drop(topology);
    let setup_ms = started.elapsed().as_secs_f64() * 1000.0;

    let factor_start = Instant::now();
    let factor_n = neumann
        .as_ref()
        .map(|a| {
            a.sp_cholesky(Side::Lower)
                .map_err(|err| format!("Neumann heat factorization failed: {err:?}"))
        })
        .transpose()?;
    let factor_d = dirichlet
        .as_ref()
        .map(|a| {
            a.sp_cholesky(Side::Lower)
                .map_err(|err| format!("Dirichlet heat factorization failed: {err:?}"))
        })
        .transpose()?;
    let factor_p = poisson
        .sp_cholesky(Side::Lower)
        .map_err(|err| format!("Poisson factorization failed: {err:?}"))?;
    let factor_ms = factor_start.elapsed().as_secs_f64() * 1000.0;

    let mut diagnostics = json!({
        "boundary": format!("{:?}", options.boundary),
        "dirichlet_absorbing_vertices": dirichlet_fixed.iter().filter(|&&f| f).count(),
        "m": options.m,
        "uses_common_diffusion_time": options.time.is_some(),
        "effective_local_m": time / step_length.powi(2),
        "mean_edge_in_metric": step_length,
        "time_in_metric_squared": time,
        "components": components.count,
        "intrinsic_flips": flips.as_ref().map(|f| f.flips),
        "intrinsic_mollification_mm": flips.as_ref().map(|f| f.epsilon),
        "intrinsic_remaining_nondelaunay_interior_edges": flips.as_ref().map(|f| f.illegal),
        "intrinsic_negative_cotangent_boundary_edges": flips.as_ref().map(|f| f.negative_boundary),
        "piecewise_constant_conformal_scale": input.scale.is_some(),
        "relative_edge_scale_jump_p95": metric_jump_p95,
        "relative_edge_scale_jump_max": metric_jumps.last(),
    });
    if constrain_sources {
        diagnostics["poisson_fixed_source_vertices"] = json!(pin.iter().filter(|&&p| p).count());
    }
    Ok(PreparedHeat {
        input,
        initial_load,
        working_edges,
        boundary_vertices,
        dirichlet_fixed,
        components,
        pin,
        constrain_sources,
        elements,
        factor_n,
        factor_d,
        factor_p,
        diagnostics,
        setup_ms,
        factor_ms,
    })
}

fn load_on_edges(input: &SurfaceField<'_>, working_edges: &[Edge]) -> Result<Loads, String> {
    for &[a, b] in &input.seeds.edges {
        if working_edges.binary_search(&key(a, b)).is_err() {
            return Err(format!("edge source [{a}, {b}] is not a working-mesh edge"));
        }
    }
    make_load(input)
}

impl PreparedHeat<'_> {
    fn solve_initial(&self) -> Result<Field, String> {
        let mut field = self.solve(self.input.seeds)?;
        field.timing.setup_ms = self.setup_ms;
        field.timing.factor_ms = self.factor_ms;
        Ok(field)
    }

    /// Solve with different sources using the existing numerical factors.
    pub fn solve(&self, seeds: &Seeds) -> Result<Field, String> {
        let solve_start = Instant::now();
        let another_load;
        let load = if std::ptr::eq(seeds, self.input.seeds) {
            &self.initial_load
        } else {
            another_load = load_on_edges(
                &SurfaceField {
                    seeds,
                    ..self.input
                },
                &self.working_edges,
            )?;
            self.components.check_seeded(&another_load.force)?;
            if self.constrain_sources && another_load.fixed != self.initial_load.fixed {
                return Err("changed sources alter the prepared Poisson source constraints".into());
            }
            if self.factor_d.is_some()
                && self
                    .boundary_vertices
                    .iter()
                    .enumerate()
                    .any(|(i, &boundary)| {
                        (boundary && another_load.force[i] == 0.0) != self.dirichlet_fixed[i]
                    })
            {
                return Err("changed sources alter the prepared absorbing boundary mask".into());
            }
            &another_load
        };
        let size = load.force.len();
        let initial = Col::from_fn(size, |i| load.force[i]);
        let heat = match (&self.factor_n, &self.factor_d) {
            (Some(n), Some(d)) => {
                let n = n.solve(&initial);
                let d = d.solve(&initial);
                Col::from_fn(size, |i| 0.5 * (n[i] + d[i]))
            }
            (Some(n), None) => n.solve(&initial),
            (None, Some(d)) => d.solve(&initial),
            (None, None) => unreachable!("boundary selects at least one heat solve"),
        };
        if heat.iter().any(|v| !v.is_finite()) {
            return Err("heat solve produced a nonfinite temperature".into());
        }
        let negative_heat = heat.iter().filter(|&&v| v < 0.0).count();
        let mut rhs = Col::zeros(size);
        let mut zero_gradient = 0;
        for Element { ids, basis, scale } in &self.elements {
            let direction = basis.heat_direction(ids.map(|i| heat[i]));
            zero_gradient += usize::from(direction == Vec2::ZERO);
            // A' * grad' = s * A * grad in the conformal metric.
            for (&i, gradient) in ids.iter().zip(basis.gradients) {
                rhs[i] += scale * basis.area * gradient.dot(direction);
            }
        }
        for (i, &fixed) in self.pin.iter().enumerate() {
            if fixed {
                rhs[i] = 0.0;
            }
        }
        let distance = self.factor_p.solve(&rhs);
        if distance.iter().any(|v| !v.is_finite()) {
            return Err("Poisson solve produced a nonfinite distance".into());
        }
        let mut component_source_sum = vec![0.0; size];
        let mut component_load = vec![0.0; size];
        for (i, &r) in self.components.roots.iter().enumerate() {
            component_source_sum[r] += load.force[i] * distance[i];
            component_load[r] += load.force[i];
        }
        let mut sources_min = f64::INFINITY;
        let mut sources_max = f64::NEG_INFINITY;
        let mut negative_distance = 0;
        let values = (0..size)
            .map(|i| {
                let r = self.components.roots[i];
                let d = distance[i] - component_source_sum[r] / component_load[r];
                if load.force[i] > 0.0 {
                    sources_min = sources_min.min(d);
                    sources_max = sources_max.max(d);
                } else if d < 0.0 {
                    negative_distance += 1;
                }
                if load.fixed[i] { 0.0 } else { d }
            })
            .collect();
        let solve_ms = solve_start.elapsed().as_secs_f64() * 1000.0;

        let mut diagnostics = self.diagnostics.clone();
        diagnostics["negative_heat_vertices"] = json!(negative_heat);
        diagnostics["zero_gradient_triangles"] = json!(zero_gradient);
        diagnostics["negative_nonsource_vertices"] = json!(negative_distance);
        diagnostics["pre_zeroed_source_residual_min"] = json!(sources_min);
        diagnostics["pre_zeroed_source_residual_max"] = json!(sources_max);
        Ok(Field {
            values,
            timing: Timing {
                solve_ms,
                ..Timing::default()
            },
            diagnostics,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, Vec3};

    fn mesh(points: Vec<Vec3>, triangles: Vec<Triangle>) -> TriMesh {
        let count = triangles.len();
        TriMesh::new(
            points,
            triangles,
            vec![FaceId(0); count],
            vec![FaceInfo {
                id: FaceId(0),
                hint: SurfaceHint::Freeform,
            }],
            MeshBuildOptions::default(),
        )
        .unwrap()
    }

    #[test]
    fn unfolded_hinge_preserves_lengths() {
        let base = 5.0;
        let x = 3.0_f64;
        let y = 4.0_f64;
        let left = x.hypot(y);
        let right = (base - x).hypot(y);
        let unfolded = unfold(base, left, right).unwrap();
        assert!((unfolded[0] - x).abs() < 1e-12);
        assert!((unfolded[1] - y).abs() < 1e-12);
    }

    #[test]
    fn fitted_gradient_resists_heat_underflow() {
        let b = Basis::new(1.0, 0.0, 1.0).unwrap();
        assert_eq!(b.heat_direction([2e-240, 1e-240, 2e-240]), Vec2::X);
    }

    #[test]
    fn folded_hinge_flip_uses_the_unfolded_diagonal() {
        let mesh = mesh(
            vec![
                Vec3::ZERO,
                Vec3::X * 2.0,
                Vec3::new(0.5, 0.25, 0.0),
                Vec3::new(1.5, 0.0, 0.25),
            ],
            vec![[0, 1, 2], [1, 0, 3]],
        );
        let mut topology = Topology::new(&mesh);
        let result = topology.delaunay().unwrap();
        assert_eq!(result.flips, 1);
        assert_eq!(result.illegal, 0);
        let intrinsic_length = topology.length(2, 3);
        assert!((intrinsic_length - 1.0_f64.hypot(0.5)).abs() < 1e-12);
        assert!(intrinsic_length > mesh.vertices()[2].distance(mesh.vertices()[3]));
    }

    #[test]
    fn absolute_heat_time_matches_across_operators() {
        let mesh = mesh(
            vec![
                Vec3::ZERO,
                Vec3::X * 2.0,
                Vec3::new(0.5, 0.25, 0.0),
                Vec3::new(1.5, 0.0, 0.25),
            ],
            vec![[0, 1, 2], [1, 0, 3]],
        );
        let seeds = Seeds {
            vertices: vec![0],
            ..Seeds::default()
        };
        let input = SurfaceField {
            mesh: &mesh,
            seeds: &seeds,
            scale: None,
        };
        let time = 0.75;
        let options = HeatOptions {
            m: 4.0,
            time: Some(time),
            boundary: Boundary::Neumann,
        };
        let plain = solve(input, false, options).unwrap();
        let intrinsic = solve(input, true, options).unwrap();
        for diagnostic in [&plain.diagnostics, &intrinsic.diagnostics] {
            assert_eq!(diagnostic["time_in_metric_squared"].as_f64(), Some(time));
            assert_eq!(
                diagnostic["uses_common_diffusion_time"].as_bool(),
                Some(true)
            );
        }
        assert_ne!(
            plain.diagnostics["mean_edge_in_metric"],
            intrinsic.diagnostics["mean_edge_in_metric"]
        );
    }

    #[test]
    fn constant_metric_scales_planar_distance() {
        let nx = 9_u32;
        let ny = 5_u32;
        let points = (0..ny)
            .flat_map(|y| (0..nx).map(move |x| Vec3::new(x as f64, y as f64, 0.0)))
            .collect();
        let mut triangles = Vec::new();
        for y in 0..ny - 1 {
            for x in 0..nx - 1 {
                let a = y * nx + x;
                triangles.extend([[a, a + 1, a + nx + 1], [a, a + nx + 1, a + nx]]);
            }
        }
        let mesh = mesh(points, triangles);
        let seeds = Seeds {
            edges: (0..ny - 1).map(|y| [y * nx, (y + 1) * nx]).collect(),
            ..Seeds::default()
        };
        let scale = vec![2.0; mesh.vertices().len()];
        let options = HeatOptions {
            m: 1.0,
            time: None,
            boundary: Boundary::Neumann,
        };
        for intrinsic in [false, true] {
            let input = SurfaceField {
                mesh: &mesh,
                seeds: &seeds,
                scale: None,
            };
            let prepared = prepare(input, intrinsic, options).unwrap();
            let unweighted = prepared.solve(&seeds).unwrap();
            let constrained = solve_source_constrained(input, intrinsic, options).unwrap();
            assert_eq!(
                constrained.diagnostics["poisson_fixed_source_vertices"].as_u64(),
                Some(ny as u64)
            );
            for y in 0..ny {
                assert_eq!(constrained.values[(y * nx) as usize], 0.0);
            }
            let weighted = solve(
                SurfaceField {
                    mesh: &mesh,
                    seeds: &seeds,
                    scale: Some(&scale),
                },
                intrinsic,
                options,
            )
            .unwrap();
            for (i, (&base, &weight)) in unweighted.values.iter().zip(&weighted.values).enumerate()
            {
                assert!(
                    (base - mesh.vertices()[i].x).abs() < 0.15,
                    "vertex {i}: {base}"
                );
                assert!(
                    (weight - 2.0 * base).abs() < 1e-10,
                    "vertex {i}: {base}, {weight}"
                );
            }
            let opposite = Seeds {
                edges: (1..ny).map(|y| [y * nx - 1, (y + 1) * nx - 1]).collect(),
                ..Seeds::default()
            };
            let reused = prepared.solve(&opposite).unwrap();
            let rebuilt = solve(
                SurfaceField {
                    seeds: &opposite,
                    ..input
                },
                intrinsic,
                options,
            )
            .unwrap();
            assert_eq!(reused.values, rebuilt.values);
            assert_eq!(reused.timing.factor_ms, 0.0);
        }
    }
}
