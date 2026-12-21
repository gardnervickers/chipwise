//! Native dexel and resampled section queries for stock consumers.

use std::collections::BTreeMap;

use chipwise_geom::array::{Point, add, cross, dot, norm, normalize, rotate, scale, sub};
use rayon::prelude::*;

use super::{MAX_VOXELS, SweptStock, UNCUT, axes};
use crate::sweep::Range;

/// Coordinates of the three native dexel grids. Transverse coordinates are
/// `min + (i + 0.5) * pitch` on the corresponding axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SamplingGrid {
    pub min: Point,
    pub max: Point,
    pub dims: [usize; 3],
    pub pitch: Point,
}

/// A raster over `origin + u*s + v*t`, with both fractions sampled at pixel
/// centres in [0, 1]. Pixels are laid out with u varying fastest.
#[derive(Clone, Copy, Debug)]
pub struct PlaneGrid {
    pub origin: Point,
    pub u: Point,
    pub v: Point,
    pub dims: [usize; 2],
}

/// A raster on a part-frame cylinder, with angle varying fastest.
#[derive(Clone, Copy, Debug)]
pub struct CylinderGrid {
    /// Point on the cylinder axis at axial coordinate zero.
    pub center: Point,
    pub axis: Point,
    /// Radial direction at angle zero, projected perpendicular to the axis.
    pub reference: Point,
    pub radius: f64,
    /// Angular range in radians, right-handed about the axis.
    pub angle: [f64; 2],
    /// Axial range in millimeters.
    pub axial: [f64; 2],
    pub dims: [usize; 2],
}

#[derive(Clone, Copy)]
struct Event {
    s: f64,
    stock: i32,
    removed: i32,
}

#[derive(Clone, Copy)]
enum RayQuery {
    Intervals,
    Top,
    Above { height: f64, end: f64 },
}

impl SweptStock {
    pub fn sampling_grid(&self) -> SamplingGrid {
        let grid = self.grid;
        SamplingGrid {
            min: grid.min,
            max: grid.max,
            dims: grid.dims,
            pitch: grid.pitch,
        }
    }

    /// Exact final intervals on a native dexel. Axis 0, 1, or 2 denotes
    /// X, Y, or Z. Its two indices refer to the next two axes in cyclic order.
    /// An empty result means no remaining stock. Invalid indices return None.
    pub fn dexel_intervals(
        &self,
        axis: usize,
        transverse: [usize; 2],
    ) -> Option<impl Iterator<Item = [f64; 2]> + '_> {
        if axis >= 3 {
            return None;
        }
        let (u, v) = axes(axis);
        let [a, b] = transverse;
        if a >= self.grid.dims[u] || b >= self.grid.dims[v] {
            return None;
        }
        Some(
            self.rays[axis][a + b * self.grid.dims[u]]
                .intervals
                .iter()
                .filter(|interval| interval.source == UNCUT)
                .map(|interval| [interval.range.low, interval.range.high]),
        )
    }

    /// Sample point occupancy on an arbitrary plane at `time` seconds.
    /// Use positive infinity to sample final stock.
    pub fn plane_section(&self, plane: PlaneGrid, time: f64) -> Result<Vec<bool>, String> {
        plane.normal()?;
        validate_time(time)?;
        Ok((0..raster_len(plane.dims)?)
            .into_par_iter()
            .map(|index| self.contains(plane.point(index), time))
            .collect())
    }

    /// Sample point occupancy on a cylindrical surface at `time` seconds.
    pub fn cylinder_section(&self, cylinder: CylinderGrid, time: f64) -> Result<Vec<bool>, String> {
        validate_time(time)?;
        let axis = normalize(cylinder.axis).ok_or("Invalid section cylinder axis")?;
        let reference = normalize(cylinder.reference)
            .map(|direction| sub(direction, scale(axis, dot(direction, axis))))
            .filter(|radial| norm(*radial) > 1e-12)
            .and_then(normalize)
            .ok_or("Invalid section cylinder radial reference")?;
        if !cylinder.center.into_iter().all(f64::is_finite)
            || !cylinder.radius.is_finite()
            || cylinder.radius <= 0.0
            || [cylinder.angle, cylinder.axial].into_iter().any(|limits| {
                !limits.into_iter().all(f64::is_finite)
                    || limits[0] >= limits[1]
                    || !(limits[1] - limits[0]).is_finite()
            })
        {
            return Err("Invalid section cylinder bounds".into());
        }
        Ok((0..raster_len(cylinder.dims)?)
            .into_par_iter()
            .map(|index| {
                let [u, v] = raster_fraction(cylinder.dims, index);
                let angle = cylinder.angle[0] + (cylinder.angle[1] - cylinder.angle[0]) * u;
                let height = cylinder.axial[0] + (cylinder.axial[1] - cylinder.axial[0]) * v;
                let radial = scale(rotate(reference, axis, angle), cylinder.radius);
                let point = add(add(cylinder.center, scale(axis, height)), radial);
                self.contains(point, time)
            })
            .collect())
    }

    /// Top of final stock along the right-hand normal of a plane. Heights are
    /// signed millimeters from each plane sample. Empty rays return None.
    pub fn heightfield(&self, plane: PlaneGrid) -> Result<Vec<Option<f64>>, String> {
        let direction = plane.normal()?;
        (0..raster_len(plane.dims)?)
            .into_par_iter()
            .map(|index| {
                self.ray_intervals(plane.point(index), direction)
                    .map(|intervals| intervals.last().map(|interval| interval[1]))
            })
            .collect()
    }

    /// Connected intervals along an oriented line in the final, reconstructed
    /// stock. Returned coordinates are signed millimeters from `origin` along
    /// the normalized `direction`. For an individual native dexel's exact
    /// intervals use [Self::dexel_intervals].
    pub fn ray_intervals(&self, origin: Point, direction: Point) -> Result<Vec<[f64; 2]>, String> {
        self.collect_ray_intervals(origin, direction, RayQuery::Intervals)
    }

    pub fn ray_top(&self, origin: Point, direction: Point) -> Result<Option<f64>, String> {
        self.collect_ray_intervals(origin, direction, RayQuery::Top)
            .map(|ranges| ranges.last().map(|range| range[1]))
    }

    /// Whether a material interval ends above the query plane. Visit
    /// cells from the plane out and stop at the first witness.
    pub(super) fn ray_above(
        &self,
        origin: Point,
        direction: Point,
        height: f64,
        end: f64,
    ) -> Result<bool, String> {
        self.collect_ray_intervals(origin, direction, RayQuery::Above { height, end })
            .map(|ranges| !ranges.is_empty())
    }

    fn collect_ray_intervals(
        &self,
        origin: Point,
        direction: Point,
        query: RayQuery,
    ) -> Result<Vec<[f64; 2]>, String> {
        let direction = normalize(direction).ok_or("Invalid stock query direction")?;
        if !origin.into_iter().all(f64::is_finite) {
            return Err("Invalid stock query origin".into());
        }
        let grid = self.grid;
        let mut domain = Range::new(f64::NEG_INFINITY, f64::INFINITY);
        for axis in 0..3 {
            if direction[axis] == 0.0 && origin[axis] >= grid.max[axis] {
                return Ok(Vec::new());
            }
            let bounds = Range::new(grid.min[axis], grid.max[axis]);
            let Some(clipped) = clip_axis(domain, bounds, origin[axis], direction[axis]) else {
                return Ok(Vec::new());
            };
            domain = clipped;
        }
        if !domain.low.is_finite() || !domain.high.is_finite() {
            return Err("Stock query interval is outside the finite coordinate range".into());
        }

        // Between adjacent transverse grid boundaries, the three dexel IDs
        // are fixed. Each dexel's material and removal ranges then intersect
        // the line as ordinary intervals in one dimension.
        let mut events = Vec::new();
        let mut result = Vec::new();
        let threshold = match query {
            RayQuery::Above { height, .. } => height,
            _ => f64::NEG_INFINITY,
        };
        let mut visit = |limits: Range| {
            let index = grid.coord_index(add(
                origin,
                scale(direction, limits.low.midpoint(limits.high)),
            ));
            events.clear();
            for axis in 0..3 {
                let (u, v) = axes(axis);
                let ray = &self.rays[axis][index[u] + index[v] * grid.dims[u]];
                let p0 = origin[axis] + direction[axis] * limits.low;
                let p1 = origin[axis] + direction[axis] * limits.high;
                let start = ray
                    .intervals
                    .partition_point(|interval| interval.range.high < p0.min(p1));
                for interval in ray.intervals.from(start) {
                    if interval.range.low > p0.max(p1) {
                        break;
                    }
                    if let Some(hit) =
                        clip_axis(limits, interval.range, origin[axis], direction[axis])
                    {
                        let removed = i32::from(interval.source != UNCUT);
                        events.push(Event {
                            s: hit.low,
                            stock: 1,
                            removed,
                        });
                        events.push(Event {
                            s: hit.high,
                            stock: -1,
                            removed: -removed,
                        });
                    }
                    // Parallel lines on a shared interval boundary must use
                    // the same boundary owner as SweptStock::contains.
                    if direction[axis] == 0.0 {
                        break;
                    }
                }
            }
            events.sort_unstable_by(|a, b| a.s.total_cmp(&b.s));
            let mut stock = 0;
            let mut removed = 0;
            let mut start = limits.low;
            for event in &events {
                if event.s > start && stock >= 2 && removed < 2 && event.s > threshold {
                    append_interval(&mut result, start, event.s);
                }
                stock += event.stock;
                removed += event.removed;
                start = event.s;
            }
            !result.is_empty()
        };

        if let RayQuery::Above { height, end } = query {
            for cell in cells_above(grid, origin, direction, domain, height) {
                if cell.low > end || visit(cell) {
                    break;
                }
            }
            return Ok(result);
        }
        let mut boundaries = vec![domain.low, domain.high];
        for axis in 0..3 {
            if direction[axis] == 0.0 {
                continue;
            }
            for index in 1..grid.dims[axis] {
                let coordinate = grid.min[axis] + grid.pitch[axis] * index as f64;
                let s = (coordinate - origin[axis]) / direction[axis];
                if s > domain.low && s < domain.high {
                    boundaries.push(s);
                }
            }
        }
        boundaries.sort_unstable_by(f64::total_cmp);
        boundaries.dedup();
        let top_only = matches!(query, RayQuery::Top);
        let cells = boundaries.len() - 1;
        for cell in 0..cells {
            let i = if top_only { cells - 1 - cell } else { cell };
            let limits = Range::new(boundaries[i], boundaries[i + 1]);
            // The highest occupied cell contains the final interval's upper
            // endpoint, even when that interval extends into lower cells.
            if visit(limits) && top_only {
                break;
            }
        }
        Ok(result)
    }
}

/// Merge the three ordered streams of grid crossings, starting in the
/// cell that straddles the plane. Keep that cell's original lower end:
/// clipping it to the plane would change its rounded midpoint and can
/// change which dexel owns a point exactly on a boundary.
fn cells_above(
    grid: super::Grid,
    origin: Point,
    direction: Point,
    domain: Range,
    height: f64,
) -> impl Iterator<Item = Range> {
    let mut low = domain.low;
    let mut crossings: [_; 3] = std::array::from_fn(|axis| {
        let d = direction[axis];
        let n = if d == 0.0 { 1 } else { grid.dims[axis] };
        let boundary = move |rank: usize| {
            let index = if d > 0.0 { rank } else { n - rank };
            let coordinate = grid.min[axis] + grid.pitch[axis] * index as f64;
            (coordinate - origin[axis]) / d
        };
        // Locate the first crossing strictly beyond the query plane.
        let (mut left, mut right) = (1, n);
        while left < right {
            let mid = left.midpoint(right);
            if boundary(mid) <= height.max(domain.low) {
                left = mid + 1;
            } else {
                right = mid;
            }
        }
        if left > 1 {
            low = low.max(boundary(left - 1));
        }
        (left..n).map(boundary).peekable()
    });
    std::iter::from_fn(move || {
        if low.max(height) >= domain.high {
            return None;
        }
        let mut high = domain.high;
        for stream in &mut crossings {
            while stream.peek().is_some_and(|&s| s <= low) {
                stream.next();
            }
            if let Some(&s) = stream.peek() {
                high = high.min(s);
            }
        }
        let cell = Range::new(low, high);
        low = high;
        Some(cell)
    })
}

fn clip_axis(domain: Range, limits: Range, origin: f64, direction: f64) -> Option<Range> {
    if direction == 0.0 {
        return (origin >= limits.low && origin <= limits.high).then_some(domain);
    }
    let a = (limits.low - origin) / direction;
    let b = (limits.high - origin) / direction;
    let clipped = Range::new(domain.low.max(a.min(b)), domain.high.min(a.max(b)));
    (clipped.high > clipped.low).then_some(clipped)
}

fn append_interval(result: &mut Vec<[f64; 2]>, a: f64, b: f64) {
    if let Some(last) = result.last_mut()
        && last[1] == a
    {
        last[1] = b;
    } else {
        result.push([a, b]);
    }
}

impl PlaneGrid {
    fn normal(self) -> Result<Point, String> {
        if !self.origin.into_iter().all(f64::is_finite)
            || [self.u, self.v, add(self.u, self.v)]
                .into_iter()
                .any(|span| !add(self.origin, span).into_iter().all(f64::is_finite))
        {
            return Err("Invalid stock section coordinates".into());
        }
        normalize(self.u)
            .zip(normalize(self.v))
            .map(|(u, v)| cross(u, v))
            .filter(|normal| norm(*normal) > 1e-12)
            .and_then(normalize)
            .ok_or_else(|| "Invalid stock section plane basis".into())
    }

    fn point(self, index: usize) -> Point {
        let [u, v] = raster_fraction(self.dims, index);
        add(self.origin, add(scale(self.u, u), scale(self.v, v)))
    }
}

fn raster_fraction([nu, nv]: [usize; 2], index: usize) -> [f64; 2] {
    [
        ((index % nu) as f64 + 0.5) / nu as f64,
        ((index / nu) as f64 + 0.5) / nv as f64,
    ]
}

fn raster_len([u, v]: [usize; 2]) -> Result<usize, String> {
    u.checked_mul(v)
        .filter(|&count| count > 0 && count <= MAX_VOXELS)
        .ok_or_else(|| "Stock section dimensions exceed the raster budget".into())
}

fn validate_time(time: f64) -> Result<(), String> {
    if time.is_nan() {
        Err("Invalid stock section time".into())
    } else {
        Ok(())
    }
}

impl SweptStock {
    /// First-removal volume for each operation in this setup. Joining by
    /// operation before any line aggregation also handles unposted motion
    /// with shared line numbers. Unassigned moves contribute to no operation.
    pub fn removed_volume_by_operation(&self) -> BTreeMap<usize, f64> {
        let mut by_op = BTreeMap::new();
        for (movement, volume) in self.moves.iter().zip(self.removed_volume_by_move()) {
            if let Some(op) = movement.op {
                *by_op.entry(op).or_insert(0.0) += volume;
            }
        }
        by_op
    }

    /// First-removal volume attributed to each replay line. Multiple sweep
    /// subdivisions of a move share its line. Integrate the archived cutting
    /// interval lengths across each dexel grid and average the three volume
    /// estimates. Stock intersections from collisions are excluded.
    pub fn removed_volume_by_line(&self) -> BTreeMap<usize, f64> {
        let mut by_line = BTreeMap::new();
        for (movement, volume) in self.moves.iter().zip(self.removed_volume_by_move()) {
            *by_line.entry(movement.line).or_insert(0.0) += volume;
        }
        by_line
    }

    fn removed_volume_by_move(&self) -> Vec<f64> {
        let mut by_move = vec![0.0; self.moves.len()];
        for (axis, rays) in self.rays.iter().enumerate() {
            let (u, v) = axes(axis);
            let area = self.grid.pitch[u] * self.grid.pitch[v] / 3.0;
            for ray in rays.iter() {
                for interval in ray.intervals.iter().filter(|entry| entry.source != UNCUT) {
                    let sweep = &self.sweeps[interval.source as usize];
                    if !sweep.collision {
                        by_move[sweep.motion] += (interval.range.high - interval.range.low) * area;
                    }
                }
            }
        }
        by_move
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilted_projection_starts_in_the_straddling_cell_and_merges_ties() {
        // The ray crosses X and Y cell boundaries simultaneously. The
        // first 98 cells lie completely behind the query plane. Preserve
        // the lower end of the cell at the plane, even for reverse Y.
        let grid = super::super::Grid::new([0.0; 3], [100.0, 100.0, 1.0], 1.0).unwrap();
        let cells = cells_above(
            grid,
            [98.25, 1.75, 0.5],
            [1.0, -1.0, 0.0],
            Range::new(-98.25, 1.75),
            0.0,
        )
        .map(|s| [s.low, s.high])
        .collect::<Vec<_>>();
        assert_eq!(cells, [[-0.25, 0.75], [0.75, 1.75]]);
    }
}
