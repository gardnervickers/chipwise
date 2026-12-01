use chipwise_contact::{PoseCurve, ToolPose};
use chipwise_cutter::{Assembly, BoundingCylinder, ProfileSegment, SegmentRole};
use chipwise_geom::{Aabb3, Vec3};

use crate::StockView;

const MAX_BOXES: usize = 8_192;
const MIN_CELL: f64 = 0.0125;
const MOTION_CELL: f64 = 0.05;

/// Certify a swept assembly against a local stock snapshot, without meshing it.
///
/// With `cutting` enabled only non-cutting bands require clearance. Each
/// swept interval is bounded by the pose at its midpoint plus the supplied
/// material-point travel bound. Unresolved boxes cannot certify a motion.
pub fn swept_stock_clear(
    stock: &dyn StockView,
    path: &dyn PoseCurve,
    assembly: &Assembly,
    cutting: bool,
    margin: f64,
) -> bool {
    let Some(bounds) = stock.local_clearance_bounds() else {
        return false;
    };
    if !margin.is_finite()
        || margin < 0.0
        || !bounds.min.is_finite()
        || !bounds.max.is_finite()
        || !bounds.min.cmplt(bounds.max).all()
    {
        return false;
    }
    let bands = assembly.bounding_cylinders();
    let reach = bands
        .iter()
        .map(|band| band.r_max.hypot(band.z_low.abs().max(band.z_high.abs())))
        .fold(0.0, f64::max);
    if path
        .covered_radius()
        .is_some_and(|radius| radius < reach || !radius.is_finite())
    {
        return false;
    }
    Sweep {
        stock,
        bounds,
        path,
        tip_bounds: path.fixed_axis_bounds().map(|(bounds, _)| bounds),
        assembly,
        bands: &bands,
        cutting,
        margin,
        remaining: MAX_BOXES,
    }
    .interval(0.0, 1.0)
}

struct Sweep<'a> {
    stock: &'a dyn StockView,
    bounds: Aabb3,
    path: &'a dyn PoseCurve,
    tip_bounds: Option<Aabb3>,
    assembly: &'a Assembly,
    bands: &'a [BoundingCylinder],
    cutting: bool,
    margin: f64,
    remaining: usize,
}

impl Sweep<'_> {
    fn interval(&mut self, start: f64, end: f64) -> bool {
        let mid = start.midpoint(end);
        let first = self.path.displacement_bound(start, mid);
        let last = self.path.displacement_bound(mid, end);
        let pose = self.path.pose(mid);
        if [first, last].into_iter().any(|d| !d.is_finite() || d < 0.0) || !pose.tip.is_finite() {
            return false;
        }
        let travel = first.max(last);
        let axis = pose.axis.get();
        // Length of each Cartesian unit vector projected into the cutter's
        // radial plane. The cross product avoids cancellation near an axis.
        let transverse = Vec3::new(
            axis.y.hypot(axis.z),
            axis.x.hypot(axis.z),
            axis.x.hypot(axis.y),
        );
        let mut clear = true;
        for (&band, &segment) in self.bands.iter().zip(self.assembly.profile().segments()) {
            if self.cutting && band.role == SegmentRole::Cutting {
                continue;
            }
            let first = pose.tip + axis * band.z_low;
            let last = pose.tip + axis * band.z_high;
            let radial = transverse * band.r_max;
            let pad = 128.0
                * f64::EPSILON
                * (1.0 + first.abs().max(last.abs()).max_element() + band.r_max);
            let (min_shift, max_shift, motion) = match self.tip_bounds {
                Some(tips) => (
                    (tips.min - pose.tip).max(Vec3::splat(-travel)),
                    (tips.max - pose.tip).min(Vec3::splat(travel)),
                    0.0,
                ),
                None => (Vec3::ZERO, Vec3::ZERO, travel),
            };
            let margin = self.margin + motion + pad;
            let extent = radial + Vec3::splat(margin);
            let cell = Aabb3 {
                min: self.bounds.min.max(first.min(last) + min_shift - extent),
                max: self.bounds.max.min(first.max(last) + max_shift + extent),
            };
            let probe = Probe {
                pose,
                band,
                segment,
                margin,
                min_shift,
                max_shift,
            };
            match self.cell(cell, &probe, travel <= MOTION_CELL) {
                Cell::Clear => {}
                Cell::Occupied => return false,
                Cell::Unresolved => clear = false,
            }
        }
        clear
            || (self.remaining > 0
                && travel > MIN_CELL
                && start < mid
                && mid < end
                && self.interval(start, mid)
                && self.interval(mid, end))
    }

    fn cell(&mut self, cell: Aabb3, probe: &Probe, refine: bool) -> Cell {
        if cell.min.cmpge(cell.max).any() {
            return Cell::Clear;
        }
        if self.remaining == 0 {
            return Cell::Unresolved;
        }
        self.remaining -= 1;

        let pad = 64.0 * f64::EPSILON * (1.0 + cell.min.abs().max(cell.max.abs()).max_element());
        if probe.disjoint(cell) || self.stock.excludes_clearance_box(cell.expanded(pad)) {
            return Cell::Clear;
        }
        let center = cell.center();
        let local = center - probe.pose.tip;
        let z = local.dot(probe.pose.axis.get());
        let radial = (local - probe.pose.axis.get() * z).length();
        if z >= probe.band.z_low
            && z <= probe.band.z_high
            && self.assembly.radius_at(z).is_some_and(|r| radial <= r)
            && self.stock.occupied(center).is_ok_and(|point| point.inside)
        {
            return Cell::Occupied;
        }

        let extent = cell.extent();
        let axis = extent.max_position();
        if !refine || extent[axis] <= MIN_CELL {
            return Cell::Unresolved;
        }
        let mut lower = cell;
        let mut upper = cell;
        lower.max[axis] = center[axis];
        upper.min[axis] = center[axis];
        match self.cell(lower, probe, true) {
            Cell::Clear => self.cell(upper, probe, true),
            result => result,
        }
    }
}

enum Cell {
    Clear,
    Occupied,
    Unresolved,
}

struct Probe {
    pose: ToolPose,
    band: BoundingCylinder,
    segment: ProfileSegment,
    margin: f64,
    min_shift: Vec3,
    max_shift: Vec3,
}

impl Probe {
    fn disjoint(&self, cell: Aabb3) -> bool {
        let axis = self.pose.axis.get();
        let local = Aabb3 {
            min: cell.min - self.pose.tip - self.max_shift,
            max: cell.max - self.pose.tip - self.min_shift,
        };
        let half = local.extent() * 0.5;
        let local = local.center();
        let z = local.dot(axis);
        let z_reach = half.dot(axis.abs()) + self.margin;
        let low = (z - z_reach).max(self.band.z_low);
        let high = (z + z_reach).min(self.band.z_high);
        if low > high {
            return true;
        }
        let radius = match self.segment {
            ProfileSegment::Line { start, end, .. } if end.z > start.z => {
                let radius_at = |z| {
                    let t = (z - start.z) / (end.z - start.z);
                    start.r + (end.r - start.r) * t
                };
                radius_at(low).max(radius_at(high))
            }
            _ => self.band.r_max,
        };
        let radial = if [Vec3::X, Vec3::Y, Vec3::Z].contains(&axis.abs()) {
            // Closest point in the Cartesian projection of the cell.
            let gap = (local.abs() - half).max(Vec3::ZERO);
            (gap * (Vec3::ONE - axis.abs())).length()
        } else {
            // The radial norm changes by at most the Cartesian travel.
            (local - axis * z).length() - half.length()
        };
        radial > radius + self.margin
    }
}
