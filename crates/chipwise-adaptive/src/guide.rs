//! Guide curves: the contour where a tool centre stands just clear of the
//! remaining material, oriented with material on the right.

use std::collections::HashMap;

use crate::field::{Field, P};

pub struct Guide {
    /// Coarse-cell coordinates. A closed guide does not repeat its first point.
    pub points: Vec<P>,
    pub closed: bool,
}

/// Contours of `field = level` through quads whose four nodes are all `valid`.
pub fn contours(field: &Field, level: f32, valid: impl Fn(usize, usize) -> bool) -> Vec<Guide> {
    let (w, h) = (field.width, field.height);
    // Segment ends are keyed by the grid edge they sit on.
    let horizontal = |i: usize, j: usize| 2 * (j * w + i);
    let vertical = |i: usize, j: usize| 2 * (j * w + i) + 1;
    let mut segments: Vec<([usize; 2], [P; 2])> = Vec::new();
    for j in 0..h.saturating_sub(1) {
        for i in 0..w.saturating_sub(1) {
            let f = [
                field.at(i, j) - level,
                field.at(i + 1, j) - level,
                field.at(i + 1, j + 1) - level,
                field.at(i, j + 1) - level,
            ];
            let near = f.map(|v| v < 0.0);
            if near == [near[0]; 4] {
                continue;
            }
            if !(valid(i, j) && valid(i + 1, j) && valid(i + 1, j + 1) && valid(i, j + 1)) {
                continue;
            }
            let corner = [
                [i as f64 + 0.5, j as f64 + 0.5],
                [i as f64 + 1.5, j as f64 + 0.5],
                [i as f64 + 1.5, j as f64 + 1.5],
                [i as f64 + 0.5, j as f64 + 1.5],
            ];
            // Quad edges: bottom, right, top, left, as corner pairs.
            let edges = [(0, 1), (1, 2), (3, 2), (0, 3)];
            let keys = [
                horizontal(i, j),
                vertical(i + 1, j),
                horizontal(i, j + 1),
                vertical(i, j),
            ];
            let cross = |e: usize| {
                let (a, b) = edges[e];
                let t = f64::from(f[a] / (f[a] - f[b]));
                [
                    corner[a][0] + t * (corner[b][0] - corner[a][0]),
                    corner[a][1] + t * (corner[b][1] - corner[a][1]),
                ]
            };
            let crossed: Vec<usize> = (0..4)
                .filter(|&e| near[edges[e].0] != near[edges[e].1])
                .collect();
            // Each pair of edges cuts off `isolated`, a corner or a side.
            let pairs: Vec<(usize, usize, usize)> = if crossed.len() == 2 {
                let isolated = (0..4).find(|&c| near[c]).expect("a near corner");
                vec![(crossed[0], crossed[1], isolated)]
            } else {
                let centre_near = f.iter().sum::<f32>() < 0.0;
                if centre_near == near[0] {
                    vec![(0, 1, 1), (2, 3, 3)]
                } else {
                    vec![(0, 3, 0), (1, 2, 2)]
                }
            };
            for (e0, e1, c) in pairs {
                let (mut a, mut b) = (cross(e0), cross(e1));
                let (mut ka, mut kb) = (keys[e0], keys[e1]);
                // Keep the near (material) side on the right of a -> b.
                let turn =
                    (b[0] - a[0]) * (corner[c][1] - a[1]) - (b[1] - a[1]) * (corner[c][0] - a[0]);
                let on_right = turn < 0.0;
                if on_right != near[c] {
                    std::mem::swap(&mut a, &mut b);
                    std::mem::swap(&mut ka, &mut kb);
                }
                segments.push(([ka, kb], [a, b]));
            }
        }
    }
    let by_start: HashMap<usize, usize> = segments
        .iter()
        .enumerate()
        .map(|(n, (keys, _))| (keys[0], n))
        .collect();
    let ends: std::collections::HashSet<usize> = segments.iter().map(|(k, _)| k[1]).collect();
    let mut used = vec![false; segments.len()];
    let mut guides = Vec::new();
    let chain = |first: usize, used: &mut Vec<bool>| {
        let mut points = vec![segments[first].1[0]];
        let mut at = first;
        let closed = loop {
            used[at] = true;
            points.push(segments[at].1[1]);
            match by_start.get(&segments[at].0[1]) {
                Some(&next) if next == first => break true,
                Some(&next) if !used[next] => at = next,
                _ => break false,
            }
        };
        if closed {
            points.pop();
        }
        Guide { points, closed }
    };
    // Open chains first, from the segments nothing leads into.
    for n in 0..segments.len() {
        if !used[n] && !ends.contains(&segments[n].0[0]) {
            guides.push(chain(n, &mut used));
        }
    }
    for n in 0..segments.len() {
        if !used[n] {
            guides.push(chain(n, &mut used));
        }
    }
    guides
}

pub fn length(points: &[P], closed: bool) -> f64 {
    let mut total: f64 = points
        .windows(2)
        .map(|s| chipwise_trig::hypot(s[1][0] - s[0][0], s[1][1] - s[0][1]))
        .sum();
    if closed && points.len() > 1 {
        let (a, b) = (points[points.len() - 1], points[0]);
        total += chipwise_trig::hypot(b[0] - a[0], b[1] - a[1]);
    }
    total
}

/// Resamples at `spacing` and relaxes the marching-squares stair steps.
pub fn smooth(guide: &Guide, spacing: f64) -> Guide {
    let mut source = guide.points.clone();
    if guide.closed {
        source.push(source[0]);
    }
    let total = length(&source, false);
    let count = ((total / spacing).round() as usize).max(if guide.closed { 8 } else { 2 });
    let step = total / count as f64;
    let mut points = Vec::with_capacity(count + 1);
    let (mut k, mut walked) = (0usize, 0.0f64);
    for n in 0..=count {
        let target = n as f64 * step;
        loop {
            let seg = chipwise_trig::hypot(
                source[k + 1][0] - source[k][0],
                source[k + 1][1] - source[k][1],
            );
            if walked + seg >= target || k + 2 >= source.len() {
                let t = if seg > 0.0 {
                    ((target - walked) / seg).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                points.push([
                    source[k][0] + t * (source[k + 1][0] - source[k][0]),
                    source[k][1] + t * (source[k + 1][1] - source[k][1]),
                ]);
                break;
            }
            walked += seg;
            k += 1;
        }
    }
    if guide.closed {
        points.pop();
    }
    let n = points.len();
    for _ in 0..3 {
        let old = points.clone();
        for i in 0..n {
            let (a, b) = if guide.closed {
                (old[(i + n - 1) % n], old[(i + 1) % n])
            } else if i == 0 || i == n - 1 {
                continue;
            } else {
                (old[i - 1], old[i + 1])
            };
            points[i] = [
                0.25 * a[0] + 0.5 * old[i][0] + 0.25 * b[0],
                0.25 * a[1] + 0.5 * old[i][1] + 0.25 * b[1],
            ];
        }
    }
    Guide {
        points,
        closed: guide.closed,
    }
}
