//! Stay-down routes through free space on the coarse grid.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use crate::field::P;

/// Pull a checked fine route taut again after smoothing. A coarse grid
/// staircase can survive every simplification tolerance even in open air.
/// Look ahead geometrically to avoid scanning the full suffix at every
/// bend. Visibility can come and go, so the search needn't find the very
/// last visible point. Only a tested chord can replace original edges.
pub(super) fn shortcut(mut path: Vec<P>, clear: impl Fn(P, P) -> bool) -> Vec<P> {
    if path.len() < 3 {
        return path;
    }
    let last = path.len() - 1;
    let (mut anchor, mut kept) = (0, 1);
    while anchor < last {
        let mut best = anchor + 1;
        while best < last {
            let mut trial = (best + (best - anchor)).min(last);
            if clear(path[anchor], path[trial]) {
                best = trial;
                continue;
            }
            while best + 1 < trial {
                let mid = best.midpoint(trial);
                if clear(path[anchor], path[mid]) {
                    best = mid;
                } else {
                    trial = mid;
                }
            }
            break;
        }
        path[kept] = path[best];
        kept += 1;
        anchor = best;
    }
    path.truncate(kept);
    path
}

struct Open(f32, u32);

impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
impl Eq for Open {}
impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        other.0.total_cmp(&self.0)
    }
}

/// The free node nearest `p`, searched within `reach` cells.
fn snap(
    w: usize,
    h: usize,
    p: P,
    reach: i64,
    free: &impl Fn(usize, usize) -> bool,
) -> Option<usize> {
    let (ci, cj) = ((p[0] - 0.5).round() as i64, (p[1] - 0.5).round() as i64);
    let mut best: Option<(f64, usize)> = None;
    for j in cj - reach..=cj + reach {
        for i in ci - reach..=ci + reach {
            if i < 0 || j < 0 || i >= w as i64 || j >= h as i64 || !free(i as usize, j as usize) {
                continue;
            }
            let d = chipwise_trig::hypot(i as f64 + 0.5 - p[0], j as f64 + 0.5 - p[1]);
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, j as usize * w + i as usize));
            }
        }
    }
    best.map(|b| b.1)
}

fn sight(w: usize, a: P, b: P, free: &impl Fn(usize, usize) -> bool) -> bool {
    let steps = (chipwise_trig::hypot(a[0] - b[0], a[1] - b[1]) * 2.0)
        .ceil()
        .max(1.0) as usize;
    (0..=steps).all(|s| {
        let t = s as f64 / steps as f64;
        let x = a[0] + t * (b[0] - a[0]) - 0.5;
        let y = a[1] + t * (b[1] - a[1]) - 0.5;
        // Every node round the sample must be free.
        let (i, j) = (x.floor() as usize, y.floor() as usize);
        let _ = w;
        free(i, j) && free(i + 1, j) && free(i, j + 1) && free(i + 1, j + 1)
    })
}

/// Search arrays kept between routes; a generation stamp stands in for
/// clearing them.
#[derive(Default)]
pub struct Scratch {
    cost: Vec<f32>,
    parent: Vec<u32>,
    stamp: Vec<u32>,
    generation: u32,
}

/// A taut route from `from` to `to` (coarse cells) through free nodes, or
/// `None` when free space does not connect them.
pub fn route(
    scratch: &mut Scratch,
    w: usize,
    h: usize,
    from: P,
    to: P,
    free: impl Fn(usize, usize) -> bool,
) -> Option<Vec<P>> {
    let start = snap(w, h, from, 24, &free)?;
    let goal = snap(w, h, to, 24, &free)?;
    let centre = |n: usize| [(n % w) as f64 + 0.5, (n / w) as f64 + 0.5];
    let target = centre(goal);
    if scratch.cost.len() != w * h {
        scratch.cost = vec![f32::INFINITY; w * h];
        scratch.parent = vec![u32::MAX; w * h];
        scratch.stamp = vec![0; w * h];
        scratch.generation = 0;
    }
    scratch.generation += 1;
    let generation = scratch.generation;
    let Scratch {
        cost,
        parent,
        stamp,
        ..
    } = scratch;
    let mut open = BinaryHeap::new();
    let estimate = |n: usize| {
        let p = centre(n);
        chipwise_trig::hypot(p[0] - target[0], p[1] - target[1]) as f32
    };
    cost[start] = 0.0;
    stamp[start] = generation;
    open.push(Open(estimate(start), start as u32));
    let mut found = false;
    while let Some(Open(_, n)) = open.pop() {
        let n = n as usize;
        if n == goal {
            found = true;
            break;
        }
        let (i, j) = ((n % w) as i64, (n / w) as i64);
        for (di, dj) in [
            (-1, 0),
            (1, 0),
            (0, -1),
            (0, 1),
            (-1, -1),
            (1, -1),
            (-1, 1),
            (1, 1),
        ] {
            let (x, y) = (i + di, j + dj);
            if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 || !free(x as usize, y as usize) {
                continue;
            }
            let m = y as usize * w + x as usize;
            let step = if di != 0 && dj != 0 {
                std::f32::consts::SQRT_2
            } else {
                1.0
            };
            let next = cost[n] + step;
            if stamp[m] != generation || next < cost[m] {
                stamp[m] = generation;
                cost[m] = next;
                parent[m] = n as u32;
                open.push(Open(next + estimate(m), m as u32));
            }
        }
    }
    if !found {
        return None;
    }
    let mut nodes = vec![goal];
    while *nodes.last().expect("a node") != start {
        nodes.push(parent[*nodes.last().expect("a node")] as usize);
    }
    nodes.reverse();
    // Pull taut: keep a node only when the straight line past it is blocked.
    let mut taut = vec![centre(nodes[0])];
    let mut anchor = 0;
    let mut k = 1;
    while k < nodes.len() {
        if k + 1 < nodes.len() && sight(w, centre(nodes[anchor]), centre(nodes[k + 1]), &free) {
            k += 1;
            continue;
        }
        taut.push(centre(nodes[k]));
        anchor = k;
        k += 1;
    }
    Some(taut)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_chords_replace_stairs_but_never_bridge_an_island() {
        let stairs: Vec<_> = (0..=32).map(|i| [f64::from(i), f64::from(i % 2)]).collect();
        assert_eq!(
            shortcut(stairs.clone(), |_, _| true),
            [stairs[0], stairs[32]]
        );
        assert_eq!(shortcut(stairs.clone(), |_, _| false), stairs);
        // A square island occupies the middle of the diagonal. Endpoints
        // alone are insufficient to decide whether a chord misses it.
        let detour: Vec<_> = (0..=8)
            .map(|y| [0., f64::from(y)])
            .chain((1..=8).map(|x| [f64::from(x), 8.]))
            .collect();
        let clear = |a: P, b: P| a[1] >= 7. || b[0] <= 1.;
        let path = shortcut(detour.clone(), clear);
        assert_eq!(path.first(), detour.first());
        assert_eq!(path.last(), detour.last());
        assert!(path.len() >= 3 && path.len() < detour.len());
        assert!(path.windows(2).all(|w| clear(w[0], w[1])));
    }
}
