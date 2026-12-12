//! Bounds for Cartesian queries. The exact search reads cross rays at the
//! query's transverse coordinates, so a single height at the column centre
//! cannot answer every question that maps into that column.
use super::tiles::{COLUMN_SIDE, RayChanges, TileStore};
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

const UNKNOWN: u64 = u64::MAX;
const EMPTY: u64 = u64::MAX - 1;
const NO_WITNESS: usize = u16::MAX as usize;
const _: () = assert!(MAX_AXIS_CELLS < NO_WITNESS);

/// Each tile depends on its own axial rays and the two strips of cross rays
/// passing through its columns at every axial depth, including the support
/// cell in the plane-contact rule. The grid stays fixed across continuation.
pub(super) struct Columns {
    axis: usize,
    tiles_across: usize,
    tiles: TileStore<ColumnTile>,
    /// For each tile, the same tile of the nearest stock this one was cut
    /// from that computed it from other rays. A cut only removes stock, so
    /// a column here reaches no farther than that stock's column did, and
    /// its bounds limit the search for this one (see [reach::reach]). A
    /// deep column whose rays changed elsewhere is then found again in a
    /// step or two, where the whole search reads every cell of air above it.
    earlier: Vec<Option<Arc<OnceLock<ColumnTile>>>>,
    extent: OnceLock<Option<[usize; 2]>>,
}

struct ColumnTile {
    cells: Box<[AtomicU64]>,
    extent: OnceLock<Option<[usize; 2]>>,
}

impl Columns {
    pub(super) fn new(grid: Grid, axis: usize) -> Self {
        let (u, v) = axes(axis);
        let tiles_across = grid.dims[u].div_ceil(COLUMN_SIDE);
        let tiles = tiles_across * grid.dims[v].div_ceil(COLUMN_SIDE);
        Self {
            axis,
            tiles_across,
            tiles: TileStore::new(tiles),
            earlier: vec![None; tiles],
            extent: OnceLock::new(),
        }
    }

    pub(super) fn successor(&self, changes: &RayChanges) -> Self {
        let dirty = |tile: usize| {
            changes.column_tile_dirty(
                self.axis,
                tile % self.tiles_across,
                tile / self.tiles_across,
            )
        };
        Self {
            axis: self.axis,
            tiles_across: self.tiles_across,
            extent: OnceLock::new(),
            earlier: self
                .earlier
                .iter()
                .enumerate()
                .map(|(tile, earlier)| {
                    if dirty(tile) && self.tiles.get(tile).is_some() {
                        Some(self.tiles.slot(tile))
                    } else {
                        earlier.clone()
                    }
                })
                .collect(),
            tiles: self.tiles.successor(dirty),
        }
    }

    pub(super) fn bounds(&self, sim: &SweptStock, [iu, iv]: [usize; 2]) -> Option<Bounds> {
        let tile = iu / COLUMN_SIDE + self.tiles_across * (iv / COLUMN_SIDE);
        let cell = iu % COLUMN_SIDE + COLUMN_SIDE * (iv % COLUMN_SIDE);
        let slot = &self.tile(tile).cells[cell];
        let mut bits = slot.load(Ordering::Relaxed);
        if bits == UNKNOWN {
            // All snapshots sharing a slot have identical input rays. Racing
            // readers publish the same complete value in one atomic store.
            bits = match self.earlier(tile, cell) {
                // A column with no stock before the cut has none after it.
                Some(EMPTY) => EMPTY,
                earlier => {
                    let within = earlier.map(Bounds::unpack).map(|b| [b.low, b.high]);
                    Bounds::compute(sim, self.axis, [iu, iv], within).map_or(EMPTY, Bounds::pack)
                }
            };
            slot.store(bits, Ordering::Relaxed);
        }
        (bits != EMPTY).then(|| Bounds::unpack(bits))
    }

    /// The packed bounds an earlier stock computed for this column, if any.
    fn earlier(&self, tile: usize, cell: usize) -> Option<u64> {
        let bits = self.earlier[tile].as_ref()?.get()?.cells[cell].load(Ordering::Relaxed);
        (bits != UNKNOWN).then_some(bits)
    }

    fn tile(&self, index: usize) -> &ColumnTile {
        self.tiles.get_or_init(index, || ColumnTile {
            cells: (0..COLUMN_SIDE * COLUMN_SIDE)
                .map(|_| AtomicU64::new(UNKNOWN))
                .collect(),
            extent: OnceLock::new(),
        })
    }

    /// Project a closed rectangle onto native column tiles. A tile crossing
    /// the edge of the requested rectangle is included in full. Cold summaries
    /// stop at the first column which could hold material above the plane.
    fn empty_above(
        &self,
        sim: &SweptStock,
        min: Point,
        max: Point,
        sign: f64,
        mut budget: usize,
    ) -> bool {
        let grid = sim.grid;
        let axis = self.axis;
        let (u, v) = axes(axis);
        if [u, v]
            .iter()
            .any(|&a| max[a] < grid.min[a] || min[a] >= grid.max[a])
        {
            return true;
        }
        // Use the most conservative plane in the rectangle.
        let plane = if sign > 0.0 { min[axis] } else { max[axis] };
        let below = |extent: Option<[usize; 2]>| {
            extent.is_none_or(|[low, high]| {
                if sign > 0.0 {
                    cell_edge(grid, axis, high + 1) < plane
                } else {
                    cell_edge(grid, axis, low) > plane
                }
            })
        };
        if self.extent.get().is_some_and(|&e| below(e)) {
            return true;
        }
        let first = grid.coord_index(min).map(|i| i / COLUMN_SIDE);
        let last = grid.coord_index(max).map(|i| i / COLUMN_SIDE);
        let mut extent = None;
        for tv in first[v]..=last[v] {
            for tu in first[u]..=last[u] {
                let tile = self.tile(tu + self.tiles_across * tv);
                let tile_extent = if let Some(&known) = tile.extent.get() {
                    if !below(known) {
                        return false;
                    }
                    known
                } else {
                    let rows = tv * COLUMN_SIDE..((tv + 1) * COLUMN_SIDE).min(grid.dims[v]);
                    let cols = tu * COLUMN_SIDE..((tu + 1) * COLUMN_SIDE).min(grid.dims[u]);
                    let Some(left) = budget.checked_sub(rows.len() * cols.len()) else {
                        return false;
                    };
                    budget = left;
                    let mut local = None;
                    for iv in rows {
                        for iu in cols.clone() {
                            let bounds = self.bounds(sim, [iu, iv]).map(|b| [b.low, b.high]);
                            if !below(bounds) {
                                return false;
                            }
                            extend(&mut local, bounds);
                        }
                    }
                    // Every column was visited. Racing builders agree.
                    let _ = tile.extent.set(local);
                    local
                };
                extend(&mut extent, tile_extent);
            }
        }
        if [u, v]
            .iter()
            .all(|&a| first[a] == 0 && last[a] == (grid.dims[a] - 1) / COLUMN_SIDE)
        {
            let _ = self.extent.set(extent);
        }
        true
    }
}

fn extend(extent: &mut Option<[usize; 2]>, add: Option<[usize; 2]>) {
    if let Some([low, high]) = add {
        let [old_low, old_high] = extent.unwrap_or([low, high]);
        *extent = Some([old_low.min(low), old_high.max(high)]);
    }
}

fn cell_edge(grid: Grid, axis: usize, cell: usize) -> f64 {
    if cell == grid.dims[axis] {
        grid.max[axis]
    } else {
        grid.min[axis] + grid.pitch[axis] * cell as f64
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Bounds {
    pub(super) low: usize,
    pub(super) high: usize,
    // A cell whose two cross rays are uncut for every transverse origin.
    // When the query plane is strictly on its near side it witnesses material.
    bottom: usize,
    top: usize,
}

impl Bounds {
    /// The bounds of a column, searched for only `within` the cells that the
    /// column of an earlier stock reached, when one is known.
    fn compute(
        sim: &SweptStock,
        axis: usize,
        [iu, iv]: [usize; 2],
        within: Option<[usize; 2]>,
    ) -> Option<Self> {
        let [low, high] = reach::reach(sim, axis, [iu, iv], within)?.map(|v| v as usize);
        let grid = sim.grid;
        let (u, v) = axes(axis);
        let full = |cell| {
            covers_cell(&sim.rays[u][iv + grid.dims[v] * cell], grid, u, iu)
                && covers_cell(&sim.rays[v][cell + grid.dims[axis] * iu], grid, v, iv)
        };
        // The reach envelope includes a one-cell margin. Look just inside
        // each end for a cheap witness. Missing one only costs a search.
        let bottom = (low..=high)
            .take(3)
            .find(|&c| full(c))
            .unwrap_or(NO_WITNESS);
        let top = (low..=high)
            .rev()
            .take(3)
            .find(|&c| full(c))
            .unwrap_or(NO_WITNESS);
        Some(Self {
            low,
            high,
            bottom,
            top,
        })
    }

    fn pack(self) -> u64 {
        let mut bits = 0;
        for cell in [self.top, self.bottom, self.high, self.low] {
            bits = (bits << 16) | cell as u64;
        }
        bits
    }

    fn unpack(bits: u64) -> Self {
        let cell = |shift: u32| ((bits >> shift) as u16) as usize;
        Self {
            low: cell(0),
            high: cell(16),
            bottom: cell(32),
            top: cell(48),
        }
    }

    fn above(&self, grid: Grid, plane: f64, axis: usize, sign: f64) -> Option<bool> {
        let edge = |cell| cell_edge(grid, axis, cell);
        if sign > 0.0 {
            if edge(self.high + 1) < plane {
                return Some(false);
            }
            if self.top != NO_WITNESS && edge(self.top) > plane {
                return Some(true);
            }
        } else {
            if edge(self.low) > plane {
                return Some(false);
            }
            if self.bottom != NO_WITNESS && edge(self.bottom + 1) < plane {
                return Some(true);
            }
        }
        None
    }
}

/// An uncut interval covers every in-grid coordinate mapped to this cell.
/// Compare indices using the query's own quantization. A boundary shared
/// by two intervals belongs to the earlier interval.
fn covers_cell(ray: &Ray, grid: Grid, axis: usize, cell: usize) -> bool {
    let Some(hit) = ray.interval_at(grid.coordinate(axis, cell)) else {
        return false;
    };
    if hit.source != UNCUT {
        return false;
    }
    let index =
        |x: f64| (((x - grid.min[axis]) / grid.pitch[axis]) as usize).min(grid.dims[axis] - 1);
    let covers_low = hit.range.low < grid.min[axis]
        || index(hit.range.low) < cell
        || (hit.range.low == grid.min[axis] && current_vote(ray, grid.min[axis]) == Some(true));
    covers_low && (hit.range.high >= grid.max[axis] || index(hit.range.high) > cell)
}

impl PlanningStock {
    /// Certify that no Cartesian column through this closed rectangle has
    /// material beyond its plane. A false answer requests exact sampling.
    pub fn empty_columns_above(
        &self,
        axis: usize,
        sign: f64,
        min: Point,
        max: Point,
        samples: usize,
    ) -> bool {
        if axis >= 3
            || !matches!(sign, -1.0 | 1.0)
            || (0..3).any(|a| !min[a].is_finite() || !max[a].is_finite() || min[a] > max[a])
        {
            return false;
        }
        self.columns[axis]
            .get_or_init(|| Columns::new(self.stock.grid, axis))
            .empty_above(&self.stock, min, max, sign, samples)
    }

    pub(super) fn column_bounds(&self, axis: usize, column: [usize; 2]) -> Option<Bounds> {
        self.columns[axis]
            .get_or_init(|| Columns::new(self.stock.grid, axis))
            .bounds(&self.stock, column)
    }

    pub(super) fn cartesian_above(&self, origin: Point, axis: usize, sign: f64) -> bool {
        let grid = self.stock.grid;
        let (u, v) = axes(axis);
        if [u, v]
            .into_iter()
            .any(|a| origin[a] < grid.min[a] || origin[a] >= grid.max[a])
        {
            return false;
        }
        let indices = grid.coord_index(origin);
        let Some(bounds) = self.column_bounds(axis, [indices[u], indices[v]]) else {
            return false;
        };
        bounds
            .above(grid, origin[axis], axis, sign)
            .unwrap_or_else(|| self.column_height(origin, axis, sign, true, true).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(stock: &PlanningStock, seed: &mut u64) -> [usize; 3] {
        let grid = stock.stock.grid;
        let mut cases = [0; 3];
        for axis in 0..3 {
            let (u, v) = axes(axis);
            for _ in 0..320 {
                let indices = std::array::from_fn::<_, 3, _>(|a| {
                    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    (*seed >> 32) as usize % grid.dims[a]
                });
                let column = [indices[u], indices[v]];
                let summary = stock.column_bounds(axis, column);
                assert_eq!(summary, Bounds::compute(&stock.stock, axis, column, None));
                let origins = [0.0, 0.15, 0.5, 0.95].map(|fraction| {
                    std::array::from_fn::<_, 3, _>(|a| {
                        grid.min[a] + (indices[a] as f64 + fraction) * grid.pitch[a]
                    })
                });
                for point in origins {
                    // Both sides of a representable plane boundary, and the
                    // boundary itself. Each exact search ignores cached reach.
                    for depth in [point[axis], point[axis].next_down(), point[axis].next_up()] {
                        let mut origin = point;
                        origin[axis] = depth;
                        for sign in [-1., 1.] {
                            let expected = stock
                                .column_height(origin, axis, sign, true, false)
                                .is_some();
                            assert_eq!(
                                stock.cartesian_above(origin, axis, sign),
                                expected,
                                "axis={axis} origin={origin:?} sign={sign}"
                            );
                            match summary
                                .as_ref()
                                .and_then(|b| b.above(grid, depth, axis, sign))
                            {
                                Some(true) => cases[0] += 1,
                                Some(false) => cases[1] += 1,
                                None => cases[2] += 1,
                            }
                        }
                    }
                }
            }
        }
        cases
    }

    /// Compare the bounds a stock keeps for every one of its columns with a
    /// search of the whole column. Returns how many columns were searched
    /// only within the bounds an earlier stock kept, how many of those came
    /// out with other bounds, and how many that stock had found empty.
    fn kept_like_searched(stock: &PlanningStock) -> [usize; 3] {
        let sim = &stock.stock;
        let grid = sim.grid;
        let mut counts = [0; 3];
        for axis in 0..3 {
            let (u, v) = axes(axis);
            for iv in 0..grid.dims[v] {
                for iu in 0..grid.dims[u] {
                    let kept = stock.column_bounds(axis, [iu, iv]);
                    let searched = Bounds::compute(sim, axis, [iu, iv], None);
                    assert_eq!(kept, searched, "axis {axis} column {iu} {iv}");
                    let columns = stock.columns[axis].get().expect("columns");
                    let tile = iu / COLUMN_SIDE + columns.tiles_across * (iv / COLUMN_SIDE);
                    let cell = iu % COLUMN_SIDE + COLUMN_SIDE * (iv % COLUMN_SIDE);
                    if let Some(earlier) = columns.earlier(tile, cell) {
                        counts[0] += 1;
                        counts[1] += usize::from(earlier != kept.map_or(EMPTY, Bounds::pack));
                        counts[2] += usize::from(earlier == EMPTY);
                    }
                }
            }
        }
        counts
    }

    /// A pocket cut down three levels, a comb of slots, a slot through the
    /// plate and a pass over them all, each cut made after every column of
    /// the stock before it was read. Every column is then searched only
    /// within the reach the earlier stock kept for it, and holds the bounds
    /// a search of the whole column finds: over the pocket, where the reach
    /// drops a level at a time; beside the comb, whose rays along X stand in
    /// eight pieces and keep no slots; and in the through slot, which is
    /// empty from then on.
    #[test]
    fn columns_searched_within_an_earlier_reach_match_whole_searches() {
        let shape = StockShape::Box {
            min: [0.; 3],
            max: [20., 12., 6.],
        };
        let settings = Settings {
            spacing: Some(0.25),
            ..Settings::default()
        };
        let slabs = BTreeMap::from([(
            1,
            vec![ProfileSlab {
                z: [0., 8.],
                radius: SlabRadius::Linear {
                    low: 0.6,
                    high: 0.6,
                },
                component: Component::Cutter,
            }],
        )]);
        let pocket = |z: f64| {
            (0..4)
                .map(|i| {
                    let y = 8.5 + 0.5 * i as f64;
                    ([4., y, z], [16., y, z])
                })
                .collect::<Vec<_>>()
        };
        let comb = (0..7)
            .map(|i| {
                let x = 2. + 2.5 * i as f64;
                ([x, -1., 2.], [x, 7., 2.])
            })
            .collect();
        let cuts: [Vec<(Point, Point)>; 6] = [
            pocket(4.5),
            pocket(3.),
            pocket(1.5),
            comb,
            vec![([-1., 3.5, -1.], [21., 3.5, -1.])],
            vec![([-1., 5.5, 5.], [21., 5.5, 5.])],
        ];
        let mut stock = sweep(&[], shape, &slabs, settings, None).unwrap().stock;
        assert_eq!(kept_like_searched(&stock), [0; 3]);
        let mut line = 0;
        let mut counts = [0; 3];
        for (step, cuts) in cuts.into_iter().enumerate() {
            let moves: Vec<_> = cuts
                .into_iter()
                .map(|(from, to)| {
                    line += 1;
                    let pose = |tip| Pose {
                        tip,
                        axis: [0., 0., 1.],
                    };
                    PoseMove {
                        from: pose(from),
                        to: pose(to),
                        rapid: false,
                        tool: Some(1),
                        op: Some(step),
                        line,
                        t0: line as f64,
                        t1: (line + 1) as f64,
                    }
                })
                .collect();
            // The sparse replay of a prepared audit and the dense one of an
            // operation's commit both hand the bounds on.
            stock = if step % 2 == 0 {
                sweep_prepared_with_cutting_inset(&moves, shape, &slabs, settings, &stock, Some(0.))
            } else {
                sweep(&moves, shape, &slabs, settings, Some(&stock))
            }
            .unwrap()
            .stock;
            for (sum, n) in counts.iter_mut().zip(kept_like_searched(&stock)) {
                *sum += n;
            }
        }
        let mut rays = stock.stock.rays.iter().flat_map(|rays| rays.iter());
        assert!(
            rays.any(|ray| ray.material.is_some() && ray.live_check == LiveCheck::Search),
            "no ray searched for its stock"
        );
        let [bounded, moved, empty] = counts;
        assert!(
            bounded > 10_000 && moved > 1_000 && empty > 100,
            "{bounded} columns searched within earlier bounds, {moved} moved, {empty} empty"
        );
    }

    #[test]
    fn level_bounds_skip_empty_tiles_across_facing_cuts() {
        let shape = StockShape::Box {
            min: [0.; 3],
            max: [12., 12., 8.],
        };
        let settings = Settings {
            spacing: Some(0.25),
            ..Settings::default()
        };
        let slabs = BTreeMap::from([(
            1,
            vec![ProfileSlab {
                z: [0., 4.],
                radius: SlabRadius::Linear {
                    low: 3.5,
                    high: 3.5,
                },
                component: Component::Cutter,
            }],
        )]);
        let blank = sweep(&[], shape, &slabs, settings, None).unwrap().stock;
        let face = |stock: &PlanningStock, y: f64, i: usize| {
            let pose = |x| Pose {
                tip: [x, y, 5.],
                axis: [0., 0., 1.],
            };
            let motion = PoseMove {
                from: pose(-4.),
                to: pose(16.),
                rapid: false,
                tool: Some(1),
                op: Some(i),
                line: i,
                t0: i as f64,
                t1: (i + 1) as f64,
            };
            sweep_prepared_with_cutting_inset(&[motion], shape, &slabs, settings, stock, Some(0.))
                .unwrap()
                .stock
        };
        let partial = face(&blank, 2., 0);
        let min = [0., 0., 6.5];
        let clip = [3.99, 3.99, 6.5];
        let full = [12., 12., 6.5];
        assert!(!partial.empty_columns_above(2, 1., min, clip, 1)); // cold tile, tiny sample budget
        assert!(partial.empty_columns_above(2, 1., min, clip, 256));
        assert!(partial.empty_columns_above(2, 1., min, clip, 0)); // hot tile
        assert!(!partial.empty_columns_above(2, 1., min, full, 4096)); // still material in later rows
        let second = face(&partial, 7., 1);
        let final_stock = face(&second, 10.5, 2);
        assert!(final_stock.empty_columns_above(2, 1., min, full, 4096));
        // A second empty level reads the snapshot root even with a zero budget.
        assert!(final_stock.empty_columns_above(2, 1., [0., 0., 6.1], [12., 12., 6.1], 0));
        assert!(!final_stock.empty_columns_above(2, -1., min, full, 4096));
        assert!(!partial.empty_columns_above(2, 1., min, full, 4096));
        for y in 0..96 {
            for x in 0..96 {
                let origin = [(x as f64 + 0.3) / 8., (y as f64 + 0.7) / 8., 6.5];
                assert!(
                    final_stock
                        .column_height(origin, 2, 1., true, false)
                        .is_none()
                );
                if origin[0] <= clip[0] && origin[1] <= clip[1] {
                    assert!(partial.column_height(origin, 2, 1., true, false).is_none());
                }
            }
        }
    }

    #[test]
    fn column_bounds_after_mixed_commits_match_fresh_searches() {
        let shapes = [
            StockShape::Box {
                min: [-4.0, -3.0, -2.0],
                max: [5.0, 5.5, 3.0],
            },
            StockShape::Cylinder {
                start: [-4.1, 0.7, 0.3],
                end: [5.2, 1.7, 0.7],
                radius: 3.26,
            },
        ];
        for shape in shapes {
            check_commits(shape);
        }
    }

    fn check_commits(shape: StockShape) {
        let settings = Settings {
            spacing: Some(0.25),
            ..Settings::default()
        };
        let slabs = BTreeMap::from([(
            1,
            vec![ProfileSlab {
                z: [0., 4.],
                radius: SlabRadius::Linear {
                    low: 0.68,
                    high: 0.68,
                },
                component: Component::Cutter,
            }],
        )]);
        let blank = sweep(&[], shape, &slabs, settings, None).unwrap().stock;
        let mut seed = 0x594a947a93df7831u64;
        let mut stocks = vec![blank];
        let mut cases = [0; 3];
        let mut bounded = 0;
        for index in 0..12 {
            // Fork from a retained predecessor, mix dense and sparse updates,
            // and keep the parent's initialized entries alive for later reads.
            let parent = if index == 7 {
                &stocks[2]
            } else {
                stocks.last().unwrap()
            };
            // Vary transverse position and depth while keeping every move finite.
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let y = -2.5 + (seed >> 32) as f64 / u32::MAX as f64 * 7.5;
            let z = -1.6 + (index % 5) as f64 * 0.65;
            let pose = |x| Pose {
                tip: [x, y, z],
                axis: [0., 0., 1.],
            };
            let move_ = PoseMove {
                from: pose(-4.2),
                to: pose(3.),
                rapid: false,
                tool: Some(1),
                op: Some(index),
                line: index,
                t0: index as f64,
                t1: (index + 1) as f64,
            };
            let next = if index % 3 == 0 {
                sweep(&[move_], shape, &slabs, settings, Some(parent))
            } else {
                sweep_prepared_with_cutting_inset(
                    &[move_],
                    shape,
                    &slabs,
                    settings,
                    parent,
                    Some(0.),
                )
            }
            .unwrap()
            .stock;
            for (sum, n) in cases.iter_mut().zip(check(&next, &mut seed)) {
                *sum += n;
            }
            // Every other stock has all of its columns read. They are
            // searched within the few bounds the stock before it read, or
            // those of the stock before that, and the fork's within those
            // of the stock it forked from.
            if index % 2 == 1 {
                bounded += kept_like_searched(&next)[0];
            }
            stocks.push(next);
        }
        for parent in [&stocks[0], &stocks[2], &stocks[6]] {
            check(parent, &mut seed);
        }
        assert!(
            cases.iter().all(|&n| n > 50),
            "true, false and fallback: {cases:?}"
        );
        assert!(
            bounded > 1000,
            "{bounded} columns searched within earlier bounds"
        );
    }
}
