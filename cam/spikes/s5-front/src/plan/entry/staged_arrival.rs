//! Find a shallow open-edge cut that lets a second climb lead reach the pass.

use crate::{
    clearance::ClearedColumns,
    eval::{EngagementAngles, TravelDomain, engagement_degrees, forward_engagement},
    section::{MoveKind, PathPoint, Point},
};

use super::super::{
    LINK_MARGIN,
    geometry::{add, distance, dot, left, lerp, scale, segment_distance, sub, unit},
};

const POST_TOLERANCE: f64 = 0.0001;

pub(in crate::plan) struct StagedArrival {
    pub start: Point,
    pub prepass_end: Point,
    pub station: Point,
}

pub(in crate::plan) struct LeadCheck<'a> {
    pub stock: &'a ClearedColumns,
    pub domain: &'a TravelDomain,
    pub angles: &'a EngagementAngles,
    pub radius: f64,
    pub pitch: f64,
    pub limit_deg: f64,
    pub depth: f64,
}

impl LeadCheck<'_> {
    /// Search a fixed set of shallow sweeps and return stations. The caller
    /// can commit both cuts only once their engagement and arrivals pass.
    pub fn staged(&self, end: Point, heading: Point) -> Option<StagedArrival> {
        for axis in 0..2 {
            let along = 1 - axis;
            for outward in [-1.0_f64, 1.0] {
                let boundary = if outward < 0.0 {
                    self.stock.model.blank_min[axis]
                } else {
                    self.stock.model.blank_max[axis]
                };
                let air = boundary + outward * (self.radius + LINK_MARGIN);
                let inward = (air - end[axis]) * outward;
                let sign = if axis == 0 { -outward } else { outward };
                if !(0.10 * self.radius..=0.90 * self.radius).contains(&inward)
                    || heading[along] * sign <= 0.20
                {
                    continue;
                }
                for immersion in [0.40, 0.60, 0.80] {
                    for back in [0.75, 1.25, 1.75, 2.50, 3.50] {
                        let mut start = end;
                        start[axis] = air;
                        start[along] -= sign * back * self.radius;
                        if !self.stock.clear_arrival(start, self.depth) {
                            continue;
                        }
                        for advance in [0.50, 1.0, 2.0] {
                            let mut prepass_end = end;
                            prepass_end[axis] = air - outward * immersion * inward;
                            prepass_end[along] += sign * advance * self.radius;
                            let sweep = [start, prepass_end];
                            if !self.climb(start, prepass_end, None) {
                                continue;
                            }
                            for back_on_prepass in [0.10, 0.20, 0.35, 0.50, 0.70] {
                                let station = lerp(
                                    start,
                                    prepass_end,
                                    (back - back_on_prepass) / (back + advance),
                                );
                                if dot(heading, unit(sub(end, station))) < 0.25
                                    || !self.climb(station, end, Some(sweep))
                                {
                                    continue;
                                }
                                let at = |p: Point, kind| PathPoint {
                                    x: p[0],
                                    y: p[1],
                                    z_chart_depth: self.depth,
                                    kind,
                                };
                                let from = at(start, MoveKind::Rapid);
                                let to = at(prepass_end, MoveKind::Cut);
                                // The provisional straight, full-height sweep
                                // itself proves a station on its centreline.
                                // A shorter flute still needs the column check.
                                if self
                                    .stock
                                    .station_on_full_sweep(from, to, station, self.depth)
                                    || {
                                        let mut trial = self.stock.clone();
                                        trial.stamp(from, to);
                                        trial.clear_arrival(station, self.depth)
                                    }
                                {
                                    return Some(StagedArrival {
                                        start,
                                        prepass_end,
                                        station,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
        None
    }

    /// Try the exact source chord after a straight relief cut from a proven
    /// floor station. A failed trial leaves the committed history untouched.
    pub fn deferred_lead(&self, from: Point, to: Point, source_limit_deg: f64) -> Option<Point> {
        let heading = unit(sub(to, from));
        let side = left(heading);
        let recent = self.stock.nearby_floor_arrivals(from, heading, self.depth);
        let offsets = [0.04, 0.13, 0.30, 0.55].into_iter().flat_map(|radius| {
            [heading, side, scale(side, -1.0), scale(heading, -1.0)]
                .into_iter()
                .map(move |direction| add(from, scale(direction, radius * self.radius)))
        });
        recent.into_iter().take(12).chain(offsets).find(|&start| {
            distance(start, from) > 0.001
                && self
                    .check_climb(from, to, Some([start, from]), source_limit_deg)
                    .is_some()
                && self
                    .check_climb(start, from, None, self.limit_deg)
                    .is_some()
                && self.stock.clear_arrival(start, self.depth)
        })
    }

    fn climb(&self, start: Point, end: Point, prepass: Option<[Point; 2]>) -> bool {
        self.check_climb(start, end, prepass, self.limit_deg) == Some(true)
    }

    fn check_climb(
        &self,
        start: Point,
        end: Point,
        prepass: Option<[Point; 2]>,
        limit_deg: f64,
    ) -> Option<bool> {
        if !self.domain.legal(start, end) {
            return None;
        }
        let length = distance(start, end);
        let count = (length / self.pitch).ceil() as usize;
        let heading = unit(sub(end, start));
        let inner_radius = self.radius - POST_TOLERANCE;
        let mut engaged = false;
        // The test at each station depends only on the previous cutter disc
        // and the provisional prepass. Start at the more deeply loaded end
        // so rejected candidates do not scan every exterior air station.
        let climb = (1..=count).rev().all(|i| {
            let previous = lerp(start, end, (i - 1) as f64 / count as f64);
            let centre = lerp(start, end, i as f64 / count as f64);
            let sides = forward_engagement(
                |p| {
                    distance(p, previous) >= inner_radius
                        && prepass.is_none_or(|[a, b]| segment_distance(p, a, b) >= inner_radius)
                        && !self.stock.point_clear(p, self.depth + POST_TOLERANCE)
                },
                centre,
                heading,
                self.angles,
                self.radius,
                self.pitch,
            );
            engaged |= sides[0] > 0;
            sides[1] == 0 && engagement_degrees(sides) <= limit_deg
        });
        climb.then_some(engaged)
    }
}
