//! Order the regions or contours offered together by the front planner.
//! Keep rung and pass direction fixed, and leave the tour open at its exit.

use std::{cell::RefCell, collections::BTreeMap, sync::OnceLock};

use crate::{
    clearance::PostedModel,
    eval::{path_seconds, posted_block_seconds, posted_model, posted_rapid_seconds},
    section::{MoveKind, PathPoint, Point},
};

use super::{Planner, Stage, Work, geometry::distance, link::legacy_links};

pub(super) mod family;

const EXACT_REGIONS: usize = 12;
const ORDER_CHECKS: usize = 200_000;
const HISTORY_CHORDS: usize = 32;
const HISTORY_STRIDE: usize = 4;

fn run14b_order() -> bool {
    static COMPARE: OnceLock<bool> = OnceLock::new();
    *COMPARE.get_or_init(|| std::env::var_os("S5_RUN14B_ORDER").is_some_and(|v| v == "1"))
}

pub(super) struct RegionPose {
    pub(super) entry: PathPoint,
    pub(super) exit: Point,
}

/// Give equal-cost tour jobs ranks based on their directed geometry and the
/// neighboring motion. A symmetric set can still have equivalent ranks.
fn geometric_job_order(
    poses: &[(Point, Point)],
    entry: Option<Point>,
    exit: Option<Point>,
    radius: f64,
) -> Vec<usize> {
    let centroid = |points: &[Point]| {
        let Some(&origin) = points.first() else {
            return [0.0, 0.0];
        };
        let mut sum = [0.0, 0.0];
        for p in points {
            for axis in 0..2 {
                sum[axis] += p[axis] - origin[axis];
            }
        }
        std::array::from_fn(|axis| origin[axis] + sum[axis] / points.len() as f64)
    };
    let anchor = entry.unwrap_or_else(|| centroid(&poses.iter().map(|p| p.0).collect::<Vec<_>>()));
    let goal = exit.unwrap_or(anchor);
    let measure = |a, b| (distance(a, b) * (1_000_000.0 / radius)).round() as u64;
    let key = |index: usize| {
        let (start, end) = poses[index];
        [
            measure(start, anchor),
            measure(end, goal),
            measure(start, goal),
            measure(end, anchor),
            measure(start, end),
        ]
    };
    let mut ids: Vec<_> = (0..poses.len()).collect();
    ids.sort_by_cached_key(|&i| key(i));
    for ties in ids.chunk_by_mut(|&a, &b| key(a) == key(b)) {
        if ties.len() <= 1 {
            continue;
        }
        ties.sort_by_cached_key(|&i| {
            let (start, end) = poses[i];
            let mut relative: Vec<_> = poses
                .iter()
                .map(|&(a, b)| {
                    [
                        measure(start, a),
                        measure(end, b),
                        measure(start, b),
                        measure(end, a),
                    ]
                })
                .collect();
            relative.sort_unstable();
            relative
        });
    }
    ids
}

fn cost_units(seconds: f64) -> f64 {
    // Rounded integer microseconds keep equal totals equal even when their
    // terms are added in a different order.
    (seconds * 1_000_000.0).round()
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
        let model = posted_model().filter(|_| !run14b_order());
        let history: Vec<_> = self
            .path
            .iter()
            .rev()
            .take(HISTORY_CHORDS)
            .take_while(|p| on_depth(**p, self.level.depth))
            .step_by(HISTORY_STRIDE)
            .copied()
            .filter(|p| model.is_some() && self.pocket_link_clear(p.xy(), p.xy()))
            .collect();
        let cache = RefCell::new(BTreeMap::new());
        let motion_cost = |from: Option<usize>, to: usize| {
            if let Some(&seconds) = cache.borrow().get(&(from, to)) {
                return seconds;
            }
            self.profile.count(Work::OrderEdges);
            let key = (from, to);
            let entry = regions[to].entry;
            let exit = from
                .map(|i| path_point(regions[i].exit, self.level.depth, MoveKind::Cut))
                .or(start)
                .unwrap_or_else(|| path_point(entry.xy(), self.safe_z, MoveKind::Rapid));
            let seconds = if let Some(model) = model {
                self.posted_order_edge(exit, entry, model, &history)
            } else {
                self.run14b_order_edge(exit, entry, exact)
            };
            cache.borrow_mut().insert(key, seconds);
            seconds
        };
        let input: Vec<_> = (0..n).collect();
        let poses: Vec<_> = regions.iter().map(|r| (r.entry.xy(), r.exit)).collect();
        let ids = geometric_job_order(&poses, start.map(PathPoint::xy), None, self.radius);
        let ranked_cost = |from: Option<usize>, to| motion_cost(from.map(|i| ids[i]), ids[to]);
        let before = tour_seconds(&input, motion_cost);
        let ranked = if exact {
            exact_order(n, ranked_cost)
        } else {
            greedy_two_opt(n, ranked_cost)
        };
        let ordered: Vec<_> = ranked.into_iter().map(|i| ids[i]).collect();
        let after = tour_seconds(&ordered, motion_cost);
        if model.is_some() && cost_units(after) > cost_units(before) {
            self.profile.record_order(exact, false, before, before);
            input
        } else {
            self.profile
                .record_order(exact, input != ordered, before, after);
            ordered
        }
    }

    fn posted_order_edge(
        &self,
        from: PathPoint,
        to: PathPoint,
        model: PostedModel,
        history: &[PathPoint],
    ) -> f64 {
        // These are prices for an ordering decision. At this point the
        // predecessor region has not cut yet. Only the live prefix can
        // supply a stay-down proposal. The final link pass recertifies
        // each actual arrival against the operation's complete stock history.
        let transit = (model.blank_max[2] + 0.001)
            .max(from.z_chart_depth)
            .max(to.z_chart_depth);
        let above_from = path_point(from.xy(), transit, MoveKind::Retract);
        let above_to = path_point(to.xy(), transit, MoveKind::Rapid);
        let lifted = posted_rapid_seconds(from, above_from)
            + posted_rapid_seconds(above_from, above_to)
            + posted_rapid_seconds(above_to, to);
        if !on_depth(from, self.level.depth) || !on_depth(to, self.level.depth) {
            return lifted;
        }
        if from.xy() == to.xy() {
            return 0.0;
        }
        let to = path_point(to.xy(), self.level.depth, MoveKind::Link);
        if self.pocket_link_clear(from.xy(), to.xy()) {
            return lifted.min(posted_block_seconds(from, to, model));
        }
        let mut best = lifted;
        for p in history {
            let via = path_point(p.xy(), self.level.depth, MoveKind::Link);
            let seconds =
                posted_block_seconds(from, via, model) + posted_block_seconds(via, to, model);
            if seconds < best
                && self.pocket_link_clear(from.xy(), via.xy())
                && self.pocket_link_clear(via.xy(), to.xy())
            {
                best = seconds;
            }
        }
        best
    }

    fn run14b_order_edge(&self, from: PathPoint, to: PathPoint, exact: bool) -> f64 {
        let via_safe = path_seconds(&[
            from,
            path_point(from.xy(), self.safe_z, MoveKind::Retract),
            path_point(to.xy(), self.safe_z, MoveKind::Rapid),
            to,
        ]);
        if exact
            && on_depth(from, self.level.depth)
            && on_depth(to, self.level.depth)
            && self.pocket_link_clear(from.xy(), to.xy())
        {
            via_safe.min(path_seconds(&[
                from,
                path_point(to.xy(), self.level.depth, MoveKind::Rapid),
            ]))
        } else {
            via_safe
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

fn on_depth(point: PathPoint, depth: f64) -> bool {
    (point.z_chart_depth - depth).abs() <= super::EPS
}

fn tour_seconds(order: &[usize], cost: impl Fn(Option<usize>, usize) -> f64) -> f64 {
    let mut previous = None;
    order.iter().fold(0.0, |seconds, &next| {
        let edge = cost(previous, next);
        previous = Some(next);
        seconds + edge
    })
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
    if n < 2 {
        return (0..n).collect();
    }
    let edge_cost = |from, to| cost_units(cost(from, to));
    let all = (1 << n) - 1;
    // Every rank fits in four bits with at most EXACT_REGIONS jobs. A
    // prefix compares in travel order, starting at the entry.
    let mut states = vec![(f64::INFINITY, u64::MAX, usize::MAX); (all + 1) * n];
    let edges: Vec<_> = (0..n)
        .flat_map(|from| (0..n).map(move |to| (from, to)))
        .map(|(from, to)| edge_cost(Some(from), to))
        .collect();
    for i in 0..n {
        states[(1 << i) * n + i] = (edge_cost(None, i), i as u64, usize::MAX);
    }
    for visited in 1..=all {
        for last in 0..n {
            let (prior_cost, prefix, _) = states[visited * n + last];
            if !prior_cost.is_finite() {
                continue;
            }
            for next in 0..n {
                if (visited & (1 << next)) != 0 {
                    continue;
                }
                let with_next = visited | (1 << next);
                let candidate = (
                    prior_cost + edges[last * n + next],
                    (prefix << 4) | next as u64,
                    last,
                );
                let incumbent = &mut states[with_next * n + next];
                if candidate < *incumbent {
                    *incumbent = candidate;
                }
            }
        }
    }
    let mut last = (0..n)
        .min_by(|&a, &b| {
            let a = states[all * n + a];
            let b = states[all * n + b];
            a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1))
        })
        .unwrap();
    if !states[all * n + last].0.is_finite() {
        return (0..n).collect();
    }
    let mut visited = all;
    let mut order = Vec::with_capacity(n);
    while visited != 0 {
        order.push(last);
        let prior = states[visited * n + last].2;
        visited ^= 1 << last;
        last = prior;
    }
    order.reverse();
    order
}

fn greedy_two_opt(n: usize, cost: impl Fn(Option<usize>, usize) -> f64) -> Vec<usize> {
    if n < 2 {
        return (0..n).collect();
    }
    let edge_cost = |from, to| cost_units(cost(from, to));
    let mut pending = (0..n).collect::<Vec<_>>();
    let mut order = Vec::with_capacity(n);
    let mut checks = 0;
    while !pending.is_empty() && checks + pending.len() <= ORDER_CHECKS / 2 {
        let from = order.last().copied();
        let (next, _, _) = pending
            .iter()
            .enumerate()
            .map(|(index, &id)| (index, id, edge_cost(from, id)))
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
            reversed[i + 1] = reversed[i] + edge_cost(Some(b), a) - edge_cost(Some(a), b);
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
                let mut delta = reversed[j] - reversed[i] + edge_cost(prior, order[j])
                    - edge_cost(prior, order[i]);
                if let Some(&next) = order.get(j + 1) {
                    delta += edge_cost(Some(order[i]), next) - edge_cost(Some(order[j]), next);
                }
                if delta < best.0 {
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

    #[test]
    fn equal_cost_jobs_keep_geometric_ranks_under_reflection_and_permutation() {
        let poses = [
            ([1.0, 0.0], [2.0, 1.0]),
            ([0.0, 1.0], [1.0, 2.0]),
            ([3.0, 2.0], [4.0, 2.0]),
        ];
        let order = geometric_job_order(&poses, Some([0.0, 0.0]), None, 1.0);
        let ids = [1, 2, 0];
        let reflect = |[x, y]: Point| [4.0 - x, y + 1.0];
        let reflected = ids.map(|i| (reflect(poses[i].0), reflect(poses[i].1)));
        let other = geometric_job_order(&reflected, Some(reflect([0.0, 0.0])), None, 1.0);
        assert_eq!(order, other.into_iter().map(|i| ids[i]).collect::<Vec<_>>());
        assert_eq!(exact_order(3, |_, _| 1.0), [0, 1, 2]);
    }
}
