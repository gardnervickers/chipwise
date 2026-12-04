//! Conservative geometry shortlists for closed fronts and wall runs.
use std::cmp::Ordering;

use super::super::super::geometry::{add, dot, scale, sub};
use crate::section::Point;

// Use the squared operation only when the rounding error cannot change a
// comparison. The original hypot still decides ties and boundary cases.
fn separated(squared: f64, other: f64) -> Option<Ordering> {
    if squared.is_normal()
        && other.is_normal()
        && (squared - other).abs() > 64.0 * f64::EPSILON * squared.max(other)
    {
        Some(squared.total_cmp(&other))
    } else {
        None
    }
}

pub(in crate::plan::wavefront) fn distance_order(at: Point, a: Point, b: Point) -> Ordering {
    let [a, b] = [sub(at, a), sub(at, b)];
    separated(dot(a, a), dot(b, b)).unwrap_or_else(|| a[0].hypot(a[1]).total_cmp(&b[0].hypot(b[1])))
}

pub(in crate::plan::wavefront) fn within(a: Point, b: Point, radius: f64) -> bool {
    let [dx, dy] = sub(a, b);
    squared_within([dx, dy], radius, radius * radius)
}

fn squared_within([dx, dy]: Point, radius: f64, square: f64) -> bool {
    separated(dx * dx + dy * dy, square)
        .map_or_else(|| dx.hypot(dy) <= radius, |order| order == Ordering::Less)
}

pub(in crate::plan::wavefront) struct Capsule {
    origin: Point,
    heading: Point,
    length_squared: f64,
    pub(in crate::plan::wavefront) bounds: [Point; 2],
}

impl Capsule {
    pub(in crate::plan::wavefront) fn new(a: Point, b: Point, radius: f64) -> Self {
        let heading = sub(b, a);
        let length_squared = dot(heading, heading);
        // Match the endpoint produced by lerp at t=1, including its rounding.
        // Add outward room for both subtraction and the norm at the limit.
        let end = if length_squared < 1e-16 {
            a
        } else {
            add(a, heading)
        };
        let pad = (radius + 16.0 * f64::EPSILON * radius).next_up();
        Self {
            origin: a,
            heading,
            length_squared,
            bounds: [
                std::array::from_fn(|i| (a[i].min(end[i]) - pad).next_down()),
                std::array::from_fn(|i| (a[i].max(end[i]) + pad).next_up()),
            ],
        }
    }

    pub(in crate::plan::wavefront) fn contains(&self, p: Point, radius: f64, square: f64) -> bool {
        let [lo, hi] = self.bounds;
        if p[0] < lo[0] || p[0] > hi[0] || p[1] < lo[1] || p[1] > hi[1] {
            return false;
        }
        let near = if self.length_squared < 1e-16 {
            self.origin
        } else {
            let t = (dot(sub(p, self.origin), self.heading) / self.length_squared).clamp(0.0, 1.0);
            add(self.origin, scale(self.heading, t))
        };
        squared_within(sub(p, near), radius, square)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::geometry::segment_distance;

    #[test]
    fn shortlisted_capsules_preserve_the_original_boundary_predicate() {
        let radius = 6.0_f64;
        for [a, b] in [
            [[0.0, 0.0], [8.0, 0.0]],
            [[32.0, -16.0], [23.0, -4.0]],
            [[-4.0, 3.0], [-4.0, 3.0]],
        ] {
            let capsule = Capsule::new(a, b, radius);
            for shift in [radius.next_down(), radius, radius.next_up()] {
                for p in [a, b, add(a, scale(sub(b, a), 0.5))] {
                    let p = add(p, [0.0, shift]);
                    assert_eq!(
                        capsule.contains(p, radius, radius * radius),
                        segment_distance(p, a, b) <= radius
                    );
                }
            }
        }
        assert_eq!(
            distance_order([0.0, 0.0], [1.0, 1e-9], [1.0, 0.0]),
            Ordering::Equal
        );
    }
}
