//! Plain array vectors and rigid transforms shared by the stock kernel and
//! machine kinematics. Planning geometry uses the typed vectors in
//! [`crate::vector`]; these helpers serve code that stores bare coordinates.

/// Three Cartesian coordinates in millimetres, or a direction.
pub type Point = [f64; 3];
/// A row-major rigid 4 × 4 matrix with translation in the last column.
pub type Transform = [f64; 16];

/// The transform that leaves every point in place.
#[rustfmt::skip]
pub const IDENTITY: Transform = [
    1.0, 0.0, 0.0, 0.0,
    0.0, 1.0, 0.0, 0.0,
    0.0, 0.0, 1.0, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

/// A tool position and orientation in the part frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Tool tip.
    pub tip: Point,
    /// Unit vector from the tip toward the holder in the part frame.
    pub axis: Point,
}

/// Component-wise sum.
pub fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// Component-wise difference.
pub fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Multiply every component by `factor`.
#[inline]
pub fn scale(p: Point, factor: f64) -> Point {
    p.map(|coordinate| coordinate * factor)
}

/// Dot product.
pub fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Right-handed cross product.
pub fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Euclidean length.
pub fn norm(p: Point) -> f64 {
    dot(p, p).sqrt()
}

/// The unit vector along `p`, or `None` for a zero or non-finite vector.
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

/// Right-handed rotation about a unit axis by an angle given as its sine and cosine.
pub fn rotate_with(p: Point, axis: Point, sin: f64, cos: f64) -> Point {
    add(
        add(scale(p, cos), scale(cross(axis, p), sin)),
        scale(axis, dot(axis, p) * (1.0 - cos)),
    )
}
