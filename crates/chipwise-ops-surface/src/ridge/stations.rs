//! Probe both sides of actual cut runs. A noncut gap can end a run but
//! contributes no survey length, however far the linker travels.

use super::{RidgeProbe, Segment};

pub(super) type Station = (usize, f64, bool);

fn continuous(a: &Segment, b: &Segment) -> bool {
    // A flattened arc can miss its adjacent endpoint by a few ulps.
    // Ignore joins that were too small to become a segment, but preserve
    // the gap inserted for a non-cut even if it returns to the same point.
    a.pass == b.pass
        && a.end.distance(b.start) <= super::MIN_SEGMENT_MM
        && ((b.s - a.s) - 0.5 * (a.length + b.length)).abs() <= 8.0 * f64::EPSILON * b.s.max(1.0)
}

impl RidgeProbe<'_> {
    pub(super) fn paired_stations(&self, step: f64) -> (Vec<Station>, usize) {
        let budget = self.options.max_stations / 2;
        let runs: Vec<_> = self.segments.chunk_by(continuous).collect();
        let mut stations = Vec::new();
        if budget == 0 {
            return (stations, runs.len());
        }
        let total: f64 = self.segments.iter().map(|segment| segment.length).sum();
        let extra = budget.saturating_sub(runs.len());
        let spacing = (total / extra as f64).max(step);
        let mut start = 0;
        let mut unsampled = 0;
        let mut picked = 0;
        for (index, run) in runs.iter().enumerate() {
            // If even a single pair per run would exceed the budget, spread
            // the available stations across the ordered runs and report how
            // many others received no probe at all.
            if runs.len() > budget
                && index
                    != ((picked as f64 + 0.5) * runs.len() as f64 / budget as f64).floor() as usize
            {
                unsampled += 1;
                start += run.len();
                continue;
            }
            picked += 1;
            let length: f64 = run.iter().map(|segment| segment.length).sum();
            let count = 1 + (length / spacing).floor() as usize;
            let mut s = 0.0;
            let mut i = 0;
            for j in 0..count {
                let at = (j as f64 + 0.5) * (length / count as f64);
                while i + 1 < run.len() && s + run[i].length < at {
                    s += run[i].length;
                    i += 1;
                }
                let t = ((at - s) / run[i].length).clamp(0.0, 1.0);
                stations.extend([(start + i, t, false), (start + i, t, true)]);
            }
            start += run.len();
        }
        (stations, unsampled)
    }

    pub(super) fn legacy_stations(&self, step: f64) -> (Vec<Station>, usize) {
        let spacing = (self.cut_length / self.options.max_stations.max(1) as f64).max(step);
        let mut stations = Vec::new();
        // Preserve the original tuner sampling and alternating side.
        let mut carry = 0.5 * spacing;
        let mut unsampled = 0;
        let mut index = 0;
        for run in self.segments.chunk_by(continuous) {
            let before = stations.len();
            for segment in run {
                let mut at = spacing - carry;
                while at <= segment.length {
                    stations.push((index, at / segment.length, stations.len() % 2 == 0));
                    at += spacing;
                }
                carry = segment.length - (at - spacing);
                index += 1;
            }
            unsampled += usize::from(before == stations.len());
        }
        (stations, unsampled)
    }
}
