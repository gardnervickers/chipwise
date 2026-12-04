//! Native ray certificates for local stock clearance.

use super::{Grid, PlanningStock, Point, Range, axes};

const MAX_QUERY_RAYS: usize = 16_384;

impl PlanningStock {
    /// Prove that a closed Cartesian cylinder contains no final stock. Any
    /// potentially occupied point needs an uncut vote. Test all native ray
    /// cells crossing the cylinder, including their full transverse width.
    /// A false result leaves clearance unresolved.
    pub fn excludes_axial_cylinder(&self, start: Point, end: Point, radius: f64) -> bool {
        if !start.into_iter().chain(end).all(f64::is_finite) || !radius.is_finite() || radius < 0.0
        {
            return false;
        }
        let Some(axis) = (0..3).find(|&axis| start[axis] != end[axis]) else {
            return false;
        };
        let (u, v) = axes(axis);
        if start[u] != end[u] || start[v] != end[v] {
            return false;
        }

        let sim = &self.stock;
        let grid = sim.grid;
        let pad = cylinder_roundoff(grid, start, end, radius);
        let radius = radius + pad;
        let radius_sq = radius * radius;
        let mut min = start.map(|coordinate| coordinate - radius);
        let mut max = start.map(|coordinate| coordinate + radius);
        min[axis] = start[axis].min(end[axis]) - pad;
        max[axis] = start[axis].max(end[axis]) + pad;
        if !radius_sq.is_finite() || !min.into_iter().chain(max).all(f64::is_finite) {
            return false;
        }
        if (0..3).any(|i| min[i] >= grid.max[i] || max[i] <= grid.min[i]) {
            return true;
        }

        let first = grid.coord_index(min);
        let last = grid.coord_index(max);
        for ray_axis in 0..3 {
            let (u, v) = axes(ray_axis);
            if (last[u] - first[u] + 1) * (last[v] - first[v] + 1) > MAX_QUERY_RAYS {
                return false;
            }
            let distance_sq = |i, cell| {
                if i == axis {
                    0.0
                } else {
                    cell_distance(grid, i, cell, start[i]).powi(2)
                }
            };
            for row in first[v]..=last[v] {
                let across = distance_sq(v, row);
                for column in first[u]..=last[u] {
                    let radial_space = radius_sq - (distance_sq(u, column) + across);
                    if radial_space < 0.0 {
                        continue;
                    }
                    let limits = if ray_axis == axis {
                        Range::new(min[axis], max[axis])
                    } else {
                        let width = radial_space.sqrt() + pad;
                        Range::new(start[ray_axis] - width, start[ray_axis] + width)
                    };
                    let ray = &sim.rays[ray_axis][column + grid.dims[u] * row];
                    if ray.has_material(limits) {
                        return false;
                    }
                }
            }
        }
        true
    }
}

fn cell_distance(grid: Grid, axis: usize, cell: usize, center: f64) -> f64 {
    let low = grid.min[axis] + grid.pitch[axis] * cell as f64;
    let high = if cell + 1 == grid.dims[axis] {
        grid.max[axis]
    } else {
        grid.min[axis] + grid.pitch[axis] * (cell + 1) as f64
    };
    (low - center).max(center - high).max(0.0)
}

pub(super) fn cylinder_roundoff(grid: Grid, start: Point, end: Point, radius: f64) -> f64 {
    let scale = [start, end, grid.min, grid.max]
        .into_iter()
        .flatten()
        .map(f64::abs)
        .fold(radius.max(1.0), f64::max);
    // Expand the original closed cylinder to account for rounded cell
    // coordinates and the open interval test on each ray.
    scale * (64.0 * f64::EPSILON)
}
