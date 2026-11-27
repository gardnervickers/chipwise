use super::*;

const PECK_BACKOFF_MM: f64 = 0.010 * MILLIMETERS_PER_INCH;
const MAX_CYCLE_MOVES: f64 = 100_000.0;

#[derive(Clone, Copy)]
pub(super) struct Cycle {
    code: u16,
    initial_depth_word: f64,
    r_word: f64,
    depth_word: f64,
    q_word: Option<f64>,
}

impl Interpreter<'_> {
    pub(super) fn run_cycle(
        &mut self,
        block: &Block,
        code: u16,
        line: usize,
    ) -> Result<(), Problem> {
        if self.inverse_time {
            return Err(Problem::invalid(
                "G93 inverse-time feed is unsupported for canned cycles",
            ));
        }
        if self.feed_mm_min == 0.0 {
            return Err(Problem::new(
                "feed_zero",
                "Canned cycle requires a positive feed rate",
            ));
        }
        if code == 840
            && (self.spindle_direction != SpindleDirection::Cw || self.spindle_rpm == 0.0)
        {
            return Err(Problem::new(
                "invalid_tapping_spindle",
                "G84 requires a running clockwise spindle",
            ));
        }
        let [a, b, depth_axis] = plane_axes(self.plane);
        let axes = block.axes();
        let sticky = self.cycle.filter(|cycle| cycle.code == code);
        let old_depth = self.work(self.xyz)?[depth_axis];
        // LinuxCNC retains the original numerical coordinate in program units
        // until an intervening non-cycle motion, like the other sticky words.
        let initial_depth_word = self
            .cycle
            .map_or(old_depth / self.scale(), |cycle| cycle.initial_depth_word);
        let initial_depth_mm = finite(initial_depth_word * self.scale())?;
        let state = Cycle {
            code,
            initial_depth_word,
            r_word: required(
                block.word(b'R').or(sticky.map(|cycle| cycle.r_word)),
                "A new canned cycle requires R",
            )?,
            depth_word: required(
                axes[depth_axis].or(sticky.map(|cycle| cycle.depth_word)),
                "A new canned cycle requires the drilling-axis depth",
            )?,
            q_word: block.word(b'Q').or(sticky.and_then(|cycle| cycle.q_word)),
        };
        let repeats = whole_number(block.word(b'L').unwrap_or(1.0), "Cycle repeat L")?;
        if repeats == 0 {
            return Err(Problem::invalid("Cycle repeat L must be positive"));
        }
        let mut r = finite(state.r_word * self.scale())?;
        let mut bottom = finite(state.depth_word * self.scale())?;
        if self.incremental {
            r = finite(initial_depth_mm + r)?;
            bottom = finite(r + bottom)?;
        }
        if bottom > r {
            return Err(Problem::invalid(
                "Canned cycle R plane is below the drilling depth",
            ));
        }
        let clear = if self.retract_to_initial {
            initial_depth_mm.max(r)
        } else {
            r
        };
        let dwell = match code {
            820 | 890 => required(
                block
                    .word(b'P')
                    .or(sticky.map(|_| self.cycle_dwell_seconds)),
                "G82/G89 require P dwell seconds",
            )?,
            840 => block.word(b'P').unwrap_or(self.cycle_dwell_seconds),
            _ => 0.0,
        };
        nonnegative(dwell, "Cycle dwell P")?;
        let peck = if matches!(code, 730 | 830) {
            let q = required(state.q_word, "G73/G83 require positive peck depth Q")? * self.scale();
            if q <= 0.0 {
                return Err(Problem::invalid("G73/G83 require positive peck depth Q"));
            }
            Some(finite(q)?)
        } else {
            None
        };
        let pecks = peck.map_or(1.0, |q| ((r - bottom) / q).ceil().max(1.0));
        if f64::from(repeats) * (6.0 + pecks * 3.0) > MAX_CYCLE_MOVES {
            return Err(Problem::new(
                "expansion_limit",
                "Canned cycle expansion limit exceeded",
            ));
        }

        // LinuxCNC's preliminary traverse uses the current drilling-axis height
        // on the first repetition when it is above R. Otherwise it traverses
        // to the hole at the selected clearance level.
        let first_depth = if initial_depth_mm < r {
            self.cycle_axis(depth_axis, r, false, code, line)?;
            r
        } else {
            old_depth
        };
        let machine_clear = finite(clear + self.offset()?[depth_axis])?;
        for repeat in 0..repeats {
            let mut lateral = self.xyz;
            let target = self.target(axes, false)?;
            lateral[a] = target[a];
            lateral[b] = target[b];
            if repeat != 0 || first_depth <= r {
                lateral[depth_axis] = machine_clear;
            }
            self.linear(lateral, None, Some(code), line)?;
            self.cycle_axis(depth_axis, r, false, code, line)?;

            if let Some(q) = peck {
                let mut depth = r;
                for _ in 0..pecks as u32 {
                    let next = finite(depth - q)?;
                    if next >= depth && depth > bottom {
                        return Err(numeric_error());
                    }
                    if next <= bottom {
                        break;
                    }
                    depth = next;
                    self.cycle_axis(depth_axis, depth, true, code, line)?;
                    if code == 830 {
                        self.cycle_axis(depth_axis, r, false, code, line)?;
                    }
                    self.cycle_axis(
                        depth_axis,
                        finite(depth + PECK_BACKOFF_MM)?,
                        false,
                        code,
                        line,
                    )?;
                }
            }
            self.cycle_axis(depth_axis, bottom, true, code, line)?;
            match code {
                820 => self.dwell(dwell, Some(code), line)?,
                840 => {
                    self.tap_spindle(SpindleDirection::Ccw, line);
                    self.dwell(dwell, Some(code), line)?;
                    self.cycle_axis(depth_axis, clear, true, code, line)?;
                    self.tap_spindle(SpindleDirection::Cw, line);
                }
                850 => self.cycle_axis(depth_axis, r, true, code, line)?,
                890 => {
                    self.dwell(dwell, Some(code), line)?;
                    self.cycle_axis(depth_axis, clear, true, code, line)?;
                }
                _ => {}
            }
            self.cycle_axis(depth_axis, clear, false, code, line)?;
        }
        self.cycle = Some(state);
        if matches!(code, 820 | 840 | 890) {
            self.cycle_dwell_seconds = dwell;
        }
        Ok(())
    }

    fn cycle_axis(
        &mut self,
        axis: usize,
        work: f64,
        feed: bool,
        code: u16,
        line: usize,
    ) -> Result<(), Problem> {
        let mut target = self.xyz;
        target[axis] = finite(work + self.offset()?[axis])?;
        self.linear(target, feed.then_some(self.feed_mm_min), Some(code), line)
    }

    fn tap_spindle(&mut self, direction: SpindleDirection, line: usize) {
        self.spindle_direction = SpindleDirection::Off;
        self.spindle_event(line, "G84");
        self.spindle_direction = direction;
        self.spindle_event(line, "G84");
    }
}
