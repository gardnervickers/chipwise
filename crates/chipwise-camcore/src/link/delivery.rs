//! Account for directed source intervals after the caller registers actual motion.

use std::ops::Range;

/// Position within one visit to a source segment. The end of a segment
/// is also the start of its successor.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub(super) struct Station {
    pub(super) segment: usize,
    pub(super) fraction: f64,
}

impl Station {
    pub(super) fn start(segment: usize) -> Self {
        Self {
            segment,
            fraction: 0.0,
        }
    }

    pub(super) fn new(segment: usize, fraction: f64) -> Self {
        if fraction == 1.0 {
            Self::start(segment + 1)
        } else {
            Self { segment, fraction }
        }
    }
}

/// A forward sweep over the requested segments. Supply one registered interval
/// per actual traversal, in execution order. Registration proves direction and
/// eligibility. Returning a gap spends no motion on the gap. Intervals may
/// overlap earlier coverage but cannot earn credit twice.
pub(super) struct Delivery {
    cursor: Station,
    end: Station,
}

impl Delivery {
    pub(super) fn new(segments: Range<usize>) -> Self {
        Self {
            cursor: Station::start(segments.start),
            end: Station::start(segments.end),
        }
    }

    pub(super) fn record(&mut self, actual: Range<Station>) -> Result<Option<Range<Station>>, ()> {
        if !(actual.start < actual.end && self.cursor < actual.end && actual.end <= self.end) {
            return Err(());
        }
        let gap = (self.cursor < actual.start).then_some(self.cursor..actual.start);
        self.cursor = actual.end;
        Ok(gap)
    }

    pub(super) fn remaining(&self) -> Option<Range<Station>> {
        (self.cursor < self.end).then_some(self.cursor..self.end)
    }
}
