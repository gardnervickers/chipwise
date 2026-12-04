//! Stay-down routing through the stock left by committed cuts.

use std::{cmp::Reverse, collections::BinaryHeap, sync::OnceLock};

use crate::{
    eval::path_seconds,
    section::{MoveKind, PathPoint, Point},
};

use super::{
    EPS, Join, LINK_MARGIN, Planner, Stage, Trial, Work,
    geometry::{distance, lerp},
};

const MAX_EXPANSIONS: usize = 3_000;
const ROUTE_EXPANSIONS: usize = 480;
const CHORD_TOLERANCE: f64 = 0.02;

pub(in crate::plan) mod choice;
#[path = "stock_route.rs"]
pub(super) mod stock_route;

/// Retain the run 7 link policy for the controlled comparison.
pub(super) fn legacy_links() -> bool {
    static LEGACY: OnceLock<bool> = OnceLock::new();
    *LEGACY.get_or_init(|| crate::spike_flag("S5_LEGACY_LINKS").is_some_and(|value| value == "1"))
}

impl Planner<'_> {
    /// The endpoints and the entire swept capsule must pass the same
    /// clearance check as the interior graph edges.
    pub(super) fn pocket_link_clear(&self, a: Point, b: Point) -> bool {
        let stock_clear = || self.material.clear_capsule(a, b, self.radius + LINK_MARGIN);
        if a == b {
            // A point with stock under the cutter cannot be a link endpoint.
            stock_clear() && self.legal(a, b)
        } else {
            self.legal(a, b) && stock_clear()
        }
    }

    pub(super) fn pocket_link(&self, to: Point, next: Option<Point>) -> Option<Vec<Point>> {
        let _timer = self.profile.measure(Stage::Links);
        let current = self.path.last()?;
        let from = current.xy();
        if !self.pocket_link_clear(from, from) || !self.pocket_link_clear(to, to) {
            self.profile.count(Work::BlockedLinkEndpoints);
            return None;
        }
        let (route, work) = if self.pocket_link_clear(from, to) {
            (vec![to], Work::DirectLinks)
        } else if let Some(route) = self.retrace_link(from, to) {
            (route, Work::RetracedLinks)
        } else {
            (
                self.lattice_link(from, to, self.radius * 0.5, ROUTE_EXPANSIONS)?,
                Work::LatticeLinks,
            )
        };
        if self.down_is_faster(&route, next, MoveKind::Link) {
            self.profile.count(work);
            Some(route)
        } else {
            self.profile.count(Work::SlowerLinks);
            None
        }
    }

    /// Only search for a return once the next cut has been selected. Rejected
    /// cut candidates cannot consume the shared route search budget.
    pub(super) fn prefer_stay_down(&self, trial: &mut Trial, start: Point) {
        if legacy_links() || !matches!(trial.join, Join::Lift(None)) {
            return;
        }
        let Some(current) = self
            .path
            .last()
            .filter(|p| (p.z_chart_depth - self.level.depth).abs() <= EPS)
        else {
            return;
        };
        let from = current.xy();
        if from == start {
            trial.join = Join::ClearRapid;
            return;
        }
        if !self.pocket_link_clear(from, from) || !self.pocket_link_clear(start, start) {
            self.profile.count(Work::BlockedLinkEndpoints);
            return;
        }

        let _timer = self.profile.measure(Stage::Links);
        let (mut route, work) = if self.pocket_link_clear(from, start) {
            (vec![start], Work::DirectLinks)
        } else if let Some(route) = self.retrace_link(from, start) {
            (self.shortcut_link(from, &route), Work::RetracedLinks)
        } else if let Some(route) = self
            .lattice_link(from, start, self.radius * 0.5, ROUTE_EXPANSIONS / 3)
            .or_else(|| self.lattice_link(from, start, self.radius / 8.0, ROUTE_EXPANSIONS))
        {
            (route, Work::LatticeLinks)
        } else {
            return;
        };
        route = self.round_link(from, &route);
        if !self.down_is_faster(&route, trial.chain.get(1).copied(), MoveKind::Rapid) {
            self.profile.count(Work::SlowerLinks);
            return;
        }
        route.pop();
        trial.return_link = route;
        // The independent replay certifies same-depth Rapid with the same
        // inflated cutter capsule as a fed Link.
        trial.join = Join::ClearRapid;
        self.profile.count(work);
    }

    fn down_is_faster(&self, route: &[Point], next: Option<Point>, kind: MoveKind) -> bool {
        let p = |[x, y]: Point, z_chart_depth, kind| PathPoint {
            x,
            y,
            z_chart_depth,
            kind,
        };
        let depth = self.level.depth;
        let to = *route.last().unwrap();
        let mut down = Vec::with_capacity(route.len() + 3);
        if let Some(previous) = self.path.iter().rev().nth(1) {
            down.push(*previous);
        }
        let current = *self.path.last().unwrap();
        down.push(current);
        let mut above = down.clone();
        down.extend(route.iter().map(|&at| p(at, depth, kind)));
        above.extend([
            p(current.xy(), self.safe_z, MoveKind::Retract),
            p(to, self.safe_z, MoveKind::Rapid),
            p(to, depth, MoveKind::Plunge),
        ]);
        if let Some(next) = next {
            down.push(p(next, depth, MoveKind::Cut));
            above.push(p(next, depth, MoveKind::Cut));
        }
        path_seconds(&down) <= path_seconds(&above)
    }

    fn retrace_link(&self, from: Point, to: Point) -> Option<Vec<Point>> {
        let mut route = Vec::new();
        let mut at = from;
        for previous in self.path.iter().rev().skip(1).take(32) {
            if (previous.z_chart_depth - self.level.depth).abs() > super::EPS {
                break;
            }
            let point = previous.xy();
            if !self.pocket_link_clear(at, point) {
                break;
            }
            route.push(point);
            at = point;
            if self.pocket_link_clear(at, to) {
                route.push(to);
                return Some(route);
            }
        }
        None
    }

    fn lattice_link(
        &self,
        from: Point,
        to: Point,
        pitch: f64,
        search_budget: usize,
    ) -> Option<Vec<Point>> {
        let max = search_budget.min(MAX_EXPANSIONS.saturating_sub(self.profile.link_nodes.get()));
        if max == 0 {
            return None;
        }
        let f = &self.field;
        let width = (f.width as f64 * f.pitch / pitch).ceil() as usize;
        let height = (f.height as f64 * f.pitch / pitch).ceil() as usize;
        let goal = width.saturating_mul(height);
        if goal > 300_000 {
            return None;
        }
        let point = |id| {
            if id == goal {
                to
            } else {
                [
                    f.origin[0] + (id % width) as f64 * pitch,
                    f.origin[1] + (id / width) as f64 * pitch,
                ]
            }
        };
        // Integer millimetre costs give the heap an explicit, stable tie-break.
        let cost = |a, b| (distance(a, b) * 1_000_000.0).round() as u64;
        let mut pending = BinaryHeap::new();
        let mut best = vec![u64::MAX; goal + 1];
        let mut parent = vec![goal; goal + 1];
        let mut cleared = vec![None; goal];
        let grid = |x: isize, y: isize| {
            (x >= 0 && y >= 0 && x < width as isize && y < height as isize)
                .then(|| y as usize * width + x as usize)
        };
        let seed: [isize; 2] =
            std::array::from_fn(|i| ((from[i] - f.origin[i]) / pitch).round() as isize);
        for y in seed[1] - 1..=seed[1] + 1 {
            for x in seed[0] - 1..=seed[0] + 1 {
                if let Some(i) = grid(x, y)
                    && self.pocket_link_clear(from, point(i))
                {
                    best[i] = cost(from, point(i));
                    pending.push(Reverse((best[i] + cost(point(i), to), best[i], i)));
                }
            }
        }
        for _ in 0..max {
            let Reverse((_, g, i)) = pending.pop()?;
            if g != best[i] {
                continue;
            }
            self.profile
                .link_nodes
                .set(self.profile.link_nodes.get() + 1);
            if i == goal {
                let mut route = vec![to];
                let mut i = parent[goal];
                while i != goal {
                    route.push(point(i));
                    i = parent[i];
                }
                route.reverse();
                return Some(self.shortcut_link(from, &route));
            }
            let a = point(i);
            let [x, y] = [(i % width) as isize, (i / width) as isize];
            let neighbors = [
                grid(x - 1, y - 1),
                grid(x, y - 1),
                grid(x + 1, y - 1),
                grid(x - 1, y),
                grid(x + 1, y),
                grid(x - 1, y + 1),
                grid(x, y + 1),
                grid(x + 1, y + 1),
                (distance(a, to) <= 2.0 * pitch).then_some(goal),
            ];
            for j in neighbors.into_iter().flatten() {
                let b = point(j);
                let next = g + cost(a, b);
                if next >= best[j]
                    || (j != goal
                        && !*cleared[j].get_or_insert_with(|| self.pocket_link_clear(b, b)))
                    || !self.pocket_link_clear(a, b)
                {
                    continue;
                }
                best[j] = next;
                parent[j] = i;
                pending.push(Reverse((next + cost(b, to), next, j)));
            }
        }
        None
    }

    fn shortcut_link(&self, mut from: Point, route: &[Point]) -> Vec<Point> {
        let mut remaining = route;
        let mut result = Vec::new();
        while let Some((last, &to)) = remaining
            .iter()
            .enumerate()
            .rev()
            .find(|&(i, &to)| i == 0 || self.pocket_link_clear(from, to))
        {
            result.push(to);
            remaining = &remaining[last + 1..];
            from = to;
        }
        result
    }

    fn round_link(&self, from: Point, route: &[Point]) -> Vec<Point> {
        let corners: Vec<_> = std::iter::once(from).chain(route.iter().copied()).collect();
        let mut result = Vec::new();
        let mut previous = from;
        for pair in corners.windows(3) {
            let [a, b, c] = [pair[0], pair[1], pair[2]];
            let incoming = distance(a, b);
            let outgoing = distance(b, c);
            let mut rounded = None;
            if incoming > EPS && outgoing > EPS {
                for trim in [0.2 * self.radius, 0.07 * self.radius] {
                    let trim = trim.min(0.25 * incoming.min(outgoing));
                    let entry = lerp(b, a, trim / incoming);
                    let exit = lerp(b, c, trim / outgoing);
                    let steps = ((0.5 * trim / CHORD_TOLERANCE).sqrt().ceil() as usize).max(2);
                    let points: Vec<_> = (0..=steps)
                        .map(|i| {
                            let t = i as f64 / steps as f64;
                            lerp(lerp(entry, b, t), lerp(b, exit, t), t)
                        })
                        .collect();
                    if self.pocket_link_clear(previous, entry)
                        && points
                            .windows(2)
                            .all(|w| self.pocket_link_clear(w[0], w[1]))
                    {
                        rounded = Some(points);
                        break;
                    }
                }
            }
            if let Some(points) = rounded {
                previous = *points.last().unwrap();
                result.extend(points);
            } else {
                previous = b;
                result.push(b);
            }
        }
        result.push(*route.last().unwrap());
        if std::iter::once(from)
            .chain(result.iter().copied())
            .zip(result.iter().copied())
            .all(|(a, b)| self.pocket_link_clear(a, b))
        {
            result
        } else {
            route.to_vec()
        }
    }
}
