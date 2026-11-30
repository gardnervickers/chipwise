//! Checks covered hole motions against the camlib planner's cycle intent.
//!
//! Cycle sequences follow MIT-licensed camlib `src/holes.rs`,
//! `src/holes/ream.rs` and `src/holes/tap.rs` at
//! d05c0df8d74d6b766e1460da4c70010005e676f8, with Chipwise's pinned
//! hole-retract patch. Copyright (c) 2026 camlib contributors.

use camlib::motion::{Curve, DrillCycle, Event, Motion, MoveKind as LegacyKind, Vec3 as WorkPoint};

use super::{ConvertError, Importer, invalid, unsupported};
use crate::{CycleKind, Feed, HoleCycle, HoleTarget, Span, model::fine_bore_basis};

pub(super) fn tap(
    importer: &Importer<'_>,
    index: usize,
    down: &Motion,
    following: Option<&Event>,
) -> Result<(HoleCycle, HoleTarget), ConvertError> {
    let Some(Event::Motion { motion: up }) = following else {
        return Err(invalid(
            index,
            "Rigid tapping needs an immediate return move.",
        ));
    };
    let (
        Curve::Line {
            start: top,
            end: bottom,
        },
        Curve::Line {
            start: return_start,
            end: return_end,
        },
    ) = (&down.curve, &up.curve)
    else {
        return Err(invalid(index, "Rigid tapping needs two straight moves."));
    };
    if up.kind != LegacyKind::Tap
        || up.operation != down.operation
        || up.tool != down.tool
        || bottom != return_start
        || top != return_end
        || top[..2] != bottom[..2]
        || top[2] <= bottom[2]
        || !top
            .iter()
            .chain(bottom)
            .all(|coordinate| coordinate.is_finite())
    {
        return Err(invalid(
            index,
            "Rigid tap must go straight down and reverse along the same hole, operation and tool.",
        ));
    }
    let Some(feed) = down
        .feed_mm_min
        .filter(|feed| feed.is_finite() && *feed > 0.0)
    else {
        return Err(invalid(
            index,
            "Rigid tapping needs positive programming feed.",
        ));
    };
    if up.feed_mm_min != Some(feed) {
        return Err(invalid(
            index + 1,
            "Rigid tap return feed differs from its descent feed.",
        ));
    }
    let Some((rpm, camlib::motion::SpindleDirection::Cw)) = importer.spindle else {
        return Err(invalid(
            index,
            "Rigid tapping needs a clockwise spindle running at constant speed.",
        ));
    };
    Ok((
        HoleCycle {
            kind: CycleKind::RigidTap,
            feed: Feed::PerMinute(feed),
            dwell_s: None,
            peck: None,
            reentry: None,
            lift: None,
            shift: None,
            shift_angle: None,
            pitch: Some(feed / rpm),
        },
        HoleTarget {
            top: importer.point(*top),
            depth: top[2] - bottom[2],
            retract: 0.0,
        },
    ))
}

impl Importer<'_> {
    pub(super) fn push_canned_cycle(
        &mut self,
        index: usize,
        event: &Event,
        covered: &[Event],
    ) -> Result<(), ConvertError> {
        let Event::Cycle {
            cycle: legacy_kind,
            center_mm: [x, y],
            z_mm,
            r_mm,
            initial_z_mm,
            feed_mm_min,
            peck_mm,
            dwell_s,
            reentry_mm,
            lift_mm,
            shift_mm,
            ..
        } = *event
        else {
            return Err(invalid(index, "Expected a canned cycle marker."));
        };
        let kind = match legacy_kind {
            DrillCycle::Drill => CycleKind::Drill,
            DrillCycle::Dwell => CycleKind::Dwell,
            DrillCycle::Peck => CycleKind::Peck,
            DrillCycle::ChipBreak => CycleKind::ChipBreak,
            DrillCycle::Bore => CycleKind::Bore,
            DrillCycle::BoreDwell => CycleKind::BoreDwell,
            DrillCycle::BoreStop => CycleKind::BoreStop,
            DrillCycle::FineBore => CycleKind::FineBore,
        };
        let tolerance = self.options.continuity;
        let coordinates = [x, y, z_mm, r_mm, initial_z_mm];
        if !(coordinates.iter().all(|v| v.is_finite())
            && z_mm < r_mm
            && r_mm <= initial_z_mm
            && feed_mm_min.is_finite()
            && feed_mm_min > 0.0)
        {
            return Err(invalid(
                index,
                "Canned cycle needs finite coordinates, depth below R, initial level at or above R and positive feed.",
            ));
        }
        let mut path = Coverage::new(index, covered, kind, tolerance)?;
        let entry = path.position;
        let first_motion = path.first_motion;
        if (entry[2] - initial_z_mm).abs() > tolerance {
            return Err(invalid(
                index,
                "Canned cycle starts away from its declared initial level.",
            ));
        }
        let at = |z| [x, y, z];
        let initial = at(initial_z_mm);
        let r = at(r_mm);
        let bottom = at(z_mm);

        // Camlib stores both G98 and G99 under the same marker. The last
        // covered motion determines the return height, as in its post.
        let return_z = if (path.final_tip[2] - r_mm).abs() <= tolerance {
            r_mm
        } else if (path.final_tip[2] - initial_z_mm).abs() <= tolerance {
            initial_z_mm
        } else {
            return Err(invalid(
                index,
                "Canned cycle must return to its declared initial level or R plane.",
            ));
        };
        let result = at(return_z);
        let mut approach = Vec::with_capacity(2);
        approach.extend(path.leg(initial, LegacyKind::Rapid, None)?);
        let descend_to_r = path.leg(r, LegacyKind::Rapid, None)?;
        // Canonical cycles start and end at the same level on a hole axis.
        // Make the G99 descent from initial Z to R explicit so its canonical
        // cycle starts at R.
        if return_z == r_mm {
            approach.extend(descend_to_r);
        }

        if matches!(kind, CycleKind::Peck | CycleKind::ChipBreak) {
            let peck = required_amount(index, peck_mm, "peck depth")?;
            let rise = match kind {
                CycleKind::Peck => required_amount(index, reentry_mm, "peck reentry")?,
                _ => required_amount(index, lift_mm, "chip break lift")?,
            };
            if rise >= peck || r_mm - peck == r_mm {
                return Err(invalid(
                    index,
                    "Canned peck depth must advance and exceed the reentry or lift distance.",
                ));
            }
            let mut depth = r_mm - peck;
            while depth > z_mm {
                path.leg(at(depth), LegacyKind::Plunge, Some(feed_mm_min))?;
                if kind == CycleKind::Peck {
                    path.leg(r, LegacyKind::Rapid, None)?;
                }
                path.leg(at(depth + rise), LegacyKind::Rapid, None)?;
                if depth - peck == depth {
                    return Err(invalid(
                        index,
                        "Canned peck depth cannot advance at this coordinate.",
                    ));
                }
                depth -= peck;
            }
        }
        path.leg(bottom, LegacyKind::Plunge, Some(feed_mm_min))?;
        if let Some(seconds) = dwell_s {
            path.dwell(seconds)?;
        }

        let shift_angle = match kind {
            CycleKind::FineBore => {
                let angle = path.orient()?;
                let shift = required_amount(index, shift_mm, "fine bore shift")?;
                let (sin, cos) = angle.sin_cos();
                let shifted = |z| [x - shift * cos, y - shift * sin, z];
                path.leg(shifted(z_mm), LegacyKind::Shift, None)?;
                path.leg(shifted(r_mm), LegacyKind::Shift, None)?;
                path.leg(r, LegacyKind::Shift, None)?;
                path.restart(self.spindle)?;
                let edge = self.axis_in_part([cos, sin, 0.0]);
                let (zero, positive) = fine_bore_basis(self.axis);
                Some(edge.dot(positive).atan2(edge.dot(zero)))
            }
            CycleKind::BoreStop => {
                path.spindle_stop()?;
                path.leg(r, LegacyKind::Rapid, None)?;
                path.restart(self.spindle)?;
                None
            }
            CycleKind::Bore | CycleKind::BoreDwell => {
                path.leg(r, LegacyKind::Retract, Some(feed_mm_min))?;
                None
            }
            _ => {
                path.leg(result, LegacyKind::Rapid, None)?;
                None
            }
        };
        path.finish(result)?;

        let cycle = HoleCycle {
            kind,
            feed: self.feed(Some(feed_mm_min), true),
            dwell_s,
            peck: peck_mm,
            reentry: reentry_mm,
            lift: lift_mm,
            shift: shift_mm,
            shift_angle,
            pitch: None,
        };
        let hole = HoleTarget {
            top: self.point(r),
            depth: r_mm - z_mm,
            retract: return_z - r_mm,
        };
        let source_entry = self.point(entry);
        let canonical_entry = self.point(result);
        let axis = self.axis;
        let run = self.begin(index, first_motion)?;
        let merge = matches!(run.path.spans.last(), Some(Span::Cycle { cycle: previous, .. }) if *previous == cycle)
            && run.path.end_pose().is_some_and(|previous| previous.tip.distance(source_entry) <= tolerance)
            // A merged cycle implies a single rapid in the common return
            // plane. Height changes must stay visible as explicit moves.
            && (canonical_entry - source_entry).dot(axis.get()).abs() <= tolerance
            && approach.len() <= 1;

        if !merge {
            for (motion_index, motion) in approach {
                self.push_move(motion_index, motion)?;
            }
        }
        self.begin(index, first_motion)?
            .push_cycle(axis, cycle, hole, merge);
        Ok(())
    }

    fn axis_in_part(&self, [x, y, z]: WorkPoint) -> crate::geometry::Vec3 {
        use crate::geometry::Vec3;
        Vec3::from_array(self.frame.x) * x
            + Vec3::from_array(self.frame.y) * y
            + Vec3::from_array(self.frame.z) * z
    }
}

fn required_amount(index: usize, value: Option<f64>, name: &str) -> Result<f64, ConvertError> {
    value
        .filter(|value| value.is_finite() && *value > 0.0)
        .ok_or_else(|| invalid(index, format!("Canned cycle needs positive {name}.")))
}

struct Coverage<'a> {
    marker: usize,
    events: &'a [Event],
    next: usize,
    first_motion: &'a Motion,
    position: WorkPoint,
    actual: WorkPoint,
    final_tip: WorkPoint,
    tolerance: f64,
}

impl<'a> Coverage<'a> {
    fn new(
        marker: usize,
        events: &'a [Event],
        kind: CycleKind,
        tolerance: f64,
    ) -> Result<Self, ConvertError> {
        let mut motions = events
            .iter()
            .enumerate()
            .filter_map(|(offset, event)| match event {
                Event::Motion { motion } => Some((marker + 1 + offset, motion)),
                _ => None,
            });
        // Unsupported legacy features must be reported even inside a marker.
        for (offset, event) in events.iter().enumerate() {
            let event_index = marker + 1 + offset;
            match event {
                Event::Beam { .. } => return Err(unsupported(event_index, "beam control")),
                Event::HeightControl { .. } => {
                    return Err(unsupported(event_index, "height control"));
                }
                Event::SurfaceSpeed { .. } => {
                    return Err(unsupported(event_index, "constant surface speed"));
                }
                Event::SpindleOrient { .. } if kind != CycleKind::FineBore => {
                    return Err(unsupported(
                        event_index,
                        "spindle orientation outside a fine bore",
                    ));
                }
                Event::Motion { motion } if motion.kind == LegacyKind::Thread => {
                    return Err(unsupported(event_index, "threading motion"));
                }
                Event::Motion { motion }
                    if motion.kind == LegacyKind::Shift && kind != CycleKind::FineBore =>
                {
                    return Err(unsupported(event_index, "shift outside a fine bore"));
                }
                _ => {}
            }
        }
        let Some((_, first_motion)) = motions.next() else {
            return Err(invalid(marker, "Canned cycle covers no motion."));
        };
        let last = motions
            .next_back()
            .map_or(first_motion, |(_, motion)| motion);
        let position = first_motion.curve.start();
        Ok(Self {
            marker,
            events,
            next: 0,
            first_motion,
            position,
            actual: position,
            final_tip: last.curve.end(),
            tolerance,
        })
    }

    fn close(&self, a: WorkPoint, b: WorkPoint) -> bool {
        (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2]) <= self.tolerance
    }

    fn index(&self) -> usize {
        self.marker + 1 + self.next
    }

    fn leg(
        &mut self,
        to: WorkPoint,
        kind: LegacyKind,
        feed: Option<f64>,
    ) -> Result<Option<(usize, &'a Motion)>, ConvertError> {
        if self.position == to {
            return Ok(None);
        }
        let index = self.index();
        let Some(Event::Motion { motion }) = self.events.get(self.next) else {
            return Err(invalid(
                index,
                format!("Canned cycle needs a {kind:?} leg to {to:?} mm in work coordinates."),
            ));
        };
        if motion.kind != kind
            || motion.operation != self.first_motion.operation
            || motion.tool != self.first_motion.tool
            || motion.feed_mm_min != feed
            || !matches!(motion.curve, Curve::Line { .. })
            || !self.close(motion.curve.start(), self.position)
            || !self.close(motion.curve.start(), self.actual)
            || !self.close(motion.curve.end(), to)
        {
            return Err(invalid(
                index,
                format!(
                    "Covered motion does not match the canned cycle's {kind:?} leg to {to:?} mm in work coordinates."
                ),
            ));
        }
        self.position = to;
        self.actual = motion.curve.end();
        self.next += 1;
        Ok(Some((index, motion)))
    }

    fn dwell(&mut self, expected: f64) -> Result<(), ConvertError> {
        if !matches!(self.events.get(self.next), Some(Event::Dwell { seconds }) if *seconds == expected)
        {
            return Err(invalid(
                self.index(),
                "Covered dwell time differs from its canned cycle.",
            ));
        }
        self.next += 1;
        Ok(())
    }

    fn orient(&mut self) -> Result<f64, ConvertError> {
        let Some(Event::SpindleOrient { edge_angle_deg }) = self.events.get(self.next) else {
            return Err(invalid(
                self.index(),
                "Fine bore needs an oriented spindle stop at the bottom of the hole.",
            ));
        };
        if !edge_angle_deg.is_finite() || edge_angle_deg.abs() > 360.0 {
            return Err(invalid(
                self.index(),
                "Fine bore edge angle must be within ±360 degrees.",
            ));
        }
        self.next += 1;
        Ok(edge_angle_deg.to_radians())
    }

    fn spindle_stop(&mut self) -> Result<(), ConvertError> {
        if !matches!(self.events.get(self.next), Some(Event::Spindle { rpm, .. }) if *rpm == 0.0) {
            return Err(invalid(
                self.index(),
                "Stop-bore cycle needs a spindle stop at the bottom of the hole.",
            ));
        }
        self.next += 1;
        Ok(())
    }

    fn restart(
        &mut self,
        expected: Option<(f64, camlib::motion::SpindleDirection)>,
    ) -> Result<(), ConvertError> {
        if !matches!(self.events.get(self.next), Some(Event::Spindle { rpm, direction }) if Some((*rpm, *direction)) == expected)
        {
            return Err(invalid(
                self.index(),
                "Canned cycle must restart the spindle at its prior speed and direction.",
            ));
        }
        self.next += 1;
        Ok(())
    }

    fn finish(&self, end: WorkPoint) -> Result<(), ConvertError> {
        if self.next != self.events.len() {
            return Err(invalid(
                self.index(),
                "Canned cycle covers events beyond its final return.",
            ));
        }
        if !self.close(self.actual, end) {
            return Err(invalid(
                self.marker,
                "Canned cycle does not end on the hole axis at its declared return level.",
            ));
        }
        Ok(())
    }
}
