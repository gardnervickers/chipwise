//! Joint-mode G93. Each emitted block still starts and ends at rest.
//! LinuxCNC 2.9 tpSetupTangent excludes motion of ABC or UVW, even in G61.
use super::*;

fn cut(motion: &TcpMove) -> bool {
    motion.motion == TcpMotion::Linear
        && motion.semantic == MoveKind::Cut
        && matches!(motion.feed, Feed::PerMinute(_))
        && !motion.flags.rewind
        && !motion.flags.singular_hold
        && !motion.flags.setup_withdrawal
        && motion.stations.is_empty()
        && motion.tag.as_ref().is_none_or(|t| {
            t.wear.is_none() && !t.chip_clearance && t.compensation == CompensationSide::Off
        })
}

impl<'a> Writer<'a> {
    pub(super) fn turning_rate(
        &mut self,
        motion: &TcpMove,
        from: Joints,
        to: Joints,
        nominal: f64,
        share: f64,
        gauge: f64,
    ) -> Result<Rate, Error> {
        let seconds = pivot::exact_stop_seconds(
            self.plan.kin.as_ref(),
            from,
            to,
            nominal,
            gauge,
            motion
                .tip_feed_mm_min()
                .ok_or_else(|| self.bad("Missing pivot feed"))?,
        )
        .ok_or_else(|| self.bad("Invalid turning feed or rotary geometry"))?;
        if !(nominal > 0.0 && seconds.is_finite() && seconds > 0.0) {
            return Err(self.bad("A turning feed move has no positive duration"));
        }
        // Round F down, never up: a block at a joint's rate limit
        // must not be told to finish sooner than it can. A vanishing
        // block, such as the join where a cut rides onto the part,
        // takes at least the shortest time the F word can say.
        let scale = 10_f64.powi(self.feed.decimals as i32);
        let per_minute = ((60.0 / seconds).min(MAX_INVERSE_PER_MINUTE) * scale).floor() / scale;
        if per_minute <= 0.0 {
            return Err(self.bad("A turning block is too slow for the inverse-time feed word"));
        }
        // Measured against the lowered move's exact-stop time, which
        // the plan's cycle time sums.
        self.plan.posted.checks.pivot_stop_s += 60.0 / per_minute - share;
        Ok(Rate::Inverse {
            per_minute,
            seconds: 60.0 / per_minute,
        })
    }

    /// Join only an arithmetic progression on the *written* grids.
    /// A single linear interpolation then visits every original point
    /// in order, at equal fractions. Each source must already fit one
    /// G93 block. A run ends at any change of step, tag or machining state.
    pub(super) fn turning_run(
        &mut self,
        item: usize,
        end: usize,
        first: &'a TcpMove,
    ) -> Result<Option<(usize, Lines)>, Error> {
        if self.wear_active.is_some()
            || !cut(first)
            || item + 1 >= end
            || abc(first.from) == abc(first.to)
        {
            return Ok(None);
        }
        let gauge = self.gauge(first)?;
        let point = |q| self.plan.frame.work_point(xyz(q));
        let command = |q| {
            let p = pivot::carriage(self.plan.kin.as_ref(), point(q), abc(q), gauge);
            Ok::<_, Error>(joints(
                grid(self.linear, p).map_err(|e| self.bad(e))?,
                grid(self.rotary, abc(q)).map_err(|e| self.bad(e))?,
            ))
        };
        // Word magnitudes are at most 1e6, with at most nine decimals.
        // Recovered ticks and differences fit exactly in signed 64 bits.
        let ticks = |q: Joints| -> [i64; 6] {
            std::array::from_fn(|i| {
                let format = if i < 3 { self.linear } else { self.rotary };
                (q[i] * 10f64.powi(format.decimals as i32)).round() as i64
            })
        };
        let start = command(first.from)?;
        let mut last = start;
        let mut a = ticks(start);
        let mut prior = first.from;
        let mut increment = None;
        let mut nominal = 0_f64;
        let mut planned = 0.;
        let mut count = 0;
        for entry in &self.request.lowered.items[item..end] {
            let LoweredItem::Move(m) = entry else { break };
            if !cut(m)
                || m.op != first.op
                || m.tool != first.tool
                || m.from != prior
                || m.feed != first.feed
                || m.spindle_rpm != first.spindle_rpm
                || m.tag != first.tag
                || m.duration_s <= 0.
                || !m.duration_s.is_finite()
            {
                break;
            }
            let tips = [point(m.from), point(m.to)];
            if pivot::chord_bound(self.request.machine, gauge, tips, [abc(m.from), abc(m.to)])
                > self.plan.posted.checks.linearization_mm
            {
                break;
            }
            let next = command(m.to)?;
            let b = ticks(next);
            let delta: [i64; 6] = std::array::from_fn(|i| b[i] - a[i]);
            if abc(next) == abc(last) || *increment.get_or_insert(delta) != delta {
                break;
            }
            a = b;
            prior = m.to;
            last = next;
            nominal = nominal.max(m.duration_s);
            planned += m.achievable_duration_s();
            count += 1;
        }
        if count < 2 {
            return Ok(None);
        }
        self.prepare(first)?;
        if self.angles != abc(start) {
            return Ok(None);
        }
        // Progress is uniform in joint space. Capping its peak by the
        // slowest source protects every leg's velocity-only time.
        let rate = self.turning_rate(first, start, last, nominal * count as f64, planned, gauge)?;
        let mut words = vec!["G1".to_string()];
        if xyz(last) != xyz(start) {
            self.linear_words(&mut words, xyz(last), [false; 3])?;
        }
        let axis = self.request.machine.rotaries()[0].name;
        words.push(self.rotary_word(axis, axis.index() - 3, last[axis.index()])?);
        self.feed_words(&mut words, rate)?;
        let line = self.block(words.join(" "))?;
        self.angles = abc(last);
        self.plan.pieces.push(Piece {
            line,
            move_index: self.move_index,
            index_steps: count,
            fraction: [0., 1.],
            rate,
            arc_plane: None,
            cycle_code: None,
            spline: None,
        });
        let lines = Lines {
            first: line,
            last: line,
        };
        for _ in 0..count {
            self.remember(self.plan.moves[self.move_index].1, Some(lines));
        }
        Ok(Some((count, lines)))
    }
}
