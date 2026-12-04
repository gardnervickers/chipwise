//! Wall-parallel passes on either side of a split neck.

use super::{
    FrontHistory, Neck, Planner, Point, WALL_MARGIN, WallRegion, add, distance, dot, left, scale,
    sub, unit,
};

impl Planner<'_> {
    pub(super) fn shoulder_wall(&self, region: &WallRegion<'_>, neck: Neck) -> Option<[Point; 2]> {
        region
            .parallel_boundary(WALL_MARGIN)
            .iter()
            .flat_map(|wall| wall.points.iter().zip(wall.points.iter().cycle().skip(1)))
            .filter(|&(a, b)| distance(*a, *b) >= 4.0 * self.radius)
            .map(|(&a, &b)| {
                let near = super::super::segment_distance(neck.midpoint(), a, b);
                (near, [a, b])
            })
            .filter(|&(near, _)| near <= neck.width + WALL_MARGIN)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, wall)| wall)
    }

    pub(super) fn cut_shoulder_corridor(
        &mut self,
        neck: Neck,
        wall: [Point; 2],
        history: &mut FrontHistory,
    ) {
        let heading = unit(sub(wall[1], wall[0]));
        let throat = dot(sub(neck.midpoint(), wall[0]), heading);
        let length = distance(wall[0], wall[1]);
        // Each pass enters on the climb side of one boundary, crosses the
        // funnel, and rolls out in the direction of the opposite boundary.
        // The lower and upper funnel advance from their wide ends.
        for (mut station, sense) in [(0.0, 1.0), (length, -1.0)] {
            let mut last_refusal = None;
            let mut stalled = 0;
            for _ in 0..64 {
                let remaining = sense * (throat - station);
                if remaining <= self.spacing {
                    break;
                }
                let width = self.funnel_width(wall[0], heading, station);
                let mut step = self.step.min((0.45 * width).max(0.25 * self.step));
                let mut advanced = false;
                let mut refusal = None;
                for _ in 0..3 {
                    let next = station + sense * step.min(remaining - self.spacing);
                    let points = self.funnel_arc(wall[0], heading, next, sense, throat);
                    if points.len() < 3 {
                        break;
                    }
                    let has_stock = points
                        .windows(2)
                        .any(|w| !self.material.clear_capsule(w[0], w[1], self.radius));
                    if !has_stock {
                        station = next;
                        advanced = true;
                        break;
                    }
                    match self.cut_harmonic_interval(&points, false, true, false, history) {
                        Ok(None) => {
                            station = next;
                            advanced = true;
                            break;
                        }
                        Ok(Some(block)) | Err(block) => refusal = Some(block),
                    }
                    step *= 0.5;
                }
                if advanced {
                    stalled = 0;
                    continue;
                }
                if let Some(block) = refusal {
                    last_refusal = Some(block);
                }
                stalled += 1;
                if stalled == 5 || width <= self.material.pitch {
                    break;
                }
                // A single bad station can be a contour crossing in an
                // otherwise clear overlap with the bay. Probe the next
                // station while keeping the failed sweep in the gap scan.
                station += sense * (0.33 * self.step).min(remaining);
            }
            if let Some(block) = last_refusal {
                self.stops.push(block);
                self.field_notice("solved_field_corridor_gap", block.at, block.reason);
            }
            if crate::spike_flag("S5_TRACE_SOLVED_FIELD").is_some() {
                eprintln!(
                    "shoulder funnel sense={sense:+.0} final_station={station:.3} refusal={:?}",
                    last_refusal.map(|b| (b.at, b.reason))
                );
            }
        }
    }

    fn funnel_width(&self, origin: Point, heading: Point, station: f64) -> f64 {
        self.funnel_width_to(origin, heading, station, 2.0 * self.radius)
    }

    fn funnel_width_to(&self, origin: Point, heading: Point, station: f64, limit: f64) -> f64 {
        let on_wall = add(origin, scale(heading, station));
        let inward = left(heading);
        let mut width = 0.0;
        let quantum = self.material.pitch;
        while width + quantum <= limit
            && self.legal(
                add(on_wall, scale(inward, width)),
                add(on_wall, scale(inward, width + quantum)),
            )
        {
            width += quantum;
        }
        width
    }

    pub(super) fn funnel_arc(
        &self,
        origin: Point,
        heading: Point,
        station: f64,
        sense: f64,
        throat: f64,
    ) -> Vec<Point> {
        self.funnel_stroke(origin, heading, station, sense, throat, false)
    }

    pub(super) fn funnel_stroke(
        &self,
        origin: Point,
        heading: Point,
        station: f64,
        sense: f64,
        throat: f64,
        clear_bank: bool,
    ) -> Vec<Point> {
        let limit = if clear_bank { 3.0 } else { 2.0 } * self.radius;
        let width = self.funnel_width_to(origin, heading, station, limit);
        if width <= self.material.pitch {
            return Vec::new();
        }
        let remaining = sense * (throat - station);
        let bulge = (0.35 * width.min(2.0 * self.radius)).min(remaining * 0.33);
        let count = (width / (0.45 * self.spacing)).ceil() as usize;
        let inward = left(heading);
        let mut points = Vec::with_capacity(count + 5);
        for i in 0..=count.max(4) {
            let t = i as f64 / count.max(4) as f64;
            let width_share = if sense > 0.0 { t } else { 1.0 - t };
            let (up, across) = (std::f64::consts::PI * width_share).sin_cos();
            let along = station + sense * bulge * up;
            let local_width = self.funnel_width_to(origin, heading, along, width);
            let offset = 0.5 * local_width * (1.0 - across);
            points.push(add(
                add(origin, scale(heading, along)),
                scale(inward, offset),
            ));
        }
        points
    }
}
