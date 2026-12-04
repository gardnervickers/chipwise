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

#[cfg(test)]
mod tests {
    use super::*;

    fn stock() -> Material {
        let (width, height) = (193_usize, 175_usize);
        let words = width.div_ceil(64);
        let bits = (0..height)
            .flat_map(|row| {
                let interior = if row % 3 == 0 { 0xFFFF_FFFF } else { u64::MAX };
                [interior, 0, interior, 1]
            })
            .collect();
        Material {
            pitch: 1.0 / 64.0,
            radius: 1.0,
            origin: [-2.125, -1.125],
            width,
            height,
            words,
            bits: super::super::StockRows::new(words, bits),
            residue_count: ResidueCount::default(),
            recent: Default::default(),
            travel: 0.0,
        }
    }

    #[test]
    fn stamp_matches_the_unindexed_row_walk() {
        let mut material = stock();
        let mut unindexed: Vec<_> = material.bits.iter().copied().collect();
        for i in 0..37 {
            let centre = [material.coord(0, 2 + i * 4), material.coord(1, 11 + i * 3)];
            let r = material.radius;
            let (bottom, top) = material.range(1, centre[1] - r, centre[1] + r, true);
            for y in bottom..top {
                let dy = material.coord(1, y) - centre[1];
                let dx = (r * r - dy * dy).max(0.0).sqrt();
                let (left, right) = material.range(0, centre[0] - dx, centre[0] + dx, true);
                for (column, mask) in row_masks(left, right) {
                    unindexed[y * material.words + column] &= !mask;
                }
            }
            material.stamp_disc(centre, &mut None);
            assert!(material.bits.iter().copied().eq(unindexed.iter().copied()));
        }
    }

    #[test]
    fn count_matches_enumeration_through_forks_and_rollback() {
        let mut material = stock();
        let original = material.clone();
        let verify_count = |stock: &Material| {
            let cells: Vec<_> = stock.residue_cells().collect();
            assert_eq!(stock.residue_cells().count(), cells.len());
            assert_eq!(
                stock.residue_cells().skip(17).count(),
                cells.len().saturating_sub(17)
            );
        };
        for i in 0..19 {
            // Includes centres aligned exactly one radius from a cell.
            let centre = [material.coord(0, 64 + i * 3), material.coord(1, 64 + i)];
            material.stamp(centre);
            verify_count(&material);
            verify_count(&original);
        }
        let before: Vec<_> = material.residue_cells().collect();
        let check =
            material.try_sweep([0.5, 0.5], [[0.8, 0.8], [0.9, 0.8]].into_iter(), |_, at| {
                if at[0] == 0.9 { Err(()) } else { Ok(()) }
            });
        assert_eq!(check, Err(()));
        assert!(material.residue_cells().eq(before));
        verify_count(&material);
    }
}
