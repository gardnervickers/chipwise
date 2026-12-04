use std::cell::Cell;

use super::{Material, row_masks};

#[derive(Clone, Default)]
pub(super) struct ResidueCount(Cell<Option<usize>>);

impl ResidueCount {
    pub(super) fn invalidate(&self) {
        self.0.set(None);
    }

    fn get(&self, material: &Material) -> usize {
        if let Some(count) = self.0.get() {
            return count;
        }
        let covered = if material.recent.is_empty() || material.bits.population == 0 {
            0
        } else {
            material.live_under_recent()
        };
        let count = material.bits.population - covered;
        self.0.set(Some(count));
        count
    }
}

pub(super) struct ResidueCells<'a, I> {
    material: Option<&'a Material>,
    cells: I,
}

impl<'a, I> ResidueCells<'a, I> {
    pub(super) fn new(material: &'a Material, cells: I) -> Self {
        Self {
            material: Some(material),
            cells,
        }
    }
}

impl<I: Iterator<Item = usize>> Iterator for ResidueCells<'_, I> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        self.material = None;
        self.cells.next()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.cells.size_hint()
    }

    fn fold<B, F: FnMut(B, usize) -> B>(self, init: B, fold: F) -> B {
        self.cells.fold(init, fold)
    }

    fn count(self) -> usize {
        self.material.map_or_else(
            || self.cells.count(),
            |material| material.residue_count.get(material),
        )
    }
}

impl Material {
    /// The raster popcount includes cells covered by the recent analytic
    /// discs. Subtract only those live cells, using the original predicate.
    fn live_under_recent(&self) -> usize {
        let ([left, right], [bottom, top]) = (self.recent_extent(0), self.recent_extent(1));
        let masks = row_masks(left, right);
        let mut covered = 0;
        for y in bottom..top {
            let row = self.bits.row(y);
            let y_mm = self.coord(1, y);
            for (column, mask) in masks.clone() {
                let mut bits = row[column] & mask;
                while bits != 0 {
                    let x = column * 64 + bits.trailing_zeros() as usize;
                    covered += usize::from(self.recently_swept([self.coord(0, x), y_mm]));
                    bits &= bits - 1;
                }
            }
        }
        covered
    }

    /// Axis projections of the analytic discs, rounded by the same squared
    /// difference used in the disc predicate. One component of the sum of
    /// squares cannot exceed R² in a covered cell.
    fn recent_extent(&self, axis: usize) -> [usize; 2] {
        let [lo, hi] = self
            .recent
            .iter()
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], (_, p)| {
                [lo.min(p[axis]), hi.max(p[axis])]
            });
        let cap = [self.width, self.height][axis];
        let r2 = self.radius * self.radius;
        let outside = |centre, i| {
            let d: f64 = self.coord(axis, i) - centre;
            d * d > r2
        };
        [
            partition(cap, |i| self.coord(axis, i) < lo && outside(lo, i)),
            partition(cap, |i| self.coord(axis, i) <= hi || !outside(hi, i)),
        ]
    }
}

fn partition(mut end: usize, before: impl Fn(usize) -> bool) -> usize {
    let mut start = 0;
    while start < end {
        let middle = start + (end - start) / 2;
        if before(middle) {
            start = middle + 1;
        } else {
            end = middle;
        }
    }
    start
}

