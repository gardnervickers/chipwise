use crate::section::Point;

pub(super) fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

pub(super) fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

pub(super) fn scale(p: Point, k: f64) -> Point {
    [p[0] * k, p[1] * k]
}

pub(super) fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

pub(super) fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub(super) fn unit(p: Point) -> Point {
    let length = p[0].hypot(p[1]);
    if length > 1e-10 {
        scale(p, length.recip())
    } else {
        [0.0, 0.0]
    }
}

pub(super) fn left(p: Point) -> Point {
    [-p[1], p[0]]
}

pub(super) fn lerp(a: Point, b: Point, t: f64) -> Point {
    add(a, scale(sub(b, a), t))
}

pub(super) fn segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let d = sub(b, a);
    let length_squared = dot(d, d);
    if length_squared < 1e-16 {
        return distance(p, a);
    }
    distance(
        p,
        lerp(a, b, (dot(sub(p, a), d) / length_squared).clamp(0.0, 1.0)),
    )
}

pub(super) fn proper_crossing(a: Point, b: Point, c: Point, d: Point) -> bool {
    if (0..2).any(|i| a[i].max(b[i]) <= c[i].min(d[i]) || c[i].max(d[i]) <= a[i].min(b[i])) {
        return false;
    }
    intersection(a, b, c, d).is_some()
}

pub(super) fn intersection(a: Point, b: Point, c: Point, d: Point) -> Option<(f64, f64)> {
    let cross = |u: Point, v: Point| u[0] * v[1] - u[1] * v[0];
    let ab = sub(b, a);
    let cd = sub(d, c);
    let determinant = cross(ab, cd);
    if determinant.abs() <= 1e-10 {
        return None;
    }
    let ac = sub(c, a);
    let t = cross(ac, cd) / determinant;
    let u = cross(ac, ab) / determinant;
    ((1e-7..1.0 - 1e-7).contains(&t) && (1e-7..1.0 - 1e-7).contains(&u)).then_some((t, u))
}

#[derive(Clone, Copy)]
pub(super) struct ChordBounds {
    low: Point,
    high: Point,
}

impl ChordBounds {
    pub(super) fn new(a: Point, b: Point) -> Self {
        Self {
            low: [a[0].min(b[0]), a[1].min(b[1])],
            high: [a[0].max(b[0]), a[1].max(b[1])],
        }
    }

    pub(super) fn include(&mut self, p: Point) {
        for (axis, value) in p.into_iter().enumerate() {
            self.low[axis] = self.low[axis].min(value);
            self.high[axis] = self.high[axis].max(value);
        }
    }

    pub(super) fn overlaps(self, other: Self) -> bool {
        (0..2).all(|i| self.high[i] >= other.low[i] && other.high[i] >= self.low[i])
    }
}
