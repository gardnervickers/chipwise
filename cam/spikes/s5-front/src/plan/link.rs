//! Stay-down routing through the stock left by committed cuts.

use std::{cmp::Reverse, collections::BinaryHeap};

use crate::{
    eval::path_seconds,
    section::{MoveKind, PathPoint, Point},
};

use super::{LINK_MARGIN, Planner, Stage, Work, geometry::distance};

const MAX_EXPANSIONS: usize = 20_000;

impl Planner<'_> {
    /// The endpoints and the entire swept capsule must pass the same
    /// clearance check as the interior graph edges.
    pub(super) fn pocket_link_clear(&self, a: Point, b: Point) -> bool {
        self.legal(a, b) && self.material.clear_capsule(a, b, self.radius + LINK_MARGIN)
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
            (self.lattice_link(from, to)?, Work::LatticeLinks)
        };
        if self.down_is_faster(&route, next) {
            self.profile.count(work);
            Some(route)
        } else {
            self.profile.count(Work::SlowerLinks);
            None
        }
    }

    fn down_is_faster(&self, route: &[Point], next: Option<Point>) -> bool {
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
        down.extend(route.iter().map(|&at| p(at, depth, MoveKind::Link)));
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

    fn lattice_link(&self, from: Point, to: Point) -> Option<Vec<Point>> {
        let pitch = self.radius * 0.5;
        let f = &self.field;
        let width = (f.width as f64 * f.pitch / pitch).ceil() as usize;
        let height = (f.height as f64 * f.pitch / pitch).ceil() as usize;
        let goal = width * height;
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
        let max = MAX_EXPANSIONS.saturating_sub(self.profile.link_nodes.get());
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
}
