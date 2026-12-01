use super::{Engagement, EngagementHeading};
use std::ops::Range;

/// Sampled leading-surface engagement in the same convention as [`Engagement`].
/// Lengths are in millimetres, relative to the tip along the tool axis where
/// applicable. Angles are in radians, with zero along the projected lateral
/// tip heading and positive angles toward `axis × forward`. Axial and swing
/// headings use the reference carried by [`EngagementHeading`].
///
/// These values are estimates. Angular and axial sampling can miss narrow
/// contact, dexel pitch limits occupancy and ring resolution, and path samples
/// only measure the selected times.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngagementSummary {
    pub heading: EngagementHeading,
    /// Maximum total immersion on one ring. Uses the resolved rings when any
    /// are engaged. Never pass this to `RadialEngagement::MaxAngleRad`, which
    /// expects the total symmetric slot-entry angle.
    pub max_angle_rad: f64,
    /// True when all engaged rings are unresolved and supply the reported maxima.
    pub summary_uses_unresolved: bool,
    /// Bounding axial extent of all engaged bands, including unresolved ones.
    /// `None` indicates air. A face contact can have a zero-height extent.
    pub axial_extent_mm: Option<[f64; 2]>,
    /// Difference between the axial extent endpoints, or zero in air.
    pub ap_mm: f64,
    /// Maximum straight-wall equivalent `r * (1 - cos(min(π, immersion)))`
    /// over the same rings as the angle maximum. A positive value can feed
    /// `RadialEngagement::WidthMm`. Undefined for axial or swing-only headings.
    pub ae_mm: Option<f64>,
}

impl From<&Engagement> for EngagementSummary {
    fn from(value: &Engagement) -> Self {
        Self {
            heading: value.heading,
            max_angle_rad: value.max_angle_rad,
            summary_uses_unresolved: value.summary_uses_unresolved,
            axial_extent_mm: value.axial_extent_mm,
            ap_mm: value.ap_mm,
            ae_mm: value.ae_mm,
        }
    }
}

/// Engagement at one replay sample of a cutting move, including moves in air.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngagementSummarySample {
    /// Zero-based index in the canonical toolpath's spans.
    pub span: usize,
    /// Zero-based move, destination pose sample, or hole index within the span.
    pub item: usize,
    /// Zero-based lowered move index in this toolpath, counting non-cutting moves.
    pub lowered_move: usize,
    /// Time in seconds on the incoming stock's replay clock.
    pub time_s: f64,
    pub engagement: EngagementSummary,
}

/// Side table ordered by replay time, with samples of each canonical item contiguous.
#[derive(Clone, Debug, PartialEq)]
pub struct EngagementSeries(pub(super) Vec<EngagementSummarySample>);

impl EngagementSeries {
    /// All cutting samples in chronological replay order.
    pub fn samples(&self) -> &[EngagementSummarySample] {
        &self.0
    }

    /// All samples for a canonical item in time order, or an empty slice.
    pub fn samples_for(&self, span: usize, item: usize) -> &[EngagementSummarySample] {
        let key = (span, item);
        let first = self.lower_bound(key);
        let tail = &self.0[first..];
        let count = tail.partition_point(|sample| (sample.span, sample.item) == key);
        &tail[..count]
    }

    /// Maximum sampled immersion over a half-open range of `(span, item)`
    /// keys in lexicographic order. Returns `None` when the range has no samples.
    pub fn max_angle_rad(&self, range: Range<(usize, usize)>) -> Option<f64> {
        self.0
            .get(self.lower_bound(range.start)..self.lower_bound(range.end))?
            .iter()
            .map(|sample| sample.engagement.max_angle_rad)
            .reduce(f64::max)
    }

    fn lower_bound(&self, key: (usize, usize)) -> usize {
        self.0
            .partition_point(|sample| (sample.span, sample.item) < key)
    }
}
