//! Climb clearing for rectangular blanks with an exterior wall.
//! Loaded wraps give way to one-way strips as faces reach the wall.
#[path = "wall_offsets.rs"]
mod wall_offsets;

use std::f64::consts::{FRAC_PI_2, TAU};

use crate::section::{EdgeKind, MoveKind, PassFamily, Point, bounds, segments};

use super::{
    Block, EPS, Join, LINK_MARGIN, MAX_PASSES, MAX_VERTICES, Planner, Shape, Stage, Trial,
    contour::{Contour, signed_curvature},
    geometry::{add, distance, intersection, left, lerp, scale, sub, unit},
    motion::roll,
};

#[derive(Clone, Copy)]
struct Envelope {
    left: f64,
    right: f64,
    bottom: f64,
    top: f64,
}

impl Envelope {
    fn new(lo: Point, hi: Point, pad: f64) -> Self {
        Self {
            left: lo[0] - pad,
            right: hi[0] + pad,
            bottom: lo[1] - pad,
            top: hi[1] + pad,
        }
    }

    fn faces(self) -> [f64; 4] {
        [self.right, -self.bottom, -self.left, self.top]
    }

    fn corners(self, r: f64) -> [Point; 4] {
        [
            [self.right - r, self.top - r],
            [self.right - r, self.bottom + r],
            [self.left + r, self.bottom + r],
            [self.left + r, self.top - r],
        ]
    }

    fn contains(self, p: Point, r: f64) -> bool {
        let x = p[0].clamp(self.left + r, self.right - r);
        let y = p[1].clamp(self.bottom + r, self.top - r);
        distance(p, [x, y]) <= r
    }
}

pub(super) const LAP_LOAD_FRACTION: f64 = 0.5;
pub(super) const LAP_LOADED_LENGTH: f64 = 0.90;

#[derive(Clone, Copy)]
struct Side {
    outward: Point,
    heading: Point,
}

const SIDES: [Side; 4] = [
    Side {
        outward: [1.0, 0.0],
        heading: [0.0, -1.0],
    },
    Side {
        outward: [0.0, -1.0],
        heading: [-1.0, 0.0],
    },
    Side {
        outward: [-1.0, 0.0],
        heading: [0.0, 1.0],
    },
    Side {
        outward: [0.0, 1.0],
        heading: [1.0, 0.0],
    },
];

impl Side {
    fn point(self, across: f64, along: f64) -> Point {
        add(scale(self.outward, across), scale(self.heading, along))
    }
}

impl Planner<'_> {
    pub(super) fn clear_exterior_wall(&mut self) -> bool {
        let Some((blank_lo, blank_hi)) = self.rectangular_blank() else {
            return false;
        };
        let wall = &self.level.section.centre_domain_polylines;
        let Some(boundary) = wall.iter().find(|ring| {
            segments(std::slice::from_ref(ring))
                .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
                .sum::<f64>()
                < 0.0
        }) else {
            return false;
        };
        let (lo, hi) = bounds(std::slice::from_ref(boundary)).unwrap();
        let envelope = Envelope::new(lo, hi, 0.0);
        let blank = Envelope::new(blank_lo, blank_hi, 0.0);
        let seam = (lo[0] + hi[0]) * 0.5;
        let mouth = exterior_top(boundary, seam).unwrap_or(envelope.top);
        let recessed = envelope.top - mouth > self.step;
        if recessed {
            let boundary = boundary.clone();
            self.peel_exterior_recess(&boundary, blank, mouth);
        }
        let walls = envelope.faces();
        let mut stock_faces = [f64::NEG_INFINITY; 4];
        for (i, &stock) in self.field.remaining.iter().enumerate() {
            if stock {
                let [x, y] = self.field.index_point(i);
                for (extent, sample) in stock_faces.iter_mut().zip([x, -y, -x, y]) {
                    *extent = extent.max(sample + 0.5 * self.field.pitch);
                }
            }
        }
        for (i, (outside, wall)) in stock_faces.into_iter().zip(walls).enumerate() {
            let width = outside.min(blank.faces()[i]) + self.radius - wall;
            if width > 1.05 * self.step {
                let bands = (width / self.step).ceil() as usize;
                let step = width / bands as f64;
                let mut strip = envelope;
                match i {
                    0 => strip.right += step,
                    1 => strip.bottom -= step,
                    2 => strip.left -= step,
                    _ => strip.top += step,
                }
                self.clear_side(i, blank, strip, bands - 1, step);
            }
        }
        let air_y = if recessed {
            blank.bottom - self.radius - 2.0 * LINK_MARGIN
        } else {
            (1..=8)
                .map(|i| mouth + i as f64 * self.step * 0.4)
                .find(|&y| {
                    y >= blank.top + self.radius + 2.0 * LINK_MARGIN
                        || self.clear_between([seam, y], [seam, y], self.radius + LINK_MARGIN)
                })
                .unwrap_or(blank.top + self.radius + 2.0 * LINK_MARGIN)
                .min(blank.top + self.radius + 2.0 * LINK_MARGIN)
        };
        self.finish_exterior_from(seam, envelope, self.radius, air_y)
            .is_some()
    }

    fn peel_exterior_recess(&mut self, wall: &[Point], blank: Envelope, floor: f64) {
        let margin = self.radius + 2.0 * LINK_MARGIN;
        let start_x = blank.left - margin;
        let end_x = blank.right + margin;
        let spacing = self.spacing * 0.75;
        let intervals = ((end_x - start_x) / spacing).ceil() as usize;
        let ceiling = blank.top + margin;
        let coordinates: Vec<_> = (0..=intervals)
            .map(|i| {
                let x = start_x + (end_x - start_x) * i as f64 / intervals as f64;
                (x, exterior_top(wall, x).map_or(floor, |y| y + 0.03))
            })
            .collect();
        let mut outside = ceiling;
        for _ in 0..30 {
            if outside <= floor + EPS {
                break;
            }
            let mut accepted = None;
            let mut blocked = None;
            for advance in [0.82, 0.55, 0.34, 0.19, 0.09] {
                let y = (outside - self.step * advance).max(floor);
                let mut points: Vec<_> = coordinates
                    .iter()
                    .map(|&(x, stop)| [x, y.max(stop)])
                    .collect();
                for _ in 0..10 {
                    let old = points.clone();
                    for j in 1..intervals {
                        let average = (old[j - 1][1] + old[j][1] * 2.0 + old[j + 1][1]) * 0.25;
                        points[j][1] = average.max(coordinates[j].1);
                    }
                }
                if !self.pocket_link_clear(points[0], points[0]) {
                    continue;
                }
                match self.try_chain(points, Join::Lift(None), false, Shape::Front) {
                    Ok(mut trial) if trial.blocked.is_none() => {
                        if let Some(mut route) =
                            self.pocket_link(trial.chain[0], trial.chain.get(1).copied())
                        {
                            route.pop();
                            trial.return_link = route;
                            trial.join = Join::Down;
                        }
                        accepted = Some((y, Some(trial)));
                        break;
                    }
                    Err(block)
                        if block.reason == "candidate had no sustained right-side cutting" =>
                    {
                        accepted = Some((y, None));
                        break;
                    }
                    Ok(trial) => blocked = trial.blocked.or(blocked),
                    Err(block) => blocked = Some(block),
                }
            }
            let Some((y, trial)) = accepted else {
                if let Some(block) = blocked {
                    self.stops.push(block);
                    self.fallbacks.push(super::Notice {
                        kind: "open_recess_stopped",
                        location: block.at,
                        reason: block.reason,
                    });
                }
                break;
            };
            outside = y;
            if let Some(trial) = trial {
                self.commit_as(trial, PassFamily::OneWayOffset);
                self.ring_stats.open_strip_passes += 1;
            }
        }
    }

    pub(super) fn clear_ring(&mut self) -> bool {
        if self.clear_wall_offsets() {
            return true;
        }
        let Some((wall, radius, seam)) = self.exterior_envelopes() else {
            return false;
        };
        let section = &self.level.section;
        let Some((lo, hi)) = bounds(&section.removable_polylines) else {
            return false;
        };
        let (blank_lo, blank_hi) = bounds(&section.stock_polylines).unwrap();
        let surface = Envelope::new(lo, hi, self.radius);
        let blank = Envelope::new(blank_lo, blank_hi, 0.0);
        let mut target = surface;
        let mut laps = [0; 4];
        let mut step = [0.0; 4];
        for (i, (from, to)) in surface.faces().into_iter().zip(wall.faces()).enumerate() {
            let width = (from - to).max(0.0);
            laps[i] = (width / self.step).ceil() as usize;
            if laps[i] > 0 {
                step[i] = width / laps[i] as f64;
            }
        }

        // A full wrap must pay for the entire circuit in load. Recover a
        // verified prefix only through the open-strip path below.
        for _ in 0..MAX_PASSES {
            if laps.contains(&0) {
                break;
            }
            let inner = Envelope {
                left: target.left + step[2],
                right: target.right - step[0],
                bottom: target.bottom + step[1],
                top: target.top - step[3],
            };
            let Some(points) = revolution(
                if self.path.is_empty() { inner } else { target },
                inner,
                radius,
                seam,
                self.spacing,
            ) else {
                break;
            };
            let trial = if self.path.is_empty() {
                self.enter_ring(points, seam, target)
            } else {
                self.try_chain(points, Join::Continue, false, Shape::Spiral)
                    .ok()
            };
            let Some(mut trial) = trial.filter(|trial| {
                trial.blocked.is_none() && trial.loaded >= LAP_LOADED_LENGTH * trial.length
            }) else {
                break;
            };
            trial.spiral = true;
            self.commit(trial);
            target = inner;
            laps.iter_mut().for_each(|n| *n -= 1);
        }

        // One remaining loaded interval has a straight analytic front.
        // Multiple intervals may connect around a corner, so let the
        // distance tracer follow their shared front rather than batching
        // the faces independently.
        let mut active = (0..4).filter(|&i| laps[i] > 0);
        if let Some(i) = active.next() {
            if active.next().is_some() {
                return false;
            }
            self.clear_side(i, blank, wall, laps[i], step[i]);
        }
        if let Some(smoothing) = self.finish_exterior(seam, wall, radius) {
            self.finish_notch(seam, smoothing);
        }
        true
    }

    fn enter_ring(&self, mut points: Vec<Point>, seam: f64, surface: Envelope) -> Option<Trial> {
        let start = [seam - 3.0 * self.radius, surface.top + 2.0 * LINK_MARGIN];
        let join = self.join(start)?;
        let end = points[0];
        let count = (distance(start, end) / self.spacing).ceil() as usize;
        let mut ramp = Vec::with_capacity(count + points.len());
        for i in 0..count {
            let t = i as f64 / count as f64;
            ramp.push([
                start[0] + (end[0] - start[0]) * t,
                start[1] + (end[1] - start[1]) * t * t * (3.0 - 2.0 * t),
            ]);
        }
        ramp.append(&mut points);
        self.try_chain(ramp, join, false, Shape::Spiral).ok()
    }

    fn clear_side(&mut self, i: usize, blank: Envelope, wall: Envelope, laps: usize, step: f64) {
        let side = SIDES[i];
        let guard = self.radius + LINK_MARGIN + 0.012;
        let faces = blank.faces();
        let inlet = -faces[(i + 3) % 4] - guard;
        let outlet = faces[(i + 1) % 4] + guard;
        let roll_radius = self.radius * 0.18;
        let outer_lane = faces[i] + guard;
        let margin = self.radius + LINK_MARGIN;
        let mut last_out: Option<(Vec<Point>, f64)> = None;
        for n in (0..laps).rev().take(MAX_PASSES) {
            let across = wall.faces()[i] + n as f64 * step;
            let from = side.point(across, inlet);
            let to = side.point(across, outlet);
            let lead = roll(
                from,
                side.heading,
                roll_radius,
                -FRAC_PI_2,
                self.spacing * 0.5,
            );
            let exit = roll(to, side.heading, roll_radius, FRAC_PI_2, self.spacing * 0.5);
            let at = lead[0];
            let clear_chord = |a, b| {
                self.legal(a, b) && self.clear_between(a, b, margin) && !self.crosses_link(a, b)
            };
            if !lead.windows(2).all(|p| clear_chord(p[0], p[1])) {
                self.report_strip_stop(at, "open strip roll-in lacked swept clearance");
                break;
            }

            let (join, link) = if let Some((out, previous_across)) = &last_out {
                let Some(route) = self.strip_return(side, out, &lead, *previous_across, outer_lane)
                else {
                    self.report_strip_stop(at, "no swept-clear down return for open strip");
                    break;
                };
                (Join::Down, route)
            } else if let Some(join) = self.exterior_join(at) {
                join
            } else {
                self.report_strip_stop(at, "no cleared first entry for open strip");
                break;
            };
            let n = (distance(from, to) / self.spacing).ceil() as usize;
            let points = (0..=n)
                .map(|i| lerp(from, to, i as f64 / n as f64))
                .collect();
            match self.try_chain(points, join, false, Shape::Spiral) {
                Ok(mut trial) if trial.blocked.is_none() && trial.engaged > self.spacing => {
                    trial.lead = lead;
                    trial.return_link = link;
                    self.commit_as(trial, PassFamily::OneWayOffset);
                    self.ring_stats.open_strip_passes += 1;
                    self.ring_stats.open_strip_down_returns += usize::from(last_out.is_some());
                    last_out = Some((exit, across));
                }
                Ok(trial) => {
                    let block = trial.blocked.unwrap_or(Block {
                        at: from,
                        reason: "open strip had no sustained engagement",
                    });
                    self.report_strip_stop(block.at, block.reason);
                    break;
                }
                Err(block) => {
                    self.report_strip_stop(block.at, block.reason);
                    break;
                }
            }
        }
        if let Some((exit, _)) = last_out
            && exit.windows(2).all(|p| {
                self.legal(p[0], p[1])
                    && self.clear_between(p[0], p[1], margin)
                    && !self.crosses_link(p[0], p[1])
            })
        {
            for &point in &exit[1..] {
                self.emit(point, self.level.depth, MoveKind::Lead);
            }
        }
    }

    fn strip_return(
        &self,
        side: Side,
        exit: &[Point],
        lead: &[Point],
        previous_across: f64,
        outer_lane: f64,
    ) -> Option<Vec<Point>> {
        use super::geometry::dot;

        let at = lead[0];
        let end = *exit.last()?;
        let margin = self.radius + LINK_MARGIN;
        let clear =
            |a, b| self.legal(a, b) && self.clear_between(a, b, margin) && !self.crosses_link(a, b);
        if !exit.windows(2).all(|p| clear(p[0], p[1])) {
            return None;
        }
        // Try the direct chord and a set of shared headland lanes. Use
        // the shortest clear candidate. The last lane is outside the blank.
        let clearance = LINK_MARGIN + 2.0 * self.field.pitch;
        let first = previous_across + clearance;
        let along_end = dot(end, side.heading);
        let along_at = dot(at, side.heading);
        let candidates = std::iter::once(Vec::new())
            .chain(
                [first, dot(end, side.outward)]
                    .into_iter()
                    .map(|lane| vec![side.point(lane, along_end), side.point(lane, along_at)]),
            )
            .chain(std::iter::once(vec![
                side.point(outer_lane - self.radius * 0.25, along_end),
                side.point(outer_lane, along_end - self.radius * 0.25),
                side.point(outer_lane, along_at + self.radius * 0.25),
                side.point(outer_lane - self.radius * 0.25, along_at),
            ]));
        let length = |route: &[Point]| {
            std::iter::once(end)
                .chain(route.iter().copied())
                .chain(std::iter::once(at))
                .zip(route.iter().copied().chain(std::iter::once(at)))
                .map(|(a, b)| distance(a, b))
                .sum::<f64>()
        };
        let route = candidates
            .filter(|route| {
                std::iter::once(end)
                    .chain(route.iter().copied())
                    .zip(route.iter().copied().chain(std::iter::once(at)))
                    .all(|(a, b)| clear(a, b))
            })
            .min_by(|a, b| length(a).total_cmp(&length(b)))?;
        Some(exit[1..].iter().copied().chain(route).collect())
    }

    /// A small visibility graph of the blank's headlands. Each edge is
    /// still independently checked against the live stock and centre domain.
    fn exterior_join(&self, at: Point) -> Option<(Join, Vec<Point>)> {
        let join = self.join(at)?;
        let Some(current) = self.current().filter(|_| matches!(join, Join::Lift(None))) else {
            return Some((join, Vec::new()));
        };
        let (lo, hi) = bounds(&self.level.section.stock_polylines)?;
        let (x0, x1, y0, y1) = (lo[0], hi[0], lo[1], hi[1]);
        let pad = 1.16 * self.radius + LINK_MARGIN;
        let diagonal = pad * std::f64::consts::FRAC_1_SQRT_2;
        let nodes = [
            current,
            at,
            [x1, y1 + pad],
            [x1 + diagonal, y1 + diagonal],
            [x1 + pad, y1],
            [x1 + pad, y0],
            [x1 + diagonal, y0 - diagonal],
            [x1, y0 - pad],
            [x0, y0 - pad],
            [x0 - diagonal, y0 - diagonal],
            [x0 - pad, y0],
            [x0 - pad, y1],
            [x0 - diagonal, y1 + diagonal],
            [x0, y1 + pad],
        ];
        let margin = self.radius + LINK_MARGIN;
        let mut costs = [f64::INFINITY; 14];
        let mut previous = [0; 14];
        let mut visited = [false; 14];
        costs[0] = 0.0;
        for _ in 0..nodes.len() {
            let Some(from) = (0..nodes.len())
                .filter(|&i| !visited[i] && costs[i].is_finite())
                .min_by(|&a, &b| costs[a].total_cmp(&costs[b]))
            else {
                break;
            };
            if from == 1 {
                let mut path = Vec::new();
                let mut i = previous[1];
                while i != 0 {
                    path.push(nodes[i]);
                    i = previous[i];
                }
                path.reverse();
                return Some((Join::Down, path));
            }
            visited[from] = true;
            for to in 1..nodes.len() {
                let a = nodes[from];
                let b = nodes[to];
                let cost = costs[from] + distance(a, b);
                if !visited[to]
                    && cost < costs[to]
                    && self.legal(a, b)
                    && self.clear_between(a, b, margin)
                    && !self.crosses_link(a, b)
                {
                    costs[to] = cost;
                    previous[to] = from;
                }
            }
        }
        Some((join, Vec::new()))
    }

    fn report_strip_stop(&mut self, at: Point, reason: &'static str) {
        self.stops.push(Block { at, reason });
        self.fallbacks.push(super::Notice {
            kind: "open_strip_stopped",
            location: at,
            reason,
        });
    }

    fn exterior_envelopes(&self) -> Option<(Envelope, f64, f64)> {
        if !self.path.is_empty() {
            return None;
        }
        let section = &self.level.section;
        let [wall] = section.wall_offset_polylines.as_slice() else {
            return None;
        };
        self.rectangular_blank()?;
        let (wall_lo, wall_hi) = bounds(&section.wall_offset_polylines)?;
        let radius = self.radius * 1.025;
        let inner = Envelope::new(wall_lo, wall_hi, self.field.pitch * 0.14);
        if inner.right - inner.left <= 2.0 * radius
            || inner.top - inner.bottom <= 2.0 * radius
            || !wall.iter().all(|&p| inner.contains(p, radius))
        {
            return None;
        }
        Some((inner, radius, (wall_lo[0] + wall_hi[0]) * 0.5))
    }

    fn rectangular_blank(&self) -> Option<(Point, Point)> {
        let section = &self.level.section;
        let [blank] = section.stock_polylines.as_slice() else {
            return None;
        };
        let (lo, hi) = bounds(&section.stock_polylines)?;
        let rectangular = blank
            .iter()
            .all(|p| (0..2).all(|i| (p[i] - lo[i]).abs() < EPS || (p[i] - hi[i]).abs() < EPS));
        let all_sides_open = segments(&section.stock_polylines).all(|(a, b)| {
            section.edges.iter().any(|edge| {
                if !matches!(edge.kind, EdgeKind::Open) {
                    return false;
                }
                let from = *edge.points.first().unwrap();
                let to = *edge.points.last().unwrap();
                const SECTION_TOLERANCE: f64 = 0.01;
                (distance(a, from) <= SECTION_TOLERANCE && distance(b, to) <= SECTION_TOLERANCE)
                    || (distance(a, to) <= SECTION_TOLERANCE
                        && distance(b, from) <= SECTION_TOLERANCE)
            })
        });
        (rectangular && all_sides_open).then_some((lo, hi))
    }

    fn finish_exterior(&mut self, seam: f64, envelope: Envelope, radius: f64) -> Option<usize> {
        self.finish_exterior_from(
            seam,
            envelope,
            radius,
            envelope.top + 2.0 * self.field.pitch,
        )
    }

    fn finish_exterior_from(
        &mut self,
        seam: f64,
        envelope: Envelope,
        radius: f64,
        approach_y: f64,
    ) -> Option<usize> {
        let from_bottom = approach_y < envelope.bottom;
        let routes: Vec<_> = [0, 2, 4, 6]
            .into_iter()
            .filter_map(|smoothing| {
                let mut route = self.wall_route(seam, smoothing, true)?;
                if from_bottom {
                    let target = [seam, envelope.bottom];
                    let phase = route
                        .points
                        .iter()
                        .enumerate()
                        .min_by(|(_, a), (_, b)| {
                            distance(**a, target).total_cmp(&distance(**b, target))
                        })?
                        .0;
                    route.points.rotate_left(phase);
                }
                Some((smoothing, route))
            })
            .collect();
        let start = [seam, approach_y];
        let mut failure = None;
        for _ in 0..8 {
            let continuing = !from_bottom
                && self
                    .current()
                    .is_some_and(|p| distance(p, [seam, envelope.top]) <= EPS);
            let Some((current, join, link)) = (if continuing {
                self.current().map(|p| (p, Join::Continue, Vec::new()))
            } else {
                self.exterior_join(start)
                    .map(|(join, route)| (start, join, route))
            }) else {
                failure = Some(Block {
                    at: start,
                    reason: "no cleared entrance for the wall contour",
                });
                break;
            };
            let steps = (self.radius * 2.0 / (self.spacing * 0.5)).ceil() as usize;
            let mut patch = None;
            for (smoothing, contour) in &routes {
                let mut direct = contour.points.clone();
                if direct.len() <= steps {
                    continue;
                }
                let shift = sub(current, direct[0]);
                direct.extend_from_within(..=steps);
                for (i, point) in direct.iter_mut().take(steps).enumerate() {
                    let t = i as f64 / steps as f64;
                    *point = add(*point, scale(shift, 1.0 - t * t * (3.0 - 2.0 * t)));
                }
                match self.try_chain(direct, join, false, Shape::Spiral) {
                    Ok(mut trial) if trial.blocked.is_none() => {
                        trial.wall_contour_start = Some(steps);
                        trial.return_link = link;
                        self.commit_as(trial, PassFamily::OffsetRing);
                        return Some(*smoothing);
                    }
                    Ok(trial) => {
                        failure = trial.blocked;
                        if let Some(block) = trial.blocked
                            && block.reason == "engagement above normal ceiling"
                        {
                            patch = Some((contour, block.at));
                        }
                    }
                    Err(block) => failure = Some(block),
                }
            }
            if let Some((contour, location)) = patch
                && self.clear_wall_patch(contour, envelope, radius, location)
            {
                continue;
            }
            break;
        }
        self.report_wall_stop(failure);
        None
    }

    /// Peel a short band around a loaded corner or reentrant cut before
    /// rechecking the full contour. The end offsets taper into cleared space.
    fn clear_wall_patch(
        &mut self,
        contour: &Contour,
        envelope: Envelope,
        radius: f64,
        location: Point,
    ) -> bool {
        let points = &contour.points;
        let n = points.len();
        let Some((center, _)) = points
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| distance(**a, location).total_cmp(&distance(**b, location)))
        else {
            return false;
        };
        let flank = ((self.radius * 2.7) / (self.spacing * 0.5)).ceil() as usize;
        if 2 * flank >= n {
            return false;
        }
        let taper = (flank / 2).max(1);
        let interior = [
            (envelope.left + envelope.right) * 0.5,
            (envelope.bottom + envelope.top) * 0.5,
        ];
        let outer: Vec<_> = (0..=2 * flank)
            .map(|j| {
                let p = points[(center + n - flank + j) % n];
                let direction = unit(sub(p, interior));
                let mut low = 0.0;
                let mut high = self.radius * 3.0;
                for _ in 0..24 {
                    let offset = (low + high) * 0.5;
                    if envelope.contains(add(p, scale(direction, offset)), radius) {
                        low = offset;
                    } else {
                        high = offset;
                    }
                }
                add(p, scale(direction, low))
            })
            .collect();
        let residue: Vec<_> = self
            .material
            .residue_near(location, self.radius * 2.0)
            .filter(|&p| self.field.can_reach(p, self.radius))
            .collect();
        let mut best: Option<(Trial, usize)> = None;
        for (radial, fraction) in [
            (true, 0.15),
            (true, 0.30),
            (true, 0.50),
            (true, 0.70),
            (true, 0.85),
            (false, 0.05),
            (false, 0.18),
            (false, 0.35),
            (false, 0.55),
        ] {
            let chain: Vec<_> = (0..=2 * flank)
                .map(|j| {
                    let i = (center + n - flank + j) % n;
                    let t = (j.min(2 * flank - j) as f64 / taper as f64).min(1.0);
                    let ramp = 1.0 - t * t * (3.0 - 2.0 * t);
                    let tangent = unit(sub(points[(i + 1) % n], points[(i + n - 1) % n]));
                    let point = if radial {
                        lerp(points[i], outer[j], fraction)
                    } else {
                        points[i]
                    };
                    let shift = self.radius * (if radial { 0.0 } else { fraction } + 0.55 * ramp);
                    add(point, scale(left(tangent), shift))
                })
                .collect();
            let Some((join, link)) = self.exterior_join(chain[0]) else {
                continue;
            };
            let Ok(mut trial) = self.try_chain(chain, join, false, Shape::Spiral) else {
                continue;
            };
            trial.return_link = link;
            let swept = residue
                .iter()
                .filter(|&&p| !trial.material.occupied(p))
                .count();
            if swept >= 3 && best.as_ref().is_none_or(|(_, count)| swept > *count) {
                best = Some((trial, swept));
            }
        }
        if let Some((trial, _)) = best {
            self.fallbacks.push(super::Notice {
                kind: "wall_patch",
                location,
                reason: "localized partial wall approach reduced engagement",
            });
            self.commit_as(trial, PassFamily::CornerPeel);
            true
        } else {
            false
        }
    }

    fn report_wall_stop(&mut self, failure: Option<Block>) {
        if let Some(block) = failure {
            self.stops.push(block);
            self.fallbacks.push(super::Notice {
                kind: "wall_pass_blocked",
                location: block.at,
                reason: block.reason,
            });
        }
    }

    fn finish_notch(&mut self, seam: f64, smoothing: usize) {
        // Follow the local branch to the cusp. Re-enter only when the
        // previous checked pass removed enough stock to change the bite.
        for _ in 0..3 {
            let mut best = None;
            for smoothing in [smoothing, 0]
                .into_iter()
                .take(1 + usize::from(smoothing != 0))
            {
                let Some(route) = self.wall_route(seam, smoothing, false) else {
                    return;
                };
                let Some(corner) = route
                    .points
                    .windows(3)
                    .position(|p| signed_curvature(p[0], p[1], p[2]) > 2.0 / self.radius)
                    .map(|i| i + 1)
                else {
                    continue;
                };
                let mut points = route.points;
                let tip = points[corner];
                let lead_steps = (3.0 * self.radius / (0.5 * self.spacing)).ceil() as usize;
                let start = corner
                    .saturating_sub(lead_steps + (self.radius / self.spacing).ceil() as usize);
                points.truncate(corner + 1);
                points.drain(..start);
                if points.len() <= lead_steps {
                    continue;
                }
                let outward = left(unit(sub(points[1], points[0])));
                let margin = self.radius * 0.45;
                for (i, point) in points.iter_mut().take(lead_steps).enumerate() {
                    let t = i as f64 / lead_steps as f64;
                    *point = add(
                        *point,
                        scale(outward, margin * (1.0 - t * t * (3.0 - 2.0 * t))),
                    );
                }
                let Some((join, route)) = self.exterior_join(points[0]) else {
                    continue;
                };
                let Ok(mut base) = self.try_chain(points, join, false, Shape::Spiral) else {
                    continue;
                };
                base.return_link = route;
                let trial = self.finish_notch_arc(base);
                if trial.work <= self.field.pitch.powi(2) {
                    continue;
                }
                let cut = self
                    .material
                    .residue_near(tip, 1.5 * self.radius)
                    .filter(|&p| {
                        distance(p, tip) <= 1.5 * self.radius
                            && self.field.can_reach(p, self.radius)
                            && !trial.material.occupied(p)
                    })
                    .count();
                if cut > 1 && best.as_ref().is_none_or(|(_, old)| cut > *old) {
                    best = Some((trial, cut));
                }
            }
            let Some((trial, _)) = best else {
                break;
            };
            if let Some(block) = trial.blocked {
                self.stops.push(block);
            }
            self.commit_as(trial, PassFamily::CornerPeel);
            self.ring_stats.notch_cleanup_passes += 1;
        }
    }

    fn finish_notch_arc(&self, base: Trial) -> Trial {
        let Some(block) = base.blocked else {
            return base;
        };
        if block.reason != "engagement above normal ceiling" {
            return base;
        }
        let prefix = base.chain.len().saturating_sub(12);
        if prefix < 2 {
            return base;
        }
        let Ok(mut lead_up) = self.try_chain(
            base.chain[..prefix].to_vec(),
            base.join,
            false,
            Shape::Spiral,
        ) else {
            return base;
        };
        lead_up.return_link.clone_from(&base.return_link);
        if lead_up.blocked.is_some() {
            return base;
        }
        let _checks = self.profile.measure(Stage::Checks);
        let residue: Vec<_> = self
            .material
            .residue_near(block.at, 1.5 * self.radius)
            .filter(|&p| {
                distance(p, block.at) <= self.radius * 1.5 && self.field.can_reach(p, self.radius)
            })
            .collect();
        let swept = |trial: &Trial| {
            residue
                .iter()
                .filter(|&&p| !trial.material.occupied(p))
                .count()
        };
        let mut best = base.clone();
        let mut best_count = swept(&best);
        for &point in &base.chain[prefix..] {
            if self.advance(&mut lead_up, point, None, false).is_err() {
                break;
            }
            let n = lead_up.chain.len();
            let current = lead_up.chain[n - 1];
            let d = unit(sub(current, lead_up.chain[n - 2]));
            for fraction in [
                0.51, 0.56, 0.62, 0.69, 0.77, 0.86, 0.96, 1.04, 1.19, 1.37, 1.61, 1.9,
            ] {
                let points = roll(current, d, self.radius * fraction, 1.5, self.spacing * 0.5);
                let sweep = |finishing: bool| {
                    let mut trial = lead_up.clone();
                    for &to in &points[1..] {
                        if let Err(reason) = self.advance(&mut trial, to, None, finishing) {
                            trial.blocked = Some(Block { at: to, reason });
                            break;
                        }
                    }
                    trial
                };
                let normal = sweep(false);
                let count = swept(&normal);
                if count > best_count {
                    best_count = count;
                    best = normal.clone();
                }
                if normal
                    .blocked
                    .is_some_and(|block| block.reason == "engagement above normal ceiling")
                {
                    let finishing = sweep(true);
                    let count = swept(&finishing);
                    if count > best_count
                        && count == residue.len()
                        && finishing.blocked.is_none()
                        && self.finish_budget(&finishing)
                    {
                        return finishing;
                    }
                }
            }
        }
        best
    }

    fn wall_route(&self, seam: f64, smoothing: usize, round_notch: bool) -> Option<Contour> {
        let _timer = self.profile.measure(Stage::Tracing);
        let wall = self
            .level
            .section
            .centre_domain_polylines
            .iter()
            .find(|ring| {
                crate::section::segments(std::slice::from_ref(ring))
                    .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
                    .sum::<f64>()
                    < 0.0
            })?;
        self.wall_route_from(wall, seam, smoothing, round_notch)
    }

    fn wall_route_from(
        &self,
        wall: &[Point],
        seam: f64,
        smoothing: usize,
        round_notch: bool,
    ) -> Option<Contour> {
        let mut points = wall.to_vec();
        if points.first() == points.last() {
            points.pop();
        }
        let n = points.len();
        let (phase, top) = (0..n)
            .filter_map(|i| {
                let a = points[i];
                let b = points[(i + 1) % n];
                (a[0] <= seam && b[0] > seam)
                    .then(|| (i, lerp(a, b, (seam - a[0]) / (b[0] - a[0]))))
            })
            .max_by(|a, b| a.1[1].total_cmp(&b.1[1]))?;
        points.rotate_left((phase + 1) % n);
        if distance(points[n - 1], top) <= EPS {
            points.pop();
        }
        points.insert(0, top);
        let mut contour = Contour {
            points,
            closed: true,
        }
        .resample(self.spacing * 0.5, MAX_VERTICES)?;
        let raw = contour.points.clone();
        contour.smooth(smoothing);
        let n = raw.len();
        for (i, point) in contour.points.iter_mut().enumerate() {
            let tangent = unit(sub(raw[(i + 1) % n], raw[(i + n - 1) % n]));
            *point = add(
                raw[i],
                scale(left(tangent), 0.012 + distance(*point, raw[i]) * 1.1),
            );
        }
        contour.smooth(smoothing);
        if round_notch {
            round_wall_notches(&mut contour.points, self.radius * 0.53, self.spacing * 0.5);
        }
        Some(contour)
    }
}

fn exterior_top(wall: &[Point], x: f64) -> Option<f64> {
    wall.iter()
        .zip(wall.iter().cycle().skip(1))
        .filter_map(|(&a, &b)| {
            (a[0] <= x && b[0] > x).then(|| lerp(a, b, (x - a[0]) / (b[0] - a[0]))[1])
        })
        .max_by(f64::total_cmp)
}

/// Offset both flanks into free space by the fillet radius. Their intersection
/// is the centre of a circle tangent to both flanks of a reentrant wall join.
pub(super) fn round_wall_notches(points: &mut Vec<Point>, radius: f64, spacing: f64) -> Vec<Point> {
    let mut fillets = Vec::new();
    let scale_limit = (radius * 3.0 / spacing).ceil() as usize;
    let mut i = 2;
    while i + 2 < points.len() {
        let curvature = signed_curvature(points[i - 1], points[i], points[i + 1]);
        if curvature <= radius.recip() {
            i += 1;
            continue;
        }
        let lo = i.saturating_sub(scale_limit).max(1);
        let hi = (i + scale_limit).min(points.len() - 2);
        let offset = |j: usize| {
            let tangent = unit(sub(points[j + 1], points[j - 1]));
            add(points[j], scale(left(tangent), radius))
        };
        let mut best = None;
        for a in lo..i - 1 {
            for b in i + 1..hi {
                if let Some((t, u)) =
                    intersection(offset(a), offset(a + 1), offset(b), offset(b + 1))
                {
                    let score = b - a;
                    if best.is_none_or(|(before, after, _, _)| score < after - before) {
                        best = Some((a, b, t, u));
                    }
                }
            }
        }
        let Some((a, b, t, u)) = best else {
            i += 1;
            continue;
        };
        let center = lerp(offset(a), offset(a + 1), t);
        let angle = |p: Point| (p[1] - center[1]).atan2(p[0] - center[0]);
        let start = angle(lerp(points[a], points[a + 1], t));
        let end = angle(lerp(points[b], points[b + 1], u));
        let sweep = (end - start).rem_euclid(TAU);
        if sweep >= std::f64::consts::PI {
            i += 1;
            continue;
        }
        let count = (radius * sweep / spacing).ceil() as usize;
        if count == 0 {
            i += 1;
            continue;
        }
        fillets.push(points[i]);
        points.splice(
            a + 1..=b,
            (0..=count).map(|j| {
                let theta = start + sweep * j as f64 / count as f64;
                add(center, scale([theta.cos(), theta.sin()], radius))
            }),
        );
        i = a + count + 2;
    }
    fillets
}

/// Corresponding straight and circular segments are parameterized together.
/// Easing the blend at the seam keeps both endpoint tangents on the top face.
fn revolution(
    outer: Envelope,
    inner: Envelope,
    radius: f64,
    seam: f64,
    spacing: f64,
) -> Option<Vec<Point>> {
    let segments = |bounds: Envelope| {
        let corners = bounds.corners(radius);
        let seam = [seam, bounds.top];
        let mut segments = vec![Segment::Line(seam, add(corners[0], [0.0, radius]))];
        for (i, &center) in corners.iter().enumerate() {
            let angle = (1.0 - i as f64) * FRAC_PI_2;
            let arc = Segment::Arc(center, radius, angle);
            segments.push(arc);
            // The next arc starts at the same orientation as this arc ends.
            let end = if i == 3 {
                seam
            } else {
                let next_angle = angle - FRAC_PI_2;
                add(
                    corners[i + 1],
                    scale([next_angle.cos(), next_angle.sin()], radius),
                )
            };
            segments.push(Segment::Line(arc.point(1.0), end));
        }
        segments
    };
    let outer = segments(outer);
    let inner = segments(inner);
    let lengths: Vec<_> = outer.iter().map(|s| s.length()).collect();
    let total = lengths.iter().sum::<f64>();
    let mut travel = 0.0;
    let mut points = vec![outer[0].point(0.0)];
    for ((outer, inner), length) in outer.into_iter().zip(inner).zip(lengths) {
        let samples = (length / spacing).ceil() as usize;
        if points.len() + samples > MAX_VERTICES {
            return None;
        }
        for i in 1..=samples {
            let t = i as f64 / samples as f64;
            let f = (travel + t * length) / total;
            let blend = f * f * (3.0 - 2.0 * f);
            points.push(lerp(outer.point(t), inner.point(t), blend));
        }
        travel += length;
    }
    Some(points)
}

#[derive(Clone, Copy)]
enum Segment {
    Line(Point, Point),
    Arc(Point, f64, f64),
}

impl Segment {
    fn point(self, t: f64) -> Point {
        match self {
            Self::Line(from, to) => lerp(from, to, t),
            Self::Arc(center, radius, start) => {
                let angle = start - t * FRAC_PI_2;
                add(center, scale([angle.cos(), angle.sin()], radius))
            }
        }
    }

    fn length(self) -> f64 {
        match self {
            Self::Line(from, to) => distance(from, to),
            Self::Arc(_, radius, _) => radius * FRAC_PI_2,
        }
    }
}
