//! Divide a sampled surface among chosen fixed orientations.
//!
//! The greedy cover picks orientations. This stage decides which one each
//! sample belongs to. A sample may only take an orientation that holds a
//! certificate for it, so the labelling cannot invent access. Among the
//! certified choices it prefers the orientation best aligned with the
//! surface normal and, through a neighbour term, the one its neighbours
//! use, which keeps each orientation's share of the surface in few pieces.

use std::collections::BTreeMap;

use chipwise_geom::{Point3, Unit3};

/// Largest number of neighbours linked to a sample.
const MAX_NEIGHBOURS: usize = 8;
/// Neighbour search radius in sample spacings.
const NEIGHBOUR_REACH: f64 = 2.0;
/// Neighbours whose normals differ by more than 60° are not linked.
const MIN_NORMAL_COSINE: f64 = 0.5;
const MAX_SWEEPS: usize = 32;
/// Link weight of a site surrounded by disagreeing neighbours, in site areas.
const TYPICAL_LINKS: f64 = 4.0;

/// A surface sample to label.
pub(super) struct Site {
    pub point: Point3,
    pub normal: Unit3,
    pub area: f64,
    /// Certified labels with their misalignment cost in `[0, 1]`, ascending by label.
    pub choices: Vec<(usize, f64)>,
}

/// Weighted links between nearby samples on the same side of the part.
pub(super) fn neighbours(sites: &[Site], spacing: f64) -> Vec<Vec<(usize, f64)>> {
    let reach = NEIGHBOUR_REACH * spacing;
    let cell = |p: Point3| (p / reach).floor().to_array().map(|x| x as i64);
    let mut grid = BTreeMap::<[i64; 3], Vec<usize>>::new();
    for (index, site) in sites.iter().enumerate() {
        grid.entry(cell(site.point)).or_default().push(index);
    }
    sites
        .iter()
        .enumerate()
        .map(|(index, site)| {
            let [x, y, z] = cell(site.point);
            let mut near = Vec::new();
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let Some(bucket) = grid.get(&[x + dx, y + dy, z + dz]) else {
                            continue;
                        };
                        for &other in bucket {
                            let distance = sites[other].point.distance(site.point);
                            let cosine = sites[other].normal.get().dot(site.normal.get());
                            if other != index && distance <= reach && cosine >= MIN_NORMAL_COSINE {
                                near.push((distance, other, cosine));
                            }
                        }
                    }
                }
            }
            near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            near.truncate(MAX_NEIGHBOURS);
            near.into_iter()
                .map(|(_, other, cosine)| (other, cosine))
                .collect()
        })
        .collect()
}

/// Label every site that has a choice. Deterministic for a given input order.
///
/// Each site starts on its best-aligned certified label. Sweeps then move a
/// site to another certified label when that lowers its misalignment cost
/// plus `contiguity` times the weight of the links to neighbours that
/// disagree. Links are symmetric, so every move lowers one total over all
/// sites and the sweeps terminate; a cap bounds the work regardless.
pub(super) fn label(
    sites: &[Site],
    links: &[Vec<(usize, f64)>],
    contiguity: f64,
) -> Vec<Option<usize>> {
    let mut labels: Vec<Option<usize>> = sites
        .iter()
        .map(|site| {
            site.choices
                .iter()
                .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
                .map(|&(label, _)| label)
        })
        .collect();
    // A move then changes the total by exactly the amount the moving site sees.
    let mut symmetric: Vec<BTreeMap<usize, f64>> = vec![BTreeMap::new(); sites.len()];
    for (site, near) in links.iter().enumerate() {
        for &(other, weight) in near {
            let shared = weight * sites[site].area.min(sites[other].area);
            for (a, b) in [(site, other), (other, site)] {
                let entry = symmetric[a].entry(b).or_insert(0.0);
                *entry = entry.max(shared);
            }
        }
    }
    for _ in 0..MAX_SWEEPS {
        let mut changed = false;
        for (index, site) in sites.iter().enumerate() {
            let Some(current) = labels[index] else {
                continue;
            };
            let cost = |label: usize, unary: f64| {
                let disagreeing: f64 = symmetric[index]
                    .iter()
                    .filter(|&(&other, _)| labels[other].is_some_and(|theirs| theirs != label))
                    .map(|(_, &weight)| weight)
                    .sum();
                site.area * unary + contiguity * disagreeing / TYPICAL_LINKS
            };
            let mut best = (current, f64::INFINITY);
            for &(label, unary) in &site.choices {
                let value = cost(label, unary);
                // Stay put on ties so equal alternatives cannot cycle.
                let better = value < best.1 - 1e-12 * site.area.max(1.0)
                    || (label == current && value <= best.1 + 1e-12 * site.area.max(1.0));
                if better {
                    best = (label, value);
                }
            }
            if best.0 != current {
                labels[index] = Some(best.0);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    labels
}

/// Weighted share of linked neighbour pairs that carry different labels.
pub(super) fn boundary_fraction(links: &[Vec<(usize, f64)>], labels: &[Option<usize>]) -> f64 {
    let (mut cut, mut total) = (0.0, 0.0);
    for (site, near) in links.iter().enumerate() {
        for &(other, weight) in near {
            if let (Some(a), Some(b)) = (labels[site], labels[other]) {
                total += weight;
                if a != b {
                    cut += weight;
                }
            }
        }
    }
    if total > 0.0 { cut / total } else { 0.0 }
}

/// The visiting order of `count` stops with the least total travel, given
/// the travel from the start to each stop and between each ordered pair.
/// Exact for the small counts an index plan has.
pub(super) fn shortest_order(from_start: &[f64], between: &[Vec<f64>]) -> Vec<usize> {
    let count = from_start.len();
    if count == 0 {
        return Vec::new();
    }
    if count > 12 {
        // Beyond exact reach, visit the nearest remaining stop each time.
        let mut order: Vec<usize> = Vec::with_capacity(count);
        let mut left: Vec<usize> = (0..count).collect();
        while !left.is_empty() {
            let travel = |stop: usize| match order.last() {
                Some(&previous) => between[previous][stop],
                None => from_start[stop],
            };
            let at = (0..left.len())
                .min_by(|&a, &b| travel(left[a]).total_cmp(&travel(left[b])))
                .unwrap_or(0);
            order.push(left.remove(at));
        }
        return order;
    }
    // Held-Karp over subsets for an open path.
    let sets = 1usize << count;
    let mut best = vec![vec![f64::INFINITY; count]; sets];
    let mut parent = vec![vec![usize::MAX; count]; sets];
    for stop in 0..count {
        best[1 << stop][stop] = from_start[stop];
    }
    for set in 1..sets {
        for last in 0..count {
            let here = best[set][last];
            if set & (1 << last) == 0 || !here.is_finite() {
                continue;
            }
            for next in 0..count {
                if set & (1 << next) != 0 {
                    continue;
                }
                let value = here + between[last][next];
                let slot = set | (1 << next);
                if value < best[slot][next] {
                    best[slot][next] = value;
                    parent[slot][next] = last;
                }
            }
        }
    }
    let full = sets - 1;
    let mut last = (0..count)
        .min_by(|&a, &b| best[full][a].total_cmp(&best[full][b]))
        .unwrap_or(0);
    let mut order = vec![last];
    let mut set = full;
    while parent[set][last] != usize::MAX {
        let previous = parent[set][last];
        set &= !(1 << last);
        last = previous;
        order.push(last);
    }
    order.reverse();
    order
}

#[cfg(test)]
mod tests {
    use chipwise_geom::Vec3;

    use super::*;

    fn strip(costs: impl Fn(usize) -> Vec<(usize, f64)>, count: usize) -> Vec<Site> {
        (0..count)
            .map(|i| Site {
                point: Vec3::new(i as f64, 0.0, 0.0),
                normal: Unit3::Z,
                area: 1.0,
                choices: costs(i),
            })
            .collect()
    }

    fn pieces(labels: &[Option<usize>]) -> usize {
        1 + labels.windows(2).filter(|pair| pair[0] != pair[1]).count()
    }

    #[test]
    fn noisy_preferences_settle_into_one_boundary() {
        // Label 0 is better on the left and label 1 on the right, with
        // noise that flips the local preference at several sites.
        let sites = strip(
            |i| {
                let trend = (i as f64 - 19.5) / 40.0;
                let noise = if i % 3 == 0 { 0.12 } else { -0.05 };
                vec![(0, 0.5 + trend + noise), (1, 0.5 - trend - noise)]
            },
            40,
        );
        let links = neighbours(&sites, 1.0);
        let independent = label(&sites, &links, 0.0);
        let smooth = label(&sites, &links, 0.6);
        assert!(pieces(&independent) > 3, "{independent:?}");
        assert_eq!(pieces(&smooth), 2, "{smooth:?}");
        assert_eq!(smooth[0], Some(0));
        assert_eq!(smooth[39], Some(1));
        assert!(boundary_fraction(&links, &smooth) < boundary_fraction(&links, &independent));
    }

    #[test]
    fn a_site_never_takes_a_label_without_a_certificate() {
        // The middle sites can only use label 0, whatever their neighbours prefer.
        let sites = strip(
            |i| {
                if (4..6).contains(&i) {
                    vec![(0, 0.9)]
                } else {
                    vec![(0, 0.9), (1, 0.1)]
                }
            },
            10,
        );
        let links = neighbours(&sites, 1.0);
        let labels = label(&sites, &links, 5.0);
        assert_eq!(labels[4], Some(0));
        assert_eq!(labels[5], Some(0));
        let none = strip(|_| Vec::new(), 3);
        assert_eq!(label(&none, &neighbours(&none, 1.0), 1.0), vec![None; 3]);
    }

    #[test]
    fn visiting_order_is_the_shortest_open_path() {
        // Stops on a line at 90, 10, 50 and 30 from a start at 0.
        let at = [90.0_f64, 10.0, 50.0, 30.0];
        let from_start: Vec<_> = at.to_vec();
        let between: Vec<Vec<_>> = at
            .iter()
            .map(|a| at.iter().map(|b| (a - b).abs()).collect())
            .collect();
        assert_eq!(shortest_order(&from_start, &between), vec![1, 3, 2, 0]);
        assert!(shortest_order(&[], &[]).is_empty());
    }
}
