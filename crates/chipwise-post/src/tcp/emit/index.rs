//! A joint-mode controller can hold the carriage still throughout a table
//! index. Preserve the individual part-frame chords for clearance and replay.
use super::*;

impl<'a> Writer<'a> {
    pub(super) fn reposition(&mut self, mut moves: &'a [TcpMove]) -> Result<(), Error> {
        while let Some(first) = moves.first() {
            let count = self.index_steps(moves)?;
            if count < 2 {
                self.motion(first)?;
                moves = &moves[1..];
                continue;
            }
            let (turn, rest) = moves.split_at(count);
            for motion in turn {
                self.at = Some(At {
                    item: self.plan.moves[self.move_index].0,
                    motion,
                });
                self.prepare(motion)?;
            }
            let target = grid(self.rotary, abc(turn[count - 1].to)).map_err(|e| self.bad(e))?;
            let axis = &self.request.machine.rotaries()[0];
            let i = axis.name.index() - 3;
            let word = self.rotary_word(axis.name, i, target[i])?;
            let line = self.block(format!("G0 {word}"))?;
            self.angles = target;
            self.plan.pieces.push(Piece {
                line,
                move_index: self.move_index,
                index_steps: count,
                fraction: [0., 1.],
                rate: Rate::Rapid,
                arc_plane: None,
                cycle_code: None,
                spline: None,
            });
            let lines = Lines {
                first: line,
                last: line,
            };
            for motion in turn {
                self.remember(motion, Some(lines));
            }
            moves = rest;
        }
        Ok(())
    }

    /// Only join equal angular steps within a single reposition. Each step
    /// must already fit one G0 with no XYZ words. Wrapped addresses can
    /// change direction or lose winding when intermediates are removed.
    fn index_steps(&self, moves: &[TcpMove]) -> Result<usize, Error> {
        let first = &moves[0];
        let [axis] = self.request.machine.rotaries() else {
            return Ok(0);
        };
        let i = axis.name.index();
        let step = first.to[i] - first.from[i];
        if !self.plan.pivot
            || axis.side != chipwise_tools::RotarySide::Table
            || step == 0.
            || self.wear_active.is_some()
            || self
                .request
                .machine
                .machine()
                .rotary_axes()
                .iter()
                .any(|rotary| rotary.wrapped)
        {
            return Ok(0);
        }
        let gauge = self.gauge(first)?;
        // Project each tip back onto the carriage. A stationary axis can
        // straddle a rounding tie as the table turns. Use the same modal
        // rule as a straight rapid, anchored at the start of the entire
        // turn so sub-quantum changes can never accumulate unnoticed.
        let position = |j| {
            pivot::carriage(
                self.plan.kin.as_ref(),
                self.plan.frame.work_point(xyz(j)),
                abc(j),
                gauge,
            )
        };
        let anchor = position(first.from);
        let words = grid(self.linear, anchor).map_err(|e| self.bad(e))?;
        let mut previous = first.from;
        let mut count = 0;
        for motion in moves {
            if motion.tool != first.tool
                || motion.op != first.op
                || motion.from != previous
                || motion.motion != TcpMotion::Rapid
                || motion.feed != Feed::Rapid
                || motion.semantic != MoveKind::Link
                || motion.tag.is_some()
                || motion.flags.rewind
                || Curve::new(motion, self.plan.frame).is_some()
                || (motion.to[i] - first.from[i] - step * (count + 1) as f64).abs() > 1e-8
            {
                break;
            }
            let [from, to] = [motion.from, motion.to].map(|j| self.plan.frame.work_point(xyz(j)));
            let angles = [abc(motion.from), abc(motion.to)];
            let next = position(motion.to);
            let target = grid(self.linear, next).map_err(|e| self.bad(e))?;
            let held = held_axes(anchor, next, self.linear);
            if (0..3).any(|axis| target[axis] != words[axis] && !held[axis])
                || pivot::chord_bound(self.request.machine, gauge, [from, to], angles)
                    > self.plan.posted.checks.rapid_chord_mm
            {
                break;
            }
            count += 1;
            previous = motion.to;
        }
        Ok(count)
    }
}
