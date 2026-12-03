//! Order each region once. The edge cost estimates the inter-region motion;
//! the path does not pay for a return to the initial station.

use crate::{
    eval::path_seconds,
    section::{MoveKind, PathPoint, Point},
};

use super::{Planner, Stage, Work, geometry::distance, link::legacy_links};

const EXACT_REGIONS: usize = 12;
const ORDER_CHECKS: usize = 200_000;

pub(super) struct RegionPose {
    pub(super) entry: PathPoint,
    pub(super) exit: Point,
}

impl Planner<'_> {
    pub(super) fn region_order(&self, regions: &[RegionPose]) -> Vec<usize> {
        let _timer = self.profile.measure(Stage::Order);
        let n = regions.len();
        if n < 2 || legacy_links() {
            return (0..n).collect();
        }
        let start = self.path.last().copied();
        let exact = n <= EXACT_REGIONS;
        let motion_cost = |from: Option<usize>, to: usize| {
            self.profile.count(Work::OrderEdges);
            let to = regions[to].entry;
            let from = from
                .map(|i| path_point(regions[i].exit, self.level.depth, MoveKind::Cut))
                .or(start)
                .unwrap_or_else(|| path_point(to.xy(), self.safe_z, MoveKind::Rapid));
            let via_safe = path_seconds(&[
                from,
                path_point(from.xy(), self.safe_z, MoveKind::Retract),
                path_point(to.xy(), self.safe_z, MoveKind::Rapid),
                to,
            ]);
            if exact
                && (from.z_chart_depth - self.level.depth).abs() <= super::EPS
                && (to.z_chart_depth - self.level.depth).abs() <= super::EPS
                && self.pocket_link_clear(from.xy(), to.xy())
            {
                via_safe.min(path_seconds(&[
                    from,
                    path_point(to.xy(), self.level.depth, MoveKind::Rapid),
                ]))
            } else {
                via_safe
            }
        };
        if exact {
            exact_order(n, motion_cost)
        } else {
            greedy_two_opt(n, motion_cost)
        }
    }

    pub(super) fn stock_region_order(&self) -> Vec<usize> {
        let _timer = self.profile.measure(Stage::Order);
        let mut centres = vec![([0.0, 0.0], 0); self.components];
        for (i, &id) in self.labels.iter().enumerate() {
            if id < centres.len() && self.field.remaining[i] {
                let (sum, count) = &mut centres[id];
                let p = self.field.index_point(i);
                sum[0] += p[0];
                sum[1] += p[1];
                *count += 1;
            }
        }
        let centroids: Vec<_> = centres
            .into_iter()
            .map(|(p, count)| p.map(|v| v / count.max(1) as f64))
            .collect();
        let mut stations = vec![None; self.components];
        for (i, &id) in self.labels.iter().enumerate() {
            if id < stations.len() && self.field.remaining[i] {
                let p = self.field.index_point(i);
                let d = distance(p, centroids[id]);
                if stations[id].is_none_or(|(_, best)| d < best) {
                    stations[id] = Some((p, d));
                }
            }
        }
        let (ids, poses): (Vec<_>, Vec<_>) = stations
            .into_iter()
            .enumerate()
            .filter_map(|(id, station)| {
                let p = station?.0;
                Some((
                    id,
                    RegionPose {
                        entry: path_point(p, self.level.depth, MoveKind::Plunge),
                        exit: p,
                    },
                ))
            })
            .unzip();
        self.region_order(&poses)
            .into_iter()
            .map(|i| ids[i])
            .collect()
    }
}

fn path_point([x, y]: Point, z_chart_depth: f64, kind: MoveKind) -> PathPoint {
    PathPoint {
        x,
        y,
        z_chart_depth,
        kind,
    }
}

fn exact_order(n: usize, cost: impl Fn(Option<usize>, usize) -> f64) -> Vec<usize> {
    let all = (1 << n) - 1;
    let mut states = vec![(f64::INFINITY, usize::MAX); (all + 1) * n];
    let edges: Vec<_> = (0..n)
        .flat_map(|from| (0..n).map(move |to| (from, to)))
        .map(|(from, to)| cost(Some(from), to))
        .collect();
    for i in 0..n {
        states[(1 << i) * n + i] = (cost(None, i), usize::MAX);
    }
    for visited in 1..=all {
        for last in 0..n {
            let prior_cost = states[visited * n + last].0;
            if !prior_cost.is_finite() {
                continue;
            }
            for next in 0..n {
                if (visited & (1 << next)) != 0 {
                    continue;
                }
                let with_next = visited | (1 << next);
                let candidate = (prior_cost + edges[last * n + next], last);
                let incumbent = &mut states[with_next * n + next];
                if candidate < *incumbent {
                    *incumbent = candidate;
                }
            }
        }
    }
    let mut last = (0..n)
        .min_by(|&a, &b| states[all * n + a].0.total_cmp(&states[all * n + b].0))
        .unwrap();
    let mut visited = all;
    let mut order = Vec::with_capacity(n);
    while visited != 0 {
        order.push(last);
        let prior = states[visited * n + last].1;
        visited ^= 1 << last;
        last = prior;
    }
    order.reverse();
    order
}

fn greedy_two_opt(n: usize, cost: impl Fn(Option<usize>, usize) -> f64) -> Vec<usize> {
    let mut pending = (0..n).collect::<Vec<_>>();
    let mut order = Vec::with_capacity(n);
    let mut checks = 0;
    while !pending.is_empty() && checks + pending.len() <= ORDER_CHECKS / 2 {
        let from = order.last().copied();
        let (next, _, _) = pending
            .iter()
            .enumerate()
            .map(|(index, &id)| (index, id, cost(from, id)))
            .min_by(|a, b| a.2.total_cmp(&b.2).then(a.1.cmp(&b.1)))
            .unwrap();
        checks += pending.len();
        order.push(pending.swap_remove(next));
    }
    pending.sort_unstable();
    order.extend(pending);
    for _ in 0..8 {
        if checks + n > ORDER_CHECKS {
            break;
        }
        // Each reversed interior edge changes direction. Prefix the
        // differences so every directed 2-opt candidate is scored in O(1).
        let mut reversed = vec![0.0; n];
        for (i, pair) in order.windows(2).enumerate() {
            let [a, b] = [pair[0], pair[1]];
            reversed[i + 1] = reversed[i] + cost(Some(b), a) - cost(Some(a), b);
        }
        checks += n;
        let mut best = (0.0, 0, 0);
        'pairs: for i in 0..n - 1 {
            let prior = i.checked_sub(1).map(|p| order[p]);
            for j in i + 1..n {
                if checks == ORDER_CHECKS {
                    break 'pairs;
                }
                checks += 1;
                let mut delta =
                    reversed[j] - reversed[i] + cost(prior, order[j]) - cost(prior, order[i]);
                if let Some(&next) = order.get(j + 1) {
                    delta += cost(Some(order[i]), next) - cost(Some(order[j]), next);
                }
                if delta < best.0 - 1e-9 {
                    best = (delta, i, j);
                }
            }
        }
        if best.0 == 0.0 {
            break;
        }
        order[best.1..=best.2].reverse();
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_route_avoids_a_cheaper_first_stop_when_the_directed_tour_costs_more() {
        let entry = [1.0, 2.0, 4.0];
        let transitions = [[0.0, 3.0, 4.0], [2.0, 0.0, 1.0], [1.0, 10.0, 0.0]];
        let cost = |from: Option<usize>, to: usize| from.map_or(entry[to], |i| transitions[i][to]);
        assert_eq!(exact_order(3, cost), [1, 2, 0]);
        assert_eq!(greedy_two_opt(3, cost), [0, 1, 2]);
    }
}
