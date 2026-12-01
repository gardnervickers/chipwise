//! Validate hole parameters and translate features to cycle intent.

use std::f64::consts::PI;

use chipwise_camcore::{
    feeds::cycle_feed,
    pipeline::{OpInput, PlanEnv, PlanError},
};
use chipwise_cutter::CutterShape;
use chipwise_toolpath::{CycleKind, HoleCycle, MoveKind};

use super::{CutMode, Hole, HoleKind, Holes, invalid};

impl Holes {
    pub(super) fn validate(&self, job: &OpInput<'_>, env: &PlanEnv<'_>) -> Result<(), PlanError> {
        let cut_radius = env.assembly.cutter().profile().max_radius();
        let location = self.holes.first().map(|hole| hole.mouth);
        if !positive(self.tool_diameter_mm)
            || (self.tool_diameter_mm - cut_radius * 2.0).abs() > env.tolerance.total()
            || !positive(self.retract_mm)
            || !positive(job.feeds.cut)
            || !positive(job.feeds.ramp)
            || !nonnegative(job.clearance_margin)
            || !nonnegative(self.breakthrough_mm)
            || !nonnegative(self.axial_stock_mm)
            || !nonnegative(self.radial_stock_mm)
            || self.point_angle_rad.is_some_and(|a| !positive(a) || a > PI)
            || self.tap_lead_mm.is_some_and(|a| !nonnegative(a))
            || self.tap_pilot_diameter_mm.is_some_and(|diameter| {
                self.kind != HoleKind::Tapping
                    || !positive(diameter)
                    || diameter >= self.tool_diameter_mm
            })
            || self.initial_clearance_mm.is_some_and(|a| !a.is_finite())
            || [
                self.spot_diameter_mm,
                self.peck_mm,
                self.chip_break_mm,
                self.dwell_s,
                self.tap_pitch_mm,
                self.helix_pitch_mm,
            ]
            .into_iter()
            .flatten()
            .any(|a| !positive(a))
        {
            return Err(invalid(
                job,
                location,
                "Check hole feeds, cutter dimensions, allowances and cycle parameters.",
            ));
        }
        if self.peck_mm.is_some() && self.kind != HoleKind::Drilling
            || self
                .chip_break_mm
                .is_some_and(|lift| self.peck_mm.is_none_or(|peck| lift >= peck))
            || self.peck_mm.is_some() && self.dwell_s.is_some()
            || self.kind == HoleKind::Tapping && self.dwell_s.is_some()
            || self.bore_stop
                && (!matches!(self.kind, HoleKind::Bore | HoleKind::Reaming)
                    || self.dwell_s.is_some())
        {
            return Err(invalid(
                job,
                location,
                "Choose a compatible hole cycle, peck, chip-break lift and dwell.",
            ));
        }
        if env.pose_obstacles.is_some() {
            return Err(invalid(
                job,
                location,
                "Moving clearance obstacles are unavailable.",
            ));
        }
        Ok(())
    }

    pub(super) fn validate_hole(&self, job: &OpInput<'_>, hole: &Hole) -> Result<(), PlanError> {
        if !hole.mouth.is_finite()
            || !positive(hole.depth_mm)
            || !positive(hole.diameter_mm)
            || hole.tip_depth_mm.is_some_and(|a| !positive(a))
            || hole.thread_pitch_mm.is_some_and(|a| !positive(a))
        {
            return Err(invalid(
                job,
                Some(hole.mouth).filter(|p| p.is_finite()),
                "The detected hole must have a finite mouth and positive diameter and depth.",
            ));
        }
        Ok(())
    }

    fn pitch(&self, job: &OpInput<'_>, hole: &Hole) -> Result<f64, PlanError> {
        match (self.tap_pitch_mm, hole.thread_pitch_mm) {
            (Some(tool), Some(feature)) if (tool - feature).abs() > 1e-6 => Err(invalid(
                job,
                Some(hole.mouth),
                "The tap pitch does not match the selected feature thread.",
            )),
            (Some(pitch), _) | (_, Some(pitch)) => Ok(pitch),
            _ => Err(invalid(
                job,
                Some(hole.mouth),
                "Specify a pitch for rigid tapping.",
            )),
        }
    }

    fn spot_diameter(&self, job: &OpInput<'_>, hole: &Hole) -> Result<f64, PlanError> {
        let maximum = (hole.diameter_mm - 2.0 * self.radial_stock_mm).min(self.tool_diameter_mm);
        let diameter = self.spot_diameter_mm.unwrap_or(maximum);
        if !positive(diameter) || diameter > maximum {
            return Err(invalid(
                job,
                Some(hole.mouth),
                "The spot diameter exceeds the cutter or allowable hole opening.",
            ));
        }
        Ok(diameter)
    }

    pub(super) fn tip_depth(
        &self,
        job: &OpInput<'_>,
        hole: &Hole,
        point_angle: Option<f64>,
    ) -> Result<f64, PlanError> {
        let point_height = |diameter| {
            if let Some(angle) = point_angle {
                if angle == PI {
                    0.0
                } else {
                    diameter / (2.0 * (angle / 2.0).tan())
                }
            } else {
                0.0
            }
        };
        let depth = if let Some(explicit) = hole.tip_depth_mm {
            explicit
        } else {
            match self.kind {
                HoleKind::SpotDrill => {
                    if point_angle.is_none_or(|angle| angle == PI) {
                        return Err(invalid(
                            job,
                            Some(hole.mouth),
                            "Spotting needs a pointed tool.",
                        ));
                    }
                    point_height(self.spot_diameter(job, hole)?)
                }
                HoleKind::Drilling => {
                    let extra = if hole.through {
                        self.breakthrough_mm
                    } else {
                        0.0
                    };
                    hole.depth_mm + point_height(self.tool_diameter_mm) + extra
                }
                HoleKind::Tapping => {
                    let pitch = self.pitch(job, hole)?;
                    hole.depth_mm - self.tap_lead_mm.unwrap_or(pitch)
                }
                _ => hole.depth_mm,
            }
        } - self.axial_stock_mm;
        if !positive(depth) {
            return Err(invalid(
                job,
                Some(hole.mouth),
                "Allowances leave no positive machining depth.",
            ));
        }
        Ok(depth)
    }

    pub(super) fn mode(
        &self,
        job: &OpInput<'_>,
        hole: &Hole,
        env: &PlanEnv<'_>,
    ) -> Result<(CutMode, f64), PlanError> {
        let tool = self.tool_diameter_mm;
        let diameter = hole.diameter_mm - 2.0 * self.radial_stock_mm;
        let tol = env.tolerance.total();
        let diameter_match = (diameter - tool).abs() <= tol;
        let invalid_diameter = || {
            invalid(
                job,
                Some(hole.mouth),
                "The cutter and requested hole diameter are incompatible.",
            )
        };
        if !positive(diameter)
            || (!matches!(self.kind, HoleKind::SpotDrill | HoleKind::Tapping)
                && tool > diameter + tol)
            || (self.kind == HoleKind::Reaming && !diameter_match)
        {
            return Err(invalid_diameter());
        }
        if matches!(self.kind, HoleKind::Counterbore | HoleKind::Bore) && !diameter_match {
            if !matches!(env.assembly.cutter().shape(), CutterShape::Flat { .. })
                || self.dwell_s.is_some()
                || self.bore_stop
            {
                return Err(invalid(
                    job,
                    Some(hole.mouth),
                    "Helical boring requires a flat cutter and no bottom dwell.",
                ));
            }
            let pitch = self.helix_pitch_mm.ok_or_else(|| {
                invalid(
                    job,
                    Some(hole.mouth),
                    "Specify a positive descent per turn for helical boring.",
                )
            })?;
            if pitch > env.assembly.cutter().flute_length() {
                return Err(invalid(
                    job,
                    Some(hole.mouth),
                    "Helix pitch exceeds the cutter's flute length.",
                ));
            }
            return Ok((
                CutMode::Interpolate {
                    orbit: (diameter - tool) / 2.0,
                    pitch,
                },
                diameter / 2.0,
            ));
        }
        let kind = match self.kind {
            HoleKind::Tapping => CycleKind::RigidTap,
            HoleKind::Reaming | HoleKind::Bore if self.bore_stop => CycleKind::BoreStop,
            HoleKind::Reaming | HoleKind::Bore => {
                if self.dwell_s.is_some() {
                    CycleKind::BoreDwell
                } else {
                    CycleKind::Bore
                }
            }
            HoleKind::Drilling if self.peck_mm.is_some() => {
                if self.chip_break_mm.is_some() {
                    CycleKind::ChipBreak
                } else {
                    CycleKind::Peck
                }
            }
            _ if self.dwell_s.is_some() => CycleKind::Dwell,
            _ => CycleKind::Drill,
        };
        let pitch = (kind == CycleKind::RigidTap)
            .then(|| self.pitch(job, hole))
            .transpose()?;
        let reentry =
            (kind == CycleKind::Peck).then(|| (0.5 * self.peck_mm.unwrap_or_default()).min(0.254));
        let feed = cycle_feed(kind, pitch, job.feeds.for_kind(MoveKind::Cut))
            .map_err(|error| invalid(job, Some(hole.mouth), error.to_string()))?;
        Ok((
            CutMode::Cycle(HoleCycle {
                kind,
                feed,
                dwell_s: self.dwell_s,
                peck: self.peck_mm,
                reentry,
                lift: self.chip_break_mm,
                shift: None,
                shift_angle: None,
                pitch,
            }),
            if self.kind == HoleKind::SpotDrill {
                self.spot_diameter(job, hole)? / 2.0
            } else {
                tool / 2.0
            },
        ))
    }
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}
