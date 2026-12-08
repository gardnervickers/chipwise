//! Height of the live stock under a tool footprint.
//!
//! A height read here only proposes where an entry, approach or withdrawal
//! may change from rapid to feed. The stock and scene sweeps still certify
//! every move, so a height field that misses a thin feature costs a
//! fallback rather than a collision.

use std::sync::{Arc, Mutex};

use chipwise_geom::{Aabb2, Aabb3, Point2, Point3, Rigid, Unit3, UnitIn};
use chipwise_stockview::{Grid2, HeightField, PlaneFrame, Region, StockView};

use super::stock::corners;

/// Coarsest and finest sample spacing asked of a height field, in mm.
const PITCH_MM: std::ops::RangeInclusive<f64> = 0.05..=0.5;
/// Largest height field, in cells. A larger stock is sampled more coarsely.
const MAX_CELLS: f64 = 400_000.0;

struct Layer {
    u: Unit3,
    v: Unit3,
    field: Arc<HeightField>,
}

/// Height fields of one stock snapshot along the tool axes that ask for one.
pub(super) struct LiveStock<'a> {
    stock: &'a dyn StockView,
    scope: Aabb3,
    pitch: f64,
    layers: Mutex<Vec<(Unit3, Option<Arc<Layer>>)>>,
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

    fn layer(&self, axis: Unit3) -> Option<Arc<Layer>> {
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

    fn build(&self, axis: Unit3) -> Option<Layer> {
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
        let field = self.stock.heightfield(&frame, grid).ok()?;
        Some(Layer { u, v, field })
    }

    /// Height above `tip`, along `axis`, of the highest stock within `radius`
    /// of the axis line through `tip`. Negative when all of that stock is
    /// below the tip, and negative infinity when there is none. `None` when
    /// this stock has no height field along `axis`.
    pub(super) fn top_over_disc(&self, tip: Point3, axis: Unit3, radius: f64) -> Option<f64> {
        let layer = self.layer(axis)?;
        Some(layer.top(layer.chart(tip), radius) - tip.dot(axis.get()))
    }

    /// As [Self::top_over_disc], but only over samples wholly inside the
    /// disc, so stock just outside its edge does not count.
    pub(super) fn top_inside_disc(&self, tip: Point3, axis: Unit3, radius: f64) -> Option<f64> {
        let layer = self.layer(axis)?;
        let inset = 2.0 * layer.field.grid.pitch().length();
        if radius <= inset {
            return None;
        }
        Some(layer.top(layer.chart(tip), radius - inset) - tip.dot(axis.get()))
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
        let pitch = layer.field.grid.pitch().min_element();
        let steps = (a.distance(b) / radius.max(pitch)).ceil().max(1.0) as usize;
        // Discs a radius apart leave gaps at the sides. Widen them to cover
        // the whole stadium.
        let radius = radius * 1.16;
        let top = (0..=steps)
            .map(|i| layer.top(a.lerp(b, i as f64 / steps as f64), radius))
            .fold(f64::NEG_INFINITY, f64::max);
        Some(top - from.dot(axis.get()))
    }
}

impl Layer {
    fn chart(&self, point: Point3) -> Point2 {
        Point2::new(point.dot(self.u.get()), point.dot(self.v.get()))
    }

    /// Highest sample within `radius` of a chart point, as a coordinate
    /// along the axis. Samples sit at cell centres, so the disc grows by a
    /// cell diagonal.
    fn top(&self, center: Point2, radius: f64) -> f64 {
        let grid = self.field.grid;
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
            return f64::NEG_INFINITY;
        }
        let columns = cell(center.x - reach - min.x, pitch.x, nx)
            ..=cell(center.x + reach - min.x, pitch.x, nx);
        let rows = cell(center.y - reach - min.y, pitch.y, ny)
            ..=cell(center.y + reach - min.y, pitch.y, ny);
        let mut top = f64::NEG_INFINITY;
        for row in rows {
            for column in columns.clone() {
                let Some(at) = grid.center(column, row) else {
                    continue;
                };
                if at.distance_squared(center) <= reach * reach
                    && let Some(height) = self.field.heights_mm[column + nx * row]
                {
                    top = top.max(height);
                }
            }
        }
        top
    }
}
