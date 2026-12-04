use super::{
    FillRule, Flow, GRID, Path64, Paths64, Point, Region, area_paths, difference_64, direction,
    distance, dot, edge_contact, intersect_64, mix, mm, near_segment, sampled, sweep,
};
use std::ops::Range;

/// End an open cut where its rail converges onto an earlier climb pass.
pub(super) fn trim_close_ends(path: Path64, flow: &Flow<'_>, step: f64) -> Path64 {
    if path.len() < 3 || path.first() == path.last() {
        return path;
    }
    let radius = flow.level.tool_radius;
    let spacing = step / 4.0;
    let close = |edge: &[super::Point64]| {
        let [a, b] = [mm(edge[0]), mm(edge[1])];
        let p = mix(a, b, 0.5);
        let tangent = direction(a, b);
        flow.passes
            .iter()
            .rev()
            .filter(|pass| !pass.cleanup)
            .any(|pass| {
                pass.points.windows(2).any(|near| {
                    let [u, v] = [near[0], near[1]];
                    p[0] >= u[0].min(v[0]) - spacing
                        && p[0] <= u[0].max(v[0]) + spacing
                        && p[1] >= u[1].min(v[1]) - spacing
                        && p[1] <= u[1].max(v[1]) + spacing
                        && dot(tangent, direction(u, v)) >= 0.866
                        && near_segment(p, u, v) < spacing
                })
            })
    };
    // A short break between adjacent rail chords is not a new band.
    let separated = |edges: &mut dyn Iterator<Item = (usize, &[super::Point64])>| {
        let mut start = 0;
        let mut span = 0.0;
        for (index, edge) in edges {
            if close(edge) {
                span = 0.0;
            } else {
                if span == 0.0 {
                    start = index;
                }
                span += distance(mm(edge[0]), mm(edge[1]));
                if span >= spacing {
                    return Some(start);
                }
            }
        }
        None
    };
    let first = separated(&mut path.windows(2).enumerate());
    let last = separated(&mut path.windows(2).enumerate().rev());
    let (start, end) = match (first, last) {
        (Some(first), Some(last)) => (first, last + 2),
        _ => (0, 0),
    };
    let len = path.len();
    if (start, end) == (0, len) {
        return path;
    }
    let full = sweep(&path, radius);
    let try_trim = |retained: Range<usize>| {
        let trimmed = path[retained.clone()].to_vec();
        let kept = if trimmed.is_empty() {
            Vec::new()
        } else {
            sweep(&trimmed, radius)
        };
        let skipped = difference_64(&full, &kept, FillRule::NonZero);
        let lost_area = area_paths(&intersect_64(&skipped, &flow.live, FillRule::NonZero));
        // Bound the average width of stock a shortened rail leaves behind.
        let lost_length = path[..=retained.start]
            .windows(2)
            .chain(path[retained.end.saturating_sub(1)..].windows(2))
            .map(|edge| distance(mm(edge[0]), mm(edge[1])))
            .sum::<f64>();
        (lost_area <= lost_length * spacing * GRID.powi(2)).then_some(trimmed)
    };
    if let Some(trimmed) = try_trim(start..end) {
        return trimmed;
    }
    if start > 0 && end > 0 && end < len {
        let [one, other] = if start > len - end {
            [start..len, 0..end]
        } else {
            [0..end, start..len]
        };
        if let Some(trimmed) = try_trim(one).or_else(|| try_trim(other)) {
            return trimmed;
        }
    }
    path
}

/// Choose the closest climb arrival among contours of one concurrent front.
pub(super) fn next_contour(
    paths: &mut Paths64,
    at: Option<Point>,
    live: &Region,
    directions: &[Point],
    radius: f64,
) -> Path64 {
    let Some(at) = at.filter(|_| paths.len() > 1) else {
        return paths.remove(0);
    };
    let score = |path: &Path64| {
        if path.len() < 2 {
            return f64::INFINITY;
        }
        let path = sampled(path);
        let mut side = 0.0;
        let mut ends = None;
        for edge in path.windows(2) {
            if edge[0] == edge[1] {
                continue;
            }
            let [a, b] = [mm(edge[0]), mm(edge[1])];
            let contact = edge_contact(live, directions, edge, radius);
            side += (contact.right as f64 - contact.left as f64) * distance(a, b);
            if contact.total() > super::CONTACT_ON {
                let ends = ends.get_or_insert([a, b]);
                ends[1] = b;
            }
        }
        ends.map_or(f64::INFINITY, |[first, last]| {
            distance(at, if side >= 0.0 { first } else { last })
        })
    };
    let next = paths
        .iter()
        .map(score)
        .enumerate()
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .unwrap()
        .0;
    paths.remove(next)
}
