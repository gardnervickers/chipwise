//! Validate hole parameters and translate features to cycle intent.

use std::f64::consts::PI;

use chipwise_camcore::{
    feeds::cycle_feed,
    pipeline::{OpInput, PlanEnv, PlanError, PlanErrorKind, Stage},
};
use chipwise_cutter::CutterShape;
use chipwise_toolpath::{CycleKind, HoleCycle, MoveKind};

use super::{BoreOrbits, CutMode, Hole, HoleKind, Holes, ThreadMillForm, invalid};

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
            || self
                .bore_finish_allowance_mm
                .is_some_and(|a| !nonnegative(a))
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
            || self.kind == HoleKind::ThreadMill && self.dwell_s.is_some()
            || (self.kind == HoleKind::ThreadMill) != self.thread_mill.is_some()
            || self
                .thread_mill
                .is_some_and(|settings| settings.radial_passes == 0)
            || self.bore_stop && (self.kind != HoleKind::Reaming || self.dwell_s.is_some())
        {
            return Err(invalid(
                job,
                location,
                "Choose a compatible hole cycle, peck, chip-break lift and dwell.",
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
            || hole.thread.is_some_and(|thread| {
                !positive(thread.pitch_mm)
                    || !positive(thread.depth_mm)
                    || !positive(thread.major_diameter_mm)
                    || thread.major_diameter_mm + 1e-6 < hole.diameter_mm
            })
        {
            return Err(invalid(
                job,
                Some(hole.mouth).filter(|p| p.is_finite()),
                "The detected hole must have a finite mouth and positive diameter and depth.",
            ));
        }
        Ok(())
    }

    pub(super) fn pitch(&self, job: &OpInput<'_>, hole: &Hole) -> Result<f64, PlanError> {
        let feature_pitch = hole
            .thread
            .map(|thread| thread.pitch_mm)
            .or(hole.thread_pitch_mm);
        match (self.tap_pitch_mm, feature_pitch) {
            (Some(tool), Some(feature)) if (tool - feature).abs() > 1e-6 => Err(PlanError::new(
                &job.op,
                Stage::Pattern,
                Some(hole.mouth),
                PlanErrorKind::ThreadPitchMismatch {
                    tool_pitch_mm: tool,
                    thread_pitch_mm: feature,
                },
                format!(
                    "The catalog tool pitch {tool} mm does not match the selected thread pitch {feature} mm."
                ),
            )),
            (None, _) if self.requires_tool_pitch(hole) => Err(invalid(
                job,
                Some(hole.mouth),
                "The selected cutter needs a catalog pitch for this thread.",
            )),
            (_, Some(pitch)) | (Some(pitch), None) => Ok(pitch),
            _ => Err(invalid(
                job,
                Some(hole.mouth),
                "Specify a pitch for rigid tapping.",
            )),
        }
    }

    /// Axial length of the tap's chamfered lead, which cuts partial threads.
    /// Defaults to one pitch, a bottoming tap.
    pub(super) fn tap_lead(&self, job: &OpInput<'_>, hole: &Hole) -> Result<f64, PlanError> {
        self.tap_lead_mm.map_or_else(|| self.pitch(job, hole), Ok)
    }

    fn requires_tool_pitch(&self, hole: &Hole) -> bool {
        self.kind == HoleKind::Tapping && hole.thread.is_some()
            || self
                .thread_mill
                .is_some_and(|mill| mill.form == ThreadMillForm::MultiForm)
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
                HoleKind::Tapping if hole.thread.is_none() => {
                    hole.depth_mm - self.tap_lead(job, hole)?
                }
                // The tap's chamfered lead cuts only partial threads. Drive
                // the tip one lead past the full-form length.
                HoleKind::Tapping => {
                    hole.thread.map_or(hole.depth_mm, |thread| thread.depth_mm)
                        + self.tap_lead(job, hole)?
                }
                HoleKind::ThreadMill => hole.thread.map_or(hole.depth_mm, |thread| thread.depth_mm),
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
        let full_form = if self.kind == HoleKind::Tapping && hole.thread.is_some() {
            depth - self.tap_lead(job, hole)?
        } else {
            depth
        };
        if matches!(self.kind, HoleKind::Tapping | HoleKind::ThreadMill)
            && hole
                .thread
                .is_some_and(|thread| full_form > thread.depth_mm + 1e-8)
        {
            return Err(invalid(
                job,
                Some(hole.mouth),
                "The requested cutting depth exceeds the recognized thread depth.",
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
        if self.kind == HoleKind::ThreadMill {
            let (Some(thread), Some(settings)) = (hole.thread, self.thread_mill) else {
                return Err(invalid(
                    job,
                    Some(hole.mouth),
                    "Thread milling requires a recognized internal thread.",
                ));
            };
            let pilot_orbit = (hole.diameter_mm - tool) / 2.0;
            let finish_orbit = (thread.major_diameter_mm - tool) / 2.0 - self.radial_stock_mm;
            if pilot_orbit <= 0.0 || finish_orbit <= 0.0 || finish_orbit + 1e-8 < pilot_orbit {
                return Err(invalid_diameter());
            }
            let pitch = self.pitch(job, hole)?;
            return Ok((
                CutMode::ThreadMill {
                    pilot_orbit,
                    finish_orbit,
                    feed: chipwise_camcore::feeds::ThreadFeed {
                        major_diameter_mm: thread.major_diameter_mm,
                        cutter_diameter_mm: tool,
                        pitch_mm: pitch,
                        internal: true,
                    },
                    settings,
                },
                finish_orbit + tool / 2.0,
            ));
        }
        if !positive(diameter)
            || (!matches!(self.kind, HoleKind::SpotDrill | HoleKind::Tapping)
                && tool > diameter + tol)
            || (self.kind == HoleKind::Reaming && !diameter_match)
            || (self.kind == HoleKind::Tapping
                && hole.thread.is_some_and(|thread| {
                    (thread.major_diameter_mm - tool).abs() > 1e-6 || self.radial_stock_mm > 0.0
                }))
        {
            return Err(invalid_diameter());
        }
        if self.kind == HoleKind::Bore {
            if diameter - tool <= tol {
                return Err(invalid(
                    job,
                    Some(hole.mouth),
                    "Helical boring requires a cutter smaller than the requested bore after wall allowance.",
                ));
            }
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
            let orbits = BoreOrbits::new(
                (diameter - tool) / 2.0,
                tool / 2.0,
                self.bore_finish_allowance_mm,
            )
            .ok_or_else(|| {
                invalid(
                    job,
                    Some(hole.mouth),
                    "The bore finish allowance must be smaller than the tool-center orbit radius.",
                )
            })?;
            return Ok((CutMode::Interpolate { orbits, pitch }, diameter / 2.0));
        }
        if self.kind == HoleKind::Counterbore && !diameter_match {
            return Err(invalid_diameter());
        }
        let kind = match self.kind {
            HoleKind::Tapping => CycleKind::RigidTap,
            HoleKind::Reaming if self.bore_stop => CycleKind::BoreStop,
            HoleKind::Reaming => {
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
