//! Convex sweep of the outer branch of an off-axis meridian circle.
//!
//! First use supporting planes of the convex profile to bound a hit
//! directly on the ray. For inconclusive bounds, search by height.
//! At fixed axial height the ray/translation parameter rectangle clips to a
//! chord. Its radial projection is a line segment clipped by the tool's disc
//! at that height. The heights with a hit form an interval. The lower and
//! upper ray coordinates on that interval are respectively convex and
//! concave, so a bounded one-dimensional search suffices for each endpoint.

mod support;

use super::{EPSILON, Point, Range, RayCut, Sweep, add, dot, scale, sub};
use crate::tool::{CircularRadius, Radius};
pub(super) use support::tilted;

const ROOT_TOLERANCE: f64 = 1e-10;

pub(super) fn ray(
    sweep: &Sweep,
    arc: CircularRadius,
    origin: Point,
    direction: Point,
    limits: Range,
) -> Option<Range> {
    let axial_ray = dot(direction, sweep.axis);
    let motion = scale(sweep.delta, -1.0);
    let axial_motion = dot(motion, sweep.axis);
    let local = sub(origin, sweep.start);
    let h0 = dot(local, sweep.axis);
    let slab = sweep.slab;
    let cylinder = |radius| Sweep {
        radius: Radius::Linear {
            at_low: radius,
            slope: 0.0,
        },
        ..*sweep
    };
    if axial_motion.abs() <= EPSILON && axial_ray.abs() <= EPSILON {
        return slab
            .contains(h0)
            .then(|| cylinder(arc.at(h0.clamp(slab.low, slab.high))))
            .and_then(|section| section.quadratic_ray(origin, direction, limits));
    }

    match support::clip(sweep, arc, local, direction, motion, limits) {
        RayCut::Miss => return None,
        RayCut::Hit(span) => return Some(span),
        RayCut::Refine => {}
    }
    let limits = cylinder(arc.at(arc.center_z.clamp(slab.low, slab.high)))
        .quadratic_ray(origin, direction, limits)?;
    // The secant is an inner bound for the convex circular solid. Once the
    // current live material lies inside it there is no curved edge to solve.
    let at_low = arc.at(slab.low).max(0.0);
    let inner = Sweep {
        radius: Radius::Linear {
            at_low,
            slope: (arc.at(slab.high).max(0.0) - at_low) / (slab.high - slab.low),
        },
        ..*sweep
    };
    let inner_limits = inner.quadratic_ray(origin, direction, limits);
    let covers_low = inner_limits.is_some_and(|inner| inner.low == limits.low);
    let covers_high = inner_limits.is_some_and(|inner| inner.high == limits.high);
    if covers_low && covers_high {
        return Some(limits);
    }

    let width = limits.high - limits.low;
    let offset = add(local, scale(direction, limits.low));
    let h = dot(offset, sweep.axis);
    let hx = axial_ray * width;
    let height = Range::new(
        slab.low.max(h + hx.min(0.0) + axial_motion.min(0.0)),
        slab.high.min(h + hx.max(0.0) + axial_motion.max(0.0)),
    );
    if height.low > height.high {
        return None;
    }
    let sections = Sections::new(
        arc,
        h,
        hx,
        axial_motion,
        sub(offset, scale(sweep.axis, h)),
        scale(sub(direction, scale(sweep.axis, axial_ray)), width),
        sub(motion, scale(sweep.axis, axial_motion)),
    );
    let residual = |z| sections.at(z).map_or(f64::INFINITY, |s| s.residual());
    let feasible = |z| residual(z) <= 0.0;
    let h_hit = [height.low, height.high, height.low.midpoint(height.high)]
        .into_iter()
        .find(|z| feasible(*z))
        .or_else(|| {
            let (at, value) = minimum(height, residual);
            (value <= 0.0).then_some(at)
        })?;
    // When height maps directly back to ray distance, scale the solving
    // tolerance by the projection to retain accuracy on near-transverse rays.
    let tolerance = if axial_motion == 0.0 {
        ROOT_TOLERANCE * axial_ray.abs()
    } else {
        ROOT_TOLERANCE
    };
    let covered = Range::new(
        boundary(height.low, h_hit, tolerance, feasible),
        boundary(height.high, h_hit, tolerance, feasible),
    );
    let x = if axial_motion == 0.0 {
        // Height determines the ray coordinate directly.
        let from = (covered.low - h) / hx;
        let to = (covered.high - h) / hx;
        Range::new(from.min(to), from.max(to))
    } else {
        let left = |z| {
            sections
                .at(z)
                .and_then(Slice::clip)
                .map_or(f64::INFINITY, |range| range.low)
        };
        let right = |z| {
            sections
                .at(z)
                .and_then(Slice::clip)
                .map_or(f64::INFINITY, |range| -range.high)
        };
        let low = if covers_low {
            0.0
        } else {
            minimum(covered, left).1
        };
        let high = if covers_high {
            1.0
        } else {
            -minimum(covered, right).1
        };
        Range::new(low, high)
    };
    limits.intersect(Range::new(
        limits.low + x.low * width,
        limits.low + x.high * width,
    ))
}

struct Sections {
    arc: CircularRadius,
    h: f64,
    pivot: f64,
    slope: f64,
    radial_offset: Point,
    radial_dependent: Point,
    step: Point,
    speed: f64,
    projection_offset: f64,
    projection_slope: f64,
    ray_dependent: bool,
}

impl Sections {
    fn new(
        arc: CircularRadius,
        h: f64,
        hx: f64,
        hf: f64,
        radial_offset: Point,
        radial_x: Point,
        radial_f: Point,
    ) -> Self {
        // Solve for the variable with the larger axial coefficient. The
        // dependent variable's slope is then bounded by one.
        let ray_dependent = hx.abs() >= hf.abs();
        let (pivot, other, radial_dependent, radial_independent) = if ray_dependent {
            (hx, hf, radial_x, radial_f)
        } else {
            (hf, hx, radial_f, radial_x)
        };
        let slope = -other / pivot;
        let step = add(radial_independent, scale(radial_dependent, slope));
        let speed = dot(step, step).sqrt();
        let projection_axis = if speed > 0.0 {
            scale(step, -speed.recip())
        } else {
            [0.0; 3]
        };
        Self {
            arc,
            h,
            pivot,
            slope,
            radial_offset,
            radial_dependent,
            step,
            speed,
            projection_offset: dot(radial_offset, projection_axis),
            projection_slope: dot(radial_dependent, projection_axis),
            ray_dependent,
        }
    }

    fn at(&self, z: f64) -> Option<Slice> {
        let base = (z - self.h) / self.pivot;
        let domain = Range::new(0.0, 1.0).affine(base, self.slope, Range::new(0.0, 1.0))?;
        let projection = if self.speed > 0.0 {
            (self.projection_offset + base * self.projection_slope) / self.speed
        } else {
            0.0
        };
        Some(Slice {
            radius: self.arc.at(z).max(0.0),
            domain,
            point: add(self.radial_offset, scale(self.radial_dependent, base)),
            step: self.step,
            speed: self.speed,
            projection,
            x0: if self.ray_dependent { base } else { 0.0 },
            dx: if self.ray_dependent { self.slope } else { 1.0 },
        })
    }
}

struct Slice {
    radius: f64,
    domain: Range,
    point: Point,
    step: Point,
    speed: f64,
    projection: f64,
    x0: f64,
    dx: f64,
}

impl Slice {
    fn distance_at(&self, u: f64) -> f64 {
        let radial = add(self.point, scale(self.step, u));
        dot(radial, radial).sqrt()
    }

    fn residual(&self) -> f64 {
        self.distance_at(self.projection.clamp(self.domain.low, self.domain.high)) - self.radius
    }

    fn clip(self) -> Option<Range> {
        let inside = if self.speed <= f64::MIN_POSITIVE {
            if self.residual() > 0.0 {
                return None;
            }
            self.domain
        } else {
            let distance = self.distance_at(self.projection);
            let difference = self.radius - distance;
            if difference < 0.0 {
                return None;
            }
            let reach = (difference * (self.radius + distance)).sqrt() / self.speed;
            let inside = Range::new(
                self.domain.low.max(self.projection - reach),
                self.domain.high.min(self.projection + reach),
            );
            if inside.high < inside.low {
                return None;
            }
            inside
        };
        let a = self.x0 + self.dx * inside.low;
        let b = self.x0 + self.dx * inside.high;
        Some(Range::new(a.min(b), a.max(b)))
    }
}

pub(super) fn first_contact(
    arc: CircularRadius,
    point: Point,
    motion: Point,
    axis: Point,
    slab: Range,
    time: Range,
    pad: f64,
) -> Option<f64> {
    let radius = arc.radius + pad;
    if radius <= 0.0 {
        return None;
    }
    let slab = slab.intersect(Range::new(arc.center_z - radius, arc.center_z + radius))?;
    let h = dot(point, axis);
    let dh = dot(motion, axis);
    let time = time.affine(h, dh, slab)?;
    let p = sub(point, scale(axis, h));
    let v = sub(motion, scale(axis, dh));
    let residual = |t| {
        let radial = add(p, scale(v, t));
        dot(radial, radial).sqrt() - arc.padded_at((h + dh * t).clamp(slab.low, slab.high), pad)
    };
    if residual(time.low) < 0.0 {
        return Some(time.low);
    }
    let (at, value) = minimum(time, residual);
    if value >= 0.0 {
        return None;
    }
    Some(boundary(time.low, at, ROOT_TOLERANCE, |t| {
        residual(t) < 0.0
    }))
}

// Convex minimization by golden-section search with the closed endpoints as
// candidates. The fixed iteration cap handles precision loss at large values.
fn minimum(range: Range, value: impl Fn(f64) -> f64) -> (f64, f64) {
    const STEP: f64 = 0.381_966_011_250_105_1;
    let (mut low, mut high) = (range.low, range.high);
    let mut a = low + STEP * (high - low);
    let mut b = high - STEP * (high - low);
    let mut va = value(a);
    let mut vb = value(b);
    for _ in 0..64 {
        if high - low <= ROOT_TOLERANCE {
            break;
        }
        if va <= vb {
            high = b;
            b = a;
            vb = va;
            a = low + STEP * (high - low);
            va = value(a);
        } else {
            low = a;
            a = b;
            va = vb;
            b = high - STEP * (high - low);
            vb = value(b);
        }
    }
    [
        (range.low, value(range.low)),
        (range.high, value(range.high)),
        (a, va),
        (b, vb),
    ]
    .into_iter()
    .min_by(|left, right| left.1.total_cmp(&right.1))
    .unwrap_or((range.low, f64::INFINITY))
}

fn boundary(
    mut outside: f64,
    mut inside: f64,
    tolerance: f64,
    feasible: impl Fn(f64) -> bool,
) -> f64 {
    if feasible(outside) {
        return outside;
    }
    for _ in 0..64 {
        if (outside - inside).abs() <= tolerance {
            break;
        }
        let mid = outside.midpoint(inside);
        if mid == outside || mid == inside {
            break;
        }
        if feasible(mid) {
            inside = mid;
        } else {
            outside = mid;
        }
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::array::{Pose, normalize};

    use crate::tool::{Component, Layer};

    #[test]
    fn nearly_cylindrical_barrel_keeps_an_outside_ray_clear() {
        // A cutter whose curvature tends to zero should still distinguish
        // a clear ray from one that passes through the whole axial band.
        let layer = Layer {
            low: -1.0,
            high: 1.0,
            radius: Radius::Circular(CircularRadius::new(0.0, 1.0e9, 0.0, 1.0)),
            max_radius: 1.0,
            component: Component::Cutter,
        };
        let sweep = Sweep::translated([[0.0; 3], [0.0; 3], [0.0, 0.0, 1.0]], layer);
        let hit = |x| sweep.ray([x, 0.0, 0.0], 2, Range::new(-2.0, 2.0));
        let inside = hit(1.0 - 1.0e-8).unwrap();
        assert_eq!((inside.low, inside.high), (-1.0, 1.0));
        assert!(hit(1.0 + 1.0e-8).is_none());
    }

    fn rounded_corner() -> Layer {
        Layer {
            low: 0.0,
            high: 1.0,
            radius: Radius::Circular(CircularRadius::new(1.0, 1.0, 0.0, 2.0)),
            max_radius: 3.0,
            component: Component::Cutter,
        }
    }

    #[test]
    fn contact_at_a_single_time_must_follow_the_active_cap() {
        // At z=0 the only possible time is t=0. As z increases, t can
        // advance along the lower cap. The tool moves inward fast enough
        // that the final pose actually cuts deepest at x=2.6.
        // Use an exactly representable rise so both cap times really tie.
        let rise = 1.0 / 64.0;
        let expected = 1.0 + rise - (1.0 - 0.4_f64.powi(2)).sqrt();
        let start = [0.0; 3];
        let end = [0.2, 0.0, rise];
        for (a, b) in [(start, end), (end, start)] {
            let sweep = Sweep::translated([a, sub(b, a), [0.0, 0.0, 1.0]], rounded_corner());
            let hit = sweep.ray([2.6, 0.0, 0.0], 2, Range::new(0.0, 2.0)).unwrap();
            assert!((hit.low - expected).abs() <= ROOT_TOLERANCE, "{hit:?}");
            assert!((hit.high - (1.0 + rise)).abs() <= ROOT_TOLERANCE, "{hit:?}");
        }
    }

    #[test]
    fn nearly_level_travel_preserves_the_full_radial_chord() {
        // On this transverse ray the far pose is always widest. Resolving
        // time through a very small height change magnifies a height error.
        for dz in [-3.0e-7, 1.0e-9, 0.0, 2.0e-6] {
            let sweep = Sweep::translated(
                [[0.0; 3], [0.0, 0.2, dz], [0.0, 0.0, 1.0]],
                rounded_corner(),
            );
            let radius = 2.0 + (1.0 - (0.5 + dz).powi(2)).sqrt();
            let half = (radius * radius - 2.3_f64.powi(2)).sqrt();
            let hit = sweep
                .ray([0.0, 2.5, 0.5], 0, Range::new(-5.0, 5.0))
                .unwrap();
            assert!((hit.low + half).abs() <= ROOT_TOLERANCE, "{dz} {hit:?}");
            assert!((hit.high - half).abs() <= ROOT_TOLERANCE, "{dz} {hit:?}");
        }
    }

    #[test]
    fn a_translated_barrel_hits_at_the_interior_circle_tangent() {
        let dx: f64 = 0.16;
        let dz: f64 = 2.5;
        let axis = [0.0, 0.0, 1.0];
        let sweep = Sweep::new(
            Pose {
                tip: [0.0; 3],
                axis,
            },
            Pose {
                tip: [dx, 0.0, dz],
                axis,
            },
            axis,
            Layer {
                low: 0.0,
                high: 4.0,
                radius: Radius::Circular(CircularRadius::new(
                    2.0,
                    10.0,
                    0.0,
                    96.0_f64.sqrt() - 7.0,
                )),
                max_radius: 3.0,
                component: Component::Cutter,
            },
        );
        let start = [3.1, 0.0, 0.0];
        let relative_r = start[0] + 7.0;
        let circle_axial = |r: f64| (100.0 - r * r).sqrt();
        let tangent_r = 10.0 * dz / dx.hypot(dz);
        let tangent_f = (relative_r - tangent_r) / dx;
        assert!((0.0..1.0).contains(&tangent_f));
        let expected_low = 2.0 + dz * tangent_f - circle_axial(tangent_r);
        let expected_high = 2.0 + dz + circle_axial(relative_r - dx);
        let hit = sweep.ray(start, 2, Range::new(0.0, 7.0)).unwrap();
        assert!((hit.low - expected_low).abs() < 1e-8, "{hit:?}");
        assert!((hit.high - expected_high).abs() < 1e-8, "{hit:?}");

        let point = [3.1, 0.0, 4.0];
        let a = dx * dx + dz * dz;
        let b = -2.0 * (relative_r * dx + 2.0 * dz);
        let c = relative_r * relative_r + 4.0 - 100.0;
        let expected_f = (-b - (b * b - 4.0 * a * c).sqrt()) / (2.0 * a);
        assert!((sweep.first_contact(point).unwrap() - expected_f).abs() < 1e-9);
        assert!(!sweep.covers_point(point, expected_f - 1e-6, 0.0));
        assert!(sweep.covers_point(point, expected_f + 1e-6, 0.0));
    }

    #[test]
    fn circular_kernel_matches_the_analytic_sphere_when_its_center_is_on_axis() {
        let mut random = 0x2a77_a144u32;
        let mut next = || {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f64::from(random >> 8) / 16_777_216.0
        };
        let mut hits = 0;
        for trial in 0..512 {
            let mut vector = || std::array::from_fn(|_| 6.0 * next() - 3.0);
            let axis = normalize(vector()).unwrap();
            let from = Pose {
                tip: vector(),
                axis,
            };
            let to = Pose {
                tip: add(from.tip, vector()),
                axis,
            };
            let probe = add(from.tip, vector());
            let low = -2.0 + next();
            let high = 1.0 + next();
            let slab = Layer {
                low,
                high,
                radius: Radius::Sphere {
                    center: 0.0,
                    radius: 2.0,
                },
                max_radius: 2.0,
                component: Component::Cutter,
            };
            let sphere = Sweep::new(from, to, axis, slab);
            let circular = Sweep::new(
                from,
                to,
                axis,
                Layer {
                    radius: Radius::Circular(CircularRadius::new(
                        0.0,
                        2.0,
                        low,
                        (4.0 - low * low).sqrt(),
                    )),
                    ..slab
                },
            );
            let limits = Range::new(-8.0, 8.0);
            let expected = sphere.ray(probe, trial % 3, limits);
            let actual = circular.ray(probe, trial % 3, limits);
            assert_eq!(actual.is_some(), expected.is_some(), "trial {trial}");
            if let (Some(actual), Some(expected)) = (actual, expected) {
                hits += 1;
                assert!(
                    (actual.low - expected.low)
                        .abs()
                        .max((actual.high - expected.high).abs())
                        < 1e-7,
                    "trial {trial}: {actual:?} vs {expected:?}",
                );
            }
        }
        assert!(hits > 128);
    }
}
