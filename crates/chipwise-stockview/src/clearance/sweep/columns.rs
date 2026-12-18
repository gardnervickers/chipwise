//! Bound incoming stock in the cutter frame when part-frame boxes are
//! inconclusive. This only proves absence. Every column needs evidence
//! from a prior cut in the same snapshot.

use super::{Aabb3, MAX_BOXES, MIN_FINISH_CELL, Point2, Point3, PoseCurve, StockView, Unit3, Vec3};
use crate::StockBlank;

pub(super) fn cleared(
    stock: &dyn StockView,
    bounds: Aabb3,
    path: &dyn PoseCurve,
    axis: Vec3,
    height: f64,
    radius: f64,
) -> bool {
    let mut remaining = MAX_BOXES;
    let Some(normal) = Unit3::new(axis) else {
        return false;
    };
    let up = normal.get();
    let mut spans = vec![(0.0_f64, 1.0_f64)];
    while let Some((a, b)) = spans.pop() {
        if remaining == 0 || path.abandoned() {
            return false;
        }
        remaining -= 1;
        let from = path.pose(a).tip;
        let to = path.pose(b).tip;
        let delta = to - from;
        let travel = path.displacement_bound(a, b);
        let chord = delta.length();
        let scale = bounds
            .min
            .abs()
            .max(bounds.max.abs())
            .max(from.abs())
            .max(to.abs())
            .max_element();
        let pad = (512.0 * f64::EPSILON + (axis.length() - 1.0).abs())
            * (1.0 + scale + height.abs() + radius + travel);
        if !pad.is_finite() || !chord.is_finite() || travel < 0.0 || travel + pad < chord {
            return false;
        }
        // Every intermediate tip has sum of distances to the endpoints
        // at most the path length. The resulting ellipsoid fits in a
        // capsule about the chord with its minor radius as the padding.
        let len = travel + pad;
        let reach = 0.5 * ((len - chord) * (len + chord)).sqrt();
        if !reach.is_finite() {
            return false;
        }
        // Align the rectangle with the chord when possible. For axial
        // travel either transverse direction works. Rebuild both axes
        // from the unit normal even for nearly axial motion.
        let (u, v) = Unit3::new(up.cross(delta))
            .and_then(|v| Unit3::new(v.get().cross(up)))
            .map(|u| (u.get(), up.cross(u.get())))
            .unwrap_or_else(|| {
                let (u, v) = normal.any_orthonormal_pair();
                (u.get(), v.get())
            });
        let end = Point2::new(delta.dot(u), delta.dot(v));
        let section = Columns {
            from,
            u,
            v,
            up,
            low: end.min(Point2::ZERO),
            high: end.max(Point2::ZERO),
            radius: radius + reach + pad,
            bottom: height + delta.dot(up).min(0.0) - reach - pad,
            top: StockBlank::Box(bounds).support_from(from, normal) + pad,
            pad,
        };
        if reach <= radius && section.covered(stock, path, &mut remaining) {
            continue;
        }
        // Refine a curved path, keeping one common budget for all spans.
        let mid = a.midpoint(b);
        if reach <= MIN_FINISH_CELL || !(a < mid && mid < b) {
            return false;
        }
        spans.push((mid, b));
        spans.push((a, mid));
    }
    !path.abandoned()
}

struct Columns {
    from: Point3,
    u: Vec3,
    v: Vec3,
    up: Vec3,
    low: Point2,
    high: Point2,
    radius: f64,
    bottom: f64,
    top: f64,
    pad: f64,
}

impl Columns {
    fn covered(&self, stock: &dyn StockView, path: &dyn PoseCurve, remaining: &mut usize) -> bool {
        // The projected tips lie in the chord's bounding rectangle grown
        // by the reach. The cutting band adds its own radius. Using the
        // lowest possible tip for every column also encloses sloped cuts.
        let rim = Point2::splat(self.radius);
        let mut cells = vec![(self.low - rim, self.high + rim)];
        while let Some((min, max)) = cells.pop() {
            if *remaining == 0 || path.abandoned() {
                return false;
            }
            *remaining -= 1;
            let distance = (min - self.high).max(self.low - max).max(Point2::ZERO);
            if distance.length() > self.radius {
                continue;
            }
            let corners = std::array::from_fn(|i| {
                let x = if i & 1 == 0 {
                    min.x - self.pad
                } else {
                    max.x + self.pad
                };
                let y = if i & 2 == 0 {
                    min.y - self.pad
                } else {
                    max.y + self.pad
                };
                let z = if i & 4 == 0 { self.bottom } else { self.top };
                self.from + self.u * x + self.v * y + self.up * z
            });
            if !corners.iter().all(|corner| corner.is_finite()) {
                return false;
            }
            // One prior sweep must cover a whole column, including its
            // interior. Neighbouring columns can use different sweeps.
            if stock.cutting_history_covers(&corners) {
                continue;
            }
            let size = max - min;
            let split = usize::from(size.y > size.x);
            if size[split] <= MIN_FINISH_CELL {
                return false;
            }
            let mid = min[split].midpoint(max[split]);
            if !(min[split] < mid && mid < max[split]) {
                return false;
            }
            let mut left = max;
            let mut right = min;
            left[split] = mid;
            right[split] = mid;
            cells.push((min, left));
            cells.push((right, max));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DexelStock, fixtures::*};
    use chipwise_contact::{LinearMove, ToolPose};
    use chipwise_geom::Curve3;

    // Bounding the tip by its two endpoints would clear the chord of
    // this turn, but the cutter actually crosses the slot wall.
    struct Turn(Curve3);
    impl PoseCurve for Turn {
        fn pose(&self, t: f64) -> ToolPose {
            ToolPose {
                tip: self.0.point_at(t * self.0.length()),
                axis: Unit3::Z,
            }
        }
        fn displacement_bound(&self, a: f64, b: f64) -> f64 {
            (b - a).abs() * self.0.length() + 1e-10
        }
    }

    #[test]
    fn the_interior_of_a_curved_move_needs_coverage() {
        let box_ = bounds(p(-6., -6., -1.), p(6., 6., 3.));
        let blank = DexelStock::new(StockBlank::Box(box_), settings(0.2)).unwrap();
        let tool = flat(1.5, 5.);
        let slot = commit(
            &blank,
            &path(
                "slot",
                "flat",
                vec![lines(Unit3::Z, &[p(-4., 0., 0.), p(4., 0., 0.)])],
            ),
            &table(&[("flat", tool)]),
        );
        for (radius, inside) in [(0.5, true), (2., false)] {
            let arc = Turn(
                Curve3::arc_from_center(
                    p(radius, 0., 0.),
                    p(-radius, 0., 0.),
                    Point3::ZERO,
                    Unit3::Z,
                    1e-9,
                )
                .unwrap(),
            );
            assert_eq!(cleared(&slot, box_, &arc, Vec3::Z, 0.1, 0.4), inside);
        }
    }

    #[test]
    fn a_ridge_between_cuts_is_not_cleared_by_the_corners() {
        let box_ = bounds(p(-5., -5., -1.), p(5., 5., 3.));
        let blank = DexelStock::new(StockBlank::Box(box_), settings(0.1)).unwrap();
        let tool = flat(1., 5.);
        let pose = |x| ToolPose {
            tip: p(x, 0., 0.),
            axis: Unit3::Z,
        };
        let row = LinearMove::new(pose(-2.), pose(2.), &tool).unwrap();
        let tools = table(&[("flat", tool)]);
        for (offset, overlaps) in [(0.90, true), (1.05, false)] {
            let cuts = lines(
                Unit3::Z,
                &[
                    p(-4., -offset, 0.),
                    p(4., -offset, 0.),
                    p(4., offset, 0.),
                    p(-4., offset, 0.),
                ],
            );
            let slot = commit(
                &blank,
                &path("two adjacent cuts", "flat", vec![cuts]),
                &tools,
            );
            // Both edges are entirely inside a sweep in either case.
            // The second pair leaves a 0.1 mm ridge on the centreline.
            assert_eq!(cleared(&slot, box_, &row, Vec3::Z, 0.1, 0.75), overlaps);
        }
    }
}
