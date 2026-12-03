//! Exact planar disc/capsule footprints evaluated at the spike lattice centres.
use serde::Serialize;

use super::{
    Frame,
    grid::{Lattice, Mask},
    motion::timed,
};
use crate::section::{Level, PathPoint, bounds};

#[derive(Serialize)]
pub(crate) struct Reach {
    pitch_mm: f64,
    removable_mm2: f64,
    ideal_reachable_mm2: f64,
    ideal_unreachable_mm2: f64,
    remaining_reachable_mm2: f64,
    total_remaining_mm2: f64,
}

pub(crate) fn measure(level: &Level, path: &[PathPoint]) -> Result<Reach, String> {
    let frame = Frame::new(level, path)?;
    let (level, path) = frame.inputs(level, path)?;
    let section = &level.section;
    let (low, high) = bounds(&section.stock_polylines).ok_or("reach oracle needs stock")?;
    let radius = level.tool_radius;
    let lattice = Lattice::new(low, high, radius)?;
    let pitch = radius / 64.0;
    let pitch_mm = pitch * frame.mm_per_unit;
    let cell_area = pitch_mm * pitch_mm;
    let mut stock = Mask::region(lattice, &section.stock_polylines);
    stock.intersect(&Mask::region(lattice, &section.removable_polylines));
    stock.subtract(&Mask::region(lattice, &section.protected_polylines));
    let removable = stock.count();
    let reachable = Mask::dilated(lattice, &section.centre_domain_polylines, radius);
    let mut ideal = stock.clone();
    ideal.intersect(&reachable);
    let ideal_reachable = ideal.count();

    let mut sweeps = Vec::new();
    for motion in timed(&path) {
        if !(motion.kind.is_cut_pass() || motion.kind.is_entry()) {
            continue;
        }
        let Some((start, end)) = motion.active_interval(level.depth) else {
            continue;
        };
        let (a, b) = (motion.point(start), motion.point(end));
        if a == b {
            stock.stamp(a, radius);
        } else {
            // The implicit closing edge retraces the segment. Its winding
            // cancels, leaving the dilation of the segment alone.
            sweeps.push(vec![a, b]);
        }
    }
    stock.subtract(&Mask::dilated(lattice, &sweeps, radius));
    let total_remaining = stock.count();
    stock.intersect(&reachable);
    Ok(Reach {
        pitch_mm,
        removable_mm2: removable as f64 * cell_area,
        ideal_reachable_mm2: ideal_reachable as f64 * cell_area,
        ideal_unreachable_mm2: (removable - ideal_reachable) as f64 * cell_area,
        remaining_reachable_mm2: stock.count() as f64 * cell_area,
        total_remaining_mm2: total_remaining as f64 * cell_area,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coupons;

    #[test]
    fn ideal_reaches_zero_area_centre_line() {
        let coupon = coupons::exact_width_fixture();
        let empty = measure(&coupon, &[]).unwrap();
        assert!(empty.ideal_reachable_mm2 > 600.0);
        assert_eq!(empty.ideal_reachable_mm2, empty.remaining_reachable_mm2);
        let swept = measure(&coupon, &coupon.before_path).unwrap();
        assert_eq!(swept.remaining_reachable_mm2, 0.0);
    }
}
