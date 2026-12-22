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
    plane2d::{BooleanOp, Contour2, OffsetOptions, Region2, Seg2},
    tolerance::ToleranceStage,
};
use chipwise_toolpath::{Feed, MoveKind, MoveTag, PoseSample};

mod lead;
mod slot;
pub use slot::SlotEnds;

const MAX_LEVELS: f64 = 10_000.0;
const MAX_ROWS: f64 = 100_000.0;
/// Largest cutter radius as a fraction of the floor radius.
const MAX_RADIUS_RATIO: f64 = 0.5;
/// A wall pass keeps separate poses on either side of a corner sharper than this.
const SHARP_TURN_RAD: f64 = 0.35;
/// Height above the previous level at which a ramp starts, in millimetres.
const RAMP_CLEARANCE_MM: f64 = 0.2;
/// Height above the material surface at which the first ramp starts, in
/// millimetres. Incoming stock from earlier operations is modelled more
/// coarsely than the blank, so the entry keeps clear of its resolution.
const ENTRY_CLEARANCE_MM: f64 = 1.0;
const MAX_RAMP_LEGS: f64 = 2_000.0;
/// Preferred distance of a wall pass's lead point from its path, in cutter radii.
const WALL_LEAD_FRACTION: f64 = 0.75;
/// Height of that lead point above the level's floor, in millimetres.
const WALL_LEAD_LIFT_MM: f64 = 0.5;
/// Most turns a wound pocket region may make round the part.
pub(super) const MAX_WINDING_TURNS: u16 = 64;

/// Turns repeated to either side of a region that runs around the part.
const TURNS: i32 = 2;
/// Parameter tolerance at the ends of a clipped line.
const SPAN_EPS: f64 = 1e-9;
/// Distance within which wall chains meet across the turn's ends, in mm.
const SEAM_JOIN_MM: f64 = 1e-4;

/// Clear a pocket whose walls are radial to the chart's cylinder.
///
/// The region is given in continuous chart coordinates at the reference
/// radius. A helical groove may wind past a turn if the cutter can
/// clear the neighbouring turn. Levels are signed offsets from the
/// reference radius, so cutting into the part uses negative levels. This
/// pattern supplies the exact radial poses. Use [`chipwise_camcore::axis::SolverAxes`].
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
    /// The region spans one full turn and carries on across its edges in
    /// the arc coordinate, as a groove around the part does. Those edges
    /// are not walls.
    pub around: bool,
    /// A pair of picked semicircular end floors for a cutter-width slot.
    pub slot_ends: Option<SlotEnds>,
}

/// Finish each level before descending, in the generated row order.
pub fn link_options() -> LinkOptions {
    LinkOptions {
        schedule: chipwise_camcore::link::ScheduleOptions {
            ordering: OrderingMode::ByDepth,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Largest amount, as a fraction of the cutter radius, by which a radial
/// flat end face exceeds a circle of that radius once the circumferential
/// coordinate is scaled to make the two agree on both axes.
fn footprint_excess(ratio: f64) -> f64 {
    // The excess atan(r s) / atan(r) - s is concave on [0, 1].
    // Its derivative vanishes at the unique maximum. A fixed sample
    // grid would underestimate the required margin between samples.
    let full = chipwise_trig::atan(ratio);
    let s = ((ratio / full - 1.).max(0.).sqrt() / ratio).min(1.);
    (chipwise_trig::atan(ratio * s) / full - s).max(0.) + 16. * f64::EPSILON
}

struct Level {
    depth: f64,
    radius: f64,
}

impl WrappedPocket {
    // A centreline slot uses the flanks of the tool as both finished
    // walls. Never substitute it for an offset path with stock to leave.
    fn require_full_width_cut(&self, ctx: &PatternCtx<'_>) -> Result<(), PlanError> {
        if self.wall_allowance > 0. {
            return Err(Self::error(
                ctx,
                None,
                PlanErrorKind::CutterTooLarge,
                format!(
                    "The cutter cannot leave {} mm on each wall here. Set Leave on walls to zero for a full-width slot.",
                    self.wall_allowance
                ),
            ));
        }
        Ok(())
    }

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
                    "The pocket floor radius of {floor:.3} mm is too close to the axis for a {:.3} mm cutter. Choose a cutter of at most {:.3} mm.",
                    2.0 * cutter,
                    2.0 * MAX_RADIUS_RATIO * floor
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
    /// polygons within `flatten` of its curves. A region that runs around
    /// the part is repeated over neighbouring turns of `period` chart
    /// millimetres, so its arc edges join the next turn instead of bounding it.
    fn scaled(
        &self,
        ctx: &PatternCtx<'_>,
        scale: f64,
        flatten: f64,
        period: f64,
    ) -> Result<Region2, PlanError> {
        let failed = |error: chipwise_geom::plane2d::Plane2dError| {
            Self::error(ctx, None, PlanErrorKind::InvalidInput, error.to_string())
        };
        let turns = if self.around { -TURNS..=TURNS } else { 0..=0 };
        // Union even and odd copies on a single grid. Sequential
        // clipping rounds one seam before its mate and can leave a gap.
        // Globally closing that gap would fill genuine narrow exclusions.
        let mut copies = [Vec::new(), Vec::new()];
        let bounds = self.region.bounds();
        for turn in turns {
            let shift = f64::from(turn) * period;
            let loops = &mut copies[turn.rem_euclid(2) as usize];
            for component in self.region.components() {
                for contour in std::iter::once(&component.outer).chain(&component.holes) {
                    let points = contour.flatten(flatten).map_err(failed)?;
                    let points: Vec<_> = points
                        .points()
                        .iter()
                        .map(|p| {
                            // Share the exact same seam coordinate at both
                            // ends within the chart's construction budget.
                            let y = if self.around
                                && p.y == bounds.max.y
                                && ((bounds.max.y - bounds.min.y) - period).abs() <= 1e-7
                            {
                                bounds.min.y + f64::from(turn + 1) * period
                            } else {
                                p.y + shift
                            };
                            Point2::new(p.x, y * scale)
                        })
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
        }
        let [even, odd] = copies;
        let region = Region2::from_contours(even, 1e-9).map_err(failed)?;
        if odd.is_empty() {
            return Ok(region);
        }
        let other = Region2::from_contours(odd, 1e-9).map_err(failed)?;
        let region = region
            .boolean(&other, BooleanOp::Union, OffsetOptions::default())
            .map_err(failed)?
            .region;
        Ok(region)
    }

    /// Whether the region, wound round the cylinder, comes within `reach`
    /// chart millimetres of itself one or more turns of `period` on.
    fn meets_itself(
        &self,
        ctx: &PatternCtx<'_>,
        period: f64,
        reach: f64,
    ) -> Result<bool, PlanError> {
        let failed = |error: chipwise_geom::plane2d::Plane2dError| {
            Self::error(ctx, None, PlanErrorKind::InvalidInput, error.to_string())
        };
        let bounds = self.region.bounds();
        let turns = ((bounds.max.y - bounds.min.y + reach) / period).ceil();
        if !turns.is_finite() || turns > f64::from(MAX_WINDING_TURNS) {
            return Ok(true);
        }
        let flatten = 0.25 * ctx.tolerance.share(ToleranceStage::Tessellation);
        let grown = self
            .region
            .offset(0.5 * reach, OffsetOptions::default())
            .map_err(failed)?
            .region;
        for turn in 1..=turns as u32 {
            let shift = f64::from(turn) * period;
            let mut loops = Vec::new();
            for component in grown.components() {
                for contour in std::iter::once(&component.outer).chain(&component.holes) {
                    let points = contour.flatten(flatten).map_err(failed)?;
                    let segments = points
                        .points()
                        .windows(2)
                        .filter(|pair| pair[0] != pair[1])
                        .map(|pair| Seg2::Line {
                            from: Point2::new(pair[0].x, pair[0].y + shift),
                            to: Point2::new(pair[1].x, pair[1].y + shift),
                        })
                        .collect();
                    loops.push(Contour2::new(segments, true, 1e-9).map_err(failed)?);
                }
            }
            let next = Region2::from_contours(loops, 1e-9).map_err(failed)?;
            let overlap = grown
                .boolean(&next, BooleanOp::Intersection, OffsetOptions::default())
                .map_err(failed)?
                .region;
            if !overlap.components().is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The scaled arc interval of one turn, starting at the region's lowest
    /// arc coordinate, for a region that runs around the part.
    fn turn(&self, scale: f64, period: f64) -> Option<(f64, f64)> {
        let start = self.region.bounds().min.y * scale;
        self.around.then_some((start, start + period * scale))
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
            let q = from.0.lerp(to.0, t);
            let mut depth = from.1 + (to.1 - from.1) * t;
            if let Some(ends) = self.slot_ends {
                depth = depth.max(ends.support(q, reference));
            }
            let at = ctx.chart.lift(q, depth + raise).map_err(|error| {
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
        wound: bool,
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
        let period = std::f64::consts::TAU * reference;
        let region = self.scaled(ctx, scale, flatten, period)?;
        let margin = cutter * (1.0 + footprint_excess(ratio)) + self.wall_allowance + flatten;
        let mut eroded = region
            .offset(-margin, OffsetOptions::default())
            .map_err(invalid)?
            .region;
        // A groove as wide as the cutter can take a single centreline row.
        let slot = eroded.components().is_empty();
        if slot {
            eroded = region
                .offset(-(cutter - SLOT_FIT_MM), OffsetOptions::default())
                .map_err(invalid)?
                .region;
            if eroded.components().is_empty() {
                // Let the caller report an unreachable level. Finishing
                // a carried row here would count a cut at the wrong depth.
                return Ok(None);
            }
            self.require_full_width_cut(ctx)?;
        }
        // Rows run round the part. A region that winds round it, as a
        // helical groove does, and a slot have them run along it instead
        // (#354).
        let slant = if wound || slot {
            slant(&eroded, flatten).map_err(invalid)?
        } else {
            0.0
        };
        let (sin, cos) = chipwise_trig::sin_cos(slant);
        let turned =
            |p: Point2, sin: f64| Point2::new(p.x * cos - p.y * sin, p.x * sin + p.y * cos);
        let into_rows = |p: Point2| turned(p, -sin);
        let from_rows = |p: Point2| turned(p, sin);
        let along = if slant == 0.0 {
            eroded.clone()
        } else {
            map_region(&eroded, flatten, into_rows).map_err(invalid)?
        };
        let bounds = along.bounds();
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
        // Around the part, each row covers one turn and its ends meet.
        let turn = self.turn(scale, period);
        let (low, high) = turn.unwrap_or((bounds.min.y - 1.0, bounds.max.y + 1.0));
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
            let mut intervals = along.segment_intervals(line).map_err(invalid)?;
            // Pieces that meet across the turn's ends are one run around it.
            if turn.is_some()
                && intervals.len() > 1
                && intervals[0].start <= SPAN_EPS
                && intervals[intervals.len() - 1].end >= 1.0 - SPAN_EPS
            {
                let first = intervals.remove(0);
                if let Some(last) = intervals.last_mut() {
                    last.end = first.end + 1.0;
                }
            }
            let at = |t: f64| from_rows(Point2::new(u, low + (high - low) * t));
            if last.is_some_and(|last| into_rows(last).y > 0.5 * (low + high)) {
                intervals.reverse();
            }
            // Length along a row, in millimetres at radius `r`.
            let length = |from: Point2, to: Point2, r: f64| {
                chipwise_trig::hypot(to.x - from.x, (to.y - from.y) / scale * (r / reference))
            };
            for interval in intervals {
                let (mut from, mut to) = (at(interval.start), at(interval.end));
                // A row shorter than the lift tolerance removes nothing a neighbour leaves.
                if length(from, to, reference) <= tolerance {
                    continue;
                }
                if last.is_some_and(|last| last.distance(to) < last.distance(from)) {
                    std::mem::swap(&mut from, &mut to);
                }
                let chart = |q: Point2| Point2::new(q.x, q.y / scale);
                let joined = match last {
                    Some(last) if last == from => true,
                    // Allow a connection along the eroded boundary only
                    // if the entire segment lies in the closed region.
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
                    let clearance = if above == self.start_level {
                        ENTRY_CLEARANCE_MM
                    } else {
                        RAMP_CLEARANCE_MM
                    };
                    let length = length(from, to, level.radius);
                    let ramp = |start: f64| {
                        let drop = start - level.depth;
                        let legs = (drop / (length * chipwise_trig::tan(self.ramp_angle)))
                            .ceil()
                            .max(1.0);
                        (legs.is_finite() && legs <= MAX_RAMP_LEGS).then(|| {
                            let legs = legs as u32;
                            (start, drop, legs, if legs % 2 == 1 { to } else { from })
                        })
                    };
                    let Some((mut start, mut drop, mut legs, mut entry)) = ramp(above + clearance)
                    else {
                        let location = ctx.chart.lift(chart(from), level.depth).ok();
                        return Err(Self::error(
                            ctx,
                            location.map(|at| at.point),
                            PlanErrorKind::RegionEmpty,
                            "A pocket row is too short to ramp into at this stepdown.",
                        ));
                    };
                    let reached = carried.take().and_then(|open| {
                        let last = open.last?;
                        let target = Point2::new(entry.x, entry.y / scale * open.scale);
                        connects(&open.eroded, last, target)
                            .then_some((Point2::new(last.x, last.y / open.scale), open.last_depth))
                    });
                    // A piece of its own comes down from above the stock, so
                    // the tool can reach its start wherever the level above
                    // left it (#354).
                    if reached.is_none()
                        && above != self.start_level
                        && let Some(top) = ramp(self.start_level + ENTRY_CLEARANCE_MM)
                    {
                        (start, drop, legs, entry) = top;
                    }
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
        let period = std::f64::consts::TAU * reference;
        let failed = |error: chipwise_geom::plane2d::Plane2dError| {
            Self::error(ctx, None, PlanErrorKind::InvalidInput, error.to_string())
        };
        let region = self.scaled(ctx, scale, flatten, period)?;
        let offset = cutter + self.wall_allowance + flatten;
        let centres = region
            .offset(-offset, OffsetOptions::default())
            .map_err(failed)?
            .region;
        if centres.components().is_empty() {
            return Ok(());
        }
        let turn = self.turn(scale, period);
        // Clip only for tracing the wall. The lead may cross the seam.
        let clipped;
        let eroded = if let Some((start, end)) = turn {
            let bounds = centres.bounds();
            let strip = Region2::rectangle(
                Point2::new(bounds.min.x - 1.0, start),
                Point2::new(bounds.max.x + 1.0, end),
            )
            .map_err(failed)?;
            clipped = centres
                .boolean(&strip, BooleanOp::Intersection, OffsetOptions::default())
                .map_err(failed)?
                .region;
            &clipped
        } else {
            &centres
        };
        let mut loops = Vec::new();
        for component in eroded.components() {
            let contours = std::iter::once((&component.outer, true))
                .chain(component.holes.iter().map(|hole| (hole, false)));
            for (contour, outer) in contours {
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
                loops.push(points);
            }
        }
        let loops = match turn {
            Some(turn) => around_loops(loops, turn).ok_or_else(|| {
                Self::error(
                    ctx,
                    None,
                    PlanErrorKind::InvalidInput,
                    "A pocket wall does not close around the part.",
                )
            })?,
            None => loops.into_iter().map(|points| (points, 0.0)).collect(),
        };
        let max_angle = (8.0 * 0.5 * tolerance / (level.radius + cutter)).sqrt();
        for (mut points, shift) in loops {
            {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                points.dedup_by(|b, a| a.distance(*b) <= SEAM_JOIN_MM);
                if let (Some(&first), Some(&last)) = (points.first(), points.last())
                    && points.len() > 1
                    && last.distance(first + Vec2::new(0.0, shift)) <= SEAM_JOIN_MM
                {
                    points.pop();
                }
                if points.is_empty() || (points.len() < 3 && shift == 0.0) {
                    continue;
                }
                // A loop around the part ends one turn on from its start.
                let shift = Vec2::new(0.0, shift);
                // Prefer long edges, away from corners that the clearing rows
                // cannot reach. A local pinch can rule out the longest one.
                let n = points.len();
                let next = |points: &[Point2], i: usize| {
                    if i + 1 < points.len() {
                        points[i + 1]
                    } else {
                        points[0] + shift
                    }
                };
                let mut edges: Vec<_> = (0..n).rev().collect();
                let length = |i: usize| points[i].distance(next(&points, i));
                edges.sort_by(|&a, &b| length(b).total_cmp(&length(a)));
                let mut entry = None;
                for i in edges {
                    ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                    let end = next(&points, i);
                    let middle = points[i].midpoint(end);
                    let edge = end - points[i];
                    let inward = Vec2::new(edge.y, -edge.x).normalize();
                    if let Some(lead) = lead::fit(
                        &centres,
                        &open.eroded,
                        open.scale / scale,
                        middle,
                        inward,
                        WALL_LEAD_FRACTION * cutter,
                    )
                    .map_err(failed)?
                    {
                        entry = Some((i + 1, middle, lead));
                        break;
                    }
                }
                let Some((split, middle, lead)) = entry else {
                    return Err(Self::error(
                        ctx,
                        None,
                        PlanErrorKind::NoAdmissibleEntry,
                        "No wall lead fits inside the wrapped pocket with the requested wall allowance.",
                    ));
                };
                let mut turned: Vec<Point2> = points[split..].to_vec();
                turned.extend(points[..split].iter().map(|&p| p + shift));
                points = turned;
                points.insert(0, middle);
                // Both loop kinds now run with the pocket interior on their right.
                let n = points.len();
                let inward: Vec<Vec2> = (0..n)
                    .map(|i| {
                        let edge = next(&points, i) - points[i];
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
                stations.push((stations[0].0 + shift, stations[0].1));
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
                let inside = stations[0].0 + stations[0].1 * lead;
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
                let clear = (axial.get() * stations[0].1.x + around.get() * stations[0].1.y) * lead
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

/// Join wall contours cut at the ends of one turn `(start, end)` into loops.
///
/// Contour edges along either end of the turn are not walls: they are where
/// the region carries on into the next turn. The remaining chains end on
/// those lines and are joined across them. Each loop is returned without
/// its closing point, with the arc distance between its last point and the
/// copy of its first that closes it. Contours inside the turn close as they
/// are, with no shift. None when a chain finds no continuation.
fn around_loops(
    loops: Vec<Vec<Point2>>,
    (start, end): (f64, f64),
) -> Option<Vec<(Vec<Point2>, f64)>> {
    let period = end - start;
    let on_end =
        |p: Point2| (p.y - start).abs() <= SEAM_JOIN_MM || (p.y - end).abs() <= SEAM_JOIN_MM;
    let mut closed = Vec::new();
    let mut chains: Vec<Vec<Point2>> = Vec::new();
    for points in loops {
        let n = points.len();
        let seam = |i: usize| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            on_end(a) && on_end(b) && (a.y - b.y).abs() <= SEAM_JOIN_MM
        };
        let Some(cut) = (0..n).find(|&i| seam(i)) else {
            closed.push((points, 0.0));
            continue;
        };
        // Walk from just after a seam edge, starting a chain after each one.
        let mut chain = Vec::new();
        for step in 1..=n {
            let i = (cut + step) % n;
            chain.push(points[i]);
            if seam(i) {
                if chain.len() > 1 {
                    chains.push(std::mem::take(&mut chain));
                }
                chain.clear();
            }
        }
    }
    let mut used = vec![false; chains.len()];
    for first in 0..chains.len() {
        if used[first] {
            continue;
        }
        used[first] = true;
        let mut points = chains[first].clone();
        let mut current = first;
        loop {
            let tail = *points.last()?;
            // Match ends on opposite edges of the original chart. A trim
            // crossing the seam twice closes with zero *net* translation.
            let original_end = chains[current].last()?.y;
            let mut matches = chains.iter().enumerate().filter_map(|(i, chain)| {
                let head = chain[0];
                let shift = ((tail.y - head.y) / period).round() * period;
                ((head.x - tail.x).abs() <= SEAM_JOIN_MM
                    && ((original_end - head.y).abs() - period).abs() <= SEAM_JOIN_MM
                    && (head.y + shift - tail.y).abs() <= SEAM_JOIN_MM)
                    .then_some((i, shift))
            });
            let (next, shift) = matches.next()?;
            if matches.next().is_some() {
                return None;
            }
            if next == first {
                points.pop();
                closed.push((points, shift));
                break;
            }
            if used[next] {
                return None;
            }
            used[next] = true;
            current = next;
            points.extend(
                chains[next][1..]
                    .iter()
                    .map(|&p| Point2::new(p.x, p.y + shift)),
            );
        }
    }
    Some(closed)
}

/// The angle from the arc direction to the long direction of `region`,
/// from the spread of its outline, in radians; zero when it has none.
fn slant(region: &Region2, flatten: f64) -> Result<f64, chipwise_geom::plane2d::Plane2dError> {
    let mut points = Vec::new();
    for component in region.components() {
        points.extend_from_slice(component.outer.flatten(flatten)?.points());
    }
    let n = points.len() as f64;
    if n < 3.0 {
        return Ok(0.0);
    }
    let mean = points
        .iter()
        .fold(Vec2::ZERO, |sum, p| sum + (*p - Point2::ZERO))
        / n;
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    for p in &points {
        let d = (*p - Point2::ZERO) - mean;
        xx += d.x * d.x;
        xy += d.x * d.y;
        yy += d.y * d.y;
    }
    // The major axis of the outline's spread, measured from +Y toward +X.
    let major = 0.5 * chipwise_trig::atan2(2.0 * xy, xx - yy);
    let from_arc = std::f64::consts::FRAC_PI_2 - major;
    let from_arc = (from_arc + std::f64::consts::FRAC_PI_2).rem_euclid(std::f64::consts::PI)
        - std::f64::consts::FRAC_PI_2;
    Ok(if from_arc.abs() < SLANT_MIN_RAD {
        0.0
    } else {
        from_arc
    })
}

/// How much narrower than the cutter a groove may be and still be cut as a
/// slot down its middle, per wall, in millimetres.
const SLOT_FIT_MM: f64 = 0.02;

/// Rows within this angle of the arc direction run round the part as usual.
const SLANT_MIN_RAD: f64 = 0.05;

/// `region` with every point of its outline mapped, as polygons within `flatten`.
fn map_region(
    region: &Region2,
    flatten: f64,
    map: impl Fn(Point2) -> Point2,
) -> Result<Region2, chipwise_geom::plane2d::Plane2dError> {
    let mut loops = Vec::new();
    for component in region.components() {
        for contour in std::iter::once(&component.outer).chain(&component.holes) {
            let segments = contour
                .flatten(flatten)?
                .points()
                .windows(2)
                .filter(|pair| pair[0] != pair[1])
                .map(|pair| Seg2::Line {
                    from: map(pair[0]),
                    to: map(pair[1]),
                })
                .collect();
            loops.push(Contour2::new(segments, true, 1e-9)?);
        }
    }
    Region2::from_contours(loops, 1e-9)
}

fn connects(region: &Region2, from: Point2, to: Point2) -> bool {
    if from == to {
        return region.signed_clearance(from) >= 0.;
    }
    region
        .segment_intervals(Seg2::Line { from, to })
        .is_ok_and(|spans| matches!(spans.as_slice(), [span] if span.start == 0. && span.end == 1.))
}

#[cfg(test)]
#[test]
fn a_short_exclusion_between_row_endpoints_breaks_the_connection() {
    let area = Region2::rectangle(Point2::ZERO, Point2::ONE).unwrap();
    let from = Point2::new(0., 0.5);
    let to = Point2::new(1., 0.5);
    assert!(connects(&area, from, to));
    let gap = Region2::rectangle(Point2::new(0.22, 0.3), Point2::new(0.23, 0.7)).unwrap();
    let cut = area
        .boolean(&gap, BooleanOp::Difference, Default::default())
        .unwrap()
        .region;
    assert!(!connects(&cut, from, to));
    assert!(connects(&cut, Point2::ZERO, Point2::X));
}

#[cfg(test)]
#[test]
fn a_port_split_by_the_cut_has_one_wall_with_zero_net_turns() {
    let points = [
        (0., 0.),
        (1., 0.),
        (1., 2.),
        (3., 2.),
        (3., 0.),
        (5., 0.),
        (5., 10.),
        (3., 10.),
        (3., 8.),
        (1., 8.),
        (1., 10.),
        (0., 10.),
    ]
    .map(|(x, y)| Point2::new(x, y))
    .to_vec();
    let mut shifts: Vec<_> = around_loops(vec![points], (0., 10.))
        .unwrap()
        .into_iter()
        .map(|(_, shift)| shift)
        .collect();
    shifts.sort_by(f64::total_cmp);
    assert_eq!(shifts, [-10., 0., 10.]);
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

/// Independent footprints on one cylinder. Finish a pocket's row stream
/// before starting another. All transfers go through the ordinary linker.
pub struct WrappedPockets(pub Vec<WrappedPocket>);

impl Pattern for WrappedPockets {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        if self.0.is_empty() {
            return Err(WrappedPocket::error(
                ctx,
                None,
                PlanErrorKind::RegionEmpty,
                "No wrapped pockets selected.",
            ));
        }
        let mut passes = Vec::new();
        for pocket in &self.0 {
            for mut pass in pocket.generate(ctx)? {
                let id = next_id(ctx, &passes)?;
                match &mut pass {
                    Pass::Chart { info, .. }
                    | Pass::Guide { info, .. }
                    | Pass::Poses { info, .. } => info.id = id,
                }
                passes.push(pass);
            }
        }
        Ok(passes)
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/wrapped-pockets");
        h.write_u64(self.0.len() as u64);
        for pocket in &self.0 {
            pocket.fingerprint(h);
        }
    }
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
        if let Some(ends) = self.slot_ends
            && !matches!(*ctx.cutter.shape(), CutterShape::Flat { diameter }
                if (0.5 * diameter - ends.cutter).abs() <= SLOT_FIT_MM)
        {
            return Err(Self::error(
                ctx,
                None,
                PlanErrorKind::InvalidInput,
                format!(
                    "Both rounded ends require a Ø{:.3} mm flat end mill.",
                    2. * ends.cutter
                ),
            ));
        }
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
        let span = bounds.max.y - bounds.min.y;
        if self.around && (span - period).abs() > 1e-6 * period {
            return Err(Self::error(
                ctx,
                location,
                PlanErrorKind::InvalidInput,
                "A pocket region around the part must span exactly one turn.",
            ));
        }
        // A region may wind more than a turn, as a helical groove does, so
        // long as no turn of it comes within the cutter's footprint of
        // another (#354).
        let wound = !self.around && span > period - reach;
        if wound && self.meets_itself(ctx, period, reach)? {
            return Err(Self::error(
                ctx,
                location,
                PlanErrorKind::InvalidInput,
                "The pocket region runs into itself around the cylinder: one turn of it comes within the cutter's width of the next. A band around the whole part is not supported yet.",
            ));
        }
        let tolerance = ctx.tolerance.share(ToleranceStage::Tessellation);
        if let Some(ends) = self.slot_ends {
            return self.slot(ctx, ends, reference, cutter, levels, tolerance);
        }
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
                wound,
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
                    PlanErrorKind::CutterTooLarge,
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
        h.write_str("chipwise/wrapped-pocket/2");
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
        h.write_u64(u64::from(self.around));
        if let Some(ends) = self.slot_ends {
            ends.fingerprint(h);
        }
    }
}
