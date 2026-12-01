//! Timed part-frame replay, fixture clearance, and canonical move provenance.
//!
//! L3 measures the canonical intent. The motion output can also carry decoded
//! motion and mapped sources from the L4 adapter.

mod cycle;
mod fixture;
pub(crate) mod posted;
mod reposition;
#[cfg(test)]
mod tests;

use std::{collections::BTreeMap, f64::consts::FRAC_PI_2};

use chipwise_geom::{Curve3, Point3, Unit3, Vec3};
use chipwise_kinematics::IDENTITY;
use chipwise_sim::{
    part::PartMesh,
    stock::{
        PoseMove, RemovalAuthorization, Settings, Simulation, StockTransfer,
        simulate_poses_with_transfer_and_removal,
    },
};
use chipwise_toolpath::{
    CubicSpline, Feed, InterpRule, MachineEvent, MoveKind, MoveTag, Pose, Span,
};
use serde::{Deserialize, Serialize};

use crate::{Case, Error, benchmark::PostedMotion};

pub use fixture::{FixtureCollision, PartCollision};

/// Verification layer for canonical and posted motion.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Sweep canonical part-frame poses.
    #[default]
    L3,
    /// Sweep decoded posted G-code using a machine profile.
    L4,
}

/// Fraction of the case gate tolerance budgeted for tip chord error.
pub const CHORD_FRACTION: f64 = 0.25;
/// L3 feed rate for rapid tip travel, in millimetres per minute.
pub const RAPID_MM_MIN: f64 = 3000.0;
/// Nominal rate in degrees per second for L3 rapid or in-place axis motion.
pub const RAPID_AXIS_DEG_S: f64 = 60.0;

const TOOL_CHANGE_S: f64 = 2.0;
const SPINDLE_CHANGE_S: f64 = 1.0;
const COOLANT_CHANGE_S: f64 = 0.2;
const MOVE_LIMIT: usize = 2_000_000;

/// Canonical source of one emitted sweep move, in the part frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoveOrigin {
    /// Stable operation identifier.
    pub op_id: String,
    /// Zero-based canonical span index.
    pub span: usize,
    /// Zero-based move index, arriving sample index, hole index, or
    /// reposition leg index. All parts of one spline use item zero.
    pub item: usize,
    /// Canonical or expanded move intent.
    pub kind: MoveKind,
    /// Starting pose of this emitted segment.
    pub from: Pose,
    /// Ending pose of this emitted segment.
    pub to: Pose,
    /// Pass and face tags, when provided by the canonical move.
    pub tag: MoveTag,
    /// Spline-to-chord allowance reserved in assembly clearance sweeps.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub chord_bound_mm: f64,
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

/// Simulator input with an index-aligned provenance table.
#[derive(Debug, Default)]
pub struct Motion {
    /// Timed moves in execution order.
    pub moves: Vec<PoseMove>,
    /// One entry per move. Use [Self::origin] to resolve a simulator line.
    pub origins: Vec<MoveOrigin>,
    /// Cycle duration including event gaps, in seconds. L3 is nominal, L4 is achievable.
    pub cycle_time_s: f64,
    /// Machine-profile jerk-limited estimate in seconds, available at L4.
    pub cycle_time_jerk_s: Option<f64>,
    /// Maximum tool-axis (L3) or rotary joint (L4) rate, in degrees per second.
    pub rotary_rate_max: f64,
    /// Posted replay's minimum joint limit margin. L3 has no machine joints.
    pub joint_limit_margin: Option<f64>,
    /// Maximum absolute unwrapped rotary commands by joint, in degrees, at L4.
    pub max_winding_deg: BTreeMap<String, f64>,
    /// Number of joint velocity warnings from the independent decoder at L4.
    pub joint_velocity_warnings: Option<usize>,
    /// Smoothness and rewind observations from the posted program.
    pub posted_motion: Option<PostedMotion>,
}

impl Motion {
    /// Resolves a simulator line. Line zero is reserved for unassigned
    /// provenance, such as leftover not attributed to a move.
    pub fn origin(&self, line: usize) -> Option<&MoveOrigin> {
        self.origins.get(line.checked_sub(1)?)
    }
}

/// Result shared by the stock and fixture oracles and report extraction.
pub struct Sweep {
    /// Replay input and source mapping.
    pub motion: Motion,
    /// Volumetric stock oracle.
    pub simulation: Simulation,
    /// Fixture findings in replay order.
    pub fixture_collisions: Vec<FixtureCollision>,
    /// Non-cutting assembly intersections with the finished part, or
    /// uncertified part clearance, when the case enables benchmark checks.
    pub part_collisions: Vec<PartCollision>,
    pub(crate) incoming: Option<Box<Simulation>>,
    /// First blocking machine-body finding from independently decoded posted motion, if any.
    pub machine_collision: Option<MachineBodyCollision>,
}

/// Named machine-body clearance finding on a posted move.
#[derive(Debug, Clone, PartialEq)]
pub struct MachineBodyCollision {
    /// Replay line, resolved through [Motion::origin].
    pub line: usize,
    /// Time of the witness in seconds.
    pub time_s: f64,
    /// Part-frame tool tip at the witness in millimetres.
    pub point_mm: Point3,
    /// First body in the failed pair.
    pub first: String,
    /// Second body, tool component or workpiece obstacle in the pair.
    pub second: String,
    /// True if the sweep reached its refinement limit without a certificate.
    pub unresolved: bool,
}

/// Compiles case operations into replay motion. Every operation has its own
/// initial pose. Use explicit reposition spans to test travel between
/// operations. Tool changes contribute timing gaps.
///
/// For L4, use [crate::posted::PostedCase::replay] with a checked post.
/// Callers should run canonical L1 validation first to retain its structured
/// diagnostics. This function also checks parameters needed for replay.
pub fn motion(case: &Case, level: Level) -> Result<Motion, Error> {
    if level == Level::L4 {
        return Err(Error::LevelUnavailable);
    }
    if !case.tolerance_mm.is_finite() || case.tolerance_mm <= 0.0 {
        return Err(Error::Invalid(
            "Case tolerance must be finite and positive".into(),
        ));
    }
    let mut replay = Motion::default();
    let mut rpm = None;
    for (operation_index, operation) in case.operations.iter().enumerate() {
        let path = &operation.path;
        let tool = case.tool(&path.tool.0).ok_or_else(|| {
            Error::Invalid(format!(
                "Operation {} has no tool {}",
                path.op.0, path.tool.0
            ))
        })?;
        for (span_index, span) in path.spans.iter().enumerate() {
            let mut span_replay = SpanReplay {
                motion: &mut replay,
                operation_index,
                op_id: &path.op.0,
                span: span_index,
                tool: tool.number(),
                rpm: &mut rpm,
            };
            match span {
                Span::ConstantAxis { axis, moves } => {
                    for (item, movement) in moves.iter().enumerate() {
                        span_replay.curve(
                            item,
                            &movement.curve,
                            *axis,
                            Intent::new(movement.kind, movement.feed, movement.tag.clone()),
                            case.tolerance_mm * CHORD_FRACTION,
                        )?;
                    }
                }
                Span::Simultaneous { samples, rule } => match rule {
                    InterpRule::TipLinearAxisSlerp => {
                        if samples.len() < 2 {
                            return Err(span_replay.invalid("Simultaneous motion needs two poses"));
                        }
                        for (index, pair) in samples.windows(2).enumerate() {
                            let [before, after] = [&pair[0], &pair[1]];
                            span_replay.interpolate(
                                index + 1,
                                pose(before.tip, before.axis),
                                pose(after.tip, after.axis),
                                Intent::new(after.kind, after.feed, after.tag.clone()),
                                None,
                            )?;
                        }
                    }
                },
                Span::Spline {
                    axis,
                    curve,
                    kind,
                    feed,
                    tag,
                } => span_replay.spline(
                    curve,
                    *axis,
                    Intent::new(*kind, *feed, tag.clone()),
                    case.tolerance_mm * CHORD_FRACTION,
                )?,
                Span::Cycle { axis, cycle, holes } => span_replay.cycle(*axis, *cycle, holes)?,
                Span::Reposition { from, to, via, .. } => {
                    span_replay.reposition(*from, *to, *via, case.tolerance_mm * CHORD_FRACTION)?;
                }
                Span::Event(event) => span_replay.event(event)?,
            }
        }
    }
    Ok(replay)
}

/// Replays canonical motion against stock and fixtures at the requested pitch.
/// Fixture witnesses are derived from the same emitted pose pairs as stock.
pub fn sweep(case: &Case, level: Level, spacing_mm: f64) -> Result<Sweep, Error> {
    let motion = motion(case, level)?;
    sweep_motion(case, motion, spacing_mm, None, None)
}

/// Replay canonical motion with the supplied operation-scoped removal volumes.
pub fn sweep_with_removal(
    case: &Case,
    level: Level,
    spacing_mm: f64,
    removal: impl Into<RemovalAuthorization>,
) -> Result<Sweep, Error> {
    let motion = motion(case, level)?;
    sweep_motion(case, motion, spacing_mm, None, Some(removal.into()))
}

pub(crate) fn sweep_motion(
    case: &Case,
    motion: Motion,
    spacing_mm: f64,
    incoming: Option<Box<Simulation>>,
    removal: Option<RemovalAuthorization>,
) -> Result<Sweep, Error> {
    // Capture raw deviation evidence. Gates apply tolerance and spacing once,
    // after querying the measured results.
    let simulation = simulate(case, &motion, spacing_mm, 0.0, incoming.as_deref(), removal)?;
    let fixture_collisions = fixture::collisions(case, &motion)?;
    let part_collisions = if case.benchmark.is_some() {
        fixture::part_collisions(case, &motion)?
    } else {
        Vec::new()
    };
    Ok(Sweep {
        motion,
        simulation,
        fixture_collisions,
        part_collisions,
        incoming,
        machine_collision: None,
    })
}

pub(crate) fn simulate(
    case: &Case,
    motion: &Motion,
    spacing_mm: f64,
    finish_tolerance: f64,
    incoming: Option<&Simulation>,
    removal: Option<RemovalAuthorization>,
) -> Result<Simulation, Error> {
    if !spacing_mm.is_finite() || spacing_mm <= 0.0 {
        return Err(Error::Invalid(
            "Sweep spacing must be finite and positive".into(),
        ));
    }
    let mut tools = BTreeMap::new();
    for tool in &case.tools {
        if tools.insert(tool.number(), tool.simulator()?).is_some() {
            return Err(Error::Invalid(format!(
                "Duplicate tool number {}",
                tool.number()
            )));
        }
    }
    let part = PartMesh::with_face_ids(
        case.part
            .vertices()
            .iter()
            .map(|point| point.to_array())
            .collect(),
        case.part.triangles().to_vec(),
        case.part.face_of().iter().map(|id| id.0 as usize).collect(),
    )
    .map_err(Error::Oracle)?;
    let transfer = incoming
        .map(|stock| {
            StockTransfer::new(stock, IDENTITY)
                .ok_or_else(|| Error::Oracle("Stock transfer requires a rigid mounting".into()))
        })
        .transpose()?;
    let removal = if case.authorized_removal.is_empty() {
        removal
    } else {
        let volumes: Vec<_> = case
            .operations
            .iter()
            .map(|operation| case.authorized_removal.get(&operation.path.op.0).cloned())
            .collect();
        Some(RemovalAuthorization::distance(move |op, point| {
            let distance = volumes
                .get(op)
                .and_then(Option::as_ref)
                .map_or(f64::INFINITY, |volume| {
                    volume.deviation_distance(Point3::from_array(point))
                });
            distance.min(
                removal
                    .as_ref()
                    .map_or(f64::INFINITY, |other| other.at(op, point)),
            )
        }))
    };
    simulate_poses_with_transfer_and_removal(
        &motion.moves,
        case.stock,
        &tools,
        Some(&part),
        Settings {
            spacing: incoming.is_none().then_some(spacing_mm),
            finish_tolerance,
        },
        transfer,
        removal,
    )
    .map_err(Error::Oracle)
}

struct SpanReplay<'a> {
    motion: &'a mut Motion,
    operation_index: usize,
    op_id: &'a str,
    span: usize,
    tool: u32,
    rpm: &'a mut Option<f64>,
}

struct Intent {
    kind: MoveKind,
    feed: Feed,
    tag: MoveTag,
    chord_bound_mm: f64,
}

impl Intent {
    fn new(kind: MoveKind, feed: Feed, tag: MoveTag) -> Self {
        Self {
            kind,
            feed,
            tag,
            chord_bound_mm: 0.0,
        }
    }

    fn untagged(kind: MoveKind, feed: Feed) -> Self {
        Self::new(kind, feed, MoveTag::default())
    }
}

impl SpanReplay<'_> {
    fn invalid(&self, message: &str) -> Error {
        Error::Invalid(format!(
            "Operation {} span {}: {message}",
            self.op_id, self.span
        ))
    }

    fn curve(
        &mut self,
        item: usize,
        curve: &Curve3,
        axis: Unit3,
        intent: Intent,
        tolerance: f64,
    ) -> Result<(), Error> {
        curve
            .validate(1e-6)
            .map_err(|e| self.invalid(&e.to_string()))?;
        let pieces = curve.segments_for_chord_error(tolerance);
        if pieces == 0 || pieces > MOVE_LIMIT.saturating_sub(self.motion.moves.len()) {
            return Err(self.invalid("Curve exceeds the L3 subdivision budget"));
        }
        let length = curve.length();
        let speed = self.speed(&intent)?;
        let duration = 60.0 * (length / speed);
        let start = self.motion.cycle_time_s;
        let mut from = pose(curve.start(), axis);
        for part in 1..=pieces {
            let fraction = part as f64 / pieces as f64;
            let to = pose(curve.point_at(length * fraction), axis);
            let end = start + duration * fraction;
            self.emit(item, from, to, &intent, 0.0, end)?;
            from = to;
        }
        Ok(())
    }

    fn spline(
        &mut self,
        curve: &CubicSpline,
        axis: Unit3,
        mut intent: Intent,
        tolerance: f64,
    ) -> Result<(), Error> {
        let polyline = curve
            .linearize(tolerance)
            .map_err(|error| self.invalid(&error.to_string()))?;
        let chord_length: f64 = polyline
            .points
            .windows(2)
            .map(|p| p[0].distance(p[1]))
            .sum();
        // Distribute the nominal arc-length duration in proportion to the
        // chords used for stock replay.
        let speed = self.speed(&intent)? * (chord_length / curve.length());
        intent.chord_bound_mm = polyline.deviation_mm;
        for [from, to] in polyline.points.array_windows() {
            let start = self.motion.cycle_time_s;
            let end = start + 60.0 * (from.distance(*to) / speed);
            self.emit(0, pose(*from, axis), pose(*to, axis), &intent, 0.0, end)?;
        }
        Ok(())
    }

    fn interpolate(
        &mut self,
        item: usize,
        from: Pose,
        to: Pose,
        intent: Intent,
        turn_hint: Option<Vec3>,
    ) -> Result<(), Error> {
        if !from.tip.is_finite() || !to.tip.is_finite() {
            return Err(self.invalid("Move tip coordinates must be finite"));
        }
        let axes = AxisArc::new(from.axis, to.axis, turn_hint).ok_or_else(|| {
            self.invalid("Supply an intermediate tool axis between opposite samples")
        })?;
        let degrees = axes.angle.to_degrees();
        let distance = (to.tip - from.tip).length();
        if distance == 0.0 && degrees == 0.0 {
            return Ok(());
        }
        let mut duration = 60.0 * (distance / self.speed(&intent)?);
        if !intent.kind.is_cutting() || distance == 0.0 {
            duration = duration.max(degrees / RAPID_AXIS_DEG_S);
        }
        let pieces = (axes.angle / FRAC_PI_2).ceil().max(1.0) as usize;
        let start = self.motion.cycle_time_s;
        let rate = degrees / duration;
        let mut previous = from;
        for part in 1..=pieces {
            let fraction = part as f64 / pieces as f64;
            let next = if part == pieces {
                to
            } else {
                pose(from.tip.lerp(to.tip, fraction), axes.at(fraction))
            };
            let end = start + duration * fraction;
            self.emit(item, previous, next, &intent, rate, end)?;
            previous = next;
        }
        Ok(())
    }

    fn speed(&self, intent: &Intent) -> Result<f64, Error> {
        let speed = match intent.feed {
            Feed::Rapid if !intent.kind.is_cutting() => RAPID_MM_MIN,
            Feed::Rapid => return Err(self.invalid("A cutting move requires a programmed feed")),
            Feed::PerMinute(speed) => speed,
            Feed::PerRevolution(travel) => {
                travel
                    * self.rpm.ok_or_else(|| {
                        self.invalid("Feed per revolution needs a running spindle")
                    })?
            }
        };
        if !speed.is_finite() || speed <= 0.0 {
            return Err(self.invalid("Tool tip speed must be finite and positive"));
        }
        Ok(speed)
    }

    fn emit(
        &mut self,
        item: usize,
        from: Pose,
        to: Pose,
        intent: &Intent,
        rate: f64,
        end: f64,
    ) -> Result<(), Error> {
        if self.motion.moves.len() >= MOVE_LIMIT {
            return Err(self.invalid("Program exceeds the L3 move budget"));
        }
        let start = self.motion.cycle_time_s;
        if !from.tip.is_finite()
            || !to.tip.is_finite()
            || !end.is_finite()
            || end <= start
            || !rate.is_finite()
        {
            return Err(self.invalid("Move has non-finite geometry or unrepresentable timing"));
        }
        let sim_pose = |p: Pose| chipwise_kinematics::Pose {
            tip: p.tip.to_array(),
            axis: p.axis.get().to_array(),
        };
        self.motion.moves.push(PoseMove {
            from: sim_pose(from),
            to: sim_pose(to),
            rapid: !intent.kind.is_cutting(),
            tool: Some(self.tool),
            op: Some(self.operation_index),
            line: self.motion.origins.len() + 1,
            t0: start,
            t1: end,
        });
        self.motion.origins.push(MoveOrigin {
            op_id: self.op_id.to_owned(),
            span: self.span,
            item,
            kind: intent.kind,
            from,
            to,
            tag: intent.tag.clone(),
            chord_bound_mm: intent.chord_bound_mm,
        });
        self.motion.rotary_rate_max = self.motion.rotary_rate_max.max(rate);
        self.motion.cycle_time_s = end;
        Ok(())
    }

    fn event(&mut self, event: &MachineEvent) -> Result<(), Error> {
        let seconds = match event {
            MachineEvent::ToolChange { number, .. } => {
                if *number != self.tool {
                    return Err(self.invalid("Tool change number does not match the case tool"));
                }
                *self.rpm = None;
                TOOL_CHANGE_S
            }
            MachineEvent::Spindle { rpm, .. } => {
                if !rpm.is_finite() || *rpm <= 0.0 {
                    return Err(self.invalid("Spindle speed must be finite and positive"));
                }
                *self.rpm = Some(*rpm);
                SPINDLE_CHANGE_S
            }
            MachineEvent::SpindleStop => {
                *self.rpm = None;
                SPINDLE_CHANGE_S
            }
            MachineEvent::Coolant(_) => COOLANT_CHANGE_S,
            MachineEvent::Dwell { seconds } => *seconds,
            MachineEvent::Stop { .. } => 0.0,
        };
        self.gap(seconds)
    }

    fn gap(&mut self, seconds: f64) -> Result<(), Error> {
        let end = self.motion.cycle_time_s + seconds;
        if !seconds.is_finite() || seconds < 0.0 || !end.is_finite() {
            return Err(self.invalid("Time gap must be finite and nonnegative"));
        }
        self.motion.cycle_time_s = end;
        Ok(())
    }
}

fn pose(tip: Point3, axis: Unit3) -> Pose {
    Pose { tip, axis }
}

struct AxisArc {
    from: Unit3,
    to: Unit3,
    tangent: Vec3,
    angle: f64,
}

impl AxisArc {
    fn new(from: Unit3, to: Unit3, turn_hint: Option<Vec3>) -> Option<Self> {
        let a = from.get().normalize();
        let b = to.get().normalize();
        let cross = a.cross(b);
        let sine = cross.x.hypot(cross.y).hypot(cross.z);
        let cosine = a.dot(b);
        let angle = sine.atan2(cosine);
        let tangent = if sine > 0.0 {
            (cross / sine).cross(a)
        } else if cosine > 0.0 {
            Vec3::ZERO
        } else {
            let hint = turn_hint?;
            Unit3::new(hint - a * hint.dot(a))
                .unwrap_or_else(|| from.any_orthonormal_pair().0)
                .get()
        };
        Some(Self {
            from,
            to,
            tangent,
            angle,
        })
    }

    fn at(&self, fraction: f64) -> Unit3 {
        if fraction <= 0.0 {
            return self.from;
        }
        if fraction >= 1.0 {
            return self.to;
        }
        let (sin, cos) = (fraction * self.angle).sin_cos();
        Unit3::new(self.from.get() * cos + self.tangent * sin).unwrap_or(self.from)
    }
}
