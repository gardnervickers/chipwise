//! Whether a box in any orientation is empty, decided on the native rays.
//!
//! [PlanningStock::excludes_box] answers for a box square to the grid. A
//! tool tilted to the part needs the same answer for a box square to the
//! tool, where the box round it in the grid's frame reaches into stock the
//! tool never meets.

use chipwise_trig::hypot;

use super::{PlanningStock, Point, Range, axes};

/// A box in any orientation. `axes` are orthonormal; the box reaches
/// `half[k]` each way from `center` along `axes[k]`.
#[derive(Clone, Copy, Debug)]
pub struct OrientedBox {
    pub center: Point,
    pub axes: [Point; 3],
    pub half: Point,
}

/// Rays tested in one projection before the answer is left unproved.
const MAX_RAYS: usize = 1 << 18;
const ORTHONORMAL: f64 = 1e-9;

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl OrientedBox {
    fn valid(&self) -> bool {
        let finite = |point: Point| point.into_iter().all(f64::is_finite);
        finite(self.center)
            && finite(self.half)
            && self.half.into_iter().all(|half| half >= 0.0)
            && (0..3).all(|i| {
                finite(self.axes[i])
                    && (0..3).all(|j| {
                        let expected = if i == j { 1.0 } else { 0.0 };
                        (dot(self.axes[i], self.axes[j]) - expected).abs() <= ORTHONORMAL
                    })
            })
    }

    /// How far the box reaches from its centre along a grid axis.
    fn reach(&self, half: Point, axis: usize) -> f64 {
        (0..3).map(|k| self.axes[k][axis].abs() * half[k]).sum()
    }

    /// The part of a grid line along `axis` inside the box with these half
    /// widths, as coordinates along that axis. `origin` is any point of
    /// the line.
    fn clip(&self, half: Point, origin: Point, axis: usize) -> Option<Range> {
        let offset: Point = std::array::from_fn(|i| origin[i] - self.center[i]);
        let mut range = Range::new(f64::NEG_INFINITY, f64::INFINITY);
        for k in 0..3 {
            let along = self.axes[k][axis];
            // The line's own coordinate does not count toward its offset.
            let across = dot(offset, self.axes[k]) - offset[axis] * along;
            // across + (t - center[axis]) * along lies within half[k].
            if along == 0.0 {
                if across.abs() > half[k] {
                    return None;
                }
                continue;
            }
            let a = self.center[axis] + (-half[k] - across) / along;
            let b = self.center[axis] + (half[k] - across) / along;
            range = range.intersect(Range::new(a.min(b), a.max(b)))?;
        }
        (range.low < range.high).then_some(range)
    }
}

impl PlanningStock {
    /// Test whether the box is empty in the ray-vote model. Use
    /// [Self::proof] for clearance over continuous stock.
    ///
    /// A point's material is voted by the three rays at the centre of its
    /// cell, each up to half a cell diagonal away from it. Each ray is
    /// therefore tested over the box grown by that much, which puts on the
    /// ray the height of every point of the box that votes with it. The
    /// count of ray families that must be free of uncut stock is that of
    /// [Self::excludes_box]: two for a rectangular blank, all three
    /// otherwise.
    pub fn excludes_oriented_box(&self, region: OrientedBox) -> bool {
        if !region.valid() {
            return false;
        }
        let sim = &self.stock;
        let grid = sim.grid;
        let scale = region
            .center
            .into_iter()
            .chain(region.half)
            .chain(grid.min)
            .chain(grid.max)
            .map(f64::abs)
            .fold(1.0, f64::max);
        let roundoff = scale * (64.0 * f64::EPSILON);
        let mut needed = if self.box_blank { 2 } else { 3 };
        for axis in 0..3 {
            let (u, v) = axes(axis);
            let grow = hypot(grid.pitch[u], grid.pitch[v]) / 2.0 + roundoff;
            let half = region.half.map(|half| half + grow);
            let low: Point = std::array::from_fn(|i| region.center[i] - region.reach(half, i));
            let high: Point = std::array::from_fn(|i| region.center[i] + region.reach(half, i));
            let outside = (0..3).any(|i| low[i] >= grid.max[i] || high[i] <= grid.min[i]);
            let first = grid.coord_index(low);
            let last = grid.coord_index(high);
            let rays = (last[u] - first[u] + 1) * (last[v] - first[v] + 1);
            let clear = outside
                || rays <= MAX_RAYS
                    && (first[v]..=last[v]).all(|b| {
                        (first[u]..=last[u]).all(|a| {
                            let mut origin = [0.0; 3];
                            origin[u] = grid.coordinate(u, a);
                            origin[v] = grid.coordinate(v, b);
                            region.clip(half, origin, axis).is_none_or(|range| {
                                !sim.rays[axis][a + b * grid.dims[u]].has_material(range)
                            })
                        })
                    });
            if clear {
                needed -= 1;
                if needed == 0 {
                    return true;
                }
            } else if needed > 2 - axis {
                return false;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::OrientedBox;

    const PITCH: f64 = 0.5;

    fn cube() -> StockShape {
        StockShape::Box {
            min: [-10.0; 3],
            max: [10.0; 3],
        }
    }

    fn settings() -> Settings {
        Settings {
            spacing: Some(PITCH),
            ..Settings::default()
        }
    }

    fn uncut() -> PlanningStock {
        sweep(&[], cube(), &BTreeMap::new(), settings(), None)
            .unwrap()
            .stock
    }

    /// The cube with a slot 3 mm wide along X, from z = 4 up.
    fn slotted() -> PlanningStock {
        let slabs = BTreeMap::from([(
            1,
            vec![ProfileSlab {
                z: [0.0, 12.0],
                radius: SlabRadius::Linear {
                    low: 1.5,
                    high: 1.5,
                },
                component: Component::Cutter,
            }],
        )]);
        let cut = PoseMove {
            from: Pose {
                tip: [-14.0, 0.0, 4.0],
                axis: [0.0, 0.0, 1.0],
            },
            to: Pose {
                tip: [14.0, 0.0, 4.0],
                axis: [0.0, 0.0, 1.0],
            },
            rapid: false,
            tool: Some(1),
            op: Some(0),
            line: 1,
            t0: 0.0,
            t1: 1.0,
        };
        sweep(&[cut], cube(), &slabs, settings(), None)
            .unwrap()
            .stock
    }

    /// A plate 12 x 12 x 0.1 turned 30 degrees about X, sloping down toward
    /// +Y, with its centre at this Y and Z.
    fn plate(y: f64, z: f64) -> OrientedBox {
        let (s, c) = (0.5, 0.75_f64.sqrt());
        OrientedBox {
            center: [0.0, y, z],
            axes: [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]],
            half: [6.0, 6.0, 0.05],
        }
    }

    /// The box round a tilted plate, in the grid's frame.
    fn round(region: OrientedBox) -> (Point, Point) {
        let reach = |i: usize| {
            (0..3)
                .map(|k| region.axes[k][i].abs() * region.half[k])
                .sum::<f64>()
        };
        (
            std::array::from_fn(|i| region.center[i] - reach(i)),
            std::array::from_fn(|i| region.center[i] + reach(i)),
        )
    }

    /// A tilted plate passing 2.7 mm outside the cube's upper edge holds no
    /// stock, though the box round it reaches a millimetre into the cube.
    /// Moved until it passes through the edge, it is not proved empty.
    #[test]
    fn a_tilted_plate_beside_an_edge_is_empty_where_the_box_round_it_is_not() {
        let stock = uncut();
        let beside = plate(12.0, 12.0);
        let (low, high) = round(beside);
        assert!(low[1] < 10.0 && low[2] < 10.0, "{low:?}");
        assert!(!stock.excludes_box(low, high));
        assert!(stock.excludes_oriented_box(beside));
        // 0.68 mm outside the edge: still more than half a cell diagonal.
        assert!(stock.excludes_oriented_box(plate(10.5, 10.5)));
        // Closer than the rays can tell, and then through the cube.
        assert!(!stock.excludes_oriented_box(plate(10.1, 10.1)));
        assert!(!stock.excludes_oriented_box(plate(9.5, 9.5)));
    }

    #[test]
    fn a_box_that_is_not_a_box_proves_nothing() {
        let stock = uncut();
        let far = OrientedBox {
            center: [40.0, 0.0, 0.0],
            ..plate(0.0, 0.0)
        };
        assert!(stock.excludes_oriented_box(far));
        let skewed = OrientedBox {
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.6, 0.8]],
            ..far
        };
        assert!(!stock.excludes_oriented_box(skewed));
        let unbounded = OrientedBox {
            half: [f64::INFINITY, 1.0, 1.0],
            ..far
        };
        assert!(!stock.excludes_oriented_box(unbounded));
    }

    /// A fixed-seed generator, so every run asks the same questions.
    struct Random(u64);

    impl Random {
        fn unit(&mut self) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 11) as f64 / (1_u64 << 53) as f64
        }

        fn signed(&mut self) -> f64 {
            2.0 * self.unit() - 1.0
        }

        fn frame(&mut self) -> [Point; 3] {
            loop {
                let a = [self.signed(), self.signed(), self.signed()];
                let b = [self.signed(), self.signed(), self.signed()];
                let length = dot(a, a).sqrt();
                if length < 0.1 {
                    continue;
                }
                let x = a.map(|v| v / length);
                let along = dot(b, x);
                let y: Point = std::array::from_fn(|i| b[i] - along * x[i]);
                let length = dot(y, y).sqrt();
                if length < 0.1 {
                    continue;
                }
                let y = y.map(|v| v / length);
                let z = [
                    x[1] * y[2] - x[2] * y[1],
                    x[2] * y[0] - x[0] * y[2],
                    x[0] * y[1] - x[1] * y[0],
                ];
                return [x, y, z];
            }
        }
    }

    fn dot(a: Point, b: Point) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    /// Sound certificates: no point of a box proved empty holds stock. Run
    /// on the slotted cube, where boxes in the slot and round the cube are
    /// empty and boxes in the walls are not.
    #[test]
    fn a_box_proved_empty_holds_no_stock() {
        let stock = slotted();
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        let (mut proved, mut refused) = (0, 0);
        for index in 0..600 {
            // A third of the boxes sit in the slot, where there is room.
            let center = if index % 3 == 0 {
                [
                    9.0 * random.signed(),
                    0.6 * random.signed(),
                    7.0 + 2.5 * random.signed(),
                ]
            } else {
                [
                    13.0 * random.signed(),
                    13.0 * random.signed(),
                    13.0 * random.signed(),
                ]
            };
            let region = OrientedBox {
                center,
                axes: if index % 5 == 0 {
                    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
                } else {
                    random.frame()
                },
                half: [
                    0.05 + 2.0 * random.unit(),
                    0.05 + 0.6 * random.unit(),
                    0.05 + 0.6 * random.unit(),
                ],
            };
            if !stock.excludes_oriented_box(region) {
                refused += 1;
                continue;
            }
            proved += 1;
            for _ in 0..64 {
                let local = [random.signed(), random.signed(), random.signed()];
                let point: Point = std::array::from_fn(|i| {
                    region.center[i]
                        + (0..3)
                            .map(|k| local[k] * region.half[k] * region.axes[k][i])
                            .sum::<f64>()
                });
                assert!(
                    !stock.contains(point, f64::INFINITY),
                    "{region:?} was proved empty but holds {point:?}"
                );
            }
        }
        assert!(
            proved > 100 && refused > 100,
            "{proved} proved, {refused} refused"
        );
    }
}
