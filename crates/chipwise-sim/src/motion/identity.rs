//! Ordered commanded geometry and its clock. The geometric parameter in
//! JointMove::pose is independent of the timing law in JointMove::time_at.
//! Keep both for delivery. A proof over all parameters needs only the former.

use super::*;
use sha2::{Digest, Sha256};

type Key = [u8; 32];

impl MotionProgram {
    /// The ordered geometric commands, and separately their time laws.
    /// Callers must additionally bind the actual machine, tool table,
    /// incoming material, program identity and any other inputs they read.
    #[doc(hidden)]
    pub fn stock_keys(&self, canceled: &AtomicBool) -> Option<(Key, Key)> {
        let mut geometry = Sha256::new();
        let mut clock = Sha256::new();
        // Feed the digests in blocks rather than a digest update per scalar.
        let mut path = Vec::with_capacity(256 * 256);
        let mut times = Vec::with_capacity(64 * 256);
        for chunk in self.moves.chunks(256) {
            if canceled.load(Ordering::Relaxed) {
                return None;
            }
            path.clear();
            times.clear();
            for m in chunk {
                m.write_identity(&mut path, &mut times)?;
            }
            geometry.update(&path);
            clock.update(&times);
        }
        Some((geometry.finalize().into(), clock.finalize().into()))
    }
}

impl JointMove {
    fn write_identity(&self, path: &mut Vec<u8>, times: &mut Vec<u8>) -> Option<()> {
        // Destructure exhaustively. Every new command attribute must be
        // assigned to the appropriate stream. Fixed-width values retain
        // signed zero. Tags distinguish absent values and enum variants.
        let Self {
            kind,
            interp,
            from,
            to,
            gauge_length,
            feed,
            spindle_rpm,
            tool,
            op,
            source,
            semantic,
            controller_compensated,
            chip_clearance,
            blend_mm,
            line,
            t0,
            t1,
            profile,
        } = *self;
        if !(t0.is_finite() && t1.is_finite() && t0 <= t1) {
            return None;
        }
        match kind {
            MoveKind::Rapid => path.push(0),
            MoveKind::Linear => path.push(1),
            MoveKind::Arc {
                center,
                normal,
                sweep,
            } => {
                path.push(2);
                for x in center.into_iter().chain(normal).chain([sweep]) {
                    path.extend(x.to_le_bytes());
                }
            }
            MoveKind::Spline(Cubic { controls_work }) => {
                path.push(3);
                for p in controls_work {
                    for x in p {
                        path.extend(x.to_le_bytes());
                    }
                }
            }
        }
        path.extend([
            interp as u8,
            semantic.map_or(0, |s| s as u8 + 1),
            controller_compensated as u8,
            chip_clearance as u8,
        ]);
        for x in from.into_iter().chain(to).chain([gauge_length, blend_mm]) {
            path.extend(x.to_le_bytes());
        }
        for index in [tool, op] {
            path.push(index.is_some() as u8);
            if let Some(i) = index {
                path.extend((i as u64).to_le_bytes());
            }
        }
        path.extend((line as u64).to_le_bytes());
        path.push(source.is_some() as u8);
        if let Some(MoveSource { span, index }) = source {
            path.extend(span.to_le_bytes());
            path.extend(index.to_le_bytes());
        }
        path.push(spindle_rpm.is_some() as u8);
        if let Some(speed) = spindle_rpm {
            path.extend(speed.to_le_bytes());
        }
        let (mode, rate) = match feed {
            None => (0, 0.),
            Some(Feed::PerMin(f)) => (1, f),
            Some(Feed::PerRev(f)) => (2, f),
            Some(Feed::InverseTime(f)) => (3, f),
        };
        // Positive programmed feed is an authorization input to landing.
        let eligible = rate.is_finite() && rate > 0.;
        path.extend([mode, eligible as u8]);
        if controller_compensated || blend_mm != 0. {
            path.extend(rate.to_le_bytes());
        }
        for x in [rate, t0, t1] {
            times.extend(x.to_le_bytes());
        }
        match profile {
            Profile::Linear { duration } => {
                times.push(0);
                times.extend(duration.to_le_bytes());
            }
            Profile::Trapezoid {
                acceleration,
                ramp_fraction,
                peak_speed,
                duration,
            } => {
                times.push(1);
                for x in [acceleration, ramp_fraction, peak_speed, duration] {
                    times.extend(x.to_le_bytes());
                }
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(m: JointMove) -> (Vec<u8>, Vec<u8>) {
        let mut path = vec![];
        let mut times = vec![];
        m.write_identity(&mut path, &mut times).unwrap();
        (path, times)
    }

    #[test]
    fn only_the_clock_can_change_under_a_feed_edit() {
        let mut m = JointMove::new(MoveKind::Linear, [0.; 6], [1., 2., 3., 0., 0., 0.], 0., 1.);
        m.feed = Some(Feed::PerMin(100.));
        m.semantic = Some(MoveSemantic::Link);
        let faster = |mut x: JointMove| {
            x.feed = Some(Feed::PerMin(200.));
            x
        };
        let (path, clock) = keys(m);
        assert_eq!(keys(faster(m)).0, path);
        assert_ne!(keys(faster(m)).1, clock);
        let mut changed = m;
        changed.profile = Profile::Trapezoid {
            duration: 1.,
            acceleration: 10.,
            peak_speed: 1.,
            ramp_fraction: 0.1,
        };
        assert_eq!(keys(changed).0, path);
        assert_ne!(keys(changed).1, clock);
        for mutate in [
            (|x: &mut JointMove| x.interp = Interpolation::Tcp) as fn(&mut JointMove),
            |x| x.to[3] = 360.,
            |x| x.from[0] = -0.,
            |x| x.chip_clearance = true,
            |x| x.semantic = Some(MoveSemantic::Cut),
            |x| x.gauge_length = 2.,
            |x| x.feed = Some(Feed::PerRev(100.)),
            |x| x.kind = MoveKind::Rapid,
            |x| x.source = Some(MoveSource { span: 0, index: 0 }),
            |x| x.tool = Some(1),
            |x| x.op = Some(1),
        ] {
            let mut changed = m;
            mutate(&mut changed);
            assert_ne!(keys(changed).0, path);
        }
        for guarded in [
            JointMove { blend_mm: 0.1, ..m },
            JointMove {
                controller_compensated: true,
                ..m
            },
        ] {
            assert_ne!(keys(guarded).0, path);
            assert_ne!(keys(guarded).0, keys(faster(guarded)).0);
        }
    }
}
