//! Independent verification of the proposed path against the dumped section.

use serde::{Deserialize, Serialize};

use crate::{
    section::{MoveKind, Point, Section, segments},
    tolerance::{band, chart_roundoff, on_wall_chord},
};

use super::{
    Frame, dot,
    grid::Mask,
    motion::{EPS, Motion, lerp},
    overlaps_protected,
};

const GEOMETRY_TOL: f64 = 1e-6;
pub(super) const LINK_MARGIN_FRACTION: f64 = 1.0 / 120.0;

#[derive(Deserialize, Serialize)]
pub(crate) struct FinishStretch {
    pub from: Point,
    pub to: Point,
    pub length_mm: f64,
}

#[derive(Default, Serialize)]
pub(crate) struct Verification {
    pub illegal_centre_chords: usize,
    pub protected_overlap_chords: usize,
    pub uncleared_link_chords: usize,
    pub non_climb_mm: f64,
    pub over_normal_unrecorded_mm: f64,
    pub over_finishing_limit_mm: f64,
    pub unmatched_finish_stretches: usize,
    pub finish_budget_ok: bool,
    #[serde(skip)]
    pub(crate) rapid_checks: RapidChecks,
    first_illegal_centre_at: Option<Point>,
    first_protected_overlap_at: Option<Point>,
    first_uncleared_link_at: Option<Point>,
    first_non_climb_at: Option<Point>,
    first_over_normal_unrecorded_at: Option<Point>,
    first_over_finishing_limit_at: Option<Point>,
}

#[derive(Clone, Copy, Default, Serialize)]
pub(crate) struct RapidChecks {
    pub checked_chords: usize,
    pub failed_chords: usize,
    pub first_failed_chord: Option<usize>,
    pub stock_margin_mm: f64,
}

impl Verification {
    pub(super) fn map_output(&mut self, frame: Frame) {
        let scale = frame.mm_per_unit;
        self.non_climb_mm *= scale;
        self.over_normal_unrecorded_mm *= scale;
        self.over_finishing_limit_mm *= scale;
        self.rapid_checks.stock_margin_mm *= scale;
        for point in [
            &mut self.first_illegal_centre_at,
            &mut self.first_protected_overlap_at,
            &mut self.first_uncleared_link_at,
            &mut self.first_non_climb_at,
            &mut self.first_over_normal_unrecorded_at,
            &mut self.first_over_finishing_limit_at,
        ]
        .into_iter()
        .flatten()
        {
            *point = frame.world(*point);
        }
    }

    pub(crate) fn passed(&self) -> bool {
        self.illegal_centre_chords == 0
            && self.protected_overlap_chords == 0
            && self.uncleared_link_chords == 0
            && self.non_climb_mm == 0.0
            && self.over_normal_unrecorded_mm == 0.0
            && self.over_finishing_limit_mm == 0.0
            && self.unmatched_finish_stretches == 0
            && self.finish_budget_ok
    }
}

pub(super) struct Verifier<'a> {
    domain: Vec<(Point, Point)>,
    protected: Vec<(Point, Point)>,
    walls: Vec<(Point, Point)>,
    wall_band: f64,
    finish: &'a [FinishStretch],
    matched: Vec<bool>,
    result: Verification,
    depth: f64,
}

impl<'a> Verifier<'a> {
    pub(super) fn new(
        section: &Section,
        finish: &'a [FinishStretch],
        depth: f64,
        radius: f64,
    ) -> Self {
        Self {
            domain: segments(&section.centre_domain_polylines).collect(),
            protected: segments(&section.protected_polylines).collect(),
            walls: segments(&section.wall_offset_polylines).collect(),
            wall_band: band(section, radius),
            finish,
            matched: vec![false; finish.len()],
            result: Verification::default(),
            depth,
        }
    }

    pub(super) fn add_wall_edges(&mut self, edges: impl Iterator<Item = (Point, Point)>) {
        self.walls.extend(edges);
    }

    /// Check the swept chord and return whether it has a finishing record.
    pub(super) fn chord(
        &mut self,
        motion: &Motion,
        start: f64,
        end: f64,
        material: &Mask,
        radius: f64,
    ) -> bool {
        let a = motion.point(start);
        let b = motion.point(end);
        let mut outside = outside_chord(&self.domain, a, b, 0.0);
        let mut overlap = protected_chord(&self.protected, a, b, radius - GEOMETRY_TOL);
        if outside.is_some() || overlap {
            let minimum = (radius - self.wall_band).max(0.0);
            let on_wall = |from, to| {
                self.walls
                    .iter()
                    .any(|&(c, d)| on_wall_chord(from, to, c, d, radius))
            };
            if on_wall(a, b) {
                outside = outside_chord(&self.domain, a, b, self.wall_band);
                overlap = protected_chord(&self.protected, a, b, minimum);
            } else if outside.is_none() {
                overlap = ![a, b].into_iter().filter(|&p| on_wall(p, p)).any(|p| {
                    let clearance = self
                        .protected
                        .iter()
                        .map(|&(c, d)| point_segment_distance(p, c, d))
                        .fold(radius, f64::min);
                    !protected_chord(
                        &self.protected,
                        a,
                        b,
                        minimum.max(clearance - chart_roundoff(radius)),
                    )
                });
            }
        }
        if let Some(at) = outside {
            self.result.illegal_centre_chords += 1;
            self.result.first_illegal_centre_at.get_or_insert(at);
        }
        if overlap {
            self.result.protected_overlap_chords += 1;
            self.result.first_protected_overlap_at.get_or_insert(a);
        }
        let down_travel = motion.planar * (end - start) > EPS
            && !motion.kind.is_cut_pass()
            && motion.kind != MoveKind::Ramp;
        let uncleared =
            down_travel && material.intersects_capsule(a, b, radius * (1.0 + LINK_MARGIN_FRACTION));
        if uncleared {
            self.result.uncleared_link_chords += 1;
            self.result.first_uncleared_link_at.get_or_insert(a);
        }
        if motion.kind == MoveKind::Rapid && motion.is_planar_at(self.depth) {
            let checks = &mut self.result.rapid_checks;
            checks.checked_chords += 1;
            if outside.is_some() || overlap || uncleared {
                checks.failed_chords += 1;
                checks.first_failed_chord.get_or_insert(motion.chord_index);
            }
        }
        if !motion.kind.is_cut_pass() || start > EPS || end < 1.0 - EPS {
            return false;
        }
        let matched = self.finish.iter().enumerate().position(|(index, stretch)| {
            !self.matched[index]
                && stretch.from == motion.from
                && stretch.to == motion.to
                && (stretch.length_mm - motion.planar).abs() <= GEOMETRY_TOL
        });
        if let Some(index) = matched {
            self.matched[index] = true;
        }
        matched.is_some()
    }

    pub(super) fn load(
        &mut self,
        at: Point,
        left_bins: usize,
        angle: f64,
        aim: f64,
        weight: f64,
        finishing: bool,
    ) {
        if left_bins > 0 {
            self.result.non_climb_mm += weight;
            self.result.first_non_climb_at.get_or_insert(at);
        }
        if angle > 1.10 * aim && !finishing {
            self.result.over_normal_unrecorded_mm += weight;
            self.result
                .first_over_normal_unrecorded_at
                .get_or_insert(at);
        }
        if angle > 1.25 * aim {
            self.result.over_finishing_limit_mm += weight;
            self.result.first_over_finishing_limit_at.get_or_insert(at);
        }
    }

    pub(super) fn finish(mut self, reported_mm: f64, cut_mm: f64, radius: f64) -> Verification {
        self.result.rapid_checks.stock_margin_mm = radius * LINK_MARGIN_FRACTION;
        let recorded: f64 = self.finish.iter().map(|stretch| stretch.length_mm).sum();
        self.result.unmatched_finish_stretches = self.matched.iter().filter(|&&m| !m).count();
        self.result.finish_budget_ok = (recorded - reported_mm).abs() <= GEOMETRY_TOL
            && (recorded == 0.0 || recorded < 0.01 * cut_mm);
        self.result
    }
}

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

    pub(crate) fn legal_with_margin(&self, a: Point, b: Point, margin: f64) -> bool {
        !self.domain.iter().any(|&(c, d)| {
            (0..2).all(|i| {
                a[i].min(b[i]) - margin <= c[i].max(d[i])
                    && c[i].min(d[i]) - margin <= a[i].max(b[i])
            }) && (crossing(a, b, c, d).is_some()
                || point_segment_distance(a, c, d) < margin
                || point_segment_distance(b, c, d) < margin
                || point_segment_distance(c, a, b) < margin
                || point_segment_distance(d, a, b) < margin)
        }) && contains(&self.domain, a)
            && !protected_chord(&self.protected, a, b, self.radius + margin)
    }

    pub(crate) fn centre_legal(&self, a: Point, b: Point) -> bool {
        outside_chord(&self.domain, a, b, 0.0).is_none()
    }

    pub(crate) fn protected_clear(&self, a: Point, b: Point) -> bool {
        !protected_chord(&self.protected, a, b, self.radius - GEOMETRY_TOL)
    }
}

#[cfg(test)]
mod engagement_tests {
    use super::super::{
        engagement_angles, engagement_degrees, forward_engagement, refined_engagement_deg,
    };

    #[test]
    fn fed_link_inset_checks_whole_chord_and_protected_radius() {
        use super::TravelDomain;

        let square = |lo, hi| {
            let corners = [[lo, lo], [hi, lo], [hi, hi], [lo, hi], [lo, lo]];
            corners.windows(2).map(|edge| (edge[0], edge[1])).collect()
        };
        let rules = TravelDomain {
            domain: square(0.0, 10.0),
            protected: square(4.0, 6.0),
            radius: 1.0,
        };
        let margin = 0.001;
        assert!(rules.legal_with_margin([1.0, 2.99], [9.0, 2.99], margin));
        assert!(!rules.legal_with_margin([1.0, 2.9995], [9.0, 2.9995], margin));
        assert!(!rules.legal_with_margin([0.0005, 2.0], [0.002, 3.0], margin));
        assert!(!rules.legal_with_margin([1.0, 5.0], [9.0, 5.0], margin));
    }

    #[test]
    fn a_half_degree_reporting_bin_does_not_decide_a_tight_ceiling() {
        let cutoff = 56.86_f64.to_radians();
        let stock = |[x, y]: [f64; 2]| y < 0.0 && (-y).atan2(x) < cutoff;
        let at = [0.0, 0.0];
        let heading = [1.0, 0.0];
        let binned = engagement_degrees(forward_engagement(
            stock,
            at,
            heading,
            &engagement_angles(),
            6.0,
            6.0 / 64.0,
        ));
        let measured = refined_engagement_deg(stock, at, heading, 6.0, 6.0 / 64.0);
        assert_eq!(binned, 57.0);
        assert!((measured - 56.86).abs() < 0.01, "{measured}");
        assert!(measured < 56.9662);
    }
}
