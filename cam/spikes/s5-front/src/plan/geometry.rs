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
