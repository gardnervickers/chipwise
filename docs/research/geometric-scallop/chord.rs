type Point = [f64; 3];

// Lowest hemisphere at this XY along one linear tool-tip segment. In the
// plane of travel, minimize z(s) - sqrt(q² - s²) with s measured from
// the perpendicular foot and q the sphere's radius in that section.
pub(super) fn height(xy: [f64; 2], a: Point, b: Point, r: f64) -> f64 {
    lowest(xy, a, b, r).0
}

// The height above, with the segment parameter of the ball pose reaching it.
pub(super) fn lowest([x, y]: [f64; 2], a: Point, b: Point, r: f64) -> (f64, f64) {
    let (dx, dy, dz) = (b[0] - a[0], b[1] - a[1], b[2] - a[2]);
    let (u, v) = (x - a[0], y - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 {
        if dz < 0.0 { 1.0 } else { 0.0 }
    } else {
        let cross = u * dy - v * dx;
        let q2 = r * r - cross * cross / l2;
        if q2 < 0.0 {
            return (f64::INFINITY, 0.0);
        }
        ((u * dx + v * dy) / l2 - dz * (q2 / (l2 * (l2 + dz * dz))).sqrt()).clamp(0.0, 1.0)
    };
    let h2 = r * r - (u - t * dx).powi(2) - (v - t * dy).powi(2);
    if h2 < 0.0 {
        (f64::INFINITY, t)
    } else {
        (a[2] + t * dz + r - h2.sqrt(), t)
    }
}
