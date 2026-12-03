//! Track material removed by the emitted schedule, including preceding levels.
//! The section's removable mask describes the intended cut, and cannot prove
//! that a cutter footprint has already been cleared.

use serde::{Deserialize, Serialize};

use crate::{
    eval::capsule_x_span,
    section::{Level, PathPoint, Point, bounds},
};

const MARGIN: f64 = 0.05;
const POST_PAD: f64 = 0.0001;

#[derive(Clone, Copy, Deserialize, Serialize)]
pub(crate) struct PostedModel {
    pub cut_feed_mm_min: f64,
    pub entry_feed_mm_min: f64,
    pub flute_length_mm: f64,
    pub blank_min: [f64; 3],
    pub blank_max: [f64; 3],
}

pub(crate) struct ClearedColumns {
    pub model: PostedModel,
    origin: Point,
    pitch: f64,
    pad: f64,
    width: usize,
    height: usize,
    radius: f64,
    surface: Vec<f64>,
}

impl ClearedColumns {
    pub(crate) fn new(level: &Level, model: PostedModel) -> Option<Self> {
        let (section_lo, section_hi) = bounds(&level.section.stock_polylines)?;
        let origin = std::array::from_fn(|i| section_lo[i].min(model.blank_min[i]));
        let end: Point = std::array::from_fn(|i| section_hi[i].max(model.blank_max[i]));
        let pitch = level.tool_radius / 24.0;
        let [width, height] =
            std::array::from_fn(|i| ((end[i] - origin[i]) / pitch).ceil() as usize);
        if width == 0 || height == 0 || width.saturating_mul(height) > 2_000_000 {
            return None;
        }
        Some(Self {
            model,
            origin,
            pitch,
            pad: pitch / 2.0_f64.sqrt(),
            width,
            height,
            radius: level.tool_radius,
            surface: vec![model.blank_max[2]; width * height],
        })
    }

    /// Height from which the whole inflated tip capsule can descend in air.
    /// Include each cell that could intersect the capsule, including at a
    /// tangency. A cell carries a depth only when its entire area was swept.
    pub(crate) fn clear_height(&self, a: Point, b: Point, margin: f64) -> f64 {
        let mut height = f64::NEG_INFINITY;
        let radius = self.radius + margin + self.pad + POST_PAD;
        for (row, lo, hi) in self.slices(a, b, radius) {
            for &z in &self.surface[row + lo..row + hi] {
                height = height.max(z);
            }
        }
        height
    }

    pub(crate) fn clear_link(&self, a: Point, b: Point, depth: f64) -> bool {
        self.clear_height(a, b, MARGIN) <= depth + 1e-8
    }

    pub(crate) fn stamp(&mut self, a: PathPoint, b: PathPoint) {
        let lower = a.z_chart_depth.max(b.z_chart_depth);
        // All points of the capsule are swept through this common axial slab.
        // Any gap between it and the previous cleared column keeps the prior
        // depth. The radial subtraction includes posted position roundoff.
        let upper = a.z_chart_depth.min(b.z_chart_depth) + self.model.flute_length_mm - POST_PAD;
        if lower >= self.model.blank_max[2] || upper < lower {
            return;
        }
        let radius = self.radius - self.pad - POST_PAD;
        // Borrow the raster separately so the span iterator needs no allocation.
        let slices = StampGrid::from(&*self).slices(a.xy(), b.xy(), radius);
        for (row, lo, hi) in slices {
            for z in &mut self.surface[row + lo..row + hi] {
                if *z <= upper && *z > lower {
                    *z = lower;
                }
            }
        }
    }

    fn slices(
        &self,
        a: Point,
        b: Point,
        radius: f64,
    ) -> impl Iterator<Item = (usize, usize, usize)> {
        StampGrid::from(self).slices(a, b, radius)
    }
}

#[derive(Clone, Copy)]
struct StampGrid {
    origin: Point,
    pitch: f64,
    width: usize,
    height: usize,
}

impl From<&ClearedColumns> for StampGrid {
    fn from(grid: &ClearedColumns) -> Self {
        Self {
            origin: grid.origin,
            pitch: grid.pitch,
            width: grid.width,
            height: grid.height,
        }
    }
}

impl StampGrid {
    fn slices(
        self,
        a: Point,
        b: Point,
        radius: f64,
    ) -> impl Iterator<Item = (usize, usize, usize)> {
        let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
        let normal_y = if dy != 0.0 {
            radius * dx / dx.hypot(dy) * dy.signum()
        } else {
            0.0
        };
        let range = move |axis: usize, low: f64, high: f64, size: usize| {
            let index = |v| (v - self.origin[axis]) / self.pitch - 0.5;
            let lo = index(low).ceil().clamp(0.0, size as f64) as usize;
            let hi = (index(high).floor() + 1.0).clamp(lo as f64, size as f64) as usize;
            lo..hi
        };
        range(
            1,
            a[1].min(b[1]) - radius,
            a[1].max(b[1]) + radius,
            self.height,
        )
        .map(move |y| {
            let at = self.origin[1] + (y as f64 + 0.5) * self.pitch - a[1];
            let (lo, hi) = capsule_x_span(dx, dy, normal_y, at, radius);
            let x = range(0, a[0] + lo, a[0] + hi, self.width);
            (y * self.width, x.start, x.end)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::section::MoveKind;

    #[test]
    fn floor_station_coverage_requires_the_entire_cutter_disc() {
        let mut stations = FloorStations::new(6.0);
        stations.insert([-0.4, 0.0]);
        stations.insert([0.4, 0.0]);
        assert!(!stations.covers([0.0, 0.0]));
        stations.insert([0.0, -0.4]);
        stations.insert([0.0, 0.4]);
        assert!(stations.covers([0.0, 0.0]));
        assert!(!stations.covers([0.0, 3.0]));
        assert!(stations.covers([0.0, 0.4]));
    }

    #[test]
    fn clearance_requires_earlier_sweeps_and_a_contiguous_axial_column() {
        let model = PostedModel {
            cut_feed_mm_min: 1000.0,
            entry_feed_mm_min: 500.0,
            flute_length_mm: 5.0,
            blank_min: [0.0, 0.0, -20.0],
            blank_max: [5.0, 5.0, 0.0],
        };
        let mut grid = ClearedColumns {
            model,
            origin: [0.0, 0.0],
            pitch: 0.25,
            pad: 0.25 / 2.0_f64.sqrt(),
            width: 20,
            height: 20,
            radius: 1.0,
            surface: vec![0.0; 400],
        };
        let point = |x, y, z| PathPoint {
            x,
            y,
            z_chart_depth: z,
            kind: MoveKind::Cut,
        };
        let route = ([1.0, 2.5], [4.0, 2.5]);
        assert!(!grid.clear_link(route.0, route.1, -4.0));
        for i in 0..=20 {
            let y = i as f64 * 0.25;
            grid.stamp(point(0.0, y, -8.0), point(5.0, y, -8.0));
        }
        assert!(!grid.clear_link(route.0, route.1, -4.0));
        for z in [-4.0, -8.0] {
            for i in 0..=20 {
                let y = i as f64 * 0.25;
                grid.stamp(point(0.0, y, z), point(5.0, y, z));
            }
        }
        assert!(grid.clear_link(route.0, route.1, -8.0));
        assert!(!grid.clear_link(route.0, route.1, -9.0));
    }
}

/// A supplemental entry can land on a small rest target surrounded by
/// untouched stock at its new depth. Include that surrounding stock before
/// fitting an enclosed pocket path. The protected rings remain unchanged.
pub(crate) fn admit_unswept_entry_cavities(level: &mut Level, deepest_prior: f64) -> usize {
    use crate::section::MoveKind;
    use clipper2_rust::{FillRule, PathsD, PointD, area_paths, intersect_d, union_d};

    if level.depth >= deepest_prior - POST_PAD {
        return 0;
    }
    let ending_at_floor: Vec<_> = level
        .before_path
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            (p.kind == MoveKind::Ramp
                && (p.z_chart_depth - level.depth).abs() < 1e-6
                && level
                    .before_path
                    .get(i + 1)
                    .is_none_or(|next| !next.kind.is_entry()))
            .then_some(p.xy())
        })
        .collect();
    if ending_at_floor.is_empty() {
        return 0;
    }
    let area = |ring: &[Point]| {
        ring.iter()
            .zip(ring.iter().cycle().skip(1))
            .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
            .sum::<f64>()
            * 0.5
    };
    let inside = |ring: &[Point], [x, y]: Point| {
        ring.iter()
            .zip(ring.iter().cycle().skip(1))
            .filter(|&(a, b)| {
                (a[1] > y) != (b[1] > y) && a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]) > x
            })
            .count()
            % 2
            != 0
    };
    let targets: PathsD = level
        .section
        .removable_polylines
        .iter()
        .map(|ring| ring.iter().map(|&[x, y]| PointD::new(x, y)).collect())
        .collect();
    let mut additions = Vec::new();
    for hole in &level.section.protected_polylines {
        let signed = area(hole);
        if signed >= 0.0 || !ending_at_floor.iter().any(|&p| inside(hole, p)) {
            continue;
        }
        let cavity: PathsD = vec![hole.iter().rev().map(|&[x, y]| PointD::new(x, y)).collect()];
        let target_area = area_paths(&intersect_d(&targets, &cavity, FillRule::NonZero, 6));
        // A target occupying most of the cavity already provides the guide.
        // The extra guard is for isolated rest targets inside an uncut cavity.
        if target_area < -0.25 * signed {
            additions.extend(cavity);
        }
    }
    if additions.is_empty() {
        return 0;
    }
    level.section.removable_polylines = union_d(&targets, &additions, FillRule::NonZero, 6)
        .into_iter()
        .map(|ring| ring.into_iter().map(|p| [p.x, p.y]).collect())
        .collect();
    additions.len()
}

/// Exact coverage of a vertical arrival by committed floor stations. Each
/// candidate disc contains the requested centre. Its intersection with the
/// requested circumference is an angular interval, so full angular coverage
/// also proves the entire disc is clear by radial convexity.
pub(crate) struct FloorStations {
    radius: f64,
    bins: std::collections::BTreeMap<[i32; 2], Vec<Point>>,
}

impl FloorStations {
    pub(crate) fn new(radius: f64) -> Self {
        Self {
            radius,
            bins: Default::default(),
        }
    }

    fn key(&self, p: Point) -> [i32; 2] {
        p.map(|x| (x / self.radius).floor() as i32)
    }

    pub(crate) fn insert(&mut self, p: Point) {
        let key = self.key(p);
        let points = self.bins.entry(key).or_default();
        if points.last() != Some(&p) {
            points.push(p);
        }
    }

    pub(crate) fn covers(&self, centre: Point) -> bool {
        use std::f64::consts::TAU;
        let [x, y] = self.key(centre);
        let inner = self.radius - POST_PAD;
        let outer = self.radius + POST_PAD;
        let mut arcs = Vec::new();
        for i in x - 1..=x + 1 {
            for j in y - 1..=y + 1 {
                let Some(points) = self.bins.get(&[i, j]) else {
                    continue;
                };
                for p in points.iter().rev().take(96) {
                    if *p == centre {
                        // An identical previously cut station shares the
                        // same posted rounding and the same tool footprint.
                        return true;
                    }
                    let [dx, dy] = [p[0] - centre[0], p[1] - centre[1]];
                    let d = dx.hypot(dy);
                    if !(2.0 * POST_PAD < d && d < inner) {
                        continue;
                    }
                    let half = ((d * d + outer * outer - inner * inner) / (2.0 * d * outer))
                        .clamp(-1.0, 1.0)
                        .acos();
                    let start = (dy.atan2(dx) - half).rem_euclid(TAU);
                    let end = start + 2.0 * half;
                    arcs.push((start, end.min(TAU)));
                    if end > TAU {
                        arcs.push((0.0, end - TAU));
                    }
                }
            }
        }
        arcs.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut covered = 0.0_f64;
        for (start, end) in arcs {
            if start > covered {
                return false;
            }
            covered = covered.max(end);
            if covered >= TAU {
                return true;
            }
        }
        false
    }
}
