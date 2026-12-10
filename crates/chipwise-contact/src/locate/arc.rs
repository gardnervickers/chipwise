//! Transverse intersections with a concave meridian radius.

use chipwise_geom::{Vec2, Vec3};

use super::polynomial::Root;
use super::surface::circle_half_chord;

#[cfg(test)]
mod barrel_tests;

/// Positive branch of a meridian circle on a closed axial interval.
pub(super) struct Arc {
    pub(super) center_r: f64,
    pub(super) center_z: f64,
    pub(super) radius: f64,
    pub(super) z: [f64; 2],
    pub(super) fast_segment: bool,
}

impl Arc {
    fn radial(&self, z: f64) -> f64 {
        let dz = z.clamp(self.z[0], self.z[1]) - self.center_z;
        self.center_r + circle_half_chord(self.radius, dz.abs())
    }

    fn rate(&self, z: f64, dz: f64) -> f64 {
        let axial = z.clamp(self.z[0], self.z[1]) - self.center_z;
        slope(-axial * dz, circle_half_chord(self.radius, axial.abs()))
    }

    // The first two derivatives of the meridian radius along an affine
    // chart. A circle pole is singular and is handled by the sign solver.
    fn differential(&self, z: f64, dz: f64) -> (f64, f64, f64) {
        let a = z.clamp(self.z[0], self.z[1]) - self.center_z;
        let h = circle_half_chord(self.radius, a.abs());
        let rate = dz / h;
        let second = -((self.radius * rate).powi(2)) / h;
        (self.center_r + h, -a * rate, second)
    }

    /// Vertex intersection reduces to a convex sublevel set in t. The
    /// distance to the tool axis is convex and the band radius is concave.
    pub(super) fn vertex(&self, p: Vec3, d: Vec3, range: [f64; 2], eps: f64) -> [Option<Root>; 2] {
        let [lo, hi] = range;
        let Some(range) = affine_clip(range, p.z, -d.z, self.z, eps) else {
            return [None, None];
        };
        let radial_point = p.truncate();
        let radial_direction = -d.truncate();
        let point = |t: f64| radial_direction.mul_add(Vec2::splat(t), radial_point);
        let z = |t: f64| (-d.z).mul_add(t, p.z);
        let value = |t| point(t).length() - self.radial(z(t));
        let derivative = |t| {
            let xy = point(t);
            slope(xy.dot(radial_direction), xy.length()) - self.rate(z(t), -d.z)
        };
        let fast = self.fast_segment;
        let witness = || {
            fast.then(|| {
                (-radial_point.dot(radial_direction) / radial_direction.length_squared())
                    .clamp(range[0], range[1])
            })
        };
        let seed = |x: f64, _: f64| x;
        let Some(interval) = sublevel(range, value, derivative, eps, witness, seed, fast) else {
            return [None, None];
        };
        interval.map(|end| {
            (end.boundary && end.root.value + end.root.width >= lo && end.root.value <= hi)
                .then_some(end.root)
        })
    }

    /// The swept edge is a plane n·q = h. Its intersection with this solid
    /// is convex. In a chart across the plane, the radius of its chord
    /// along the plane is therefore concave. Optimizing both extremes of
    /// a linear cast time reduces to two monotone derivative brackets.
    pub(super) fn edge(
        &self,
        n: Vec3,
        h: f64,
        parameter: Vec3,
        eps: f64,
        mut visit: impl FnMut(Vec3, f64),
    ) {
        let rho = chipwise_trig::hypot(n.x, n.y);
        if rho == 0.0 {
            // The caller handles horizontal planes and radial end caps.
            return;
        }
        let across = n.truncate() / rho;
        let along = Vec2::new(-across.y, across.x);
        let radius_max = self.radial(self.center_z);
        // Use the better-conditioned coordinate as the independent one.
        // The dependent coordinate changes no faster than the chart
        // parameter in either orientation.
        let (chart, range) = if n.z.abs() > rho {
            let chart = PlaneChart {
                z0: h / n.z,
                dz: -rho / n.z,
                w0: 0.0,
                dw: 1.0,
            };
            let Some(range) =
                affine_clip([-radius_max, radius_max], chart.z0, chart.dz, self.z, eps)
            else {
                return;
            };
            (chart, range)
        } else {
            (
                PlaneChart {
                    z0: 0.0,
                    dz: 1.0,
                    w0: h / rho,
                    dw: -n.z / rho,
                },
                self.z,
            )
        };
        let chord = |x| {
            let (z, w) = chart.at(x);
            let r = self.radial(z);
            (z, w, r, circle_half_chord(r.max(0.0), w.abs()))
        };
        let relation = |x| {
            let (z, w) = chart.at(x);
            w.abs() - self.radial(z)
        };
        let derivative = |x| {
            let (z, w) = chart.at(x);
            unit_sign(w) * chart.dw - self.rate(z, chart.dz)
        };
        let fast = self.fast_segment;
        let middle = range[0].midpoint(range[1]);
        let witness = || {
            fast.then(|| {
                // On each side of w = 0, the minimizing point has the radius
                // slope equal to the plane's transverse slope. Each candidate
                // only has to witness the sublevel set. Uncertain misses use
                // the full derivative bracket below.
                let [a, b] = range;
                let angle_scale =
                    self.radius * chart.dz.signum() / chipwise_trig::hypot(chart.dz, chart.dw);
                let stationary = |sign: f64| {
                    let axial = -sign * chart.dw * angle_scale;
                    (((self.center_z - chart.z0) + axial) / chart.dz).clamp(a, b)
                };
                [
                    a,
                    b,
                    middle,
                    stationary(-1.0),
                    stationary(1.0),
                    (-chart.w0 / chart.dw).clamp(a, b),
                ]
                .into_iter()
                .filter(|x| x.is_finite())
                .map(|x| (x, relation(x)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(x, _)| x)
                .unwrap_or(middle)
            })
        };
        let seed = |outside: f64, inside: f64| {
            // One side of |w| = r crosses at the intersection of the
            // chart's line and the circle in (r, z). Near tangency or an
            // ill-conditioned intersection, the returned seed is merely
            // a trial point and the sign bracket remains authoritative.
            let sign = unit_sign(chart.at(outside).1);
            let (z, w) = chart.at(middle);
            let origin = Vec2::new(sign * w - self.center_r, z - self.center_z);
            let line = Vec2::new(sign * chart.dw, chart.dz);
            let speed = line.length();
            let unit = line / speed;
            let distance = origin.perp_dot(unit).abs();
            let half = circle_half_chord(self.radius, distance);
            let side = (outside - inside).signum();
            middle + (side * half - origin.dot(unit)) / speed
        };
        let Some(endpoints) = sublevel(range, relation, derivative, eps, witness, seed, fast)
        else {
            return;
        };
        let [lo, hi] = endpoints.map(|end| end.root.value);
        let linear = parameter.z * chart.dz + parameter.truncate().dot(across) * chart.dw;
        let sideways = parameter.truncate().dot(along);
        for end in endpoints {
            let (z, w, _, reach) = chord(end.root.value);
            let base = w * across;
            if end.boundary {
                // The limiting chord is a single point. Its displacement
                // along the linear cast coordinate follows from the bracket.
                visit(base.extend(z), linear.abs() * end.root.width);
            } else {
                visit((base + reach * along).extend(z), 0.0);
                visit((base - reach * along).extend(z), 0.0);
            }
        }
        if lo >= hi || sideways == 0.0 {
            return;
        }
        let side_weight = sideways.abs();
        for sign in [-1.0, 1.0] {
            let linear = -sign * linear;
            let derivative = |x| {
                let (z, w, r, reach) = chord(x);
                let speed = r.mul_add(self.rate(z, chart.dz), -w * chart.dw);
                linear + side_weight * slope(speed, reach)
            };
            let objective_differential = |x: f64| {
                let (z, w) = chart.at(x);
                let (r, dr, ddr) = self.differential(z, chart.dz);
                let reach = circle_half_chord(r.max(0.0), w.abs());
                let rate = r.mul_add(dr, -w * chart.dw) / reach;
                let second = (dr.powi(2) + r * ddr - chart.dw.powi(2) - rate.powi(2)) / reach;
                (-linear - side_weight * rate, -side_weight * second)
            };
            let bracket = fast
                .then(|| {
                    newton_bracket(
                        [lo, hi],
                        lo.midpoint(hi),
                        |x| -derivative(x),
                        objective_differential,
                    )
                })
                .flatten();
            let [left, right] = derivative_bracket(bracket.unwrap_or([lo, hi]), |x| -derivative(x));
            let mid = left.midpoint(right);
            // Centering the objective removes an irrelevant large intercept.
            let objective = |x| linear * (x - mid) + side_weight * chord(x).3;
            let x = [left, mid, right]
                .into_iter()
                .max_by(|&a, &b| objective(a).total_cmp(&objective(b)))
                .unwrap_or(mid);
            let width = if left == right {
                0.0
            } else {
                // Both tangents upper-bound the concave objective on the
                // root bracket. Either can be infinite at a radial tangent.
                let left_upper = objective(left) + derivative(left).max(0.0) * (right - left);
                let right_upper = objective(right) + (-derivative(right)).max(0.0) * (right - left);
                (left_upper.min(right_upper) - objective(x)).max(0.0)
            };
            let (z, w, _, reach) = chord(x);
            let side = -(sign * sideways).signum();
            visit((w * across + side * reach * along).extend(z), width);
        }
    }
}

#[derive(Clone, Copy)]
struct PlaneChart {
    z0: f64,
    dz: f64,
    w0: f64,
    dw: f64,
}

impl PlaneChart {
    fn at(self, x: f64) -> (f64, f64) {
        (self.dz.mul_add(x, self.z0), self.dw.mul_add(x, self.w0))
    }
}

fn unit_sign(x: f64) -> f64 {
    if x == 0.0 { 0.0 } else { x.signum() }
}

fn slope(numerator: f64, denominator: f64) -> f64 {
    if numerator == 0.0 {
        0.0
    } else {
        numerator / denominator
    }
}

fn affine_clip(
    mut input: [f64; 2],
    origin: f64,
    speed: f64,
    output: [f64; 2],
    eps: f64,
) -> Option<[f64; 2]> {
    let [a, b] = input.map(|x| speed.mul_add(x, origin));
    if a.min(b) > output[1] + eps || a.max(b) < output[0] - eps {
        return None;
    }
    if speed != 0.0 {
        let [lo, hi] = if speed > 0.0 {
            output
        } else {
            [output[1], output[0]]
        };
        if (a - lo) * speed < 0.0 {
            input[0] = input[0].max((lo - origin) / speed);
        }
        if (b - hi) * speed > 0.0 {
            input[1] = input[1].min((hi - origin) / speed);
        }
    }
    (input[0] <= input[1]).then_some(input)
}

// A zero derivative, or a change from negative to positive, brackets
// a minimizer of a convex function. The chosen subgradient at a kink
// preserves the minimizer even if it has either sign.
fn derivative_bracket(mut range: [f64; 2], derivative: impl Fn(f64) -> f64) -> [f64; 2] {
    if derivative(range[0]) >= 0.0 {
        return [range[0]; 2];
    }
    if derivative(range[1]) <= 0.0 {
        return [range[1]; 2];
    }
    for _ in 0..80 {
        let [lo, hi] = range;
        let mid = lo.midpoint(hi);
        if mid == lo || mid == hi {
            break;
        }
        let slope = derivative(mid);
        if slope == 0.0 {
            return [mid; 2];
        }
        range[usize::from(slope > 0.0)] = mid;
    }
    range
}

// Newton supplies trial points. Return a sign bracket evaluated with the
// reference function; a singular derivative, grazing root or slow iteration
// can always use the original monotone bisection.
fn newton_bracket(
    mut range: [f64; 2],
    mut x: f64,
    value: impl Fn(f64) -> f64,
    sample: impl Fn(f64) -> (f64, f64),
) -> Option<[f64; 2]> {
    let [lo, hi] = range;
    if value(lo) >= 0.0 {
        return Some([lo; 2]);
    }
    if value(hi) <= 0.0 {
        return Some([hi; 2]);
    }
    if !(lo..=hi).contains(&x) {
        x = lo.midpoint(hi);
    }
    for _ in 0..12 {
        let (y, rate) = sample(x);
        if !y.is_finite() {
            return None;
        }
        let pad = 4.0 * f64::EPSILON * x.abs().max(1.0);
        let next = x - y / rate;
        if (next - x).abs() <= 0.5 * pad {
            let a = (x - pad).max(lo);
            let b = (x + pad).min(hi);
            if value(a) <= 0.0 && value(b) >= 0.0 {
                return Some([a, b]);
            }
            return None;
        }
        range[usize::from(y > 0.0)] = x;
        x = if next > range[0] && next < range[1] {
            next
        } else {
            range[0].midpoint(range[1])
        };
    }
    None
}

#[derive(Clone, Copy)]
struct Endpoint {
    root: Root,
    boundary: bool,
}

// A convex function's sublevel set is an interval. Find an interior
// witness first, then retain a sign bracket at each unclipped boundary.
fn sublevel(
    range: [f64; 2],
    value: impl Fn(f64) -> f64,
    derivative: impl Fn(f64) -> f64,
    eps: f64,
    witness: impl FnOnce() -> Option<f64>,
    seed: impl Fn(f64, f64) -> f64,
    fast: bool,
) -> Option<[Endpoint; 2]> {
    let f = range.map(&value);
    if f[0] <= 0.0 && f[1] <= 0.0 {
        return Some(std::array::from_fn(|i| Endpoint {
            root: Root {
                value: range[i],
                width: 0.0,
            },
            boundary: f[i].abs() <= eps,
        }));
    }

    let (best, minimum_width) = if let Some(x) = witness().filter(|&x| value(x) < -eps) {
        (x, 0.0)
    } else {
        let bracket = derivative_bracket(range, &derivative);
        let best = [bracket[0], bracket[0].midpoint(bracket[1]), bracket[1]]
            .into_iter()
            .chain(range)
            .min_by(|&a, &b| value(a).total_cmp(&value(b)))?;
        (best, bracket[1] - bracket[0])
    };
    let minimum = value(best);
    if minimum > eps {
        return None;
    }
    if minimum >= 0.0 {
        return Some(
            [Endpoint {
                root: Root {
                    value: best,
                    width: minimum_width,
                },
                boundary: true,
            }; 2],
        );
    }

    Some(std::array::from_fn(|i| {
        if f[i] <= 0.0 {
            return Endpoint {
                root: Root {
                    value: range[i],
                    width: 0.0,
                },
                boundary: f[i].abs() <= eps,
            };
        }
        let mut inside = best;
        let mut outside = range[i];
        if fast {
            let sign = if outside > inside { 1.0 } else { -1.0 };
            let interval = [inside.min(outside), inside.max(outside)];
            let rooted = newton_bracket(
                interval,
                seed(outside, inside),
                |x| sign * value(x),
                |x| (sign * value(x), sign * derivative(x)),
            );
            if let Some([lo, hi]) = rooted {
                let (a, b) = if sign > 0.0 { (lo, hi) } else { (hi, lo) };
                if value(a) <= 0.0 && value(b) > 0.0 {
                    (inside, outside) = (a, b);
                }
            }
        }
        for _ in 0..80 {
            let mid = inside.midpoint(outside);
            if mid == inside || mid == outside {
                break;
            }
            if value(mid) <= 0.0 {
                inside = mid;
            } else {
                outside = mid;
            }
        }
        Endpoint {
            root: Root {
                value: inside,
                width: (inside - outside).abs(),
            },
            boundary: true,
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BARREL: Arc = Arc {
        center_r: -180.0,
        center_z: 2.9,
        radius: 184.0,
        z: [0.0, 12.0],
        fast_segment: true,
    };

    #[test]
    fn shallow_vertex_ray_brackets_both_crown_intersections() {
        let arc = BARREL;
        let p = Vec3::new(22.0, 1.35, 4.3);
        let d = Vec3::new(1.0, 0.0, 1e-9).normalize();
        let [Some(a), Some(b)] = arc.vertex(p, d, [-80.0, 80.0], 1e-12) else {
            panic!("expected two boundary roots");
        };
        assert!(a.value < 22.0 && b.value > 22.0);
        let residual = |t: f64| {
            let q = p - t * d;
            q.truncate().length() - arc.radial(q.z)
        };
        for root in [a, b] {
            assert!(root.width < 1e-10);
            assert!(residual(root.value).abs() < 1e-11);
        }
        assert!(residual(a.value - 1e-8) > 0.0);
        assert!(residual(b.value + 1e-8) > 0.0);
    }

    #[test]
    fn almost_horizontal_edge_plane_contains_the_dense_crown_extreme() {
        let arc = BARREL;
        let n = Vec3::new(1e-9, 0.0, 1.0).normalize();
        let h = 4.4;
        let p = Vec3::new(-0.3, 0.8, 0.4);
        let mut extrema = [f64::INFINITY, f64::NEG_INFINITY];
        arc.edge(n, h, p, 1e-12, |q, width| {
            assert!((n.dot(q) - h).abs() < 1e-13);
            assert!((q.truncate().length() - arc.radial(q.z)).abs() < 1e-10);
            assert!(width < 1e-9);
            let time = q.dot(p);
            extrema[0] = extrema[0].min(time - width);
            extrema[1] = extrema[1].max(time + width);
        });
        assert!(extrema[0].is_finite() && extrema[1].is_finite());
        for i in -10_000..=10_000 {
            let x = f64::from(i) * 0.0004;
            let z = (h - n.x * x) / n.z;
            let r = arc.radial(z);
            if x.abs() <= r {
                let y = (r - x.abs()).sqrt() * (r + x.abs()).sqrt();
                for q in [Vec3::new(x, y, z), Vec3::new(x, -y, z)] {
                    assert!(extrema[0] - 1e-10 <= q.dot(p));
                    assert!(q.dot(p) <= extrema[1] + 1e-10);
                }
            }
        }
    }
}
