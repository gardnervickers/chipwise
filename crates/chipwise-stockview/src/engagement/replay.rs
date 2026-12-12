//! Midpoint probes of an already swept independent replay.

use chipwise_dexel::stock::{PoseMove, SweptStock};
use chipwise_geom::{Point3, Unit3, Vec3, glam::DQuat};

use super::{EngagementDensity, EngagementSummary, Prepared, Probes};
use crate::{Pose, Profile, Result, StockError};

/// Prepared leading-surface probes for a cutter in a timed stock replay.
pub struct ReplayEngagement {
    cutter: Prepared,
    density: EngagementDensity,
}

/// One midpoint and the cutting time represented by it.
#[derive(Clone, Copy, Debug)]
pub struct ReplayEngagementSample {
    /// Tool pose in the part frame.
    pub pose: Pose,
    /// Sample time in the replay clock.
    pub time_s: f64,
    /// Duration of this sample's interval in the replay clock.
    pub duration_s: f64,
    /// Leading-surface engagement at the sample.
    pub engagement: EngagementSummary,
}

impl ReplayEngagement {
    /// Prepare the same profile rings used by stock-view engagement queries.
    pub fn new(profile: &Profile, density: EngagementDensity) -> Result<Self> {
        Ok(Self {
            cutter: Prepared::new(profile, density, false)?,
            density,
        })
    }

    /// Evaluate the already replayed cutting segment at equal-travel midpoints.
    /// The segment must identify its unique simulator line. Each sample is
    /// weighted by the corresponding interval of the segment's clock.
    pub fn sample_move(
        &self,
        stock: &SweptStock,
        movement: &PoseMove,
    ) -> Result<Vec<ReplayEngagementSample>> {
        if movement.rapid || movement.t1 <= movement.t0 {
            return Ok(Vec::new());
        }
        let from = Point3::from_array(movement.from.tip);
        let translation = Point3::from_array(movement.to.tip) - from;
        let a = Vec3::from_array(movement.from.axis);
        let b = Vec3::from_array(movement.to.axis);
        let (angle, rotation_axis) = super::axis_turn(a, b);
        let travel = translation.length() + self.cutter.extent * angle;
        if travel == 0.0 {
            return Ok(Vec::new());
        }
        if !travel.is_finite() || angle >= std::f64::consts::PI - 1e-12 {
            return Err(StockError::InvalidInput(
                "Unrepresentable engagement movement",
            ));
        }
        let omega = rotation_axis.map_or(Vec3::ZERO, |axis| axis * angle);
        let count = self
            .density
            .path_step_mm
            .map_or(1, |step| (travel / step).ceil() as usize);
        if count
            .saturating_mul(self.cutter.rings.len())
            .saturating_mul(self.density.angular_samples)
            > 32_000_000
        {
            return Err(StockError::LimitExceeded(
                "Engagement exceeds the path sample budget",
            ));
        }
        let duration_s = (movement.t1 - movement.t0) / count as f64;
        let inside_blank = |point: Point3| stock.contains(point.to_array(), f64::NEG_INFINITY);
        (0..count)
            .map(|i| {
                let f = (i as f64 + 0.5) / count as f64;
                let axis = Unit3::new(
                    rotation_axis.map_or(a, |axis| DQuat::from_axis_angle(axis, angle * f) * a),
                )
                .ok_or(StockError::InvalidInput(
                    "Invalid replay engagement tool axis",
                ))?;
                let pose = Pose {
                    tip: from + f * translation,
                    axis,
                };
                let time_s = movement.t0 + (i as f64 + 0.5) * duration_s;
                let occupied = |point: Point3| {
                    stock.contains_before_contact(point.to_array(), time_s, movement.line)
                };
                let engagement = self
                    .cutter
                    .evaluate::<false, false>(
                        pose,
                        translation / travel,
                        omega.cross(axis.get()) / travel,
                        None,
                        None,
                        Some((stock.resolution_mm() / 2.0_f64.sqrt(), &inside_blank)),
                        Probes {
                            point: occupied,
                            batch: None::<fn(&[Point3], &mut [bool])>,
                        },
                    )?
                    .summary;
                Ok(ReplayEngagementSample {
                    pose,
                    time_s,
                    duration_s,
                    engagement,
                })
            })
            .collect()
    }
}
