//! Root brackets and cancellation-resistant quadratic intersections.

#[derive(Clone, Copy, Default)]
pub(super) struct Root {
    pub(super) value: f64,
    pub(super) width: f64,
}

// Ordered roots with the cancellation-free quadratic formula.
pub(super) fn quadratic(a: f64, b: f64, c: f64) -> [Option<f64>; 2] {
    if a == 0.0 {
        return [(b != 0.0).then(|| -c / b), None];
    }
    let det = b.mul_add(b, -4.0 * a * c);
    if det < -16.0 * f64::EPSILON * ((b * b).abs() + (4.0 * a * c).abs()) {
        return [None, None];
    }
    let q = -0.5 * (b + det.max(0.0).sqrt().copysign(b));
    if det <= 0.0 || q == 0.0 {
        return [Some(-0.5 * b / a), None];
    }
    let (x, y) = (q / a, c / q);
    [Some(x.min(y)), Some(x.max(y))]
}
