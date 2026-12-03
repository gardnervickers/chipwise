//! Deterministic any-angle A* over the committed swept-stock columns.

use std::{cmp::Reverse, collections::BinaryHeap};

use crate::{clearance::ClearedColumns, eval::TravelDomain, section::Point};

use super::super::geometry::{distance, lerp};

const PER_ROUTE: usize = 1_200;
const PER_LEVEL: usize = 40_000;

#[derive(Default)]
pub(in crate::plan) struct Router {
    expansions: usize,
}

pub(in crate::plan) enum Search {
    Found(Vec<Point>),
    Blocked(Point),
    Disconnected,
    Budget,
}

impl Router {
    pub(in crate::plan) fn around_blank(
        &mut self,
        stock: &ClearedColumns,
        domain: &TravelDomain,
        from: Point,
        to: Point,
        depth: f64,
        radius: f64,
    ) -> Vec<Vec<Point>> {
        let mut routes = Vec::new();
        let start = stock.exterior_stations(from);
        let end = stock.exterior_stations(to);
        for a in start {
            if !domain.legal(from, a) || !stock.exterior_leg(from, a, depth) {
                continue;
            }
            for &b in &end {
                if domain.legal(b, to)
                    && stock.exterior_leg(b, to, depth)
                    && let Search::Found(middle) = self.search(stock, domain, a, b, depth, radius)
                {
                    let mut route = vec![a];
                    route.extend(middle);
                    route.push(to);
                    routes.push(route);
                }
            }
        }
        routes
    }

    pub(in crate::plan) fn with_retrace(
        &mut self,
        stock: &ClearedColumns,
        domain: &TravelDomain,
        from: Point,
        to: Point,
        depth: f64,
        radius: f64,
    ) -> Search {
        let direct = self.search(stock, domain, from, to, depth, radius);
        if !matches!(direct, Search::Blocked(_)) {
            return direct;
        }
        if domain.legal(from, to) && stock.retraces_cut(from, to, depth) {
            return Search::Found(vec![to]);
        }
        // A prior exact line can release a boundary-touching endpoint into
        // the inflated raster without pretending its endpoint has margin.
        let departures = release_stations(stock, domain, from, to, depth);
        let arrivals = release_stations(stock, domain, to, from, depth);
        for first in &departures {
            for last in &arrivals {
                let [a, b] = [
                    first.last().copied().unwrap_or(from),
                    last.last().copied().unwrap_or(to),
                ];
                if let Search::Found(middle) = self.search(stock, domain, a, b, depth, radius) {
                    let mut route = first.clone();
                    route.extend(middle);
                    if !last.is_empty() {
                        route.extend(last.iter().rev().skip(1).copied());
                        route.push(to);
                    }
                    return Search::Found(route);
                }
            }
        }
        direct
    }

    pub(in crate::plan) fn search(
        &mut self,
        stock: &ClearedColumns,
        domain: &TravelDomain,
        from: Point,
        to: Point,
        depth: f64,
        radius: f64,
    ) -> Search {
        let clear = |a, b| stock.clear_link(a, b, depth) && domain.legal(a, b);
        if clear(from, to) {
            return Search::Found(vec![to]);
        }
        for at in [from, to] {
            if !clear(at, at) {
                return Search::Blocked(at);
            }
        }

        let budget = PER_ROUTE.min(PER_LEVEL.saturating_sub(self.expansions));
        if budget == 0 {
            return Search::Budget;
        }
        let pitch = radius / 4.0;
        let origin: Point = std::array::from_fn(|i| {
            stock.model.blank_min[i].min(from[i]).min(to[i]) - 2.0 * radius
        });
        let [width, height]: [usize; 2] = std::array::from_fn(|i| {
            let end = stock.model.blank_max[i].max(from[i]).max(to[i]) + 2.0 * radius;
            ((end - origin[i]) / pitch).ceil() as usize + 1
        });
        let goal = width.saturating_mul(height);
        if goal > 300_000 {
            return Search::Budget;
        }
        let start = goal + 1;
        let cell = |x: isize, y: isize| {
            (x >= 0 && x < width as isize && y >= 0 && y < height as isize)
                .then(|| y as usize * width + x as usize)
        };
        let point = |i| match i {
            i if i == start => from,
            i if i == goal => to,
            i => [
                origin[0] + (i % width) as f64 * pitch,
                origin[1] + (i / width) as f64 * pitch,
            ],
        };
        // Floor the lower bound and round up realized edges. Heap ties follow
        // the same lexicographic order on every run.
        let h = |a| (distance(a, to) * 1e6).floor() as u64;
        let cost = |a, b| (distance(a, b) * 1e6).ceil() as u64;
        let mut open = BinaryHeap::from([Reverse((h(from), 0, start))]);
        let mut best = vec![u64::MAX; goal + 2];
        let mut parent = vec![start; goal + 2];
        let mut stations = vec![None; goal];
        best[start] = 0;

        for _ in 0..budget {
            let Some(Reverse((_, g, i))) = open.pop() else {
                return Search::Disconnected;
            };
            if g != best[i] {
                continue;
            }
            self.expansions += 1;
            if i == goal {
                let mut route = vec![to];
                let mut i = parent[goal];
                while i != start {
                    route.push(point(i));
                    i = parent[i];
                }
                route.reverse();
                // Shortcutting smooths grid corners without introducing
                // extra exact-stop blocks for a sampled fillet.
                return Search::Found(shortcut(from, &route, clear));
            }
            let a = point(i);
            let [x, y] = if i == start {
                std::array::from_fn(|j| ((a[j] - origin[j]) / pitch).round() as isize)
            } else {
                [(i % width) as isize, (i / width) as isize]
            };
            let here = cell(x, y).filter(|_| i == start);
            let neighbors = [
                here,
                cell(x - 1, y - 1),
                cell(x, y - 1),
                cell(x + 1, y - 1),
                cell(x - 1, y),
                cell(x + 1, y),
                cell(x - 1, y + 1),
                cell(x, y + 1),
                cell(x + 1, y + 1),
                (distance(a, to) <= 3.0 * pitch).then_some(goal),
            ];
            for j in neighbors.into_iter().flatten() {
                let b = point(j);
                if j != goal && !*stations[j].get_or_insert_with(|| clear(b, b)) {
                    continue;
                }
                let prior = parent[i];
                let p = point(prior);
                let straight = best[prior] + cost(p, b);
                let (next, prev) = if prior != i && straight < best[j] && clear(p, b) {
                    (straight, prior)
                } else {
                    let next = g + cost(a, b);
                    if next >= best[j] || !clear(a, b) {
                        continue;
                    }
                    (next, i)
                };
                best[j] = next;
                parent[j] = prev;
                open.push(Reverse((next + h(b), next, j)));
            }
        }
        Search::Budget
    }
}

fn release_stations(
    stock: &ClearedColumns,
    domain: &TravelDomain,
    start: Point,
    toward: Point,
    depth: f64,
) -> Vec<Vec<Point>> {
    if stock.clear_link(start, start, depth) {
        return vec![Vec::new()];
    }
    let mut solutions = Vec::new();
    let mut visited = vec![start];
    let mut frontier = vec![(start, Vec::new())];
    for _ in 0..16 {
        if frontier.is_empty() {
            break;
        }
        let mut next = Vec::new();
        for (a, path) in frontier {
            for b in stock.adjacent_cut_stations(a, depth) {
                if visited.contains(&b) || !domain.legal(a, b) {
                    continue;
                }
                visited.push(b);
                let mut path = path.clone();
                path.push(b);
                if stock.clear_link(b, b, depth) {
                    solutions.push(path);
                } else {
                    next.push((b, path));
                }
            }
        }
        next.sort_by(|(a, _), (b, _)| distance(*a, toward).total_cmp(&distance(*b, toward)));
        next.truncate(4);
        frontier = next;
    }
    solutions.sort_by(|a, b| {
        distance(*a.last().unwrap(), toward).total_cmp(&distance(*b.last().unwrap(), toward))
    });
    solutions.truncate(2);
    solutions
}

fn shortcut(
    mut from: Point,
    mut route: &[Point],
    clear: impl Fn(Point, Point) -> bool,
) -> Vec<Point> {
    let mut result = Vec::new();
    while !route.is_empty() {
        let i = (1..route.len())
            .rev()
            .find(|&i| clear(from, route[i]))
            .unwrap_or(0);
        from = route[i];
        result.push(from);
        route = &route[i + 1..];
    }
    result
}

/// A precise witness on a blocked straight attempt. A failed prefix is
/// monotone because it includes every point swept by shorter prefixes.
pub(in crate::plan) fn blocked_at(
    from: Point,
    to: Point,
    clear: impl Fn(Point, Point) -> bool,
) -> Point {
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for _ in 0..14 {
        let mid = lo.midpoint(hi);
        if clear(from, lerp(from, to, mid)) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lerp(from, to, hi)
}
