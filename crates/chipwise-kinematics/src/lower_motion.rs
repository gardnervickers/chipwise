//! Certified orientation refinement, analytic curves and TCP carriage timing.
#![warn(missing_docs)]

use chipwise_geom::{Curve3, Point3, Unit3, Vec3, tolerance::ToleranceStage};
use chipwise_toolpath::{CubicSpline, Feed, MoveKind, MoveTag, Pose};
use chipwise_tools::RotarySide;

use crate::{JointName, Joints, MachineCollision};

use super::{
    Context, Location, LoweredItem, LoweredSpline, LoweringError, MoveFlags, Source, State,
    TcpMotion, TcpMove,
    timing::{Rates, TcpPath},
};

const MAX_TESSELLATION: usize = 1_048_576;
const MAX_REFINEMENT: u8 = 14;
const MAX_TRACE: usize = 65_536;

/// Retain the direction change of a circular lead when the machine or
/// post must approximate it with lines. Positional error alone can reduce
/// a small half-turn to two right-angle corners. At 15° per chord a
/// circular lead misses each endpoint tangent by at most 7.5° before
/// coordinate rounding. Never relax a tighter chord-error requirement or
/// turn a failed geometric count (zero) into a usable one.
pub fn arc_chords(kind: MoveKind, sweep_rad: f64, geometric: usize) -> usize {
    if geometric == 0 || kind != MoveKind::Lead {
        return geometric;
    }
    let angle = std::f64::consts::PI / 12.;
    geometric.max((sweep_rad.abs() / angle).ceil() as usize)
}

pub(super) struct Motion<'a> {
    pub from: Joints,
    pub to: Joints,
    pub semantic: MoveKind,
    pub feed: Feed,
    pub curve: Option<Curve3>,
    pub tag: Option<&'a MoveTag>,
    pub flags: MoveFlags,
}

impl Motion<'_> {
    fn length(&self) -> f64 {
        self.curve.map_or_else(
            || tip(self.from).distance(tip(self.to)),
            |curve| curve.length(),
        )
    }

    fn tcp_motion(&self) -> TcpMotion {
        if let Some(
            curve @ (Curve3::Arc { center, normal, .. } | Curve3::Helix { center, normal, .. }),
        ) = self.curve
        {
            TcpMotion::Arc {
                center: center.to_array(),
                normal: normal.get().to_array(),
                sweep: curve.sweep().unwrap_or_default(),
            }
        } else if self.feed == Feed::Rapid {
            TcpMotion::Rapid
        } else {
            TcpMotion::Linear
        }
    }

    fn at(&self, f: f64) -> Joints {
        let mut joints = interpolate(self.from, self.to, f);
        if let Some(curve) = self.curve {
            joints[..3].copy_from_slice(&curve.point_at(f * curve.length()).to_array());
        }
        joints
    }
}

impl Context<'_> {
    /// Lower a fixed-axis move along `curve`: its own, or the line of the
    /// straight run that ends with it and runs `joined` moves ahead of it.
    pub(super) fn fixed(
        &mut self,
        start: &State,
        end: &State,
        movement: &chipwise_toolpath::Move,
        curve: Curve3,
        joined: &[super::Node],
        at: &Location,
    ) -> Result<(), LoweringError> {
        // Fixed-axis lowering approximates the rise and short join by
        // their chord. Validate its complete envelope before consuming
        // the command. The controller and replay see only actual motion.
        if movement.tag.axial_rise.as_ref().is_some_and(|rise| {
            !joined.is_empty()
                || start.pose.axis != end.pose.axis
                || start.pose.tip != curve.start()
                || end.pose.tip != curve.end()
                || rise.distance(movement, start.pose.axis).is_none()
                || rise.join_bound_mm() > self.options.tolerance.share(ToleranceStage::Orientation)
        }) {
            return Err(LoweringError::OrientationTolerance { at: at.clone() });
        }
        let flags = MoveFlags {
            singular_hold: start.singular || end.singular,
            ..MoveFlags::default()
        };
        let principal = match curve {
            Curve3::Arc { normal, .. } | Curve3::Helix { normal, .. } => {
                let normal = normal.get().to_array();
                // Keep the curve in part coordinates. A TCP post uses the
                // work plane; a single-axis pivot post may instead use a
                // carriage plane when the table is stationary.
                principal_normal(self.timing_frame.work_vector(normal))
                    || (matches!(self.machine.rotaries(), [axis] if axis.side == RotarySide::Table)
                        && start.joints[3..] == end.joints[3..]
                        && principal_normal(self.kin.linear_delta_for_tip(normal, start.joints)))
            }
            Curve3::Line { .. } => true,
        };
        let circular = curve.sweep().is_some();
        let motion = Motion {
            from: with_tip(start.joints, curve.start()),
            to: end.joints,
            semantic: movement.kind,
            feed: movement.feed,
            curve: Some(curve),
            tag: Some(&movement.tag),
            flags,
        };
        if !circular || (principal && movement.feed != Feed::Rapid && controller_arc_matches(curve))
        {
            let mut cmd = self.timed(motion, at)?;
            if !joined.is_empty() {
                // Station distances use the same work coordinate whose strict
                // monotonicity proved that the line can carry these sources.
                let work = |p: Point3| Vec3::from_array(self.timing_frame.work_point(p.to_array()));
                let from = work(curve.start());
                let delta = work(curve.end()) - from;
                let i = delta.abs().max_position();
                cmd.stations = joined
                    .iter()
                    .map(|node| (work(node.pose.tip)[i] - from[i]) / delta[i])
                    .collect();
            }
            self.result.items.push(super::LoweredItem::Move(cmd));
            return Ok(());
        }
        let share = self.tessellation_left;
        let count = if share > 0.0 {
            curve.segments_for_chord_error(share)
        } else {
            0
        };
        let sweep = curve.sweep().unwrap_or_default();
        let count = arc_chords(movement.kind, sweep, count);
        if count == 0 || count > MAX_TESSELLATION {
            return Err(LoweringError::Tessellation { at: at.clone() });
        }
        let length = curve.length();
        let radial = curve.radius().unwrap_or_default();
        let deviation = 2.0 * radial * chipwise_trig::sin(sweep / (4.0 * count as f64)).powi(2);
        self.result.max_tessellation_deviation_mm =
            self.result.max_tessellation_deviation_mm.max(deviation);
        let mut from = motion.from;
        for index in 1..=count {
            let to = with_tip(
                end.joints,
                curve.point_at(length * index as f64 / count as f64),
            );
            let cmd = self.timed(
                Motion {
                    from,
                    to,
                    curve: None,
                    flags: MoveFlags {
                        subdivided: true,
                        ..flags
                    },
                    ..motion
                },
                at,
            )?;
            self.result.items.push(super::LoweredItem::Move(cmd));
            from = to;
        }
        Ok(())
    }

    pub(super) fn spline(
        &mut self,
        start: &State,
        end: &State,
        curve: CubicSpline,
        semantic: MoveKind,
        feed: Feed,
        tag: &MoveTag,
        at: &Location,
    ) -> Result<(), LoweringError> {
        let share = self.tessellation_left;
        if share <= 0.0 {
            return Err(LoweringError::Tessellation { at: at.clone() });
        }
        let polyline = curve
            .linearize(share)
            .map_err(|_| LoweringError::Tessellation { at: at.clone() })?;
        let native_travel_checked = tip(start.joints) == curve.start()
            && start.joints[3..] == end.joints[3..]
            && self.spline_hull_in_travel(curve, start.joints)
            && self.spline_clears_machine(curve, start.joints, end.joints);
        let flags = MoveFlags {
            singular_hold: start.singular || end.singular,
            subdivided: polyline.points.len() > 2,
            ..MoveFlags::default()
        };
        let mut from = with_tip(start.joints, curve.start());
        for point in polyline.points.into_iter().skip(1) {
            let to = with_tip(end.joints, point);
            let cmd = self.timed(
                Motion {
                    from,
                    to,
                    semantic,
                    feed,
                    curve: None,
                    tag: Some(tag),
                    flags,
                },
                at,
            )?;
            self.result.items.push(LoweredItem::Move(cmd));
            from = to;
        }
        self.result.max_tessellation_deviation_mm = self
            .result
            .max_tessellation_deviation_mm
            .max(polyline.deviation_mm);
        self.result.splines.push(LoweredSpline {
            op: self.op,
            source: Source {
                span: at.span,
                index: at.index,
            },
            curve,
            chord_tolerance_mm: share,
            native_travel_checked,
        });
        Ok(())
    }

    fn spline_clears_machine(&self, curve: CubicSpline, from: Joints, to: Joints) -> bool {
        let Some(checker) = self.machine_checker else {
            return true;
        };
        // The derivative is a quadratic Bézier with three scaled control edges.
        let [first, second, third, last] = curve.control_points();
        let speed = 3.0
            * second
                .distance(first)
                .max(third.distance(second))
                .max(last.distance(third));
        checker
            .check_motion(
                self.assembly,
                self.obstacles,
                self.gauge,
                from,
                to,
                |fraction| curve.point(fraction),
                speed,
                false,
            )
            .is_none()
    }

    fn spline_hull_in_travel(&self, curve: CubicSpline, fixed: Joints) -> bool {
        let joints = self.machine.linear();
        if self.offset.is_none()
            && joints
                .iter()
                .any(|joint| joint.min.is_some() || joint.max.is_some())
        {
            return false;
        }
        let offset = Vec3::from_array(self.offset.unwrap_or_default())
            + crate::profile::zero_spindle().get() * self.gauge;
        let reserve = self.options.tolerance.share(ToleranceStage::Post);
        // With frozen rotary angles the TCP-to-carriage map is affine. The
        // image of the control hull plus coordinate rounding bounds the curve.
        curve.control_points().into_iter().all(|point| {
            let solved = self.kin.joints_for_tip(point.to_array(), fixed, self.gauge);
            let carriage = tip(solved) + offset;
            joints.iter().all(|joint| {
                let position = carriage[joint.name.index()];
                joint.contains(position - reserve) && joint.contains(position + reserve)
            })
        })
    }

    pub(super) fn simultaneous(
        &mut self,
        start: &State,
        end: &State,
        sample: &chipwise_toolpath::PoseSample,
        at: &Location,
    ) -> Result<(), LoweringError> {
        let mut waypoints = vec![start.clone()];
        if let Some((joint, [entry, closest, exit])) = self.interior_pole_pass(start, end) {
            let pose_at = |fraction| {
                slerp(start.pose.axis, end.pose.axis, fraction)
                    .map(|axis| Pose {
                        tip: start.pose.tip.lerp(end.pose.tip, fraction),
                        axis,
                    })
                    .ok_or_else(|| LoweringError::OrientationTolerance { at: at.clone() })
            };
            // Establish the swivel at the cone boundary before holding it
            // through the closest approach and the outgoing boundary.
            let mut held = self.intermediate(start, end, pose_at(entry)?, None, at)?;
            held.singular = true;
            waypoints.push(held.clone());
            let mut previous = entry;
            for fraction in [closest, exit] {
                if fraction > previous + 1e-12 {
                    held = self.intermediate(&held, end, pose_at(fraction)?, Some(joint), at)?;
                    waypoints.push(held.clone());
                    previous = fraction;
                }
            }
        }
        waypoints.push(end.clone());
        let initial_depth = u8::from(waypoints.len() > 2);
        let mut pending: Vec<_> = waypoints
            .windows(2)
            .rev()
            .map(|pair| (pair[0].clone(), pair[1].clone(), initial_depth))
            .collect();
        let angular_share = self.angular_share();
        while let Some((start, end, depth)) = pending.pop() {
            let bounds = self.orientation_bound(&start, &end, angular_share, at)?;
            if bounds <= angular_share.max(1e-12) {
                self.result.max_orientation_deviation_rad =
                    self.result.max_orientation_deviation_rad.max(bounds);
                self.result.max_orientation_deviation_mm = self
                    .result
                    .max_orientation_deviation_mm
                    .max(bounds * self.lever);
                if start.joints == end.joints {
                    continue;
                }
                let flags = MoveFlags {
                    singular_hold: start.singular || end.singular,
                    subdivided: depth > 0,
                    ..MoveFlags::default()
                };
                let cmd = self.timed(
                    Motion {
                        from: start.joints,
                        to: end.joints,
                        semantic: sample.kind,
                        feed: sample.feed,
                        curve: None,
                        tag: Some(&sample.tag),
                        flags,
                    },
                    at,
                )?;
                self.result.items.push(super::LoweredItem::Move(cmd));
            } else {
                if depth == MAX_REFINEMENT {
                    return Err(LoweringError::OrientationTolerance { at: at.clone() });
                }
                let axis = slerp(start.pose.axis, end.pose.axis, 0.5)
                    .ok_or_else(|| LoweringError::OrientationTolerance { at: at.clone() })?;
                let pose = Pose {
                    tip: start.pose.tip.lerp(end.pose.tip, 0.5),
                    axis,
                };
                let hold = self
                    .machine
                    .pole_joint(axis, self.setup, self.options.pole_cone_rad);
                let middle = self.intermediate(&start, &end, pose, hold, at)?;
                pending.push((middle.clone(), end, depth + 1));
                pending.push((start, middle, depth + 1));
            }
        }
        Ok(())
    }

    // A shortest-arc slerp lies in the plane spanned by its first direction
    // and tangent. The pole's projection into that plane gives the exact
    // closest phase, and its projected length gives the cone intersections.
    fn interior_pole_pass(&self, start: &State, end: &State) -> Option<(JointName, [f64; 3])> {
        let (joint, pole) = self.machine.swivel_pole(self.setup)?;
        let cone = self.options.pole_cone_rad;
        let a = start.pose.axis;
        let b = end.pose.axis;
        if [a, b]
            .into_iter()
            .any(|axis| axis.angle_to(&pole).min(axis.angle_to(&-pole)) <= cone)
        {
            return None;
        }
        let length = a.angle_to(&b);
        let normal = Unit3::new(a.get().cross(b.get()))?.get();
        let tangent = normal.cross(a.get());
        for pole in [pole, -pole] {
            let p = pole.get();
            let (x, y) = (p.dot(a.get()), p.dot(tangent));
            let phase = chipwise_trig::atan2(y, x);
            let radial = chipwise_trig::hypot(x, y);
            let miss = chipwise_trig::atan2(p.dot(normal).abs(), radial);
            if phase > 0.0 && phase < length && miss <= cone + 1e-14 {
                let half_width = chipwise_trig::acos((chipwise_trig::cos(cone) / radial).min(1.0));
                let closest = phase / length;
                let entry = ((phase - half_width) / length).clamp(0.0, closest);
                let exit = ((phase + half_width) / length).clamp(closest, 1.0);
                return Some((joint, [entry, closest, exit]));
            }
        }
        None
    }

    fn orientation_bound(
        &self,
        start: &State,
        end: &State,
        share: f64,
        at: &Location,
    ) -> Result<f64, LoweringError> {
        let theta = start.pose.axis.angle_to(&end.pose.axis);
        let span = self.angular_span(start.joints, end.joints);
        let error = || LoweringError::OrientationTolerance { at: at.clone() };
        let curvature = span.powi(2) + theta.powi(2);
        let mut max_chord = 0.0_f64;
        let distance = |f| {
            let intended = slerp(start.pose.axis, end.pose.axis, f).ok_or_else(error)?;
            let actual = self
                .orientation(interpolate(start.joints, end.joints, f))
                .ok_or_else(error)?;
            Ok::<_, LoweringError>(actual.get().distance(intended.get()))
        };
        // For the difference of the actual and intended unit vectors,
        // the rotation product rule bounds the second derivative by
        // (sum of joint angle changes)^2 + slerp angle^2. On a sample
        // interval the affine interpolant of the endpoint error differs
        // from the true error vector by at most curvature * h^2 / 8.
        let angle = |chord: f64| 2.0 * chipwise_trig::asin((chord * 0.5).min(1.0));
        for f in [0.0, 1.0] {
            max_chord = max_chord.max(distance(f)?);
        }
        if curvature == 0.0 {
            return Ok(angle(max_chord));
        }
        let mut intervals: u32 = 1;
        loop {
            let bound = angle(max_chord + curvature / (8.0 * f64::from(intervals).powi(2)) + 2e-14);
            if bound <= share || intervals == 32 || angle(max_chord) > share {
                return Ok(bound);
            }
            intervals *= 2;
            for n in (1..intervals).step_by(2) {
                max_chord = max_chord.max(distance(f64::from(n) / f64::from(intervals))?);
            }
        }
    }

    pub(super) fn angular_span(&self, from: Joints, to: Joints) -> f64 {
        self.machine
            .rotaries()
            .iter()
            .map(|axis| {
                let i = axis.name.index();
                (to[i] - from[i]).abs().to_radians()
            })
            .sum()
    }

    pub(super) fn machine_hit(&self, movement: &Motion<'_>) -> Option<MachineCollision> {
        let checker = self.machine_checker?;
        checker.check_motion(
            self.assembly,
            self.obstacles,
            self.gauge,
            movement.from,
            movement.to,
            |f| tip(movement.at(f)),
            movement.length(),
            movement.curve.and_then(|curve| curve.sweep()).is_none(),
        )
    }

    pub(super) fn machine_failure(
        at: &Location,
        collision: MachineCollision,
        reposition: bool,
    ) -> LoweringError {
        LoweringError::MachineCollision {
            at: Location {
                tip: collision.tip,
                ..at.clone()
            },
            collision,
            reposition,
        }
    }

    pub(super) fn timed(
        &mut self,
        movement: Motion<'_>,
        at: &Location,
    ) -> Result<TcpMove, LoweringError> {
        self.control.check()?;
        if let Some(collision) = self.machine_hit(&movement) {
            return Err(Self::machine_failure(at, collision, false));
        }
        self.timed_certified(movement, at)
    }

    pub(super) fn timed_certified(
        &mut self,
        movement: Motion<'_>,
        at: &Location,
    ) -> Result<TcpMove, LoweringError> {
        self.control.check()?;
        let error = |message| LoweringError::Timing {
            at: at.clone(),
            message,
        };
        let frame = self.timing_frame;
        let work =
            |command: Joints| with_tip(command, frame.work_point(tip(command).to_array()).into());
        let motion = movement.tcp_motion();
        let work_motion = match motion {
            TcpMotion::Arc {
                center,
                normal,
                sweep,
            } => TcpMotion::Arc {
                center: frame.work_point(center),
                normal: frame.work_vector(normal),
                sweep,
            },
            kind => kind,
        };
        let path = TcpPath::new(work(movement.from), work(movement.to), work_motion);
        let distance = path.commanded_distance();
        let tip_length = movement.length();
        let feed_per_minute = match movement.feed {
            Feed::Rapid => None,
            Feed::PerMinute(feed) => Some(feed),
            Feed::PerRevolution(feed) => Some(
                feed * self
                    .spindle
                    .ok_or_else(|| error("Per-revolution feed requires an active spindle speed"))?,
            ),
        };
        let nominal = feed_per_minute
            .or(self.machine.machine().max_rapid_mm_min)
            .map_or(0.0, |feed| 60.0 * tip_length / feed);
        let carriage_slopes = self.carriage_slopes(&movement, at)?;
        let trace = if self.machine.rotaries().is_empty() {
            None
        } else {
            Some(
                path.trace(self.timing_kin, self.gauge, [[0.0; 6]; 2], || {
                    self.control.check().is_err()
                })
                .ok_or_else(|| match self.control.check() {
                    Err(canceled) => canceled,
                    Ok(()) => LoweringError::WorkLimit { at: at.clone() },
                })?,
            )
        };
        let mut rates = Rates::default();
        let mut limited: f64 = 0.0;
        for &joint in self.timing_kin.joints() {
            let i = joint.name.index();
            let slope = if joint.name.is_rotary() {
                (movement.to[i] - movement.from[i]).abs()
            } else {
                carriage_slopes[i]
            };
            if let Some(limit) = joint.max_velocity {
                limited = limited.max(slope / limit);
            } else if slope > 0.0 {
                return Err(error(if joint.name.is_rotary() {
                    "The profile lacks a rate for a moving rotary"
                } else {
                    "The profile lacks a rate for a moving linear joint"
                }));
            }
            let (speed, curvature) = trace.as_ref().map_or_else(
                || path.joint_derivatives(joint.name),
                |trace| (trace.speed[i], trace.curvature[i]),
            );
            rates.constrain(joint, speed, curvature);
        }
        let duration_s = nominal.max(limited);
        let requested = feed_per_minute.map_or(f64::INFINITY, |feed| {
            if tip_length == 0.0 {
                // The post encodes a stationary-tip feed in degrees per minute.
                duration_s.recip()
            } else {
                feed / (60.0 * distance)
            }
        });
        let achievable_duration_s = rates.profile(requested).duration();
        let start_s = self.result.total_time_s;
        let end = start_s + achievable_duration_s;
        if !nominal.is_finite()
            || !duration_s.is_finite()
            || duration_s <= 0.0
            || !end.is_finite()
            || end <= start_s
        {
            return Err(error("Move duration is outside the representable range"));
        }
        self.result.total_time_s = end;
        Ok(TcpMove {
            motion,
            semantic: movement.semantic,
            from: movement.from,
            to: movement.to,
            feed: movement.feed,
            spindle_rpm: self.spindle,
            start_s,
            duration_s,
            achievable_duration_s: Some(achievable_duration_s),
            tool: self.tool,
            op: self.op,
            source: Source {
                span: at.span,
                index: at.index,
            },
            stations: Box::default(),
            tag: movement.tag.cloned().map(|mut tag| {
                tag.axial_rise = None;
                tag
            }),
            flags: MoveFlags {
                rate_limited: (feed_per_minute.is_some()
                    || self.machine.machine().max_rapid_mm_min.is_some())
                    && limited > nominal + nominal * 1e-12,
                ..movement.flags
            },
        })
    }

    fn carriage_slopes(
        &self,
        movement: &Motion<'_>,
        at: &Location,
    ) -> Result<[f64; 3], LoweringError> {
        let curvature = self.carriage_curvature(movement);
        let angular = self.angular_span(movement.from, movement.to);
        let sweep = movement
            .curve
            .and_then(|curve| curve.sweep())
            .unwrap_or_default();
        let required = ((angular + sweep) / 0.04)
            .max((curvature / 0.008).sqrt())
            .ceil();
        if !required.is_finite() || required > MAX_TRACE as f64 {
            return Err(LoweringError::WorkLimit { at: at.clone() });
        }
        let steps = (required as usize).max(1);
        let at_fraction = |fraction| self.carriage_point(movement.at(fraction));
        let mut max_slope = [0.0_f64; 3];
        let mut previous = at_fraction(0.0);
        self.check_travel(at, previous)?;
        for i in 1..=steps {
            if i % 256 == 0 {
                self.control.check()?;
            }
            let fraction = i as f64 / steps as f64;
            let next = at_fraction(fraction);
            self.check_travel(at, next)?;
            self.check_between(
                at,
                &at_fraction,
                curvature,
                ((i - 1) as f64 / steps as f64, fraction),
                [previous.1, next.1],
                0,
            )?;
            let slope = (next.1 - previous.1).abs() * steps as f64;
            for (max, slope) in max_slope.iter_mut().zip(slope.to_array()) {
                *max = max.max(slope);
            }
            previous = next;
        }
        // Retain the historical velocity-only bound for feed audits and
        // angular feed words. Achievable timing uses the shared TCP trace.
        let derivative_pad = curvature / (2.0 * steps as f64);
        Ok(max_slope.map(|slope| slope + derivative_pad))
    }

    fn carriage_point(&self, command: Joints) -> (Point3, Vec3) {
        let pose = tip(command);
        let solved = self
            .kin
            .joints_for_tip(pose.to_array(), command, self.gauge);
        let reference = tip(solved)
            + Vec3::from_array(self.offset.unwrap_or_default())
            + crate::profile::zero_spindle().get() * self.gauge;
        (pose, reference)
    }

    /// Necessary endpoint test for branch selection. The emitted motion
    /// still needs the full trace check between endpoints.
    pub(super) fn branch_in_travel(
        &self,
        state: &State,
        at: &Location,
        blocker: &mut Option<LoweringError>,
    ) -> bool {
        if self.offset.is_none() || self.machine.rotaries().is_empty() {
            return true;
        }
        match self.check_travel(at, self.carriage_point(state.joints)) {
            Ok(()) => true,
            Err(error) => {
                blocker.get_or_insert(error);
                false
            }
        }
    }

    fn check_travel(
        &self,
        at: &Location,
        (part, carriage): (Point3, Vec3),
    ) -> Result<(), LoweringError> {
        if !carriage.is_finite() {
            return Err(LoweringError::Timing {
                at: at.clone(),
                message: "TCP carriage position is non-finite",
            });
        }
        if self.offset.is_some() {
            for joint in self.machine.linear() {
                let position = carriage[joint.name.index()];
                if !joint.contains(position) {
                    return Err(LoweringError::TravelExceeded {
                        at: Location {
                            tip: part,
                            ..at.clone()
                        },
                        joint: joint.name.as_str(),
                        position,
                    });
                }
            }
        }
        Ok(())
    }

    fn check_between(
        &self,
        at: &Location,
        position: &impl Fn(f64) -> (Point3, Vec3),
        curvature: f64,
        interval: (f64, f64),
        endpoints: [Vec3; 2],
        depth: u8,
    ) -> Result<(), LoweringError> {
        let (from, to) = interval;
        let [a, b] = endpoints;
        let square = (to - from).powi(2);
        if self.offset.is_none()
            || curvature == 0.0
            || self.machine.linear().iter().all(|joint| {
                let i = joint.name.index();
                let pad = if (b[i] - a[i]).abs() >= curvature * square * 0.5 {
                    0.0 // A secant this steep establishes monotonicity.
                } else {
                    curvature * square / 8.0
                };
                joint.contains(a[i].min(b[i]) - pad) && joint.contains(a[i].max(b[i]) + pad)
            })
        {
            return Ok(());
        }
        if depth >= 20 {
            return Err(LoweringError::WorkLimit { at: at.clone() });
        }
        let mid = from.midpoint(to);
        let point = position(mid);
        self.check_travel(at, point)?;
        self.check_between(
            at,
            position,
            curvature,
            (from, mid),
            [a, point.1],
            depth + 1,
        )?;
        self.check_between(at, position, curvature, (mid, to), [point.1, b], depth + 1)
    }

    fn carriage_curvature(&self, movement: &Motion<'_>) -> f64 {
        let from = tip(movement.from);
        let to = tip(movement.to);
        let work = self.kin.work_from_part();
        let translation = Vec3::new(work[3], work[7], work[11]);
        let mut table = PathBound {
            radius: from.length().max(to.length()) + translation.length(),
            speed: from.distance(to),
            curvature: 0.0,
        };
        if let Some(Curve3::Arc { center, normal, .. } | Curve3::Helix { center, normal, .. }) =
            movement.curve
        {
            let (radius, rise) = arc_dimensions(from, to, center, normal);
            let sweep = movement
                .curve
                .and_then(|curve| curve.sweep())
                .unwrap_or_default();
            table.radius = center.length()
                + translation.length()
                + radius
                + rise
                + (from - center).dot(normal.get()).abs();
            table.speed = radius * sweep + rise;
            table.curvature = radius * sweep.powi(2);
        }
        let mut head = PathBound {
            radius: self.gauge,
            speed: 0.0,
            curvature: 0.0,
        };
        for axis in self.machine.rotaries() {
            let i = axis.name.index();
            let delta = (movement.to[i] - movement.from[i]).abs().to_radians();
            let bound = if axis.side == RotarySide::Table {
                &mut table
            } else {
                &mut head
            };
            bound.rotate(Vec3::from_array(axis.pivot).length(), delta);
        }
        table.curvature + head.curvature
    }
}

struct PathBound {
    radius: f64,
    speed: f64,
    curvature: f64,
}

impl PathBound {
    fn rotate(&mut self, pivot: f64, angle: f64) {
        let radius = self.radius + pivot;
        self.curvature += 2.0 * angle * self.speed + angle * angle * radius;
        self.speed += angle * radius;
        self.radius = radius + pivot;
    }
}

pub(super) fn tip(joints: Joints) -> Point3 {
    Vec3::new(joints[0], joints[1], joints[2])
}

pub(super) fn with_tip(mut joints: Joints, tip: Point3) -> Joints {
    joints[..3].copy_from_slice(&tip.to_array());
    joints
}

pub(super) fn interpolate(start: Joints, end: Joints, f: f64) -> Joints {
    std::array::from_fn(|i| (1.0 - f) * start[i] + f * end[i])
}

fn slerp(start: Unit3, end: Unit3, f: f64) -> Option<Unit3> {
    if f == 0.0 {
        return Some(start);
    }
    if f == 1.0 {
        return Some(end);
    }
    let a = start.get();
    let b = end.get();
    let cross = a.cross(b);
    if cross.length() < 1e-14 && a.dot(b) >= 0.0 {
        return Unit3::new(a.lerp(b, f));
    }
    let normal = Unit3::new(cross / cross.abs().max_element())?;
    let theta = start.angle_to(&end);
    let (sin, cos) = chipwise_trig::sin_cos(f * theta);
    Unit3::new(a * cos + normal.get().cross(a) * sin)
}

fn arc_dimensions(from: Point3, to: Point3, center: Point3, normal: Unit3) -> (f64, f64) {
    let n = normal.get();
    let radial = |p: Point3| n.cross(p - center).length();
    (radial(from).max(radial(to)), (to - from).dot(n).abs())
}

fn principal_normal(normal: [f64; 3]) -> bool {
    let n = Vec3::from_array(normal).abs();
    let transverse = chipwise_trig::hypot(n.x.min(n.y), n.z.min(n.x.max(n.y)));
    transverse <= 1e-10
}

fn controller_arc_matches(curve: Curve3) -> bool {
    let (center, normal) = match curve {
        Curve3::Arc { center, normal, .. } | Curve3::Helix { center, normal, .. } => {
            (center, normal)
        }
        Curve3::Line { .. } => return true,
    };
    let (largest, _) = arc_dimensions(curve.start(), curve.end(), center, normal);
    // Curve3 admits tiny endpoint corrections. A controller plane arc uses
    // one radius, so retain only numerical-roundoff differences as arcs.
    let radius = curve.radius().unwrap_or_default();
    (largest - radius).abs() <= 1e-12 * radius.max(1.0)
}
