//! Smooth small positional kinks before resolving the feed-dependent axis.

use chipwise_geom::{Point3, Unit3, Vec3};

type Vertex<T> = (Point3, T);

pub(super) fn points(points: Vec<Point3>, tolerance: f64) -> Vec<Point3> {
    smooth(
        points.into_iter().map(|point| (point, ())).collect(),
        tolerance,
        |(), (), _| Some(()),
    )
    .into_iter()
    .map(|(point, ())| point)
    .collect()
}

pub(super) fn with_directions(vertices: Vec<Vertex<Unit3>>, tolerance: f64) -> Vec<Vertex<Unit3>> {
    smooth(vertices, tolerance, interpolate_direction)
}

fn smooth<T: Copy + PartialEq>(
    vertices: Vec<Vertex<T>>,
    tolerance: f64,
    interpolate: impl Fn(T, T, f64) -> Option<T>,
) -> Vec<Vertex<T>> {
    if vertices.len() < 3 {
        return vertices;
    }
    let source = Source::new(&vertices);
    let length = source.length();
    if !length.is_finite() || length == 0.0 {
        return vertices;
    }
    // Choose an initial neighborhood from the chord-error scaling on a
    // smooth curve, then certify the actual deviation on this guide.
    let mut radius = (length * tolerance).sqrt().min(length / 2.0);
    while radius > 64.0 * f64::EPSILON * length {
        if let Some(smoothed) = source.smooth(radius, tolerance, &interpolate) {
            return smoothed;
        }
        radius *= 0.5;
    }
    vertices
}

struct Source<'a, T> {
    vertices: &'a [Vertex<T>],
    distances: Vec<f64>,
    integrals: Vec<Vec3>,
    origin: Point3,
    last: Vec3,
    closed: bool,
}

impl<'a, T: Copy + PartialEq> Source<'a, T> {
    fn new(vertices: &'a [Vertex<T>]) -> Self {
        let origin = vertices[0].0;
        let mut distances = vec![0.0];
        let mut integrals = vec![Vec3::ZERO];
        for pair in vertices.windows(2) {
            let [a, b] = [pair[0].0 - origin, pair[1].0 - origin];
            let width = b.distance(a);
            distances.push(distances.last().unwrap() + width);
            integrals.push(integrals.last().unwrap() + width * a.midpoint(b));
        }
        Self {
            vertices,
            distances,
            integrals,
            origin,
            last: vertices.last().unwrap().0 - origin,
            closed: vertices.first() == vertices.last(),
        }
    }

    fn length(&self) -> f64 {
        *self.distances.last().unwrap()
    }

    fn integral(&self, s: f64) -> Vec3 {
        if !s.is_finite() {
            return Vec3::NAN;
        }
        let length = self.length();
        let total = *self.integrals.last().unwrap();
        // Continue a closed loop periodically. Odd reflection of the open
        // curve at each endpoint preserves its original start and end.
        if s < 0.0 {
            return if self.closed {
                self.integral(length + s) - total
            } else {
                self.integral(-s)
            };
        }
        if s >= length {
            return if s == length {
                total
            } else if self.closed {
                total + self.integral(s - length)
            } else {
                let offset = s - length;
                2.0 * offset * self.last + self.integral(length - offset)
            };
        }
        let i = self.distances.partition_point(|distance| *distance <= s) - 1;
        let a = self.vertices[i].0 - self.origin;
        let b = self.vertices[i + 1].0 - self.origin;
        let width = s - self.distances[i];
        let fraction = width / (self.distances[i + 1] - self.distances[i]);
        self.integrals[i] + width * a.midpoint(a.lerp(b, fraction))
    }

    fn smooth(
        &self,
        radius: f64,
        tolerance: f64,
        interpolate: &impl Fn(T, T, f64) -> Option<T>,
    ) -> Option<Vec<Vertex<T>>> {
        let mut smoothed = Vec::<Vertex<T>>::with_capacity(self.vertices.len());
        for (i, pair) in self.vertices.windows(2).enumerate() {
            let [a, b] = [pair[0], pair[1]];
            let start = self.distances[i];
            let width = self.distances[i + 1] - start;
            if width <= 0.0 {
                return None;
            }
            let step = radius / 4.0;
            // Near a junction, sample the smooth mean more closely than the
            // source. Farther than one radius from both ends its average is
            // exactly the original straight chord.
            let count = (width / step).ceil().clamp(1.0, 8.0) as usize;
            let samples = (0..count).map(|i| {
                if width <= 8.0 * step {
                    width * (i as f64 / count as f64)
                } else if i < 5 {
                    step * i as f64
                } else {
                    width - step * (8 - i) as f64
                }
            });
            for offset in samples {
                let s = start + offset;
                let t = offset / width;
                let from = a.0.lerp(b.0, t);
                let point = if s == 0.0 && !self.closed {
                    self.origin
                } else {
                    let integral = self.integral(s + radius) - self.integral(s - radius);
                    self.origin + integral / (2.0 * radius)
                };
                // Both guides are linear between these paired parameters,
                // and every original vertex is included. Convexity extends
                // this endpoint check across each entire chord.
                if !point.is_finite()
                    || point.distance(from) > tolerance
                    || smoothed.last().is_some_and(|last| last.0 == point)
                {
                    return None;
                }
                smoothed.push((point, interpolate(a.1, b.1, t)?));
            }
        }
        let last = if self.closed {
            smoothed[0]
        } else {
            *self.vertices.last().unwrap()
        };
        if smoothed.last()?.0 == last.0 {
            return None;
        }
        smoothed.push(last);
        Some(smoothed)
    }
}

// Keep the projection ray parallel to the original ray at the paired location.
fn interpolate_direction(a: Unit3, b: Unit3, fraction: f64) -> Option<Unit3> {
    let angle = a.angle_to(&b);
    if angle <= 16.0 * f64::EPSILON || fraction == 0.0 {
        return Some(a);
    }
    if std::f64::consts::PI - angle <= 16.0 * f64::EPSILON {
        return None;
    }
    let first = (angle * (1.0 - fraction)).sin();
    let second = (angle * fraction).sin();
    Unit3::new(a.get() * first + b.get() * second)
}
