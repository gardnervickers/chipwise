//! Oblique remounts of swept stock. A dexel is a piecewise-constant
//! column over its transverse grid cell. Intersect the new ray with the
//! live portions of those columns, using the old grid whose direction
//! is closest to the ray. This keeps thin axial intervals intact.

use super::{Interval, Point, Range, Ray, StockTransfer, UNCUT, add, axes, dot, scale};

impl StockTransfer<'_> {
    pub(super) fn oblique_ray(&self, direction: usize, origin: Point) -> Ray {
        let grid = self.previous.grid;
        let start: Point = std::array::from_fn(|i| {
            self.shift[i] + dot(origin, std::array::from_fn(|j| self.transform[4 * i + j]))
        });
        let delta: Point = std::array::from_fn(|i| self.transform[4 * i + direction]);
        let axis = (0..3)
            .max_by(|&a, &b| delta[a].abs().total_cmp(&delta[b].abs()))
            .expect("three axes");
        let (u, v) = axes(axis);
        // Parameter t is the new ray's coordinate. Clip to the old box
        // before cell lookup, which otherwise clamps an outside ray.
        let at = |i: usize, x: f64| (x - start[i]) / delta[i];
        let mut t = f64::NEG_INFINITY;
        let mut end = f64::INFINITY;
        for i in 0..3 {
            if delta[i].abs() < 1e-12 {
                if start[i] < grid.min[i] || start[i] > grid.max[i] {
                    return Ray::default();
                }
            } else {
                let (a, b) = (at(i, grid.min[i]), at(i, grid.max[i]));
                t = t.max(a.min(b));
                end = end.min(a.max(b));
            }
        }
        let mut runs: Vec<Interval> = Vec::new();
        if t >= end {
            return Ray::default();
        }
        let mut cell = grid.coord_index(add(start, scale(delta, t)));
        let edge = |i: usize, index: usize| {
            if delta[i].abs() < 1e-12 {
                return f64::INFINITY;
            }
            let boundary = index + usize::from(delta[i] > 0.);
            at(i, grid.min[i] + grid.pitch[i] * boundary as f64)
        };
        loop {
            let next = if edge(u, cell[u]) <= edge(v, cell[v]) {
                u
            } else {
                v
            };
            let limit = end.min(edge(next, cell[next]));
            let ray = &self.previous.rays[axis][cell[u] + grid.dims[u] * cell[v]];
            let append = |runs: &mut Vec<Interval>, segment: Interval| {
                if segment.source != UNCUT {
                    return;
                }
                let (a, b) = (at(axis, segment.range.low), at(axis, segment.range.high));
                let low = t.max(a.min(b));
                let high = limit.min(a.max(b));
                if low < high {
                    if let Some(last) = runs.last_mut()
                        && low <= last.range.high
                    {
                        last.range.high = last.range.high.max(high);
                    } else {
                        runs.push(Interval {
                            range: Range::new(low, high),
                            source: UNCUT,
                        });
                    }
                }
            };
            for i in 0..ray.intervals.len() {
                let index = if delta[axis] > 0. {
                    i
                } else {
                    ray.intervals.len() - 1 - i
                };
                append(
                    &mut runs,
                    ray.intervals.get(index).expect("indexed interval"),
                );
            }
            if limit >= end {
                break;
            }
            let step = if delta[next] > 0. { 1 } else { -1 };
            let Some(index) = cell[next]
                .checked_add_signed(step)
                .filter(|&i| i < grid.dims[next])
            else {
                break;
            };
            cell[next] = index;
            t = t.max(limit);
        }
        Ray::from_intervals(runs)
    }
}
