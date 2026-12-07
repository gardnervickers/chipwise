//! Tool-tip tracing at successive chart levels.

use chipwise_camcore::{
    link::{LinkOptions, OrderingMode},
    pattern::{Pass, Pattern, PatternCtx, TraceCurve},
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_geom::{Contour2, Point2, Point3, Polyline2, tolerance::ToleranceStage};
use chipwise_toolpath::{Feed, MoveKind, MoveTag, PoseSample};

const MAX_TRACE_POINTS: usize = 1_000_000;

/// Guide geometry in chart coordinates.
#[derive(Debug, Clone, PartialEq)]
pub enum TracePath {
    /// Open or closed polyline with continuous coordinates. Preserves winding.
    Continuous(Polyline2),
    /// Vertices measured modulo the chart period. Each edge takes the nearest
    /// branch; an edge intentionally spanning more than half a period requires
    /// [`Self::Continuous`].
    ShortestWrap(Polyline2),
    /// Open or closed line/arc contour in continuous chart coordinates.
    /// Tessellated to the budget on charts with a uniform metric.
    Contour(Contour2),
}

/// Trace the authored tool tip with the chart normal as the tool axis.
///
/// The initial level is the start of the depth schedule. The first cut is one
/// evenly divided step below it, and the last cut is at the exact final level.
/// Equal start and final levels produce one cut. Use `CollisionResponse::Fail`
/// in the operation input to require every chord to pass the shared clearance
/// and gouge checks. Authored poses deliberately bypass contact relocation.
#[derive(Debug, Clone, PartialEq)]
pub struct Trace {
    /// Continuous or wrapped tool-tip guide.
    pub path: TracePath,
    /// Initial chart level, in signed millimetres.
    pub start_level: f64,
    /// Final chart level, in signed millimetres, at or below the initial level.
    pub final_level: f64,
    /// Maximum level change per cut in millimetres.
    pub stepdown: f64,
    /// Tool-tip feed along the guide in millimetres per minute.
    pub cut_feed_mm_min: f64,
    /// Plunge each level straight down at its first point, from just above
    /// the previous level, at this feed in millimetres per minute. Use when
    /// the guide starts inside material the operation may cut, such as an
    /// engraving into the part. The entry is then part of the pass.
    pub plunge_entry_mm_min: Option<f64>,
}

/// Schedule all shallower cuts before descending, preserving each curve's direction.
pub fn link_options() -> LinkOptions {
    LinkOptions {
        ordering: OrderingMode::ByDepth,
        ..LinkOptions::default()
    }
}

impl Pattern for Trace {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let first = self.first_point();
        let location = ctx.chart.lift(first, 0.0).ok().map(|p| p.point);
        let invalid = |message| trace_error(ctx, location, PlanErrorKind::InvalidInput, message);
        if !self.start_level.is_finite()
            || !self.final_level.is_finite()
            || self.final_level > self.start_level
        {
            return Err(invalid(
                "Supply finite trace levels with the final level at or below the start.",
            ));
        }
        if !self.stepdown.is_finite() || self.stepdown <= 0.0 {
            return Err(invalid("Trace stepdown must be finite and positive."));
        }
        if !self.cut_feed_mm_min.is_finite() || self.cut_feed_mm_min <= 0.0 {
            return Err(invalid("Trace cut feed must be finite and positive."));
        }
        if self
            .plunge_entry_mm_min
            .is_some_and(|feed| !feed.is_finite() || feed <= 0.0)
        {
            return Err(invalid("Trace plunge feed must be finite and positive."));
        }
        let travel = self.start_level - self.final_level;
        let levels = (travel / self.stepdown).ceil().max(1.0);
        if levels >= MAX_TRACE_POINTS as f64 {
            return Err(trace_error(
                ctx,
                location,
                PlanErrorKind::ToleranceNotAchievable,
                "Trace stepdown exceeds the supported level resolution.",
            ));
        }

        let count = levels as u32;
        let step = travel / levels;
        let budget = ctx.tolerance.share(ToleranceStage::Tessellation);
        let mut passes = Vec::new();
        let mut point_count = 0;
        let mut previous = (travel > 0.0).then_some(self.start_level);
        for id in 0..count {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let depth = if id + 1 == count {
                self.final_level
            } else {
                self.start_level - f64::from(id + 1) * step
            };
            if previous.is_some_and(|before| before <= depth) {
                return Err(trace_error(
                    ctx,
                    location,
                    PlanErrorKind::ToleranceNotAchievable,
                    "Trace levels cannot be distinguished at the requested stepdown.",
                ));
            }
            // The entry starts just above the level cut before this one.
            let entry_level = Some(previous.unwrap_or(self.start_level) + ctx.tolerance.total())
                .filter(|level| self.plunge_entry_mm_min.is_some() && *level > depth);
            previous = Some(depth);
            let (curve, flatten_error) = self.curve(ctx, first, depth, budget)?;
            let pass = curve.generate(ctx)?.into_iter().next();
            let Some(Pass::Chart { mut info, path, .. }) = pass else {
                return Err(invalid("The trace curve did not produce chart geometry."));
            };
            let at = ctx
                .chart
                .lift(first, depth)
                .ok()
                .map(|p| p.point)
                .or(location);
            let out_of_budget =
                |message| trace_error(ctx, at, PlanErrorKind::ToleranceNotAchievable, message);
            let remaining = budget - flatten_error;
            if !remaining.is_finite() || remaining <= 0.0 {
                return Err(out_of_budget(
                    "The trace contour uses the entire tessellation budget.",
                ));
            }
            // TraceCurve emits line segments only, so their joins are the polyline.
            let path = path
                .segments
                .first()
                .map(|segment| segment.from())
                .into_iter()
                .chain(path.segments.iter().map(|segment| segment.to()))
                .collect::<Vec<_>>();
            let path = Polyline2::new(path).map_err(|err| {
                trace_error(ctx, at, PlanErrorKind::InvalidInput, &err.to_string())
            })?;
            let lifted = ctx
                .chart
                .lift_polyline(&path, depth, remaining)
                .map_err(|err| {
                    PlanError::new(
                        ctx.op,
                        Stage::Chart,
                        at,
                        PlanErrorKind::ToleranceNotAchievable,
                        err.to_string(),
                    )
                })?;
            if !lifted.chord_bound_mm.is_finite()
                || lifted.chord_bound_mm < 0.0
                || lifted.chord_bound_mm > remaining
                || lifted.vertices.len() > MAX_TRACE_POINTS - point_count
            {
                return Err(out_of_budget(
                    "The lifted trace exceeds its tolerance or point budget.",
                ));
            }

            info.id = id;
            let mut samples: Vec<PoseSample> = Vec::with_capacity(lifted.vertices.len());
            for (_, point) in lifted.vertices {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                if samples
                    .last()
                    .is_none_or(|sample| sample.tip != point.point || sample.axis != point.normal)
                {
                    samples.push(PoseSample {
                        tip: point.point,
                        axis: point.normal,
                        kind: info.kind,
                        feed: Feed::PerMinute(self.cut_feed_mm_min),
                        contact: None,
                        tag: MoveTag::default(),
                    });
                }
            }
            if samples.len() < 2 {
                return Err(trace_error(
                    ctx,
                    at,
                    PlanErrorKind::RegionEmpty,
                    "The trace must travel between at least two distinct positions.",
                ));
            }
            if let (Some(feed), Some(above)) = (self.plunge_entry_mm_min, entry_level) {
                let first = &samples[0];
                let start = ctx
                    .chart
                    .lift(self.first_point(), above)
                    .map_err(|err| {
                        PlanError::new(
                            ctx.op,
                            Stage::Chart,
                            at,
                            PlanErrorKind::InvalidInput,
                            err.to_string(),
                        )
                    })?
                    .point;
                let plunge = PoseSample {
                    tip: start,
                    axis: first.axis,
                    kind: MoveKind::Ramp,
                    feed: Feed::PerMinute(feed),
                    contact: None,
                    tag: MoveTag::default(),
                };
                samples[0].kind = MoveKind::Ramp;
                samples[0].feed = Feed::PerMinute(feed);
                samples.insert(0, plunge);
                info.prepared_entry = true;
            }
            point_count += samples.len();
            passes.push(Pass::Poses { info, samples });
        }
        Ok(passes)
    }
}

impl Trace {
    fn first_point(&self) -> Point2 {
        match &self.path {
            TracePath::Continuous(path) | TracePath::ShortestWrap(path) => path.points()[0],
            TracePath::Contour(contour) => contour.segments()[0].from(),
        }
    }

    fn curve(
        &self,
        ctx: &PatternCtx<'_>,
        first: Point2,
        depth: f64,
        budget: f64,
    ) -> Result<(TraceCurve, f64), PlanError> {
        let contour = match &self.path {
            TracePath::Continuous(path) => return Ok((TraceCurve::new(path.clone(), depth), 0.0)),
            TracePath::ShortestWrap(path) => {
                return Ok((TraceCurve::shortest_wrap(path.clone(), depth), 0.0));
            }
            TracePath::Contour(contour) => contour,
        };
        let location = ctx.chart.lift(first, depth).ok().map(|p| p.point);
        if !ctx.chart.uniform_metric() {
            return Err(trace_error(
                ctx,
                location,
                PlanErrorKind::InvalidInput,
                "A line/arc trace needs a uniform chart metric to bound its tessellation.",
            ));
        }
        let metric = ctx.chart.metric(first, depth).map_err(|err| {
            PlanError::new(
                ctx.op,
                Stage::Chart,
                location,
                PlanErrorKind::InvalidInput,
                err.to_string(),
            )
        })?;
        // The largest singular value of the chart differential bounds how
        // far a chart-space error can move the lifted tip.
        let half_trace = 0.5 * metric.uu + 0.5 * metric.vv;
        let half_difference = 0.5 * metric.uu - 0.5 * metric.vv;
        let stretch = (half_trace + half_difference.hypot(metric.uv)).sqrt();
        if !stretch.is_finite() || stretch <= 0.0 {
            return Err(PlanError::new(
                ctx.op,
                Stage::Chart,
                location,
                PlanErrorKind::InvalidInput,
                "The trace chart needs a finite positive metric.",
            ));
        }
        let flattened = contour
            .flatten_reported(0.5 * budget / stretch)
            .map_err(|err| {
                PlanError::new(
                    ctx.op,
                    Stage::Chart,
                    location,
                    PlanErrorKind::ToleranceNotAchievable,
                    err.to_string(),
                )
            })?;
        Ok((
            TraceCurve::new(flattened.polyline, depth),
            stretch * flattened.approximation.total_error_mm(),
        ))
    }
}

fn trace_error(
    ctx: &PatternCtx<'_>,
    location: Option<Point3>,
    kind: PlanErrorKind,
    message: &str,
) -> PlanError {
    PlanError::new(ctx.op, Stage::Pattern, location, kind, message)
}
