//! Clip a ray to a translating circular profile by support planes.
//!
//! In the plane of the tool axis and a radius, let z be the height above
//! the circle centre, rho the distance from the axis, a the signed radial
//! offset of the circle centre and r the circle radius. Between the caps,
//! the filled outer branch satisfies
//!
//! `G = z² + max(0, rho - a)² - r² <= 0`.
//!
//! G is convex in ray distance and time. A tangent at an outside point
//! bounds the ray interval that could still hit. Stop only with an inside
//! witness at that bound (within the existing root tolerance), a separating
//! plane, or a request for the general height search.

use super::{CircularRadius, Point, ROOT_TOLERANCE, Range, RayCut, Sweep, add, dot, scale, sub};
use chipwise_geom::array::cross;

pub(super) fn clip(
    sweep: &Sweep,
    arc: CircularRadius,
    local: Point,
    direction: Point,
    motion: Point,
    limits: Range,
) -> RayCut {
    let surface = Surface::new(sweep.slab, arc, sweep.axis, local, direction, motion);
    let dz = surface.travel.height;
    let caps = Range::new(sweep.slab.low - dz.max(0.0), sweep.slab.high - dz.min(0.0));
    let Some(span) = limits.affine(surface.origin.height, surface.ray.height, caps) else {
        return RayCut::Refine;
    };
    let low = surface.side(span.low, 1.0, span.high);
    if matches!(low, Bound::Outside) {
        return RayCut::Miss;
    }
    let high = surface.side(span.high, -1.0, span.low);
    match (low, high) {
        (Bound::Hit(a), Bound::Hit(b)) if b > a + super::EPSILON => RayCut::Hit(Range::new(a, b)),
        (Bound::Refine, Bound::Outside) => RayCut::Miss,
        _ => RayCut::Refine,
    }
}

/// A ray can be cut completely at one pose. Certify that neither end
/// can extend farther at any intermediate orientation.
pub(in crate::sweep) fn tilted(
    sweep: &Sweep,
    arc: CircularRadius,
    [tip, axis]: [Point; 2],
    point: Point,
    ray: Point,
    limits: Range,
    chord_error: f64,
) -> Option<Range> {
    let pose = |tip, axis| Surface::new(sweep.slab, arc, axis, sub(point, tip), ray, [0.0; 3]);
    let first = pose(sweep.start, sweep.axis);
    let last = pose(tip, axis);
    last.covers(&first, limits, chord_error)
        .or_else(|| first.covers(&last, limits, chord_error))
}

#[derive(Clone, Copy)]
struct Vector {
    radial: Point,
    height: f64,
}

impl Vector {
    fn along(self, direction: Self, s: f64) -> Self {
        Self {
            radial: add(self.radial, scale(direction.radial, s)),
            height: self.height + direction.height * s,
        }
    }

    fn dot(self, other: Self) -> f64 {
        dot(self.radial, other.radial) + self.height * other.height
    }
}

struct Surface {
    slab: Range,
    arc: CircularRadius,
    offset: f64,
    origin: Vector,
    ray: Vector,
    travel: Vector,
    error: f64,
}

enum Bound {
    Hit(f64),
    Outside,
    Refine,
}

impl Surface {
    fn new(
        slab: Range,
        arc: CircularRadius,
        axis: Point,
        local: Point,
        direction: Point,
        motion: Point,
    ) -> Self {
        let project = |p| {
            let height = dot(p, axis);
            Vector {
                radial: cross(p, axis),
                height,
            }
        };
        let origin = project(local);
        let travel = project(motion);
        let offset = arc.at(arc.center_z) - arc.radius;
        // Allow for roundoff in squared distances and dot products.
        let error = 64.0
            * f64::EPSILON
            * (1.0
                + origin.dot(origin)
                + travel.dot(travel)
                + offset * offset
                + arc.radius * arc.radius
                + arc.center_z * arc.center_z);
        Self {
            slab,
            arc,
            offset,
            ray: project(direction),
            origin,
            travel,
            error,
        }
    }

    fn covers(&self, other: &Self, limits: Range, chord_error: f64) -> Option<Range> {
        let caps = limits.affine(self.origin.height, self.ray.height, self.slab)?;
        let bound = |start: f64, sign: f64, end: f64, limit: f64| {
            let Bound::Hit(at) = self.side(start, sign, end) else {
                return None;
            };
            if at == limit {
                return Some(at);
            }
            // Test one root tolerance beyond the witness. A cap that
            // excludes this half-ray throughout the motion is sufficient.
            let s = at - sign * ROOT_TOLERANCE;
            let there = other.origin.along(other.ray, s);
            if at == start {
                let slope = sign * self.ray.height;
                let next = sign * other.ray.height;
                if (slope > 0.0 && next >= 0.0 && there.height < self.slab.low - chord_error)
                    || (slope < 0.0 && next <= 0.0 && there.height > self.slab.high + chord_error)
                {
                    return Some(at);
                }
            }
            // Project the same tangent onto both end poses. It must
            // increase outwards at both. Its value on the chord is linear
            // in t and the error of the projected tool coordinates is
            // at most t(1-t) * chord_error. Since t(1-t) <= t, the far
            // endpoint must exceed the error times the gradient norm.
            let here = self.origin.along(self.ray, s);
            let (value, g) = self.sample(here, 0.0);
            let opposite = value + 2.0 * (g.dot(there) - g.dot(here));
            let margin = 2.0 * g.dot(g).sqrt() * chord_error + self.error + other.error;
            (value > self.error
                && opposite > margin
                && g.dot(self.ray) * sign <= 0.0
                && g.dot(other.ray) * sign <= 0.0)
                .then_some(at)
        };
        let low = bound(caps.low, 1.0, caps.high, limits.low)?;
        let high = bound(caps.high, -1.0, caps.low, limits.high)?;
        (high > low + super::EPSILON).then_some(Range::new(low, high))
    }

    // G and half its gradient. At the axis, zero is a radial subgradient.
    fn sample(&self, p: Vector, time: f64) -> (f64, Vector) {
        let p = p.along(self.travel, time);
        let rho = dot(p.radial, p.radial).sqrt();
        let gap = (rho - self.offset).max(0.0);
        let height = p.height - self.arc.center_z;
        let radial = if rho > 0.0 {
            scale(p.radial, gap / rho)
        } else {
            [0.0; 3]
        };
        (
            gap * gap + (height - self.arc.radius) * (height + self.arc.radius),
            Vector { radial, height },
        )
    }

    fn side(&self, mut s: f64, sign: f64, end: f64) -> Bound {
        let mut last_probe = false;
        for _ in 0..10 {
            let p = self.origin.along(self.ray, s);
            let Some(times) = Range::new(0.0, 1.0).affine(p.height, self.travel.height, self.slab)
            else {
                return Bound::Refine;
            };
            // The time derivative selects the endpoint that minimizes G.
            // Even if both times coincide, the derivative determines which
            // constraint continues to bound nearby rays. A minimum strictly
            // between them needs the full solver.
            let mut time = times.low;
            let (mut value, mut gradient) = self.sample(p, time);
            let mut dt = gradient.dot(self.travel);
            let mut on_cap = times.low > 0.0;
            if dt < 0.0 {
                time = times.high;
                (value, gradient) = self.sample(p, time);
                dt = gradient.dot(self.travel);
                if dt > 0.0 && value > 0.0 {
                    return Bound::Refine;
                }
                on_cap = times.high < 1.0;
            }
            let error = self.error + 64.0 * f64::EPSILON * s * s;
            if value <= 0.0 {
                // A barrel's meridian radius can dwarf the cutter. Near
                // zero the squared residual may lose the whole clearance.
                // Check the witness using the stable difference of chords.
                if value >= -error {
                    let witness = p.along(self.travel, time);
                    let radius = self.arc.at(witness.height);
                    if radius < 0.0 || dot(witness.radial, witness.radial) > radius * radius {
                        return Bound::Refine;
                    }
                }
                return Bound::Hit(s);
            }
            if last_probe {
                return Bound::Refine;
            }

            // For every feasible time, the tangent lies at or above the
            // line obtained by substituting the active time constraint.
            // On a cap dt/ds = -ray.height/travel.height. Scale by the
            // absolute denominator to avoid dividing by small axial travel.
            let mut slope = gradient.dot(self.ray);
            let mut outside = value - error;
            if on_cap {
                let speed = self.travel.height;
                slope = slope * speed.abs() - dt * self.ray.height * speed.signum();
                outside = outside * speed.abs() - self.error * dt.abs();
            }
            let descent = -2.0 * sign * slope;
            if outside > 0.0 && (descent <= 0.0 || outside > descent * (s - end).abs()) {
                return Bound::Outside;
            }
            if descent <= 0.0 {
                return Bound::Refine;
            }
            // This step stops outside the hit. Once it is too small,
            // probe just inside the error budget and require a witness.
            let advance = outside / descent;
            last_probe = advance <= ROOT_TOLERANCE * 0.25;
            s += sign
                * if last_probe {
                    ROOT_TOLERANCE * 0.5
                } else {
                    advance
                };
            if sign * (s - end) >= 0.0 {
                return Bound::Refine;
            }
        }
        Bound::Refine
    }
}
