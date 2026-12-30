//! The only consumer of a spatially restricted index is the request
//! that created it. Never export it as a Prefix, even between setups.

use super::{Bounds, Budget, Measurement, Metric, Prefix, Reason, Request, Stop, measure, peak};
use crate::stock::{Transform, proof::Stroke, seed};

/// Outward union of the complete assembly bounds encountered in one
/// validated range of motion. The caller must pin that command interval,
/// its full source and its subdivision rule. This is not material.
#[derive(Clone, Copy)]
pub struct SweepRange {
    bounds: Bounds,
    error: f64,
}

/// One measurement with a known domain and known setup lineage. All
/// commands still pass through the ordinary motion and assembly checks
/// for inspection. Disjoint sweeps need no persistent leaf.
pub struct Window<'a> {
    request: Request<'a>,
    prefix: Prefix,
    scope: Bounds,
    pending: Vec<(Transform, Bounds)>,
    tracking: bool,
    extent: Option<SweepRange>,
}

impl<'a> Window<'a> {
    /// Start at the original blank. Supply the exact new-to-old transforms
    /// in reverse time order, beginning at the measurement frame.
    pub fn new(
        prefix: Prefix,
        request: Request<'a>,
        maps: &[Transform],
        budget: &mut Budget<'_>,
    ) -> Result<Self, Stop> {
        prefix.ready(budget)?;
        request.validate()?;
        if maps.len() > 32usize.saturating_sub(prefix.seed_depth()) {
            return Err(Stop::Unknown(Reason::History));
        }
        budget.charge(1 + 2 * maps.len())?;
        let mut domain = request.domain;
        if matches!(request.metric, Metric::Peak { .. }) {
            // The input Z interval is irrelevant. Include every possible
            // material height, even under an overhang or below a datum.
            let mut seed = prefix.bounds();
            for &map in maps.iter().rev() {
                seed = seed::interval::from_prior(map, seed)
                    .ok_or(Stop::Unknown(Reason::Unsupported))?;
            }
            let height = peak::seed_height(domain, seed)?;
            domain.local.min[2] = height.low;
            domain.local.max[2] = height.high;
        }
        let mut scope = domain.enclosure()?;
        budget.reserve(maps.len() * size_of::<(Transform, Bounds)>())?;
        let mut pending = Vec::with_capacity(maps.len());
        for &map in maps {
            pending.push((map, scope));
            scope = seed::interval::to_prior(map, scope);
            if !scope.valid() {
                return Err(Stop::Unknown(Reason::Numeric));
            }
        }
        Ok(Self {
            request,
            prefix,
            scope,
            pending,
            tracking: false,
            extent: None,
        })
    }

    /// Append one validated stroke in the current stage.
    pub fn push(&mut self, stroke: Stroke, budget: &mut Budget<'_>) -> Result<(), Stop> {
        let (bounds, error) = self.prefix.append(stroke, Some(self.scope), budget)?;
        if self.tracking {
            self.extent = Some(match self.extent {
                None => SweepRange { bounds, error },
                Some(old) => SweepRange {
                    bounds: Bounds {
                        min: std::array::from_fn(|i| old.bounds.min[i].min(bounds.min[i])),
                        max: std::array::from_fn(|i| old.bounds.max[i].max(bounds.max[i])),
                    },
                    error: old.error.max(error),
                },
            });
        }
        Ok(())
    }

    /// Begin collecting full enclosures, including disjoint strokes.
    pub fn begin_range(&mut self) {
        self.extent = None;
        self.tracking = true;
    }

    pub fn end_range(&mut self) -> Result<SweepRange, Stop> {
        self.tracking = false;
        self.extent.take().ok_or(Stop::Invalid)
    }

    /// A disjoint range has no geometric influence on this window, but
    /// its maximum displacement still contributes to source uncertainty.
    pub fn skip_disjoint(&mut self, range: SweepRange) -> bool {
        if range.bounds.intersects(self.scope) {
            return false;
        }
        self.prefix.include_uncertainty(range.error);
        true
    }

    /// Advance to the next declared setup without exposing a partial
    /// history or accepting a substitute remount.
    pub fn remount(mut self, budget: &mut Budget<'_>) -> Result<Self, Stop> {
        let (map, scope) = self.pending.pop().ok_or(Stop::Invalid)?;
        budget.reserve(seed::MOUNT_BYTES)?;
        self.prefix = seed::remount(&self.prefix, map).ok_or(Stop::Unknown(Reason::Unsupported))?;
        self.scope = scope;
        Ok(self)
    }

    /// Consume all evidence for the single pinned question.
    pub fn finish(self, budget: &mut Budget<'_>) -> Result<Measurement, Stop> {
        if !self.pending.is_empty() {
            return Err(Stop::Unknown(Reason::History));
        }
        measure(Ok(&self.prefix), self.request, budget)
    }
}
