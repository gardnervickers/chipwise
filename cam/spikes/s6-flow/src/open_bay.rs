use super::{
    EndType, FillRule, Flow, GRID, Path64, Paths64, Point, Region, SAG, TAU, WALL_MARGIN,
    area_paths, difference_64, direction, distance, dot, edge_contact, intersect_64, mix, mm,
    near_segment, offset, sampled, sweep,
};
use std::ops::Range;

/// Remove converging tails where an earlier pass already swept an adjacent rail.
/// Keep a short collar to let the ordinary lead builder join the trimmed cut.
pub(super) fn trim_close_ends(path: Path64, flow: &Flow<'_>, live: &Region, step: f64) -> Path64 {
    if path.len() < 3 || path.first() == path.last() {
        return path;
    }
    let radius = flow.level.tool_radius;
    let directions = &flow.directions;
    let spacing = step / 4.0;
    let thin_angle = (1.0 - spacing / radius).acos();
    let thin_contacts = (thin_angle / (TAU / 2.0) * directions.len() as f64).ceil() as usize;
    let close = |edge: &[super::Point64]| {
        if edge_contact(live, directions, edge, radius).total() > thin_contacts {
            return false;
        }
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
    let first = path.windows(2).position(|edge| !close(edge));
    let last = path.windows(2).rposition(|edge| !close(edge));
    let (start, end) = match (first, last) {
        (Some(first), Some(last)) => (first.saturating_sub(1), (last + 3).min(path.len())),
        _ => (0, 0),
    };
    let len = path.len();
    if (start, end) == (0, len) {
        return path;
    }
    let full = sweep(&path, radius);
    let blocked = Region::new(&offset(&flow.live, radius + WALL_MARGIN, EndType::Polygon));
    let try_trim = |retained: Range<usize>| {
        if retained.start > 0 && blocked.contains(mm(path[retained.start])) {
            return None;
        }
        let trimmed = path[retained].to_vec();
        let kept = if trimmed.is_empty() {
            Vec::new()
        } else {
            sweep(&trimmed, radius)
        };
        let skipped = difference_64(&full, &kept, FillRule::NonZero);
        let lost_area = area_paths(&intersect_64(&skipped, &flow.live, FillRule::NonZero));
        (lost_area <= radius * SAG * GRID.powi(2) / 4.0).then_some(trimmed)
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
