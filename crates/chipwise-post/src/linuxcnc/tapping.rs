use super::{LinuxCnc, Post, distance};
use crate::{MotionLines, PathMode, Postprocessor, TappingMode};
use camlib::motion::{Curve, Motion, MoveKind, Plane, SpindleDirection};
use chipwise_gcode::{
    contract::{MachineConfig, Severity, SpindleDirection as ReadbackSpindle},
    linuxcnc::interpret,
};

pub(super) fn operator_note(mode: TappingMode) -> &'static str {
    match mode {
        TappingMode::Rigid => "G33.1 rigid tapping requires configured spindle synchronization and room for reversal overtravel.",
        TappingMode::FloatingHolder => "G84 floating tapping requires a floating or tension-compression holder and feed set to RPM times pitch.",
    }
}

impl Post<'_> {
    pub(super) fn tap(&mut self, down: &Motion, up: &Motion) -> Result<(), String> {
        let mode = LinuxCnc.tapping_mode(self.machine).ok_or(
            "the machine profile permits neither rigid G33.1 nor floating-holder G84 tapping",
        )?;
        let Some((rpm, output_rpm, SpindleDirection::Cw)) = self.spindle else {
            return Err("right-hand tapping needs a running clockwise spindle".into());
        };
        let combined = self.checked_motion_bounds(down, self.position, self.motion_bounds)?;
        let Curve::Line {
            start: entry,
            end: depth,
        } = down.curve
        else {
            return Err("tapping motion must be a vertical line".into());
        };
        if entry[..2] != depth[..2] || depth[2] >= entry[2] {
            return Err("tapping motion must go straight down".into());
        }
        if up.kind != MoveKind::Tap
            || up.operation != down.operation
            || up.tool != down.tool
            || !matches!(up.curve, Curve::Line { start, end } if start == depth && end == entry)
            || up.feed_mm_min != down.feed_mm_min
        {
            return Err("tapping return must reverse its tapping motion exactly".into());
        }
        let feed = down.feed_mm_min.ok_or("tapping requires a feed")?;
        let (rate_word, expected_feed) = self.precision.tap_rate(feed, rpm)?;
        let restore_blending = self.options.path_mode == PathMode::Blend;
        if restore_blending {
            // Reach the entry point exactly before synchronized axial motion.
            self.block("G61");
        }
        let words = match mode {
            TappingMode::Rigid => {
                if self.rigid_taps == 0 {
                    self.comment(operator_note(mode));
                }
                let depth = self.precision.coordinate.word('Z', depth[2])?;
                format!("G33.1 {depth} {rate_word}")
            }
            TappingMode::FloatingHolder => {
                if self.floating_taps == 0 {
                    self.comment(operator_note(mode));
                }
                if self.plane != Plane::Xy {
                    self.block("G17");
                    self.plane = Plane::Xy;
                }
                self.block("G99");
                let words = self.words("ZRP", &[depth[2], self.position[2], 0.])?;
                format!("G84 {} {rate_word}", words.join(" "))
            }
        };
        let block = self.numbered(&words);
        let units = self.precision.unit_code();
        let source = format!("{units} G17 G90 G94 G99\nM3 S{output_rpm}\n{block}\nG80\nM2\n");
        let decoded = interpret(
            &source,
            &MachineConfig {
                initial_machine_xyz: self.position,
                ..MachineConfig::default()
            },
        );
        if let Some(problem) = decoded
            .diagnostics
            .iter()
            .find(|d| d.severity == Severity::Error)
        {
            return Err(format!("tapping block readback: {}", problem.message));
        }
        let cuts: Vec<_> = decoded
            .segments
            .iter()
            .filter(|segment| segment.is_feed())
            .collect();
        let [cut, return_cut] = cuts.as_slice() else {
            return Err("tapping block did not decode as a feed cut and return".into());
        };
        let position_tolerance = self.machine.tolerance_mm;
        if distance(cut.start_machine, entry) > position_tolerance
            || distance(cut.end_machine, depth) > position_tolerance
            || distance(return_cut.end_machine, entry) > position_tolerance
            || cut.end_machine != return_cut.start_machine
            || cut.spindle_direction != ReadbackSpindle::Cw
            || return_cut.spindle_direction != ReadbackSpindle::Ccw
            || decoded
                .segments
                .iter()
                .filter(|segment| !segment.is_feed())
                .any(|segment| {
                    // G84 can establish the rounded R plane and includes a zero dwell.
                    mode != TappingMode::FloatingHolder
                        || match segment.dwell_seconds {
                            Some(seconds) => seconds != 0.,
                            None => {
                                [segment.start_machine, segment.end_machine]
                                    .iter()
                                    .any(|point| {
                                        point[..2] != self.position[..2]
                                            || distance(*point, self.position) > position_tolerance
                                    })
                            }
                        }
                })
            || [cut, return_cut]
                .iter()
                .any(|segment| segment.feed_mm_min != Some(expected_feed))
        {
            return Err(
                "posted tapping depth, return or feed exceeds limits or output precision".into(),
            );
        }
        self.motion_bounds = Some(combined);
        self.position = return_cut.end_machine;
        let cycle_line = self.lines.len() + 1;
        self.lines.push(block);
        // The controller executes both planned strokes on the cycle's source line.
        self.motion_lines.extend((0..2).map(|_| MotionLines {
            first: cycle_line,
            last: cycle_line,
            stationary: false,
        }));
        self.readback_blocks += 1;
        self.motions += 2;
        match mode {
            TappingMode::Rigid => self.rigid_taps += 1,
            TappingMode::FloatingHolder => {
                self.block("G80");
                self.floating_taps += 1;
            }
        }
        if restore_blending {
            self.restore_path_control();
        }
        Ok(())
    }
}
