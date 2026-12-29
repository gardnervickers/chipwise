//! Tool-tip tracing at successive chart levels.

mod envelope;

use chipwise_camcore::{
    link::{LinkOptions, OrderingMode},
    pattern::{Pass, Pattern, PatternCtx, TraceCurve},
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_geom::{
    Aabb3, Contour2, Point2, Point3, Polyline2, Unit3,
    removal::{RemovalPlane, RemovalVolume, RemovalVolumes},
    tolerance::ToleranceStage,
};
use chipwise_toolpath::{Feed, MoveKind, MoveTag, PoseSample};

const MAX_TRACE_POINTS: usize = 1_000_000;
/// Sides of the prism standing in for the cutter at each stroke vertex.
const VERTEX_SIDES: usize = 16;

/// Guide geometry in chart coordinates.
#[derive(Debug, Clone, PartialEq)]
pub enum TracePath {
    /// Open or closed polyline with continuous coordinates. Preserves winding.
    Continuous(Polyline2),
    /// Directed planar coordinates paired with an axial rise at every
    /// vertex. Start and final levels are measured at the lowest station.
    /// Linear interpolation between stations applies to cuts and entries.
    Projected {
        /// XY stations in travel order.
        guide: Polyline2,
        /// Nonnegative height above the lowest station in mm.
        rises: Vec<f64>,
    },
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
    /// Maximum level change per cut in millimetres. None cuts at the final level.
    pub stepdown: Option<f64>,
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
    /// ramp is exact on planar charts only. With a projected profile it
    /// controls the change in axial offset per unit of XY travel. If the
    /// requested ramp cannot be resolved, projected guides refuse and
    /// other guides plunge.
    pub ramp_angle_rad: Option<f64>,
}

/// Schedule all shallower cuts before descending, preserving each curve's direction.
pub fn link_options() -> LinkOptions {
    LinkOptions {
        schedule: chipwise_camcore::link::ScheduleOptions {
            ordering: OrderingMode::ByDepth,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Traces cut into the part as one operation: every trace at every level,
/// numbered in order as the operation's passes, with the groove each
/// continuous trace cuts authorized for removal. Planar strokes along picked
/// edges and lines engraved into a bar are both this pattern.
#[derive(Debug, Clone, PartialEq)]
pub struct Engraving(pub Vec<Trace>);

impl Pattern for Engraving {
    fn authorized_removal(&self, ctx: &PatternCtx<'_>) -> Result<RemovalVolumes, PlanError> {
        let mut cells = Vec::new();
        for trace in &self.0 {
            cells.extend(groove(ctx, trace)?);
        }
        Ok(RemovalVolumes::new(cells))
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let mut passes = Vec::new();
        for trace in &self.0 {
            for mut pass in trace.generate(ctx)? {
                let id = u32::try_from(passes.len()).unwrap_or(u32::MAX);
                match &mut pass {
                    Pass::Chart { info, .. }
                    | Pass::Guide { info, .. }
                    | Pass::Poses { info, .. } => {
                        info.id = id;
                    }
                }
                passes.push(pass);
            }
        }
        Ok(passes)
    }
}

/// The groove a trace cuts: a slab along every segment and a prism around
/// every vertex, from below the deepest level to above the start, lifted
/// through the trace's chart (a plane, or a bar's cylinder). Only a
/// continuous guide has one.
fn groove(ctx: &PatternCtx<'_>, trace: &Trace) -> Result<Vec<RemovalVolume>, PlanError> {
    if let Some(rises) = trace.rises(ctx)?
        && let TracePath::Projected { guide, .. } = &trace.path
    {
        return envelope::projected_groove(ctx, trace, guide.points(), rises);
    }
    let TracePath::Continuous(path) = &trace.path else {
        return Ok(Vec::new());
    };
    let tolerance = ctx.tolerance.total();
    let radius = ctx.cutter.profile().max_radius() + tolerance;
    let bottom = trace.final_level - tolerance;
    let top = trace.start_level.max(trace.final_level) + radius;
    let lift = |point: Point2, level: f64| {
        ctx.chart
            .lift(point, level)
            .map(|lifted| lifted.point)
            .map_err(|error| {
                trace_error(
                    ctx,
                    None,
                    PlanErrorKind::InvalidInput,
                    &format!("The trace guide leaves its plane: {error}"),
                )
            })
    };
    // A convex prism over a chart polygon, its outward planes lifted.
    let prism = |corners: &[Point2]| -> Result<Option<RemovalVolume>, PlanError> {
        let mut planes = Vec::with_capacity(corners.len() + 2);
        let mut bounds: Option<Aabb3> = None;
        let mut include = |point: Point3| {
            bounds = Some(match bounds {
                None => Aabb3 {
                    min: point,
                    max: point,
                },
                Some(mut bounds) => {
                    bounds.min = bounds.min.min(point);
                    bounds.max = bounds.max.max(point);
                    bounds
                }
            });
        };
        let centre = corners.iter().fold(Point2::ZERO, |sum, p| sum + *p) / corners.len() as f64;
        for (i, &a) in corners.iter().enumerate() {
            let b = corners[(i + 1) % corners.len()];
            let (low, high, side) = (lift(a, bottom)?, lift(a, top)?, lift(b, bottom)?);
            include(low);
            include(high);
            let mut normal = (side - low).cross(high - low);
            if normal.dot(low - lift(centre, bottom)?) < 0.0 {
                normal = -normal;
            }
            let Some(normal) = Unit3::new(normal) else {
                continue;
            };
            planes.push(RemovalPlane { at: low, normal });
        }
        let (mut floor, roof) = (lift(centre, bottom)?, lift(centre, top)?);
        if let Some(up) = Unit3::new(roof - floor) {
            // On a bar's cylinder the floor curves away below the plane at
            // the centre: lower that plane to its lowest corner.
            let mut sag: f64 = 0.0;
            for &corner in corners {
                sag = sag.min(up.get().dot(lift(corner, bottom)? - floor));
            }
            floor += up.get() * sag;
            include(floor);
            planes.push(RemovalPlane {
                at: roof,
                normal: up,
            });
            planes.push(RemovalPlane {
                at: floor,
                normal: Unit3::new(-up.get()).unwrap_or(up),
            });
        }
        Ok(bounds.and_then(|bounds| RemovalVolume::new(bounds, planes)))
    };
    let points = path.points();
    let mut cells = Vec::new();
    for pair in points.windows(2) {
        let along = pair[1] - pair[0];
        let Some(along) = along.try_normalize() else {
            continue;
        };
        let across = along.perp() * radius;
        if let Some(cell) = prism(&[
            pair[0] - across,
            pair[1] - across,
            pair[1] + across,
            pair[0] + across,
        ])? {
            cells.push(cell);
        }
    }
    // Circumscribe the cutter so the prism covers every point it reaches.
    let outer = radius / chipwise_trig::cos(std::f64::consts::PI / VERTEX_SIDES as f64);
    for &point in points {
        let corners: Vec<_> = (0..VERTEX_SIDES)
            .map(|i| {
                let angle = std::f64::consts::TAU * i as f64 / VERTEX_SIDES as f64;
                let (sin, cos) = chipwise_trig::sin_cos(angle);
                point + Point2::new(cos, sin) * outer
            })
            .collect();
        if let Some(cell) = prism(&corners)? {
            cells.push(cell);
        }
    }
    Ok(cells)
}

impl Pattern for Trace {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let rises = self.rises(ctx)?;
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
        if self
            .stepdown
            .is_some_and(|step| !step.is_finite() || step <= 0.0)
        {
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
        let levels = self
            .stepdown
            .map_or(1.0, |step| (travel / step).ceil().max(1.0));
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

            if rises.is_some_and(|r| r.len() != lifted.vertices.len()) {
                return Err(invalid("The projected trace lost a surface station."));
            }
            info.id = id;
            let mut samples: Vec<PoseSample> = Vec::with_capacity(lifted.vertices.len());
            for (i, (_, mut point)) in lifted.vertices.into_iter().enumerate() {
                if let Some(rises) = rises {
                    point.point += point.normal.get() * rises[i];
                }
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
            let ramp_start = self
                .ramp_angle_rad
                .filter(|angle| *angle < std::f64::consts::FRAC_PI_2)
                .zip(entry_level);
            let ramp = ramp_start.and_then(|(angle, above)| {
                ramp_along(
                    path.points(),
                    rises,
                    above,
                    depth,
                    chipwise_trig::tan(angle),
                )
            });
            if rises.is_some() && ramp_start.is_some() && ramp.is_none() {
                return Err(out_of_budget(
                    "The projected entry ramp exceeds its point budget. Increase its angle or use a longer guide.",
                ));
            }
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
                    .lift(self.first_point(), above + rises.map_or(0., |r| r[0]))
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
    fn rises(&self, ctx: &PatternCtx<'_>) -> Result<Option<&[f64]>, PlanError> {
        let TracePath::Projected { guide, rises } = &self.path else {
            return Ok(None);
        };
        if !matches!(
            ctx.chart.offset_model(),
            Some(chipwise_camcore::chart::OffsetModel::Plane)
        ) || rises.len() != guide.points().len()
            || rises.iter().any(|v| !v.is_finite() || *v < 0.)
            || !rises.contains(&0.)
        {
            return Err(trace_error(
                ctx,
                None,
                PlanErrorKind::InvalidInput,
                "A projected trace needs a fixed plane and one finite rise per point, starting at a minimum of zero.",
            ));
        }
        Ok(Some(rises))
    }

    fn first_point(&self) -> Point2 {
        match &self.path {
            TracePath::Continuous(path)
            | TracePath::Projected { guide: path, .. }
            | TracePath::ShortestWrap(path) => path.points()[0],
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
            TracePath::Continuous(path) | TracePath::Projected { guide: path, .. } => {
                return Ok((TraceCurve::new(path.clone(), depth), 0.0));
            }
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
fn ramp_along(
    points: &[Point2],
    rises: Option<&[f64]>,
    above: f64,
    depth: f64,
    slope: f64,
) -> Option<Vec<(Point2, f64)>> {
    let length: f64 = points
        .windows(2)
        .map(|pair| pair[0].distance(pair[1]))
        .sum();
    if points.len() < 2 || !(length > 1e-9) || !(slope > 0.0) || !slope.is_finite() {
        return None;
    }
    let rise = |i: usize| rises.map_or(0., |r| r[i]);
    let mut out = vec![(points[0], above + rise(0))];
    let (mut at, mut here, mut level, mut forward) = (0, points[0], above, true);
    while level > depth {
        let next = if forward { at + 1 } else { at - 1 };
        let span = here.distance(points[next]);
        if level - span * slope <= depth {
            let fraction = (level - depth) / slope / span;
            here += (points[next] - here) * fraction;
            out.push((here, depth + rise(at) + (rise(next) - rise(at)) * fraction));
            // Back to the start along the guide, clearing the ramp's wedge.
            let back_from = if forward { at } else { next };
            out.extend(
                (0..=back_from)
                    .rev()
                    .map(|index| (points[index], depth + rise(index))),
            );
            return Some(out);
        }
        level -= span * slope;
        (at, here) = (next, points[next]);
        out.push((here, level + rise(at)));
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
    use chipwise_camcore::{
        chart::{Chart, CylinderChart, PlaneChart},
        pipeline::CancellationToken,
    };
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::{ChartGeometry as _, Rigid, glam::DQuat, tolerance::ToleranceBudget};
    use chipwise_toolpath::OpId;

    use super::*;

    /// A guide through `points`, plunged in from level zero to `final_level`
    /// in 0.1 mm steps.
    fn stroke(points: &[[f64; 2]], final_level: f64) -> Trace {
        let points = points.iter().copied().map(Point2::from_array).collect();
        Trace {
            path: TracePath::Continuous(Polyline2::new(points).unwrap()),
            start_level: 0.0,
            final_level,
            stepdown: Some(0.1),
            cut_feed_mm_min: 240.0,
            plunge_entry_mm_min: Some(80.0),
            ramp_angle_rad: None,
        }
    }

    /// Each pass's number and tips, and the authorized grooves, of
    /// `pattern` cut with a 0.8 mm ball on `chart`.
    fn engrave(
        chart: &dyn Chart,
        pattern: &Engraving,
    ) -> (Vec<(u32, Vec<Point3>)>, RemovalVolumes) {
        let op = OpId("engraving".into());
        let cutter = Cutter::new(CutterShape::Ball { diameter: 0.8 }, 3.0).unwrap();
        let tolerance = ToleranceBudget::finishing();
        let cancellation = CancellationToken::default();
        let ctx = PatternCtx {
            op: &op,
            chart,
            region: None,
            cutter: &cutter,
            tolerance: &tolerance,
            stock: None,
            depth: 0.0,
            cancellation: &cancellation,
        };
        let passes = pattern
            .generate(&ctx)
            .unwrap()
            .into_iter()
            .map(|pass| match pass {
                Pass::Poses { info, samples } => {
                    (info.id, samples.iter().map(|sample| sample.tip).collect())
                }
                _ => panic!("a trace emits poses"),
            })
            .collect();
        (passes, pattern.authorized_removal(&ctx).unwrap())
    }

    /// Strokes of different depths on a plane are cut level by level, one
    /// stroke after another, numbered as one operation. Each stroke's
    /// groove holds every tip it cuts, to its own depth and a cutter radius
    /// round its segments and corners, and nothing between the strokes.
    #[test]
    fn engraving_numbers_each_strokes_levels_and_authorizes_its_own_groove() {
        let plane = PlaneChart::new(
            Rigid::from_rotation_translation(DQuat::IDENTITY, Point3::ZERO).unwrap(),
        );
        let line = stroke(&[[0.0, 0.0], [4.0, 0.0]], -0.3);
        let bend = stroke(&[[0.0, 2.0], [3.0, 2.0], [3.0, 4.0]], -0.15);
        let (full, _) = engrave(
            &plane,
            &Engraving(vec![
                Trace {
                    stepdown: None,
                    ..line.clone()
                },
                Trace {
                    stepdown: None,
                    ..bend.clone()
                },
            ]),
        );
        assert_eq!(full.len(), 2);
        assert_eq!(full[0].1.last().unwrap().z, -0.3);
        assert_eq!(full[1].1.last().unwrap().z, -0.15);
        let (passes, groove) = engrave(&plane, &Engraving(vec![line, bend]));
        let numbers: Vec<u32> = passes.iter().map(|pass| pass.0).collect();
        assert_eq!(numbers, [0, 1, 2, 3, 4]);
        // Three even levels of the line, then two of the shallower bend.
        let expected = [
            (0.0, -0.1),
            (0.0, -0.2),
            (0.0, -0.3),
            (2.0, -0.075),
            (2.0, -0.15),
        ];
        for ((_, tips), (y, level)) in passes.iter().zip(expected) {
            let last = tips.last().unwrap();
            assert!((last.z - level).abs() < 1e-9, "{last} at {level}");
            assert!(
                (tips[0].y - y).abs() < 1e-9,
                "{} starts stroke {y}",
                tips[0]
            );
        }
        assert!(
            passes
                .iter()
                .flat_map(|pass| &pass.1)
                .all(|&tip| groove.contains(tip))
        );
        // A slab per segment and a prism per vertex: 1 + 2 and 2 + 3.
        assert_eq!(groove.cells().count(), 8);
        for (point, inside) in [
            ([2.0, 0.0, -0.3], true),
            ([2.0, 0.0, 0.3], true),
            ([2.0, 0.0, 0.5], false),
            ([2.0, 1.0, -0.1], false),
            ([1.5, 2.0, -0.1], true),
            ([1.5, 2.0, -0.3], false),
            ([4.3, 0.0, -0.1], true),
            ([4.5, 0.0, -0.1], false),
            // Outside both segments of the bend, within its corner's reach.
            ([3.25, 1.75, -0.1], true),
            ([3.35, 1.65, -0.1], false),
        ] {
            assert_eq!(
                groove.contains(Point3::from_array(point)),
                inside,
                "{point:?}"
            );
        }
    }

    /// On a bar, a ring and a helix of different depths are numbered on
    /// from each other, and their grooves follow the bar's surface down to
    /// each one's own floor. A guide measured modulo the bar's turn
    /// authorizes no groove.
    #[test]
    fn engraving_on_a_bar_lifts_each_groove_through_the_cylinder() {
        let bar = CylinderChart::new(Point3::ZERO, Unit3::X, 3.0, 0.0).unwrap();
        let ring: Vec<_> = (0..=6).map(|i| [2.0, f64::from(i) - 3.0]).collect();
        let helix: Vec<_> = (0..=4)
            .map(|i| [-2.0 + 0.375 * f64::from(i), -1.0 + 0.5 * f64::from(i)])
            .collect();
        let pattern = Engraving(vec![stroke(&ring, -0.1), stroke(&helix, -0.2)]);
        let (passes, groove) = engrave(&bar, &pattern);
        let numbers: Vec<u32> = passes.iter().map(|pass| pass.0).collect();
        assert_eq!(numbers, [0, 1, 2]);
        assert!(
            passes
                .iter()
                .flat_map(|pass| &pass.1)
                .all(|&tip| groove.contains(tip))
        );
        assert_eq!(groove.cells().count(), (6 + 7) + (4 + 5));
        let at = |u: f64, v: f64, level: f64| bar.lift(Point2::new(u, v), level).unwrap().point;
        for (point, inside) in [
            (at(2.0, 0.0, -0.1), true),
            (at(2.0, 0.0, 0.3), true),
            (at(2.0, 0.0, 0.5), false),
            (at(2.0, 0.0, -0.3), false),
            (at(-1.25, 0.0, -0.2), true),
            (at(-1.25, 0.0, -0.3), false),
            (at(0.7, 0.0, -0.05), false),
        ] {
            assert_eq!(groove.contains(point), inside, "{point}");
        }

        let wrapped = Trace {
            path: TracePath::ShortestWrap(
                Polyline2::new(vec![Point2::ZERO, Point2::new(0.0, 2.0)]).unwrap(),
            ),
            ..stroke(&ring, -0.1)
        };
        let (passes, groove) = engrave(&bar, &Engraving(vec![wrapped]));
        assert_eq!(passes.len(), 1);
        assert_eq!(groove.cells().count(), 0);
    }

    /// A ramp falls along the guide, turns back at its far end, and returns
    /// to the start at the level once it reaches it.
    #[test]
    fn ramp_turns_at_the_guide_end_and_returns_to_its_start() {
        let guide = [Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)];
        // 1 mm down at 0.05 mm per mm takes 20 mm: to the end and back again.
        let ramp = ramp_along(&guide, None, 0.0, -1.0, 0.05).unwrap();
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
        let ramp = ramp_along(&guide, None, 0.0, -0.1, 0.05).unwrap();
        assert!(ramp[1].0.distance(Point2::new(2.0, 0.0)) < 1e-9);
        assert_eq!(ramp.last().unwrap(), &(Point2::new(0.0, 0.0), -0.1));
        // Every step falls no faster than the slope.
        for pair in ramp.windows(2) {
            let run = pair[0].0.distance(pair[1].0);
            assert!(pair[0].1 - pair[1].1 <= 0.05 * run + 1e-12);
        }
        assert!(ramp_along(&[Point2::ZERO, Point2::ZERO], None, 0.0, -1.0, 0.05).is_none());
    }

    #[test]
    fn projected_trace_ramp_changes_offset_relative_to_the_profile() {
        let guide = [Point2::ZERO, Point2::new(4., 0.)];
        // Down 1 mm on a 4 mm guide. A 1:4 ramp adds one further
        // millimetre of descent on the outward leg, then rises on return.
        let ramp = ramp_along(&guide, Some(&[1., 0.]), 0., -1.5, 0.25).unwrap();
        assert_eq!(
            ramp,
            vec![
                (Point2::ZERO, 1.),
                (guide[1], -1.),
                (Point2::new(2., 0.), -1.),
                (Point2::ZERO, -0.5)
            ]
        );
    }
}
