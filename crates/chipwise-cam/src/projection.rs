//! Shared planar predicates for part recognition and setup geometry. Callers
//! express the feature axis as local Z before projecting triangles into XY.

use chipwise_geom::Vec3;

fn side(a: (f64, f64), b: (f64, f64), p: (f64, f64)) -> f64 {
    (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
}
pub(crate) fn inside(c: (f64, f64), t: [(f64, f64); 3]) -> bool {
    // A vertical triangle projects to a line: nothing is inside it, and its edges are measured.
    if side(t[0], t[1], t[2]).abs() < 1e-9 {
        return false;
    }
    let (s1, s2, s3) = (
        side(t[0], t[1], c),
        side(t[1], t[2], c),
        side(t[2], t[0], c),
    );
    (s1 >= 0. && s2 >= 0. && s3 >= 0.) || (s1 <= 0. && s2 <= 0. && s3 <= 0.)
}
pub(crate) fn segment_distance(c: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx * dx + dy * dy;
    let t = if length == 0. {
        0.
    } else {
        (((c.0 - a.0) * dx + (c.1 - a.1) * dy) / length).clamp(0., 1.)
    };
    chipwise_trig::hypot(c.0 - (a.0 + t * dx), c.1 - (a.1 + t * dy))
}
/// Whether the XY projection of a triangle comes within `radius` of `c`.
pub(crate) fn disk_meets(c: (f64, f64), radius: f64, t: &[[f64; 3]; 3]) -> bool {
    let p = t.map(|v| (v[0], v[1]));
    inside(c, p) || (0..3).any(|i| segment_distance(c, p[i], p[(i + 1) % 3]) < radius)
}

pub(crate) fn distance_to_triangle(c: (f64, f64), t: [(f64, f64); 3]) -> f64 {
    if inside(c, t) {
        return 0.;
    }
    (0..3)
        .map(|i| segment_distance(c, t[i], t[(i + 1) % 3]))
        .fold(f64::INFINITY, f64::min)
}

// Analytic STEP origins are reported to six decimal places.
pub(crate) const WALL_EPS: f64 = 1e-6;

/// Does this facet enter a cylindrical interval in its axis frame?
/// A stitched trim sample can depart from the nominal radius. Only a
/// point proven to belong to the wall gets that additional tolerance.
pub(crate) fn bore_intrudes(
    t: [Vec3; 3],
    lo: f64,
    hi: f64,
    radius: f64,
    deflection: f64,
    shared: impl Fn(usize) -> bool,
) -> bool {
    if t.iter().all(|p| p.z <= lo) || t.iter().all(|p| p.z >= hi) {
        return false;
    }
    let mut margin = 0.;
    for (k, p) in t.iter().enumerate() {
        let gap = p.truncate().length() - radius;
        if gap.abs() <= WALL_EPS || (gap.abs() <= deflection && shared(k)) {
            margin = deflection;
        } else if gap < 0. {
            // Material inside the rim, even a lip thinner than one chord.
            margin = 0.;
            break;
        }
    }
    // Clip before projection. A face sloping away below the floor can
    // overlap the disk in projection without entering the open cylinder.
    let mut polygon = [[0.; 3]; 5];
    let mut n = 0;
    for i in 0..3 {
        let (a, b) = (t[i], t[(i + 1) % 3]);
        if (lo..=hi).contains(&a.z) {
            polygon[n] = a.to_array();
            n += 1;
        }
        for z in if b.z > a.z { [lo, hi] } else { [hi, lo] } {
            if a.z.min(b.z) < z && z < a.z.max(b.z) {
                polygon[n] = a.lerp(b, (z - a.z) / (b.z - a.z)).to_array();
                n += 1;
            }
        }
    }
    (2..n).any(|i| {
        disk_meets(
            (0., 0.),
            radius - margin - WALL_EPS,
            &[polygon[0], polygon[i - 1], polygon[i]],
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_shared_trim_can_explain_an_inward_vertex() {
        let triangle = [[2., 0., 1.], [1.99995, 0., 1.], [3., 1., 2.]].map(Vec3::from_array);
        let intersects = |shared| bore_intrudes(triangle, 0., 4., 2., 0.04, |k| k == shared);
        assert!(intersects(0));
        assert!(!intersects(1));
        assert!(bore_intrudes(triangle, 0., 4., 2., 0.00001, |_| true));
    }
}
