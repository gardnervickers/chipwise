//! Leave an open-boundary air tail to the floor-link chooser when its next
//! approach is alongside it.

use super::*;

/// Locate the longest suffix of the lead arc that has no stock of its own.
pub(super) fn air_exit(
    pass: &Pass,
    departure: &Path64,
    blank: &Region,
    incoming: &Paths64,
    radius: f64,
) -> Option<usize> {
    if departure.len() < 3 || blank.contains(*pass.points.last()?) {
        return None;
    }
    let path: Path64 = pass.points.iter().copied().map(scaled).collect();
    let after_full = difference_64(incoming, &sweep(&path, radius), FillRule::NonZero);
    // Search only the authored departure arc. A straight cut followed by a
    // low-load patch is still part of the cutting pass.
    (1..path.len() - 2)
        .filter(|&i| departure.contains(&path[i]) && !blank.contains(pass.points[i]))
        .find(|&i| {
            let after_core = difference_64(
                incoming,
                &sweep(&path[..=i].to_vec(), radius),
                FillRule::NonZero,
            );
            let lost = difference_64(&after_core, &after_full, FillRule::NonZero);
            area_paths(&lost) <= 1.0
        })
}

pub(super) fn pair(
    previous: &mut Pass,
    next: Point,
    incoming: &Paths64,
    domain: &Paths64,
    blank: &Region,
    radius: f64,
) {
    let Some(end_index) = previous.air_exit.take() else {
        return;
    };
    let end = previous.points[end_index];
    if end == next
        || blank.contains(next)
        || distance(*previous.points.last().unwrap(), next) > radius
        || distance(end, next) > radius
    {
        return;
    }
    let path = vec![scaled(end), scaled(next)];
    if !clip_open(&path, domain).is_ok_and(|pieces| pieces == vec![path.clone()])
        || area_paths(&intersect_64(&sweep(&path, radius), incoming, FillRule::NonZero))
            > (SAG * GRID).powi(2)
    {
        return;
    }
    let Some(last_sample) = previous.sample_points.iter().rposition(|&point| point == end) else {
        return;
    };
    previous.points.truncate(end_index + 1);
    previous.sample_points.truncate(last_sample + 1);
    previous.engagement_rad.truncate(last_sample + 1);
    previous.radial_depth_mm.truncate(last_sample + 1);
    previous.air_departure_replaced = true;
}
