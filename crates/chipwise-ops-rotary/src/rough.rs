//! Roughing a bar toward the part in cylinder levels about the rotary axis.
//!
//! The levels are coaxial cylinders, as the planes of a three-axis level
//! rough are. Each level is cut by straight strokes along the axis with the
//! tool radial and the rotary still, stepping around the axis between
//! strokes. A stroke is a fixed-axis line, the cheapest motion to locate,
//! check and take out of the stock model; only the short steps between
//! strokes turn the rotary.
//!
//! One height profile per stroke line says how far in the cutter may go
//! along it without touching the part and its allowance. A level cuts a
//! stroke only where that profile is below the level above, which is where
//! stock is left, and follows the higher of the level and the profile. The
//! part is therefore located once per stroke line, not once per pose.

use chipwise_camcore::{
    chart::OffsetModel,
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{FingerprintHasher, MoveFeeds, OpInput, PlanEnv, PlanError, PlanErrorKind, Stage},
};
use chipwise_contact::{
    AdaptiveInterval, AdaptiveOptions, AdaptivePath, Guide, GuideAxes, GuideProjection, Locator,
};
use chipwise_geom::{Point2, Polyline3, Unit3};
use chipwise_toolpath::{Feed, MoveKind, MoveTag, PoseSample};

const MAX_LEVELS: f64 = 10_000.0;
const MAX_STROKES: f64 = 100_000.0;
const MAX_RAMP_LEGS: usize = 2_000;
/// Height above the bar at which the first ramp starts, in millimetres.
const ENTRY_CLEARANCE_MM: f64 = 1.0;
/// Least height above the level just cut at which travel and ramps start.
const RAMP_CLEARANCE_MM: f64 = 0.5;
/// Height kept above the ridges the strokes of the level above left.
const RIDGE_CLEARANCE_MM: f64 = 0.2;
/// Stock thinner than this above a level is not worth a stroke, in mm.
const WORTH_CUTTING_MM: f64 = 0.02;
/// A stroke shorter than this is plunged instead of ramped, in mm.
const SHORTEST_RAMP_MM: f64 = 0.5;
/// Width within which a wall across a stroke is located, in millimetres.
const WALL_BRACKET_MM: f64 = 0.05;
/// Height by which a simplified profile may differ from the located one.
const PROFILE_FIT_MM: f64 = 0.01;
/// Depth by which the chord of a step around the axis may dip, in mm.
const STEP_CHORD_MM: f64 = 0.01;

/// Rough the bar down toward the part in levels around the rotary axis.
///
/// The band is the chart range along the axis that the tool's centre
/// covers; every level goes all the way round. Levels are chart levels:
/// signed distances from the chart's reference radius.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotaryLevels {
    /// First and last chart position along the axis, in millimetres.
    pub axial: [f64; 2],
    /// Chart arc position of the first stroke, in millimetres.
    pub start_arc: f64,
    /// Chart level of the material surface, above every level cut.
    pub top_level: f64,
    /// Chart level of the deepest level.
    pub bottom_level: f64,
    /// Largest level change between levels, in millimetres.
    pub stepdown: f64,
    /// Largest distance between neighbouring strokes, in millimetres,
    /// measured around the axis at the top of the level being cut.
    pub stepover: f64,
    /// Steepest descent of the ramp into each level, in radians.
    pub ramp_angle: f64,
}

/// Cut in the generated order.
pub fn link_options() -> chipwise_camcore::link::LinkOptions {
    crate::finish::link_options()
}

/// Heights along a stroke line as `[axial position, chart level]`, by
/// increasing position.
type Profile = Vec<[f64; 2]>;

fn height(profile: &[[f64; 2]], u: f64) -> f64 {
    let after = profile.partition_point(|point| point[0] <= u);
    let Some(before) = after.checked_sub(1) else {
        return profile[0][1];
    };
    let [u0, z0] = profile[before];
    if u0 == u {
        // On a corner, or on a wall across the line: the highest of it.
        return profile[..=before]
            .iter()
            .rev()
            .take_while(|point| point[0] == u)
            .fold(z0, |high, point| high.max(point[1]));
    }
    match profile.get(after) {
        Some(&[u1, z1]) => z0 + (z1 - z0) * (u - u0) / (u1 - u0),
        None => z0,
    }
}

/// The higher of a profile and a straight line, travelling from one axial
/// position to another, as the corners of that path.
fn upper(profile: &[[f64; 2]], from: [f64; 2], to: [f64; 2]) -> Vec<[f64; 2]> {
    let ([lo, c_lo], [hi, c_hi]) = if from[0] <= to[0] {
        (from, to)
    } else {
        (to, from)
    };
    let line = |u: f64| {
        if hi > lo {
            c_lo + (c_hi - c_lo) * (u - lo) / (hi - lo)
        } else {
            c_lo.max(c_hi)
        }
    };
    // The profile between the two positions.
    let mut cut = vec![[lo, height(profile, lo)]];
    cut.extend(
        profile
            .iter()
            .copied()
            .filter(|point| point[0] > lo && point[0] < hi),
    );
    if hi > lo {
        cut.push([hi, height(profile, hi)]);
    }
    let mut corners: Vec<[f64; 2]> = Vec::with_capacity(cut.len() + 2);
    let mut add = |point: [f64; 2]| {
        if corners.last() == Some(&point) {
            return;
        }
        // Keep only the corners.
        while let [.., a, b] = corners[..] {
            let run = point[0] - a[0];
            let straight =
                run > 0.0 && (a[1] + (point[1] - a[1]) * (b[0] - a[0]) / run - b[1]).abs() <= 1e-9;
            if !straight {
                break;
            }
            corners.pop();
        }
        corners.push(point);
    };
    let mut previous: Option<(f64, f64)> = None;
    for [u, z] in cut {
        let above = z - line(u);
        if let Some((before, was)) = previous
            && was * above < 0.0
        {
            let cross = before + (u - before) * was / (was - above);
            add([cross, line(cross)]);
        }
        add([u, line(u) + above.max(0.0)]);
        previous = Some((u, above));
    }
    if from[0] > to[0] {
        corners.reverse();
    }
    corners
}

/// The axial range that holds every part of a profile lower than a level.
fn below(profile: &[[f64; 2]], level: f64) -> Option<[f64; 2]> {
    let mut range: Option<[f64; 2]> = None;
    for pair in profile.windows(2) {
        let ([u0, z0], [u1, z1]) = (pair[0], pair[1]);
        let cross = || u0 + (u1 - u0) * (level - z0) / (z1 - z0);
        let piece = match (z0 < level, z1 < level) {
            (true, true) => [u0, u1],
            (true, false) => [u0, cross()],
            (false, true) => [cross(), u1],
            (false, false) => continue,
        };
        range = Some(range.map_or(piece, |[low, high]| [low.min(piece[0]), high.max(piece[1])]));
    }
    range.filter(|[low, high]| high > low)
}

/// A located stroke line as a profile that is nowhere lower than the
/// located heights. An interval without a chord certificate, such as a wall
/// across the stroke, takes the higher of its ends.
fn profile(path: &AdaptivePath, first: f64, bottom: f64) -> Profile {
    let mut points = Profile::with_capacity(path.samples.len());
    let level = |index: usize| bottom + path.samples[index].contact.t;
    for (index, sample) in path.samples.iter().enumerate() {
        let u = first + sample.s;
        let certified = |interval: usize| {
            matches!(
                path.intervals.get(interval),
                None | Some(AdaptiveInterval::Certified { .. })
            )
        };
        // The interval before this sample holds its higher end up to here.
        if index > 0 && !certified(index - 1) && level(index - 1) > level(index) {
            points.push([u, level(index - 1)]);
        }
        points.push([u, level(index)]);
        if !certified(index) && level(index + 1) > level(index) {
            points.push([u, level(index + 1)]);
        }
    }
    // Drop points a chord follows within the fit, then raise by the fit.
    let mut keep = vec![false; points.len()];
    let mut spans = vec![(0, points.len() - 1)];
    while let Some((start, end)) = spans.pop() {
        keep[start] = true;
        keep[end] = true;
        let ([u0, z0], [u1, z1]) = (points[start], points[end]);
        let worst = (start + 1..end)
            .map(|i| {
                let chord = if u1 > u0 {
                    z0 + (z1 - z0) * (points[i][0] - u0) / (u1 - u0)
                } else {
                    z0.max(z1)
                };
                (i, (points[i][1] - chord).abs())
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((split, off)) = worst
            && off > PROFILE_FIT_MM
        {
            spans.push((start, split));
            spans.push((split, end));
        }
    }
    points
        .into_iter()
        .zip(keep)
        .filter(|(_, keep)| *keep)
        .map(|([u, z], _)| [u, z + PROFILE_FIT_MM])
        .collect()
}

struct Stroke {
    /// Unwrapped chart arc of the stroke line.
    arc: f64,
    profile: Profile,
}

/// The motion so far and where the tool is.
struct Motion<'a, 'c> {
    ctx: &'a PatternCtx<'c>,
    feeds: &'a MoveFeeds,
    reference: f64,
    samples: Vec<PoseSample>,
    /// Axial position, chart arc and chart level of the last pose.
    at: Option<[f64; 3]>,
}

impl Motion<'_, '_> {
    fn push(&mut self, u: f64, arc: f64, level: f64, kind: MoveKind) -> Result<(), PlanError> {
        if self.at == Some([u, arc, level]) {
            return Ok(());
        }
        let lifted = self
            .ctx
            .chart
            .lift(Point2::new(u, arc), level)
            .map_err(|error| {
                PlanError::new(
                    self.ctx.op,
                    Stage::Chart,
                    None,
                    PlanErrorKind::InvalidInput,
                    error.to_string(),
                )
            })?;
        let feed = match kind {
            MoveKind::Ramp => self.feeds.ramp,
            MoveKind::Plunge => self.feeds.plunge,
            MoveKind::Lead => self.feeds.lead,
            _ => self.feeds.cut,
        };
        self.samples.push(PoseSample {
            tip: lifted.point,
            axis: lifted.normal,
            // The first pose is where the pass starts, not a move.
            kind: if self.at.is_none() {
                MoveKind::Cut
            } else {
                kind
            },
            feed: Feed::PerMinute(feed),
            contact: None,
            tag: MoveTag::default(),
        });
        self.at = Some([u, arc, level]);
        Ok(())
    }

    /// Straight moves along a stroke line through `[axial, level]` corners.
    fn line(&mut self, arc: f64, corners: &[[f64; 2]], kind: MoveKind) -> Result<(), PlanError> {
        for &[u, level] in corners {
            self.push(u, arc, level, kind)?;
        }
        Ok(())
    }

    /// Turn about the axis at one axial position and level. The chords dip
    /// below the level by at most the step chord allowance.
    fn turn(&mut self, u: f64, to: f64, level: f64, kind: MoveKind) -> Result<(), PlanError> {
        let Some([_, from, _]) = self.at else {
            return self.push(u, to, level, kind);
        };
        let radius = self.reference + level;
        let angle = ((to - from) / self.reference).abs();
        let widest = (8.0 * STEP_CHORD_MM / radius)
            .sqrt()
            .min(std::f64::consts::FRAC_PI_4);
        let pieces = (angle / widest).ceil().max(1.0) as usize;
        for piece in 1..=pieces {
            let arc = if piece == pieces {
                to
            } else {
                from + (to - from) * piece as f64 / pieces as f64
            };
            self.push(u, arc, level, kind)?;
        }
        Ok(())
    }
}

impl RotaryLevels {
    fn error(ctx: &PatternCtx<'_>, kind: PlanErrorKind, message: impl Into<String>) -> PlanError {
        PlanError::new(ctx.op, Stage::Pattern, None, kind, message)
    }

    /// The chart levels to cut, from the first below the surface down.
    fn levels(&self, ctx: &PatternCtx<'_>, reference: f64) -> Result<Vec<f64>, PlanError> {
        let invalid = |message: &str| Self::error(ctx, PlanErrorKind::InvalidInput, message);
        let [first, last] = self.axial;
        if !(first.is_finite() && last.is_finite() && first < last) {
            return Err(invalid("Give the axial range as two increasing positions."));
        }
        if !(self.start_arc.is_finite() && self.bottom_level.is_finite()) {
            return Err(invalid("The start arc and deepest level must be finite."));
        }
        if !(self.top_level.is_finite() && self.top_level > self.bottom_level) {
            return Err(invalid(
                "The material surface must be above the deepest level.",
            ));
        }
        let positive = |value: f64| value.is_finite() && value > 0.0;
        if !positive(self.stepdown) || !positive(self.stepover) {
            return Err(invalid(
                "Stepdown and stepover must be finite and positive.",
            ));
        }
        if !(self.ramp_angle > 0.0 && self.ramp_angle < std::f64::consts::FRAC_PI_2) {
            return Err(invalid("The ramp angle must be between 0° and 90°."));
        }
        if reference + self.bottom_level <= 0.0 {
            return Err(invalid("The deepest level is at or below the rotary axis."));
        }
        let travel = self.top_level - self.bottom_level;
        let count = (travel / self.stepdown).ceil().max(1.0);
        if count > MAX_LEVELS {
            return Err(invalid("The stepdown is too fine for the stock."));
        }
        Ok((1..=count as u32)
            .map(|index| {
                if f64::from(index) == count {
                    self.bottom_level
                } else {
                    self.top_level - travel * f64::from(index) / count
                }
            })
            .collect())
    }

    /// Locate the stroke lines of one level. `from` is the arc of its first
    /// stroke and `forward` the way it steps around the axis.
    #[allow(clippy::too_many_arguments)]
    fn strokes(
        &self,
        ctx: &PatternCtx<'_>,
        env: &PlanEnv<'_>,
        locator: &Locator<'_>,
        reference: f64,
        above: f64,
        from: f64,
        forward: bool,
    ) -> Result<Vec<Stroke>, PlanError> {
        let period = std::f64::consts::TAU * reference;
        // Strokes are farthest apart at the top of the level.
        let count = (std::f64::consts::TAU * (reference + above) / self.stepover)
            .ceil()
            .max(3.0);
        if count > MAX_STROKES {
            return Err(Self::error(
                ctx,
                PlanErrorKind::ToleranceNotAchievable,
                "The stepover is too fine for the stock.",
            ));
        }
        let count = count as u32;
        let step = if forward { period } else { -period } / f64::from(count);
        let [first, last] = self.axial;
        let lift = |u: f64, arc: f64| {
            ctx.chart
                .lift(Point2::new(u, arc), self.bottom_level)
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
        let mut lines: Vec<(f64, Polyline3, Unit3)> = Vec::with_capacity(count as usize);
        for index in 0..count {
            let arc = from + step * f64::from(index);
            let (start, end) = (lift(first, arc)?, lift(last, arc)?);
            let path = Polyline3::new(vec![start.point, end.point]).map_err(|error| {
                Self::error(ctx, PlanErrorKind::InvalidInput, error.to_string())
            })?;
            lines.push((arc, path, start.normal));
        }
        let guides: Vec<_> = lines
            .iter()
            .map(|(_, path, axis)| Guide {
                path,
                axes: GuideAxes::Fixed(*axis),
                projection: GuideProjection::ToolAxis,
                t_min: 0.0,
                t_max: self.top_level - self.bottom_level + ENTRY_CLEARANCE_MM,
            })
            .collect();
        let options = AdaptiveOptions {
            initial_spacing: 1.0,
            minimum_step: WALL_BRACKET_MM,
            max_depth: 12,
        };
        locator
            .sample_guides(&guides, &options, &env.tolerance)
            .into_iter()
            .zip(&lines)
            .map(|(located, (arc, path, _))| {
                let located = located.map_err(|error| {
                    PlanError::new(
                        ctx.op,
                        Stage::Contact,
                        Some(path.points()[0]),
                        PlanErrorKind::InvalidInput,
                        format!("The part could not be located under a stroke. {error}"),
                    )
                })?;
                Ok(Stroke {
                    arc: *arc,
                    profile: profile(&located, first, self.bottom_level),
                })
            })
            .collect()
    }

    /// Ramp to and fro along a stroke's uncut range down to the level, then
    /// cut the range once at the level. The tool starts above one end.
    #[allow(clippy::too_many_arguments)]
    fn enter(
        &self,
        ctx: &PatternCtx<'_>,
        motion: &mut Motion<'_, '_>,
        arc: f64,
        floor: &[[f64; 2]],
        mut ends: [f64; 2],
        level: f64,
        mut ceiling: f64,
    ) -> Result<(), PlanError> {
        let length = (ends[1] - ends[0]).abs();
        if length < SHORTEST_RAMP_MM {
            motion.push(ends[0], arc, height(floor, ends[0]), MoveKind::Plunge)?;
        } else {
            let drop = length * chipwise_trig::tan(self.ramp_angle);
            let mut legs = 0;
            while ceiling > level {
                legs += 1;
                if legs > MAX_RAMP_LEGS {
                    return Err(Self::error(
                        ctx,
                        PlanErrorKind::InvalidInput,
                        "The ramp into a level needs too many passes; use a steeper ramp or a longer band.",
                    ));
                }
                let corners = upper(floor, [ends[0], ceiling], [ends[1], ceiling - drop]);
                motion.line(arc, &corners, MoveKind::Ramp)?;
                ceiling -= drop;
                ends.swap(0, 1);
            }
        }
        let corners = upper(floor, [ends[0], level], [ends[1], level]);
        motion.line(arc, &corners, MoveKind::Cut)
    }

    fn poses(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
    ) -> Result<Vec<Pass>, PlanError> {
        let invalid = |message: &str| Self::error(ctx, PlanErrorKind::InvalidInput, message);
        let Some(OffsetModel::Cylinder { radius: reference }) = ctx.chart.offset_model() else {
            return Err(invalid("Rotary roughing needs a cylinder chart."));
        };
        let levels = self.levels(ctx, reference)?;
        let locator = Locator::new(
            env.part_bvh,
            env.assembly.cutter(),
            job.allowance,
            &env.tolerance,
        )
        .map(|locator| locator.with_backend(env.scene.backend()))
        .map_err(|error| Self::error(ctx, PlanErrorKind::InvalidInput, error.to_string()))?;
        let [first, last] = self.axial;
        let safe = self.top_level + ENTRY_CLEARANCE_MM;
        let mut motion = Motion {
            ctx,
            feeds: &job.feeds,
            reference,
            samples: Vec::new(),
            at: None,
        };
        let mut above = self.top_level;
        let mut clearance = ENTRY_CLEARANCE_MM;
        let mut arc = self.start_arc;
        for (index, &level) in levels.iter().enumerate() {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            // Alternate levels turn opposite ways, so the rotary never
            // winds up and each level starts where the last one ended.
            let strokes =
                self.strokes(ctx, env, &locator, reference, above, arc, index % 2 == 0)?;
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let mut beside = false;
            for stroke in &strokes {
                arc = stroke.arc;
                let Some([low, high]) = below(&stroke.profile, above - WORTH_CUTTING_MM) else {
                    beside = false;
                    continue;
                };
                // The level's path along this line: the level, or the
                // part where it stands higher.
                let floor = upper(&stroke.profile, [first, level], [last, level]);
                match motion.at {
                    Some([u, _, z]) if beside => {
                        // Step around the axis at the end of the last
                        // stroke, then cut out to the near end and back
                        // along the whole range.
                        let here = height(&floor, u);
                        let over = z.max(here);
                        motion.push(u, motion.at.map_or(arc, |at| at[1]), over, MoveKind::Cut)?;
                        motion.turn(u, arc, over, MoveKind::Cut)?;
                        motion.push(u, arc, here, MoveKind::Plunge)?;
                        let (near, far) = if (u - low).abs() <= (u - high).abs() {
                            (low, high)
                        } else {
                            (high, low)
                        };
                        motion.line(
                            arc,
                            &upper(&floor, [u, level], [near, level]),
                            MoveKind::Cut,
                        )?;
                        motion.line(
                            arc,
                            &upper(&floor, [near, level], [far, level]),
                            MoveKind::Cut,
                        )?;
                    }
                    at => {
                        let ceiling = above + clearance;
                        let ends = match at {
                            Some([u, ..]) if (u - high).abs() < (u - low).abs() => [high, low],
                            _ => [low, high],
                        };
                        let start = height(&stroke.profile, ends[0]).max(above) + clearance;
                        match at {
                            // A deeper level on the line the tool is on:
                            // travel along it just above the last level.
                            Some([u, on, _]) if on == arc => {
                                let over = upper(&stroke.profile, [u, above], [ends[0], above])
                                    .into_iter()
                                    .map(|[u, z]| [u, z + clearance])
                                    .collect::<Vec<_>>();
                                motion.line(arc, &over, MoveKind::Lead)?;
                            }
                            // Elsewhere around the part: go over the bar.
                            Some([u, on, _]) => {
                                motion.push(u, on, safe, MoveKind::Lead)?;
                                motion.turn(u, arc, safe, MoveKind::Lead)?;
                                motion.push(ends[0], arc, safe, MoveKind::Lead)?;
                            }
                            None => {}
                        }
                        motion.push(ends[0], arc, start, MoveKind::Lead)?;
                        self.enter(ctx, &mut motion, arc, &floor, ends, level, ceiling)?;
                    }
                }
                beside = true;
            }
            // Strokes leave ridges between their flat cuts: a flat a half
            // step from its centre is farther from the axis than the level.
            let half = std::f64::consts::PI / strokes.len() as f64;
            let ridge = (reference + level) * (1.0 / chipwise_trig::cos(half) - 1.0);
            clearance = RAMP_CLEARANCE_MM.max(ridge + RIDGE_CLEARANCE_MM);
            above = level;
        }
        if motion.samples.len() < 2 {
            return Err(Self::error(
                ctx,
                PlanErrorKind::NoMaterialRemaining,
                "No stock stands above the part in this band; there is nothing to rough.",
            ));
        }
        let mut info = PassInfo::cut(0, self.bottom_level);
        info.prepared_entry = true;
        Ok(vec![Pass::Poses {
            info,
            samples: motion.samples,
        }])
    }
}

impl Pattern for RotaryLevels {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Err(Self::error(
            ctx,
            PlanErrorKind::InvalidInput,
            "Rotary roughing needs the part to lay out its strokes.",
        ))
    }

    fn generate_scene_poses(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
    ) -> Option<Result<Vec<Pass>, PlanError>> {
        Some(self.poses(ctx, job, env))
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/rotary-levels");
        for value in [
            self.axial[0],
            self.axial[1],
            self.start_arc,
            self.top_level,
            self.bottom_level,
            self.stepdown,
            self.stepover,
            self.ramp_angle,
        ] {
            h.write_f64(value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: [[f64; 2]; 4] = [[0.0, 1.0], [4.0, 1.0], [4.0, 3.0], [10.0, 3.0]];

    #[test]
    fn the_upper_path_follows_the_higher_of_profile_and_line() {
        // A level below the low side follows the profile.
        assert_eq!(upper(&STEP, [0.0, 0.0], [10.0, 0.0]), STEP.to_vec());
        // A level between the sides replaces the low side only.
        assert_eq!(
            upper(&STEP, [0.0, 2.0], [10.0, 2.0]),
            vec![[0.0, 2.0], [4.0, 2.0], [4.0, 3.0], [10.0, 3.0]]
        );
        // A falling line crosses the high side where the two meet, and the
        // path runs the way it was asked.
        let ramp = upper(&STEP, [10.0, 5.0], [0.0, 0.0]);
        assert_eq!(ramp.first(), Some(&[10.0, 5.0]));
        assert_eq!(ramp.last(), Some(&[0.0, 1.0]));
        assert!(ramp.contains(&[6.0, 3.0]), "{ramp:?}");
        assert!(ramp.windows(2).all(|pair| pair[0][0] >= pair[1][0]));
    }

    #[test]
    fn the_uncut_range_spans_everything_below_the_level() {
        assert_eq!(below(&STEP, 0.5), None);
        assert_eq!(below(&STEP, 2.0), Some([0.0, 4.0]));
        assert_eq!(below(&STEP, 4.0), Some([0.0, 10.0]));
        let slope = [[0.0, 0.0], [10.0, 10.0]];
        assert_eq!(below(&slope, 2.5), Some([0.0, 2.5]));
    }
}
