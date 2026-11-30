//! Controller-independent hole motion for L3. The post owns controller cycle
//! equivalence and thread semantics.

use chipwise_geom::{Point3, Unit3};
use chipwise_toolpath::{CycleKind, Feed, HoleCycle, HoleTarget, MoveKind};

use super::{Intent, MOVE_LIMIT, SPINDLE_CHANGE_S, SpanReplay, pose};
use crate::{Error, case::fine_bore_basis};

impl SpanReplay<'_> {
    pub(super) fn cycle(
        &mut self,
        axis: Unit3,
        cycle: HoleCycle,
        holes: &[HoleTarget],
    ) -> Result<(), Error> {
        if holes.is_empty() {
            return Err(self.invalid("Cycle needs at least one hole"));
        }
        let mut previous_return: Option<Point3> = None;
        for (item, hole) in holes.iter().enumerate() {
            if !hole.depth.is_finite()
                || hole.depth <= 0.0
                || !hole.retract.is_finite()
                || hole.retract < 0.0
                || !hole.top.is_finite()
            {
                return Err(self.invalid(
                    "Cycle needs finite holes with positive depth and nonnegative retract",
                ));
            }
            let up = axis.get();
            let top = hole.top;
            let home = top + up * hole.retract;
            if let Some(start) = previous_return {
                // Traverse at the higher of the two return planes. This also
                // gives staged axial entry when R differs between holes.
                let rise = (home - start).dot(up);
                let high_start = start + up * rise.max(0.0);
                let high_end = home + up * (-rise).max(0.0);
                self.cycle_rapid(item, axis, start, high_start, MoveKind::Retract)?;
                self.cycle_rapid(item, axis, high_start, high_end, MoveKind::Rapid)?;
                self.cycle_rapid(item, axis, high_end, home, MoveKind::Rapid)?;
            }
            self.cycle_rapid(item, axis, home, top, MoveKind::Rapid)?;
            let mut start = top;
            let depth = hole.depth;
            let peck = match cycle.kind {
                CycleKind::Peck | CycleKind::ChipBreak => {
                    self.positive_cycle_parameter(cycle.peck, "peck depth")?
                }
                _ => depth,
            };
            let count = (depth / peck).ceil().max(1.0);
            if count > MOVE_LIMIT as f64 {
                return Err(self.invalid("Cycle exceeds the L3 peck budget"));
            }
            let count = count as usize;
            let lift = match cycle.kind {
                CycleKind::Peck => {
                    Some(self.positive_cycle_parameter(cycle.reentry, "reentry clearance")?)
                }
                CycleKind::ChipBreak => {
                    Some(self.positive_cycle_parameter(cycle.lift, "chip-break lift")?)
                }
                _ => None,
            };
            for pass in 1..=count {
                let cut_depth = if pass == count {
                    depth
                } else {
                    peck * pass as f64
                };
                let end = top - up * cut_depth;
                self.interpolate(
                    item,
                    pose(start, axis),
                    pose(end, axis),
                    Intent::untagged(MoveKind::Plunge, cycle.feed),
                    None,
                )?;
                if let Some(lift) = lift.filter(|_| pass != count) {
                    start = top - up * (cut_depth - lift).max(0.0);
                    if cycle.kind == CycleKind::Peck {
                        self.cycle_rapid(item, axis, end, top, MoveKind::Retract)?;
                        self.cycle_rapid(item, axis, top, start, MoveKind::Rapid)?;
                    } else {
                        self.cycle_rapid(item, axis, end, start, MoveKind::Retract)?;
                    }
                }
            }
            if let Some(seconds) = cycle.dwell_s {
                self.gap(seconds)?;
            }
            let bottom = top - up * depth;
            match cycle.kind {
                CycleKind::Bore | CycleKind::BoreDwell | CycleKind::RigidTap => self.interpolate(
                    item,
                    pose(bottom, axis),
                    pose(top, axis),
                    Intent::untagged(MoveKind::Retract, cycle.feed),
                    None,
                )?,
                CycleKind::FineBore => {
                    let shift = self.positive_cycle_parameter(cycle.shift, "fine-bore shift")?;
                    let angle = cycle
                        .shift_angle
                        .filter(|angle| angle.is_finite())
                        .ok_or_else(|| {
                            self.invalid("Fine bore needs a finite cutting-edge angle")
                        })?;
                    let (x, y) = fine_bore_basis(axis);
                    let (sin, cos) = angle.sin_cos();
                    let shift = -(x * cos + y * sin) * shift;
                    self.gap(SPINDLE_CHANGE_S)?;
                    self.cycle_rapid(item, axis, bottom, bottom + shift, MoveKind::Retract)?;
                    self.cycle_rapid(item, axis, bottom + shift, top + shift, MoveKind::Retract)?;
                    self.cycle_rapid(item, axis, top + shift, top, MoveKind::Rapid)?;
                    self.gap(SPINDLE_CHANGE_S)?;
                }
                CycleKind::BoreStop => {
                    self.gap(SPINDLE_CHANGE_S)?;
                    self.cycle_rapid(item, axis, bottom, top, MoveKind::Retract)?;
                    self.gap(SPINDLE_CHANGE_S)?;
                }
                _ => self.cycle_rapid(item, axis, bottom, top, MoveKind::Retract)?,
            }
            self.cycle_rapid(item, axis, top, home, MoveKind::Retract)?;
            previous_return = Some(home);
        }
        Ok(())
    }

    fn positive_cycle_parameter(&self, value: Option<f64>, name: &str) -> Result<f64, Error> {
        value
            .filter(|value| value.is_finite() && *value > 0.0)
            .ok_or_else(|| self.invalid(&format!("Cycle needs positive finite {name}")))
    }

    fn cycle_rapid(
        &mut self,
        item: usize,
        axis: Unit3,
        from: Point3,
        to: Point3,
        kind: MoveKind,
    ) -> Result<(), Error> {
        self.interpolate(
            item,
            pose(from, axis),
            pose(to, axis),
            Intent::untagged(kind, Feed::Rapid),
            None,
        )
    }
}
