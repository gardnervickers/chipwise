//! Bind a continuous inspection to this exact planned prefix. No samples,
//! final volumes, posted programs or prior inspection results participate.

use super::{Playback, Point, ReplayError, Source, check_canceled};
use crate::replay::PlannedCursor;
use chipwise_dexel::stock::{
    inspect::{Presence, Request, measure},
    proof::{Bounds, Budget, Class, Prefix, Reason, Stop},
    seed,
};
use chipwise_verify::continuous::append_motion;
use std::sync::atomic::{AtomicBool, Ordering};

/// A closed rectangle or volume in setup coordinates, at a planned clock.
/// A point witness proves neither the whole region full nor a volume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StockRegion {
    /// The region is disjoint from the original blank.
    OutsideBlank,
    /// Prior cutting envelopes cover all possible stock in the region.
    Covered,
    /// A point in the region lies strictly inside surviving stock.
    InteriorPoint(Point),
    /// Neither a whole-region proof nor an interior witness was established.
    Unresolved(RegionUncertainty),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionUncertainty {
    /// An original blank, compatible remount or portion of motion is missing.
    History,
    /// Motion or profile bounds do not settle the question.
    Motion,
    /// A possible boundary or an inset prevents a decision.
    Boundary,
    /// The bounded search ran out of work.
    Budget,
}

impl Playback {
    // Playback built by the engine carries a complete, identity-bound
    // source, even for a remount or a mesh blank. Never replace a broken
    // binding with an analytic box or a sampled handover.
    fn region_prefix(
        &self,
        clock: f64,
        handovers: usize,
        budget: &mut Budget<'_>,
    ) -> Result<Prefix, Stop> {
        budget.charge(1)?;
        let missing = Stop::Unknown(Reason::History);
        if !self.inspection_complete {
            return Err(missing);
        }
        let cursor = PlannedCursor::from_playback_clock(clock, self.motion.moves.len())
            .map_err(|_| Stop::Invalid)?;
        if self.source.is_some() {
            return self.stock_at(cursor).map_err(|_| missing)?.prefix(budget);
        }
        // A standalone playback can carry an explicit original analytic
        // blank and exact handovers. Reconstruct its ordered motion with
        // the same adapter. Never promote its displayed stock to a seed.
        if self.motion.moves.is_empty() || self.tools.is_empty() {
            return Err(missing);
        }
        let prefix = match (self.inspection.as_ref(), self.transferred) {
            (Some(Source::Blank(shape)), false) => seed::shape(*shape).ok_or(missing)?,
            (Some(Source::Remount(previous, map)), true) if handovers > 0 => {
                let prior = previous.upgrade().ok_or(missing)?;
                let inherited =
                    prior.region_prefix(prior.motion.moves.len() as f64, handovers - 1, budget)?;
                budget.reserve(seed::MOUNT_BYTES)?;
                seed::remount(&inherited, *map).ok_or(missing)?
            }
            _ => return Err(missing),
        };
        let (count, fraction) = match cursor {
            PlannedCursor::Through(i, u) => (i + 1, u),
            PlannedCursor::End => (self.motion.moves.len(), 1.),
            PlannedCursor::Before(i) => (i, 1.),
        };
        append_motion(
            prefix,
            self.machine.as_ref(),
            &self.motion.moves[..count],
            &self.tools,
            fraction,
            0.002,
            budget,
        )
    }

    /// Inspect a setup-aligned closed box or rectangle of planned stock.
    /// The clock is a zero-based move index plus fraction, as for
    /// [Self::inspect_stock]. A move at fraction zero contributes its
    /// starting pose. For points or quantitative bounds use [Self::stock_at].
    pub fn inspect_region(
        &self,
        min: Point,
        max: Point,
        clock: f64,
        canceled: &AtomicBool,
    ) -> Result<StockRegion, ReplayError> {
        use RegionUncertainty as Why;
        check_canceled(canceled)?;
        if !min.into_iter().chain(max).all(|v| v.abs() <= 1e7)
            || (0..3).any(|i| min[i] > max[i])
            || (0..3).filter(|&i| min[i] < max[i]).count() < 2
        {
            return Err("Stock inspection requires ordered bounds spanning a rectangle or box in setup coordinates".into());
        }
        let abandoned = || canceled.load(Ordering::Relaxed);
        let mut budget = Budget::new(4 << 20, 4 << 20, &abandoned);
        let mut inspect = || {
            let prefix = self.region_prefix(clock, 32, &mut budget)?;
            let bounds = Bounds { min, max };
            if prefix.classify_seed(bounds, &mut budget)? == Class::Air {
                return Ok(StockRegion::OutsideBlank);
            }
            let root = prefix.classify(bounds, &mut budget)?;
            let result = measure(Ok(&prefix), Request::region(min, max), &mut budget)?;
            match (result.any, result.solid) {
                (Presence::Clear, _) => Ok(StockRegion::Covered),
                (Presence::Material, Some(point)) => Ok(StockRegion::InteriorPoint(point.local)),
                _ => {
                    // Preserve the immediate cause if the search also ran
                    // out of work trying to settle a possible contact.
                    let reason = match root {
                        Class::Unknown(Reason::Contact) => Reason::Contact,
                        Class::Unknown(Reason::Boundary) => Reason::Boundary,
                        _ => result.reason.unwrap_or(Reason::Boundary),
                    };
                    Err(Stop::Unknown(reason))
                }
            }
        };
        let result = inspect();
        check_canceled(canceled)?;
        match result {
            Ok(region) => Ok(region),
            Err(Stop::Canceled) => Err(ReplayError::Canceled),
            Err(Stop::Invalid) => Err("Invalid stock inspection clock or geometry".into()),
            Err(Stop::Unknown(reason)) => Ok(StockRegion::Unresolved(match reason {
                Reason::History => Why::History,
                Reason::Memory | Reason::Work => Why::Budget,
                Reason::Boundary | Reason::Precision => Why::Boundary,
                _ => Why::Motion,
            })),
        }
    }
}
