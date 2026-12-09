//! Height of the live stock under a tool footprint.
//!
//! A height read here only proposes where an entry, approach or withdrawal
//! may change from rapid to feed. The stock and scene sweeps still certify
//! every move, so a height field that misses a thin feature costs a
//! fallback rather than a collision.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use chipwise_geom::{Aabb2, Aabb3, Point2, Point3, Rigid, Unit3, UnitIn};
use chipwise_stockview::{Grid2, HeightField, PlaneFrame, Region, StockView};

use super::stock::corners;

/// Coarsest and finest sample spacing asked of a height field, in mm.
const PITCH_MM: std::ops::RangeInclusive<f64> = 0.05..=0.5;
/// Largest height field, in cells. A larger stock is sampled more coarsely.
const MAX_CELLS: f64 = 400_000.0;
/// Cells along one side of a tile of a height field.
const TILE_CELLS: usize = 32;

/// The height field over the whole scope along one axis, read from the
/// stock a tile at a time as footprints reach it. Every tile is a window of
/// the one grid, so a height is the same whichever tiles have been read.
/// The stock is then asked only about the tiles a footprint touched, and a
/// cut elsewhere leaves every answer it gave as it was.
struct Layer<'a> {
    stock: &'a dyn StockView,
    u: Unit3,
    v: Unit3,
    frame: PlaneFrame,
    grid: Grid2,
    tiles: Mutex<HashMap<[usize; 2], Option<Arc<HeightField>>>>,
}

/// Height fields of one stock snapshot along the tool axes that ask for one.
pub(super) struct LiveStock<'a> {
    stock: &'a dyn StockView,
    scope: Aabb3,
    pitch: f64,
    layers: Mutex<Vec<(Unit3, Option<Arc<Layer<'a>>>)>>,
}

impl<'a> LiveStock<'a> {
    /// `scope` must enclose all material of `stock`. Samples are spaced a
    /// quarter of the cutter radius apart where the stock is small enough.
    pub(super) fn new(stock: &'a dyn StockView, scope: Aabb3, cutter_radius: f64) -> Self {
        Self {
            stock,
            scope,
            pitch: (cutter_radius / 4.0).clamp(*PITCH_MM.start(), *PITCH_MM.end()),
            layers: Mutex::new(Vec::new()),
        }
    }

    fn layer(&self, axis: Unit3) -> Option<Arc<Layer<'a>>> {
        let mut layers = self.layers.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, layer)) = layers.iter().find(|(known, _)| *known == axis) {
            return layer.clone();
        }
        // A simultaneous path would ask for a field per pose.
        if layers.len() >= 8 {
            return None;
        }
        let layer = self.build(axis).map(Arc::new);
        layers.push((axis, layer.clone()));
        layer
    }

    fn build(&self, axis: Unit3) -> Option<Layer<'a>> {
        let (u, v) = axis.any_orthonormal_pair();
        let frame: PlaneFrame = Rigid::from_axes(Point3::ZERO, u, v, 1e-9).ok()?;
        // Heights are measured from the frame plane through the origin,
        // along its normal.
        if frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner().get().dot(axis.get()) < 1.0 - 1e-9 {
            return None;
        }
        let mut domain = Aabb2 {
            min: Point2::splat(f64::INFINITY),
            max: Point2::splat(f64::NEG_INFINITY),
        };
        for corner in corners(self.scope) {
            let p = Point2::new(corner.dot(u.get()), corner.dot(v.get()));
            domain.min = domain.min.min(p);
            domain.max = domain.max.max(p);
        }
        domain.min -= Point2::splat(self.pitch);
        domain.max += Point2::splat(self.pitch);
        let size = domain.extent();
        let pitch = self.pitch.max((size.x * size.y / MAX_CELLS).sqrt());
        let grid = Grid2::from_pitch(domain, pitch).ok()?;
        Some(Layer {
            stock: self.stock,
            u,
            v,
            frame,
            grid,
            tiles: Mutex::default(),
        })
    }

    /// Height above `tip`, along `axis`, of the highest stock within `radius`
    /// of the axis line through `tip`. Negative when all of that stock is
    /// below the tip, and negative infinity when there is none. `None` when
    /// this stock has no height field along `axis`.
    pub(super) fn top_over_disc(&self, tip: Point3, axis: Unit3, radius: f64) -> Option<f64> {
        let layer = self.layer(axis)?;
        Some(layer.top(layer.chart(tip), radius)? - tip.dot(axis.get()))
    }

    /// As [Self::top_over_disc], but only over samples wholly inside the
    /// disc, so stock just outside its edge does not count.
    pub(super) fn top_inside_disc(&self, tip: Point3, axis: Unit3, radius: f64) -> Option<f64> {
        let layer = self.layer(axis)?;
        let inset = 2.0 * layer.grid.pitch().length();
        if radius <= inset {
            return None;
        }
        Some(layer.top(layer.chart(tip), radius - inset)? - tip.dot(axis.get()))
    }

    /// Whether the stock proves a cylinder along one of its own axes empty.
    /// False leaves it unresolved.
    pub(super) fn excludes_axial_cylinder(&self, start: Point3, end: Point3, radius: f64) -> bool {
        let cylinder = Region::Cylinder { start, end, radius };
        self.stock.probe(&cylinder, 0.0).is_clear()
    }

    /// As [Self::top_over_disc] for a disc moved from `from` to `to`,
    /// measured above `from`.
    pub(super) fn top_over_run(
        &self,
        from: Point3,
        to: Point3,
        axis: Unit3,
        radius: f64,
    ) -> Option<f64> {
        let layer = self.layer(axis)?;
        let (a, b) = (layer.chart(from), layer.chart(to));
        let pitch = layer.grid.pitch().min_element();
        let steps = (a.distance(b) / radius.max(pitch)).ceil().max(1.0) as usize;
        // Discs a radius apart leave gaps at the sides. Widen them to cover
        // the whole stadium.
        let radius = radius * 1.16;
        let mut top = f64::NEG_INFINITY;
        for i in 0..=steps {
            top = top.max(layer.top(a.lerp(b, i as f64 / steps as f64), radius)?);
        }
        Some(top - from.dot(axis.get()))
    }
}

impl Layer<'_> {
    fn chart(&self, point: Point3) -> Point2 {
        Point2::new(point.dot(self.u.get()), point.dot(self.v.get()))
    }

    /// The tile holding a cell, read from the stock the first time a cell
    /// in it is asked for. `None` when the stock has no heights there.
    fn tile(&self, tile: [usize; 2]) -> Option<Arc<HeightField>> {
        let tiles = || self.tiles.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(known) = tiles().get(&tile) {
            return known.clone();
        }
        // The stock samples in parallel, so the lock is not held meanwhile.
        // Two readers of one new tile are given the same heights.
        let [nx, ny] = self.grid.dimensions();
        let cells =
            |tile: usize, count: usize| tile * TILE_CELLS..((tile + 1) * TILE_CELLS).min(count);
        let field = self
            .grid
            .window(cells(tile[0], nx), cells(tile[1], ny))
            .ok()
            .and_then(|window| self.stock.heightfield(&self.frame, window).ok());
        tiles().entry(tile).or_insert(field).clone()
    }

    /// Highest sample within `radius` of a chart point, as a coordinate
    /// along the axis. Samples sit at cell centres, so the disc grows by a
    /// cell diagonal. `None` when the stock has no heights for a tile the
    /// disc reaches.
    fn top(&self, center: Point2, radius: f64) -> Option<f64> {
        let grid = self.grid;
        let pitch = grid.pitch();
        let [nx, ny] = grid.dimensions();
        let reach = radius + pitch.length();
        let min = grid.domain().min;
        let cell = |value: f64, pitch: f64, count: usize| {
            ((value / pitch).floor().max(0.0) as usize).min(count - 1)
        };
        if center.x + reach < min.x
            || center.y + reach < min.y
            || center.x - reach > grid.domain().max.x
            || center.y - reach > grid.domain().max.y
        {
            return Some(f64::NEG_INFINITY);
        }
        let columns = cell(center.x - reach - min.x, pitch.x, nx)
            ..=cell(center.x + reach - min.x, pitch.x, nx);
        let rows = cell(center.y - reach - min.y, pitch.y, ny)
            ..=cell(center.y + reach - min.y, pitch.y, ny);
        let mut top = f64::NEG_INFINITY;
        // The tile the last cell was in: neighbouring cells share it.
        let mut held: Option<([usize; 2], Arc<HeightField>)> = None;
        for row in rows {
            for column in columns.clone() {
                let Some(at) = grid.center(column, row) else {
                    continue;
                };
                if at.distance_squared(center) > reach * reach {
                    continue;
                }
                let tile = [column / TILE_CELLS, row / TILE_CELLS];
                if held.as_ref().is_none_or(|(known, _)| *known != tile) {
                    held = Some((tile, self.tile(tile)?));
                }
                let (_, field) = held.as_ref()?;
                let [width, _] = field.grid.dimensions();
                let cell = column % TILE_CELLS + width * (row % TILE_CELLS);
                if let Some(height) = field.heights_mm[cell] {
                    top = top.max(height);
                }
            }
        }
        Some(top)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
    use chipwise_geom::Curve3;
    use chipwise_stockview::{CommitOptions, DexelSettings, DexelStock, StockBlank, ToolTable};
    use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath};

    /// A block with a stepped slot cut across it, so heights differ from
    /// cell to cell.
    fn stepped() -> (Arc<dyn StockView>, Aabb3) {
        let bounds = Aabb3 {
            min: Point3::new(-3.7, 1.3, -10.0),
            max: Point3::new(36.3, 31.3, 0.0),
        };
        let blank = DexelStock::new(
            StockBlank::Box(bounds),
            DexelSettings {
                spacing: Some(0.25),
                finish_tolerance: 0.01,
            },
        )
        .unwrap();
        let tool = ToolId("flat".into());
        let mut tools = ToolTable::new();
        tools.insert(
            tool.clone(),
            Assembly::new(
                Cutter::new(CutterShape::Flat { diameter: 4.0 }, 12.0).unwrap(),
                AssemblyGeometry {
                    stickout: 14.0,
                    shank_diameter: 4.0,
                    neck: None,
                    gauge_length: None,
                    spindle_nose: None,
                },
                None,
            )
            .unwrap(),
        );
        let nodes: Vec<_> = (0..=8)
            .map(|i| {
                let t = f64::from(i);
                Point3::new(-6.0 + 5.5 * t, 6.0 + 2.9 * t, -0.6 * t - 0.3)
            })
            .collect();
        let path = Toolpath {
            op: OpId("steps".into()),
            tool,
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: nodes
                    .windows(2)
                    .map(|ends| Move {
                        curve: Curve3::line(ends[0], ends[1]).unwrap(),
                        kind: MoveKind::Cut,
                        feed: Feed::PerMinute(600.0),
                        tag: Default::default(),
                    })
                    .collect(),
            }],
            tolerance: Default::default(),
        };
        let cut = blank
            .commit(&path, &tools, CommitOptions::default())
            .unwrap();
        (Arc::new(cut), bounds)
    }

    /// The top over a disc as read from one field over the whole grid.
    fn whole_top(grid: Grid2, field: &HeightField, center: Point2, radius: f64) -> f64 {
        let [nx, ny] = grid.dimensions();
        let reach = radius + grid.pitch().length();
        let mut top = f64::NEG_INFINITY;
        for row in 0..ny {
            for column in 0..nx {
                let at = grid.center(column, row).unwrap();
                if at.distance_squared(center) <= reach * reach
                    && let Some(height) = field.heights_mm[column + nx * row]
                {
                    top = top.max(height);
                }
            }
        }
        top
    }

    #[test]
    fn tiles_give_the_heights_of_the_whole_field_and_read_only_where_asked() {
        let (stock, scope) = stepped();
        let live = LiveStock::new(stock.as_ref(), scope, 0.8);
        let layer = live.layer(Unit3::Z).unwrap();
        let [nx, ny] = layer.grid.dimensions();
        assert!(nx > 3 * TILE_CELLS && ny > 3 * TILE_CELLS, "{nx} x {ny}");
        assert!(nx % TILE_CELLS != 0 || ny % TILE_CELLS != 0, "{nx} x {ny}");

        // One small disc reads the tiles it reaches and no others.
        let near = layer.chart(Point3::new(-3.0, 2.0, 0.0));
        assert!(layer.top(near, 0.4).is_some());
        let read = layer.tiles.lock().unwrap().len();
        assert!((1..=4).contains(&read), "{read} tiles for one small disc");

        let whole = stock.heightfield(&layer.frame, layer.grid).unwrap();
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut random = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut seen = std::collections::BTreeSet::new();
        for sample in 0..800 {
            let center = layer.chart(Point3::new(
                -8.0 + 50.0 * random(),
                -3.0 + 40.0 * random(),
                0.0,
            ));
            // Small discs fit inside the slot; large ones span tiles.
            let radius = 0.05 + if sample % 2 == 0 { 1.2 } else { 6.0 } * random();
            let tiled = layer.top(center, radius).unwrap();
            let expected = whole_top(layer.grid, &whole, center, radius);
            assert_eq!(tiled.to_bits(), expected.to_bits(), "{center:?} {radius}");
            seen.insert(tiled.to_bits());
        }
        // Depths along the slot, the uncut top and no stock at all are
        // among the answers.
        assert!(seen.len() > 6, "{} distinct tops", seen.len());
    }
}
