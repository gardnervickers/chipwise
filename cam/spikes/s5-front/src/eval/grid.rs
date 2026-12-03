//! Deterministic cell-centre stock masks. All region booleans use the same lattice.

use std::ops::Range;

use crate::section::{Point, segments};

pub(super) const CELLS_PER_RADIUS: f64 = 64.0;

#[derive(Clone, Copy)]
pub(super) struct Lattice {
    origin: Point,
    pitch: f64,
    cols: usize,
    rows: usize,
    words: usize,
}

impl Lattice {
    pub(super) fn new(low: Point, high: Point, radius: f64) -> Result<Self, String> {
        let pitch = radius / CELLS_PER_RADIUS;
        let cols = (((high[0] - low[0]) + 4.0 * radius) / pitch).ceil() as usize;
        let rows = (((high[1] - low[1]) + 4.0 * radius) / pitch).ceil() as usize;
        if cols == 0 || rows == 0 || cols.saturating_mul(rows) > 100_000_000 {
            return Err(format!("unsupported evaluator raster size {cols} × {rows}"));
        }
        Ok(Self {
            origin: [low[0] - 2.0 * radius, low[1] - 2.0 * radius],
            pitch,
            cols,
            rows,
            words: cols.div_ceil(64),
        })
    }

    fn centre(self, axis: usize, index: usize) -> f64 {
        self.origin[axis] + (index as f64 + 0.5) * self.pitch
    }

    fn range(self, axis: usize, low: f64, high: f64, inclusive: bool) -> (usize, usize) {
        let cap = [self.cols, self.rows][axis] as f64;
        let to_index = |p| (p - self.origin[axis]) / self.pitch - 0.5;
        let start = to_index(low).ceil();
        let end = if inclusive {
            to_index(high).floor() + 1.0
        } else {
            to_index(high).ceil()
        };
        (start.clamp(0.0, cap) as usize, end.clamp(0.0, cap) as usize)
    }

    fn cell(self, point: Point) -> Option<(usize, usize)> {
        let [x, y] = point;
        let col = ((x - self.origin[0]) / self.pitch).floor();
        let row = ((y - self.origin[1]) / self.pitch).floor();
        (0.0 <= col && col < self.cols as f64 && 0.0 <= row && row < self.rows as f64)
            .then_some((col as usize, row as usize))
    }
}

#[derive(Clone)]
pub(super) struct Mask {
    lattice: Lattice,
    bits: Vec<u64>,
}

impl Mask {
    pub(super) fn empty(lattice: Lattice) -> Self {
        Self {
            lattice,
            bits: vec![0; lattice.rows * lattice.words],
        }
    }

    pub(super) fn region(lattice: Lattice, loops: &[Vec<Point>]) -> Self {
        let mut mask = Self::empty(lattice);
        let mut crossings = Vec::new();
        let edges = segments(loops).collect::<Vec<_>>();
        for row in 0..lattice.rows {
            let y = lattice.centre(1, row);
            crossings.clear();
            for &(a, b) in &edges {
                if (a[1] > y) != (b[1] > y) {
                    let t = (y - a[1]) / (b[1] - a[1]);
                    let x = a[0] + (b[0] - a[0]) * t;
                    crossings.push((x, if b[1] > a[1] { 1 } else { -1 }));
                }
            }
            crossings.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0;
            for pair in crossings.windows(2) {
                winding += pair[0].1;
                if winding != 0 {
                    let (left, right) = lattice.range(0, pair[0].0, pair[1].0, false);
                    mask.set_span(row, left, right);
                }
            }
        }
        mask
    }

    pub(super) fn intersect(&mut self, with: &Self) {
        for (bits, other) in self.bits.iter_mut().zip(&with.bits) {
            *bits &= *other;
        }
    }

    pub(super) fn subtract(&mut self, from: &Self) {
        for (bits, other) in self.bits.iter_mut().zip(&from.bits) {
            *bits &= !*other;
        }
    }

    pub(super) fn count(&self) -> usize {
        self.bits
            .iter()
            .map(|bits| bits.count_ones() as usize)
            .sum()
    }

    pub(super) fn intersection_count(&self, other: &Self) -> usize {
        self.bits
            .iter()
            .zip(&other.bits)
            .map(|(bits, other)| (bits & other).count_ones() as usize)
            .sum()
    }

    pub(super) fn rows(&self) -> usize {
        self.lattice.rows
    }

    pub(super) fn row_spans(&self, row: usize) -> impl Iterator<Item = Range<usize>> + '_ {
        let start = row * self.lattice.words;
        let mut words = self.bits[start..start + self.lattice.words]
            .iter()
            .enumerate();
        let mut base = 0;
        let mut word = 0_u64;
        let next_run = move || {
            while word == 0 {
                let (index, &bits) = words.next()?;
                word = bits;
                base = index * 64;
            }
            let left = word.trailing_zeros();
            let right = left + (word >> left).trailing_ones();
            word &= u64::MAX.checked_shl(right).unwrap_or(0);
            Some(base + left as usize..base + right as usize)
        };
        let mut runs = std::iter::from_fn(next_run).peekable();
        std::iter::from_fn(move || {
            let mut run = runs.next()?;
            while let Some(next) = runs.next_if(|next| next.start == run.end) {
                run.end = next.end;
            }
            Some(run)
        })
    }

    pub(super) fn horizontal_spans(&self) -> Vec<[Point; 2]> {
        let lattice = self.lattice;
        let edge = |axis, index| lattice.centre(axis, index) - 0.5 * lattice.pitch;
        let mut spans = Vec::new();
        for row in 0..lattice.rows {
            let mut col = 0;
            while col < lattice.cols {
                if !self.has_bit(col, row) {
                    col += 1;
                    continue;
                }
                let left = col;
                while col < lattice.cols && self.has_bit(col, row) {
                    col += 1;
                }
                spans.push([
                    [edge(0, left), edge(1, row)],
                    [edge(0, col), edge(1, row + 1)],
                ]);
            }
        }
        spans
    }

    pub(super) fn occupied(&self, p: Point) -> bool {
        self.lattice
            .cell(p)
            .is_some_and(|(col, row)| self.has_bit(col, row))
    }

    fn has_bit(&self, col: usize, row: usize) -> bool {
        self.bits[row * self.lattice.words + col / 64] & (1 << (col % 64)) != 0
    }

    pub(super) fn set_span(&mut self, row: usize, left: usize, right: usize) {
        for (bits, mask) in self.span(row, left, right) {
            *bits |= mask;
        }
    }

    fn span(
        &mut self,
        row: usize,
        left: usize,
        right: usize,
    ) -> impl Iterator<Item = (&mut u64, u64)> {
        let row_start = row * self.lattice.words;
        let bits = &mut self.bits[row_start..row_start + self.lattice.words];
        let first = left / 64;
        let count = words_in_span(left, right).count();
        bits[first..first + count]
            .iter_mut()
            .zip(words_in_span(left, right).map(|(_, mask)| mask))
    }

    pub(super) fn stamp(&mut self, at: Point, radius: f64) -> usize {
        let [x, y] = at;
        let (bottom, top) = self.lattice.range(1, y - radius, y + radius, true);
        let mut removed = 0;
        for row in bottom..top {
            let dy = self.lattice.centre(1, row) - y;
            let half_width = (radius * radius - dy * dy).max(0.0).sqrt();
            let (left, right) = self.lattice.range(0, x - half_width, x + half_width, true);
            for (bits, mask) in self.span(row, left, right) {
                removed += (*bits & mask).count_ones() as usize;
                *bits &= !mask;
            }
        }
        removed
    }

    /// Test a deferred raster stamp without writing its bits. Use the same
    /// span bounds as `stamp`, including its treatment of tangent centres.
    pub(super) fn disc_contains_cell(&self, at: Point, radius: f64, point: Point) -> bool {
        let Some((col, row)) = self.lattice.cell(point) else {
            return false;
        };
        let [x, y] = at;
        let (bottom, top) = self.lattice.range(1, y - radius, y + radius, true);
        if !(bottom..top).contains(&row) {
            return false;
        }
        let dy = self.lattice.centre(1, row) - y;
        let half_width = (radius * radius - dy * dy).max(0.0).sqrt();
        let (left, right) = self.lattice.range(0, x - half_width, x + half_width, true);
        (left..right).contains(&col)
    }

    /// Dilate the continuum region, sampled at cell centres. The new area
    /// outside the fill is precisely the union of its boundary capsules.
    pub(super) fn dilated(lattice: Lattice, loops: &[Vec<Point>], radius: f64) -> Self {
        let mut mask = Self::region(lattice, loops);
        for (a, b) in segments(loops) {
            mask.add_capsule(a, b, radius);
        }
        mask
    }

    pub(super) fn add_capsule(&mut self, a: Point, b: Point, radius: f64) {
        for (row, left, right) in self.lattice.capsule_spans(a, b, radius) {
            self.set_span(row, left, right);
        }
    }

    pub(super) fn intersects_capsule(&self, a: Point, b: Point, radius: f64) -> bool {
        self.lattice
            .capsule_spans(a, b, radius)
            .any(|(row, left, right)| {
                let row_start = row * self.lattice.words;
                words_in_span(left, right)
                    .any(|(word, mask)| self.bits[row_start + word] & mask != 0)
            })
    }
}

fn words_in_span(left: usize, right: usize) -> impl ExactSizeIterator<Item = (usize, u64)> {
    let first = left / 64;
    let end = if left < right {
        right.div_ceil(64)
    } else {
        first
    };
    let left_mask = u64::MAX << (left % 64);
    let right_mask = u64::MAX >> ((64 - right % 64) % 64);
    (first..end).map(move |word| {
        let low = if word == first { left_mask } else { u64::MAX };
        let high = if word + 1 == end {
            right_mask
        } else {
            u64::MAX
        };
        (word, low & high)
    })
}

impl Lattice {
    fn capsule_spans(
        self,
        a: Point,
        b: Point,
        radius: f64,
    ) -> impl Iterator<Item = (usize, usize, usize)> {
        let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
        let (bottom, top) = self.range(1, a[1].min(b[1]) - radius, a[1].max(b[1]) + radius, true);
        let normal_y = radius * dx / dx.hypot(dy) * dy.signum();
        (bottom..top).map(move |row| {
            let y = self.centre(1, row) - a[1];
            let (left, right) = capsule_x_span(dx, dy, normal_y, y, radius);
            let (left, right) = self.range(0, a[0] + left, a[0] + right, true);
            (row, left, right)
        })
    }
}

pub(crate) fn capsule_x_span(dx: f64, dy: f64, normal_y: f64, y: f64, r: f64) -> (f64, f64) {
    let extent = |t: f64| (r * r - (y - dy * t).powi(2)).max(0.0).sqrt();
    if dy.abs() > f64::EPSILON {
        // The horizontal extrema lie on an end cap or a common tangent.
        let left = ((y - normal_y) / dy).clamp(0.0, 1.0);
        let right = ((y + normal_y) / dy).clamp(0.0, 1.0);
        (dx * left - extent(left), dx * right + extent(right))
    } else {
        (dx.min(0.0) - extent(0.0), dx.max(0.0) + extent(0.0))
    }
}
