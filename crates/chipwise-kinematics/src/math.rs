use crate::Error;

pub type Point = [f64; 3];
/// A row-major rigid 4 × 4 matrix with translation in the last column.
pub type Transform = [f64; 16];

#[rustfmt::skip]
pub const IDENTITY: Transform = [
    1.0, 0.0, 0.0, 0.0,
    0.0, 1.0, 0.0, 0.0,
    0.0, 0.0, 1.0, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

pub fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn scale(p: Point, factor: f64) -> Point {
    p.map(|coordinate| coordinate * factor)
}

pub fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn norm(p: Point) -> f64 {
    dot(p, p).sqrt()
}

pub fn normalize(p: Point) -> Option<Point> {
    if p.into_iter().any(|coordinate| !coordinate.is_finite()) {
        return None;
    }
    let max = p.into_iter().map(f64::abs).fold(0.0, f64::max);
    if max == 0.0 {
        return None;
    }
    let scaled = p.map(|coordinate| coordinate / max);
    Some(scale(scaled, 1.0 / norm(scaled)))
}

/// Right-handed rotation about a unit axis.
pub fn rotate(p: Point, axis: Point, radians: f64) -> Point {
    let (sin, cos) = radians.sin_cos();
    rotate_with(p, axis, sin, cos)
}

pub(crate) fn rotate_with(p: Point, axis: Point, sin: f64, cos: f64) -> Point {
    add(
        add(scale(p, cos), scale(cross(axis, p), sin)),
        scale(axis, dot(axis, p) * (1.0 - cos)),
    )
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame(Transform);

impl Frame {
    pub const fn identity() -> Self {
        Self(IDENTITY)
    }

    pub fn new(m: Transform) -> Result<Self, Error> {
        let x = [m[0], m[1], m[2]];
        let y = [m[4], m[5], m[6]];
        let z = [m[8], m[9], m[10]];
        let valid = m.iter().all(|v| v.is_finite())
            && m[12..16] == [0.0, 0.0, 0.0, 1.0]
            && (dot(x, x) - 1.0).abs() < 1e-8
            && (dot(y, y) - 1.0).abs() < 1e-8
            && norm(sub(cross(x, y), z)) < 1e-8
            && (dot(z, z) - 1.0).abs() < 1e-8;
        valid.then_some(Self(m)).ok_or(Error::InvalidFrame)
    }

    pub fn matrix(self) -> Transform {
        self.0
    }

    pub fn work_vector(self, p: Point) -> Point {
        let m = self.0;
        [
            dot([m[0], m[1], m[2]], p),
            dot([m[4], m[5], m[6]], p),
            dot([m[8], m[9], m[10]], p),
        ]
    }

    pub fn work_point(self, p: Point) -> Point {
        add(self.work_vector(p), self.translation())
    }

    pub fn part_vector(self, p: Point) -> Point {
        let m = self.0;
        [
            dot([m[0], m[4], m[8]], p),
            dot([m[1], m[5], m[9]], p),
            dot([m[2], m[6], m[10]], p),
        ]
    }

    pub fn part_point(self, p: Point) -> Point {
        self.part_vector(sub(p, self.translation()))
    }

    fn translation(self) -> Point {
        [self.0[3], self.0[7], self.0[11]]
    }
}
