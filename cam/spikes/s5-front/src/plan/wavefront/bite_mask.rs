//! Sparse R/64 target stock used to score bite cuts and compare cleanups.

use std::{ops::Range, rc::Rc};

use crate::section::Point;

use super::super::geometry::{dot, sub};

#[derive(Clone)]
pub(super) struct Mask {
    geometry: Rc<Geometry>,
    live: Rc<Vec<u64>>,
    count: usize,
    sum: Point,
    fingerprint: u64,
}

struct Geometry {
    points: Vec<Point>,
    rows: Vec<Row>,
    disk: DiscSpans,
    pitch: f64,
    origin: Point,
}

struct Row {
    y: f64,
    indices: Range<usize>,
}

/// Upper bounds on disc half-widths, indexed by complete raster rows away
/// from the centre. A centre need not be snapped to the scoring raster.
struct DiscSpans {
    radius: f64,
    pitch: f64,
    width: Vec<f64>,
}

impl DiscSpans {
    fn new(radius: f64, pitch: f64) -> Self {
        let stencil_pitch = pitch.max(radius / 64.0);
        let width = (0..=(radius / stencil_pitch).floor() as usize)
            .map(|row| {
                (radius * radius - (row as f64 * stencil_pitch).powi(2))
                    .max(0.0)
                    .sqrt()
            })
            .collect();
        Self {
            radius,
            pitch: stencil_pitch,
            width,
        }
    }

    fn half_width(&self, y: f64) -> f64 {
        let offset = y.abs() / self.pitch;
        // Bias away from a rounded-up stencil row near an exact grid line.
        let row = (offset - 8.0 * f64::EPSILON * offset.max(1.0)).floor() as usize;
        self.width
            .get(row)
            .or_else(|| self.width.last())
            .copied()
            .unwrap_or(0.0)
    }
}

struct CapsuleSpans<'a> {
    disc: &'a DiscSpans,
    a: Point,
    b: Point,
    vector: Point,
    normal_y: f64,
    side_extent: f64,
}

impl<'a> CapsuleSpans<'a> {
    fn new(disc: &'a DiscSpans, a: Point, b: Point, length_sq: f64) -> Self {
        let vector = sub(b, a);
        let [dx, dy] = vector;
        let reciprocal = if length_sq > 0.0 {
            length_sq.sqrt().recip()
        } else {
            0.0
        };
        Self {
            disc,
            a,
            b,
            vector,
            normal_y: disc.radius * dx * dy.signum() * reciprocal,
            side_extent: disc.radius * dy.abs() * reciprocal,
        }
    }

    fn row(&self, y: f64) -> (f64, f64) {
        let [dx, dy] = self.vector;
        let y = y - self.a[1];
        if dy.abs() <= f64::EPSILON {
            let extent = self.disc.half_width(y);
            return (
                self.a[0].min(self.b[0]) - extent,
                self.a[0].max(self.b[0]) + extent,
            );
        }
        // A horizontal slice reaches its extrema at a common tangent or
        // one of the end caps. Only the end caps need the disc table.
        let left = ((y - self.normal_y) / dy).clamp(0.0, 1.0);
        let right = ((y + self.normal_y) / dy).clamp(0.0, 1.0);
        let extent = |t: f64| {
            if t > 0.0 && t < 1.0 {
                self.side_extent
            } else {
                self.disc.half_width(y - dy * t)
            }
        };
        (
            self.a[0] + dx * left - extent(left),
            self.a[0] + dx * right + extent(right),
        )
    }
}

impl Mask {
    pub(super) fn new(mut points: Vec<Point>, radius: f64, pitch: f64) -> Self {
        points.retain(|p| p[0].is_finite() && p[1].is_finite());
        points.sort_unstable_by(|a, b| a[1].total_cmp(&b[1]).then(a[0].total_cmp(&b[0])));
        points.dedup();
        let mut rows: Vec<Row> = Vec::new();
        let mut sum = [0.0; 2];
        let mut origin = [f64::INFINITY; 2];
        let mut fingerprint = 0;
        for (index, &point) in points.iter().enumerate() {
            if let Some(row) = rows.last_mut().filter(|row| row.y == point[1]) {
                row.indices.end = index + 1;
            } else {
                rows.push(Row {
                    y: point[1],
                    indices: index..index + 1,
                });
            }
            sum[0] += point[0];
            sum[1] += point[1];
            origin[0] = origin[0].min(point[0]);
            origin[1] = origin[1].min(point[1]);
            fingerprint ^= cell_key(point);
        }
        let count = points.len();
        let mut live = vec![u64::MAX; count.div_ceil(64)];
        if count % 64 != 0
            && let Some(last) = live.last_mut()
        {
            *last >>= 64 - count % 64;
        }
        Self {
            geometry: Rc::new(Geometry {
                points,
                rows,
                disk: DiscSpans::new(radius, pitch),
                pitch,
                origin,
            }),
            live: Rc::new(live),
            count,
            sum,
            fingerprint,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.count
    }

    pub(super) fn pitch(&self) -> f64 {
        self.geometry.pitch
    }

    pub(super) fn area(&self) -> f64 {
        self.count as f64 * self.pitch().powi(2)
    }

    pub(super) fn retain(&mut self, mut occupied: impl FnMut(Point) -> bool) {
        let mut cleared = Vec::new();
        for (word, &bits) in self.live.iter().enumerate() {
            let mut bits = bits;
            while bits != 0 {
                let bit = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let index = word * 64 + bit;
                if !occupied(self.geometry.points[index]) {
                    cleared.push(index);
                }
            }
        }
        self.remove(&cleared);
    }

    pub(super) fn removed_points<'a>(
        &'a self,
        after: &'a Self,
    ) -> impl Iterator<Item = Point> + 'a {
        self.live
            .iter()
            .zip(after.live.iter())
            .enumerate()
            .flat_map(move |(word, (&before, &after))| {
                let mut removed = before & !after;
                std::iter::from_fn(move || {
                    if removed == 0 {
                        return None;
                    }
                    let bit = removed.trailing_zeros() as usize;
                    removed &= removed - 1;
                    self.geometry.points.get(word * 64 + bit).copied()
                })
            })
    }

    pub(super) fn points(&self) -> impl Iterator<Item = Point> + '_ {
        self.live.iter().enumerate().flat_map(move |(word, &bits)| {
            let mut bits = bits;
            std::iter::from_fn(move || {
                let bit = bits.trailing_zeros() as usize;
                if bit == 64 {
                    return None;
                }
                bits &= bits - 1;
                self.geometry.points.get(word * 64 + bit).copied()
            })
        })
    }

    pub(super) fn lattice_point(&self, point: Point) -> [isize; 2] {
        let [x, y] = sub(point, self.geometry.origin);
        [
            (x / self.geometry.pitch).round() as isize,
            (y / self.geometry.pitch).round() as isize,
        ]
    }

    /// Sample the same cell-centred target mask used by the bite score.
    pub(super) fn occupied(&self, point: Point) -> bool {
        let half = 0.5 * self.geometry.pitch;
        let [x, y] = point;
        let Some(row) = self
            .geometry
            .rows
            .get(self.geometry.rows.partition_point(|row| row.y <= y - half))
        else {
            return false;
        };
        if row.y > y + half {
            return false;
        }
        let start = row.indices.start;
        let index =
            start + self.geometry.points[row.indices.clone()].partition_point(|p| p[0] <= x - half);
        index < row.indices.end
            && self.geometry.points[index][0] <= x + half
            && self.live[index / 64] & (1 << (index % 64)) != 0
    }

    /// Only the target stock is represented here. Include the full stock
    /// history in any certificate key that can compare distinct trial branches.
    pub(super) fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    pub(super) fn centroid(&self) -> Point {
        if self.count == 0 {
            [0.0; 2]
        } else {
            self.sum.map(|v| v / self.count as f64)
        }
    }

    pub(super) fn border(&self, a: Point, reach: f64) -> bool {
        self.visit(a, a, reach, |_, live| live != 0)
    }

    /// Score an offer without allocating its cell list. Only committed or
    /// shortlisted chords need `cells` for the actual stock update.
    pub(super) fn count_cells(&self, a: Point, b: Point) -> usize {
        let mut count = 0;
        self.visit(a, b, self.geometry.disk.radius, |_, live| {
            count += live.count_ones() as usize;
            false
        });
        count
    }

    pub(super) fn cells(&self, a: Point, b: Point) -> Vec<usize> {
        let mut cells = Vec::new();
        self.visit(a, b, self.geometry.disk.radius, |base, mut live| {
            while live != 0 {
                cells.push(base + live.trailing_zeros() as usize);
                live &= live - 1;
            }
            false
        });
        cells
    }

    pub(super) fn remove(&mut self, cells: &[usize]) {
        if cells.is_empty() {
            return;
        }
        let live = Rc::make_mut(&mut self.live);
        for &index in cells {
            let Some((&point, word)) = self
                .geometry
                .points
                .get(index)
                .zip(live.get_mut(index / 64))
            else {
                continue;
            };
            let bit = 1 << (index % 64);
            if *word & bit == 0 {
                continue;
            }
            *word &= !bit;
            self.count -= 1;
            self.sum[0] -= point[0];
            self.sum[1] -= point[1];
            self.fingerprint ^= cell_key(point);
        }
    }

    fn visit(
        &self,
        a: Point,
        b: Point,
        reach: f64,
        mut found: impl FnMut(usize, u64) -> bool,
    ) -> bool {
        if self.count == 0 {
            return false;
        }
        let vector = sub(b, a);
        let length_sq = dot(vector, vector);
        let reciprocal = if length_sq > 0.0 {
            length_sq.recip()
        } else {
            0.0
        };
        let radius_sq = reach * reach;
        let halo = 16.0 * f64::EPSILON * a.into_iter().chain(b).map(f64::abs).fold(reach, f64::max);
        let low_y = a[1].min(b[1]) - reach - halo;
        let high_y = a[1].max(b[1]) + reach + halo;
        let rows = &self.geometry.rows;
        let first = rows.partition_point(|row| row.y < low_y);
        let end = rows.partition_point(|row| row.y <= high_y);
        let spans = (reach == self.geometry.disk.radius)
            .then(|| CapsuleSpans::new(&self.geometry.disk, a, b, length_sq));
        for row in &rows[first..end] {
            let (low_x, high_x) = spans.as_ref().map_or_else(
                // Variable-reach border probes stop on the first live point.
                || (a[0].min(b[0]) - reach, a[0].max(b[0]) + reach),
                |spans| spans.row(row.y),
            );
            let row_points = &self.geometry.points[row.indices.clone()];
            let start = row_points.partition_point(|p| p[0] < low_x - halo);
            let end = row_points.partition_point(|p| p[0] <= high_x + halo);
            let points = &row_points[start..end];

            // A horizontal slice of a capsule is convex. Split at the line's
            // station on this row (or its nearest endpoint). The squared
            // circle test is monotone on each side, so find the two exact
            // cutoffs without testing every live cell.
            let axis = if vector[1] != 0.0 {
                a[0] + vector[0] * ((row.y - a[1]) / vector[1]).clamp(0.0, 1.0)
            } else {
                a[0]
            };
            let within = |p: Point| {
                let offset = sub(p, a);
                let t = (dot(offset, vector) * reciprocal).clamp(0.0, 1.0);
                let nearest = [offset[0] - t * vector[0], offset[1] - t * vector[1]];
                dot(nearest, nearest) <= radius_sq
            };
            let first = points.partition_point(|&p| p[0] <= axis && !within(p));
            let last = points.partition_point(|&p| p[0] < axis || within(p));
            if first >= last {
                continue;
            }
            let low = row.indices.start + start + first;
            let high = row.indices.start + start + last;
            for word in low / 64..=(high - 1) / 64 {
                let base = word * 64;
                let lower = low.saturating_sub(base).min(64);
                let upper = (high - base).min(64);
                let live = self.live[word] & (u64::MAX << lower) & (u64::MAX >> (64 - upper));
                if live != 0 && found(base, live) {
                    return true;
                }
            }
        }
        false
    }
}

fn cell_key(point: Point) -> u64 {
    let mut key = point[0].to_bits() ^ point[1].to_bits().rotate_left(32);
    key = (key ^ (key >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    key = (key ^ (key >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    key ^ (key >> 31)
}
