//! Choose an equivalent canned cycle or keep the planned expanded moves.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use chipwise_gcode::contract::{MachineConfig, Plane};
use chipwise_kinematics::{LoweredCycle, TcpMotion, TcpMove, norm, sub};
use chipwise_toolpath::{CycleKind, Feed, MoveKind, SpindleDirection};

use super::{
    At, DecodedDirection, Piece, Rate, SYNC_PITCH_FORMAT, Writer, XYZ, abc, grid, joints,
    plane_axes, plane_word, xyz,
};
use crate::tcp::{Error, Lines, curve::principal};

struct CannedHole {
    cycle: String,
    retract: Option<String>,
    cancel: bool,
}

impl<'a> Writer<'a> {
    pub(super) fn cycle(
        &mut self,
        cycle: &'a LoweredCycle,
        spindle: Option<(f64, SpindleDirection)>,
    ) -> Result<(), Error> {
        if let Some((code, blocks)) = self.canned(cycle, spindle) {
            self.prepare(&cycle.expanded[0])?;
            let mut moves = cycle.expanded.iter().enumerate().peekable();
            for (hole_index, hole) in blocks.into_iter().enumerate() {
                let line = self.block(hole.cycle)?;
                if hole.cancel {
                    self.block("G80")?;
                }
                let retract_line = hole.retract.map(|block| self.block(block)).transpose()?;
                if matches!(code, "G82" | "G84" | "G89") {
                    self.plan
                        .dwells
                        .push((line, cycle.cycle.dwell_s.unwrap_or_default()));
                }
                if code == "G84" {
                    self.expect_tap_reversals(line, code);
                }
                while let Some((i, motion)) =
                    moves.next_if(|(_, m)| m.source.index as usize == hole_index)
                {
                    let explicit_return =
                        retract_line.filter(|_| last_hole_leg(&cycle.expanded, i));
                    let line = explicit_return.unwrap_or(line);
                    self.remember_cycle_leg(
                        motion,
                        line,
                        explicit_return.is_none().then_some(code),
                    )?;
                }
            }
            self.plan.posted.checks.cycles += 1;
        } else if cycle.cycle.kind == CycleKind::RigidTap
            && self.desc.synchronized_z_tap
            && !self.plan.multi
        {
            self.rigid_tap(cycle, spindle)?;
            self.plan.posted.checks.cycles += 1;
        } else {
            if matches!(cycle.cycle.kind, CycleKind::RigidTap | CycleKind::FineBore) {
                return Err(self.bad("This cycle requires a controller-supported synchronized or oriented spindle command"));
            }
            for (i, motion) in cycle.expanded.iter().enumerate() {
                self.motion(motion)?;
                if cycle_bottom(&cycle.expanded, i) {
                    if let Some(seconds) = cycle.cycle.dwell_s {
                        self.dwell(seconds)?;
                    }
                    if cycle.cycle.kind == CycleKind::BoreStop {
                        self.spindle_stop()?;
                    }
                }
                if cycle.cycle.kind == CycleKind::BoreStop
                    && cycle
                        .expanded
                        .get(i + 1)
                        .is_none_or(|next| next.source.index != motion.source.index)
                    && let Some((rpm, direction)) = spindle
                {
                    self.spindle(rpm, direction)?;
                }
            }
            self.plan.posted.checks.expanded_cycles += 1;
        }
        Ok(())
    }

    fn remember_cycle_leg(
        &mut self,
        motion: &'a TcpMove,
        line: usize,
        code: Option<&'static str>,
    ) -> Result<(), Error> {
        self.at = Some(At {
            item: self.plan.moves[self.move_index].0,
            motion,
        });
        self.prepare(motion)?;
        let rate = self.rate(motion, None)?;
        self.plan.pieces.push(Piece {
            line,
            move_index: self.move_index,
            index_steps: 1,
            fraction: [0.0, 1.0],
            rate,
            arc_plane: None,
            cycle_code: code,
            spline: None,
        });
        self.remember(
            motion,
            Some(Lines {
                first: line,
                last: line,
            }),
        );
        Ok(())
    }

    fn expect_tap_reversals(&mut self, line: usize, code: &str) {
        for direction in [
            DecodedDirection::Off,
            DecodedDirection::Ccw,
            DecodedDirection::Off,
            DecodedDirection::Cw,
        ] {
            self.expect_spindle(line, code, None, Some(direction));
        }
    }

    fn rigid_tap(
        &mut self,
        cycle: &'a LoweredCycle,
        spindle: Option<(f64, SpindleDirection)>,
    ) -> Result<(), Error> {
        let code = "G33.1";
        let axis = self.plan.frame.work_vector(cycle.axis.get().to_array());
        if !self.request.machine.machine().rigid_tapping
            || principal(axis, &[Plane::Xy]) != Some((Plane::Xy, 1.0))
            || cycle.expanded.is_empty()
        {
            return Err(
                self.bad("G33.1 requires a rigid-tapping profile and a positive Z tool axis")
            );
        }
        let (Some((rpm, SpindleDirection::Cw)), Some(pitch)) = (spindle, cycle.cycle.pitch) else {
            return Err(self.bad("G33.1 requires a clockwise spindle, feed and thread pitch"));
        };
        let rounded_rpm = self.feed.rounded(rpm).map_err(|e| self.bad(e))?;
        // K is distance per revolution. Keep enough digits to reproduce the
        // nominal feed when readback multiplies it by the posted spindle speed.
        let rounded_pitch = SYNC_PITCH_FORMAT.rounded(pitch).map_err(|e| self.bad(e))?;
        let feed_matches = match cycle.cycle.feed {
            Feed::PerRevolution(feed) => feed == pitch,
            Feed::PerMinute(feed) => {
                ((rounded_rpm * rounded_pitch) - feed).abs() <= self.plan.feed_epsilon
            }
            Feed::Rapid => false,
        };
        if rounded_pitch <= 0.0 || !feed_matches {
            return Err(
                self.bad("G33.1 feed must match the posted spindle speed times thread pitch")
            );
        }
        let pitch_word = SYNC_PITCH_FORMAT
            .word('K', pitch)
            .map_err(|e| self.bad(e))?;

        for hole in cycle
            .expanded
            .chunk_by(|a, b| a.source.index == b.source.index)
        {
            let lead = hole
                .iter()
                .take_while(|motion| motion.motion == TcpMotion::Rapid)
                .count();
            let [down, up, retract @ ..] = &hole[lead..] else {
                return Err(self.bad("G33.1 requires a feed down and a synchronized withdrawal"));
            };
            if down.motion != TcpMotion::Linear
                || up.motion != TcpMotion::Linear
                || down.semantic != MoveKind::Plunge
                || up.semantic != MoveKind::Retract
                || down.feed != cycle.cycle.feed
                || up.feed != cycle.cycle.feed
                || down.from != up.to
                || down.to != up.from
                || down.tool != up.tool
                || retract
                    .iter()
                    .any(|motion| motion.motion != TcpMotion::Rapid)
            {
                return Err(self.bad("G33.1 legs differ from the synchronized cycle"));
            }

            let from = grid(self.linear, self.plan.frame.work_point(xyz(down.from)))
                .map_err(|e| self.bad(e))?;
            let to = grid(self.linear, self.plan.frame.work_point(xyz(down.to)))
                .map_err(|e| self.bad(e))?;
            if from[..2] != to[..2] || to[2] >= from[2] {
                return Err(self.bad("G33.1 travel must be straight down along Z"));
            }
            for rapid in &hole[..lead] {
                self.motion(rapid)?;
            }
            self.prepare(down)?;
            let depth_word = self.linear.word('Z', to[2]).map_err(|e| self.bad(e))?;
            let line = self.block(format!("G94 {code} {depth_word} {pitch_word}"))?;
            self.block("G80")?;
            self.expect_tap_reversals(line, code);
            self.remember_cycle_leg(down, line, Some(code))?;
            self.remember_cycle_leg(up, line, Some(code))?;
            self.plan.line_warnings.push((
                line,
                "G33.1 reversal overtravel requires controller and setup data.".into(),
            ));

            for rapid in retract {
                self.motion(rapid)?;
            }
        }
        Ok(())
    }

    fn canned(
        &self,
        cycle: &LoweredCycle,
        spindle: Option<(f64, SpindleDirection)>,
    ) -> Option<(&'static str, Vec<CannedHole>)> {
        use chipwise_gcode::linuxcnc::PECK_BACKOFF_MM;
        // Pivot posts write the expanded legs through the kinematics.
        if self.plan.pivot {
            return None;
        }
        let intent = cycle.cycle;
        let canned_cycles = self
            .request
            .machine
            .machine()
            .additional_fields
            .get("canned_cycles")
            .and_then(|value| value.as_bool())
            .unwrap_or(true);
        if !canned_cycles
            || !self.desc.cycles.contains(&intent.kind)
            || cycle.holes.is_empty()
            || cycle.expanded.is_empty()
        {
            return None;
        }
        let rate = match intent.feed {
            Feed::PerMinute(feed) => Rate::Linear(if intent.kind == CycleKind::RigidTap {
                feed
            } else {
                super::shop_units(feed)
            }),
            Feed::PerRevolution(feed)
                if intent.kind == CycleKind::RigidTap && self.desc.per_rev =>
            {
                Rate::PerRev {
                    feed,
                    rpm: spindle?.0,
                }
            }
            _ => return None,
        };
        let first = cycle.expanded.first()?;
        if cycle.expanded.iter().any(|m| {
            abc(m.from) != abc(cycle.rotaries)
                || abc(m.to) != abc(cycle.rotaries)
                || m.tool != first.tool
                || m.op != first.op
                || !matches!(m.motion, TcpMotion::Rapid | TcpMotion::Linear)
                || (m.motion == TcpMotion::Linear && m.feed != intent.feed)
        }) {
            return None;
        }
        let planes = if self.plan.multi {
            self.desc.tcp_cycle_planes
        } else {
            &[Plane::Xy, Plane::Zx, Plane::Yz]
        };
        let (plane, sign) = principal(
            self.plan.frame.work_vector(cycle.axis.get().to_array()),
            planes,
        )?;
        let physical_axis = self
            .plan
            .kin
            .forward(joints([0.0; 3], abc(first.from)))
            .axis;
        if sign < 0.0 || principal(physical_axis, &[plane]) != Some((plane, 1.0)) {
            return None;
        }
        let [_, _, w] = plane_axes(plane);
        let code = match intent.kind {
            CycleKind::Drill => "G81",
            CycleKind::Dwell => "G82",
            CycleKind::Peck
                if intent.reentry == Some(PECK_BACKOFF_MM) && intent.peck? >= PECK_BACKOFF_MM =>
            {
                "G83"
            }
            CycleKind::ChipBreak if intent.lift == Some(PECK_BACKOFF_MM) => "G73",
            CycleKind::RigidTap
                if self.request.machine.machine().rigid_tapping
                    && spindle.is_some_and(|(rpm, dir)| {
                        dir == SpindleDirection::Cw
                            && intent.pitch.is_some_and(|pitch| match intent.feed {
                                Feed::PerMinute(feed) => {
                                    (feed - rpm * pitch).abs() <= self.plan.feed_epsilon
                                }
                                Feed::PerRevolution(feed) => feed == pitch,
                                Feed::Rapid => false,
                            })
                    }) =>
            {
                "G84"
            }
            CycleKind::Bore => "G85",
            CycleKind::BoreDwell => "G89",
            _ => return None,
        };
        if intent.dwell_s.is_some() && !matches!(code, "G82" | "G84" | "G89") {
            return None;
        }
        let mut blocks = Vec::new();
        let mut depth_at_start = self.plan.frame.work_point(xyz(first.from))[w];
        for hole in &cycle.holes {
            let top = self.plan.frame.work_point(hole.top.to_array());
            let return_depth = top[w] + hole.retract;
            let mut bottom = top;
            bottom[w] -= hole.depth;
            // G84 feeds back to its return plane. Select R and program any
            // remaining clearance travel as a separate lowered rapid.
            let explicit_return = code == "G84" && hole.retract != 0.0;
            let mut words = vec![
                plane_word(plane).into(),
                if hole.retract == 0.0 || explicit_return {
                    "G99"
                } else {
                    "G98"
                }
                .into(),
                code.into(),
            ];
            if hole.retract != 0.0 && (return_depth - depth_at_start).abs() > 1e-8 {
                return None;
            }
            self.coordinates(&mut words, XYZ, bottom, self.linear)
                .ok()?;
            words.push(self.linear.word('R', top[w]).ok()?);
            if matches!(code, "G82" | "G84" | "G89") {
                words.push(
                    self.feed
                        .word('P', intent.dwell_s.unwrap_or_default())
                        .ok()?,
                );
            }
            if matches!(code, "G73" | "G83") {
                let q = intent.peck?;
                let rounded_q = self.linear.rounded(q).ok()?;
                let rounded_depth =
                    self.linear.rounded(top[w]).ok()? - self.linear.rounded(bottom[w]).ok()?;
                // Ignore decimal reconstruction noise when a rounded peck
                // lands at the bottom. The actual depth and Q are distinct
                // grid values, so a material difference exceeds this pad.
                if rounded_q <= 0.0
                    || (hole.depth / q).ceil() != ((rounded_depth - 1e-9) / rounded_q).ceil()
                {
                    return None;
                }
                words.push(self.linear.word('Q', q).ok()?);
            }
            self.feed_words(&mut words, rate).ok()?;
            let retract = if explicit_return {
                let mut words = vec!["G0".into()];
                let mut at_return = top;
                at_return[w] = return_depth;
                self.coordinates(&mut words, XYZ, at_return, self.linear)
                    .ok()?;
                Some(words.join(" "))
            } else {
                None
            };
            blocks.push(CannedHole {
                cycle: words.join(" "),
                retract,
                cancel: true,
            });
            depth_at_start = return_depth;
        }
        // A G81 at a common R and depth can stay active for the rest
        // of this cycle. Never bridge an explicit retract or a toolpath.
        // Leave TCP feeds explicit for individual joint-rate limiting.
        if code == "G81" && blocks.len() > 1 {
            let [u, v, _] = plane_axes(plane);
            for i in 1..blocks.len() {
                let prev = &cycle.holes[i - 1];
                let hole = &cycle.holes[i];
                let previous = self.plan.frame.work_point(prev.top.to_array());
                let top = self.plan.frame.work_point(hole.top.to_array());
                if hole.retract != prev.retract
                    || hole.depth != prev.depth
                    || (top[w] - previous[w]).abs() > 1e-9
                {
                    continue;
                }
                let mut words = vec![
                    self.linear.word(XYZ[u].into(), top[u]).ok()?,
                    self.linear.word(XYZ[v].into(), top[v]).ok()?,
                ];
                if self.plan.multi {
                    self.feed_words(&mut words, rate).ok()?;
                }
                blocks[i - 1].cancel = false;
                blocks[i].cycle = words.join(" ");
            }
        }
        self.cycle_matches_expansion(cycle, &blocks, spindle)
            .then_some((code, blocks))
    }

    // Compare quantized controller pecks and returns before choosing the
    // compact form. In particular, rounding Q can add or remove a peck.
    fn cycle_matches_expansion(
        &self,
        cycle: &LoweredCycle,
        blocks: &[CannedHole],
        spindle: Option<(f64, SpindleDirection)>,
    ) -> bool {
        use chipwise_gcode::linuxcnc::interpret;
        let Some(first) = cycle.expanded.first() else {
            return false;
        };
        let frame = self.plan.frame;
        let Ok(initial_machine_xyz) = grid(self.linear, frame.work_point(xyz(first.from))) else {
            return false;
        };
        let config = MachineConfig {
            initial_machine_xyz,
            tcp_cycles: self.plan.posted.machine_config.tcp_cycles,
            ..MachineConfig::default()
        };
        let mut source = String::new();
        if let Some((rpm, direction)) = spindle {
            let word = if direction == SpindleDirection::Cw {
                "M3"
            } else {
                "M4"
            };
            let Ok(speed) = self.feed.word('S', rpm) else {
                return false;
            };
            source.push_str(&format!("{speed} {word}\n"));
        }
        let mut line = source.lines().count() + 1;
        let mut lines = Vec::with_capacity(blocks.len());
        for hole in blocks {
            source.push_str(&hole.cycle);
            source.push('\n');
            if hole.cancel {
                source.push_str("G80\n");
            }
            let retract_line = hole.retract.as_ref().map(|block| {
                source.push_str(block);
                source.push('\n');
                line + 2
            });
            lines.push((line, retract_line));
            line += 1 + usize::from(hole.cancel) + usize::from(retract_line.is_some());
        }
        let decoded = interpret(&source, &config);
        if !decoded.diagnostics.is_empty() {
            return false;
        }
        let mut motions = decoded.segments.iter().filter(|s| !s.is_dwell());
        let tolerance = self.plan.posted.checks.rounding_mm * 0.45;
        for (i, motion) in cycle.expanded.iter().enumerate() {
            let Some(&(cycle_line, retract_line)) = lines.get(motion.source.index as usize) else {
                return false;
            };
            let line = retract_line
                .filter(|_| last_hole_leg(&cycle.expanded, i))
                .unwrap_or(cycle_line);
            if motions.next().is_none_or(|s| {
                s.line != line
                    || s.is_rapid() != (motion.motion == TcpMotion::Rapid)
                    || norm(sub(s.start_work, frame.work_point(xyz(motion.from)))) > tolerance
                    || norm(sub(s.end_work, frame.work_point(xyz(motion.to)))) > tolerance
            }) {
                return false;
            }
        }
        motions.next().is_none()
    }
}

fn last_hole_leg(moves: &[TcpMove], i: usize) -> bool {
    moves
        .get(i + 1)
        .is_none_or(|next| next.source.index != moves[i].source.index)
}

fn cycle_bottom(moves: &[TcpMove], index: usize) -> bool {
    let motion = &moves[index];
    motion.semantic == MoveKind::Plunge
        && !moves[index + 1..]
            .iter()
            .take_while(|m| m.source.index == motion.source.index)
            .any(|m| m.semantic == MoveKind::Plunge)
}
