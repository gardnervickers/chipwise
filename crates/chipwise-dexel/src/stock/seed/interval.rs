//! Outward-rounded operations for the exact input f64 coordinates. Inputs
//! to these short expressions are bounded to avoid overflow. No assumption
//! that the columns of a floating point rotation are exactly orthogonal.
use super::{Bounds, Point, Transform};
use std::ops::{Add, Mul, Sub};

#[derive(Clone, Copy)]
pub(in crate::stock) struct I(pub(in crate::stock) f64, pub(in crate::stock) f64);

pub(in crate::stock) type V = [I; 3];

impl I {
    pub(in crate::stock) fn exact(x: f64) -> Self {
        Self(x, x)
    }

    fn square(self) -> Self {
        let (a, b) = (self.0 * self.0, self.1 * self.1);
        let low = if self.0 <= 0. && self.1 >= 0. {
            0.
        } else {
            a.min(b).next_down().max(0.)
        };
        Self(low, a.max(b).next_up())
    }
}

impl Add for I {
    type Output = Self;

    fn add(self, b: Self) -> Self {
        Self((self.0 + b.0).next_down(), (self.1 + b.1).next_up())
    }
}

impl Sub for I {
    type Output = Self;

    fn sub(self, b: Self) -> Self {
        Self((self.0 - b.1).next_down(), (self.1 - b.0).next_up())
    }
}

impl Mul for I {
    type Output = Self;

    fn mul(self, b: Self) -> Self {
        let (a, c) = (self.0 * b.0, self.1 * b.0);
        let (d, e) = (self.0 * b.1, self.1 * b.1);
        Self(
            a.min(c).min(d).min(e).next_down(),
            a.max(c).max(d).max(e).next_up(),
        )
    }
}

pub(in crate::stock) fn domain(b: Bounds) -> V {
    std::array::from_fn(|i| I(b.min[i], b.max[i]))
}

fn bounds(v: V) -> Bounds {
    Bounds {
        min: v.map(|x| x.0),
        max: v.map(|x| x.1),
    }
}

pub(in crate::stock) fn minus(x: V, y: V) -> V {
    std::array::from_fn(|i| x[i] - y[i])
}

pub(in crate::stock) fn dot(x: V, y: V) -> I {
    x[0] * y[0] + x[1] * y[1] + x[2] * y[2]
}

pub(in crate::stock) fn cross(x: V, y: V) -> V {
    std::array::from_fn(|i| {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        x[j] * y[k] - x[k] * y[j]
    })
}

pub(in crate::stock) fn squared(x: V) -> I {
    x[0].square() + x[1].square() + x[2].square()
}

pub(super) fn representable(b: Bounds) -> bool {
    b.valid() && b.min.into_iter().chain(b.max).all(|x| x.abs() <= 1e40)
}

/// Test both half-spaces at the caps and the infinite cylinder. Avoid
/// normalizing the axis. Each comparison uses like-scaled quantities.
pub(super) fn cylinder(start: Point, end: Point, radius: f64, b: Bounds) -> super::Class {
    use super::{Class, Reason};
    let d = minus(end.map(I::exact), start.map(I::exact));
    let a = minus(domain(b), start.map(I::exact));
    let z0 = dot(a, d);
    let z1 = dot(minus(domain(b), end.map(I::exact)), d);
    let rho = squared(cross(a, d));
    let limit = I::exact(radius).square() * squared(d);
    if z0.1 < 0. || z1.0 > 0. || rho.0 > limit.1 {
        Class::Air
    } else if z0.0 > 0. && z1.1 < 0. && rho.1 < limit.0 {
        Class::Solid
    } else {
        Class::Unknown(Reason::Boundary)
    }
}

pub(super) fn box_support(b: Bounds, direction: Point) -> Option<f64> {
    if !direction.iter().all(|x| x.abs() <= 1e40) {
        return None;
    }
    Some(dot(domain(b), direction.map(I::exact)).1)
}

/// Upper support of a solid cylinder in an arbitrary direction. Avoid
/// subtracting nearly equal lengths for a direction close to the axis.
pub(super) fn support(start: Point, end: Point, radius: f64, direction: Point) -> Option<f64> {
    if !direction.iter().all(|x| x.abs() <= 1e40) {
        return None;
    }
    let (a, b, u) = (
        start.map(I::exact),
        end.map(I::exact),
        direction.map(I::exact),
    );
    let d = minus(b, a);
    let axis2 = squared(d).0;
    let mut radial2 = squared(u).1;
    if axis2 > 0. {
        // The component perpendicular to d has length |u × d| / |d|.
        radial2 = radial2.min((squared(cross(u, d)).1 / axis2).next_up());
    }
    let radial = (radius * radial2.sqrt().next_up()).next_up();
    Some((dot(a, u).1.max(dot(b, u).1) + radial).next_up())
}

pub(super) fn cylinder_bounds(start: Point, end: Point, radius: f64) -> Bounds {
    let d = minus(end.map(I::exact), start.map(I::exact));
    let length2 = squared(d);
    bounds(std::array::from_fn(|i| {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        let spread = if start[j] == end[j] && start[k] == end[k] {
            return I(start[i].min(end[i]), start[i].max(end[i]));
        } else if length2.0 > 0. {
            let radial = d[j].square() + d[k].square();
            let fraction = (radial.1 / length2.0).next_up().min(1.);
            (radius * fraction.sqrt().next_up()).next_up()
        } else {
            radius
        };
        I(
            (start[i].min(end[i]) - spread).next_down(),
            (start[i].max(end[i]) + spread).next_up(),
        )
    }))
}

fn column(t: Transform, i: usize) -> V {
    std::array::from_fn(|j| I::exact(t[4 * j + i]))
}

pub(in crate::stock) fn to_prior(t: Transform, b: Bounds) -> Bounds {
    bounds(std::array::from_fn(|i| {
        let row = std::array::from_fn(|j| I::exact(t[4 * i + j]));
        dot(row, domain(b)) + I::exact(t[4 * i + 3])
    }))
}

/// Compute the true inverse image, including the residual skew of the
/// stored matrix. The transpose could underbound it at a long lever arm.
pub(in crate::stock) fn from_prior(t: Transform, b: Bounds) -> Option<Bounds> {
    if !representable(b) || !t.iter().all(|x| x.abs() <= 1e40) || t[12..] != [0., 0., 0., 1.] {
        return None;
    }
    let m = [column(t, 0), column(t, 1), column(t, 2)];
    for i in 0..3 {
        let norm = squared(m[i]);
        let skew = dot(m[i], m[(i + 1) % 3]);
        if norm.0 < 1. - 1e-9 || norm.1 > 1. + 1e-9 || skew.0 < -1e-9 || skew.1 > 1e-9 {
            return None;
        }
    }
    let det = dot(m[0], cross(m[1], m[2]));
    if det.0 <= 0. {
        return None;
    }
    let inv = I(det.1.recip().next_down(), det.0.recip().next_up());
    let relative = minus(domain(b), column(t, 3));
    let result = bounds(std::array::from_fn(|i| {
        dot(relative, cross(m[(i + 1) % 3], m[(i + 2) % 3])) * inv
    }));
    representable(result).then_some(result)
}

/// Maximum angular displacement of the shortest-arc pose law, expressed
/// as a chord on the unit sphere. Bound each exact normalized endpoint
/// against its stored vector using |norm - 1| <= |norm² - 1|.
pub(in crate::stock) fn axis_angle(a: Point, b: Point) -> Option<f64> {
    let residual = |d: Point| {
        let n = squared(d.map(I::exact)) - I::exact(1.);
        n.0.abs().max(n.1.abs())
    };
    if !a.into_iter().chain(b).all(|x| x.abs() <= 2.) {
        return None;
    }
    let da = residual(a);
    let db = residual(b);
    if da.max(db) > 1e-9 {
        return None;
    }
    if a == b {
        return Some(0.);
    }
    let delta = squared(minus(a.map(I::exact), b.map(I::exact)))
        .1
        .sqrt()
        .next_up();
    // Integrate the increasing derivative of 2 asin(chord / 2) at
    // its upper endpoint, with a global half-turn bound near antipodes.
    let c = ((delta + da).next_up() + db).next_up().min(2.);
    let residual = I::exact(1.) - (I::exact(c) * I::exact(0.5)).square();
    let half_turn = std::f64::consts::PI.next_up();
    if residual.0 <= 0. {
        return Some(half_turn);
    }
    Some((c / residual.0.sqrt().next_down()).next_up().min(half_turn))
}
