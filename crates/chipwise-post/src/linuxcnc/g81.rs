use super::{Post, distance};
use crate::MotionLines;
use camlib::motion::{Curve, DrillCycle, Event, MoveKind, Plane};
use chipwise_gcode::{contract::MachineConfig, linuxcnc::interpret};

impl Post<'_> {
    /// Compact a plain drill cycle only when its decoded path and feed match
    /// the individually checked source movements. The explicit path remains
    /// available if rounding or an intervening event prevents compaction.
    pub(super) fn g81<'e>(
        &mut self,
        event: &Event,
        events: impl Iterator<Item = &'e Event>,
    ) -> Result<Option<usize>, String> {
        let Event::Cycle {
            cycle: DrillCycle::Drill,
            center_mm: [x, y],
            z_mm,
            r_mm,
            initial_z_mm,
            feed_mm_min,
            peck_mm: None,
            dwell_s: None,
            reentry_mm: None,
            lift_mm: None,
            shift_mm: None,
            covers,
            return_to_r,
        } = event
        else {
            return Ok(None);
        };
        let tolerance = self.machine.tolerance_mm;
        if !(2..=4).contains(covers) || (self.position[2] - initial_z_mm).abs() > tolerance {
            return Ok(None);
        }

        let Ok(words) = self.words("XYZRF", &[*x, *y, *z_mm, *r_mm, *feed_mm_min]) else {
            return Ok(None);
        };
        let retract = if *return_to_r { "G99" } else { "G98" };
        let block = format!("{retract} G81 {}", words.join(" "));
        let config = MachineConfig {
            initial_machine_xyz: self.position,
            ..Default::default()
        };
        // G81 in G17 has only axis-aligned lines and an implicit rapid
        // return to the clearance plane. Decode those moves independently.
        let decoded = interpret(&format!("G21 G90 G17 G94\n{block}\nG80\nM2\n"), &config);
        let count = *covers as usize;
        if !decoded.program_ended || decoded.segments.len() != count {
            return Ok(None);
        }
        let feed_epsilon =
            0.5 * 10_f64.powi(-(self.machine.decimals as i32)) + f64::EPSILON * feed_mm_min;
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
                        && (posted - planned).abs() <= feed_epsilon
                        && posted <= self.machine.max_feed_mm_min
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
