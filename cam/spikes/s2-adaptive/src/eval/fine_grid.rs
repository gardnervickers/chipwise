//! Independent material oracle. Each bit is the material state at one cell centre.
//! Polygon sections are rasterized by a scanline parity test. Sweeps remove every
//! sample within an affine transform of the capsule joining successive poses.
use crate::problem::{ChartProblem, Domain, Point};

#[derive(Clone, Debug)]
pub(super) struct Grid {
    origin: Point,
    spacing: Point,
    columns: usize,
    rows: usize,
    words_per_row: usize,
    periodic: bool,
    data: Vec<u64>,
}

impl Grid {
    pub(super) fn new(problem: &ChartProblem) -> Self {
        Self::at_resolution(problem, 128.)
    }

    pub(super) fn at_resolution(problem: &ChartProblem, cells_per_radius: f64) -> Self {
        let [low, high] = problem.bounds();
        let h = problem.tool_radius / cells_per_radius;
        let columns = ((high[0] - low[0]) / h).ceil() as usize + 2;
        let (y, rows, dy, periodic) = match problem.domain {
            Domain::Plane => (
                low[1] - h,
                ((high[1] - low[1]) / h).ceil() as usize + 2,
                h,
                false,
            ),
            Domain::Periodic { period } => {
                let rows = (period / h).ceil() as usize;
                (problem.chart_origin, rows, period / rows as f64, true)
            }
        };
        let words_per_row = columns.div_ceil(u64::BITS as usize);
        let mut grid = Self {
            origin: [low[0] - h, y],
            spacing: [h, dy],
            columns,
            rows,
            words_per_row,
            periodic,
            data: vec![0; words_per_row * rows],
        };
        grid.initialize(problem);
        grid
    }

    fn initialize(&mut self, problem: &ChartProblem) {
        let mut intersections = Vec::new();
        for polygon in &problem.initial_material.polygons {
            let (low, high) = polygon
                .outer
                .iter()
                .map(|p| p[1])
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), y| {
                    (a.min(y), b.max(y))
                });
            let (bottom, top) = self.row_range(low, high);
            for row in bottom..top {
                let y = self.row_y(row);
                intersections.clear();
                for boundary in std::iter::once(&polygon.outer).chain(&polygon.holes) {
                    for (a, b) in boundary.iter().zip(boundary.iter().cycle().skip(1)) {
                        if (a[1] > y) != (b[1] > y) {
                            let s = (y - a[1]) / (b[1] - a[1]);
                            intersections.push(a[0] + (b[0] - a[0]) * s);
                        }
                    }
                }
                intersections.sort_unstable_by(f64::total_cmp);
                for pair in intersections.chunks_exact(2) {
                    let (left, right) = self.column_range(pair[0], pair[1]);
                    let row = self.physical_row(row).expect("row reached from row_range");
                    self.update(row, left, right, true, false);
                }
            }
        }
        for &[left, right] in &problem.initial_material.bands {
            let (left, right) = self.column_range(left, right);
            for row in 0..self.rows {
                self.update(row, left, right, true, false);
            }
        }
    }

    fn physical_row(&self, row: isize) -> Option<usize> {
        if self.periodic {
            Some(row.rem_euclid(self.rows as isize) as usize)
        } else {
            (row >= 0 && row < self.rows as isize).then_some(row as usize)
        }
    }

    fn row_range(&self, low: f64, high: f64) -> (isize, isize) {
        let first = ((low - self.origin[1]) / self.spacing[1] - 0.5).ceil() as isize;
        let end = ((high - self.origin[1]) / self.spacing[1] + 0.5).floor() as isize;
        if self.periodic {
            (first, end)
        } else {
            (first.max(0), end.min(self.rows as isize))
        }
    }

    fn column_range(&self, low: f64, high: f64) -> (usize, usize) {
        let first = ((low - self.origin[0]) / self.spacing[0] - 0.5).ceil() as isize;
        let end = ((high - self.origin[0]) / self.spacing[0] + 0.5).floor() as isize;
        (
            first.max(0) as usize,
            end.clamp(0, self.columns as isize) as usize,
        )
    }

    fn row_y(&self, row: isize) -> f64 {
        self.origin[1] + (row as f64 + 0.5) * self.spacing[1]
    }

    pub(super) fn occupied(&self, [x, y]: Point) -> bool {
        let col = ((x - self.origin[0]) / self.spacing[0]).floor() as isize;
        if col < 0 || col >= self.columns as isize {
            return false;
        }
        let row = ((y - self.origin[1]) / self.spacing[1]).floor() as isize;
        let Some(row) = self.physical_row(row) else {
            return false;
        };
        let col = col as usize;
        self.data[row * self.words_per_row + col / 64] & (1 << (col % 64)) != 0
    }

    fn update(&mut self, row: usize, left: usize, right: usize, fill: bool, count: bool) -> usize {
        if left >= right {
            return 0;
        }
        let r = row * self.words_per_row;
        let start = left / 64;
        let end = (right - 1) / 64;
        let lower = u64::MAX << (left % 64);
        let upper = u64::MAX >> ((64 - right % 64) % 64);
        let mut removed = 0;
        for idx in start..=end {
            let mut mask = u64::MAX;
            if idx == start {
                mask &= lower;
            }
            if idx == end {
                mask &= upper;
            }
            let value = &mut self.data[r + idx];
            if fill {
                *value |= mask;
            } else {
                if count {
                    removed += (*value & mask).count_ones() as usize;
                }
                *value &= !mask;
            }
        }
        removed
    }

    pub(super) fn cell_area(&self) -> f64 {
        self.spacing[0] * self.spacing[1]
    }

    pub(super) fn occupied_cells(&self) -> usize {
        self.data
            .iter()
            .map(|word| word.count_ones() as usize)
            .sum()
    }

    /// Build the discrete centre erosion and dilate it by the replay footprint.
    /// The mask stores reachability of each chart cell independently of what
    /// moves the planner chose and of the order in which stock was removed.
    pub(super) fn reachable(&self, problem: &ChartProblem, footprint_scale: Point) -> Grid {
        let mut nearest_x = vec![f64::INFINITY; self.rows * self.columns];
        let weight_x = (footprint_scale[0] * self.spacing[0]).powi(2);
        let weight_y = (footprint_scale[1] * self.spacing[1]).powi(2);
        let threshold = problem.tool_radius - super::CLEARANCE_TOL_MM;
        let cutoff = problem.tool_radius.powi(2);
        let x_margin_step = self.spacing[0] * problem.scale(self.origin)[0].max(1.0);
        let fixed_scale = !matches!(problem.metric, Some(crate::problem::Metric::Local(_)));
        for (row, costs) in nearest_x.chunks_exact_mut(self.columns).enumerate() {
            let y = self.row_y(row as isize);
            let mut col = 0;
            let mut last_inside_end = 0;
            while col < self.columns {
                let x = self.origin[0] + (col as f64 + 0.5) * self.spacing[0];
                let margin = problem.clearance([x, y]) - threshold;
                // The distance to the region boundary is 1-Lipschitz. Snap
                // down to a strictly covered number of cells and then ask
                // geometry again. Local varying metrics use each sample.
                let span = if fixed_scale {
                    (margin.abs() / x_margin_step).ceil() as usize
                } else {
                    1
                };
                let end = col.saturating_add(span.max(1)).min(self.columns);
                if margin >= 0.0 {
                    costs[col..end].fill(0.0);
                    last_inside_end = end;
                } else if last_inside_end > 0 {
                    for (offset, cost) in costs[col..end].iter_mut().enumerate() {
                        let distance = (col + offset + 1 - last_inside_end) as f64;
                        *cost = weight_x * distance * distance;
                    }
                }
                col = end;
            }
            let mut right_inside = None;
            for (col, cost) in costs.iter_mut().enumerate().rev() {
                if *cost == 0.0 {
                    right_inside = Some(col);
                } else if let Some(right) = right_inside {
                    let distance = (right - col) as f64;
                    *cost = cost.min(weight_x * distance * distance);
                }
            }
        }

        let mut reachable = self.clone();
        reachable.data.fill(0);
        let copies = if self.periodic { 3 } else { 1 };
        let row_shift = if self.periodic { self.rows } else { 0 };
        let mut sites = Vec::with_capacity(self.rows * copies);
        let mut cuts = Vec::with_capacity(self.rows * copies);
        for col in 0..self.columns {
            sites.clear();
            cuts.clear();
            // Only sites in the adjacent revolutions can improve the result
            // on this revolution. No planner lattice or search is reused.
            let cost = |row: usize| nearest_x[(row % self.rows) * self.columns + col];
            for row in 0..self.rows * copies {
                let current = cost(row);
                if current > cutoff {
                    continue;
                }
                let boundary = loop {
                    let Some(&previous) = sites.last() else {
                        break f64::NEG_INFINITY;
                    };
                    let difference = (row - previous) as f64;
                    let middle = (row + previous) as f64 * 0.5;
                    let boundary =
                        middle + (current - cost(previous)) / (2.0 * weight_y * difference);
                    if boundary > *cuts.last().unwrap() {
                        break boundary;
                    }
                    sites.pop();
                    cuts.pop();
                };
                sites.push(row);
                cuts.push(boundary);
            }
            if sites.is_empty() {
                continue;
            }
            let mut index = 0;
            for row in 0..self.rows {
                let query = (row + row_shift) as f64;
                while cuts.get(index + 1).is_some_and(|cut| *cut < query) {
                    index += 1;
                }
                let closest = sites[index];
                let jump = query - closest as f64;
                if cost(closest) + weight_y * jump * jump <= cutoff + 1e-10 {
                    reachable.data[row * self.words_per_row + col / 64] |= 1 << (col % 64);
                }
            }
        }
        reachable
    }

    pub(super) fn intersect_count(&self, mask: &Self) -> usize {
        self.data
            .iter()
            .zip(&mask.data)
            .map(|(a, b)| (a & b).count_ones() as usize)
            .sum()
    }

    pub(super) fn split(&self, mask: &Self) -> [Self; 2] {
        let mut parts = [self.clone(), self.clone()];
        for (yes, &mask) in parts[0].data.iter_mut().zip(&mask.data) {
            *yes &= mask;
        }
        for (no, &mask) in parts[1].data.iter_mut().zip(&mask.data) {
            *no &= !mask;
        }
        parts
    }

    #[cfg(test)]
    pub(super) fn assert_reachable_matches_brute_force(problem: &ChartProblem, scale: Point) {
        let grid = Self::at_resolution(problem, 5.0);
        let reachable = grid.reachable(problem, scale);
        let points = (0..grid.rows).flat_map(|row| {
            let grid = &grid;
            (0..grid.columns).map(move |col| {
                let x = grid.origin[0] + (col as f64 + 0.5) * grid.spacing[0];
                [x, grid.row_y(row as isize)]
            })
        });
        let allowed: Vec<_> = points.clone().filter(|&q| problem.allowed(q)).collect();
        for q in points {
            let expected = allowed.iter().any(|&p| {
                let [dx, dy] = problem.domain.delta(q, p);
                (dx * scale[0]).hypot(dy * scale[1]) <= problem.tool_radius + 1e-10
            });
            assert_eq!(reachable.occupied(q), expected, "at {q:?}");
        }
    }

    /// Exact cross-section of the scaled capsule at each scanline. The extreme
    /// x values come from endpoint discs or the two straight sides.
    pub(super) fn sweep(
        &mut self,
        a: Point,
        b: Point,
        radius: f64,
        scale: Point,
        count: bool,
    ) -> usize {
        // Replay an exact reverse retrace with the same floating point
        // arithmetic as the original sweep, including scanline ties.
        let (a, b) = if a > b { (b, a) } else { (a, b) };
        let [sx, sy] = scale;
        let [dx, dy] = [(b[0] - a[0]) * sx, (b[1] - a[1]) * sy];
        let length = dx.hypot(dy);
        let height = radius / sy;
        let (bottom, top) = self.row_range(a[1].min(b[1]) - height, a[1].max(b[1]) + height);
        let (bound_left, bound_right) =
            self.column_range(a[0].min(b[0]) - radius / sx, a[0].max(b[0]) + radius / sx);
        if bound_left >= bound_right {
            return 0;
        }
        let word_start = bound_left / 64;
        let word_end = bound_right.div_ceil(64);
        let extent_at = |center: f64, offset: f64| {
            let squared = radius * radius - offset * offset;
            squared.max(0.0).sqrt().mul_add(1.0, center)
        };
        let extrema = if dy.abs() > 1e-10 {
            let normal_y = radius * (dx / length) * dy.signum();
            Some((normal_y, 1.0 / dy))
        } else {
            None
        };
        let mut removed = 0;
        for k in bottom..top {
            let row = self.physical_row(k).expect("row reached from row_range");
            let word_base = row * self.words_per_row;
            if self.data[word_base + word_start..word_base + word_end]
                .iter()
                .all(|&bits| bits == 0)
            {
                continue;
            }
            let row_y = (self.row_y(k) - a[1]) * sy;
            let (left, right) = if let Some((normal_y, inv_dy)) = extrema {
                let t_left = ((row_y - normal_y) * inv_dy).clamp(0.0, 1.0);
                let t_right = ((row_y + normal_y) * inv_dy).clamp(0.0, 1.0);
                let y_left = row_y - dy * t_left;
                let y_right = row_y - dy * t_right;
                if y_left.abs() > radius || y_right.abs() > radius {
                    continue;
                }
                (
                    -extent_at(-dx * t_left, y_left),
                    extent_at(dx * t_right, y_right),
                )
            } else {
                if row_y.abs() > radius {
                    continue;
                }
                (
                    -extent_at(-dx.min(0.0), row_y),
                    extent_at(dx.max(0.0), row_y),
                )
            };
            let (left, right) = self.column_range(a[0] + left / sx, a[0] + right / sx);
            removed += self.update(row, left, right, false, count);
        }
        removed
    }

    /// Count four-neighbour components by merging overlapping x runs between
    /// adjacent rows, including the last/first adjacency of a cylinder.
    pub(super) fn residual(&self) -> (usize, usize) {
        type Run = (usize, usize, usize);
        fn merge(a: &[Run], b: &[Run], roots: &mut Roots, count: &mut usize) {
            let (mut i, mut j) = (0, 0);
            while i < a.len() && j < b.len() {
                let (l1, r1, id1) = a[i];
                let (l2, r2, id2) = b[j];
                if l2 < r1 && l1 < r2 && roots.union(id1, id2) {
                    *count -= 1;
                }
                if r1 < r2 {
                    i += 1;
                } else {
                    j += 1;
                }
            }
        }
        let mut first = Vec::new();
        let mut previous = Vec::new();
        let mut current = Vec::new();
        let mut roots = Roots(Vec::new());
        let (mut area, mut count) = (0, 0);
        for (index, row) in self.data.chunks_exact(self.words_per_row).enumerate() {
            current.clear();
            let mut left = 0;
            while let Some(start) = next_bit(row, left, true) {
                let end = next_bit(row, start, false).unwrap_or(self.columns);
                area += end - start;
                current.push((start, end, roots.0.len()));
                roots.0.push(roots.0.len());
                count += 1;
                left = end;
            }
            if index == 0 && self.periodic {
                first.clone_from(&current);
            }
            merge(&previous, &current, &mut roots, &mut count);
            std::mem::swap(&mut previous, &mut current);
        }
        if self.periodic {
            merge(&previous, &first, &mut roots, &mut count);
        }
        (area, count)
    }
}

fn next_bit(row: &[u64], from: usize, set: bool) -> Option<usize> {
    let offset = from / 64;
    let invert = if set { 0 } else { u64::MAX };
    for (index, word) in row.iter().copied().enumerate().skip(offset) {
        let usable = if index == offset {
            u64::MAX << (from % 64)
        } else {
            u64::MAX
        };
        let bits = (word ^ invert) & usable;
        if bits != 0 {
            return Some(index * 64 + bits.trailing_zeros() as usize);
        }
    }
    None
}

struct Roots(Vec<usize>);
impl Roots {
    fn find(&mut self, mut node: usize) -> usize {
        while self.0[node] != node {
            self.0[node] = self.0[self.0[node]];
            node = self.0[node];
        }
        node
    }

    fn union(&mut self, a: usize, b: usize) -> bool {
        let a = self.find(a);
        let b = self.find(b);
        self.0[b] = a;
        a != b
    }
}
