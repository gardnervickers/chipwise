//! Coarse elliptic guide fields. The fine material replay owns every emitted chord.

use crate::section::{PassFamily, Point, bounds};

use super::{
    Block, EPS, Join, MAX_VERTICES, Notice, Planner, Shape, Stage, Trial, Work,
    contour::{Contour, marching_squares},
    field::Polygon,
    geometry::{distance, lerp, scale, sub, unit},
    pocket::{ArcLength, align_at_seam, contains},
};

const MAX_CELLS: usize = 65_536;
const DIRICHLET_SOLVE: SolveLimits = SolveLimits {
    iterations: 192,
    relative_residual: 1e-6,
};
// A small far patch can leave useful increments near the cleared boundary
// several orders of magnitude below the imposed unit potential.
const MIXED_SOLVE: SolveLimits = SolveLimits {
    iterations: 384,
    relative_residual: 1e-10,
};
const NECK_RELAX_SWEEPS: usize = 64;
const NECK_RELAX_CEILING: f64 = 1e-5;
const MAX_LAPS: usize = 48;
const BISECTIONS: usize = 7;
const FIT_TOLERANCE_MM: f64 = 0.02;

#[derive(Clone, Copy)]
struct SolveLimits {
    iterations: usize,
    relative_residual: f64,
}

#[derive(Clone, Copy)]
pub(super) enum Cell {
    Unknown,
    Boundary(f64),
}

pub(super) struct Grid {
    axes: [Vec<f64>; 2],
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) values: Vec<f64>,
    pub(super) active_nodes: usize,
    pub(super) iterations: usize,
    pub(super) neck_updates: usize,
    pub(super) active_components: usize,
    mixed_trace_collar: Option<Vec<bool>>,
}

impl Grid {
    pub(super) fn solve(
        ring: &[Point],
        pitch: f64,
        source: f64,
        mask: impl Fn(Point) -> Cell,
    ) -> Option<Self> {
        Self::solve_refined(ring, pitch, source, None, mask)
    }

    pub(super) fn solve_refined(
        ring: &[Point],
        pitch: f64,
        source: f64,
        neck: Option<(Point, f64)>,
        mask: impl Fn(Point) -> Cell,
    ) -> Option<Self> {
        Self::solve_region(ring, pitch, source, neck, false, false, mask)
    }

    #[cfg(test)]
    pub(super) fn solve_partitioned(
        ring: &[Point],
        pitch: f64,
        source: f64,
        neck: Option<(Point, f64)>,
        mask: impl Fn(Point) -> Cell,
    ) -> Option<Self> {
        Self::solve_region(ring, pitch, source, neck, true, false, mask)
    }

    /// Solve a unit-conductance Laplace stencil on a uniform lattice.
    /// An absent neighbor is a wall, so its face contributes zero flux.
    pub(super) fn solve_mixed(
        origin: Point,
        pitch: f64,
        width: usize,
        height: usize,
        cells: &[Option<Cell>],
    ) -> Option<Self> {
        let size = width.checked_mul(height)?;
        if width < 2
            || height < 2
            || size != cells.len()
            || size > MAX_CELLS
            || !pitch.is_finite()
            || pitch <= 0.0
        {
            return None;
        }
        let adjacent = |i: usize| {
            let x = i % width;
            [
                (x > 0).then(|| i - 1),
                (i >= width).then(|| i - width),
                (x + 1 < width).then(|| i + 1),
                (i + width < size).then(|| i + width),
            ]
        };
        let mut ids = vec![usize::MAX; size];
        let mut active = Vec::new();
        let mut boundary = Vec::new();
        let mut values = vec![0.0; size];
        let mut visited = vec![false; size];
        for (i, cell) in cells.iter().enumerate() {
            match cell {
                Some(Cell::Unknown) => {
                    ids[i] = active.len();
                    active.push(i);
                }
                Some(Cell::Boundary(value)) => {
                    if !value.is_finite() {
                        return None;
                    }
                    boundary.push(i);
                    values[i] = *value;
                    visited[i] = true;
                }
                None => {}
            }
        }
        if active.is_empty() || boundary.is_empty() {
            return None;
        }

        // A floating Neumann component has no unique solution. Every
        // unknown must be connected to a prescribed station.
        let mut front = 0;
        while front < boundary.len() {
            for j in adjacent(boundary[front]).into_iter().flatten() {
                if cells[j].is_some() && !visited[j] {
                    visited[j] = true;
                    boundary.push(j);
                }
            }
            front += 1;
        }
        if active.iter().any(|&i| !visited[i]) {
            return None;
        }

        let mut neighbors = Vec::with_capacity(active.len());
        let mut rhs = Vec::with_capacity(active.len());
        for &i in &active {
            let row = adjacent(i);
            neighbors.push(row.map(|j| {
                j.filter(|&j| cells[j].is_some())
                    .map_or((usize::MAX, 0.0), |j| (ids[j], 1.0))
            }));
            rhs.push(
                row.into_iter()
                    .flatten()
                    .filter_map(|j| match cells[j] {
                        Some(Cell::Boundary(value)) => Some(value),
                        _ => None,
                    })
                    .sum(),
            );
        }
        let (solution, iterations, active_components) =
            solve_components(&neighbors, &rhs, MIXED_SOLVE)?;
        for (&i, value) in active.iter().zip(solution) {
            values[i] = value;
        }

        // Copy the nearest solved station outside the wall. This makes
        // interpolation continue across the raster wall for vector clipping.
        // The extension is separate from the stencil and limited at trace time.
        let mut queue = Vec::with_capacity(size);
        let mut layers = vec![usize::MAX; size];
        for (i, cell) in cells.iter().enumerate() {
            if cell.is_some() {
                queue.push(i);
                layers[i] = 0;
            }
        }
        let mut front = 0;
        while front < queue.len() {
            let i = queue[front];
            for j in adjacent(i).into_iter().flatten() {
                if layers[j] == usize::MAX {
                    layers[j] = layers[i] + 1;
                    values[j] = values[i];
                    queue.push(j);
                }
            }
            front += 1;
        }
        let axes = std::array::from_fn(|axis| {
            (0..[width, height][axis])
                .map(|i| origin[axis] + i as f64 * pitch)
                .collect()
        });
        Some(Self {
            axes,
            width,
            height,
            values,
            active_nodes: active.len(),
            iterations,
            neck_updates: 0,
            active_components,
            mixed_trace_collar: Some(layers.into_iter().map(|layer| layer <= 2).collect()),
        })
    }

    pub(super) fn solve_region(
        ring: &[Point],
        pitch: f64,
        source: f64,
        neck: Option<(Point, f64)>,
        separate_components: bool,
        geometry_chart: bool,
        mask: impl Fn(Point) -> Cell,
    ) -> Option<Self> {
        let (lo, hi) = bounds(&[ring.to_vec()])?;
        if !pitch.is_finite() || pitch <= 0.0 {
            return None;
        }
        let [x, y] = [0, 1].map(|axis| {
            let mut origin = lo[axis] - 2.0 * pitch;
            let intervals = ((hi[axis] - origin) / pitch).ceil();
            if !intervals.is_finite() || intervals > (MAX_CELLS - 3) as f64 {
                return None;
            }
            let count = intervals as usize + 3;
            if geometry_chart {
                origin = lo[axis] + 0.5 * (hi[axis] - lo[axis] - (count - 1) as f64 * pitch);
            }
            let uniform: Vec<_> = (0..count).map(|i| origin + i as f64 * pitch).collect();
            let Some((p, gap)) = neck.filter(|_| !separate_components) else {
                return Some(uniform);
            };
            let fine = gap / (2.0 * std::f64::consts::SQRT_2);
            let centre = p[axis];
            let start = uniform.partition_point(|&x| x < centre - pitch);
            let stop = uniform.partition_point(|&x| x <= centre + pitch);
            if start == 0 || stop == uniform.len() {
                return Some(uniform);
            }
            let mut refined = uniform[..start].to_vec();
            for boundary in [uniform[start - 1], uniform[stop]] {
                let stations = ((boundary - centre).abs() / fine).ceil();
                if !stations.is_finite() || !(1.0..=MAX_CELLS as f64).contains(&stations) {
                    return None;
                }
                let count = stations as usize;
                let segment =
                    (0..count).map(|i| centre + (boundary - centre) * i as f64 / stations);
                if boundary < centre {
                    refined.extend(segment.rev().take(count - 1));
                } else {
                    refined.extend(segment);
                }
            }
            refined.extend_from_slice(&uniform[stop..]);
            Some(refined)
        });
        let axes = [x?, y?];
        let [width, height] = axes.each_ref().map(Vec::len);
        let size = width.checked_mul(height)?;
        if size > MAX_CELLS {
            return None;
        }
        let mut grid = Self {
            axes,
            width,
            height,
            values: vec![0.0; size],
            active_nodes: 0,
            iterations: 0,
            neck_updates: 0,
            active_components: 1,
            mixed_trace_collar: None,
        };
        let mut ids = vec![usize::MAX; size];
        let mut active = Vec::new();
        for (i, id) in ids.iter_mut().enumerate() {
            match mask(grid.point(i % width, i / width)) {
                Cell::Unknown => {
                    if i % width == 0 || i % width == width - 1 || i < width || i >= size - width {
                        return None;
                    }
                    *id = active.len();
                    active.push(i);
                }
                Cell::Boundary(value) => grid.values[i] = value,
            }
        }
        if active.is_empty() {
            return None;
        }
        let mut neighbors = Vec::with_capacity(active.len());
        let mut rhs = Vec::with_capacity(active.len());
        for &i in &active {
            let x = i % width;
            let y = i / width;
            let distances = [
                grid.axes[0][x] - grid.axes[0][x - 1],
                grid.axes[1][y] - grid.axes[1][y - 1],
                grid.axes[0][x + 1] - grid.axes[0][x],
                grid.axes[1][y + 1] - grid.axes[1][y],
            ];
            let dx = 0.5 * (distances[0] + distances[2]);
            let dy = 0.5 * (distances[1] + distances[3]);
            // The two rows sharing a cell face use the same conductance.
            let weights = [
                dy / distances[0],
                dx / distances[1],
                dy / distances[2],
                dx / distances[3],
            ];
            let adjacent = [i - 1, i - width, i + 1, i + width];
            rhs.push(
                source * dx * dy
                    + adjacent
                        .iter()
                        .zip(weights)
                        .filter(|&(&j, _)| ids[j] == usize::MAX)
                        .map(|(&j, weight)| weight * grid.values[j])
                        .sum::<f64>(),
            );
            neighbors.push(std::array::from_fn(|j| (ids[adjacent[j]], weights[j])));
        }
        let (mut values, iterations) = if separate_components {
            let (values, iterations, components) =
                solve_components(&neighbors, &rhs, DIRICHLET_SOLVE)?;
            grid.active_components = components;
            (values, iterations)
        } else {
            solve(&neighbors, &rhs, DIRICHLET_SOLVE)?
        };
        grid.active_nodes = active.len();
        grid.iterations = iterations;
        if source == 0.0
            && let Some((midpoint, _)) = neck
        {
            let local: Vec<_> = active
                .iter()
                .enumerate()
                .filter_map(|(j, &i)| {
                    (values[j] <= NECK_RELAX_CEILING
                        && distance(grid.point(i % width, i / width), midpoint) <= 16.0 * pitch)
                        .then_some(j)
                })
                .collect();
            // A global absolute residual can hide the entire signal in a
            // thin neck. Relax the same stencil locally with nonnegative
            // boundary values and preserve its small complementary values.
            for &j in &local {
                values[j] = 0.0;
            }
            for sweep in 0..NECK_RELAX_SWEEPS {
                let order = (0..local.len()).map(|i| {
                    local[if sweep % 2 == 0 {
                        i
                    } else {
                        local.len() - i - 1
                    }]
                });
                for j in order {
                    let row = &neighbors[j];
                    let weighted = rhs[j]
                        + row
                            .iter()
                            .filter_map(|&(k, w)| values.get(k).map(|v| w * v.max(0.0)))
                            .sum::<f64>();
                    values[j] = weighted / row.iter().map(|(_, w)| w).sum::<f64>();
                }
            }
            grid.neck_updates = local.len() * NECK_RELAX_SWEEPS;
        }
        for (i, value) in active.into_iter().zip(values) {
            grid.values[i] = value;
        }
        Some(grid)
    }

    pub(super) fn point(&self, x: usize, y: usize) -> Point {
        [self.axes[0][x], self.axes[1][y]]
    }

    pub(super) fn gradient(&self, p: Point) -> Point {
        let (x, y, sx, sy) = self.cell_coordinates(p);
        let dx = self.axes[0][x + 1] - self.axes[0][x];
        let dy = self.axes[1][y + 1] - self.axes[1][y];
        let i = y * self.width + x;
        let [a, b, c, d] = [i, i + 1, i + self.width, i + self.width + 1].map(|j| self.values[j]);
        [
            ((b - a) * (1.0 - sy) + (d - c) * sy) / dx,
            ((c - a) * (1.0 - sx) + (d - b) * sx) / dy,
        ]
    }

    pub(super) fn sample_value(&self, p: Point) -> f64 {
        let (x, y, sx, sy) = self.cell_coordinates(p);
        let i = y * self.width + x;
        let [a, b, c, d] = [i, i + 1, i + self.width, i + self.width + 1].map(|j| self.values[j]);
        (a * (1.0 - sx) + b * sx) * (1.0 - sy) + (c * (1.0 - sx) + d * sx) * sy
    }

    fn cell_coordinates(&self, p: Point) -> (usize, usize, f64, f64) {
        let [x, y] = [0, 1].map(|axis| {
            let stations = &self.axes[axis];
            stations
                .partition_point(|&v| v <= p[axis])
                .saturating_sub(1)
                .min(stations.len() - 2)
        });
        let lo = self.point(x, y);
        let hi = self.point(x + 1, y + 1);
        let [dx, dy] = sub(hi, lo);
        let sx = ((p[0] - lo[0]) / dx).clamp(0.0, 1.0);
        let sy = ((p[1] - lo[1]) / dy).clamp(0.0, 1.0);
        (x, y, sx, sy)
    }

    pub(super) fn nearest_station(&self, p: Point) -> [usize; 2] {
        std::array::from_fn(|axis| {
            self.axes[axis]
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| (*a - p[axis]).abs().total_cmp(&(*b - p[axis]).abs()))
                .unwrap()
                .0
        })
    }

    pub(super) fn trace(&self, iso: f64) -> Vec<Contour> {
        let contours = marching_squares(self.width, self.height, &self.values, iso, |x, y| {
            self.point(x, y)
        });
        let Some(collar) = &self.mixed_trace_collar else {
            return contours;
        };
        let mut clipped = Vec::new();
        for contour in contours {
            let points = &contour.points;
            let n = points.len();
            let edge_count = n - usize::from(!contour.closed);
            let inside = |i: usize| {
                let midpoint = lerp(points[i], points[(i + 1) % n], 0.5);
                let (x, y, _, _) = self.cell_coordinates(midpoint);
                let b = y * self.width + x;
                [b, b + 1, b + self.width, b + self.width + 1]
                    .into_iter()
                    .all(|j| collar[j])
            };
            let seam = if contour.closed {
                let Some(outside) = (0..edge_count).find(|&i| !inside(i)) else {
                    clipped.push(contour);
                    continue;
                };
                outside + 1
            } else {
                0
            };
            let mut span = Vec::new();
            for i in (seam..seam + edge_count).map(|i| i % edge_count) {
                if inside(i) {
                    if span.is_empty() {
                        span.push(points[i]);
                    }
                    span.push(points[(i + 1) % n]);
                } else if !span.is_empty() {
                    clipped.push(Contour {
                        points: std::mem::take(&mut span),
                        closed: false,
                    });
                }
            }
            if !span.is_empty() {
                clipped.push(Contour {
                    points: span,
                    closed: false,
                });
            }
        }
        clipped
    }
}

/// A Dirichlet neck cut can separate the active stencil into independent
/// blocks. Relabel each block in original row order before solving it.
fn solve_components(
    neighbors: &[[(usize, f64); 4]],
    rhs: &[f64],
    limits: SolveLimits,
) -> Option<(Vec<f64>, usize, usize)> {
    let mut assigned = vec![false; rhs.len()];
    let mut indices = vec![usize::MAX; rhs.len()];
    let mut values = vec![0.0; rhs.len()];
    let mut components = 0;
    let mut iterations = 0;
    for first in 0..rhs.len() {
        if assigned[first] {
            continue;
        }
        let mut nodes = vec![first];
        assigned[first] = true;
        let mut front = 0;
        while front < nodes.len() {
            for (next, _) in neighbors[nodes[front]] {
                if next < rhs.len() && !assigned[next] {
                    nodes.push(next);
                    assigned[next] = true;
                }
            }
            front += 1;
        }
        components += 1;
        if nodes.len() == rhs.len() {
            let (values, iterations) = solve(neighbors, rhs, limits)?;
            return Some((values, iterations, 1));
        }
        nodes.sort_unstable();
        for (local, &original) in nodes.iter().enumerate() {
            indices[original] = local;
        }
        let block = nodes
            .iter()
            .map(|&original| {
                neighbors[original]
                    .map(|(id, weight)| (indices.get(id).copied().unwrap_or(usize::MAX), weight))
            })
            .collect::<Vec<_>>();
        let block_rhs = nodes.iter().map(|&id| rhs[id]).collect::<Vec<_>>();
        let (solution, work) = solve(&block, &block_rhs, limits)?;
        iterations += work;
        for (&id, value) in nodes.iter().zip(solution) {
            values[id] = value;
        }
    }
    Some((values, iterations, components))
}

// Five-point Dirichlet stencil with an IC(0) preconditioner. Off-diagonal
// stencil neighbors have no triangles, so their lower factors need no fill.
fn solve(
    neighbors: &[[(usize, f64); 4]],
    rhs: &[f64],
    limits: SolveLimits,
) -> Option<(Vec<f64>, usize)> {
    let n = rhs.len();
    let stencil_diagonal: Vec<_> = neighbors
        .iter()
        .map(|row| row.iter().map(|&(_, weight)| weight).sum::<f64>())
        .collect();
    let mut diagonal = vec![0.0_f64; n];
    for (i, adjacent) in neighbors.iter().enumerate() {
        let sum = adjacent[..2]
            .iter()
            .filter_map(|&(j, weight)| diagonal.get(j).map(|d| (weight / d).powi(2)))
            .sum::<f64>();
        diagonal[i] = (stencil_diagonal[i] - sum).sqrt();
    }
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let tolerance2 = dot(rhs, rhs) * limits.relative_residual.powi(2);
    let precondition = |r: &[f64], z: &mut [f64]| {
        for (i, a) in neighbors.iter().enumerate() {
            z[i] = (r[i]
                + a[..2]
                    .iter()
                    .filter_map(|&(j, weight)| z.get(j).map(|v| weight * v / diagonal[j]))
                    .sum::<f64>())
                / diagonal[i];
        }
        for (i, a) in neighbors.iter().enumerate().rev() {
            z[i] = (z[i]
                + a[2..]
                    .iter()
                    .filter_map(|&(j, weight)| z.get(j).map(|v| weight * v))
                    .sum::<f64>()
                    / diagonal[i])
                / diagonal[i];
        }
    };
    let mut x = vec![0.0; n];
    let mut r = rhs.to_vec();
    let mut z = vec![0.0; n];
    let mut stencil = vec![0.0; n];
    if tolerance2 == 0.0 {
        return Some((x, 0));
    }
    precondition(&r, &mut z);
    let mut p = z.clone();
    let mut rz = dot(&r, &z);
    for iteration in 1..=limits.iterations {
        for (i, a) in neighbors.iter().enumerate() {
            stencil[i] = stencil_diagonal[i] * p[i]
                - a.iter()
                    .filter_map(|&(j, weight)| p.get(j).map(|v| weight * v))
                    .sum::<f64>();
        }
        let alpha = rz / dot(&p, &stencil);
        for i in 0..n {
            x[i] += alpha * p[i];
            r[i] -= alpha * stencil[i];
        }
        if dot(&r, &r) <= tolerance2 {
            return Some((x, iteration));
        }
        precondition(&r, &mut z);
        let next = dot(&r, &z);
        let beta = next / rz;
        for i in 0..n {
            p[i] = z[i] + beta * p[i];
        }
        rz = next;
    }
    None
}

pub(super) fn area(ring: &[Point]) -> f64 {
    let Some(&anchor) = ring.first() else {
        return 0.0;
    };
    let mut twice_area = 0.0;
    let mut roundoff = 0.0;
    for (a, b) in ring[1..]
        .windows(2)
        .map(|pair| (sub(pair[0], anchor), sub(pair[1], anchor)))
    {
        twice_area += a[0] * b[1] - a[1] * b[0];
        // A collinear ring can acquire a tiny cross product after rotation.
        // Bound it using lengths so that the bound also holds on an axis.
        roundoff += a[0].hypot(a[1]) * b[0].hypot(b[1]);
    }
    if twice_area.abs() <= 8.0 * f64::EPSILON * roundoff {
        0.0
    } else {
        0.5 * twice_area
    }
}

fn hole_point(ring: &[Point]) -> Option<Point> {
    let (lo, hi) = bounds(&[ring.to_vec()])?;
    let mid = lerp(lo, hi, 0.5);
    if contains(ring, mid) {
        return Some(mid);
    }
    // Use scanline interior intervals for nonconvex or asymmetric islands.
    let mut crosses = ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .filter(|&(a, b)| (a[1] > mid[1]) != (b[1] > mid[1]))
        .map(|(a, b)| lerp(*a, *b, (mid[1] - a[1]) / (b[1] - a[1]))[0])
        .collect::<Vec<_>>();
    crosses.sort_by(f64::total_cmp);
    crosses
        .chunks_exact(2)
        .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))
        .map(|x| [(x[0] + x[1]) * 0.5, mid[1]])
}

pub(super) fn boss_offsets<'a>(rings: &'a [Vec<Point>], outer: usize) -> Vec<(&'a [Point], Point)> {
    let Some(envelope) = rings.get(outer) else {
        return Vec::new();
    };
    let envelope = Polygon::new(std::slice::from_ref(envelope));
    let nested: Vec<_> = rings
        .iter()
        .enumerate()
        .filter(|&(i, ring)| i != outer && area(ring) > 0.0 && envelope.contains_ring(ring))
        .map(|(_, ring)| Polygon::new(std::slice::from_ref(ring)))
        .collect();
    rings
        .iter()
        .filter(|ring| {
            area(ring) < 0.0
                && envelope.contains_ring(ring)
                && !nested.iter().any(|other| other.contains_ring(ring))
        })
        .filter_map(|ring| Some((ring.as_slice(), hole_point(ring)?)))
        .collect()
}

fn guide(trace: Contour, spacing: f64) -> Option<Vec<Point>> {
    let mut dense = trace.resample(spacing, MAX_VERTICES)?;
    dense.smooth(5);
    Some(dense.points)
}

pub(super) fn seam_loop(
    mut points: Vec<Point>,
    seed: Point,
    ray: Point,
    clockwise: bool,
) -> Option<Vec<Point>> {
    if clockwise {
        points.reverse();
    }
    let mut points = align_at_seam(&points, seed, ray)?;
    if clockwise {
        points[1..].reverse();
    }
    Some(points)
}

// Move each interior vertex up to the fit tolerance. The original and fitted
// chords have matching endpoints, so their linear correspondence has the same
// bound throughout each chord. Never certify or emit the unfitted chain.
pub(super) fn fit(chain: &[Point]) -> Vec<Point> {
    let mut fitted = chain.to_vec();
    for (i, w) in chain.windows(3).enumerate() {
        let target = lerp(w[1], lerp(w[0], w[2], 0.5), 0.5);
        let delta = sub(target, w[1]);
        fitted[i + 1] = lerp(
            w[1],
            target,
            (FIT_TOLERANCE_MM / distance(delta, [0.0; 2])).min(1.0),
        );
    }
    fitted
}

impl Planner<'_> {
    pub(super) fn try_poisson_front(&mut self, seed: Point, orbit: f64) -> bool {
        let Some(index) = self.pocket_domain(seed) else {
            return false;
        };
        let rings = &self.level.section.centre_domain_polylines;
        if !boss_offsets(rings, index).is_empty() {
            return false;
        }
        let wall = &rings[index];
        let grid = {
            let _timer = self.profile.measure(Stage::Fields);
            Grid::solve(wall, self.radius / 8.0, 1.0, |p| {
                // Project swept material to clearance for the cutter centre.
                // In particular, the stamped circular entry is an inner boundary.
                if contains(wall, p)
                    && distance(p, seed) > orbit
                    && self.field.sample_distance(p) < self.radius
                {
                    Cell::Unknown
                } else {
                    Cell::Boundary(0.0)
                }
            })
        };
        let Some(grid) = grid else {
            self.field_notice(
                "poisson_unavailable",
                seed,
                "closed-pocket PCG has no bounded converged solution",
            );
            return false;
        };
        let max = grid.values.iter().copied().fold(0.0, f64::max);
        if std::env::var_os("S5_TRACE_LEGACY_FIELD").is_some() {
            let topology: Vec<_> = [0.0078125, 0.015625, 0.03125, 0.0625, 0.125, 0.5]
                .map(|phase| {
                    (
                        phase,
                        grid.trace(phase * max)
                            .iter()
                            .map(|c| (area(&c.points), c.closed && contains(&c.points, seed)))
                            .collect::<Vec<_>>(),
                    )
                })
                .into();
            eprintln!(
                "legacy Poisson seed={seed:?} orbit={orbit:.6} pitch={:.6} max={max:.6} topology={topology:?}",
                grid.axes[0][1] - grid.axes[0][0]
            );
        }
        let current = self.current().unwrap();
        let seam = unit(sub(current, seed));
        let tangent = super::geometry::left(seam);
        let first = (0..64)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / 64.0;
                let d = super::geometry::add(scale(seam, a.cos()), scale(tangent, a.sin()));
                super::geometry::add(seed, scale(d, orbit))
            })
            .collect();
        let spacing = self.spacing * 0.6;
        let trace = |phase: f64| {
            if phase >= 1.0 {
                return align_at_seam(wall, seed, seam);
            }
            let mut c = grid
                .trace(phase * max)
                .into_iter()
                .find(|c| c.closed && area(&c.points) < 0.0 && contains(&c.points, seed))?;
            c.points.reverse();
            align_at_seam(&guide(c, spacing)?, seed, seam)
        };
        self.grow_field(
            first,
            0.0,
            1.0,
            PassFamily::SpiralToOffset,
            "poisson_front",
            trace,
        )
    }

    pub(super) fn try_harmonic_fronts(&mut self) {
        let rings = &self.level.section.centre_domain_polylines;
        let spacing = self.spacing * 0.6;
        for (index, outer) in rings.iter().enumerate().filter(|(_, r)| area(r) > 0.0) {
            let bosses = boss_offsets(rings, index);
            if bosses.is_empty() {
                continue;
            }
            let grid = {
                let _timer = self.profile.measure(Stage::Fields);
                Grid::solve(outer, self.radius / 8.0, 0.0, |p| {
                    if !contains(outer, p) {
                        Cell::Boundary(1.0)
                    } else if bosses.iter().any(|(ring, _)| contains(ring, p)) {
                        Cell::Boundary(0.0)
                    } else {
                        Cell::Unknown
                    }
                })
            };
            let Some(grid) = grid else {
                self.field_notice(
                    "harmonic_unavailable",
                    outer[0],
                    "boss-region PCG has no bounded converged solution",
                );
                continue;
            };
            for &(wall, seed) in &bosses {
                let single = |c: &Contour| {
                    c.closed
                        && area(&c.points) < 0.0
                        && contains(&c.points, seed)
                        && bosses
                            .iter()
                            .all(|&(_, other)| other == seed || !contains(&c.points, other))
                };
                // Find the topmost sublevel branch surrounding just this boss.
                // A shared contour above the saddle never becomes a boss pass.
                let mut low = 0.0;
                let mut high = 1.0;
                if bosses.len() == 1 {
                    low = 0.999;
                } else {
                    for _ in 0..10 {
                        let mid = (low + high) * 0.5;
                        if grid.trace(mid).iter().any(&single) {
                            low = mid;
                        } else {
                            high = mid;
                        }
                    }
                    self.field_notice(
                        "harmonic_saddle_search",
                        seed,
                        "bisection tests for a one-boss branch below the first contour merger",
                    );
                }
                if low <= EPS {
                    self.field_notice(
                        "harmonic_saddle_unresolved",
                        seed,
                        "the coarse grid exposes no contour separating this boss from its neighbors",
                    );
                    continue;
                }
                let Some(first) = grid
                    .trace(low)
                    .into_iter()
                    .find(&single)
                    .and_then(|c| guide(c, spacing))
                else {
                    continue;
                };
                let starts = (0..first.len()).filter(|&i| {
                    self.legal(first[i], first[i])
                        && self.material.clear_capsule(
                            first[i],
                            first[i],
                            self.radius + super::LINK_MARGIN,
                        )
                });
                let Some(i) = starts.min_by(|&a, &b| {
                    let from = self.current().unwrap_or(outer[0]);
                    distance(first[a], from).total_cmp(&distance(first[b], from))
                }) else {
                    self.field_notice(
                        "harmonic_front_blocked",
                        seed,
                        "the isolated branch has no swept-clear start below the saddle",
                    );
                    continue;
                };
                let ray = unit(sub(first[i], seed));
                let Some(first) = seam_loop(first, seed, ray, true) else {
                    continue;
                };
                let trace = |phase: f64| {
                    if phase >= 1.0 {
                        return seam_loop(wall.to_vec(), seed, ray, true);
                    }
                    let c = grid.trace(low * (1.0 - phase)).into_iter().find(&single)?;
                    seam_loop(guide(c, spacing)?, seed, ray, true)
                };
                self.grow_field(
                    first,
                    0.0,
                    1.0,
                    PassFamily::OffsetRing,
                    "harmonic_front",
                    trace,
                );
            }
        }
    }

    fn grow_field(
        &mut self,
        mut previous: Vec<Point>,
        mut phase: f64,
        end: f64,
        family: PassFamily,
        kind: &'static str,
        trace: impl Fn(f64) -> Option<Vec<Point>>,
    ) -> bool {
        let mut advanced = false;
        let previous_family = self.pass_family.replace(family);
        for _ in 0..MAX_LAPS {
            if phase >= end - EPS {
                break;
            }
            let mut best = None;
            let mut blocked = None;
            let mut low = phase;
            let mut high = end;
            for attempt in 0..=BISECTIONS {
                let at = if attempt == 0 {
                    high
                } else {
                    (low + high) * 0.5
                };
                self.profile.count(Work::ContourTraces);
                let points = {
                    let _timer = self.profile.measure(Stage::Tracing);
                    trace(at)
                };
                let Some(points) = points else {
                    high = at;
                    continue;
                };
                self.profile.last_guard.set(None);
                let result = self.check_field_lap(&previous, &points);
                if std::env::var_os("S5_TRACE_LEGACY_FIELD").is_some() {
                    match &result {
                        Ok(t) => eprintln!(
                            "{kind} phase={phase:.6} trial={at:.6} accepted_certificate peak={:.6} aim={:.6} engaged={:.6} length={:.6}",
                            t.peak, self.aim, t.engaged, t.length
                        ),
                        Err(b) => {
                            eprint!(
                                "{kind} phase={phase:.6} trial={at:.6} chord_end={:?} reason={}",
                                b.at, b.reason
                            );
                            if let Some(g) = self.profile.last_guard.get() {
                                eprint!(
                                    " guard={} sample={:?} measured={:.6} limit={:.6}",
                                    g.check, g.at, g.measured, g.limit
                                );
                            }
                            eprintln!();
                        }
                    }
                }
                match result {
                    Ok(trial)
                        if trial.peak <= self.aim
                            || (at == end && trial.peak <= 1.1 * self.aim) =>
                    {
                        best = Some((at, points, trial));
                        low = at;
                        if at == end {
                            break;
                        }
                    }
                    Ok(_) => {
                        blocked = Some(Block {
                            at: points[0],
                            reason: "fitted lap exceeds the measured engagement aim",
                        });
                        high = at;
                    }
                    Err(block) => {
                        blocked = Some(block);
                        high = at;
                    }
                }
            }
            let Some((at, points, mut trial)) = best else {
                let block = blocked.unwrap_or(Block {
                    at: previous[0],
                    reason: "no nested front remains below the isotherm ridge or saddle",
                });
                self.field_notice("field_lap_blocked", block.at, block.reason);
                break;
            };
            if at == end {
                // The blend approaches the exact wall, but only the following
                // revolution is fully on it.
                self.field_notice(
                    kind,
                    points[0],
                    "checked blend reaches the centre-domain wall offset",
                );
            } else {
                self.field_notice(
                    kind,
                    points[0],
                    "arc-length blend bisected on measured cutting engagement",
                );
            }
            trial.spiral = true;
            self.commit_as(trial, family);
            previous = points;
            phase = at;
            advanced = true;
            if at == end {
                match self.check_field_lap(&previous, &previous) {
                    Ok(mut wall) => {
                        wall.wall_contour_start = Some(0);
                        self.commit_as(wall, family);
                    }
                    Err(block) => self.field_notice("field_wall_blocked", block.at, block.reason),
                }
            }
        }
        self.pass_family = previous_family;
        advanced
    }

    fn check_field_lap(&self, previous: &[Point], target: &[Point]) -> Result<Trial, Block> {
        let count = target.len().max(previous.len());
        let from = ArcLength::new(previous);
        let to = ArcLength::new(target);
        let chain: Vec<_> = (0..=count)
            .map(|i| {
                let t = i as f64 / count as f64;
                let ramp = (t / 0.45).min(1.0);
                lerp(from.at(t), to.at(t), ramp * ramp * (3.0 - 2.0 * ramp))
            })
            .collect();
        let mut chain = fit(&chain);
        let join = if self.current().is_some_and(|p| distance(p, chain[0]) < 1e-6) {
            chain[0] = self.current().unwrap();
            Join::Continue
        } else {
            self.join(chain[0]).ok_or(Block {
                at: chain[0],
                reason: "no verified clear start for the fitted lap",
            })?
        };
        let trial = self.try_chain(chain, join, false, Shape::Front)?;
        if let Some(block) = trial.blocked {
            return Err(block);
        }
        if trial.engaged < 0.45 * trial.length || trial.work < 0.035 * self.step * trial.length {
            if std::env::var_os("S5_TRACE_LEGACY_FIELD").is_some() {
                eprintln!(
                    "load at {:?}: fraction={:.6} min=0.45 work/mm={:.6} min={:.6}",
                    previous[0],
                    trial.engaged / trial.length,
                    trial.work / trial.length,
                    0.035 * self.step
                );
            }
            return Err(Block {
                at: previous[0],
                reason: "fitted lap does not sustain loaded cutting",
            });
        }
        Ok(trial)
    }

    pub(super) fn field_notice(
        &mut self,
        kind: &'static str,
        location: Point,
        reason: &'static str,
    ) {
        self.fallbacks.push(Notice {
            kind,
            location,
            reason,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_station_counts_refuse_the_field_before_allocating() {
        let ring = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
        let mask = |_| Cell::Unknown;
        assert!(Grid::solve_refined(&ring, f64::MIN_POSITIVE, 0.0, None, mask).is_none());
        assert!(
            Grid::solve_refined(&ring, 0.1, 0.0, Some(([0.0, 0.0], f64::MIN_POSITIVE)), mask,)
                .is_none()
        );
    }

    #[test]
    fn mixed_strip_preserves_a_linear_gradient_through_the_wall_collar() {
        let width = 11;
        let height = 13;
        let cells: Vec<_> = (0..width * height)
            .map(|i| {
                (5..=7).contains(&(i / width)).then(|| match i % width {
                    0 => Cell::Boundary(0.0),
                    10 => Cell::Boundary(1.0),
                    _ => Cell::Unknown,
                })
            })
            .collect();
        let grid = Grid::solve_mixed([0.0, 0.0], 1.0, width, height, &cells).unwrap();
        for y in 3..=9 {
            for x in 0..width {
                assert!((grid.values[y * width + x] - x as f64 / 10.0).abs() < 1e-6);
            }
        }
        let traces = grid.trace(0.55);
        assert_eq!(traces.len(), 1);
        let trace = &traces[0];
        assert!(!trace.closed);
        assert_eq!(trace.points.first().unwrap()[1], 9.0);
        assert_eq!(trace.points.last().unwrap()[1], 3.0);
        assert!(trace.points.iter().all(|p| (p[0] - 5.5).abs() < 1e-5));
    }

    #[test]
    fn mixed_grid_requires_dirichlet_data_in_every_component() {
        let cells = [
            Some(Cell::Boundary(0.0)),
            Some(Cell::Unknown),
            None,
            Some(Cell::Unknown),
            Some(Cell::Boundary(1.0)),
            Some(Cell::Unknown),
            None,
            Some(Cell::Unknown),
        ];
        assert!(Grid::solve_mixed([0.0, 0.0], 1.0, 4, 2, &cells).is_none());
    }

    #[test]
    fn elliptic_stencil_preserves_boundary_values_and_source() {
        let ring = [[0.0, 0.0], [8.0, 0.0], [8.0, 8.0], [0.0, 8.0]];
        for source in [0.0, 1.0] {
            let grid = Grid::solve(&ring, 1.0, source, |[x, y]| {
                if x > 0.0 && x < 8.0 && y > 0.0 && y < 8.0 {
                    Cell::Unknown
                } else {
                    Cell::Boundary(if source == 0.0 { x / 8.0 } else { 0.0 })
                }
            })
            .unwrap();
            let i = 6 * grid.width + 6;
            if source == 0.0 {
                assert!((grid.values[i] - 0.5).abs() < 1e-6);
            }
            let sum = [i - 1, i + 1, i - grid.width, i + grid.width]
                .into_iter()
                .map(|j| grid.values[j])
                .sum::<f64>();
            assert!((4.0 * grid.values[i] - sum - source).abs() < 1e-5);
        }
    }

    #[test]
    fn refined_dirichlet_grid_preserves_a_linear_potential() {
        let ring = [[0.0, 0.0], [8.0, 0.0], [8.0, 8.0], [0.0, 8.0]];
        let centre = [4.0, 4.0];
        let gap = 0.30;
        let grid = Grid::solve_refined(&ring, 0.75, 0.0, Some((centre, gap)), |[x, y]| {
            if (0.0..8.0).contains(&x) && (0.0..8.0).contains(&y) {
                Cell::Unknown
            } else {
                Cell::Boundary(x / 8.0)
            }
        })
        .unwrap();
        let [x, y] = grid.nearest_station(centre);
        assert_eq!(grid.point(x, y), centre);
        assert!(distance(grid.point(x + 1, y + 1), centre) <= gap / 2.0);
        assert!((grid.values[y * grid.width + x] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn harmonic_annulus_traces_clockwise_around_the_boss() {
        let ring = [[-8.0, -8.0], [8.0, -8.0], [8.0, 8.0], [-8.0, 8.0]];
        let centre = [0.0, 0.0];
        let grid = Grid::solve(&ring, 0.5, 0.0, |p| {
            if distance(p, centre) <= 2.0 {
                Cell::Boundary(0.0)
            } else if contains(&ring, p) {
                Cell::Unknown
            } else {
                Cell::Boundary(1.0)
            }
        })
        .unwrap();
        for iso in [0.25, 0.50, 0.75] {
            let contours = grid.trace(iso);
            assert_eq!(contours.len(), 1);
            assert!(contours[0].closed && area(&contours[0].points) < 0.0);
            assert!(contains(&contours[0].points, centre));
        }
    }
}
