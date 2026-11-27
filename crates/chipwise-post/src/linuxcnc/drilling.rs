use super::{Post, distance};
use crate::MotionLines;
use camlib::motion::{Curve, DrillCycle, Event, MoveKind, Plane};
use chipwise_gcode::{contract::MachineConfig, linuxcnc::interpret};

impl Post<'_> {
    /// Compact a drill cycle only when its decoded path and feed match
    /// the individually checked source movements. The explicit path remains
    /// available if rounding or an intervening event prevents compaction.
    pub(super) fn drill_cycle<'e>(
        &mut self,
        event: &Event,
        events: impl Iterator<Item = &'e Event> + Clone,
    ) -> Result<Option<usize>, String> {
        let Event::Cycle {
            cycle,
            center_mm: [x, y],
            z_mm,
            r_mm,
            initial_z_mm,
            feed_mm_min,
            peck_mm,
            dwell_s: None,
            reentry_mm,
            lift_mm: None,
            shift_mm: None,
            covers,
        } = event
        else {
            return Ok(None);
        };
        let tolerance = self.machine.tolerance_mm;
        if !(2..=100_000).contains(covers) || (self.position[2] - initial_z_mm).abs() > tolerance {
            return Ok(None);
        }
        let (code, peck) = match (cycle, peck_mm, reentry_mm) {
            (DrillCycle::Drill, None, None) => ("G81", None),
            (DrillCycle::Peck, Some(peck), Some(_)) => ("G83", Some(*peck)),
            _ => return Ok(None),
        };
        let Ok(mut words) = self.words("XYZRF", &[*x, *y, *z_mm, *r_mm, *feed_mm_min]) else {
            return Ok(None);
        };
        if let Some(peck) = peck {
            let Ok(word) = self.precision.coordinate.word('Q', peck) else {
                return Ok(None);
            };
            words.push(word);
        }
        let count = *covers as usize;
        let Some(Event::Motion { motion }) = events.clone().nth(count - 1) else {
            return Ok(None);
        };
        let return_mode = if motion.curve.end()[2] == *r_mm {
            "G99"
        } else {
            "G98"
        };
        let block = format!("{return_mode} {code} {}", words.join(" "));
        let config = MachineConfig {
            initial_machine_xyz: self.position,
            ..Default::default()
        };
        // LinuxCNC cycles in G17 expand to axis-aligned moves. Decode the
        // selected return mode, depth and peck spacing independently.
        let units = self.precision.unit_code();
        let decoded = interpret(&format!("{units} G90 G17 G94\n{block}\nG80\nM2\n"), &config);
        if !decoded.program_ended || decoded.segments.len() != count {
            return Ok(None);
        }
        let mut position = self.position;
        let mut bounds = self.motion_bounds;
        let mut events = events;
        for segment in decoded.segments {
            let Some(Event::Motion { motion }) = events.next() else {
                return Ok(None);
            };
            let Curve::Line { start, end } = motion.curve else {
                return Ok(None);
            };
            let feed_matches = match (motion.kind, motion.feed_mm_min, segment.feed_mm_min) {
                (MoveKind::Rapid, None, None) => segment.is_rapid(),
                (MoveKind::Plunge, Some(planned), Some(posted)) => {
                    segment.is_feed()
                        && self
                            .precision
                            .feed_mm_min(planned, None)
                            .is_ok_and(|expected| expected == posted)
                }
                _ => false,
            };
            if !feed_matches
                || distance(segment.start_work, start) > tolerance
                || distance(segment.end_work, end) > tolerance
            {
                return Ok(None);
            }
            bounds = Some(self.checked_motion_bounds(motion, position, bounds)?);
            position = segment.end_work;
        }
        self.position = position;
        self.motion_bounds = bounds;
        self.motions += count as u64;
        self.readback_blocks += 1;
        if self.plane != Plane::Xy {
            self.block("G17");
            self.plane = Plane::Xy;
        }
        self.block(block);
        // All expanded legs belong to the same physical G81 block.
        let line = self.lines.len();
        self.motion_lines.extend((0..count).map(|_| MotionLines {
            first: line,
            last: line,
            stationary: false,
        }));
        self.block("G80");
        Ok(Some(count))
    }
}
