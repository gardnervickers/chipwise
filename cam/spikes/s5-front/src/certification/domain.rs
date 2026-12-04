//! Continuous section geometry gate for stay-down routes.

use crate::section::{Point, Section, segments};

use super::{EPS, dot, lerp, overlaps_protected};

const GEOMETRY_TOL: f64 = 1e-6;

fn delta(a: Point, b: Point) -> Point {
    [b[0] - a[0], b[1] - a[1]]
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn point_segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let d = delta(a, b);
    let len_sq = dot(d, d);
    let t = if len_sq > 0.0 {
        (dot(delta(a, p), d) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let [x, y] = delta(p, lerp(a, b, t));
    x.hypot(y)
}

fn crossing(a: Point, b: Point, c: Point, d: Point) -> Option<f64> {
    let u = delta(a, b);
    let v = delta(c, d);
    let w = delta(a, c);
    let den = cross(u, v);
    if den.abs() <= EPS {
        return None;
    }
    let t = cross(w, v) / den;
    let s = cross(w, u) / den;
    ((0.0..=1.0).contains(&t) && (-EPS..=1.0 + EPS).contains(&s)).then_some(t)
}

fn contains(edges: &[(Point, Point)], [x, y]: Point) -> bool {
    let mut winding = 0;
    for &(a, b) in edges {
        if !(a[1].min(b[1]) - GEOMETRY_TOL..=a[1].max(b[1]) + GEOMETRY_TOL).contains(&y) {
            continue;
        }
        if (a[0].min(b[0]) - GEOMETRY_TOL..=a[0].max(b[0]) + GEOMETRY_TOL).contains(&x)
            && point_segment_distance([x, y], a, b) <= GEOMETRY_TOL
        {
            return true;
        }
        if (a[1] > y) != (b[1] > y) && lerp(a, b, (y - a[1]) / (b[1] - a[1]))[0] > x {
            winding += if b[1] > a[1] { 1 } else { -1 };
        }
    }
    winding != 0
}

fn outside_chord(edges: &[(Point, Point)], a: Point, b: Point, band: f64) -> Option<Point> {
    let near_edge = |from: Point, to: Point| {
        band > 0.0
            && edges.iter().any(|&(c, d)| {
                [from, to]
                    .into_iter()
                    .all(|p| point_segment_distance(p, c, d) <= band)
            })
    };
    if !contains(edges, a) && !near_edge(a, a) {
        return Some(a);
    }
    if a == b {
        return None;
    }
    if !contains(edges, b) && !near_edge(b, b) {
        return Some(b);
    }
    // Each interval between boundary crossings has a constant inside/outside
    // classification. This also detects a hole between two legal endpoints.
    let mut breaks: Vec<_> = edges
        .iter()
        .filter_map(|&(c, d)| crossing(a, b, c, d))
        .collect();
    breaks.extend([0.0, 1.0]);
    breaks.sort_unstable_by(f64::total_cmp);
    breaks
        .windows(2)
        .filter(|pair| pair[1] - pair[0] > EPS)
        .find_map(|pair| {
            let point = lerp(a, b, (pair[0] + pair[1]) * 0.5);
            (!contains(edges, point) && !near_edge(lerp(a, b, pair[0]), lerp(a, b, pair[1])))
                .then_some(point)
        })
}

fn protected_chord(edges: &[(Point, Point)], a: Point, b: Point, radius: f64) -> bool {
    overlaps_protected(edges, a, radius)
        || overlaps_protected(edges, b, radius)
        || edges.iter().any(|&(c, d)| {
            (0..2).all(|i| {
                a[i].min(b[i]) - radius < c[i].max(d[i]) && c[i].min(d[i]) - radius < a[i].max(b[i])
            }) && (crossing(a, b, c, d).is_some()
                || point_segment_distance(c, a, b) < radius
                || point_segment_distance(d, a, b) < radius)
        })
}

/// Exact section geometry gate for new stay-down routes.
#[derive(Clone)]
pub(crate) struct TravelDomain {
    domain: Vec<(Point, Point)>,
    protected: Vec<(Point, Point)>,
    radius: f64,
}

impl TravelDomain {
    pub(crate) fn new(section: &Section, radius: f64) -> Self {
        Self {
            domain: segments(&section.centre_domain_polylines).collect(),
            protected: segments(&section.protected_polylines).collect(),
            radius,
        }
    }

    pub(crate) fn legal(&self, a: Point, b: Point) -> bool {
        self.centre_legal(a, b) && self.protected_clear(a, b)
    }

    pub(crate) fn centre_legal(&self, a: Point, b: Point) -> bool {
        outside_chord(&self.domain, a, b, 0.0).is_none()
    }

    pub(crate) fn protected_clear(&self, a: Point, b: Point) -> bool {
        !protected_chord(&self.protected, a, b, self.radius - GEOMETRY_TOL)
    }
}
