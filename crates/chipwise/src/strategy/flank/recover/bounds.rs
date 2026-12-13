//! Signed discrepancy of a chart triangle from a ruled wall.
//!
//! d(x, y, z) = y - foot.y + (z - foot.z) * q(x). Between stations q is
//! affine in x, so on the triangle d is a quadratic whose Hessian is the
//! symmetric product of two gradients. Its determinant is never positive,
//! so no slab holds a strict interior extremum and any flat critical line
//! reaches the slab boundary. That boundary is triangle edge pieces plus
//! station lines, where x and q are fixed and d is affine. Their ends lie on
//! the edges, so splitting each edge at the stations and checking each piece's
//! ends and stationary point gives the exact range. Degenerate triangles
//! (a segment, a point, no X extent, no Y or Z extent) need no special case.
//!
//! In floating point the result can differ from the exact range by a few
//! ulps of |y| + |z - foot.z| * |q|. Pad it if a strict bound is needed.
use super::RuledWall;

/// Signed [min, max] discrepancy over the whole triangle. The triangle is
/// assumed to lie within the station span and wall heights; outside the span
/// the end drafts hold. None when an input or the result is not finite.
pub(super) fn bounds(triangle: [[f64; 3]; 3], wall: RuledWall<'_>) -> Option<[f64; 2]> {
    let stations = wall.stations;
    let finite = triangle.iter().flatten().all(|v| v.is_finite())
        && wall.foot.0.is_finite()
        && wall.foot.1.is_finite()
        && stations
            .iter()
            .all(|&(x, q)| x.is_finite() && q.is_finite());
    if !finite || stations.is_empty() {
        return None;
    }
    let (fz, fy) = wall.foot;
    let mut range = [f64::INFINITY, f64::NEG_INFINITY];
    let mut take = |d: f64| {
        if !d.is_finite() {
            return None;
        }
        range[0] = range[0].min(d);
        range[1] = range[1].max(d);
        Some(())
    };
    for i in 0..3 {
        let a = triangle[i];
        let b = triangle[(i + 1) % 3];
        let dx = b[0] - a[0];
        if !dx.is_finite() {
            return None;
        }
        // (t, x, y, z, q) at the ends and at each station crossed inside.
        let at = |t: f64, q: Option<f64>| {
            let p = [0, 1, 2].map(|k| a[k] + t * (b[k] - a[k]));
            (p, q.unwrap_or_else(|| draft(stations, p[0])))
        };
        let mut knots = vec![(0., at(0., None)), (1., at(1., None))];
        let (lo, hi) = (a[0].min(b[0]), a[0].max(b[0]));
        for &(xs, qs) in stations {
            if lo < xs && xs < hi {
                let t = (xs - a[0]) / dx;
                knots.push((t, at(t, Some(qs))));
            }
        }
        knots.sort_unstable_by(|u, v| u.0.total_cmp(&v.0));
        for w in knots.windows(2) {
            let ((p0, q0), (p1, q1)) = (w[0].1, w[1].1);
            let (y0, z0) = (p0[1] - fy, p0[2] - fz);
            let (gy, gz, gq) = (p1[1] - p0[1], p1[2] - p0[2], q1 - q0);
            let d = |u: f64| y0 + u * gy + (z0 + u * gz) * (q0 + u * gq);
            take(d(0.))?;
            take(d(1.))?;
            let curvature = gz * gq;
            if curvature != 0. {
                let linear = gy + gz * q0 + z0 * gq;
                if !linear.is_finite() || !(2. * curvature).is_finite() {
                    return None;
                }
                let u = -linear / (2. * curvature);
                if 0. < u && u < 1. {
                    take(d(u))?;
                }
            }
        }
    }
    (range[0].is_finite() && range[1].is_finite()).then_some(range)
}

/// Piecewise linear draft, held constant beyond the end stations.
fn draft(stations: &[(f64, f64)], x: f64) -> f64 {
    let i = stations.partition_point(|s| s.0 <= x);
    if i == 0 {
        return stations[0].1;
    }
    if i == stations.len() {
        return stations[i - 1].1;
    }
    let ((x0, q0), (x1, q1)) = (stations[i - 1], stations[i]);
    q0 + (q1 - q0) * (x - x0) / (x1 - x0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(stations: &[(f64, f64)]) -> RuledWall<'_> {
        RuledWall {
            foot: (0., 0.),
            top: 10.,
            stations,
        }
    }

    fn close(got: Option<[f64; 2]>, want: [f64; 2]) {
        let got = got.expect("finite bounds");
        assert!(
            (got[0] - want[0]).abs() < 1e-12 && (got[1] - want[1]).abs() < 1e-12,
            "{got:?} != {want:?}"
        );
    }

    #[test]
    fn edge_extremum_between_zero_vertices() {
        // q = x/10, y = 0: d = x*z/10 on x, z >= 0, x + z <= 10.
        // Every vertex gives 0; the maximum is 2.5 at x = z = 5.
        let s = [(0., 0.), (10., 1.)];
        let t = [[0., 0., 10.], [10., 0., 0.], [0., 0., 0.]];
        close(bounds(t, wall(&s)), [0., 2.5]);
    }

    #[test]
    fn kink_crossed_inside_an_edge() {
        // Tent draft peaking at x = 5, z = 1: d = y + q(x) with y in [-1, 0].
        // Vertices give 0, 0, -1; the maximum 1 sits on the kink at y = 0.
        let s = [(0., 0.), (5., 1.), (10., 0.)];
        let t = [[0., 0., 1.], [10., 0., 1.], [0., -1., 1.]];
        close(bounds(t, wall(&s)), [-1., 1.]);
    }

    #[test]
    fn kink_with_descending_edge_and_shifted_foot() {
        // Same tent read right to left, foot at z = 2, y = 3, wall z = 4.
        let s = [(0., 0.), (5., 1.), (10., 0.)];
        let w = RuledWall {
            foot: (2., 3.),
            ..wall(&s)
        };
        let t = [[10., 3., 4.], [0., 3., 4.], [10., 3., 4.]];
        close(bounds(t, w), [0., 2.]);
    }

    #[test]
    fn degenerate_projections() {
        let s = [(0., 0.), (10., 2.)];
        // No X extent: q = 1 and d = y + z is affine.
        let t = [[5., 0., 0.], [5., 1., 2.], [5., -1., 4.]];
        close(bounds(t, wall(&s)), [0., 3.]);
        // A single point.
        close(bounds([[5., 1., 2.]; 3], wall(&s)), [3., 3.]);
        // No Y or Z extent: d = 2*q = 0.4*x over x in [0, 10].
        let t = [[0., 0., 2.], [10., 0., 2.], [4., 0., 2.]];
        close(bounds(t, wall(&s)), [0., 4.]);
        // Collinear vertices along an edge with an interior extremum.
        let s = [(0., 0.), (10., 1.)];
        let t = [[0., 0., 10.], [10., 0., 0.], [2., 0., 8.]];
        close(bounds(t, wall(&s)), [0., 2.5]);
    }

    #[test]
    fn non_finite_input_is_refused() {
        let s = [(0., 0.), (10., 1.)];
        let t = [[0., 0., 0.], [f64::NAN, 0., 0.], [1., 1., 1.]];
        assert!(bounds(t, wall(&s)).is_none());
        let overflow = [[-f64::MAX, 0., 0.], [f64::MAX, 0., 0.], [0., 0., 1.]];
        assert!(bounds(overflow, wall(&s)).is_none());
        let s = [(0., 0.), (10., f64::INFINITY)];
        assert!(bounds([[1., 0., 1.]; 3], wall(&s)).is_none());
    }
}
