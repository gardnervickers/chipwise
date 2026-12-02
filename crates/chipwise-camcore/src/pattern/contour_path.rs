//! Contour patterns with piecewise-linear depth over chart arc length.

use chipwise_geom::plane2d::{Contour2, Seg2};
use chipwise_toolpath::MoveKind;

use crate::pipeline::{FingerprintHasher, PlanError, PlanErrorKind, Stage};

use super::{ChartPath, Pass, PassInfo, Pattern, PatternCtx, SegmentIntent};

/// A raised span along a contour, with a linear depth ramp at each end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tab {
    /// Chart arc length from the start of the contour to the span's center.
    pub at: f64,
    /// Length of the full-height span in chart mm, excluding the ramps.
    pub length: f64,
    /// Positive offset above the pass depth in mm.
    pub height: f64,
    /// Length of each ramp in chart mm.
    pub ramp: f64,
}

/// Trace a caller-supplied chart contour with optional tabs.
///
/// A closed contour's tabs may cross its start. On an open contour, both
/// ramps must lie within the contour. Tab interiors, including ramps, must
/// be disjoint. Ramps have [`MoveKind::Ramp`] intent.
#[derive(Debug, Clone, PartialEq)]
pub struct ContourPath {
    /// Ordered connected lines and arcs in continuous chart coordinates.
    pub contour: Contour2,
    /// Signed depth in mm away from the chart surface.
    pub depth: f64,
    /// Tab locations in chart arc length.
    pub tabs: Vec<Tab>,
}

impl Pattern for ContourPath {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/contour-path");
        h.write_value(&self.contour);
        h.write_f64(self.depth);
        h.write_u64(self.tabs.len() as u64);
        for tab in &self.tabs {
            for value in [tab.at, tab.length, tab.height, tab.ramp] {
                h.write_f64(value);
            }
        }
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        if !self.depth.is_finite() {
            return Err(ctx.error(
                PlanErrorKind::InvalidInput,
                "Supply a finite contour depth.",
            ));
        }
        let path = if self.tabs.is_empty() {
            ChartPath::new(self.contour.segments().to_vec())
        } else {
            tabbed_path(self, ctx)?
        };
        Ok(vec![Pass::Chart {
            info: PassInfo::cut(0, self.depth),
            path,
            projection: None,
        }])
    }
}

#[derive(Clone, Copy)]
struct TabSpan {
    number: usize,
    start: f64,
    top_start: f64,
    top_end: f64,
    end: f64,
    height: f64,
}

impl TabSpan {
    fn new(number: usize, tab: Tab, length: f64, depth: f64, closed: bool) -> Option<Self> {
        let half = tab.length / 2.0;
        let at = if closed && tab.at == length {
            0.0
        } else {
            tab.at
        };
        let top_start = at - half;
        let top_end = at + half;
        let start = top_start - tab.ramp;
        let end = top_end + tab.ramp;
        if !(tab.at.is_finite()
            && (0.0..=length).contains(&tab.at)
            && tab.height.is_finite()
            && (depth + tab.height).is_finite()
            && depth + tab.height > depth
            && start.is_finite()
            && end.is_finite()
            && start < top_start
            && top_start < top_end
            && top_end < end
            && if closed {
                end - start < length
            } else {
                start >= 0.0 && end <= length
            })
        {
            return None;
        }
        Some(Self {
            number,
            start,
            top_start,
            top_end,
            end,
            height: tab.height,
        })
    }

    fn shifted(self, offset: f64) -> Self {
        Self {
            start: self.start + offset,
            top_start: self.top_start + offset,
            top_end: self.top_end + offset,
            end: self.end + offset,
            ..self
        }
    }

    fn lift_at(self, s: f64) -> f64 {
        if s <= self.start || s >= self.end {
            0.0
        } else if s < self.top_start {
            self.height * ((s - self.start) / (self.top_start - self.start))
        } else if s > self.top_end {
            self.height * ((self.end - s) / (self.end - self.top_end))
        } else {
            self.height
        }
    }
}

fn tabbed_path(pattern: &ContourPath, ctx: &PatternCtx<'_>) -> Result<ChartPath, PlanError> {
    let length = pattern.contour.length();
    if !length.is_finite() {
        return Err(ctx.error(
            PlanErrorKind::InvalidInput,
            "Supply a contour of finite arc length.",
        ));
    }
    let closed = pattern.contour.is_closed();
    let mut spans = Vec::new();
    for (i, &tab) in pattern.tabs.iter().enumerate() {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let number = i + 1;
        let span = TabSpan::new(number, tab, length, pattern.depth, closed).ok_or_else(|| {
            ctx.error(
                PlanErrorKind::HoldingTabPlacement,
                format!(
                    "Tab {number} at {:.3} mm along the cutter path needs an in-range center and a positive width, height and ramp that fit the contour.",
                    tab.at
                ),
            )
        })?;
        if span.start < 0.0 {
            spans.push(span.shifted(length));
        }
        if span.end > length {
            spans.push(span.shifted(-length));
        }
        spans.push(span);
    }
    spans.sort_by(|a, b| a.start.total_cmp(&b.start));
    if let Some(pair) = spans.windows(2).find(|pair| pair[0].end > pair[1].start) {
        let at = pair[1].start.rem_euclid(length);
        return Err(ctx.error(
            PlanErrorKind::HoldingTabPlacement,
            format!(
                "Tab {} overlaps tab {} at {at:.3} mm along the cutter path.",
                pair[1].number, pair[0].number
            ),
        ));
    }

    let mut breaks: Vec<_> = spans
        .iter()
        .flat_map(|s| [s.start, s.top_start, s.top_end, s.end])
        .filter(|&s| s > 0.0 && s < length)
        .collect();
    breaks.dedup();
    let depth_at = |s| {
        let i = spans.partition_point(|span| span.end < s);
        pattern.depth + spans.get(i).map_or(0.0, |span| span.lift_at(s))
    };
    let mut start = 0.0;
    let mut segments = Vec::new();
    let mut depths = vec![depth_at(0.0)];
    let mut intents = Vec::new();
    for &segment in pattern.contour.segments() {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let span = segment.length();
        let end = start + span;
        if !(end.is_finite() && end > start) {
            return Err(ctx.error(
                PlanErrorKind::HoldingTabPlacement,
                "Contour arc length cannot distinguish neighboring vertices.",
            ));
        }
        let first = breaks.partition_point(|&s| s <= start);
        let last = breaks.partition_point(|&s| s < end);
        let mut from = segment.from();
        let mut previous_depth = depths[depths.len() - 1];
        for s in breaks[first..last].iter().copied().chain([end]) {
            let to = if s == end {
                segment.to()
            } else {
                segment.point_at((s - start) / span)
            };
            if from == to && !(s == end && from == segment.from() && first == last) {
                let at = if s == end { breaks[last - 1] } else { s };
                let index = spans.partition_point(|span| span.end < at);
                return Err(ctx.error(
                    PlanErrorKind::HoldingTabPlacement,
                    format!(
                        "Tab {} has a transition at {at:.3} mm along the cutter path that is too close to a neighboring vertex.",
                        spans[index].number
                    ),
                ));
            }
            let depth = if closed && s == length {
                depths[0]
            } else {
                depth_at(s)
            };
            segments.push(match segment {
                Seg2::Line { .. } => Seg2::Line { from, to },
                Seg2::Arc { center, ccw, .. } => Seg2::Arc {
                    from,
                    to,
                    center,
                    ccw,
                },
            });
            depths.push(depth);
            intents.push(SegmentIntent {
                kind: (previous_depth != depth).then_some(MoveKind::Ramp),
                feed: None,
            });
            from = to;
            previous_depth = depth;
        }
        start = end;
    }
    Ok(ChartPath {
        segments,
        depths: Some(depths),
        intent: Some(intents),
    })
}
