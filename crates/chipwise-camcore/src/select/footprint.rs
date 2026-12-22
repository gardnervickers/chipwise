//! The same cutter support applies to a working pass and a connector
//! removing stock. A centre-only limit contributes no footprint term.
use super::SelectionRegion;
use crate::chart::{ChartGeometry, StandardChart};
use chipwise_contact::ToolPose;
use chipwise_cutter::BoundingCylinder;
use chipwise_geom::Point2;

impl SelectionRegion {
    // Bound the cutter at the resolved tip and axis, then the chart travel
    // of each cutter point over the half chord using its material-motion bound.
    pub(crate) fn footprint_state(
        &self,
        chart: &dyn ChartGeometry,
        cutter_bands: &[BoundingCylinder],
        point: Point2,
        pose: ToolPose,
        depth: f64,
        travel: f64,
    ) -> Option<(f64, f64)> {
        if !self.has_footprints() {
            return Some((f64::INFINITY, 0.0));
        }

        let zero = chart.lift(point, 0.0).ok()?;
        let normal = zero.normal.get();
        let axis = pose.axis.get();
        let sine = axis.cross(normal).length();
        let cosine = axis.dot(normal);
        let mut footprint = 0.0_f64;
        let mut motion_stretch = 1.0_f64;
        let cylinder = match chart.standard()? {
            StandardChart::Cylinder { radius, .. } => {
                Some((radius + (pose.tip - zero.point).dot(normal), radius + depth))
            }
            StandardChart::Plane(_) => None,
        };
        for band in cutter_bands {
            let tangent = band.r_max + sine * band.z_low.abs().max(band.z_high.abs());
            let mut stretch = 1.0_f64;
            if let Some((tip_radius, level_radius)) = cylinder {
                // The component along the midpoint tip's radial normal bounds
                // the distance from the axis along the segment to each tool point.
                let min_radial = tip_radius + (band.z_low * cosine).min(band.z_high * cosine)
                    - band.r_max * sine;
                if min_radial <= 0.0 || tip_radius <= 0.0 || level_radius <= 0.0 {
                    return None;
                }
                stretch = stretch.max(level_radius / min_radial.min(tip_radius));
                motion_stretch = motion_stretch.max(if min_radial > travel {
                    level_radius / (min_radial - travel)
                } else {
                    f64::INFINITY
                });
            }
            footprint = footprint.max(tangent * stretch);
        }
        let margin = self.footprint_clearance(chart, point) - footprint;
        Some((margin, travel * motion_stretch))
    }
}
