//! Where along each column of the grid uncut material can be.
//!
//! A point's vote needs an uncut interval on one of its three rays: the
//! axial ray through its column, or a cross ray through its cell. A cell of
//! a column with none of those holds no material wherever in the cell a
//! point is asked about, so a column search can skip it.

use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

/// Not yet worked out for this column.
const UNKNOWN: u64 = u64::MAX;
/// No uncut interval reaches this column.
const NONE: u64 = u64::MAX - 1;

/// For one axis, the lowest and highest cell of each column that an uncut
/// interval reaches, on the column's own ray or on a cross ray through it.
/// Each column is worked out the first time it is asked about.
pub(super) struct ColumnReach {
    axis: usize,
    /// Indexed like the axial rays: `u + dims[u] * v`.
    cells: Vec<AtomicU64>,
}

impl ColumnReach {
    pub(super) fn new(sim: &SweptStock, axis: usize) -> Self {
        let (u, v) = axes(axis);
        let columns = sim.grid.dims[u] * sim.grid.dims[v];
        Self {
            axis,
            cells: (0..columns).map(|_| AtomicU64::new(UNKNOWN)).collect(),
        }
    }

    /// The cells of a column where material can be, lowest and highest, or
    /// `None` when the column holds none.
    pub(super) fn cells(&self, sim: &SweptStock, [iu, iv]: [usize; 2]) -> Option<[usize; 2]> {
        let (u, _) = axes(self.axis);
        let slot = &self.cells[iu + sim.grid.dims[u] * iv];
        let mut known = slot.load(Ordering::Relaxed);
        if known == UNKNOWN {
            // Two readers of a new column work out the same answer.
            known = match reach(sim, self.axis, [iu, iv]) {
                Some([low, high]) => (low as u64) << 32 | high as u64,
                None => NONE,
            };
            slot.store(known, Ordering::Relaxed);
        }
        (known != NONE).then(|| {
            [
                (known >> 32) as usize,
                (known & u64::from(u32::MAX)) as usize,
            ]
        })
    }
}

fn reach(sim: &SweptStock, axis: usize, [iu, iv]: [usize; 2]) -> Option<[u32; 2]> {
    let grid = sim.grid;
    let (u, v) = axes(axis);
    let len = grid.dims[axis];
    // One cell wider on each side, so a boundary on a cell's edge is never
    // missed.
    let cell = |at: f64| {
        let index = ((at - grid.min[axis]) / grid.pitch[axis]).floor();
        if index.is_nan() {
            0
        } else {
            index.clamp(0.0, (len - 1) as f64) as usize
        }
    };
    let around = |along: usize, index: usize| {
        let edge = |index: usize| grid.min[along] + grid.pitch[along] * index as f64;
        Range::new(
            edge(index.saturating_sub(1)),
            edge((index + 2).min(grid.dims[along])),
        )
    };
    let mut low = usize::MAX;
    let mut high = 0;
    for interval in sim.rays[axis][iu + grid.dims[u] * iv]
        .intervals
        .iter()
        .filter(|interval| interval.source == UNCUT)
    {
        low = low.min(cell(interval.range.low).saturating_sub(1));
        high = high.max((cell(interval.range.high) + 1).min(len - 1));
    }
    // A cross ray through cell c of the column: along u at (iv, c), along v
    // at (c, iu). Either with uncut stock beside the column reaches it.
    let (beside_u, beside_v) = (around(u, iu), around(v, iv));
    let crossed = |c: usize| {
        sim.rays[u][iv + grid.dims[v] * c].has_material(beside_u)
            || sim.rays[v][c + len * iu].has_material(beside_v)
    };
    if let Some(first) = (0..low.min(len)).find(|&c| crossed(c)) {
        low = first;
    }
    if low == usize::MAX {
        return None;
    }
    if let Some(last) = (high.max(low) + 1..len).rev().find(|&c| crossed(c)) {
        high = last;
    }
    Some([low as u32, high.max(low) as u32])
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A box cut by flat and tilted passes that leave steps, a through slot
    /// and a pocket, so columns hold material, air and both.
    pub(in crate::stock::planning) fn cut_box() -> PlanningStock {
        let shape = StockShape::Box {
            min: [-4.0, -3.0, -2.0],
            max: [4.0, 3.0, 2.0],
        };
        let settings = Settings {
            spacing: Some(0.25),
            ..Settings::default()
        };
        let slabs = BTreeMap::from([(
            1,
            vec![ProfileSlab {
                z: [0.0, 3.0],
                radius: SlabRadius::Linear {
                    low: 0.6,
                    high: 0.6,
                },
                component: Component::Cutter,
            }],
        )]);
        let cuts = [
            ([-5.0, -1.0, 1.0], [5.0, -1.0, 1.0], [0.0, 0.0, 1.0]),
            ([-5.0, 1.5, -1.0], [5.0, 1.5, -1.0], [0.0, 0.0, 1.0]),
            ([1.0, -4.0, 0.3], [1.0, 4.0, 0.3], [1.0, 0.0, 0.0]),
            ([-2.0, 0.5, 3.0], [-2.0, 0.5, 0.2], [0.0, 0.0, 1.0]),
            ([-1.0, 2.0, 2.5], [2.5, -2.0, 0.7], [0.0, 0.6, 0.8]),
        ];
        let moves: Vec<_> = cuts
            .into_iter()
            .enumerate()
            .map(|(i, (from, to, axis))| PoseMove {
                from: Pose { tip: from, axis },
                to: Pose { tip: to, axis },
                rapid: false,
                tool: Some(1),
                op: Some(i),
                line: i,
                t0: i as f64,
                t1: (i + 1) as f64,
            })
            .collect();
        sweep(&moves, shape, &slabs, settings, None).unwrap().stock
    }

    #[test]
    fn a_column_search_that_skips_unreached_cells_gives_the_same_heights() {
        let stock = cut_box();
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut random = |low: f64, high: f64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            low + (high - low) * ((seed >> 11) as f64 / (1u64 << 53) as f64)
        };
        let (mut found, mut empty) = (0, 0);
        for _ in 0..4000 {
            let origin = [random(-4.5, 4.5), random(-3.5, 3.5), random(-2.5, 2.5)];
            for axis in 0..3 {
                for sign in [1.0, -1.0] {
                    for above_plane in [false, true] {
                        let skipped = stock.column_height(origin, axis, sign, above_plane, true);
                        let searched = stock.column_height(origin, axis, sign, above_plane, false);
                        assert_eq!(
                            skipped.map(f64::to_bits),
                            searched.map(f64::to_bits),
                            "{origin:?} axis {axis} sign {sign} above {above_plane}"
                        );
                        if searched.is_some() {
                            found += 1;
                        } else {
                            empty += 1;
                        }
                    }
                }
            }
        }
        assert!(
            found > 5000 && empty > 5000,
            "{found} heights, {empty} without"
        );
        // Some columns reach only part of the way along their axis.
        let reach = ColumnReach::new(&stock.stock, 2);
        let dims = stock.stock.grid.dims;
        assert!((0..dims[1]).any(|iv| (0..dims[0]).any(|iu| {
            reach
                .cells(&stock.stock, [iu, iv])
                .is_some_and(|[_, high]| high + 2 < dims[2])
        })));
    }
}
