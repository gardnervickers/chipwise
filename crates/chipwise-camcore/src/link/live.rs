//! Height of the live stock under a tool footprint.
//!
//! A height read here only proposes where an entry, approach or withdrawal
//! may change from rapid to feed. The stock and scene sweeps still certify
//! every move, so a height field that misses a thin feature costs a
//! fallback rather than a collision.

use std::sync::{Arc, Mutex};

use chipwise_geom::{Aabb2, Aabb3, Point2, Point3, Rigid, Unit3, UnitIn};
use chipwise_stockview::{Grid2, PlaneFrame, Region, StockView};

use super::stock::corners;

/// Coarsest and finest sample spacing asked of a height field, in mm.
const PITCH_MM: std::ops::RangeInclusive<f64> = 0.05..=0.5;
/// Largest height field, in cells. A larger stock is sampled more coarsely.
const MAX_CELLS: f64 = 400_000.0;

/// One height field grid over the whole scope along one axis. The stock is
/// asked for the top under each footprint on it, so a cut elsewhere leaves
/// every answer it gave as it was.
struct Layer<'a> {
    stock: &'a dyn StockView,
    u: Unit3,
    v: Unit3,
    frame: PlaneFrame,
    grid: Grid2,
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

    /// The strict threshold version of [Self::top_over_disc]. A missing
    /// field cannot establish that the tip is high enough.
    pub(super) fn below_disc(&self, tip: Point3, axis: Unit3, radius: f64, limit: f64) -> bool {
        self.layer(axis).is_some_and(|layer| {
            layer
                .stock
                .top_below(
                    &layer.frame,
                    layer.grid,
                    layer.chart(tip),
                    radius + layer.grid.pitch().length(),
                    tip.dot(axis.get()),
                    limit,
                )
                .unwrap_or(false)
        })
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
        let reach = radius * 1.16 + layer.grid.pitch().length();
        let top = layer
            .stock
            .top_along(&layer.frame, layer.grid, a, b, steps, reach)
            .ok()?
            .unwrap_or(f64::NEG_INFINITY);
        Some(top - from.dot(axis.get()))
    }
}

impl Layer<'_> {
    fn chart(&self, point: Point3) -> Point2 {
        Point2::new(point.dot(self.u.get()), point.dot(self.v.get()))
    }

    /// Highest sample within `radius` of a chart point, as a coordinate
    /// along the axis, and negative infinity when there is none. Samples
    /// sit at cell centres, so the disc grows by a cell diagonal. `None`
    /// when the stock cannot give heights there.
    fn top(&self, center: Point2, radius: f64) -> Option<f64> {
        let reach = radius + self.grid.pitch().length();
        let top = self
            .stock
            .top_within(&self.frame, self.grid, center, reach)
            .ok()?;
        Some(top.unwrap_or(f64::NEG_INFINITY))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
    use chipwise_geom::Curve3;
    use chipwise_stockview::{
        CommitOptions, DexelSettings, DexelStock, HeightField, StockBlank, ToolTable,
    };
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
    fn a_footprint_top_is_the_top_of_the_whole_field_under_it() {
        let (stock, scope) = stepped();
        let live = LiveStock::new(stock.as_ref(), scope, 0.8);
        let layer = live.layer(Unit3::Z).unwrap();
        let [nx, ny] = layer.grid.dimensions();
        // Larger than a tile of the stock's cache, and not a whole number of them.
        assert!(nx > 96 && ny > 96, "{nx} x {ny}");
        assert!(nx % 32 != 0 || ny % 32 != 0, "{nx} x {ny}");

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

    #[test]
    fn a_run_keeps_the_individual_disc_sampling_rule() {
        let (stock, scope) = stepped();
        let live = LiveStock::new(stock.as_ref(), scope, 0.8);
        let layer = live.layer(Unit3::Z).unwrap();
        let whole = stock.heightfield(&layer.frame, layer.grid).unwrap();
        let radius: f64 = 0.6;
        for (from, to) in [
            (Point3::new(-6., 6., -4.), Point3::new(38., 29.2, -4.)),
            (Point3::new(5., 11.8, 1.), Point3::new(7., 12.8, 1.)),
            (Point3::new(-20., 6., 3.), Point3::new(-20., 6., 3.)),
        ] {
            let disc = whole_top(layer.grid, &whole, layer.chart(from), radius) - from.z;
            for limit in [disc, disc + 0.1, 0.] {
                assert_eq!(live.below_disc(from, Unit3::Z, radius, limit), disc < limit);
            }
            let (a, b) = (layer.chart(from), layer.chart(to));
            let n = (a.distance(b) / radius.max(layer.grid.pitch().min_element()))
                .ceil()
                .max(1.) as usize;
            let expected = (0..=n)
                .map(|i| {
                    whole_top(
                        layer.grid,
                        &whole,
                        a.lerp(b, i as f64 / n as f64),
                        radius * 1.16,
                    )
                })
                .fold(f64::NEG_INFINITY, f64::max)
                - from.z;
            let actual = live.top_over_run(from, to, Unit3::Z, radius).unwrap();
            assert_eq!(actual.to_bits(), expected.to_bits());
        }
    }
}
