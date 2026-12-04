//! A warm-started, cell-centred Poisson stencil in a geometry-derived frame.

use std::collections::VecDeque;

use crate::section::{Point, segments};

use super::super::{
    Planner,
    contour::{Contour, marching_squares},
    geometry::{add, distance, dot, left, lerp, scale, sub, unit},
    material::Material,
    wall_distance::field::WallDistance,
};
use super::frame::Frame;

const CELL_LIMIT: usize = 65_536;
const ITERATION_LIMIT: usize = 384;
const RESIDUAL_RATIO: f64 = 1e-8;
const SOURCE_STRENGTH: f64 = 0.05;
const WALL_VALUE: f64 = 1.0;

pub(super) struct Grid {
    pub(super) frame: Frame,
    pub(super) enclosed: bool,
    points: Vec<Point>,
    width: usize,
    height: usize,
    pitch: f64,
    neighbors: Vec<[Option<usize>; 4]>,
    cells: Vec<Cell>,
    visits: Vec<usize>,
    values: Vec<f64>,
    clear_faces: Vec<[Option<f64>; 4]>,
    wall_faces: Vec<[Option<(usize, f64)>; 4]>,
    physical_walls: Vec<[Option<Point>; 4]>,
    wall_distances: Vec<f64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cell {
    Wall,
    Clear,
    Active,
    Retired,
}

pub(super) struct Component {
    pub(super) points: Vec<Point>,
    indices: Vec<usize>,
    pub(super) seed: Point,
    pub(super) touches_clear: bool,
}

impl Component {
    pub(super) fn indices(&self) -> &[usize] {
        &self.indices
    }

    pub(super) fn membership(&self) -> (usize, usize) {
        // Active cells only disappear, so the same member and count identify
        // one unchanged component throughout this lattice's lifetime.
        (self.indices[0], self.indices.len())
    }
}

impl Grid {
    pub(super) fn new(planner: &Planner<'_>) -> Option<Self> {
        let coarse = Self::at_pitch(planner, planner.radius * super::FIELD_PITCH_RADIUS)?;
        if coarse.enclosed {
            // A closed lap returns to its own cleared bank. Sample the normal
            // advance finely enough that the last annulus still has a stencil
            // between the cleared bank and the fixed wall value.
            let pitch = (planner.step / 3.0).max(4.0 * planner.material.pitch);
            if pitch < coarse.pitch
                && let Some(fine) = Self::at_pitch(planner, pitch)
            {
                return Some(fine);
            }
        }
        Some(coarse)
    }

    fn at_pitch(planner: &Planner<'_>, pitch: f64) -> Option<Self> {
        let rings = &planner.level.section.centre_domain_polylines;
        let edges = segments(rings);
        let perimeter: f64 = edges.clone().map(|(a, b)| distance(a, b)).sum();
        if !perimeter.is_finite() || perimeter <= 0.0 {
            return None;
        }
        // Integrate the boundary moments over segments, so tessellation,
        // contour seams and winding do not choose a lattice direction.
        let centre = edges.clone().fold([0.0; 2], |mean, (a, b)| {
            add(mean, scale(lerp(a, b, 0.5), distance(a, b) / perimeter))
        });
        let [difference, product, spread] = edges.clone().fold([0.0; 3], |sum, (a, b)| {
            let weight = distance(a, b) / perimeter;
            let sample = |p| {
                let [x, y] = scale(sub(p, centre), pitch.recip());
                [x * x - y * y, 2.0 * x * y, x * x + y * y]
            };
            let [start, middle, end] = [a, lerp(a, b, 0.5), b].map(sample);
            std::array::from_fn(|i| sum[i] + (start[i] + 4.0 * middle[i] + end[i]) * weight / 6.0)
        });
        // A coordinate-grid perturbation makes smaller moment differences
        // indistinguishable from a tie.
        let resolution =
            crate::tolerance::coordinate_quantum(&planner.level.section).max(planner.radius * 1e-8);
        let moment_uncertainty = 4.0 * resolution / pitch * spread.sqrt();
        let axis = if difference.hypot(product) > moment_uncertainty {
            let angle = 0.5 * product.atan2(difference);
            let (sine, cosine) = angle.sin_cos();
            [cosine, sine]
        } else {
            // With repeated principal moments prefer the operation pose.
            // Without one, use the same geometry-derived frame as the chart.
            planner
                .wavefront_pose()
                .filter(|&start| distance(start, centre) > planner.radius * 1e-8)
                .map(|start| unit(sub(start, centre)))
                .or_else(|| super::chart::intrinsic_axis(planner.level))?
        };
        let axes = [axis, left(axis)];
        let extents = rings.iter().flatten().fold([0.0_f64; 2], |size, &p| {
            let d = sub(p, centre);
            [
                size[0].max(dot(d, axes[0]).abs()),
                size[1].max(dot(d, axes[1]).abs()),
            ]
        });
        Self::in_window(planner, pitch, centre, axes, extents)
    }

    pub(super) fn refine_entry_bank(
        &self,
        planner: &Planner<'_>,
        component: &Component,
    ) -> Option<(Self, Component)> {
        if component.touches_clear
            || planner.reused_entry_chords == 0
            || !component
                .points
                .iter()
                .all(|&p| planner.field.enclosed_at(p))
        {
            return None;
        }
        let pitch = 3.0 * planner.material.pitch;
        if pitch >= self.pitch {
            return None;
        }
        let axis = self.frame.primary();
        let axes = [axis, left(axis)];
        let extents = axes.map(|axis| {
            component.points.iter().fold(0.0_f64, |extent, &p| {
                extent.max(dot(sub(p, component.seed), axis).abs())
            }) + 2.0 * self.pitch
        });
        let fine = Self::in_window(planner, pitch, component.seed, axes, extents)?;
        let resolved = fine
            .components()
            .into_iter()
            .filter(|candidate| {
                candidate.touches_clear
                    && candidate.points.iter().any(|&point| {
                        component
                            .points
                            .iter()
                            .any(|&prior| distance(point, prior) <= self.pitch)
                    })
            })
            .min_by(|a, b| {
                distance(a.seed, component.seed)
                    .total_cmp(&distance(b.seed, component.seed))
                    .then_with(|| fine.frame.key(a.seed).cmp(&fine.frame.key(b.seed)))
            })?;
        Some((fine, resolved))
    }

    fn in_window(
        planner: &Planner<'_>,
        pitch: f64,
        centre: Point,
        axes: [Point; 2],
        extents: [f64; 2],
    ) -> Option<Self> {
        let [half_w, half_h] =
            extents.map(|extent| ((extent / pitch).ceil() as usize).saturating_add(1));
        let width = half_w.checked_mul(2)?.checked_add(1)?;
        let height = half_h.checked_mul(2)?.checked_add(1)?;
        let size = width.checked_mul(height)?;
        if size > CELL_LIMIT {
            return None;
        }
        let points: Vec<_> = (0..size)
            .map(|i| {
                let x = (i % width) as f64 - half_w as f64;
                let y = (i / width) as f64 - half_h as f64;
                add(
                    centre,
                    scale(add(scale(axes[0], x), scale(axes[1], y)), pitch),
                )
            })
            .collect();
        let mut neighbors: Vec<[Option<usize>; 4]> = (0..size)
            .map(|i| {
                let x = i % width;
                [
                    (x > 0).then(|| i - 1),
                    (x + 1 < width).then(|| i + 1),
                    (i >= width).then(|| i - width),
                    (i + width < size).then(|| i + width),
                ]
            })
            .collect();
        let cells: Vec<_> = points
            .iter()
            .map(|&point| {
                if !planner.field.legal(point, point) {
                    Cell::Wall
                } else if planner.material.clear_capsule(point, point, planner.radius) {
                    Cell::Clear
                } else {
                    Cell::Active
                }
            })
            .collect();
        let enclosed = cells
            .iter()
            .zip(&points)
            .all(|(cell, &point)| *cell == Cell::Wall || planner.field.enclosed_at(point));
        let mut wall_faces = vec![[None; 4]; size];
        let fraction_floor = planner.material.pitch / pitch;
        for (i, row) in neighbors.iter_mut().enumerate() {
            if cells[i] == Cell::Wall {
                continue;
            }
            for (neighbor, wall_face) in row.iter_mut().zip(&mut wall_faces[i]) {
                let Some(j) = *neighbor else { continue };
                if !planner.field.legal(points[i], points[j]) {
                    let fraction = interface_fraction(|t| {
                        planner
                            .field
                            .legal(points[i], lerp(points[i], points[j], t))
                    });
                    *wall_face = Some((j, fraction.max(fraction_floor)));
                    *neighbor = None;
                }
            }
        }
        let mut grid = Self {
            frame: Frame::canonical(&planner.level.section, centre, axes, planner.radius),
            enclosed,
            points,
            width,
            height,
            pitch,
            neighbors,
            cells,
            visits: vec![0; size],
            values: vec![0.0; size],
            clear_faces: vec![[None; 4]; size],
            wall_faces,
            physical_walls: Vec::new(),
            wall_distances: Vec::new(),
        };
        grid.update_faces(planner, &[]);
        Some(grid)
    }

    pub(super) fn components(&self) -> Vec<Component> {
        let mut seen = vec![false; self.cells.len()];
        let mut components = Vec::new();
        for (i, cell) in self.cells.iter().enumerate() {
            if seen[i] || *cell != Cell::Active {
                continue;
            }
            seen[i] = true;
            let mut touches_clear = false;
            let mut queue = VecDeque::from([i]);
            let mut indices = Vec::new();
            let mut points = Vec::new();
            let mut sum = [0.0; 2];
            while let Some(j) = queue.pop_front() {
                indices.push(j);
                let p = self.points[j];
                points.push(p);
                sum = add(sum, p);
                for k in self.neighbors[j].into_iter().flatten() {
                    if self.cells[k] == Cell::Clear {
                        touches_clear = true;
                    } else if self.cells[k] == Cell::Active && !seen[k] {
                        seen[k] = true;
                        queue.push_back(k);
                    }
                }
            }
            let seed = scale(sum, (points.len() as f64).recip());
            components.push(Component {
                points,
                indices,
                seed,
                touches_clear,
            });
        }
        components
    }

    pub(super) fn centre_graph(&self) -> (&[Point], &[[Option<usize>; 4]]) {
        (&self.points, &self.neighbors)
    }

    pub(super) fn visit(&mut self, component: &Component) -> usize {
        // Each surviving cell keeps its work count if its component splits.
        for &i in &component.indices {
            self.visits[i] += 1;
        }
        self.visits[component.indices[0]]
    }

    pub(super) fn reset_visits(&mut self, component: &Component) {
        for &i in &component.indices {
            self.visits[i] = 0;
        }
    }

    pub(super) fn reachable_stock_cells(
        &self,
        component: &Component,
        material: &Material,
    ) -> usize {
        let origin = self.points[0];
        let axes = [
            unit(sub(self.points[1], origin)),
            unit(sub(self.points[self.width], origin)),
        ];
        let mut members = vec![false; self.cells.len()];
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for (&i, &p) in component.indices.iter().zip(&component.points) {
            members[i] = true;
            for axis in 0..2 {
                lo[axis] = lo[axis].min(p[axis]);
                hi[axis] = hi[axis].max(p[axis]);
            }
        }
        let padding = [material.radius; 2];
        let reach = material.radius / self.pitch;
        material
            .residue_in_box(sub(lo, padding), add(hi, padding))
            .filter(|&p| {
                let offset = sub(p, origin);
                let [x, y] = axes.map(|axis| dot(offset, axis) / self.pitch);
                let bottom = (y - reach).ceil().max(0.0) as usize;
                let top = ((y + reach).floor() as usize).min(self.height - 1);
                (bottom..=top).any(|row| {
                    let dy = row as f64 - y;
                    let dx = (reach * reach - dy * dy).max(0.0).sqrt();
                    let left = (x - dx).ceil().max(0.0) as usize;
                    let right = ((x + dx).floor() as usize).min(self.width - 1);
                    left <= right
                        && members[row * self.width + left..=row * self.width + right]
                            .contains(&true)
                })
            })
            .count()
    }

    pub(super) fn retire(&mut self, component: &Component) {
        for &i in &component.indices {
            self.cells[i] = Cell::Retired;
        }
    }

    pub(super) fn residue_sites(&self, material: &Material) -> Vec<Point> {
        self.cells
            .iter()
            .zip(&self.points)
            .filter_map(|(&cell, &point)| {
                (matches!(cell, Cell::Active | Cell::Retired)
                    && !material.clear_capsule(point, point, material.radius))
                .then_some(point)
            })
            .collect()
    }

    pub(super) fn update(&mut self, planner: &Planner<'_>, chain: &[Point]) {
        // A centre at distance greater than 2R from the new sweep
        // cannot have lost any stock from its cutter disc.
        for (i, cell) in self.cells.iter_mut().enumerate() {
            if *cell == Cell::Active
                && chain.windows(2).any(|chord| {
                    super::super::geometry::segment_distance(self.points[i], chord[0], chord[1])
                        <= 2.0 * planner.radius + planner.material.pitch
                })
                && planner
                    .material
                    .clear_capsule(self.points[i], self.points[i], planner.radius)
            {
                *cell = Cell::Clear;
                self.values[i] = 0.0;
            }
        }
        self.update_faces(planner, chain);
    }

    fn update_faces(&mut self, planner: &Planner<'_>, chain: &[Point]) {
        for (i, faces) in self.clear_faces.iter_mut().enumerate() {
            if self.cells[i] != Cell::Active {
                continue;
            }
            let a = self.points[i];
            if !chain.is_empty()
                && !chain.windows(2).any(|chord| {
                    super::super::geometry::segment_distance(a, chord[0], chord[1])
                        <= 2.0 * planner.radius + 2.0 * self.pitch
                })
            {
                continue;
            }
            for (face, neighbor) in faces.iter_mut().zip(self.neighbors[i]) {
                let Some(j) = neighbor.filter(|&j| self.cells[j] == Cell::Clear) else {
                    continue;
                };
                let fraction = interface_fraction(|t| {
                    let p = lerp(a, self.points[j], t);
                    !planner.material.clear_capsule(p, p, planner.radius)
                });
                *face = Some(fraction.max(planner.material.pitch / self.pitch));
            }
        }
    }

    pub(super) fn set_walls(&mut self, planner: &Planner<'_>, walls: &WallDistance) {
        let band = crate::tolerance::band(&planner.level.section, planner.radius);
        self.physical_walls = self
            .wall_faces
            .iter()
            .enumerate()
            .map(|(i, row)| {
                row.map(|face| {
                    let (j, _) = face?;
                    // Use the measured contact before the stencil's floor.
                    let fraction = interface_fraction(|t| {
                        planner
                            .field
                            .legal(self.points[i], lerp(self.points[i], self.points[j], t))
                    });
                    let contact = lerp(self.points[i], self.points[j], fraction);
                    (walls.nearest(contact).1 <= band + self.pitch / 64.0).then_some(contact)
                })
            })
            .collect();
        self.wall_distances = self.points.iter().map(|&p| walls.nearest(p).1).collect();
    }

    pub(super) fn wall_contacts<'a>(
        &'a self,
        component: &'a Component,
    ) -> impl Iterator<Item = (Point, Point)> + 'a {
        component.indices.iter().flat_map(move |&i| {
            self.physical_walls
                .get(i)
                .into_iter()
                .flatten()
                .flatten()
                .map(move |&contact| (contact, self.points[i]))
        })
    }

    pub(super) fn wall_levels(
        &self,
        component: &Component,
        walls: &WallDistance,
        faces: &[(Point, Point)],
        radius: f64,
    ) -> (Vec<f64>, f64) {
        // Anchor zero on the outside of this live band. Recomputing this
        // origin as the bank advances changes the label, not the iso-curves.
        let outer = component
            .indices
            .iter()
            .map(|&i| self.wall_distances[i])
            .chain(faces.iter().map(|&(bank, _)| walls.nearest(bank).1))
            .fold(0.0, f64::max);
        let values = self
            .wall_distances
            .iter()
            .map(|&gap| (outer - gap) / radius)
            .collect();
        (values, outer / radius)
    }

    pub(super) fn solve(&mut self, component: &Component) -> bool {
        let ids = &component.indices;
        let mut local = vec![None; self.cells.len()];
        for (row, &i) in ids.iter().enumerate() {
            local[i] = Some(row);
        }
        // Shorten the stencil arms to the actual Dirichlet faces. Interior
        // edges keep unit conductance in both directions for CG symmetry.
        let rows: Vec<_> = ids
            .iter()
            .map(|&i| {
                let interior = self.neighbors[i].map(|j| j.and_then(|k| local[k]));
                let wall_weight: f64 = self.wall_faces[i]
                    .iter()
                    .flatten()
                    .map(|(_, d)| d.recip())
                    .sum();
                let clear_weight: f64 = self.clear_faces[i]
                    .iter()
                    .flatten()
                    .map(|d| d.recip())
                    .sum();
                (
                    interior.iter().flatten().count() as f64 + wall_weight + clear_weight,
                    interior,
                    WALL_VALUE * wall_weight,
                )
            })
            .collect();
        let apply = |input: &[f64], output: &mut [f64]| {
            for ((row, out), &value) in rows.iter().zip(output).zip(input) {
                *out = row.0 * value - row.1.iter().flatten().map(|&j| input[j]).sum::<f64>();
            }
        };
        let inner = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let mut values: Vec<_> = ids.iter().map(|&i| self.values[i]).collect();
        let mut product = vec![0.0; ids.len()];
        apply(&values, &mut product);
        // The source is in inverse length squared. Normalize by the square
        // of the component radius so scale twins get the same field values.
        let extent = component
            .points
            .iter()
            .map(|&p| distance(p, component.seed))
            .fold(self.pitch, f64::max);
        let source = SOURCE_STRENGTH * (self.pitch / extent).powi(2);
        let mut residual: Vec<_> = rows
            .iter()
            .zip(&product)
            .map(|(row, ax)| source + row.2 - ax)
            .collect();
        let mut direction = residual.clone();
        let mut squared = inner(&residual, &residual);
        let tolerance = ids.len() as f64 * (source * RESIDUAL_RATIO).powi(2);
        for _ in 0..=ITERATION_LIMIT {
            if squared <= tolerance {
                for (&index, value) in ids.iter().zip(values) {
                    self.values[index] = value.max(0.0);
                }
                return true;
            }
            apply(&direction, &mut product);
            let denominator = inner(&direction, &product);
            if !denominator.is_finite() || denominator <= 0.0 {
                break;
            }
            let alpha = squared / denominator;
            for i in 0..ids.len() {
                values[i] += alpha * direction[i];
                residual[i] -= alpha * product[i];
            }
            let next = inner(&residual, &residual);
            let beta = next / squared;
            for (d, &r) in direction.iter_mut().zip(&residual) {
                *d = r + beta * *d;
            }
            squared = next;
        }
        false
    }

    pub(super) fn pitch(&self) -> f64 {
        self.pitch
    }

    pub(super) fn span(&self) -> f64 {
        (self.width as f64).hypot(self.height as f64) * self.pitch
    }

    pub(super) fn cleared_faces(&self, component: &Component) -> Vec<(Point, Point)> {
        let mut faces = Vec::new();
        for &i in component.indices() {
            let active = self.points[i];
            for (neighbor, fraction) in self.neighbors[i].into_iter().zip(self.clear_faces[i]) {
                if let (Some(j), Some(fraction)) = (neighbor, fraction) {
                    faces.push((lerp(active, self.points[j], fraction), active));
                }
            }
        }
        faces
    }

    pub(super) fn level_field(&self, values: &[f64]) -> impl Fn(Point) -> Option<(f64, Point)> {
        let origin = self.points[0];
        let x = unit(sub(self.points[1], origin));
        let y = unit(sub(self.points[self.width], origin));
        move |point| {
            let relative = sub(point, origin);
            let u = dot(relative, x) / self.pitch;
            let v = dot(relative, y) / self.pitch;
            if !(0.0..(self.width - 1) as f64).contains(&u)
                || !(0.0..(self.height - 1) as f64).contains(&v)
            {
                return None;
            }
            let i = v.floor() as usize * self.width + u.floor() as usize;
            let [u, v] = [u.fract(), v.fract()];
            let [a, b, c, d] = [i, i + 1, i + self.width, i + self.width + 1].map(|j| values[j]);
            let value = (a * (1.0 - u) + b * u) * (1.0 - v) + (c * (1.0 - u) + d * u) * v;
            let du = (b - a) * (1.0 - v) + (d - c) * v;
            let dv = (c - a) * (1.0 - u) + (d - b) * u;
            Some((
                value,
                scale(add(scale(x, du), scale(y, dv)), self.pitch.recip()),
            ))
        }
    }

    /// Sample crossings on sparse lattice lines without assembling contours.
    /// A short component also uses its immediate edges between those lines.
    pub(super) fn probe_edges(
        &self,
        component: &Component,
        values: &[f64],
        spacing: f64,
    ) -> Vec<[(Point, f64); 2]> {
        let stride = (spacing / self.pitch).round().max(1.0) as usize;
        let mut active = vec![false; self.points.len()];
        for &i in component.indices() {
            active[i] = true;
        }
        let mut edges = Vec::new();
        for &i in component.indices() {
            let [x, y] = [i % self.width, i / self.width];
            for (side, neighbor) in self.neighbors[i].into_iter().enumerate() {
                let line = if side < 2 { y } else { x };
                if component.points.len() > 4 * stride && line % stride != 0 {
                    continue;
                }
                if let Some(j) = neighbor.or(self.wall_faces[i][side].map(|(j, _)| j))
                    && (i < j || !active[j])
                    && values[i] != values[j]
                {
                    edges.push([i, j].map(|k| (self.points[k], values[k])));
                }
            }
        }
        edges
    }

    pub(super) fn streamline(&self, component: &Component) -> impl Fn(Point) -> Point {
        let [x, y] = [
            unit(sub(self.points[1], self.points[0])),
            unit(sub(self.points[self.width], self.points[0])),
        ];
        let mut gradient = vec![[0.0; 2]; self.points.len()];
        let mut active = vec![false; self.points.len()];
        for &i in &component.indices {
            active[i] = true;
        }
        for &i in &component.indices {
            let slope = |side: usize| {
                if let Some(fraction) = self.clear_faces[i][side] {
                    Some(-self.values[i] / fraction)
                } else if let Some((_, fraction)) = self.wall_faces[i][side] {
                    Some((WALL_VALUE - self.values[i]) / fraction)
                } else {
                    self.neighbors[i][side]
                        .filter(|&j| active[j])
                        .map(|j| self.values[j] - self.values[i])
                }
            };
            let derivative = |negative, positive| match (slope(negative), slope(positive)) {
                (Some(a), Some(b)) => (b - a) * 0.5,
                (Some(a), None) => -a,
                (None, Some(b)) => b,
                (None, None) => 0.0,
            };
            gradient[i] = add(scale(x, derivative(0, 1)), scale(y, derivative(2, 3)));
        }
        move |p| {
            let relative = sub(p, self.points[0]);
            let u = dot(relative, x) / self.pitch;
            let v = dot(relative, y) / self.pitch;
            if u < 0.0 || v < 0.0 || u >= (self.width - 1) as f64 || v >= (self.height - 1) as f64 {
                return [0.0; 2];
            }
            let cell = v.floor() as usize * self.width + u.floor() as usize;
            let [u, v] = [u.fract(), v.fract()];
            lerp(
                lerp(gradient[cell], gradient[cell + 1], u),
                lerp(
                    gradient[cell + self.width],
                    gradient[cell + self.width + 1],
                    u,
                ),
                v,
            )
        }
    }

    pub(super) fn levels(&self, component: &Component, step: f64) -> (f64, f64) {
        let mut gradient = f64::INFINITY;
        let mut peak = 0.0_f64;
        for &i in &component.indices {
            peak = peak.max(self.values[i]);
            if self.enclosed && self.clear_faces[i].iter().any(Option::is_some) {
                let slope = |side: usize| {
                    if let Some(fraction) = self.clear_faces[i][side] {
                        Some(-self.values[i] / fraction)
                    } else if let Some((_, fraction)) = self.wall_faces[i][side] {
                        Some((WALL_VALUE - self.values[i]) / fraction)
                    } else {
                        self.neighbors[i][side].map(|j| self.values[j] - self.values[i])
                    }
                };
                let derivative = |negative, positive| match (slope(negative), slope(positive)) {
                    (Some(a), Some(b)) => (b - a) * 0.5,
                    (Some(a), None) => -a,
                    (None, Some(b)) => b,
                    (None, None) => 0.0,
                };
                let magnitude = derivative(0, 1).hypot(derivative(2, 3)) / self.pitch;
                gradient = gradient.min(magnitude);
                continue;
            }
            for fraction in self.clear_faces[i].into_iter().flatten() {
                let edge_gradient = self.values[i] / (self.pitch * fraction);
                gradient = gradient.min(edge_gradient);
            }
        }
        ((gradient * step).min(peak * 0.9), peak)
    }

    pub(super) fn trace(&self, component: &Component, iso: f64) -> Vec<Contour> {
        let values = self.trace_values(component);
        // At a bilinear saddle, classify the stationary value with the
        // high region. An isovalue just below the tie joins the high pair
        // whichever diagonal it occupies in the lattice.
        let trace_level = iso * (1.0 - 16.0 * f64::EPSILON);
        marching_squares(self.width, self.height, &values, trace_level, |x, y| {
            self.points[y * self.width + x]
        })
    }

    pub(super) fn trace_values(&self, component: &Component) -> Vec<f64> {
        let mut values = vec![0.0; self.values.len()];
        let mut count = vec![0_u8; values.len()];
        let mut wall_values = vec![0.0_f64; values.len()];
        for &i in &component.indices {
            values[i] = self.values[i];
            for (j, fraction) in self.neighbors[i].iter().zip(self.clear_faces[i]) {
                if let (Some(j), Some(fraction)) = (*j, fraction) {
                    values[j] += self.values[i] * (1.0 - fraction.recip());
                    count[j] += 1;
                }
            }
            for &(j, fraction) in self.wall_faces[i].iter().flatten() {
                if self.cells[j] == Cell::Wall {
                    // Extend through the sampled wall along the same arm
                    // used by the solve. A wall next to cleared centres alone
                    // has no high-value extension from this component.
                    let ghost = self.values[i] + (WALL_VALUE - self.values[i]) / fraction;
                    wall_values[j] = wall_values[j].max(ghost);
                }
            }
        }
        for (value, count) in values.iter_mut().zip(count) {
            if count > 0 {
                *value /= f64::from(count);
            }
        }
        for (value, ghost) in values.iter_mut().zip(wall_values) {
            *value += ghost;
        }
        if self.enclosed {
            // The illegal side of an enclosing wall stays on the high side
            // even between raster samples that do not share a stencil arm.
            for (value, cell) in values.iter_mut().zip(&self.cells) {
                if *cell == Cell::Wall {
                    *value = value.max(WALL_VALUE);
                }
            }
        }
        values
    }
}

fn interface_fraction(inside: impl Fn(f64) -> bool) -> f64 {
    let (mut lower, mut upper) = (0.0, 1.0);
    for _ in 0..6 {
        let middle = (lower + upper) * 0.5;
        if inside(middle) {
            lower = middle;
        } else {
            upper = middle;
        }
    }
    (lower + upper) * 0.5
}
