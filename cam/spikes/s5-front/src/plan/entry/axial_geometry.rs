//! Coverage of a target disk clipped by the blank, by a union of nominal
//! cutter capsules. Sweep stations passed here already cover the whole
//! requested Z interval.

use std::f64::consts::TAU;

use crate::{eval::capsule_x_span, section::Point};

type Interval = [f64; 2];

/// All positions below are expressed relative to the target centre and in
/// cutter radii. Coverage follows the finite line-and-circle arrangement,
/// with floating-point coordinates and no subdivision or work budget.
pub(super) fn covers(
    centre: Point,
    radius: f64,
    blank_min: Point,
    blank_max: Point,
    sweeps: &[([Point; 2], f64)],
) -> bool {
    if !radius.is_finite() || radius <= 0.0 {
        return false;
    }
    let local = |p: Point| [(p[0] - centre[0]) / radius, (p[1] - centre[1]) / radius];
    let blank = [local(blank_min), local(blank_max)];
    if (0..2).any(|i| blank[0][i].partial_cmp(&blank[1][i]) != Some(std::cmp::Ordering::Less)) {
        return false;
    }
    let span = [blank[0][0].max(-1.0), blank[1][0].min(1.0)];
    let nearest = [0, 1].map(|i| 0.0_f64.clamp(blank[0][i], blank[1][i]));
    if span[0] >= span[1] || dot(nearest, nearest) >= 1.0 {
        return true;
    }

    let mut caps: Vec<_> = sweeps
        .iter()
        .filter_map(|&(sweep, sweep_radius)| {
            let r = sweep_radius / radius;
            if !r.is_finite() || r <= 0.0 {
                return None;
            }
            let cap = Capsule::new(sweep.map(local), r);
            (cap.distance_sq([0.0; 2]) < (1.0 + r).powi(2)).then_some(cap)
        })
        .collect();
    if caps
        .iter()
        .any(|c| c.r >= 1.0 && c.distance_sq([0.0; 2]) <= (c.r - 1.0).powi(2))
    {
        return true;
    }

    // An uncovered point is enough to stop. These interior witnesses only
    // skip arrangement work. Passing them does not establish clearance.
    let witnesses = [
        nearest,
        [0.0, 0.0],
        [0.875, 0.0],
        [-0.875, 0.0],
        [0.0, 0.875],
        [0.0, -0.875],
        [0.625, 0.625],
        [0.625, -0.625],
        [-0.625, 0.625],
        [-0.625, -0.625],
    ];
    for point in witnesses {
        if (0..2).all(|i| blank[0][i] <= point[i] && point[i] <= blank[1][i])
            && caps.iter().all(|cap| {
                cap.distance_sq(point) > cap.r_sq() + 16.0 * f64::EPSILON * cap.r_sq().max(1.0)
            })
        {
            return false;
        }
    }
    match boundary_check(&caps, blank, nearest) {
        Boundary::Covered => return true,
        Boundary::Uncovered => return false,
        Boundary::PossibleHole => {}
    }

    caps.sort_unstable_by(|a, b| {
        point_order(a.a, b.a)
            .then_with(|| point_order(a.b, b.b))
            .then_with(|| b.r.total_cmp(&a.r))
    });
    caps.dedup_by(|a, b| a.a == b.a && a.b == b.b);
    let mut curves = vec![Curve::Circle([0.0; 2], 1.0)];
    curves.extend(
        blank
            .iter()
            .map(|p| Curve::Line([span[0], p[1]], [span[1], p[1]])),
    );
    for cap in &caps {
        curves.push(Curve::Circle(cap.a, cap.r));
        if cap.a != cap.b {
            curves.push(Curve::Circle(cap.b, cap.r));
            let n = scale(cap.normal(), cap.r);
            curves.push(Curve::Line(add(cap.a, n), add(cap.b, n)));
            curves.push(Curve::Line(sub(cap.a, n), sub(cap.b, n)));
        }
    }
    let y_extent = (1.0 - 0.0_f64.clamp(span[0], span[1]).powi(2)).sqrt();
    let y_domain = [blank[0][1].max(-y_extent), blank[1][1].min(y_extent)];
    curves.retain(|curve| {
        let y = curve.range(1);
        y[1] >= y_domain[0] && y[0] <= y_domain[1]
    });

    // Repeated cut stations share circles. Exact duplicates need only one
    // copy of each feature in the event arrangement.
    curves.sort_unstable_by(|a, b| {
        a.key()
            .into_iter()
            .zip(b.key())
            .find_map(|(x, y)| {
                let order = x.total_cmp(&y);
                order.is_ne().then_some(order)
            })
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    curves.dedup_by(|a, b| a.key() == b.key());

    let mut events = Vec::new();
    {
        let mut event = |x| {
            if x > span[0] && x < span[1] {
                events.push(x);
            }
        };
        for (i, curve) in curves.iter().enumerate() {
            let range = curve.range(0);
            let y = curve.range(1);
            event(range[0]);
            event(range[1]);
            for other in &curves[..i] {
                let other_range = other.range(0);
                let left = range[0].max(other_range[0]).max(span[0]);
                let right = range[1].min(other_range[1]).min(span[1]);
                let other_y = other.range(1);
                if left < right && y[0] <= other_y[1] && other_y[0] <= y[1] {
                    curve.intersections(*other, &mut |x| {
                        if x >= left && x <= right {
                            event(x);
                        }
                    });
                }
            }
        }
    }
    events.extend(span);
    events.sort_unstable_by(f64::total_cmp);
    events.dedup();

    // Between arrangement events, all active vertical interval endpoints
    // keep their order. The result on a single interior slice therefore
    // applies to its entire slab. Closed capsules cover the slab closures.
    let mut intervals = Vec::new();
    let mut active = Vec::new();
    let mut previous_cover: Vec<usize> = Vec::new();
    for pair in events.windows(2) {
        let x = pair[0].midpoint(pair[1]);
        let y = (1.0 - x * x).max(0.0).sqrt();
        let need = [(-y).max(blank[0][1]), y.min(blank[1][1])];
        if need[0] >= need[1] {
            continue;
        }
        // Many neighboring slabs are covered by the same small subset
        // despite intersections of other boundary features. Recheck the
        // actual intervals at this X before using that subset again.
        intervals.clear();
        intervals.extend(
            previous_cover
                .iter()
                .filter_map(|&i| caps[i].interval(0, x)),
        );
        if intervals_cover(&mut intervals, need) {
            continue;
        }

        active.clear();
        active.extend(
            caps.iter()
                .enumerate()
                .filter_map(|(i, cap)| cap.interval(0, x).map(|interval| (i, interval))),
        );
        if !select_cover(&mut active, need, &mut previous_cover) {
            return false;
        }
    }
    true
}

#[derive(Debug, PartialEq, Eq)]
enum Boundary {
    Covered,
    Uncovered,
    PossibleHole,
}

// The disk/rectangle intersection is convex. Once a subset of the capsules
// contains the same anchor and covers this entire perimeter, each radial
// segment from that anchor is covered by one of those same capsules. An
// uncovered perimeter point is also sufficient to disprove coverage. Leave
// a possible interior hole to the full arrangement.
fn boundary_check(caps: &[Capsule], blank: [Point; 2], anchor: Point) -> Boundary {
    let shared: Vec<_> = caps
        .iter()
        .map(|cap| cap.distance_sq(anchor) < cap.r_sq())
        .collect();
    let mut all = Vec::new();
    let mut anchored = Vec::new();
    let mut angles = Vec::new();

    for (cap, &has_anchor) in caps.iter().zip(&shared) {
        let start = all.len();
        cap.arcs(&mut angles, &mut all);
        if has_anchor {
            anchored.extend_from_slice(&all[start..]);
        }
    }

    let mut needs = Vec::new();
    angles.clear();
    angles.extend([0.0, TAU]);
    for p in blank {
        angular_events(&mut angles, 0.0, p[0]);
        angular_events(&mut angles, std::f64::consts::FRAC_PI_2, p[1]);
    }
    angles.sort_unstable_by(f64::total_cmp);
    for pair in angles.windows(2) {
        if pair[0] < pair[1] {
            let p = circle_point(pair[0].midpoint(pair[1]));
            if (0..2).all(|i| blank[0][i] <= p[i] && p[i] <= blank[1][i]) {
                needs.push([pair[0], pair[1]]);
            }
        }
    }
    let mut proven = true;
    all.sort_unstable_by(|a, b| point_order(*a, *b));
    anchored.sort_unstable_by(|a, b| point_order(*a, *b));
    for need in needs {
        match boundary_piece(caps, &all, &anchored, need, circle_point) {
            Boundary::Uncovered => return Boundary::Uncovered,
            Boundary::PossibleHole => proven = false,
            Boundary::Covered => {}
        }
    }

    for axis in [0, 1] {
        let other = 1 - axis;
        for edge in blank {
            let fixed = edge[axis];
            if fixed.abs() >= 1.0 {
                continue;
            }
            let limit = (1.0 - fixed * fixed).sqrt();
            let need = [blank[0][other].max(-limit), blank[1][other].min(limit)];
            if need[0] >= need[1] {
                continue;
            }
            all.clear();
            anchored.clear();
            for (cap, &has_anchor) in caps.iter().zip(&shared) {
                if let Some(interval) = cap.interval(axis, fixed) {
                    all.push(interval);
                    if has_anchor {
                        anchored.push(interval);
                    }
                }
            }
            all.sort_unstable_by(|a, b| point_order(*a, *b));
            anchored.sort_unstable_by(|a, b| point_order(*a, *b));
            let point_at = |value| {
                let mut p = [fixed; 2];
                p[other] = value;
                p
            };
            match boundary_piece(caps, &all, &anchored, need, point_at) {
                Boundary::Uncovered => return Boundary::Uncovered,
                Boundary::PossibleHole => proven = false,
                Boundary::Covered => {}
            }
        }
    }
    if proven {
        Boundary::Covered
    } else {
        Boundary::PossibleHole
    }
}

fn boundary_piece(
    caps: &[Capsule],
    all: &[Interval],
    anchored: &[Interval],
    need: Interval,
    point_at: impl FnOnce(f64) -> Point,
) -> Boundary {
    if let Some(gap) = first_gap(all, need) {
        let witness = point_at(gap);
        // Adjacent arc endpoints can differ by a rounding bit. Only skip the
        // arrangement when the original capsules confirm the uncovered point.
        if caps.iter().all(|cap| {
            cap.distance_sq(witness) > cap.r_sq() + 16.0 * f64::EPSILON * cap.r_sq().max(1.0)
        }) {
            return Boundary::Uncovered;
        }
        return Boundary::PossibleHole;
    }
    if first_gap(anchored, need).is_none() {
        Boundary::Covered
    } else {
        Boundary::PossibleHole
    }
}

fn circle_point(angle: f64) -> Point {
    let (s, c) = angle.sin_cos();
    [c, s]
}

fn angular_events(angles: &mut Vec<f64>, angle: f64, cosine: f64) {
    if cosine.abs() <= 1.0 {
        let half = cosine.acos();
        angles.extend([
            (angle - half).rem_euclid(TAU),
            (angle + half).rem_euclid(TAU),
        ]);
    }
}

fn intervals_cover(intervals: &mut [Interval], need: Interval) -> bool {
    intervals.sort_unstable_by(|a, b| point_order(*a, *b));
    first_gap(intervals, need).is_none()
}

fn select_cover(
    candidates: &mut [(usize, Interval)],
    need: Interval,
    selected: &mut Vec<usize>,
) -> bool {
    candidates.sort_unstable_by(|a, b| point_order(a.1, b.1).then_with(|| a.0.cmp(&b.0)));
    selected.clear();
    let mut next = candidates.iter().peekable();
    let mut reached = need[0];
    while reached < need[1] {
        let mut furthest = reached;
        let mut best = None;
        while let Some(&(index, [_, hi])) = next.next_if(|(_, [lo, _])| *lo <= reached) {
            if hi > furthest {
                furthest = hi;
                best = Some(index);
            }
        }
        let Some(index) = best else {
            return false;
        };
        selected.push(index);
        reached = furthest;
    }
    true
}

fn first_gap(intervals: &[Interval], need: Interval) -> Option<f64> {
    let mut reached = need[0];
    for &[lo, hi] in intervals {
        if lo > reached {
            return Some(reached.midpoint(lo.min(need[1])));
        }
        reached = reached.max(hi);
        if reached >= need[1] {
            return None;
        }
    }
    Some(reached.midpoint(need[1]))
}

struct Capsule {
    a: Point,
    b: Point,
    delta: Point,
    length_sq: f64,
    r: f64,
    x_range: Interval,
}

impl Capsule {
    fn new([mut a, mut b]: [Point; 2], r: f64) -> Self {
        if point_order(b, a).is_lt() {
            std::mem::swap(&mut a, &mut b);
        }
        let delta = sub(b, a);
        Self {
            a,
            b,
            delta,
            length_sq: dot(delta, delta),
            r,
            x_range: [a[0] - r, b[0] + r],
        }
    }

    fn r_sq(&self) -> f64 {
        self.r * self.r
    }

    fn normal(&self) -> Point {
        let [dx, dy] = self.delta;
        let length = dx.hypot(dy);
        [-dy / length, dx / length]
    }

    fn distance_sq(&self, p: Point) -> f64 {
        let d = sub(p, self.a);
        let t = if self.length_sq > 0.0 {
            (dot(d, self.delta) / self.length_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let d = sub(d, scale(self.delta, t));
        dot(d, d)
    }

    // Membership along the target circumference changes only at the two
    // support lines or the endpoint circles of this capsule.
    fn arcs(&self, angles: &mut Vec<f64>, arcs: &mut Vec<Interval>) {
        angles.clear();
        angles.extend([0.0, TAU]);
        for [x, y] in [self.a, self.b] {
            let d = x.hypot(y);
            if d > 0.0 {
                angular_events(angles, y.atan2(x), (1.0 + d * d - self.r_sq()) / (2.0 * d));
            }
        }
        if self.a != self.b {
            let n = self.normal();
            let offset = dot(self.a, n);
            angular_events(angles, n[1].atan2(n[0]), offset - self.r);
            angular_events(angles, n[1].atan2(n[0]), offset + self.r);
        }
        angles.sort_unstable_by(f64::total_cmp);
        for pair in angles.windows(2) {
            if pair[0] < pair[1]
                && self.distance_sq(circle_point(pair[0].midpoint(pair[1]))) < self.r_sq()
            {
                arcs.push([pair[0], pair[1]]);
            }
        }
    }

    fn interval(&self, axis: usize, fixed: f64) -> Option<Interval> {
        let other = 1 - axis;
        let range = if axis == 0 {
            self.x_range
        } else {
            [
                self.a[axis].min(self.b[axis]) - self.r,
                self.a[axis].max(self.b[axis]) + self.r,
            ]
        };
        if fixed < range[0] || fixed > range[1] {
            return None;
        }
        let [dx, dy] = [self.delta[other], self.delta[axis]];
        let normal = if self.length_sq > 0.0 {
            self.r * dx / self.length_sq.sqrt() * dy.signum()
        } else {
            0.0
        };
        let (lo, hi) = capsule_x_span(dx, dy, normal, fixed - self.a[axis], self.r);
        Some([self.a[other] + lo, self.a[other] + hi])
    }
}

#[derive(Clone, Copy)]
enum Curve {
    Circle(Point, f64),
    Line(Point, Point),
}

impl Curve {
    fn key(self) -> [f64; 5] {
        match self {
            Self::Circle([x, y], r) => [0.0, x, y, r, 0.0],
            Self::Line(a, b) => [1.0, a[0], a[1], b[0], b[1]],
        }
    }

    fn range(self, axis: usize) -> Interval {
        match self {
            Self::Circle(p, r) => [p[axis] - r, p[axis] + r],
            Self::Line(a, b) => [a[axis].min(b[axis]), a[axis].max(b[axis])],
        }
    }

    fn intersections(self, other: Self, event: &mut impl FnMut(f64)) {
        match (self, other) {
            (Self::Circle(a, ar), Self::Circle(b, br)) => {
                let [dx, dy] = sub(b, a);
                let d = dx.hypot(dy);
                if d > 0.0 && d <= ar + br && d >= (ar - br).abs() {
                    let along = (d * d + ar * ar - br * br) / (2.0 * d);
                    let offset = dy / d * (ar * ar - along * along).max(0.0).sqrt();
                    let middle = a[0] + dx / d * along;
                    event(middle - offset);
                    event(middle + offset);
                }
            }
            (Self::Circle(p, r), Self::Line(a, b)) | (Self::Line(a, b), Self::Circle(p, r)) => {
                let d = sub(b, a);
                let length = d[0].hypot(d[1]);
                if length > 0.0 {
                    let tangent = scale(d, length.recip());
                    let from = sub(p, a);
                    let side = cross(from, tangent);
                    if side.abs() <= r {
                        let middle = a[0] + dot(from, tangent) * tangent[0];
                        let offset = tangent[0] * (r * r - side * side).max(0.0).sqrt();
                        event(middle - offset);
                        event(middle + offset);
                    }
                }
            }
            (Self::Line(a, b), Self::Line(c, d)) => {
                let v = sub(b, a);
                let w = sub(d, c);
                let denominator = cross(v, w);
                if denominator != 0.0 {
                    let t = cross(sub(c, a), w) / denominator;
                    event(a[0] + t * v[0]);
                }
            }
        }
    }
}

fn point_order(a: Point, b: Point) -> std::cmp::Ordering {
    a[0].total_cmp(&b[0]).then_with(|| a[1].total_cmp(&b[1]))
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn scale(a: Point, s: f64) -> Point {
    [a[0] * s, a[1] * s]
}
fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_cutter_disk_and_rail_cover_the_landing() {
        for sweep in [[[0.0, 0.0], [0.0, 0.0]], [[-2.0, -2.0], [2.0, 2.0]]] {
            assert!(covers([0.0; 2], 1.0, [-4.0; 2], [4.0; 2], &[(sweep, 1.0)]));
        }
    }

    #[test]
    fn a_hole_inside_a_covered_perimeter_blocks_arrival() {
        let x = 1.125;
        let sweeps = [
            [[-x, -x], [x, -x]],
            [[x, -x], [x, x]],
            [[x, x], [-x, x]],
            [[-x, x], [-x, -x]],
        ]
        .map(|side| (side.map(|p| add(p, [0.28, 0.19])), 1.0));
        assert!(!covers([0.0; 2], 1.0, [-4.0; 2], [4.0; 2], &sweeps));
    }

    #[test]
    fn only_the_portion_of_a_disk_inside_the_blank_needs_coverage() {
        let sweeps = [([[0.75, 0.0], [0.75, 0.0]], 0.95)];
        assert!(covers([0.0; 2], 1.0, [0.5, -2.0], [2.0; 2], &sweeps));
        assert!(!covers([0.0; 2], 1.0, [-2.0; 2], [2.0; 2], &sweeps));
    }

    #[test]
    fn exact_tangent_rails_cover_without_promoting_a_gap() {
        let mut sweeps = [
            ([[-2.0, -1.0], [2.0, -1.0]], 1.0),
            ([[-2.0, 1.0], [2.0, 1.0]], 1.0),
        ];
        assert!(covers([0.0; 2], 1.0, [-4.0; 2], [4.0; 2], &sweeps));
        sweeps[1].0[0][1] = 1.000_001;
        sweeps[1].0[1][1] = 1.000_001;
        assert!(!covers([0.0; 2], 1.0, [-4.0; 2], [4.0; 2], &sweeps));
    }
    #[test]
    fn erosion_can_remove_nominal_coverage() {
        let centre = [0.0, 0.0];
        assert!(!covers(
            centre,
            1.0,
            [-4.0; 2],
            [4.0; 2],
            &[([centre; 2], 0.999)]
        ));
    }
    #[test]
    fn clipped_arc_and_edges_have_a_shared_anchor_certificate() {
        let blank = [[0.5, 0.0], [2.0, 2.0]];
        let sweep = [[0.75, 0.30]; 2];
        assert_eq!(
            boundary_check(&[Capsule::new(sweep, 0.95)], blank, [0.5, 0.0]),
            Boundary::Covered,
        );
        assert!(!covers(
            [0.0; 2],
            1.0,
            [-2.0; 2],
            [2.0; 2],
            &[(sweep, 0.95)]
        ));
    }

    #[test]
    fn an_uncovered_perimeter_arc_has_a_geometric_witness() {
        assert_eq!(
            boundary_check(
                &[Capsule::new([[0.0; 2]; 2], 0.999)],
                [[-4.0; 2], [4.0; 2]],
                [0.0; 2]
            ),
            Boundary::Uncovered,
        );
    }
}
