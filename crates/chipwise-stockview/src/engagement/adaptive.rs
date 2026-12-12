//! Refine on the same chronological stock query as the fixed midpoints.
use super::{Evaluated, Pose, Result, StockError};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) type Probe = (f64, Pose, Evaluated);

// Local axial splits can change even when the heading stays fixed.
// Inspect signed intervals, since equal total angles can have different loads.
fn changed(a: &Evaluated, b: &Evaluated) -> bool {
    a.bands.len() != b.bands.len()
        || a.bands.iter().zip(&b.bands).any(|(x, y)| {
            x.axial_mm != y.axial_mm
                || x.angles != y.angles
                || (!x.angles.is_empty() && x.resolution != y.resolution)
        })
}

/// Retain all coarse midpoints. Probe near both ends as well, since a
/// short entry or exit may occur beyond the outermost coarse midpoint.
pub(super) fn refine<T>(
    poses: usize,
    target_fraction: f64,
    spare: &AtomicUsize,
    probe: impl Fn(f64) -> Result<Probe>,
    emit: impl Fn(Probe, [f64; 2]) -> T,
) -> Result<Vec<T>> {
    let extra = |f: f64| {
        spare
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .map_err(|_| StockError::LimitExceeded("Engagement exceeds the path sample budget"))?;
        probe(f)
    };
    let mut points = Vec::with_capacity(poses);
    let edge = 0.5 * target_fraction;
    if edge <= 0.0 || 1.0 - edge == 1.0 {
        return Err(StockError::InvalidInput(
            "Engagement step below floating point resolution",
        ));
    }
    points.push((edge, extra(edge)?));
    let mut pending = Vec::new();
    for i in 0..=poses {
        let right = if i == poses {
            (1.0 - edge, extra(1.0 - edge)?)
        } else {
            let f = (i as f64 + 0.5) / poses as f64;
            (f, probe(f)?)
        };
        pending.push(right);
        while let Some((b, r)) = pending.pop() {
            let (a, l) = points.last().unwrap();
            if b - a > target_fraction * (1.0 + 1e-12) && changed(&l.2, &r.2) {
                let mid = a + (b - a) / 2.0;
                if mid <= *a || mid >= b {
                    return Err(StockError::InvalidInput("Engagement subdivision stalled"));
                }
                pending.push((b, r));
                pending.push((mid, extra(mid)?));
            } else {
                points.push((b, r));
            }
        }
    }
    // Clip nearest-sample cells to this move. Their widths telescope to
    // one regardless of how many samples a transition needed.
    let mut points = points.into_iter().peekable();
    let mut start = 0.0;
    let mut result = Vec::with_capacity(points.len());
    while let Some((f, p)) = points.next() {
        let end = points.peek().map_or(1.0, |(next, _)| (f + next) / 2.0);
        result.push(emit(p, [start, end]));
        start = end;
    }
    Ok(result)
}
