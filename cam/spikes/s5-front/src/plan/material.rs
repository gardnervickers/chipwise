//! Planner-owned stock for angular probes. The contour raster is coarser.
//! The independent evaluator constructs and replays its own stock.
use std::{collections::VecDeque, rc::Rc};

use crate::section::{Level, Point, bounds, segments};

use super::geometry::{distance, dot, sub};

#[derive(Clone)]
pub(super) struct Material {
    pub(super) pitch: f64,
    pub(super) radius: f64,
    origin: Point,
    width: usize,
    height: usize,
    words: usize,
    bits: Rc<Vec<u64>>,
    recent: VecDeque<(f64, Point)>,
    travel: f64,
}

impl Material {
    pub(super) fn new(level: &Level, geometry_chart: bool) -> Result<Self, String> {
        let radius = level.tool_radius;
        let pitch = radius / 64.0;
        let section = &level.section;
        let (lo, hi) = bounds(&section.stock_polylines)
            .or_else(|| bounds(&section.protected_polylines))
            .unwrap_or(([0.0; 2], [0.0; 2]));
        let full_origin = lo.map(|p| p - 2.0 * radius);
        let full_end = hi.map(|p| p + 2.0 * radius);
        let scoped = section
            .local_refinement
            .then(|| bounds(&section.centre_domain_polylines))
            .flatten();
        let (mut origin, end) = scoped.map_or((full_origin, full_end), |(lo, hi)| {
            // Keep the original lattice stations. Every certified centre is
            // inside this domain and its inflated footprint fits in the pad.
            let first = |i: usize| {
                full_origin[i]
                    + ((lo[i] - 2.0 * radius - full_origin[i]) / pitch)
                        .floor()
                        .max(0.0)
                        * pitch
            };
            ([first(0), first(1)], hi.map(|p| p + 2.0 * radius))
        });
        let [width, height] = [0, 1].map(|i| {
            let span = if scoped.is_some() {
                end[i] - origin[i]
            } else {
                hi[i] - lo[i] + 4.0 * radius
            };
            (span / pitch).ceil() as usize
        });
        if geometry_chart && scoped.is_none() {
            for (axis, count) in [width, height].into_iter().enumerate() {
                origin[axis] = lo[axis] + 0.5 * (hi[axis] - lo[axis] - count as f64 * pitch);
            }
        }
        if width.saturating_mul(height) > 100_000_000 {
            return Err(format!(
                "unsupported planning probe raster {width} × {height}"
            ));
        }
        let words = width.div_ceil(64);
        let mut result = Self {
            pitch,
            radius,
            origin,
            width,
            height,
            words,
            bits: Rc::new(Vec::new()),
            recent: VecDeque::new(),
            travel: 0.0,
        };
        let stock = result.region(&section.stock_polylines);
        let protected = result.region(&section.protected_polylines);
        let mut material = result.region(&section.removable_polylines);
        for ((bits, stock), protected) in material.iter_mut().zip(stock).zip(protected) {
            *bits &= stock & !protected;
        }
        result.bits = Rc::new(material);
        Ok(result)
    }

    pub(super) fn residue_points(&self) -> impl Iterator<Item = Point> + '_ {
        self.residue_cells().map(|i| self.cell_point(i))
    }

    pub(super) fn residue_cells(&self) -> impl Iterator<Item = usize> + '_ {
        self.bits
            .iter()
            .enumerate()
            .flat_map(move |(index, &word)| {
                let y = index / self.words;
                let base_x = (index % self.words) * 64;
                let mut set = word;
                std::iter::from_fn(move || {
                    if set == 0 {
                        return None;
                    }
                    let x = base_x + set.trailing_zeros() as usize;
                    set &= set - 1;
                    Some(y * self.width + x)
                })
            })
            .filter(|&i| !self.recently_swept(self.cell_point(i)))
    }

    pub(super) fn residue_near(
        &self,
        center: Point,
        distance: f64,
    ) -> impl Iterator<Item = Point> + '_ {
        self.residue_in_box(
            center.map(|coord| coord - distance),
            center.map(|coord| coord + distance),
        )
    }

    pub(super) fn residue_in_box(&self, lo: Point, hi: Point) -> impl Iterator<Item = Point> + '_ {
        let (first, end) = self.range(0, lo[0], hi[0], true);
        let (bottom, top) = self.range(1, lo[1], hi[1], true);
        (bottom..top)
            .flat_map(move |y| {
                row_masks(first, end).flat_map(move |(word, mask)| {
                    let mut set = self.bits[y * self.words + word] & mask;
                    std::iter::from_fn(move || {
                        if set == 0 {
                            return None;
                        }
                        let x = word * 64 + set.trailing_zeros() as usize;
                        set &= set - 1;
                        Some(self.cell_point(y * self.width + x))
                    })
                })
            })
            .filter(move |&p| !self.recently_swept(p))
    }

    pub(super) fn clear_capsule(&self, a: Point, b: Point, radius: f64) -> bool {
        let [dx, dy] = sub(b, a);
        let (bottom, top) = self.range(1, a[1].min(b[1]) - radius, a[1].max(b[1]) + radius, true);
        let extent = (radius * radius).sqrt();
        let (left, right) = self.range(
            0,
            a[0] + (dx.min(0.0) - extent),
            a[0] + (dx.max(0.0) + extent),
            true,
        );
        let box_masks = row_masks(left, right);
        let normal_y = if dy.abs() > f64::EPSILON {
            radius * dx / dx.hypot(dy) * dy.signum()
        } else {
            0.0
        };
        let has_stock = |y| {
            let row = y * self.words;
            // The exact span uses dx * t with t in [0, 1] and an
            // end-cap extent bounded by sqrt(radius²). An empty box strip
            // therefore needs neither the span nor analytic stamp checks.
            if !box_masks
                .clone()
                .any(|(word, mask)| self.bits[row + word] & mask != 0)
            {
                return false;
            }
            let y_mm = self.coord(1, y);
            let (left, right) = crate::eval::capsule_x_span(dx, dy, normal_y, y_mm - a[1], radius);
            let (lo, hi) = self.range(0, a[0] + left, a[0] + right, true);
            row_masks(lo, hi).any(|(word, mask)| {
                let mut remaining = self.bits[row + word] & mask;
                while remaining != 0 {
                    let x = word * 64 + remaining.trailing_zeros() as usize;
                    if !self.recently_swept([self.coord(0, x), y_mm]) {
                        return true;
                    }
                    remaining &= remaining - 1;
                }
                false
            })
        };
        // The centre row often gives an early witness against a tangent
        // approach. This is an existence query, so row order is immaterial.
        let middle = bottom + (top - bottom) / 2;
        bottom == top
            || (!has_stock(middle) && !(bottom..middle).chain(middle + 1..top).any(has_stock))
    }

    pub(super) fn cell_point(&self, i: usize) -> Point {
        [self.coord(0, i % self.width), self.coord(1, i / self.width)]
    }

    pub(super) fn cell_neighbors(&self, i: usize) -> [Option<usize>; 4] {
        let x = i % self.width;
        [
            (x > 0).then(|| i - 1),
            (x + 1 < self.width).then(|| i + 1),
            (i >= self.width).then(|| i - self.width),
            (i + self.width < self.width * self.height).then(|| i + self.width),
        ]
    }

    fn coord(&self, axis: usize, i: usize) -> f64 {
        self.origin[axis] + (i as f64 + 0.5) * self.pitch
    }

    fn range(&self, axis: usize, lo: f64, hi: f64, inclusive: bool) -> (usize, usize) {
        let cap = [self.width, self.height][axis] as f64;
        let index = |v| (v - self.origin[axis]) / self.pitch - 0.5;
        let first = index(lo).ceil().clamp(0.0, cap);
        let end = if inclusive {
            index(hi).floor() + 1.0
        } else {
            index(hi).ceil()
        };
        (first as usize, end.clamp(first, cap) as usize)
    }

    fn region(&self, rings: &[Vec<Point>]) -> Vec<u64> {
        let edges: Vec<_> = segments(rings).collect();
        let mut bits = vec![0; self.height * self.words];
        let mut crossings = Vec::new();
        for y in 0..self.height {
            let at = self.coord(1, y);
            crossings.clear();
            for &(a, b) in &edges {
                if (a[1] > at) != (b[1] > at) {
                    let t = (at - a[1]) / (b[1] - a[1]);
                    crossings.push((a[0] + (b[0] - a[0]) * t, if b[1] > a[1] { 1 } else { -1 }));
                }
            }
            crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0;
            for pair in crossings.windows(2) {
                winding += pair[0].1;
                if winding != 0 {
                    let (start, end) = self.range(0, pair[0].0, pair[1].0, false);
                    for (word, mask) in row_masks(start, end) {
                        bits[y * self.words + word] |= mask;
                    }
                }
            }
        }
        bits
    }

    fn stamp_disc(&mut self, p: Point, changes: &mut Option<&mut Vec<(usize, u64)>>) {
        let r = self.radius;
        let (lo, hi) = self.range(1, p[1] - r, p[1] + r, true);
        for y in lo..hi {
            let dy = self.coord(1, y) - p[1];
            let dx = (r * r - dy * dy).max(0.0).sqrt();
            let (start, end) = self.range(0, p[0] - dx, p[0] + dx, true);
            for (word, mask) in row_masks(start, end) {
                let index = y * self.words + word;
                let old = self.bits[index];
                let cleared = old & !mask;
                if cleared != old {
                    if let Some(journal) = changes.as_mut() {
                        journal.push((index, old));
                    }
                    Rc::make_mut(&mut self.bits)[index] = cleared;
                }
            }
        }
    }

    pub(super) fn stamp(&mut self, p: Point) {
        self.stamp_with(p, &mut None);
    }

    fn stamp_with(&mut self, p: Point, changes: &mut Option<&mut Vec<(usize, u64)>>) {
        if let Some(&(_, last)) = self.recent.back() {
            let length = distance(last, p);
            if length <= 1e-10 {
                return;
            }
            self.travel += length;
        }
        self.recent.push_back((self.travel, p));
        while self
            .recent
            .front()
            .is_some_and(|(s, _)| self.travel - s > self.radius / 4.0)
        {
            let (_, center) = self.recent.pop_front().unwrap();
            self.stamp_disc(center, changes);
        }
    }

    /// Replay a proposed sweep using the planner's own stock. A rejected
    /// sample rolls back the committed words and recent analytic stamps.
    pub(super) fn try_sweep<E>(
        &mut self,
        start: Point,
        points: impl Iterator<Item = Point>,
        mut check: impl FnMut(&Self, Point) -> Result<(), E>,
    ) -> Result<(), E> {
        let recent = self.recent.clone();
        let travel = self.travel;
        let mut changes = Vec::new();
        self.stamp_with(start, &mut Some(&mut changes));
        for point in points {
            if let Err(error) = check(self, point) {
                for (index, old) in changes.into_iter().rev() {
                    Rc::make_mut(&mut self.bits)[index] = old;
                }
                self.recent = recent;
                self.travel = travel;
                return Err(error);
            }
            self.stamp_with(point, &mut Some(&mut changes));
        }
        Ok(())
    }

    /// Bits include recent analytic cuts, so a zero box conservatively proves
    /// that none of a chord's forward-arc probes can encounter stock.
    pub(super) fn may_probe(&self, a: Point, b: Point, heading: Point) -> bool {
        let mut limits = [(0, 0); 2];
        let cell_pad = self.pitch * 0.501;
        for axis in [0, 1] {
            let outside = self.radius * heading[1 - axis].abs();
            let (rear, front) = if heading[axis] >= 0.0 {
                (outside, self.radius)
            } else {
                (self.radius, outside)
            };
            limits[axis] = self.range(
                axis,
                a[axis].min(b[axis]) - rear - cell_pad,
                a[axis].max(b[axis]) + front + cell_pad,
                true,
            );
        }
        let [(lo, hi), (bottom, top)] = limits;
        (bottom..top).any(|y| {
            row_masks(lo, hi).any(|(word, mask)| self.bits[y * self.words + word] & mask != 0)
        })
    }

    pub(super) fn occupied(&self, p: Point) -> bool {
        let x = ((p[0] - self.origin[0]) / self.pitch).floor();
        let y = ((p[1] - self.origin[1]) / self.pitch).floor();
        if !(x >= 0.0 && x < self.width as f64 && y >= 0.0 && y < self.height as f64) {
            return false;
        }
        let (x, y) = (x as usize, y as usize);
        self.bits[y * self.words + x / 64] & (1 << (x % 64)) != 0 && !self.recently_swept(p)
    }

    fn recently_swept(&self, p: Point) -> bool {
        self.recent.iter().rev().any(|(_, center)| {
            let d = sub(p, *center);
            dot(d, d) <= self.radius * self.radius
        })
    }
}

fn row_masks(start: usize, end: usize) -> impl Iterator<Item = (usize, u64)> + Clone {
    let first = start / 64;
    let last = if start < end { end.div_ceil(64) } else { first };
    (first..last).map(move |word| {
        let low = if word == first {
            u64::MAX << (start % 64)
        } else {
            u64::MAX
        };
        let high = if word + 1 == last {
            u64::MAX >> ((64 - end % 64) % 64)
        } else {
            u64::MAX
        };
        (word, low & high)
    })
}
