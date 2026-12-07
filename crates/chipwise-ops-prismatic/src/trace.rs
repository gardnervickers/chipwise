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
    /// With an entry feed, descend to each level along the guide at this
    /// angle in radians instead of plunging: forward along the guide,
    /// turning back at its ends, then back to its start at the level. The
    /// ramp is exact on planar charts only. A guide too short to ramp along
    /// plunges.
    pub ramp_angle_rad: Option<f64>,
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
        if self.ramp_angle_rad.is_some_and(|angle| {
            !angle.is_finite() || angle <= 0.0 || angle > std::f64::consts::FRAC_PI_2
        }) {
            return Err(invalid(
                "Trace ramp angle must be more than 0° and at most 90°.",
            ));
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
            let ramp = self
                .ramp_angle_rad
                .filter(|angle| *angle < std::f64::consts::FRAC_PI_2)
                .zip(entry_level)
                .and_then(|(angle, above)| {
                    ramp_along(path.points(), above, depth, chipwise_trig::tan(angle))
                });
            if let (Some(feed), Some(ramp)) = (self.plunge_entry_mm_min, ramp) {
                let axis = samples[0].axis;
                let mut entry = Vec::with_capacity(ramp.len());
                for (point, level) in ramp {
                    let tip = ctx
                        .chart
                        .lift(point, level)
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
                    if entry
                        .last()
                        .is_none_or(|sample: &PoseSample| sample.tip != tip)
                    {
                        entry.push(PoseSample {
                            tip,
                            axis,
                            kind: MoveKind::Ramp,
                            feed: Feed::PerMinute(feed),
                            contact: None,
                            tag: MoveTag::default(),
                        });
                    }
                }
                // The ramp ends back at the guide's start, where the level begins.
                if entry.last().is_some_and(|last| last.tip == samples[0].tip) {
                    entry.pop();
                }
                samples[0].kind = MoveKind::Ramp;
                samples[0].feed = Feed::PerMinute(feed);
                samples.splice(0..0, entry);
                info.prepared_entry = true;
            } else if let (Some(feed), Some(above)) = (self.plunge_entry_mm_min, entry_level) {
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

/// Chart points and levels of a ramp from `above` down to `depth` along the
/// guide, falling `slope` per unit of guide length. It runs forward along
/// the guide, turns back at either end, and on reaching the level returns
/// along the guide to its start. `None` when the guide has no length.
fn ramp_along(points: &[Point2], above: f64, depth: f64, slope: f64) -> Option<Vec<(Point2, f64)>> {
    let length: f64 = points
        .windows(2)
        .map(|pair| pair[0].distance(pair[1]))
        .sum();
    if points.len() < 2 || !(length > 1e-9) || !(slope > 0.0) || !slope.is_finite() {
        return None;
    }
    let mut out = vec![(points[0], above)];
    let (mut at, mut here, mut level, mut forward) = (0, points[0], above, true);
    while level > depth {
        let next = if forward { at + 1 } else { at - 1 };
        let span = here.distance(points[next]);
        if level - span * slope <= depth {
            here += (points[next] - here) * ((level - depth) / slope / span);
            out.push((here, depth));
            // Back to the start along the guide, clearing the ramp's wedge.
            let back_from = if forward { at } else { next };
            out.extend((0..=back_from).rev().map(|index| (points[index], depth)));
            return Some(out);
        }
        level -= span * slope;
        (at, here) = (next, points[next]);
        out.push((here, level));
        if at + 1 == points.len() {
            forward = false;
        } else if at == 0 {
            forward = true;
        }
        if out.len() > MAX_TRACE_POINTS {
            return None;
        }
    }
    Some(out)
}

fn trace_error(
    ctx: &PatternCtx<'_>,
    location: Option<Point3>,
    kind: PlanErrorKind,
    message: &str,
) -> PlanError {
    PlanError::new(ctx.op, Stage::Pattern, location, kind, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ramp falls along the guide, turns back at its far end, and returns
    /// to the start at the level once it reaches it.
    #[test]
    fn ramp_turns_at_the_guide_end_and_returns_to_its_start() {
        let guide = [Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)];
        // 1 mm down at 0.05 mm per mm takes 20 mm: to the end and back again.
        let ramp = ramp_along(&guide, 0.0, -1.0, 0.05).unwrap();
        let expected = [
            (Point2::new(0.0, 0.0), 0.0),
            (Point2::new(10.0, 0.0), -0.5),
            (Point2::new(0.0, 0.0), -1.0),
            (Point2::new(0.0, 0.0), -1.0),
        ];
        assert_eq!(ramp.len(), expected.len());
        for ((point, level), (want, want_level)) in ramp.iter().zip(expected) {
            assert!(point.distance(want) < 1e-9 && (level - want_level).abs() < 1e-9);
        }
        // A short drop stops part way along and comes straight back.
        let ramp = ramp_along(&guide, 0.0, -0.1, 0.05).unwrap();
        assert!(ramp[1].0.distance(Point2::new(2.0, 0.0)) < 1e-9);
        assert_eq!(ramp.last().unwrap(), &(Point2::new(0.0, 0.0), -0.1));
        // Every step falls no faster than the slope.
        for pair in ramp.windows(2) {
            let run = pair[0].0.distance(pair[1].0);
            assert!(pair[0].1 - pair[1].1 <= 0.05 * run + 1e-12);
        }
        assert!(ramp_along(&[Point2::ZERO, Point2::ZERO], 0.0, -1.0, 0.05).is_none());
    }
}
