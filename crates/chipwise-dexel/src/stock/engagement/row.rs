//! Point contact at the centres of a row on a new sampling lattice.
//! Use the original blank, then the swept tools at the actual sample points.
//! Only mesh seeds and remounts need dexel votes for the original support.

use super::{EngagementIndex, LEAF_SIZE, Material, Point, inside};
use crate::stock::{Grid, StockShape};
use chipwise_geom::array::{dot, scale, sub};

impl EngagementIndex<'_> {
    fn starts_solid(&self, point: Point) -> bool {
        match self.stock.initial_shape {
            Some(StockShape::Box { min, max }) => inside(point, min, max),
            Some(StockShape::Cylinder { start, end, radius }) => {
                let axis = sub(end, start);
                let offset = sub(point, start);
                let t = dot(offset, axis) / dot(axis, axis);
                let radial = sub(offset, scale(axis, t));
                (0.0..=1.0).contains(&t) && dot(radial, radial) <= radius * radius
            }
            None => self.in_blank(point),
        }
    }

    /// Re-sample a line of the replay at fixed Y and Z. Point queries
    /// share a chronological tree walk, but each owns its first contact.
    pub fn sample_row(&self, grid: Grid, y: usize, z: usize) -> Vec<Material> {
        let mut out = vec![Material::Air; grid.dims[0]];
        let origin = [0., grid.coordinate(1, y), grid.coordinate(2, z)];
        for (i, cells) in out.chunks_mut(64).enumerate() {
            let mut row = Row {
                grid,
                origin,
                first: i * 64,
                live: 0,
                cells,
            };
            for x in 0..row.cells.len() {
                if self.starts_solid(row.point(x)) {
                    row.live |= 1 << x;
                    row.cells[x] = Material::Stock;
                }
            }
            row.visit(self, 1);
        }
        out
    }
}

struct Row<'a> {
    grid: Grid,
    origin: Point,
    first: usize,
    live: u64,
    cells: &'a mut [Material],
}

impl Row<'_> {
    fn point(&self, i: usize) -> Point {
        [
            self.grid.coordinate(0, self.first + i),
            self.origin[1],
            self.origin[2],
        ]
    }

    // Clip to the cells containing the limits, including both end cells.
    // Exact membership is resolved below, never by the mask.
    fn overlap(&self, min: Point, max: Point) -> u64 {
        if self.live == 0
            || self.origin[1] < min[1]
            || self.origin[1] > max[1]
            || self.origin[2] < min[2]
            || self.origin[2] > max[2]
        {
            return 0;
        }
        self.mask(min[0], max[0])
    }

    fn mask(&self, lo: f64, hi: f64) -> u64 {
        let coord = |x: f64| ((x - self.grid.min[0]) / self.grid.pitch[0]) as usize;
        let low = coord(lo).saturating_sub(self.first);
        let high = coord(hi);
        if low >= 64 || high < self.first {
            return 0;
        }
        self.live & (u64::MAX << low) & (u64::MAX >> (63 - (high - self.first).min(63)))
    }

    fn visit(&mut self, index: &EngagementIndex<'_>, node: usize) {
        let bounds = index.nodes[node];
        if self.overlap(bounds.min, bounds.max) == 0 {
            return;
        }
        let leaves = index.nodes.len() / 2;
        if node < leaves {
            self.visit(index, node * 2);
            self.visit(index, node * 2 + 1);
            return;
        }
        let first = (node - leaves) * LEAF_SIZE;
        let sweeps = &index.stock.sweeps;
        for i in first..(first + LEAF_SIZE).min(sweeps.len()) {
            let sweep = &sweeps[i].sweep;
            let mut mask = self.overlap(sweep.min, sweep.max);
            if mask == 0 {
                continue;
            }
            let Some(span) = sweep.row_bounds(self.origin[1], self.origin[2]) else {
                continue;
            };
            mask &= self.mask(span.low, span.high);
            while mask != 0 {
                let x = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let point = self.point(x);
                if span.low <= point[0]
                    && point[0] <= span.high
                    && inside(point, sweep.min, sweep.max)
                    && sweep.probe_contact(point).is_some()
                {
                    self.cells[x] = Material::Removed {
                        source: i as u32,
                        point,
                    };
                    self.live &= !(1 << x);
                }
            }
        }
    }
}
