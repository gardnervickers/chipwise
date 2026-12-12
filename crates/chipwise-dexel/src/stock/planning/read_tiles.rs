//! Native ray pages on which a local material read depends.

use super::{Grid, PlanningStock, Point, axes, same_material};
use crate::stock::replay_vec::PAGE_LEN;
use std::sync::Arc;

/// A set of projected ray pages on the immutable grid of its recording stock.
/// The proof succeeds when both stocks hold the same material on every page.
#[derive(Clone)]
pub struct RayTileReads {
    grid: Grid,
    // One bit per 64-ray page. Even a footprint covering two million
    // planning rays needs under 4 KiB of page bits.
    pages: [Vec<u64>; 3],
}

impl RayTileReads {
    pub fn new(stock: &PlanningStock) -> Self {
        Self {
            grid: stock.stock.grid,
            pages: Default::default(),
        }
    }

    /// Allocated words for the three page bitsets, including spare capacity.
    pub fn bitset_bytes(&self) -> usize {
        self.pages
            .iter()
            .map(|words| words.capacity() * size_of::<u64>())
            .sum()
    }

    /// Include all three projected ray families through a closed query box.
    /// Infinite bounds allow an entire Cartesian column. A point outside the
    /// half-open grid reads only its bounds.
    pub fn include_box(&mut self, low: Point, high: Point) -> bool {
        let grid = self.grid;
        if (0..3).any(|i| low[i].is_nan() || high[i].is_nan() || low[i] > high[i]) {
            return false;
        }
        if (0..3).any(|i| low[i] >= grid.max[i] || high[i] < grid.min[i]) {
            return true;
        }
        let first = grid.coord_index(low);
        let last = grid.coord_index(high);
        for axis in 0..3 {
            let (u, v) = axes(axis);
            for row in first[v]..=last[v] {
                let base = row * grid.dims[u];
                let start = (base + first[u]) / PAGE_LEN;
                let end = (base + last[u]) / PAGE_LEN;
                let bits = &mut self.pages[axis];
                if bits.len() <= end / 64 {
                    bits.resize(end / 64 + 1, 0);
                }
                for page in start..=end {
                    bits[page / 64] |= 1 << (page % 64);
                }
            }
        }
        true
    }

    /// No pages, on the same grid.
    pub fn unread(&self) -> Self {
        Self {
            grid: self.grid,
            pages: Default::default(),
        }
    }

    /// Add the pages of another footprint on the same grid. False, adding
    /// nothing, for a footprint on another grid.
    pub fn include(&mut self, other: &Self) -> bool {
        let same = self.grid.dims == other.grid.dims
            && [self.grid.min, self.grid.max, self.grid.pitch].map(|p| p.map(f64::to_bits))
                == [other.grid.min, other.grid.max, other.grid.pitch].map(|p| p.map(f64::to_bits));
        if same {
            for (mine, theirs) in self.pages.iter_mut().zip(&other.pages) {
                if mine.len() < theirs.len() {
                    mine.resize(theirs.len(), 0);
                }
                for (word, bits) in mine.iter_mut().zip(theirs) {
                    *word |= bits;
                }
            }
        }
        same
    }

    /// Whether every page read holds the same material in both stocks: the
    /// same shared page, or rays whose envelopes and live and removed runs
    /// are the same bits ([super::material_runs]), which is all a read with
    /// a known footprint sees of them. Comparing live Arcs first avoids both
    /// ancestry assumptions and address reuse after a snapshot is dropped,
    /// and the content of a page is compared only when the stocks are
    /// different branches, so the cost grows with the pages read.
    pub fn unchanged_between(&self, recorded: &PlanningStock, candidate: &PlanningStock) -> bool {
        let same_grid = |grid: Grid| {
            self.grid.dims == grid.dims
                && self.grid.min.map(f64::to_bits) == grid.min.map(f64::to_bits)
                && self.grid.max.map(f64::to_bits) == grid.max.map(f64::to_bits)
                && self.grid.pitch.map(f64::to_bits) == grid.pitch.map(f64::to_bits)
        };
        same_grid(recorded.stock.grid)
            && same_grid(candidate.stock.grid)
            && self.pages.iter().enumerate().all(|(axis, pages)| {
                pages.iter().enumerate().all(|(word, &bits)| {
                    let mut pending = bits;
                    while pending != 0 {
                        let page = 64 * word + pending.trailing_zeros() as usize;
                        let (a, b) = (&recorded.stock.rays[axis], &candidate.stock.rays[axis]);
                        let same = match a.page(page).zip(b.page(page)) {
                            Some((a, b)) if Arc::ptr_eq(a, b) => true,
                            _ => {
                                let rays = page * PAGE_LEN..((page + 1) * PAGE_LEN).min(a.len());
                                a.len() == b.len()
                                    && rays.into_iter().all(|ray| same_material(&a[ray], &b[ray]))
                            }
                        };
                        if !same {
                            return false;
                        }
                        pending &= pending - 1;
                    }
                    true
                })
            })
    }
}
