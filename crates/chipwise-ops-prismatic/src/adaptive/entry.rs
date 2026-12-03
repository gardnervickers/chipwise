// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Helical entry fitting adapted from camlib src/entry.rs at d05c0df.
// See crates/chipwise-geom/src/plane2d/LICENSE.camlib.md.

use chipwise_trig as trig;
use std::f64::consts::{PI, TAU};

use chipwise_camcore::pattern::{ChartPath, SegmentIntent};
use chipwise_geom::{
    Point2, Region2, Vec2,
    plane2d::{ClassifiedEdge2, EdgeKind, Seg2},
};
use chipwise_toolpath::{Feed, MoveKind};

/// Default helix and contour ramp incline, 3 degrees.
pub const DEFAULT_RAMP_ANGLE: f64 = PI / 60.0;
const MAX_TURNS: usize = 1_000;

pub(super) fn air_candidates(
    edges: &[ClassifiedEdge2],
    stock: &Region2,
    centre: &Region2,
    radius: f64,
    air_gap: f64,
) -> Vec<Point2> {
    let mut candidates = Vec::new();
    for edge in edges.iter().filter(|edge| edge.kind == EdgeKind::Open) {
        let length = edge.segment.length() * (edge.fraction.end - edge.fraction.start);
        let probes = (length / radius).ceil().clamp(1.0, 128.0) as usize;
        for probe in 0..probes {
            let fraction = edge.fraction.start
                + (edge.fraction.end - edge.fraction.start) * (probe as f64 + 0.5) / probes as f64;
            let Ok(tangent) = edge.segment.tangent_at(fraction) else {
                continue;
            };
            let wall = edge.segment.point_at(fraction);
            // Outer rings run CCW and holes run CW. Removable material lies
            // to the left of the directed edge in both cases.
            let air = wall - tangent.get().perp() * (radius + air_gap);
            if stock.signed_clearance(air) <= -radius - air_gap * 0.5
                && centre.signed_clearance(air) > 0.0
            {
                candidates.push(air);
            }
        }
    }
    candidates
}

pub(super) struct Helix {
    pub(super) center: Point2,
    pub(super) radius: f64,
    pub(super) segments_per_turn: usize,
    pub(super) turns: usize,
    clockwise: bool,
}

impl Helix {
    pub(super) fn fit(
        centre: &Region2,
        tool_radius: f64,
        descent: f64,
        tolerance: f64,
        clockwise: bool,
        ramp_angle: f64,
        reaches_stock: impl Fn(Point2) -> bool,
    ) -> Option<Self> {
        let bounds = centre.bounds();
        let mut best = (f64::NEG_INFINITY, bounds.center());
        let mut consider = |point| {
            let clearance = centre.signed_clearance(point);
            if clearance > best.0 && reaches_stock(point) {
                best = (clearance, point);
            }
        };
        for y in 0..17 {
            for x in 0..17 {
                let at = Vec2::new((f64::from(x) + 0.5) / 17.0, (f64::from(y) + 0.5) / 17.0);
                consider(bounds.min + bounds.extent() * at);
            }
        }
        // Narrow curved components can fall between samples on the box
        // grid. Inward boundary probes give them a deterministic seed.
        for component in centre.components() {
            for contour in std::iter::once(&component.outer).chain(&component.holes) {
                for &segment in contour.segments() {
                    let at = segment.point_at(0.5);
                    if let Ok(tangent) = segment.tangent_at(0.5) {
                        for scale in [0.5, 0.125, 0.03125] {
                            consider(at + tangent.get().perp() * (tool_radius * scale));
                        }
                    }
                }
            }
        }
        let radius = (tool_radius / 2.0).min(best.0 * 0.85);
        if radius <= tolerance.max(1e-6) {
            return None;
        }
        let advance = TAU * radius * trig::tan(ramp_angle) * (1.0 - 128.0 * f64::EPSILON);
        let turns = (descent / advance).ceil().max(1.0) as usize;
        let max_angle = 2.0 * trig::acos(1.0 - (tolerance / radius).min(0.5));
        let segments_per_turn = (TAU / max_angle).ceil().max(24.0) as usize;
        Some(Self {
            center: best.1,
            radius,
            segments_per_turn,
            turns,
            clockwise,
        })
    }

    pub(super) fn within_motion_budget(&self) -> bool {
        self.turns <= MAX_TURNS && self.segments_per_turn.saturating_mul(self.turns + 1) <= 200_000
    }

    pub(super) fn point(&self, vertex: usize) -> Point2 {
        let vertex = vertex % self.segments_per_turn;
        let sweep = if self.clockwise { -TAU } else { TAU };
        let angle = sweep * vertex as f64 / self.segments_per_turn as f64;
        let (sin, cos) = trig::sin_cos(angle);
        self.center + Vec2::new(cos, sin) * self.radius
    }

    pub(super) fn chart_path(&self, top: f64, floor: f64, feed: f64) -> ChartPath {
        let start = self.point(0);
        let opposite = self.center - Vec2::X * self.radius;
        let count = self.turns * 2;
        let segments = (0..self.turns)
            .flat_map(|_| {
                [(start, opposite), (opposite, start)].map(|(from, to)| Seg2::Arc {
                    from,
                    to,
                    center: self.center,
                    ccw: !self.clockwise,
                })
            })
            .collect();
        let depths = (0..count)
            .map(|i| top + (floor - top) * (i as f64 / count as f64))
            .chain(std::iter::once(floor))
            .collect();
        ChartPath {
            segments,
            depths: Some(depths),
            intent: Some(vec![
                SegmentIntent {
                    kind: Some(MoveKind::Ramp),
                    feed: Some(Feed::PerMinute(feed)),
                };
                count
            ]),
        }
    }
}

pub(super) struct ContourRamp {
    pub(super) points: Vec<Point2>,
    pub(super) turns: usize,
    pub(super) distance: f64,
}

/// Descend along an inset contour when a component cannot fit the preferred helix.
/// In a narrow pocket the contour also opens a longer footprint for steering
/// than a tight circle. The incline uses path length, including unequal chords.
pub(super) fn contour_ramp(
    component: &Region2,
    helix: &Helix,
    radius: f64,
    descent: f64,
    tolerance: f64,
    clockwise: bool,
    ramp_angle: f64,
    legal: impl Fn(Point2, Point2) -> bool,
) -> Option<ContourRamp> {
    if helix.radius >= radius / 2.0 {
        return None;
    }
    let [boundary] = component.components() else {
        return None;
    };
    let clearance = component.signed_clearance(helix.center);
    for scale in [0.92, 0.75, 0.5] {
        let inset = component
            .offset(
                -clearance * scale,
                chipwise_geom::OffsetOptions {
                    tolerance_mm: (tolerance / 8.0).clamp(1e-7, 0.001),
                },
            )
            .ok()?
            .region;
        let [ring] = inset.components() else {
            continue;
        };
        if ring.holes.len() != boundary.holes.len() {
            continue;
        }
        let contour = if clockwise {
            ring.outer.reversed()
        } else {
            ring.outer.clone()
        };
        let points = contour.flatten(tolerance).ok()?.points().to_vec();
        if !points.windows(2).all(|chord| legal(chord[0], chord[1])) {
            continue;
        }
        let length = points
            .windows(2)
            .map(|chord| chord[0].distance(chord[1]))
            .sum::<f64>();
        if boundary.holes.is_empty() && length <= TAU * helix.radius {
            continue;
        }
        let turns = (descent / (length * trig::tan(ramp_angle))).ceil().max(1.0) as usize;
        if turns > MAX_TURNS || points.len().saturating_mul(turns + 1) > 200_000 {
            continue;
        }
        return Some(ContourRamp {
            points,
            turns,
            distance: length * turns as f64,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_enclosed_pocket_ramps_along_its_length() {
        let centre = Region2::rectangle(Point2::new(-8.0, -0.2), Point2::new(8.0, 0.2)).unwrap();
        let radius = 6.0;
        let descent = 12.0;
        let tolerance = 0.005;
        let helix = Helix::fit(
            &centre,
            radius,
            descent,
            tolerance,
            true,
            DEFAULT_RAMP_ANGLE,
            |_| true,
        )
        .unwrap();
        let ramp = contour_ramp(
            &centre,
            &helix,
            radius,
            descent,
            tolerance,
            true,
            DEFAULT_RAMP_ANGLE,
            |a, b| {
                [a, a.lerp(b, 0.5), b]
                    .into_iter()
                    .all(|p| centre.signed_clearance(p) > 0.0)
            },
        )
        .unwrap();

        assert!(ramp.points.iter().any(|p| p.x >= 7.0));
        assert!(ramp.points.iter().any(|p| p.x <= -7.0));
        assert!(descent / ramp.distance <= trig::tan(DEFAULT_RAMP_ANGLE));
        assert!(ramp.turns < helix.turns / 10);
    }

    #[test]
    fn narrow_long_entry_can_ramp_after_the_helix_exceeds_its_budget() {
        let centre =
            Region2::rectangle(Point2::new(-7.0, -0.024), Point2::new(7.0, 0.024)).unwrap();
        let descent = 13.0;
        let helix = Helix::fit(
            &centre,
            6.0,
            descent,
            0.005,
            true,
            DEFAULT_RAMP_ANGLE,
            |_| true,
        )
        .unwrap();
        assert!(!helix.within_motion_budget());

        let ramp = contour_ramp(
            &centre,
            &helix,
            6.0,
            descent,
            0.005,
            true,
            DEFAULT_RAMP_ANGLE,
            |a, b| centre.signed_clearance(a) > 0.0 && centre.signed_clearance(b) > 0.0,
        )
        .unwrap();
        assert!(ramp.turns < 20);
        assert!(descent / ramp.distance <= trig::tan(DEFAULT_RAMP_ANGLE));
    }

    #[test]
    fn helical_chart_entry_ends_at_the_flat_lap_station() {
        let centre = Region2::rectangle(Point2::splat(-4.0), Point2::splat(4.0)).unwrap();
        let top = 3.0;
        let floor = -2.0;
        let tool_radius = 4.0;
        let helix = Helix::fit(
            &centre,
            tool_radius,
            top - floor,
            0.005,
            true,
            DEFAULT_RAMP_ANGLE,
            |_| true,
        )
        .unwrap();
        let path = helix.chart_path(top, floor, 500.0);
        assert_eq!(path.segments.len(), helix.turns * 2);
        assert_eq!(path.segments[0].from(), helix.point(0));
        assert_eq!(path.segments.last().unwrap().to(), helix.point(0));
        let depths = path.depths.as_ref().unwrap();
        assert_eq!(depths[0], top);
        assert_eq!(depths[depths.len() - 1], floor);
        assert!(
            path.segments
                .iter()
                .zip(depths.windows(2))
                .all(|(arc, heights)| {
                    matches!(arc, Seg2::Arc { ccw: false, .. })
                        && heights[0] > heights[1]
                        && (heights[0] - heights[1]) / arc.length() <= trig::tan(DEFAULT_RAMP_ANGLE)
                })
        );
    }
}
