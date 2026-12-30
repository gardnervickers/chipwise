//! A strip in the plane normal to the tool. The boundary must be simple,
//! and each bilinear cell must have the same nonzero orientation everywhere.
use chipwise_geom::{
    Point2,
    plane2d::{Contour2, Region2},
};

pub(super) type Pair = [Point2; 2];

pub(super) struct Ribbon {
    pub stations: Vec<Pair>,
    pub area: Region2,
}

struct Rail {
    vertices: Vec<Point2>,
    knots: Vec<f64>,
    length: f64,
}

impl Rail {
    fn new(vertices: Vec<Point2>) -> Result<Self, &'static str> {
        if vertices.len() < 2 || vertices.len() > 16384 {
            return Err("Each projected guide needs 2 to 16,384 vertices.");
        }
        let mut knots = vec![0.];
        let mut length = 0.;
        for w in vertices.windows(2) {
            let distance = w[0].distance(w[1]);
            if !distance.is_finite() || distance <= 1e-8 {
                return Err(
                    "A guide collapses along the tool axis. Pick a different edge or index.",
                );
            }
            length += distance;
            knots.push(length);
        }
        if !length.is_finite() {
            return Err("Invalid projected guide length.");
        }
        for t in &mut knots {
            *t /= length;
        }
        Ok(Self {
            vertices,
            knots,
            length,
        })
    }

    fn at(&self, t: f64) -> Point2 {
        let k = self
            .knots
            .partition_point(|&x| x < t)
            .clamp(1, self.knots.len() - 1);
        let u = (t - self.knots[k - 1]) / (self.knots[k] - self.knots[k - 1]);
        self.vertices[k - 1].lerp(self.vertices[k], u)
    }
}

fn area(vertices: &[Point2]) -> f64 {
    let o = vertices[0];
    vertices
        .windows(2)
        .map(|s| (s[0] - o).perp_dot(s[1] - o))
        .sum()
}

fn validate(a: &[Point2], b: &[Point2], closed: bool) -> Result<Region2, &'static str> {
    const INVALID: &str = "Use two non-crossing guides. Open ends must join directly. Closed guides must be nested without touching.";
    let contour = |path: Vec<_>| Contour2::from_bulges(&path, true, 1e-8).map_err(|_| INVALID);
    let points = |p: &[Point2]| {
        p[..p.len() - usize::from(closed)]
            .iter()
            .map(|q| q.extend(0.).to_array())
            .collect::<Vec<_>>()
    };
    let contours = if closed {
        vec![contour(points(a))?, contour(points(b))?]
    } else {
        vec![contour(
            points(a)
                .into_iter()
                .chain(points(b).into_iter().rev())
                .collect(),
        )?]
    };
    let region = Region2::from_contours(contours, 1e-8).map_err(|_| INVALID)?;
    if region.components().len() != 1 || region.components()[0].holes.len() != usize::from(closed) {
        return Err(INVALID);
    }
    Ok(region)
}

const AMBIGUOUS: &str =
    "The guide correspondence is ambiguous. Select shorter guides with matching ends.";

// Minimize RMS rung length over a periodic phase, independent of the
// authored seam. Bracket every sampled local minimum and reject ties.
fn phase(a: &Rail, b: &Rail, eps: f64, stop: &impl Fn() -> bool) -> Result<f64, &'static str> {
    const M: usize = 128;
    let grid = |i: usize| i as f64 / M as f64;
    // Between two consecutive knots the rung is linear. Integrate its
    // squared length exactly. Sampling just at vertices biases the phase
    // when one polygon is a refinement of the other.
    let score = |shift: f64| {
        let shift = shift.rem_euclid(1.);
        let mut t = 0.;
        let mut prev = a.at(0.) - b.at(shift);
        let mut sum = 0.;
        let mut i = 1;
        let mut j = b.knots.partition_point(|&x| x <= shift);
        let mut offset = -shift;
        while i < a.knots.len() {
            if j == b.knots.len() {
                j = 1;
                offset += 1.;
            }
            let next = a.knots[i].min(b.knots[j] + offset);
            let d = a.at(next) - b.at((next + shift).rem_euclid(1.));
            sum += (next - t) * (prev.length_squared() + prev.dot(d) + d.length_squared()) / 3.;
            prev = d;
            t = next;
            if next == a.knots[i] {
                i += 1;
            }
            if next == b.knots[j] + offset {
                j += 1;
            }
        }
        sum
    };
    let mut samples = Vec::with_capacity(M);
    for i in 0..M {
        if stop() {
            return Err(super::STOP);
        }
        samples.push(score(grid(i)));
    }
    let mut minima = Vec::new();
    for i in 0..M {
        let x = samples[i];
        if x > samples[(i + M - 1) % M] || x > samples[(i + 1) % M] {
            continue;
        }
        if minima.len() > 8 {
            return Err(AMBIGUOUS);
        }
        let mut lo = grid(i) - grid(1);
        let mut hi = grid(i) + grid(1);
        for _ in 0..40 {
            if stop() {
                return Err(super::STOP);
            }
            let p = lo + (hi - lo) / 3.;
            let q = hi - (hi - lo) / 3.;
            if score(p) < score(q) {
                hi = q;
            } else {
                lo = p;
            }
        }
        let t = (lo + hi) * 0.5;
        minima.push((score(t).sqrt(), t.rem_euclid(1.)));
    }
    minima.sort_by(|a, b| a.0.total_cmp(&b.0));
    let &(best, t) = minima.first().ok_or(AMBIGUOUS)?;
    for &(r, s) in &minima[1..] {
        let d = (t - s).abs();
        if r - best <= eps && d.min(1. - d) * a.length.max(b.length) > eps {
            return Err(AMBIGUOUS);
        }
    }
    Ok(t)
}

impl Ribbon {
    pub fn new(
        [a, mut b]: [Vec<Point2>; 2],
        closed: bool,
        eps: f64,
        stop: impl Fn() -> bool,
    ) -> Result<Self, &'static str> {
        for rail in [&a, &b] {
            if rail.len() < 2
                || (rail.first() == rail.last()) != closed
                || rail.iter().any(|q| !q.is_finite())
            {
                return Err("Select two open chains or two closed loops in the operation plane.");
            }
        }
        if closed {
            if area(&a).signum() != area(&b).signum() {
                b.reverse();
            }
        } else {
            let ends = |b: &[Point2]| a[0].distance(b[0]) + a[a.len() - 1].distance(b[b.len() - 1]);
            let forward = ends(&b);
            b.reverse();
            let backward = ends(&b);
            if (forward - backward).abs() <= eps {
                return Err(AMBIGUOUS);
            }
            if forward < backward {
                b.reverse();
            }
        }
        let a = Rail::new(a)?;
        let b = Rail::new(b)?;
        let area = validate(&a.vertices, &b.vertices, closed)?;
        let shift = if closed {
            phase(&a, &b, eps, &stop)?
        } else {
            0.
        };
        let mut knots = a.knots.clone();
        for &t in &b.knots {
            knots.push((t - shift).rem_euclid(1.));
        }
        knots.sort_by(f64::total_cmp);
        knots.dedup_by(|u, v| (*u - *v).abs() * a.length.max(b.length) < 1e-8);
        *knots.last_mut().unwrap() = 1.;
        let stations = knots
            .into_iter()
            .map(|t| {
                [
                    a.at(t),
                    b.at(if closed {
                        (t + shift).rem_euclid(1.)
                    } else {
                        t
                    }),
                ]
            })
            .collect::<Vec<_>>();
        let mut ribbon = Self { stations, area };
        if closed {
            *ribbon.stations.last_mut().unwrap() = ribbon.stations[0];
        }
        // The Jacobian of a bilinear patch is affine. Checking its four
        // corners suffices. Together with a simple boundary this rules out
        // overlap, even where a remote station approaches the strip.
        let mut sign = 0.;
        for w in ribbon.stations.windows(2) {
            for d in [w[1][0] - w[0][0], w[1][1] - w[0][1]] {
                for rung in [w[0][1] - w[0][0], w[1][1] - w[1][0]] {
                    let j = d.perp_dot(rung);
                    if !j.is_finite()
                        || j.abs() <= 1e-8 * d.length() * rung.length()
                        || j * sign < 0.
                    {
                        return Err(
                            "The guides fold or pinch between matching lengths. Select shorter chains or change the tool direction.",
                        );
                    }
                    sign = j.signum();
                }
            }
        }
        Ok(ribbon)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn open(points: [[f64; 2]; 2]) -> Vec<Point2> {
        points.map(Point2::from_array).to_vec()
    }

    #[test]
    fn corners_are_preserved_and_orientation_follows_the_first_rail() {
        let first = vec![Point2::ZERO, Point2::new(5., 0.), Point2::new(8., 1.)];
        let second = open([[8., 4.], [0., 2.]]);
        let mut previous = None;
        for (mut a, b) in [
            (first.clone(), second.clone()),
            (second.clone(), first.clone()),
        ] {
            let ribbon = Ribbon::new([a.clone(), b.clone()], false, 1e-5, || false).unwrap();
            assert_eq!(ribbon.stations[0][0], a[0]);
            assert_eq!(ribbon.stations.len(), 3);
            assert!(
                ribbon
                    .stations
                    .iter()
                    .flatten()
                    .any(|p| p.distance(first[1]) < 1e-9)
            );
            if let Some(value) = previous {
                assert_eq!(value, ribbon.area.area());
            }
            previous = Some(ribbon.area.area());
            a.reverse();
            let reversed = Ribbon::new([a, b], false, 1e-5, || false).unwrap();
            for (a, b) in ribbon.stations.iter().zip(reversed.stations.iter().rev()) {
                assert!(a[0].distance(b[0]) < 1e-9 && a[1].distance(b[1]) < 1e-9);
            }
        }
    }

    fn rim(radius: f64, center: Point2, shift: usize, steps: usize) -> Vec<Point2> {
        (0..=steps)
            .map(|i| {
                let angle = (i + shift).rem_euclid(steps) as f64 / steps as f64 * TAU;
                let (sin, cos) = chipwise_trig::sin_cos(angle);
                center + radius * Point2::new(cos, sin)
            })
            .collect()
    }

    #[test]
    fn periodic_correspondence_handles_arbitrary_seams_and_winding() {
        let a = rim(4., Point2::X, 0, 64);
        let mut b = rim(7., Point2::ZERO, 23, 128);
        b.reverse();
        let pair = Ribbon::new([a, b], true, 1e-5, || false).unwrap();
        assert_eq!(pair.stations.first(), pair.stations.last());
        assert_eq!(pair.area.components()[0].holes.len(), 1);
        for [x, y] in pair.stations {
            assert!((x - Point2::X).normalize().distance(y.normalize()) < 0.002);
        }
    }

    #[test]
    fn impossible_strips_refuse_before_linking() {
        let a = open([[0., 0.], [10., 0.]]);
        let crossing = vec![
            Point2::new(0., 2.),
            Point2::new(5., -1.),
            Point2::new(10., 2.),
        ];
        let tangent = open([[0., 0.], [10., 2.]]);
        let folded = vec![
            Point2::new(0., 2.),
            Point2::new(8., 2.),
            Point2::new(5., 3.),
            Point2::new(10., 3.),
        ];
        for b in [crossing, tangent, folded] {
            assert!(Ribbon::new([a.clone(), b], false, 1e-5, || false).is_err());
        }
        assert!(matches!(
            Ribbon::new([a, open([[5., 2.], [5., 4.]])], false, 1e-5, || false),
            Err(AMBIGUOUS)
        ));
        let x = rim(2., Point2::ZERO, 0, 48);
        let y = rim(2., Point2::new(8., 0.), 0, 48);
        assert!(Ribbon::new([x, y], true, 1e-5, || false).is_err());
    }
}
