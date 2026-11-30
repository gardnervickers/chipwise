//! Independent feasibility and coverage diagnostics for the shallow mold.
//! Local curvature comes from physical height samples on each original face.

use super::{Distribution, Residual, Tree, nearest_boundary, segment_box, xy_key};
use crate::{CaseId, Sample, cases::Case};
use chipwise_geom::{Aabb3, Bvh, TriMesh, Unit3, Vec3};
use rayon::prelude::*;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, Mutex},
};

const FIT_CELL_MM: f64 = 0.20;
const FIT_RADII_MM: [f64; 2] = [0.25, 0.50];
const FIT_RMS_MM: f64 = 0.002;
const CURVATURE_MARGIN: f64 = 0.02;
const DISPLAY_BUDGET: usize = 400;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum CoverageClass {
    FittingUncovered,
    TooTightUncovered,
    UnknownUncovered,
    TooTight,
    Penetration,
    HighResidual,
}

#[derive(Clone, Copy)]
pub struct CoverageCell {
    pub p: Vec3,
    pub class: CoverageClass,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fit {
    Fitting,
    Tight,
    Unknown,
}

impl Fit {
    const ALL: [Self; 3] = [Self::Fitting, Self::Tight, Self::Unknown];

    fn name(self) -> &'static str {
        match self {
            Self::Fitting => "fitting",
            Self::Tight => "too_tight",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct SampleFit {
    face: u32,
    fit: Fit,
}

pub(super) struct MoldOracle {
    pub(super) samples: Vec<Sample>,
    pub(super) fits: Vec<SampleFit>,
}

pub(super) fn oracle_mesh(case: &Case) -> (&TriMesh, &[[u32; 2]]) {
    debug_assert_eq!(case.id, CaseId::Mold);
    case.oracle_mesh.as_ref().map_or(
        (&case.mesh, case.boundary_edges.as_slice()),
        |(mesh, edges)| (mesh, edges.as_slice()),
    )
}

struct Cache {
    mesh: TriMesh,
    edges: Vec<[u32; 2]>,
    params: [f64; 3],
    oracle: Arc<MoldOracle>,
}

pub(super) fn oracle(case: &Case, step: f64, boundary: f64, radius: f64) -> Arc<MoldOracle> {
    static LAST: Mutex<Option<Cache>> = Mutex::new(None);
    let (mesh, edges) = oracle_mesh(case);
    let params = [step, boundary, radius];
    let mut last = LAST.lock().expect("mold oracle cache lock");
    if let Some(cached) = &*last
        && cached.params == params
        && cached.edges == edges
        && cached.mesh == *mesh
    {
        return Arc::clone(&cached.oracle);
    }
    let oracle = Arc::new(sample_mesh(mesh, edges, step, boundary, radius));
    *last = Some(Cache {
        mesh: mesh.clone(),
        edges: edges.to_vec(),
        params,
        oracle: Arc::clone(&oracle),
    });
    oracle
}

fn sample_mesh(
    mesh: &TriMesh,
    edges: &[[u32; 2]],
    step: f64,
    boundary: f64,
    radius: f64,
) -> MoldOracle {
    let positions = mesh.vertices();
    let boundary_tree = Tree::new(
        edges
            .iter()
            .map(|&[a, b]| [positions[a as usize], positions[b as usize]])
            .collect(),
        |&[a, b]| segment_box(a, b),
    );
    let rows = mesh
        .triangles()
        .par_iter()
        .enumerate()
        .map(|(i, &vertices)| {
            let [a, b, c] = vertices.map(|v| positions[v as usize]);
            let twice = (b - a).cross(c - a);
            let area = 0.5 * twice.length();
            let n = twice.normalize_or_zero();
            let sample_count = (area / (step * step)).ceil() as usize;
            let face = mesh.face_of()[i].0;
            (0..sample_count)
                .map(|j| {
                    // A deterministic Hammersley sequence, evaluated on pre-subdivision facets.
                    let u = ((j as f64 + 0.5) / sample_count as f64).sqrt();
                    let v = ((j as u32).reverse_bits() as f64 / (u32::MAX as f64 + 1.0)
                        + ((i as f64 + 0.5) * 0.618_033_988_749_894_9).fract())
                    .fract();
                    let p = a * (1.0 - u) + b * (u * (1.0 - v)) + c * (u * v);
                    let mut best = (boundary + 1e-8).powi(2);
                    if !boundary_tree.nodes.is_empty() {
                        nearest_boundary(&boundary_tree, 0, p, &mut best);
                    }
                    (
                        Sample {
                            p,
                            n,
                            area: area / sample_count as f64,
                            boundary_mm: best.sqrt(),
                            key: xy_key(p, step),
                        },
                        face,
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let (samples, faces): (Vec<_>, Vec<_>) = rows.into_iter().flatten().unzip();

    // Select the sample nearest each face-cell center to anchor the fit.
    let mut representatives = BTreeMap::new();
    for (sample, &face) in samples.iter().zip(&faces) {
        let xy = xy_key(sample.p, FIT_CELL_MM);
        let center = xy.map(|i| (i as f64 + 0.5) * FIT_CELL_MM);
        let cost = (sample.p.x - center[0]).powi(2) + (sample.p.y - center[1]).powi(2);
        let slot = representatives
            .entry((face, xy))
            .or_insert((cost, sample.p));
        if cost < slot.0 {
            *slot = (cost, sample.p);
        }
    }
    let bvh = Bvh::new(mesh);
    let planes = find_planes(mesh);
    let cells: Vec<_> = representatives.into_iter().collect();
    let fitted: Vec<_> = cells
        .par_iter()
        .map(|&((face, xy), (_, at))| {
            let fit = if planes.contains(&face) {
                Fit::Fitting
            } else {
                classify(&bvh, at, face, radius)
            };
            ((face, xy), fit)
        })
        .collect();
    let fitted: BTreeMap<_, _> = fitted.into_iter().collect();
    let fits = samples
        .iter()
        .zip(faces)
        .map(|(sample, face)| SampleFit {
            face,
            fit: fitted[&(face, xy_key(sample.p, FIT_CELL_MM))],
        })
        .collect();
    MoldOracle { samples, fits }
}

pub(super) fn find_planes(mesh: &TriMesh) -> HashSet<u32> {
    let mut planes: BTreeMap<u32, (Vec3, Vec3, bool)> = BTreeMap::new();
    for (i, &face) in mesh.face_of().iter().enumerate() {
        let points = mesh.triangle(i as u32).expect("ordered triangle");
        let n = mesh.triangle_normal(i as u32).expect("positive area").get();
        let (at, normal, planar) = planes.entry(face.0).or_insert((points[0], n, true));
        if *planar {
            *planar = points
                .into_iter()
                .all(|p| (p - *at).dot(*normal).abs() < 1e-6);
        }
    }
    planes
        .into_iter()
        .filter_map(|(f, (_, _, yes))| yes.then_some(f))
        .collect()
}

fn classify(bvh: &Bvh<'_>, at: Vec3, face: u32, radius: f64) -> Fit {
    let bounds = bvh.mesh().bounds();
    let down = Unit3::new(Vec3::NEG_Z).expect("unit direction");
    let mut estimate = [Fit::Unknown; 2];
    for (slot, reach) in estimate.iter_mut().zip(FIT_RADII_MM) {
        let mut rows = vec![[0., 0., 0.]];
        for i in 0..8 {
            let angle = std::f64::consts::TAU * i as f64 / 8.;
            let (dy, dx) = angle.sin_cos();
            let origin = Vec3::new(at.x + reach * dx, at.y + reach * dy, bounds.max.z + 1.0);
            if let Some(hit) = bvh.ray_cast(origin, down, bounds.max.z - bounds.min.z + 2.)
                && bvh.mesh().face_of()[hit.triangle as usize].0 == face
            {
                rows.push([dx, dy, hit.point.z - at.z]);
            }
        }
        let Some(kappa) = max_curvature(&rows, reach) else {
            continue;
        };
        let limit = radius.recip();
        if kappa >= limit + CURVATURE_MARGIN {
            *slot = Fit::Tight;
        } else if kappa <= limit - CURVATURE_MARGIN {
            *slot = Fit::Fitting;
        }
    }
    match estimate {
        [a, b] if a == b => a,
        [Fit::Unknown, b] => b,
        [a, Fit::Unknown] => a,
        _ => Fit::Unknown,
    }
}

fn basis(x: f64, y: f64) -> [f64; 6] {
    [1., x, y, x * x * 0.5, x * y, y * y * 0.5]
}

fn max_curvature(rows: &[[f64; 3]], reach: f64) -> Option<f64> {
    if rows.len() < 7 {
        return None;
    }
    let mut equations = [[0.; 7]; 6];
    for &[x, y, z] in rows {
        let weights = basis(x, y);
        for (i, eq) in equations.iter_mut().enumerate() {
            for (j, weight) in weights.into_iter().enumerate() {
                eq[j] += weights[i] * weight;
            }
            eq[6] += weights[i] * z;
        }
    }
    for i in 0..6 {
        let pivot =
            (i..6).max_by(|&a, &b| equations[a][i].abs().total_cmp(&equations[b][i].abs()))?;
        equations.swap(i, pivot);
        let scale = equations[i][i];
        if scale.abs() < 1e-7 {
            return None;
        }
        for number in &mut equations[i][i..] {
            *number /= scale;
        }
        let pivot = equations[i];
        for (j, row) in equations.iter_mut().enumerate() {
            if i != j {
                let coefficient = row[i];
                for k in i..7 {
                    row[k] -= coefficient * pivot[k];
                }
            }
        }
    }
    let coefficients = equations.map(|row| row[6]);
    let squared_residual = rows
        .iter()
        .map(|&[x, y, z]| {
            let fit: f64 = basis(x, y)
                .into_iter()
                .zip(coefficients)
                .map(|(a, b)| a * b)
                .sum();
            (fit - z).powi(2)
        })
        .sum::<f64>();
    if squared_residual > FIT_RMS_MM.powi(2) * rows.len() as f64 {
        return None;
    }
    let [_, dx, dy, dxx, dxy, dyy] = coefficients;
    let (dx, dy) = (dx / reach, dy / reach);
    let g11 = 1.0 + dx * dx;
    let g12 = dx * dy;
    let g22 = 1.0 + dy * dy;
    let det_g = 1.0 + dx * dx + dy * dy;
    let scale = reach * reach * det_g.sqrt();
    let (b11, b12, b22) = (dxx / scale, dxy / scale, dyy / scale);
    let trace = (g22 * b11 - 2. * g12 * b12 + g11 * b22) / det_g;
    let det = (b11 * b22 - b12 * b12) / det_g;
    Some(0.5 * (trace + (trace * trace - 4. * det).max(0.).sqrt()))
}

#[derive(Default)]
struct FaceOutcome {
    fit_area: [f64; 3],
    uncovered_area: [f64; 3],
    penetrating_area: f64,
    over_budget: f64,
}

#[derive(Clone)]
struct Patch {
    area: f64,
    moments: Vec3,
    bounds: Aabb3,
    fit_areas: [f64; 3],
    faces: BTreeMap<u32, f64>,
}

impl Default for Patch {
    fn default() -> Self {
        Self {
            area: 0.,
            moments: Vec3::ZERO,
            bounds: Aabb3::empty(),
            fit_areas: [0.; 3],
            faces: BTreeMap::new(),
        }
    }
}

impl Patch {
    fn add(&mut self, sample: Sample, fit: SampleFit) {
        self.area += sample.area;
        self.moments += sample.area * sample.p;
        self.bounds = self.bounds.union(&Aabb3::from_points([sample.p]));
        self.fit_areas[fit.fit as usize] += sample.area;
        *self.faces.entry(fit.face).or_default() += sample.area;
    }

    fn merge(&mut self, patch: &Self) {
        self.area += patch.area;
        self.moments += patch.moments;
        self.bounds = self.bounds.union(&patch.bounds);
        for (sum, area) in self.fit_areas.iter_mut().zip(patch.fit_areas) {
            *sum += area;
        }
        for (&face, &area) in &patch.faces {
            *self.faces.entry(face).or_default() += area;
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "area_mm2": self.area,
            "centroid_mm": (self.moments / self.area).to_array(),
            "bounds_mm": [self.bounds.min.to_array(), self.bounds.max.to_array()],
            "fitting_mm2": self.fit_areas[Fit::Fitting as usize],
            "too_tight_mm2": self.fit_areas[Fit::Tight as usize],
            "unknown_mm2": self.fit_areas[Fit::Unknown as usize],
            "face_areas_mm2": self.faces,
        })
    }
}

#[derive(Default)]
pub(super) struct Coverage {
    fit_interior: [Distribution; 3],
    fit_boundary: [Distribution; 3],
    peaks: [BTreeMap<[i32; 2], (Residual, f64)>; 3],
    by_face: BTreeMap<u32, FaceOutcome>,
    no_entry: BTreeMap<[i32; 2], Patch>,
    finite_over_budget: BTreeMap<[i32; 2], Patch>,
    display: BTreeMap<(CoverageClass, [i32; 2]), Vec3>,
}

impl Coverage {
    pub(super) fn push(
        &mut self,
        sample: Sample,
        fit: SampleFit,
        result: Residual,
        target: f64,
        spacing: f64,
    ) {
        let k = fit.fit as usize;
        if sample.boundary_mm <= spacing {
            self.fit_boundary[k].push(result, sample.area, target);
            return;
        }
        self.fit_interior[k].push(result, sample.area, target);
        let (peak, area) = self.peaks[k]
            .entry(xy_key(sample.p, spacing))
            .or_insert((result, 0.0));
        if result.height.unwrap_or(f64::INFINITY) > peak.height.unwrap_or(f64::INFINITY) {
            *peak = result;
        }
        *area += sample.area;
        let face = self.by_face.entry(fit.face).or_default();
        face.fit_area[k] += sample.area;
        if result.inside {
            face.penetrating_area += sample.area;
        }
        let finite_high = result.height.is_some_and(|height| height > 1.2 * target);
        if finite_high || result.height.is_none() {
            face.over_budget += sample.area;
        }
        if finite_high {
            self.finite_over_budget
                .entry(sample.key)
                .or_default()
                .add(sample, fit);
        }
        let display = if result.height.is_none() {
            face.uncovered_area[k] += sample.area;
            self.no_entry
                .entry(sample.key)
                .or_default()
                .add(sample, fit);
            Some(match fit.fit {
                Fit::Fitting => CoverageClass::FittingUncovered,
                Fit::Tight => CoverageClass::TooTightUncovered,
                Fit::Unknown => CoverageClass::UnknownUncovered,
            })
        } else if fit.fit == Fit::Tight {
            Some(CoverageClass::TooTight)
        } else if result.inside {
            Some(CoverageClass::Penetration)
        } else if finite_high {
            Some(CoverageClass::HighResidual)
        } else {
            None
        };
        if let Some(class) = display {
            self.display
                .entry((class, xy_key(sample.p, 0.35)))
                .or_insert(sample.p);
        }
    }

    pub(super) fn finish(self, radius: f64, target: f64) -> (Value, Vec<CoverageCell>) {
        let faces: BTreeMap<_, _> = self
            .by_face
            .into_iter()
            .map(|(face, o)| {
                (
                    face,
                    json!({
                        "fitting_mm2": o.fit_area[0],
                        "too_tight_mm2": o.fit_area[1],
                        "unknown_mm2": o.fit_area[2],
                        "fitting_uncovered_mm2": o.uncovered_area[0],
                        "too_tight_uncovered_mm2": o.uncovered_area[1],
                        "unknown_uncovered_mm2": o.uncovered_area[2],
                        "penetrating_mm2": o.penetrating_area,
                        "over_budget_mm2": o.over_budget,
                    }),
                )
            })
            .collect();
        let regions: BTreeMap<_, _> = Fit::ALL
            .into_iter()
            .zip(self.fit_interior)
            .zip(self.fit_boundary)
            .zip(self.peaks)
            .map(|(((fit, interior), boundary), peaks)| {
                let mut crests = Distribution::default();
                for (mut peak, area) in peaks.into_values() {
                    peak.inside = false;
                    crests.push(peak, area, target);
                }
                (
                    fit.name(),
                    json!({
                        "interior": interior.as_json(),
                        "boundary": boundary.as_json(),
                        "spacing_scale_peak": crests.as_json(),
                    }),
                )
            })
            .collect();
        let mut categorized = BTreeMap::<CoverageClass, Vec<Vec3>>::new();
        for ((class, _), point) in self.display {
            categorized.entry(class).or_default().push(point);
        }
        let budget = DISPLAY_BUDGET / categorized.len().max(1);
        let display = categorized
            .into_iter()
            .flat_map(|(class, points)| {
                let stride = points.len().div_ceil(budget).max(1);
                points
                    .into_iter()
                    .step_by(stride)
                    .map(move |p| CoverageCell { p, class })
            })
            .collect();
        (
            json!({
                "method": "same-face quadratic height fits on pre-subdivision surface, true principal curvature with XY metric",
                "face_cell_mm": FIT_CELL_MM,
                "probe_radii_mm": FIT_RADII_MM,
                "max_fit_rms_mm": FIT_RMS_MM,
                "curvature_margin_per_mm": CURVATURE_MARGIN,
                "ball_curvature_limit_per_mm": radius.recip(),
                "areas": regions,
                "interior_by_face": faces,
                "largest_uncovered_patches": largest_patches(&self.no_entry),
                "largest_finite_over_budget_patches": largest_patches(&self.finite_over_budget),
            }),
            display,
        )
    }
}

fn largest_patches(cells: &BTreeMap<[i32; 2], Patch>) -> Vec<Value> {
    let mut seen = HashSet::new();
    let mut stack = Vec::new();
    let mut patches = Vec::new();
    for &start in cells.keys() {
        if !seen.insert(start) {
            continue;
        }
        let mut region = Patch::default();
        stack.push(start);
        while let Some([x, y]) = stack.pop() {
            region.merge(&cells[&[x, y]]);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    let key = [x + dx, y + dy];
                    if cells.contains_key(&key) && seen.insert(key) {
                        stack.push(key);
                    }
                }
            }
        }
        patches.push(region);
    }
    patches.sort_by(|a, b| b.area.total_cmp(&a.area));
    patches.iter().take(4).map(Patch::to_json).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_reports_curvature_in_surface_metric() {
        let h = 0.50;
        let rows: Vec<_> = [[0., 0.]]
            .into_iter()
            .chain((0..8).map(|i| {
                let angle = std::f64::consts::TAU * i as f64 / 8.0;
                [angle.cos(), angle.sin()]
            }))
            .map(|[x, y]| {
                let dx = x * h;
                // Cylinder height jet at a tilted tangent. Its nonzero
                // curvature is z_xx / (1 + z_x²)^(3/2).
                [x, y, 0.5 * dx + 0.5 * 0.5 * dx * dx]
            })
            .collect();
        let expected = 0.5 / (1.0 + 0.25_f64).powf(1.5);
        assert!((max_curvature(&rows, h).unwrap() - expected).abs() < 1e-12);
    }
}
