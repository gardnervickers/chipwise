//! Wall-parallel exterior offsets. Every lap, including a partially loaded
//! lap, starts from the same cutter-centre wall polygon.
use std::f64::consts::PI;

use clipper2_rust::{EndType, JoinType, PointD, inflate_paths_d};

use crate::section::{
    ExceptionKind, LeadTag, MoveKind, PassFamily, PassTag, PathException, Point, bounds,
};

use super::super::{
    Block, EPS, Join, MAX_PASSES, MAX_VERTICES, Planner, Shape, Stage, Trial,
    contour::Contour,
    geometry::{add, distance, dot, left, lerp, scale, segment_distance, sub, unit},
    motion::roll,
};

const ARC_TOLERANCE_MM: f64 = 0.004;
const WALL_MARGIN_MM: f64 = 0.014;
const MAX_INTERVALS: usize = 12;

struct OffsetTrial {
    trial: Trial,
    entry_chords: usize,
    exit_chords: usize,
    carry: bool,
}

impl Planner<'_> {
    pub(in crate::plan) fn clear_wall_offsets(&mut self) -> bool {
        let Some((blank_lo, blank_hi)) = self.rectangular_blank() else {
            return false;
        };
        if !self.path.is_empty() {
            return false;
        }
        let section = &self.level.section;
        let [wall] = section.wall_offset_polylines.as_slice() else {
            return false;
        };
        // Require one exterior island and no enclosed cutter-centre islands.
        if section.centre_domain_polylines.len() != 2 {
            return false;
        }
        let Some((lo, hi)) = bounds(&section.wall_offset_polylines) else {
            return false;
        };
        let raw = self.wall_route((lo[0] + hi[0]) / 2.0, 0, false);
        let notch = raw
            .as_ref()
            .and_then(|c| {
                c.points
                    .windows(3)
                    .position(|p| super::signed_curvature(p[0], p[1], p[2]) > 2.0 / self.radius)
            })
            .map(|i| i + 1);
        let hull = notch.map(|_| convex_outer(wall));
        // A hull may bridge the narrow mouth. A remote concavity requires
        // its own front and cannot be removed by this local relief rule.
        if let Some((index, outer)) = notch.zip(hull.as_ref()) {
            let cusp = raw.as_ref().unwrap().points[index];
            if wall.iter().any(|&p| {
                distance(p, cusp) > 2.0 * self.radius
                    && outer
                        .iter()
                        .zip(outer.iter().cycle().skip(1))
                        .map(|(&a, &b)| segment_distance(p, a, b))
                        .fold(f64::INFINITY, f64::min)
                        > WALL_MARGIN_MM
            }) {
                return false;
            }
        }
        let wall = hull.as_deref().unwrap_or(wall);
        let continuous_shell = section.removable_polylines.iter().any(|ring| {
            area(ring) > 0.0
                && bounds(std::slice::from_ref(ring)).is_some_and(|(lo, hi)| {
                    distance(lo, blank_lo) < 0.01 && distance(hi, blank_hi) < 0.01
                })
        });
        let stock: Vec<_> = section
            .removable_polylines
            .iter()
            .filter(|p| area(p) > 0.0)
            .map(|p| to_polygon(p))
            .collect();
        let wall_edges: Vec<_> = wall
            .iter()
            .copied()
            .zip(wall.iter().copied().cycle().skip(1))
            .collect();
        let width = inflate_paths_d(
            &stock,
            self.radius,
            JoinType::Round,
            EndType::Polygon,
            2.0,
            5,
            ARC_TOLERANCE_MM,
        )
        .into_iter()
        .flatten()
        .map(|p| {
            wall_edges
                .iter()
                .map(|&(a, b)| segment_distance([p.x, p.y], a, b))
                .fold(f64::INFINITY, f64::min)
        })
        .fold(0.0_f64, f64::max);
        let bands = (width / self.step).ceil() as usize;
        if !(3..=MAX_PASSES).contains(&bands) {
            return false;
        }
        let step = width / bands as f64;
        let seam = [(lo[0] + hi[0]) / 2.0, hi[1]];
        let mut cleared_offset = width;
        let mut target = width - step;
        let mut subdivision = 0;
        let mut last_full_offset = false;
        let mut previous_trace: Option<(Vec<Point>, Vec<[Point; 2]>)> = None;
        self.pass_family = Some(PassFamily::OffsetRing);
        for _ in 0..MAX_PASSES {
            let offset = if target <= EPS { 0.0 } else { target };
            let Some(route) = self.exterior_offset(wall, offset, seam) else {
                break;
            };
            let intervals = self.loaded_offsets(&route);
            let next_offset = (offset - step).max(0.0);
            let mut next_route = None;
            let mut blocked = None;
            let mut passes = 0;
            let mut lap = None;
            let mut core = Vec::new();
            let mut isolated_caps = true;
            let mut intervals = intervals.into_iter().take(MAX_INTERVALS).peekable();
            while let Some(interval) = intervals.next() {
                let full = interval.first() == interval.last();
                let length = interval
                    .windows(2)
                    .map(|w| distance(w[0], w[1]))
                    .sum::<f64>();
                let cap = !full && length < 6.0 * self.radius;
                if cap && offset > EPS {
                    let next = next_route
                        .get_or_insert_with(|| self.exterior_offset(wall, next_offset, seam));
                    if next
                        .as_ref()
                        .is_some_and(|next| self.mergeable_cap(&interval, next))
                    {
                        continue;
                    }
                }
                let continuation = full && last_full_offset;
                let carry = continuous_shell
                    && offset > EPS
                    && next_offset <= EPS
                    && intervals.peek().is_none();
                let trial = if continuation {
                    self.continue_wall_offset(&interval, offset == 0.0)
                } else if full {
                    self.enter_closed_offset(&interval, offset == 0.0)
                } else {
                    self.cut_wall_offset(&interval, offset == 0.0, carry)
                };
                match trial {
                    Ok(mut candidate) => {
                        if let Some(start) = lap
                            && !self.join_offset_intervals(&route, &mut candidate.trial)
                        {
                            self.tag_offset_lap(start);
                            lap = None;
                        }
                        last_full_offset = candidate.carry;
                        let entry = candidate.entry_chords;
                        let exit = candidate.exit_chords;
                        let chain = &candidate.trial.chain;
                        core.extend(
                            chain[entry..chain.len() - exit]
                                .windows(2)
                                .map(|pair| [pair[0], pair[1]]),
                        );
                        let first = self.commit_offset(candidate, cap, PassFamily::OffsetRing);
                        if let Some((guide, accepted)) = &previous_trace {
                            self.record_trimmed_spans(first, entry, exit, guide, accepted);
                        }
                        lap.get_or_insert(first);
                        isolated_caps &= cap;
                        passes += 1;
                    }
                    Err(block) => {
                        last_full_offset = false;
                        blocked = Some(block);
                    }
                }
            }
            if let Some(first) = lap {
                self.tag_offset_lap(first);
            }
            if !core.is_empty() {
                previous_trace = Some((route, core));
            }
            if passes > 0
                && isolated_caps
                && let Some(first) = lap
            {
                self.path_exceptions.push(PathException {
                    kind: ExceptionKind::ShortFamilyPass,
                    first_chord: first,
                    last_chord: self.path.len() - 1,
                    reason: "only isolated corner stock is within reach of this outside offset; the tested next offset exceeded a cutting or clearance limit".into(),
                });
            }
            if let Some(block) = blocked {
                let advance = cleared_offset - offset;
                if passes == 0
                    && block.reason == "engagement above normal ceiling"
                    && subdivision < 3
                    && advance > 0.3 * self.step
                {
                    subdivision += 1;
                    target = offset + 0.5 * advance.min(step);
                    continue;
                }
                self.report_wall_stop(Some(block));
            }
            if offset == 0.0 {
                break;
            }
            cleared_offset = offset;
            target = (offset - step).max(0.0);
            subdivision = 0;
        }
        if let Some(index) = notch
            && !self.path.is_empty()
        {
            self.peel_reentrant(&raw.unwrap().points, index);
        }
        self.pass_family = None;
        !self.path.is_empty()
    }

    fn exterior_offset(&self, wall: &[Point], offset: f64, seam: Point) -> Option<Vec<Point>> {
        if offset == 0.0 {
            return if area(wall) > 0.0 {
                let reverse: Vec<_> = wall.iter().rev().copied().collect();
                self.wall_route_from(&reverse, seam[0], 3, true)
            } else {
                self.wall_route_from(wall, seam[0], 3, true)
            }
            .map(|route| route.points);
        }
        let _tracing = self.profile.measure(Stage::Tracing);
        let mut polygons = inflate_paths_d(
            &vec![to_polygon(wall)],
            offset + WALL_MARGIN_MM,
            JoinType::Round,
            EndType::Polygon,
            2.0,
            5,
            ARC_TOLERANCE_MM,
        );
        let mut result = polygons
            .pop()?
            .into_iter()
            .map(|p| [p.x, p.y])
            .collect::<Vec<_>>();
        if area(&result) > 0.0 {
            result.reverse();
        }
        if result.first() == result.last() {
            result.pop();
        }
        let top_seam = [seam[0], seam[1] + offset];
        let mut contour = Contour {
            points: result,
            closed: true,
        };
        contour.station_from(top_seam);
        let mut contour = contour.resample(self.spacing * 0.5, MAX_VERTICES)?;
        contour.smooth(2);
        super::round_wall_notches(&mut contour.points, self.radius * 0.53, self.spacing * 0.5);
        let phase = (0..contour.points.len()).min_by(|&a, &b| {
            distance(top_seam, contour.points[a]).total_cmp(&distance(top_seam, contour.points[b]))
        })?;
        contour.points.rotate_left(phase);
        Some(contour.points)
    }

    fn loaded_offsets(&self, points: &[Point]) -> Vec<Vec<Point>> {
        let n = points.len();
        let chord = |i: usize| (points[i % n], points[(i + 1) % n]);
        let legal: Vec<_> = (0..n)
            .map(|i| {
                let (a, b) = chord(i);
                self.legal(a, b)
            })
            .collect();
        let mut loaded: Vec<_> = (0..n)
            .map(|i| {
                let (a, b) = chord(i);
                legal[i] && !self.material.clear_capsule(a, b, self.radius)
            })
            .collect();
        if loaded.iter().all(|&yes| yes) {
            return vec![
                points
                    .iter()
                    .copied()
                    .chain(points.first().copied())
                    .collect(),
            ];
        }
        let Some(first) = loaded.iter().position(|&yes| yes) else {
            return Vec::new();
        };
        // Keep short stock interruptions in one family member. Leave
        // longer cleared spans to the checked return or retract.
        let max_gap = (2.0 * self.radius / (self.spacing * 0.5)).ceil() as usize;
        let mut i = first + 1;
        while i < first + n {
            let from = i;
            while i < first + n && !loaded[i % n] && legal[i % n] {
                i += 1;
            }
            if loaded[i % n] && i - from <= max_gap {
                for j in from..i {
                    loaded[j % n] = true;
                }
            }
            i += 1;
        }
        let seam = (0..n).find(|&i| !loaded[i]).unwrap_or(first);
        let mut result = Vec::new();
        let mut i = seam + usize::from(!loaded[seam]);
        while i < seam + n {
            if !loaded[i % n] {
                i += 1;
                continue;
            }
            let from = i;
            while i < seam + n && loaded[i % n] {
                i += 1;
            }
            let run = (from..=i).map(|j| points[j % n]).collect::<Vec<_>>();
            result.push(run);
        }
        result
    }

    fn enter_closed_offset(
        &self,
        points: &[Point],
        final_offset: bool,
    ) -> Result<OffsetTrial, Block> {
        let n = points.len() - 1;
        let mut failure = Block {
            at: points[0],
            reason: "no legal lead on the closed wall offset",
        };
        for phase in [0, 1, 3, 5, 7, 2, 4, 6] {
            let start = phase * n / 8;
            let lap = (start..=start + n)
                .map(|i| points[i % n])
                .collect::<Vec<_>>();
            match self.cut_wall_offset(&lap, final_offset, !final_offset) {
                Ok(trial) => return Ok(trial),
                Err(block) => failure = block,
            }
        }
        Err(failure)
    }

    fn cut_wall_offset(
        &self,
        points: &[Point],
        final_offset: bool,
        carry: bool,
    ) -> Result<OffsetTrial, Block> {
        let last = points.len() - 1;
        let trim = ((self.radius / self.spacing).ceil() as usize).min(last / 3);
        let candidate_arcs = |at, heading, sign| {
            [12.0, 20.0, 30.0, 45.0, 60.0]
                .into_iter()
                .map(move |degrees| {
                    roll(
                        at,
                        heading,
                        self.radius,
                        sign * degrees * PI / 180.0,
                        self.spacing * 0.5,
                    )
                })
        };
        let mut failure = Block {
            at: points[0],
            reason: "wall offset tangent leads lacked legal swept clearance",
        };
        let mut starts = (0..=trim).filter_map(|first| {
            let p = points[first];
            let heading = unit(sub(points[first + 1], p));
            candidate_arcs(p, heading, -1.0)
                .filter(|arc| arc.windows(2).all(|chord| self.legal(chord[0], chord[1])))
                .find_map(|arc| self.join(arc[0]).map(|join| (first, arc, join)))
        });
        let exit = (last - trim..=last).rev().find_map(|end| {
            let p = points[end];
            let heading = unit(sub(p, points[end - 1]));
            candidate_arcs(p, heading, 1.0)
                .find(|arc| arc.windows(2).all(|chord| self.legal(chord[0], chord[1])))
                .map(|arc| (end, arc))
        });
        let Some((end, exit)) = exit else {
            return Err(failure);
        };
        for (first, mut lead, join) in starts.by_ref().take(3) {
            let first_cut = lead.len() - 1;
            let carry = carry && end == last;
            lead.extend_from_slice(&points[first + 1..=end]);
            if !carry {
                lead.extend_from_slice(&exit[1..]);
            }
            let join = if matches!(join, Join::Down) {
                Join::ClearRapid
            } else {
                join
            };
            let trial = self.try_chain(lead.clone(), join, false, Shape::Closed);
            let mut trial = match trial {
                Ok(trial) if trial.blocked.is_none() => trial,
                Ok(trial) => {
                    failure = trial.blocked.unwrap();
                    if final_offset
                        && failure.reason == "engagement above normal ceiling"
                        && let Ok(finishing) = self.try_chain(lead, join, true, Shape::Closed)
                        && finishing.blocked.is_none()
                        && self.finish_budget(&finishing)
                    {
                        finishing
                    } else if distance(failure.at, points[first]) <= self.radius {
                        continue;
                    } else {
                        break;
                    }
                }
                Err(block) => {
                    failure = block;
                    continue;
                }
            };
            if final_offset {
                trial.wall_contour_start = Some(first_cut);
            }
            if matches!(trial.join, Join::Lift(None))
                && let Some(link) = self.rapid_headland(trial.chain[0])
            {
                trial.return_link = link;
                trial.join = Join::ClearRapid;
            }
            return Ok(OffsetTrial {
                trial,
                entry_chords: first_cut,
                exit_chords: if carry { 0 } else { exit.len() - 1 },
                carry,
            });
        }
        Err(failure)
    }

    /// Full rings share one seam. Complete the normal advance gradually
    /// while retaining the previous lap's tangent, then hold the new offset.
    fn continue_wall_offset(
        &self,
        points: &[Point],
        final_offset: bool,
    ) -> Result<OffsetTrial, Block> {
        let current = self.current().unwrap();
        let n = points.len() - 1;
        let phase = (0..n)
            .min_by(|&a, &b| distance(current, points[a]).total_cmp(&distance(current, points[b])))
            .unwrap();
        let points = (phase..=phase + n)
            .map(|i| points[i % n])
            .collect::<Vec<_>>();
        let shift = sub(current, points[0]);
        let transition = self.radius * 4.0;
        let mut length = 0.0;
        let mut chain = vec![current];
        let mut end = 1;
        for (i, segment) in points.windows(2).enumerate() {
            length += distance(segment[0], segment[1]);
            let t = (length / transition).min(1.0);
            if t < 1.0 {
                end = i + 2;
            }
            let weight = 1.0 - t * t * (3.0 - 2.0 * t);
            chain.push(add(segment[1], scale(shift, weight)));
        }
        let mut exit_chords = 0;
        if final_offset {
            chain.extend_from_slice(&points[1..=end]);
            let out = unit(sub(points[end], points[end - 1]));
            let exit = roll(points[end], out, self.radius, PI / 6.0, self.spacing * 0.5);
            exit_chords = exit.len() - 1;
            chain.extend_from_slice(&exit[1..]);
        }
        let mut trial = self.try_chain(chain.clone(), Join::Continue, false, Shape::Closed)?;
        if let Some(block) = trial.blocked {
            if final_offset
                && block.reason == "engagement above normal ceiling"
                && let Ok(finishing) = self.try_chain(chain, Join::Continue, true, Shape::Closed)
                && finishing.blocked.is_none()
                && self.finish_budget(&finishing)
            {
                trial = finishing;
            } else {
                return Err(block);
            }
        }
        if final_offset {
            trial.wall_contour_start = Some(end);
        }
        trial.spiral = true;
        Ok(OffsetTrial {
            trial,
            entry_chords: 0,
            exit_chords,
            carry: !final_offset,
        })
    }

    fn mergeable_cap(&self, cap: &[Point], next: &[Point]) -> bool {
        let centre = cap[cap.len() / 2];
        let intervals = self.loaded_offsets(next);
        let nearest = |points: &[Point]| {
            points
                .iter()
                .map(|&p| distance(p, centre))
                .fold(f64::INFINITY, f64::min)
        };
        intervals
            .iter()
            .min_by(|a, b| nearest(a).total_cmp(&nearest(b)))
            .is_some_and(|interval| {
                nearest(interval) < 1.25 * self.step
                    && self.cut_wall_offset(interval, false, false).is_ok()
            })
    }

    fn rapid_headland(&self, to: Point) -> Option<Vec<Point>> {
        let from = self.current()?;
        if self.pocket_link_clear(from, to) {
            return Some(Vec::new());
        }
        if !self.pocket_link_clear(from, from) || !self.pocket_link_clear(to, to) {
            return None;
        }
        (0..2)
            .flat_map(|axis| {
                [-1.0, 1.0].into_iter().flat_map(move |sign| {
                    [0.0, 0.5, 1.0, 1.5, 2.0].into_iter().map(move |step| {
                        let lane = (sign * from[axis]).max(sign * to[axis]) + step * self.step;
                        let mut a = from;
                        let mut b = to;
                        a[axis] = lane * sign;
                        b[axis] = lane * sign;
                        [a, b]
                    })
                })
            })
            .filter(|&[a, b]| {
                self.pocket_link_clear(from, a)
                    && self.pocket_link_clear(a, b)
                    && self.pocket_link_clear(b, to)
            })
            .min_by(|a, b| {
                let length =
                    |&[a, b]: &[Point; 2]| distance(from, a) + distance(a, b) + distance(b, to);
                length(a).total_cmp(&length(b))
            })
            .map(Vec::from)
    }

    fn join_offset_intervals(&self, route: &[Point], trial: &mut Trial) -> bool {
        let from = self.current().unwrap();
        let to = trial.chain[0];
        if self.pocket_link_clear(from, to) {
            trial.join = Join::ClearRapid;
            return true;
        }
        let nearest = |p: Point| {
            (0..route.len())
                .min_by(|&a, &b| distance(p, route[a]).total_cmp(&distance(p, route[b])))
                .unwrap()
        };
        let start = nearest(from);
        let end = nearest(to);
        let n = route.len();
        let span = (end + n - start) % n;
        let mut at = from;
        let mut waypoints = Vec::new();
        for i in (0..=span).step_by(((2.0 * self.radius) / (0.5 * self.spacing)).ceil() as usize) {
            let next = route[(start + i) % n];
            if !self.pocket_link_clear(at, next) {
                break;
            }
            waypoints.push(next);
            at = next;
        }
        if !waypoints.is_empty() && self.pocket_link_clear(at, to) {
            trial.return_link = waypoints;
            trial.join = Join::ClearRapid;
            return true;
        }
        if let Some((Join::Down, mut link)) = self.exterior_join(to)
            && std::iter::once(from)
                .chain(link.iter().copied())
                .zip(link.iter().copied().chain([to]))
                .all(|(a, b)| self.pocket_link_clear(a, b))
        {
            if link.last() == Some(&to) {
                link.pop();
            }
            trial.return_link = link;
            trial.join = Join::ClearRapid;
            return true;
        }
        false
    }

    fn commit_offset(&mut self, mut offset: OffsetTrial, cap: bool, family: PassFamily) -> usize {
        let length = offset.trial.length;
        let chord_count = offset.trial.chain.len() - 1;
        if let Join::Lift(Some(air)) = offset.trial.join
            && self.pocket_link_clear(air, offset.trial.chain[0])
        {
            self.travel_above(air, self.level.depth);
            self.emit(offset.trial.chain[0], self.level.depth, MoveKind::Rapid);
            offset.trial.join = Join::Continue;
        }
        self.commit_as(offset.trial, family);
        let first = self.path.len() - chord_count;
        let last = self.path.len() - 1;
        let ranges = [
            (first, offset.entry_chords),
            (last + 1 - offset.exit_chords, offset.exit_chords),
        ];
        for (start, count) in ranges {
            if count >= 2 {
                self.lead_tags.push(LeadTag {
                    first_chord: start,
                    last_chord: start + count - 1,
                });
            }
        }
        if cap && length < 6.0 * self.radius {
            self.path_exceptions.push(PathException {
                kind: ExceptionKind::TinyMove,
                first_chord: first,
                last_chord: last,
                reason: "isolated corner stock; the next wall offset cannot merge this span within the load and clearance checks".into(),
            });
        }
        first
    }

    /// The nominal parallel guide has no preceding cutting chord where
    /// loading trimmed it away. Record just those unavailable projections
    /// and the tangent roll ends of the current clipped member.
    fn record_trimmed_spans(
        &mut self,
        first: usize,
        entry: usize,
        exit: usize,
        previous_guide: &[Point],
        previous_cut: &[[Point; 2]],
    ) {
        let last = self.path.len() - 1;
        let tolerance = 0.8 * self.spacing;
        let projected = |point: Point, a: Point, b: Point| {
            let d = sub(b, a);
            let t = (dot(sub(point, a), d) / dot(d, d).max(EPS)).clamp(0.0, 1.0);
            lerp(a, b, t)
        };
        let lacks_reference = |point: Point| {
            let Some(nearest) = previous_guide
                .iter()
                .zip(previous_guide.iter().cycle().skip(1))
                .map(|(&a, &b)| projected(point, a, b))
                .min_by(|&a, &b| distance(point, a).total_cmp(&distance(point, b)))
            else {
                return false;
            };
            previous_cut
                .iter()
                .all(|&[a, b]| segment_distance(nearest, a, b) > tolerance)
        };
        let mut start = None;
        for index in first..=last + 1 {
            let clipped = index <= last
                && (index < first + entry
                    || index > last - exit
                    || lacks_reference(lerp(
                        self.path[index - 1].xy(),
                        self.path[index].xy(),
                        0.5,
                    )));
            if clipped {
                start.get_or_insert(index);
            } else if let Some(from) = start.take() {
                self.path_exceptions.push(PathException {
                    kind: ExceptionKind::TrimmedEnd,
                    first_chord: from,
                    last_chord: index - 1,
                    reason: "tangent lead or normal projection onto a stock-trimmed span of the previous wall offset".into(),
                });
            }
        }
    }

    fn peel_reentrant(&mut self, route: &[Point], cusp: usize) {
        let flank = (1.5 * self.radius / (0.5 * self.spacing)).ceil() as usize;
        if cusp < flank || cusp + flank >= route.len() {
            return;
        }
        let a = route[cusp - flank];
        let b = route[cusp + flank];
        let heading = unit(sub(b, a));
        let into = scale(left(heading), -1.0);
        let at = route[cusp];
        let floor = add(a, scale(heading, dot(sub(at, a), heading)));
        let floor = add(floor, scale(into, 0.006));
        let depth = dot(sub(at, floor), into);
        if depth <= 0.5 * self.step {
            return;
        }
        let span = 0.75 * self.radius;
        let run = span + 0.19 * self.radius;
        let count = (2.0 * run / (0.5 * self.spacing)).ceil() as usize;
        let flank = &route[cusp - flank..=cusp + flank];
        let stations = (0..=count)
            .map(|i| {
                let travel = run * (2.0 * i as f64 / count as f64 - 1.0);
                let base = add(floor, scale(heading, travel));
                let t = (travel.abs() / span).min(1.0);
                let weight = 0.5 + 0.5 * (PI * t).cos();
                let allowance = flank
                    .windows(2)
                    .find_map(|w| {
                        let lo = dot(sub(w[0], floor), heading);
                        let hi = dot(sub(w[1], floor), heading);
                        (lo <= travel && travel < hi).then(|| {
                            let wall = lerp(w[0], w[1], (travel - lo) / (hi - lo));
                            (dot(sub(wall, base), into) - 0.025).max(0.0)
                        })
                    })
                    .unwrap_or(0.0);
                (base, weight, allowance)
            })
            .collect::<Vec<_>>();
        let mut advance = 0.0;
        for _ in 0..8 {
            let mut accepted = None;
            for step in [0.80, 0.55, 0.34, 0.19, 0.13] {
                let target = (advance + step * self.step).min(depth);
                if target - advance < 0.12 * self.step {
                    continue;
                }
                let Some(candidate) = self.notch_lap(&stations, into, target) else {
                    continue;
                };
                accepted = Some((target, candidate));
                break;
            }
            let Some((position, trial)) = accepted else {
                break;
            };
            advance = position;
            let first = self.commit_offset(trial, false, PassFamily::CornerPeel);
            let last = self.path.len() - 1;
            let mut exception = |kind| {
                self.path_exceptions.push(PathException {
                kind,
                first_chord: first,
                last_chord: last,
                reason: "reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides".into(),
            })
            };
            exception(ExceptionKind::TinyMove);
            exception(ExceptionKind::ShortFamilyPass);
            exception(ExceptionKind::Family);
            self.ring_stats.notch_cleanup_passes += 1;
        }
    }

    fn notch_lap(
        &self,
        stations: &[(Point, f64, f64)],
        into: Point,
        depth: f64,
    ) -> Option<OffsetTrial> {
        let shifts = stations
            .iter()
            .map(|&(_, weight, allowance)| (depth * weight).min(allowance))
            .collect::<Vec<_>>();
        let path = stations
            .iter()
            .enumerate()
            .map(|(i, &(base, _, allowance))| {
                let shift = if i == 0 || i + 1 == shifts.len() {
                    shifts[i]
                } else {
                    (0.25 * shifts[i - 1] + 0.5 * shifts[i] + 0.25 * shifts[i + 1]).min(allowance)
                };
                add(base, scale(into, shift))
            })
            .collect::<Vec<_>>();
        let loaded = |pair: &[Point]| {
            !self
                .material
                .clear_capsule(pair[0], pair[1], self.radius + 0.02)
        };
        let start = path.windows(2).position(loaded)?.saturating_sub(1);
        let end = (path.windows(2).rposition(loaded)? + 2).min(path.len() - 1);
        let (first, entry) = (0..=start).rev().find_map(|i| {
            let tangent = unit(sub(path[i + 1], path[i]));
            let arc = roll(
                path[i],
                tangent,
                self.radius,
                -PI / 15.0,
                self.spacing * 0.5,
            );
            self.pocket_link_clear(arc[0], arc[0]).then_some((i, arc))
        })?;
        let tangent = unit(sub(path[end], path[end - 1]));
        let exit = roll(
            path[end],
            tangent,
            self.radius,
            PI / 15.0,
            self.spacing * 0.5,
        );
        let from = entry[0];
        let join = self
            .current()
            .filter(|&a| self.pocket_link_clear(a, from))
            .map_or(Join::Lift(None), |_| Join::ClearRapid);
        let entry_chords = entry.len() - 1;
        let exit_chords = exit.len() - 1;
        let mut chain = entry;
        chain.extend_from_slice(&path[first + 1..=end]);
        chain.extend_from_slice(&exit[1..]);
        let mut trial = self
            .try_chain(chain.clone(), join, false, Shape::Front)
            .ok()?;
        if trial
            .blocked
            .is_some_and(|block| block.reason == "engagement above normal ceiling")
            && depth >= self.step
            && let Ok(finishing) = self.try_chain(chain, join, true, Shape::Front)
            && finishing.blocked.is_none()
            && self.finish_budget(&finishing)
        {
            trial = finishing;
        }
        (trial.blocked.is_none() && trial.engaged > self.material.pitch).then_some(OffsetTrial {
            trial,
            entry_chords,
            exit_chords,
            carry: false,
        })
    }

    fn tag_offset_lap(&mut self, first: usize) {
        self.pass_tags.push(PassTag {
            first_chord: first,
            last_chord: self.path.len() - 1,
            family: PassFamily::OffsetRing,
        });
    }
}

/// Straight continuation across a tight reentrant mouth. The omitted
/// branch remains a separately verified corner peel.
fn convex_outer(points: &[Point]) -> Vec<Point> {
    let mut sorted = points.to_vec();
    sorted.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    sorted.dedup();
    let half_hull = |source: &mut dyn Iterator<Item = &Point>| {
        let mut hull = Vec::new();
        for &p in source {
            while hull.len() >= 2 {
                let a = hull[hull.len() - 2];
                let b = hull[hull.len() - 1];
                let [x, y] = sub(b, a);
                let [u, v] = sub(p, b);
                if x * v - y * u > 0.0 {
                    break;
                }
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
        hull
    };
    let mut lower = half_hull(&mut sorted.iter());
    lower.extend(half_hull(&mut sorted.iter().rev()));
    lower.reverse();
    lower
}

fn to_polygon(points: &[Point]) -> Vec<PointD> {
    points.iter().map(|&[x, y]| PointD::new(x, y)).collect()
}

fn area(points: &[Point]) -> f64 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
        .sum::<f64>()
        / 2.0
}
