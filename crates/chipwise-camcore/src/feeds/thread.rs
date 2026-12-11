//! Preserve peripheral XY feed on each thread orbit, including the pitch in
//! the commanded tool-center path length.
use super::FeedsError;
use chipwise_feeds::path_feed::{
    HelicalFeedInput, HelicalFeedReference, HelicalFeedResult, Side, helical_circular_feed,
};

/// Thread feed reference shared by the nominal calculation and path assignment.
#[derive(Clone, Copy, Debug)]
pub struct ThreadFeed {
    /// Nominal thread diameter before applying stock allowance.
    pub major_diameter_mm: f64,
    /// Cutting diameter of the thread mill.
    pub cutter_diameter_mm: f64,
    /// Axial rise per complete tool-center orbit.
    pub pitch_mm: f64,
    /// Internal threads put the center path inside the contact circle.
    pub internal: bool,
}

impl ThreadFeed {
    fn convert(
        self,
        feed_mm_min: f64,
        input_reference: HelicalFeedReference,
        contour_diameter_mm: f64,
        max_feed_mm_min: f64,
    ) -> Result<HelicalFeedResult, FeedsError> {
        Ok(helical_circular_feed(&HelicalFeedInput {
            feed_mm_min,
            input_reference,
            contour_diameter_mm,
            cutter_diameter_mm: self.cutter_diameter_mm,
            side: if self.internal {
                Side::Internal
            } else {
                Side::External
            },
            axial_pitch_mm_per_orbit: self.pitch_mm,
            max_feed_mm_min,
            max_axial_feed_mm_min: None,
        })?)
    }

    /// Convert a calculator's peripheral target to the 3D major-orbit center feed.
    pub fn nominal(
        self,
        contour_xy_mm_min: f64,
        machine_cap_mm_min: f64,
    ) -> Result<f64, FeedsError> {
        let result = self.convert(
            contour_xy_mm_min,
            HelicalFeedReference::ContourXy,
            self.major_diameter_mm,
            machine_cap_mm_min,
        )?;
        if !result.within_feed_limit {
            return Err(FeedsError::InvalidInput(
                "Thread helix exceeds the machine feed limit",
            ));
        }
        Ok(result.tool_center_3d_feed_mm_min)
    }

    /// Convert the requested major-orbit 3D rate to a pass at its actual
    /// tool-center radius. Never exceed the programmed feed, even on a
    /// steep helix where the shortest orbit can require a larger multiplier.
    pub fn at_radius(self, nominal_mm_min: f64, radius_mm: f64) -> Result<f64, FeedsError> {
        super::positive(radius_mm, "Thread radius must be positive and finite")?;
        let nominal = self.convert(
            nominal_mm_min,
            HelicalFeedReference::ToolCenter3d,
            self.major_diameter_mm,
            nominal_mm_min,
        )?;
        let contact = if self.internal {
            2.0 * radius_mm + self.cutter_diameter_mm
        } else {
            2.0 * radius_mm - self.cutter_diameter_mm
        };
        let local = self.convert(
            nominal.contour_xy_feed_mm_min,
            HelicalFeedReference::ContourXy,
            contact,
            nominal_mm_min,
        )?;
        Ok(local.tool_center_3d_feed_mm_min.min(nominal_mm_min))
    }
}
