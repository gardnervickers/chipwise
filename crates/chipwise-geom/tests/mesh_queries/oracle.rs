//! Small brute-force references independent of the production BVH and kernels.

use chipwise_geom::{Point3, Vec3};

// Möller–Trumbore is suitable for the randomized oracle, which excludes
// crafted grazing cases. Those use analytic expected values instead.
pub fn ray_parameter(origin: Point3, direction: Vec3, [a, b, c]: [Point3; 3]) -> Option<f64> {
    let ab = b - a;
    let ac = c - a;
    let cross = direction.cross(ac);
    let determinant = ab.dot(cross);
    if determinant.abs() < 1e-14 {
        return None;
    }
    let offset = origin - a;
    let u = offset.dot(cross) / determinant;
    let side = offset.cross(ab);
    let v = direction.dot(side) / determinant;
    let t = ac.dot(side) / determinant;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t >= 0.0).then_some(t)
}

fn closest_on_segment(point: Point3, a: Point3, b: Point3) -> Point3 {
    let direction = b - a;
    if direction == Vec3::ZERO {
        return a;
    }
    a + direction * ((point - a).dot(direction) / direction.length_squared()).clamp(0.0, 1.0)
}

pub fn closest_on_triangle(point: Point3, triangle: [Point3; 3]) -> Point3 {
    let [a, b, c] = triangle;
    let normal = (b - a).cross(c - a).normalize();
    let projection = point - normal * (point - a).dot(normal);
    let edges = [(a, b), (b, c), (c, a)];
    if edges
        .into_iter()
        .all(|(start, end)| (end - start).cross(projection - start).dot(normal) >= 0.0)
    {
        return projection;
    }
    edges
        .into_iter()
        .map(|(start, end)| closest_on_segment(point, start, end))
        .min_by(|a, b| {
            point
                .distance_squared(*a)
                .total_cmp(&point.distance_squared(*b))
        })
        .unwrap()
}

fn segment_distance_squared(a: Point3, b: Point3, c: Point3, d: Point3) -> f64 {
    let mut distance = [
        a.distance_squared(closest_on_segment(a, c, d)),
        b.distance_squared(closest_on_segment(b, c, d)),
        c.distance_squared(closest_on_segment(c, a, b)),
        d.distance_squared(closest_on_segment(d, a, b)),
    ]
    .into_iter()
    .fold(f64::INFINITY, f64::min);

    // The closest pair in the interiors has a displacement perpendicular to
    // both segments. The endpoints already handle the parallel case.
    let u = b - a;
    let v = d - c;
    let n = u.cross(v);
    let determinant = n.length_squared();
    if determinant > 0.0 {
        let s = (c - a).cross(v).dot(n) / determinant;
        let t = (c - a).cross(u).dot(n) / determinant;
        if (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t) {
            distance = distance.min((a + s * u).distance_squared(c + t * v));
        }
    }
    distance
}

pub fn segment_triangle_distance(a: Point3, b: Point3, triangle: [Point3; 3]) -> f64 {
    if ray_parameter(a, b - a, triangle).is_some_and(|t| t <= 1.0) {
        return 0.0;
    }
    let [p, q, r] = triangle;
    [
        a.distance_squared(closest_on_triangle(a, triangle)),
        b.distance_squared(closest_on_triangle(b, triangle)),
        segment_distance_squared(a, b, p, q),
        segment_distance_squared(a, b, q, r),
        segment_distance_squared(a, b, r, p),
    ]
    .into_iter()
    .fold(f64::INFINITY, f64::min)
    .sqrt()
}
