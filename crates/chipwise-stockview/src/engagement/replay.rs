//! Midpoint probes of an already swept independent replay.

use chipwise_dexel::stock::{EngagementIndex, PoseMove};
use chipwise_geom::{Point3, Unit3, Vec3, glam::DQuat};

use super::{
    Engagement, EngagementDensity, EngagementSummary, Prepared, Probes, adaptive, interpolate,
};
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

/// Signed ring contact at a probe in the original simulator line.
/// Adaptive probes need not be centered in their nearest-sample intervals.
#[derive(Clone, Debug)]
pub struct ReplayBandSample {
    pub line: usize,
    pub pose: Pose,
    pub time_s: f64,
    pub start_s: f64,
    pub end_s: f64,
    pub engagement: Engagement,
}

impl ReplayEngagement {
    /// Prepare the same profile rings used by stock-view engagement queries.
    pub fn new(profile: &Profile, density: EngagementDensity) -> Result<Self> {
        Ok(Self {
            cutter: Prepared::new(profile, density, false)?,
            density,
        })
    }

    /// Angular and axial probe grid size for one pose, for replay budgets.
    pub fn probes_per_pose(&self) -> usize {
        self.cutter.pose_budget()
    }

    /// Sample signed contact using the simulator's pre-contact material
    /// query. The line must identify the original swept segment. Optionally
    /// refine changes down to a step no larger than the base path spacing.
    pub fn sample_move_full(
        &self,
        index: &EngagementIndex<'_>,
        movement: &PoseMove,
        adaptive_step_mm: Option<f64>,
    ) -> Result<Vec<ReplayBandSample>> {
        let step = adaptive_step_mm
            .map(|step| self.density.adaptive_step(step))
            .transpose()?
            .flatten();
        self.samples::<true, _>(
            index,
            movement,
            step,
            |(time_s, pose, result), interval, _| {
                let [start_s, end_s] = interpolate([movement.t0, movement.t1], interval);
                ReplayBandSample {
                    line: movement.line,
                    pose,
                    time_s,
                    start_s,
                    end_s,
                    engagement: result.into_full(),
                }
            },
        )
    }

    /// Evaluate the already replayed cutting segment at equal-travel midpoints.
    /// The segment must identify its unique simulator line. Each sample is
    /// weighted by the corresponding interval of the segment's clock.
    pub fn sample_move(
        &self,
        index: &EngagementIndex<'_>,
        movement: &PoseMove,
    ) -> Result<Vec<ReplayEngagementSample>> {
        self.samples::<false, _>(
            index,
            movement,
            None,
            |(time_s, pose, result), _, duration_s| ReplayEngagementSample {
                pose,
                time_s,
                duration_s,
                engagement: result.summary,
            },
        )
    }

    fn samples<const BANDS: bool, T>(
        &self,
        index: &EngagementIndex<'_>,
        movement: &PoseMove,
        adaptive_step_mm: Option<f64>,
        emit: impl Fn(adaptive::Probe, [f64; 2], f64) -> T,
    ) -> Result<Vec<T>> {
        if !movement.t0.is_finite() || !movement.t1.is_finite() {
            return Err(StockError::InvalidInput("Invalid replay engagement clock"));
        }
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
        let limit = 32_000_000 / self.probes_per_pose();
        if count > limit {
            return Err(StockError::LimitExceeded(
                "Engagement exceeds the path sample budget",
            ));
        }
        let duration_s = (movement.t1 - movement.t0) / count as f64;
        let stock = index.stock();
        let inside_blank = |point: Point3| stock.contains(point.to_array(), f64::NEG_INFINITY);
        let probe = |f: f64, time_s: f64| {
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
            let occupied = |point: Point3| {
                index.contains_before_contact(point.to_array(), time_s, movement.line)
            };
            let engagement = self.cutter.evaluate::<false, BANDS>(
                pose,
                translation / travel,
                omega.cross(axis.get()) / travel,
                None,
                None,
                Some((stock.resolution_mm() / 2.0_f64.sqrt(), &inside_blank)),
                Probes {
                    prior: Some(&|point: Point3| {
                        index.contains_before_contact(point.to_array(), movement.t0, movement.line)
                    }),
                    point: occupied,
                    batch: None::<fn(&[Point3], &mut [bool])>,
                },
            )?;
            Ok((time_s, pose, engagement))
        };
        if let Some(step) = adaptive_step_mm.filter(|step| *step / travel < 1.0 / count as f64) {
            return adaptive::refine(
                count,
                step / travel,
                &std::sync::atomic::AtomicUsize::new(limit - count),
                |f| probe(f, movement.t0 + f * (movement.t1 - movement.t0)),
                |p, bounds| {
                    emit(
                        p,
                        bounds,
                        (bounds[1] - bounds[0]) * (movement.t1 - movement.t0),
                    )
                },
            );
        }
        (0..count)
            .map(|i| {
                let mid = i as f64 + 0.5;
                let sample = probe(mid / count as f64, movement.t0 + mid * duration_s)?;
                Ok(emit(
                    sample,
                    [i as f64 / count as f64, (i + 1) as f64 / count as f64],
                    duration_s,
                ))
            })
            .collect()
    }
}
