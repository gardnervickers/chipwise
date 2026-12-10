//! Native ray pages on which a local material read depends.

use super::{Grid, PlanningStock, Point, axes};
use crate::stock::replay_vec::PAGE_LEN;
use std::sync::Arc;

/// A set of projected ray pages on the immutable grid of its recording stock.
/// Both stocks must still own the exact same pages for the proof to succeed.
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

    /// Distinct branches may share pages. Comparing their live Arcs avoids
    /// both ancestry assumptions and address reuse after a snapshot is dropped.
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
                        if !recorded.stock.rays[axis]
                            .page(page)
                            .zip(candidate.stock.rays[axis].page(page))
                            .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
                        {
                            return false;
                        }
                        pending &= pending - 1;
                    }
                    true
                })
            })
    }
}
