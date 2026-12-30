//! Explicit inspection at a bound motion cursor. A session owns the prefix
//! and shares work and memory limits across a batch. No result is retained
//! by playback, replay or posting.

use super::super::StockAt;
use chipwise_dexel::stock::{
    inspect,
    proof::{Budget, Prefix},
};
use std::sync::atomic::{AtomicBool, Ordering};

pub use chipwise_dexel::stock::{
    inspect::{
        Floor, Interval as StockInterval, Measurement as StockMeasurement, Metric as StockMetric,
        Presence, Request as StockRequest, Units as StockUnits, Witness as StockWitness,
    },
    proof::{
        Bounds as StockBounds, Domain as StockDomain, Reason as StockReason, Stats as StockStats,
        Stop as StockStop,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StockLimits {
    pub work: usize,
    pub bytes: usize,
}

impl Default for StockLimits {
    fn default() -> Self {
        Self {
            work: 32 * 1024 * 1024,
            bytes: 32 * 1024 * 1024,
        }
    }
}

/// Exact publication identity. The borrowed request pins any trim or
/// triangle data. An edit, undo or retry needs a fresh host generation.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Token<'a> {
    version: u32,
    prefix: [u8; 32],
    generation: u64,
    limits: StockLimits,
    request: StockRequest<'a>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StockReport<'a> {
    token: Token<'a>,
    pub result: StockMeasurement,
    /// Cumulative work, retained prefix bytes and high water of this batch.
    pub stats: StockStats,
}

impl StockReport<'_> {
    /// Check again before delivery against the *current* request. Also
    /// discard the report if the host canceled the request after return.
    pub fn matches(
        &self,
        at: &StockAt<'_>,
        request: StockRequest<'_>,
        generation: u64,
        limits: StockLimits,
    ) -> bool {
        self.token
            == Token {
                version: 1,
                prefix: at.key(),
                generation,
                limits,
                request,
            }
    }
}

pub struct StockSession<'a> {
    key: [u8; 32],
    generation: u64,
    limits: StockLimits,
    canceled: &'a AtomicBool,
    prefix: Result<Prefix, StockReason>,
    stats: StockStats,
}

/// A single caller-owned index of disjoint command ranges. Each call
/// still binds its own request and generation. Changing the complete
/// source, clock or cursor invalidates every range. No answer is cached.
#[derive(Default)]
pub struct StockInspector {
    key: Option<[u8; 32]>,
    ranges: Vec<inspect::SweepRange>,
    skipped: usize,
}

impl StockInspector {
    /// Dynamic allocations retained between requests.
    pub fn retained_bytes(&self) -> usize {
        self.ranges.capacity() * size_of::<inspect::SweepRange>()
    }

    /// Commands excluded by validated ranges on the last successful query.
    pub fn skipped_moves(&self) -> usize {
        self.skipped
    }

    /// Inspect at one cursor, charging range storage to this call. Each
    /// issued report follows the same publication rules as [StockAt::inspect_stock_at].
    pub fn inspect<'a>(
        &mut self,
        at: &StockAt<'_>,
        request: StockRequest<'a>,
        generation: u64,
        limits: StockLimits,
        canceled: &AtomicBool,
    ) -> Result<StockReport<'a>, StockStop> {
        self.inspect_until(at, request, generation, limits, &|| {
            canceled.load(Ordering::Relaxed)
        })
    }
    pub(in crate::replay) fn inspect_until<'a>(
        &mut self,
        at: &StockAt<'_>,
        request: StockRequest<'a>,
        generation: u64,
        limits: StockLimits,
        abandoned: &dyn Fn() -> bool,
    ) -> Result<StockReport<'a>, StockStop> {
        self.skipped = 0;
        let count = at.range_count();
        let bytes = count.saturating_mul(size_of::<inspect::SweepRange>());
        if self.key != Some(at.key()) || self.ranges.len() != count || bytes > limits.bytes / 32 {
            *self = Self::default();
        }
        if count < 4 || bytes > limits.bytes / 32 {
            return at.one(request, generation, limits, abandoned);
        }
        let mut budget = Budget::new(limits.work, limits.bytes, abandoned);
        budget.reserve(bytes)?;
        let mut pending = Vec::new();
        let ranges = if self.key.is_some() {
            &mut self.ranges
        } else {
            if pending.try_reserve_exact(count).is_err() || pending.capacity() != count {
                drop(pending);
                return at.one(request, generation, limits, abandoned);
            }
            &mut pending
        };
        let mut skipped = 0;
        let window = at.window_with_ranges(request, &mut budget, Some((ranges, &mut skipped)));
        let complete = window.is_ok();
        let report = at.report(window, request, generation, limits, &mut budget, bytes)?;
        if abandoned() {
            return Err(StockStop::Canceled);
        }
        if complete
            && pending.len() == count
            && !matches!(
                report.result.reason,
                Some(StockReason::Memory | StockReason::Work)
            )
        {
            self.ranges = pending;
            self.key = Some(at.key());
        }
        self.skipped = skipped;
        Ok(report)
    }
}

impl StockAt<'_> {
    /// Inspect one exact location, region, segment or finish patch. A
    /// missing prefix or exhausted budget produces explicit uncertainty.
    /// The motion walk is complete, but only sweeps that can affect this
    /// request need persistent storage. Use [Self::inspection] instead to
    /// retain the full prefix across an open-ended batch.
    pub fn inspect_stock_at<'a>(
        &self,
        request: StockRequest<'a>,
        generation: u64,
        limits: StockLimits,
        canceled: &AtomicBool,
    ) -> Result<StockReport<'a>, StockStop> {
        self.one(request, generation, limits, &|| {
            canceled.load(Ordering::Relaxed)
        })
    }

    fn one<'a>(
        &self,
        request: StockRequest<'a>,
        generation: u64,
        limits: StockLimits,
        abandoned: &dyn Fn() -> bool,
    ) -> Result<StockReport<'a>, StockStop> {
        let mut budget = Budget::new(limits.work, limits.bytes, abandoned);
        let window = self.window(request, &mut budget);
        self.report(window, request, generation, limits, &mut budget, 0)
    }

    fn report<'a>(
        &self,
        window: Result<inspect::Window<'a>, StockStop>,
        request: StockRequest<'a>,
        generation: u64,
        limits: StockLimits,
        budget: &mut Budget<'_>,
        pinned: usize,
    ) -> Result<StockReport<'a>, StockStop> {
        let result = match window {
            Ok(window) => window.finish(budget)?,
            Err(StockStop::Unknown(reason)) => {
                budget.release(budget.stats().bytes - pinned);
                inspect::measure(Err(reason), request, budget)?
            }
            Err(stop) => return Err(stop),
        };
        if let Err(StockStop::Canceled) = budget.charge(0) {
            return Err(StockStop::Canceled);
        }
        Ok(StockReport {
            token: Token {
                version: 1,
                prefix: self.key(),
                generation,
                limits,
                request,
            },
            stats: budget.stats(),
            result,
        })
    }

    /// Pin this source and cursor for a batch of measurements. The caller
    /// owns the generation and must change it on supersession.
    pub fn inspection<'a>(
        &self,
        generation: u64,
        limits: StockLimits,
        canceled: &'a AtomicBool,
    ) -> Result<StockSession<'a>, StockStop> {
        let abandoned = || canceled.load(Ordering::Relaxed);
        let mut budget = Budget::new(limits.work, limits.bytes, &abandoned);
        let prefix = match budget.charge(1).and_then(|()| self.prefix(&mut budget)) {
            Ok(prefix) => Ok(prefix),
            Err(StockStop::Unknown(reason)) => {
                // A failed bind drops its partial index. Keep the high-water
                // mark and work charge, but retain no phantom prefix bytes.
                budget.release(budget.stats().bytes);
                Err(reason)
            }
            Err(stop) => return Err(stop),
        };
        if abandoned() {
            return Err(StockStop::Canceled);
        }
        Ok(StockSession {
            key: self.key(),
            generation,
            limits,
            canceled,
            prefix,
            stats: budget.stats(),
        })
    }
}

impl StockSession<'_> {
    pub fn stats(&self) -> StockStats {
        self.stats
    }

    pub fn inspect<'a>(&mut self, request: StockRequest<'a>) -> Result<StockReport<'a>, StockStop> {
        let abandoned = || self.canceled.load(Ordering::Relaxed);
        let mut budget = Budget::new(
            self.limits.work - self.stats.work,
            self.limits.bytes - self.stats.bytes,
            &abandoned,
        );
        let result = inspect::measure(
            self.prefix.as_ref().map_err(|reason| *reason),
            request,
            &mut budget,
        );
        let stats = budget.stats();
        self.stats.work += stats.work;
        self.stats.peak_bytes = self
            .stats
            .peak_bytes
            .max(self.stats.bytes + stats.peak_bytes);
        if abandoned() {
            return Err(StockStop::Canceled);
        }
        Ok(StockReport {
            token: Token {
                version: 1,
                prefix: self.key,
                generation: self.generation,
                limits: self.limits,
                request,
            },
            stats: self.stats,
            result: result?,
        })
    }
}
