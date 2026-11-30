//! Transverse intersections with a concave meridian radius.

use chipwise_geom::{Vec2, Vec3};

use super::polynomial::Root;
use super::surface::circle_half_chord;

/// Positive branch of a meridian circle on a closed axial interval.
pub(super) struct Arc {
    pub(super) center_r: f64,
    pub(super) center_z: f64,
    pub(super) radius: f64,
    pub(super) z: [f64; 2],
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
        let Some(interval) = sublevel(range, value, derivative, eps) else {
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
        let rho = n.x.hypot(n.y);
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
        let Some(endpoints) = sublevel(range, relation, derivative, eps) else {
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
            let [left, right] = derivative_bracket([lo, hi], |x| -derivative(x));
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

    let bracket = derivative_bracket(range, derivative);
    let best = [bracket[0], bracket[0].midpoint(bracket[1]), bracket[1]]
        .into_iter()
        .chain(range)
        .min_by(|&a, &b| value(a).total_cmp(&value(b)))?;
    let minimum = value(best);
    if minimum > eps {
        return None;
    }
    if minimum >= 0.0 {
        return Some(
            [Endpoint {
                root: Root {
                    value: best,
                    width: bracket[1] - bracket[0],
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
