//! A pocket with radial walls on a cylinder chart.
//!
//! Each level is cleared by circumferential rows with the tool radial, then
//! its walls are finished with the tool's flank on the wall.
//!
//! Geometry at a level of radius `r`, for a cutter of radius `ρ`:
//!
//! - A radial tool sweeping a row at constant axial position leaves a true
//!   cylindrical floor of width `2ρ`, because the diameter of its end face
//!   that lies along the axis stays at radius `r`. Rows are therefore
//!   circumferential and step along the axis.
//! - The end face of a radial tool reaches `atan(ρ / r)` to either side in
//!   angle, more than the `ρ / r` of a flat development. Clearing rows stop
//!   where that footprint meets the wall at the floor, which keeps the whole
//!   cutter inside a radial wall at every height.
//! - A wall pass holds the tool axis parallel to the wall's radial ruling
//!   and offsets it sideways by `ρ`. The flank then lies on the ruling and
//!   the end face meets the floor radius at the wall, so walls along the
//!   axis and around it are exact. Oblique walls are twisted ruled surfaces
//!   and are approximated along each ruling; the shared gouge check decides.

use chipwise_camcore::{
    chart::OffsetModel,
    link::{LinkOptions, OrderingMode},
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{FingerprintHasher, PlanError, PlanErrorKind, Stage},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{
    Point2, Point3, Unit2, Unit3, Vec2,
    plane2d::{Contour2, OffsetOptions, Region2, Seg2},
    tolerance::ToleranceStage,
};
use chipwise_toolpath::{Feed, MoveKind, MoveTag, PoseSample};

const MAX_LEVELS: f64 = 10_000.0;
const MAX_ROWS: f64 = 100_000.0;
/// Largest cutter radius as a fraction of the floor radius.
const MAX_RADIUS_RATIO: f64 = 0.5;
/// A wall pass keeps separate poses on either side of a corner sharper than this.
const SHARP_TURN_RAD: f64 = 0.35;
/// Height above the previous level at which a ramp starts, in millimetres.
const RAMP_CLEARANCE_MM: f64 = 0.2;
const MAX_RAMP_LEGS: f64 = 2_000.0;
/// Distance of a wall pass's lead point from its path, in cutter radii.
const WALL_LEAD_FRACTION: f64 = 0.75;
/// Height of that lead point above the level's floor, in millimetres.
const WALL_LEAD_LIFT_MM: f64 = 0.5;
/// Spacing of the containment samples on a connection between rows.
const CONNECTOR_SAMPLE_MM: f64 = 0.05;

/// Clear a pocket whose walls are radial to the chart's cylinder.
///
/// The region is given in continuous chart coordinates at the reference
/// radius and must fit inside one period. Levels are signed offsets from the
/// reference radius, so cutting into the part uses negative levels.
#[derive(Debug, Clone, PartialEq)]
pub struct WrappedPocket {
    /// Pocket boundary, with islands as holes, in chart millimetres.
    pub region: Region2,
    /// Level of the material surface, in signed millimetres.
    pub start_level: f64,
    /// Level of the pocket floor, below the start level.
    pub final_level: f64,
    /// Maximum level change per cut in millimetres.
    pub stepdown: f64,
    /// Maximum axial distance between clearing rows in millimetres.
    pub stepover: f64,
    /// Stock left on the walls in millimetres.
    pub wall_allowance: f64,
    /// Steepest descent of the ramp into each level, in radians.
    pub ramp_angle: f64,
    /// Finish the walls of each level with the tool's flank.
    pub wall_pass: bool,
    /// Tool-tip feed in millimetres per minute.
    pub cut_feed_mm_min: f64,
}

/// Finish each level before descending, in the generated row order.
pub fn link_options() -> LinkOptions {
    LinkOptions {
        ordering: OrderingMode::ByDepth,
        ..LinkOptions::default()
    }
}

/// Largest amount, as a fraction of the cutter radius, by which a radial
/// flat end face exceeds a circle of that radius once the circumferential
/// coordinate is scaled to make the two agree on both axes.
fn footprint_excess(ratio: f64) -> f64 {
    let full = chipwise_trig::atan(ratio);
    (1..32)
        .map(|i| {
            let s = f64::from(i) / 32.0;
            chipwise_trig::atan(ratio * s) / full - s
        })
        .fold(0.0, f64::max)
}

struct Level {
    depth: f64,
    radius: f64,
}

impl WrappedPocket {
    fn error(
        ctx: &PatternCtx<'_>,
        location: Option<Point3>,
        kind: PlanErrorKind,
        message: impl Into<String>,
    ) -> PlanError {
        PlanError::new(ctx.op, Stage::Pattern, location, kind, message)
    }

    fn levels(
        &self,
        ctx: &PatternCtx<'_>,
        reference: f64,
        cutter: f64,
    ) -> Result<Vec<Level>, PlanError> {
        let invalid = |message: &str| Self::error(ctx, None, PlanErrorKind::InvalidInput, message);
        let finite_positive = |value: f64| value.is_finite() && value > 0.0;
        if !self.start_level.is_finite()
            || !self.final_level.is_finite()
            || self.final_level >= self.start_level
        {
            return Err(invalid(
                "Supply finite pocket levels with the floor below the start.",
            ));
        }
        if !finite_positive(self.stepdown) || !finite_positive(self.stepover) {
            return Err(invalid(
                "Pocket stepdown and stepover must be finite and positive.",
            ));
        }
        if !finite_positive(self.cut_feed_mm_min) {
            return Err(invalid("Pocket cut feed must be finite and positive."));
        }
        if !(self.ramp_angle > 0.0 && self.ramp_angle < std::f64::consts::FRAC_PI_2) {
            return Err(invalid("Pocket ramp angle must be between 0° and 90°."));
        }
        if !self.wall_allowance.is_finite() || self.wall_allowance < 0.0 {
            return Err(invalid(
                "Pocket wall allowance must be finite and nonnegative.",
            ));
        }
        let floor = reference + self.final_level;
        if floor <= 0.0 || cutter > MAX_RADIUS_RATIO * floor {
            return Err(Self::error(
                ctx,
                None,
                PlanErrorKind::ToleranceNotAchievable,
                format!(
                    "The pocket floor radius of {floor:.3} mm is too close to the axis for a {:.3} mm cutter. Use an indexed operation.",
                    2.0 * cutter
                ),
            ));
        }
        let travel = self.start_level - self.final_level;
        let count = (travel / self.stepdown).ceil().max(1.0);
        if count > MAX_LEVELS {
            return Err(invalid(
                "Pocket stepdown exceeds the supported level count.",
            ));
        }
        Ok((1..=count as u32)
            .map(|i| {
                let depth = if f64::from(i) == count {
                    self.final_level
                } else {
                    self.start_level - travel * f64::from(i) / count
                };
                Level {
                    depth,
                    radius: reference + depth,
                }
            })
            .collect())
    }

    /// The region with its circumferential coordinate scaled, as closed
    /// polygons, and the chord error of the polygons in scaled millimetres.
    fn scaled(&self, ctx: &PatternCtx<'_>, scale: f64, flatten: f64) -> Result<Region2, PlanError> {
        let failed = |error: chipwise_geom::plane2d::Plane2dError| {
            Self::error(ctx, None, PlanErrorKind::InvalidInput, error.to_string())
        };
        let mut loops = Vec::new();
        for component in self.region.components() {
            for contour in std::iter::once(&component.outer).chain(&component.holes) {
                let points = contour.flatten(flatten).map_err(failed)?;
                let points: Vec<_> = points
                    .points()
                    .iter()
                    .map(|p| Point2::new(p.x, p.y * scale))
                    .collect();
                let segments = points
                    .windows(2)
                    .filter(|pair| pair[0] != pair[1])
                    .map(|pair| Seg2::Line {
                        from: pair[0],
                        to: pair[1],
                    })
                    .collect();
                loops.push(Contour2::new(segments, true, 1e-9).map_err(failed)?);
            }
        }
        Region2::from_contours(loops, 1e-9).map_err(failed)
    }

    /// Append the lift of a straight chart run whose depth varies linearly.
    /// The first point is omitted when it repeats the last sample.
    #[allow(clippy::too_many_arguments)]
    fn run(
        &self,
        ctx: &PatternCtx<'_>,
        from: (Point2, f64),
        to: (Point2, f64),
        reference: f64,
        kind: MoveKind,
        tolerance: f64,
        samples: &mut Vec<PoseSample>,
    ) -> Result<(), PlanError> {
        let radius = reference + from.1.max(to.1);
        // The chord of a circular run of angle a at radius r deviates by r a² / 8.
        let max_angle = (8.0 * tolerance / radius)
            .sqrt()
            .min(std::f64::consts::FRAC_PI_4);
        let angle = ((to.0.y - from.0.y) / reference).abs();
        let pieces = (angle / max_angle).ceil().max(1.0) as usize;
        // Circumscribe the arc so no chord dips below the programmed radius.
        let raise = radius * (1.0 / chipwise_trig::cos(0.5 * angle / pieces as f64) - 1.0);
        for step in usize::from(!samples.is_empty())..=pieces {
            let t = step as f64 / pieces as f64;
            let depth = from.1 + (to.1 - from.1) * t + raise;
            let at = ctx
                .chart
                .lift(from.0.lerp(to.0, t), depth)
                .map_err(|error| {
                    PlanError::new(
                        ctx.op,
                        Stage::Chart,
                        None,
                        PlanErrorKind::InvalidInput,
                        error.to_string(),
                    )
                })?;
            let mut sample = self.sample(at.point, at.normal);
            sample.kind = if step == 0 { MoveKind::Cut } else { kind };
            samples.push(sample);
        }
        Ok(())
    }

    fn sample(&self, tip: Point3, axis: Unit3) -> PoseSample {
        PoseSample {
            tip,
            axis,
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(self.cut_feed_mm_min),
            contact: None,
            tag: MoveTag::default(),
        }
    }

    /// Circumferential clearing rows of one level, stepping along the axis.
    ///
    /// Rows join into one serpentine pass while the straight connection
    /// between them stays inside the cleared footprint, and the pass carries
    /// on from the level above while the way to its first row is cleared.
    /// Each level is entered by a back-and-forth ramp along its first row.
    /// One continuous pass matters: the linker certifies a new piece against
    /// stock that may not yet include the pieces just before it.
    #[allow(clippy::too_many_arguments)]
    fn rows(
        &self,
        ctx: &PatternCtx<'_>,
        level: &Level,
        above: f64,
        reference: f64,
        cutter: f64,
        tolerance: f64,
        carried: Option<Open>,
        passes: &mut Vec<Pass>,
    ) -> Result<Option<Open>, PlanError> {
        let invalid = |error: chipwise_geom::plane2d::Plane2dError| {
            Self::error(ctx, None, PlanErrorKind::InvalidInput, error.to_string())
        };
        let ratio = cutter / level.radius;
        // Scale arc length so the footprint's two half-widths are both the cutter radius.
        let scale = cutter / (reference * chipwise_trig::atan(ratio));
        let flatten = 0.25 * tolerance;
        let region = self.scaled(ctx, scale, flatten)?;
        let margin = cutter * (1.0 + footprint_excess(ratio)) + self.wall_allowance + flatten;
        let eroded = region
            .offset(-margin, OffsetOptions::default())
            .map_err(invalid)?
            .region;
        if eroded.components().is_empty() {
            if let Some(mut carried) = carried {
                self.finish_rows(ctx, level, &mut carried.samples, passes)?;
            }
            return Ok(None);
        }
        let bounds = eroded.bounds();
        let width = bounds.max.x - bounds.min.x;
        let count = (width / self.stepover).ceil().max(1.0);
        if count > MAX_ROWS {
            return Err(Self::error(
                ctx,
                None,
                PlanErrorKind::InvalidInput,
                "Pocket stepover exceeds the supported row count.",
            ));
        }
        let count = count as u32;
        // Rows exactly on the eroded boundary would be collinear with it.
        let inset = (0.25 * tolerance).min(0.25 * width);
        let (first, width) = (bounds.min.x + inset, width - 2.0 * inset);
        let (low, high) = (bounds.min.y - 1.0, bounds.max.y + 1.0);
        let lift = 0.5 * tolerance;
        // The pass continues from the level above while the way down is cleared.
        let mut carried = carried;
        let mut samples = carried
            .as_mut()
            .map(|open| std::mem::take(&mut open.samples))
            .unwrap_or_default();
        // The last chart point of this level, in scaled coordinates.
        let mut last: Option<Point2> = None;
        for row in 0..count {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let u = if count == 1 {
                first + 0.5 * width
            } else {
                first + width * f64::from(row) / f64::from(count - 1)
            };
            let line = Seg2::Line {
                from: Point2::new(u, low),
                to: Point2::new(u, high),
            };
            let mut intervals = eroded.segment_intervals(line).map_err(invalid)?;
            let at = |t: f64| Point2::new(u, low + (high - low) * t);
            if last.is_some_and(|last| last.y > 0.5 * (low + high)) {
                intervals.reverse();
            }
            for interval in intervals {
                let (mut from, mut to) = (at(interval.start), at(interval.end));
                // A row shorter than the lift tolerance removes nothing a neighbour leaves.
                if (to.y - from.y).abs() / scale <= tolerance {
                    continue;
                }
                if last.is_some_and(|last| last.distance(to) < last.distance(from)) {
                    std::mem::swap(&mut from, &mut to);
                }
                let chart = |q: Point2| Point2::new(q.x, q.y / scale);
                let joined = match last {
                    Some(last) if last == from => true,
                    // Rows end on the eroded boundary, so a connection may run
                    // along it. Sample it densely against the filled region.
                    Some(last) => connects(&eroded, last, from),
                    None => false,
                };
                if joined {
                    if let Some(last) = last.filter(|&last| last != from) {
                        self.run(
                            ctx,
                            (chart(last), level.depth),
                            (chart(from), level.depth),
                            reference,
                            MoveKind::Cut,
                            lift,
                            &mut samples,
                        )?;
                    }
                } else {
                    // Ramp back and forth along the row from the level above.
                    let start = above + RAMP_CLEARANCE_MM;
                    let drop = start - level.depth;
                    let length = (to.y - from.y).abs() / scale * (level.radius / reference);
                    let legs = (drop / (length * chipwise_trig::tan(self.ramp_angle)))
                        .ceil()
                        .max(1.0);
                    if !legs.is_finite() || legs > MAX_RAMP_LEGS {
                        let location = ctx.chart.lift(chart(from), level.depth).ok();
                        return Err(Self::error(
                            ctx,
                            location.map(|at| at.point),
                            PlanErrorKind::RegionEmpty,
                            "A pocket row is too short to ramp into at this stepdown.",
                        ));
                    }
                    let legs = legs as u32;
                    let entry = if legs % 2 == 1 { to } else { from };
                    let reached = carried.take().and_then(|open| {
                        let last = open.last?;
                        let target = Point2::new(entry.x, entry.y / scale * open.scale);
                        connects(&open.eroded, last, target)
                            .then_some((Point2::new(last.x, last.y / open.scale), open.last_depth))
                    });
                    match reached {
                        Some(from) => self.run(
                            ctx,
                            from,
                            (chart(entry), start),
                            reference,
                            MoveKind::Cut,
                            lift,
                            &mut samples,
                        )?,
                        None => self.finish_rows(ctx, level, &mut samples, passes)?,
                    }
                    for leg in 0..legs {
                        // The last leg arrives at the start of the row.
                        let ends = if (legs - leg) % 2 == 1 {
                            (to, from)
                        } else {
                            (from, to)
                        };
                        let depth = |i: u32| start - drop * f64::from(i) / f64::from(legs);
                        self.run(
                            ctx,
                            (chart(ends.0), depth(leg)),
                            (chart(ends.1), depth(leg + 1)),
                            reference,
                            MoveKind::Ramp,
                            lift,
                            &mut samples,
                        )?;
                    }
                }
                self.run(
                    ctx,
                    (chart(from), level.depth),
                    (chart(to), level.depth),
                    reference,
                    MoveKind::Cut,
                    lift,
                    &mut samples,
                )?;
                last = Some(to);
            }
        }
        Ok(Some(Open {
            samples,
            last,
            last_depth: level.depth,
            eroded,
            scale,
        }))
    }

    fn finish_rows(
        &self,
        ctx: &PatternCtx<'_>,
        level: &Level,
        samples: &mut Vec<PoseSample>,
        passes: &mut Vec<Pass>,
    ) -> Result<(), PlanError> {
        if samples.len() >= 2 {
            let mut info = PassInfo::cut(next_id(ctx, passes)?, level.depth);
            info.prepared_entry = true;
            passes.push(Pass::Poses {
                info,
                samples: std::mem::take(samples),
            });
        }
        samples.clear();
        Ok(())
    }

    /// Flank passes along every wall of one level.
    #[allow(clippy::too_many_arguments)]
    fn walls(
        &self,
        ctx: &PatternCtx<'_>,
        level: &Level,
        reference: f64,
        cutter: f64,
        tolerance: f64,
        open: &mut Open,
        passes: &mut Vec<Pass>,
    ) -> Result<(), PlanError> {
        // Develop the level isometrically: arc length at the level's own radius.
        let scale = level.radius / reference;
        let flatten = 0.25 * tolerance;
        let region = self.scaled(ctx, scale, flatten)?;
        let offset = cutter + self.wall_allowance + flatten;
        let eroded = region
            .offset(-offset, OffsetOptions::default())
            .map_err(|error| {
                Self::error(ctx, None, PlanErrorKind::InvalidInput, error.to_string())
            })?
            .region;
        let max_angle = (8.0 * 0.5 * tolerance / (level.radius + cutter)).sqrt();
        for component in eroded.components() {
            let loops = std::iter::once((&component.outer, true))
                .chain(component.holes.iter().map(|hole| (hole, false)));
            for (contour, outer) in loops {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                let failed = |error: chipwise_geom::plane2d::Plane2dError| {
                    Self::error(ctx, None, PlanErrorKind::InvalidInput, error.to_string())
                };
                // Climb milling with a right-hand spindle: around the pocket
                // counterclockwise seen from the tool. The chart is seen
                // from the tool with its arc coordinate mirrored.
                let contour = if contour.is_ccw() == outer {
                    contour.reversed()
                } else {
                    contour.clone()
                };
                let points = contour.flatten(flatten).map_err(failed)?;
                let mut points = points.points().to_vec();
                if points.first() == points.last() {
                    points.pop();
                }
                if points.len() < 3 {
                    continue;
                }
                // Start in the middle of the longest edge, away from corners
                // that the clearing rows cannot reach.
                let n = points.len();
                let longest = (0..n)
                    .max_by(|&a, &b| {
                        let length = |i: usize| points[i].distance(points[(i + 1) % n]);
                        length(a).total_cmp(&length(b))
                    })
                    .unwrap_or(0);
                let middle = points[longest].midpoint(points[(longest + 1) % n]);
                points.rotate_left((longest + 1) % n);
                points.insert(0, middle);
                // Both loop kinds now run with the pocket interior on their right.
                let n = points.len();
                let inward: Vec<Vec2> = (0..n)
                    .map(|i| {
                        let edge = points[(i + 1) % n] - points[i];
                        Vec2::new(edge.y, -edge.x).normalize()
                    })
                    .collect();
                let mut stations: Vec<(Point2, Vec2)> = Vec::with_capacity(n + 2);
                for i in 0..n {
                    let (before, after) = (inward[(i + n - 1) % n], inward[i]);
                    if turn_between(before, after) < SHARP_TURN_RAD {
                        stations.push((points[i], (before + after).normalize()));
                    } else {
                        stations.push((points[i], before));
                        stations.push((points[i], after));
                    }
                }
                stations.push(stations[0]);
                let mut samples: Vec<PoseSample> = Vec::new();
                for pair in stations.windows(2) {
                    let [(qa, na), (qb, nb)] = [pair[0], pair[1]];
                    let contact = |q: Point2, normal: Vec2| q - normal * offset;
                    let turn = ((contact(qb, nb).y - contact(qa, na).y) / level.radius).abs()
                        + turn_between(na, nb);
                    let pieces = (turn / max_angle).ceil().max(1.0) as usize;
                    // Circumscribe the floor as the ruling turns, as for the rows.
                    let raise =
                        level.radius * (1.0 / chipwise_trig::cos(0.5 * turn / pieces as f64) - 1.0);
                    let first = usize::from(!samples.is_empty());
                    for step in first..=pieces {
                        let t = step as f64 / pieces as f64;
                        let normal = na.lerp(nb, t).normalize();
                        let q = contact(qa.lerp(qb, t), normal);
                        let mut pose =
                            self.flank(ctx, level, Point2::new(q.x, q.y / scale), normal, offset)?;
                        pose.tip += pose.axis.get() * raise;
                        samples.push(pose);
                    }
                }
                samples.dedup_by(|b, a| a.tip == b.tip && a.axis == b.axis);
                if samples.len() < 2 {
                    continue;
                }
                // Close the loop exactly, then lead on and off the wall from
                // a radial pose inside the cleared rows.
                let first = samples[0].clone();
                if let Some(last) = samples.last_mut() {
                    *last = first;
                }
                let foot = stations[0].0 - stations[0].1 * offset;
                let foot = Point2::new(foot.x, foot.y / scale);
                let tangent = |direction| {
                    ctx.chart
                        .lift_tangent(foot, level.depth, direction)
                        .map_err(|error| {
                            PlanError::new(
                                ctx.op,
                                Stage::Chart,
                                None,
                                PlanErrorKind::InvalidInput,
                                error.to_string(),
                            )
                        })
                };
                let (axial, around) = (tangent(Unit2::X)?, tangent(Unit2::Y)?);
                let inside = stations[0].0 + stations[0].1 * (WALL_LEAD_FRACTION * cutter);
                let inside = Point2::new(inside.x, inside.y / scale);
                let lifted = level.depth + WALL_LEAD_LIFT_MM;
                let at = ctx.chart.lift(inside, lifted).map_err(|error| {
                    PlanError::new(
                        ctx.op,
                        Stage::Chart,
                        None,
                        PlanErrorKind::InvalidInput,
                        error.to_string(),
                    )
                })?;
                // Lead on and off the wall by translation alone: turn from the
                // radial pose to the wall's ruling while still clear of it.
                let radial = self.sample(at.point, at.normal);
                let station = samples[0].clone();
                let clear = (axial.get() * stations[0].1.x + around.get() * stations[0].1.y)
                    * (WALL_LEAD_FRACTION * cutter)
                    + station.axis.get() * WALL_LEAD_LIFT_MM;
                let mut tilted = station.clone();
                tilted.tip += clear;
                let pieces = (radial.axis.angle_to(&tilted.axis) / max_angle)
                    .ceil()
                    .max(1.0);
                let turn = |from: &PoseSample, to: &PoseSample| -> Vec<PoseSample> {
                    (1..=pieces as u32)
                        .map(|i| {
                            let t = f64::from(i) / pieces;
                            let axis = from.axis.get().lerp(to.axis.get(), t);
                            let mut pose = to.clone();
                            pose.tip = from.tip.lerp(to.tip, t);
                            pose.axis = Unit3::new(axis).unwrap_or(to.axis);
                            pose.kind = MoveKind::Lead;
                            pose
                        })
                        .collect()
                };
                let mut on = vec![radial.clone()];
                on.extend(turn(&radial, &tilted));
                samples[0].kind = MoveKind::Lead;
                on.append(&mut samples);
                tilted.kind = MoveKind::Lead;
                on.push(tilted.clone());
                on.extend(turn(&tilted, &radial));
                let mut samples = on;
                // Continue from the rows while the way to the lead point is cleared.
                // Otherwise the walls start a pass of their own.
                let entry = Point2::new(inside.x, inside.y * open.scale);
                match open
                    .last
                    .filter(|&last| connects(&open.eroded, last, entry))
                {
                    Some(last) => {
                        self.run(
                            ctx,
                            (Point2::new(last.x, last.y / open.scale), level.depth),
                            (inside, lifted),
                            reference,
                            MoveKind::Cut,
                            0.5 * tolerance,
                            &mut open.samples,
                        )?;
                        open.samples.pop();
                    }
                    None => self.finish_rows(ctx, level, &mut open.samples, passes)?,
                }
                open.samples.append(&mut samples);
                open.last = Some(entry);
                open.last_depth = lifted;
            }
        }
        Ok(())
    }

    /// The pose whose flank lies on the wall ruling through a chart point.
    fn flank(
        &self,
        ctx: &PatternCtx<'_>,
        level: &Level,
        contact: Point2,
        inward: Vec2,
        offset: f64,
    ) -> Result<PoseSample, PlanError> {
        let failed = |error: chipwise_geom::GeomError| {
            PlanError::new(
                ctx.op,
                Stage::Chart,
                None,
                PlanErrorKind::InvalidInput,
                error.to_string(),
            )
        };
        let at = ctx.chart.lift(contact, level.depth).map_err(failed)?;
        let axial = ctx
            .chart
            .lift_tangent(contact, level.depth, Unit2::X)
            .map_err(failed)?;
        let around = ctx
            .chart
            .lift_tangent(contact, level.depth, Unit2::Y)
            .map_err(failed)?;
        let tip = at.point + (axial.get() * inward.x + around.get() * inward.y) * offset;
        Ok(self.sample(tip, at.normal))
    }
}

/// A pass under construction and the cleared footprint it may travel in.
struct Open {
    samples: Vec<PoseSample>,
    /// Last chart point, with the arc coordinate in the rows' scaled units.
    last: Option<Point2>,
    /// Tool-centre region the level's rows keep clear, in the same units.
    eroded: Region2,
    scale: f64,
    /// Level of the last sample, in signed millimetres.
    last_depth: f64,
}

/// Whether a straight tool-centre move stays inside a cleared region.
/// Rows end on the region's boundary, so a move may run along it; sample
/// it densely against the filled area instead of intersecting edges.
fn connects(region: &Region2, from: Point2, to: Point2) -> bool {
    let steps = (from.distance(to) / CONNECTOR_SAMPLE_MM).ceil().max(1.0);
    (0..=steps as u32).all(|i| {
        let p = from.lerp(to, f64::from(i) / steps);
        region.signed_clearance_within(p, 1e-3) >= -1e-6
    })
}

/// Unsigned angle between two plane directions, in radians.
fn turn_between(a: Vec2, b: Vec2) -> f64 {
    chipwise_trig::atan2(a.perp_dot(b).abs(), a.dot(b))
}

fn next_id(ctx: &PatternCtx<'_>, passes: &[Pass]) -> Result<u32, PlanError> {
    u32::try_from(passes.len()).map_err(|_| {
        PlanError::new(
            ctx.op,
            Stage::Pattern,
            None,
            PlanErrorKind::InvalidInput,
            "Too many pocket passes.",
        )
    })
}

impl Pattern for WrappedPocket {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let Some(OffsetModel::Cylinder { radius: reference }) = ctx.chart.offset_model() else {
            return Err(Self::error(
                ctx,
                None,
                PlanErrorKind::InvalidInput,
                "A wrapped pocket needs a cylinder chart.",
            ));
        };
        let cutter = match *ctx.cutter.shape() {
            CutterShape::Flat { diameter } | CutterShape::Bull { diameter, .. } => 0.5 * diameter,
            _ => {
                return Err(Self::error(
                    ctx,
                    None,
                    PlanErrorKind::InvalidInput,
                    "A wrapped pocket needs a flat or bull-nose end mill.",
                ));
            }
        };
        let bounds = self.region.bounds();
        let location = ctx
            .chart
            .lift(bounds.min.midpoint(bounds.max), self.start_level)
            .ok()
            .map(|at| at.point);
        if self.region.components().is_empty() {
            return Err(Self::error(
                ctx,
                location,
                PlanErrorKind::RegionEmpty,
                "The wrapped pocket has no area.",
            ));
        }
        let levels = self.levels(ctx, reference, cutter)?;
        let floor = levels.last().map_or(reference, |level| level.radius);
        let period = std::f64::consts::TAU * reference;
        // The widest footprint, at the floor, must not meet itself around the part.
        let reach = 2.0 * reference * chipwise_trig::atan(cutter / floor);
        if bounds.max.y - bounds.min.y > period - reach {
            return Err(Self::error(
                ctx,
                location,
                PlanErrorKind::InvalidInput,
                "The pocket region must fit inside one turn of the cylinder. A band around the whole part is not supported yet.",
            ));
        }
        let tolerance = ctx.tolerance.share(ToleranceStage::Tessellation);
        let mut passes = Vec::new();
        let mut above = self.start_level;
        let mut open: Option<Open> = None;
        for level in &levels {
            let before = passes.len();
            let cut = open.as_ref().map_or(0, |open| open.samples.len());
            open = self.rows(
                ctx,
                level,
                above,
                reference,
                cutter,
                tolerance,
                open,
                &mut passes,
            )?;
            above = level.depth;
            if let Some(open) = &mut open
                && self.wall_pass
            {
                self.walls(ctx, level, reference, cutter, tolerance, open, &mut passes)?;
            }
            if passes.len() == before && open.as_ref().is_none_or(|open| open.samples.len() == cut)
            {
                return Err(Self::error(
                    ctx,
                    location,
                    PlanErrorKind::RegionEmpty,
                    format!(
                        "The {:.3} mm cutter does not fit the pocket at radius {:.3} mm.",
                        2.0 * cutter,
                        level.radius
                    ),
                ));
            }
        }
        if let (Some(mut open), Some(floor)) = (open, levels.last()) {
            self.finish_rows(ctx, floor, &mut open.samples, &mut passes)?;
        }
        Ok(passes)
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/wrapped-pocket");
        h.write_value(&self.region);
        for value in [
            self.start_level,
            self.final_level,
            self.stepdown,
            self.stepover,
            self.wall_allowance,
            self.cut_feed_mm_min,
            self.ramp_angle,
        ] {
            h.write_f64(value);
        }
        h.write_u64(u64::from(self.wall_pass));
    }
}
