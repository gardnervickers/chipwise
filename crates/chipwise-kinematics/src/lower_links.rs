//! Expand clearance requests and fixed-axis hole cycles into TCP motion.
#![warn(missing_docs)]

use std::f64::consts::FRAC_PI_4;

use chipwise_toolpath::{CycleKind, DrillStations, MoveTag};

use super::motion::{Motion, interpolate, tip, with_tip};
use super::{
    Clearance, Context, Feed, HoleCycle, HoleTarget, Joints, Location, LoweredCycle, LoweredItem,
    LoweredReposition, LoweringError, MoveFlags, MoveKind, Point3, Pose, PoseClearance,
    RepositionReason, Source, State, TcpMove, Unit3, Vec3,
};

const MAX_CLEARANCE_ATTEMPTS: u32 = 7;
const MAX_SWEEP_DEPTH: u8 = 20;
const MAX_SWEEP_QUERIES: usize = 131_072;
/// A leg that moves the tip and turns each rotary by no more than this, in
/// mm and degrees, is not a move.
const PHANTOM: f64 = 1e-9;
const MAX_CYCLE_MOVES: usize = 65_536;

type RepositionTrace = Vec<(Joints, Joints, MoveKind)>;

fn reposition_movement(
    (from, to, semantic): (Joints, Joints, MoveKind),
    approach_feed: Feed,
    flags: MoveFlags,
) -> Motion<'static> {
    Motion {
        from,
        to,
        semantic,
        feed: if semantic == MoveKind::Lead {
            approach_feed
        } else {
            Feed::Rapid
        },
        curve: None,
        tag: None,
        flags,
    }
}

impl Context<'_> {
    /// Return the physical tip height before any controller work offset.
    /// With table-only rotation the spindle stays parallel to machine Z.
    fn height(&self, state: &State, tip: Point3) -> f64 {
        self.kin
            .joints_for_tip(tip.to_array(), state.joints, self.gauge)[2]
    }

    pub(super) fn vertical_clearance(
        &mut self,
        start: &State,
        clearance_z: f64,
        at: &Location,
        entry: bool,
    ) -> Result<(), LoweringError> {
        let lift = clearance_z - self.height(start, start.pose.tip);
        if lift <= PHANTOM {
            return Ok(());
        }
        let normal = self
            .orientation(start.joints)
            .ok_or_else(|| LoweringError::UnreachableOrientation { at: at.clone() })?;
        let high = with_tip(start.joints, start.pose.tip + normal.get() * lift);
        let (from, to, semantic) = if entry {
            (high, start.joints, MoveKind::Rapid)
        } else {
            (start.joints, high, MoveKind::Retract)
        };
        let provider = self.clearance.expect("validated clearance provider");
        if let Err(tip) = self.reposition_clear(&[(from, to, semantic)], provider, from)? {
            return Err(LoweringError::RepositionBlocked {
                at: Location { tip, ..at.clone() },
            });
        }
        let setup_withdrawal = !entry && self.options.xyz_entry_clearance_z.is_some();
        let motion = self.timed(
            Motion {
                from,
                to,
                semantic,
                feed: Feed::Rapid,
                curve: None,
                tag: None,
                flags: MoveFlags {
                    setup_withdrawal,
                    ..MoveFlags::default()
                },
            },
            at,
        )?;
        let item = if setup_withdrawal {
            // Setup shutdown is distinct from the operation's own retract.
            LoweredItem::Reposition(LoweredReposition {
                reason: RepositionReason::End,
                via: Clearance::Plane {
                    point: tip(high),
                    normal,
                },
                expanded: vec![motion],
            })
        } else {
            LoweredItem::Move(motion)
        };
        self.result.items.push(item);
        Ok(())
    }

    /// An inter-operation traverse with stationary rotaries has no linker
    /// certificate. Clear the setup along the actual tool axis, even when
    /// both endpoints are low beside a tall fixture. A turn still needs
    /// the separate swept clearance in reposition_trace.
    pub(super) fn start_clearance(&self, from: &State, to: &State) -> Clearance {
        match (&self.options.setup_envelope, self.orientation(from.joints)) {
            (Some(setup), Some(normal))
                if from.joints[3..] == to.joints[3..]
                    && (to.pose.tip - from.pose.tip).cross(normal.get()).length() > PHANTOM =>
            {
                let height = setup
                    .top(normal)
                    .max(normal.get().dot(from.pose.tip))
                    .max(normal.get().dot(to.pose.tip))
                    + self.options.rewind_distance_mm;
                Clearance::Plane {
                    point: normal.get() * height,
                    normal,
                }
            }
            _ => self.generated_clearance(from.pose, to.pose),
        }
    }

    pub(super) fn generated_clearance(&self, from: Pose, to: Pose) -> Clearance {
        let pivot = from.tip.midpoint(to.tip);
        let distance = self.options.rewind_distance_mm;
        if from.axis.get().dot(to.axis.get()) > -0.5 {
            let normal = Unit3::new(from.axis.get() + to.axis.get()).unwrap_or(from.axis);
            let end_height = (from.tip - pivot).dot(normal.get()).abs();
            Clearance::Plane {
                point: pivot + normal.get() * (end_height + distance),
                normal,
            }
        } else {
            // A bisecting plane is ill-conditioned for nearly opposite tool axes.
            Clearance::Sphere {
                center: pivot,
                radius: pivot.distance(from.tip).max(pivot.distance(to.tip)) + distance,
            }
        }
    }

    pub(super) fn reposition(
        &mut self,
        from: &State,
        to: &State,
        via: Clearance,
        reason: RepositionReason,
        approach_feed: Feed,
        at: &Location,
    ) -> Result<(), LoweringError> {
        let (via, chain) = self.reposition_trace(from, to, via, reason, approach_feed, at)?;
        let flags = MoveFlags {
            rewind: reason == RepositionReason::Rewind,
            singular_hold: from.singular || to.singular,
            ..MoveFlags::default()
        };
        let expanded = chain
            .into_iter()
            .map(|leg| self.timed_certified(reposition_movement(leg, approach_feed, flags), at))
            .collect::<Result<Vec<_>, _>>()?;
        self.result
            .items
            .push(LoweredItem::Reposition(LoweredReposition {
                reason,
                via,
                expanded,
            }));
        Ok(())
    }

    pub(super) fn rewind_is_clear(
        &self,
        from: &State,
        to: &State,
        via: Clearance,
        at: &Location,
        machine_blocker: &mut Option<LoweringError>,
    ) -> Result<bool, LoweringError> {
        if self.clearance.is_none() && self.machine_checker.is_none() {
            return Ok(true);
        }
        match self.reposition_trace(from, to, via, RepositionReason::Rewind, Feed::Rapid, at) {
            Ok(_) => Ok(true),
            Err(LoweringError::RepositionBlocked { .. }) => Ok(false),
            Err(error @ LoweringError::MachineCollision { .. }) => {
                machine_blocker.get_or_insert(error);
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    fn reposition_trace(
        &self,
        from: &State,
        to: &State,
        via: Clearance,
        reason: RepositionReason,
        approach_feed: Feed,
        at: &Location,
    ) -> Result<(Clearance, RepositionTrace), LoweringError> {
        let failed_at = |tip| LoweringError::RepositionBlocked {
            at: Location { tip, ..at.clone() },
        };
        let failed = || failed_at(from.pose.tip);
        let from_axis = self.orientation(from.joints).ok_or_else(failed)?;
        let to_axis = self.orientation(to.joints).ok_or_else(failed)?;
        let attempts = if self.clearance.is_some() || self.machine_checker.is_some() {
            MAX_CLEARANCE_ATTEMPTS
        } else {
            1
        };
        let pinned = self.options.indexed_rotaries.contains_key(&at.op_id.0);
        let indexed = from.joints[3..] != to.joints[3..]
            && match reason {
                _ if self.options.table_clearance_z.is_some() => true,
                RepositionReason::OrientationChange => {
                    pinned || matches!(via, Clearance::Cylinder { .. } | Clearance::Sphere { .. })
                }
                RepositionReason::Start => pinned,
                _ => false,
            };
        let mut blocked_at = from.pose.tip;
        let mut machine_blocker = None;
        for attempt in 0..attempts {
            self.control.check()?;
            let lift = self.options.rewind_distance_mm * f64::from(2_u32.pow(attempt) - 1);
            let raised = raise(via, lift);
            let Some(retract) = ray_exit(raised, from.pose.tip, from_axis) else {
                continue;
            };
            let Some(approach) = ray_exit(raised, to.pose.tip, to_axis) else {
                continue;
            };

            // A radial exit on its own can leave the carriage low and
            // off to the side. Hold machine Z throughout the turn and
            // lateral transfer, while respecting any higher requested exit.
            let table = self.options.table_clearance_z.filter(|_| indexed);
            let (retract, approach) = match table {
                Some(floor) => {
                    let before = self.height(from, retract);
                    let after = self.height(to, approach);
                    let z = (floor + lift).max(before).max(after);
                    (
                        retract + from_axis.get() * (z - before),
                        approach + to_axis.get() * (z - after),
                    )
                }
                None => (retract, approach),
            };
            let parked_before = with_tip(from.joints, retract);
            let mut chain = vec![(from.joints, parked_before, MoveKind::Retract)];
            let mut current = parked_before;
            if indexed {
                // Hold the physical carriage at the retracted position when
                // turning. TCP follows chords between its part-frame commands.
                let park = self
                    .kin
                    .joints_for_tip(retract.to_array(), current, self.gauge);
                let steps =
                    (self.angular_span(from.joints, to.joints) / 2.5_f64.to_radians()).ceil();
                if steps > MAX_SWEEP_QUERIES as f64 {
                    return Err(LoweringError::WorkLimit { at: at.clone() });
                }
                let steps = (steps as usize).max(1);
                for i in 1..=steps {
                    let mut joints = interpolate(park, to.joints, i as f64 / steps as f64);
                    joints[..3].copy_from_slice(&park[..3]);
                    let tip =
                        Point3::from_array(self.kin.forward_with_gauge(joints, self.gauge).tip);
                    let next = with_tip(joints, tip);
                    chain.push((current, next, MoveKind::Link));
                    current = next;
                }
            } else {
                current = with_tip(to.joints, retract);
                chain.push((parked_before, current, MoveKind::Link));
            }
            let waypoints = if table.is_some() {
                vec![approach]
            } else if let Some(waypoints) = transfer(raised, tip(current), approach) {
                waypoints
            } else {
                continue;
            };
            for point in waypoints {
                let next = with_tip(to.joints, point);
                chain.push((current, next, MoveKind::Link));
                current = next;
            }
            let approach_kind = if approach_feed == Feed::Rapid {
                MoveKind::Rapid
            } else {
                MoveKind::Lead
            };
            chain.push((current, to.joints, approach_kind));
            let mut last = from.joints;
            chain.retain_mut(|(a, b, _)| {
                if !indexed && a[3..] != b[3..] {
                    b[..3].copy_from_slice(&last[..3]);
                }
                *a = last;
                // Radial tangent calculations can reproduce a surface point
                // a few ulps away, and a rotary wound many turns its angle.
                // Avoid a phantom rapid between them: it would take no time.
                let turned = a[3..]
                    .iter()
                    .zip(&b[3..])
                    .fold(0.0_f64, |turned, (a, b)| turned.max((a - b).abs()));
                if turned <= PHANTOM && tip(*a).distance(tip(*b)) <= PHANTOM {
                    return false;
                }
                last = *b;
                true
            });

            if self.machine_checker.is_some() {
                machine_blocker = None;
                for leg in chain.iter().copied().chain(chain.is_empty().then_some((
                    from.joints,
                    from.joints,
                    MoveKind::Rapid,
                ))) {
                    self.control.check()?;
                    let movement = reposition_movement(leg, approach_feed, MoveFlags::default());
                    if let Some(hit) = self.machine_hit(&movement) {
                        machine_blocker = Some(hit);
                        break;
                    }
                }
                if machine_blocker.is_some() {
                    continue;
                }
            }
            if let Some(provider) = self.clearance {
                let clear = self.reposition_clear(&chain, provider, from.joints)?;
                self.control.check()?;
                if let Err(witness) = clear {
                    if indexed {
                        blocked_at = witness;
                    }
                    continue;
                }
            }

            return Ok((raised, chain));
        }
        Err(machine_blocker.map_or_else(
            || failed_at(blocked_at),
            |hit| Self::machine_failure(at, hit, true),
        ))
    }

    fn reposition_clear(
        &self,
        chain: &[(Joints, Joints, MoveKind)],
        provider: &dyn PoseClearance,
        start: Joints,
    ) -> Result<Result<(), Point3>, LoweringError> {
        #[derive(Clone, Copy)]
        struct Sample {
            f: f64,
            pose: (Point3, Unit3),
        }

        let sample = |joints, f| {
            let pose = (tip(joints), self.orientation(joints)?);
            (provider.translation_is_clear(pose.0, pose.0, pose.1)
                || provider.pose_margin(pose.0, pose.1) >= 0.0)
                .then_some(Sample { f, pose })
        };

        let Some(mut first) = sample(start, 0.0) else {
            return Ok(Err(tip(start)));
        };
        if chain.is_empty() {
            return Ok(provider
                .path_clear(&[first.pose], &[])
                .map_err(|_| first.pose.0));
        }

        let radius = self.options.clearance_radius_mm;
        let turned = self.certified_turn(chain, provider, radius);
        let mut remaining = MAX_SWEEP_QUERIES;
        for (leg, &(from, to, _)) in chain.iter().enumerate() {
            if turned.contains(&leg) {
                // The last pose of the turn starts the next leg.
                if !turned.contains(&(leg + 1)) {
                    let Some(last) = sample(to, 1.0) else {
                        return Ok(Err(tip(to)));
                    };
                    first = Sample { f: 0.0, ..last };
                }
                continue;
            }
            let Some(last) = sample(to, 1.0) else {
                return Ok(Err(tip(to)));
            };
            if from[3..] == to[3..]
                && provider.translation_is_clear(first.pose.0, last.pose.0, first.pose.1)
            {
                first = Sample { f: 0.0, ..last };
                continue;
            }
            let angular_travel = self.angular_span(from, to);
            let tip_travel = first.pose.0.distance(last.pose.0);
            let position_scale = first.pose.0.abs().max(last.pose.0.abs()).max_element();
            let angular_scale = self.machine.rotaries().iter().fold(1.0_f64, |scale, axis| {
                let i = axis.name.index();
                scale.max(from[i].abs().max(to[i].abs()).to_radians())
            });
            let position_pad = 32.0 * f64::EPSILON * position_scale;
            let angular_pad = 32.0 * f64::EPSILON * angular_scale;
            let mut pending = vec![(first, last, 0)];
            while let Some((left, right, depth)) = pending.pop() {
                self.control.check()?;
                if remaining == 0 {
                    return Ok(Err(left.pose.0));
                }
                remaining -= 1;

                let width = right.f - left.f;
                let (a, u) = left.pose;
                let (b, v) = right.pose;
                // TCP follows a part-frame chord. The summed angular travels
                // cover rotations about moving axes in the kinematic chain.
                let translation = (tip_travel * width).max(a.distance(b)) + position_pad;
                let rotation = (angular_travel * width).max(u.angle_to(&v)) + angular_pad;
                let bound = translation + radius * rotation;
                if !bound.is_finite() {
                    return Ok(Err(left.pose.0));
                }
                match provider.path_clear(&[left.pose, right.pose], &[bound]) {
                    Ok(()) => continue,
                    // Each query supplies one interval, with relative index zero.
                    Err(0) => {}
                    Err(_) => return Ok(Err(left.pose.0)),
                }
                if depth == MAX_SWEEP_DEPTH {
                    return Ok(Err(left.pose.0));
                }
                let f = left.f.midpoint(right.f);
                let joints = interpolate(from, to, f);
                let Some(mid) = sample(joints, f) else {
                    return Ok(Err(tip(joints)));
                };
                // Visit earlier motion first and keep the midpoint for both children.
                pending.push((mid, right, depth + 1));
                pending.push((left, mid, depth + 1));
            }
            first = Sample { f: 0.0, ..last };
        }
        Ok(Ok(()))
    }

    /// The legs of `chain` that one certificate clears as a whole: the
    /// longest run that turns a single rotary and nothing else. In the part
    /// frame such a run is a rigid rotation of the tool about one line, so
    /// the provider can clear it once for its whole travel instead of once
    /// per step. The line is found from three of the run's poses and every
    /// pose of the run is checked to lie on that rotation.
    fn certified_turn(
        &self,
        chain: &[(Joints, Joints, MoveKind)],
        provider: &dyn PoseClearance,
        radius: f64,
    ) -> std::ops::Range<usize> {
        let turning = |(from, to, _): &(Joints, Joints, MoveKind)| {
            let mut moved = self
                .machine
                .rotaries()
                .iter()
                .map(|axis| axis.name.index())
                .filter(|&i| from[i] != to[i]);
            moved.next().filter(|_| moved.next().is_none())
        };
        let mut best = 0..0;
        let mut start = 0;
        while start < chain.len() {
            let Some(slot) = turning(&chain[start]) else {
                start += 1;
                continue;
            };
            let end = start
                + chain[start..]
                    .iter()
                    .take_while(|leg| turning(leg) == Some(slot))
                    .count();
            if end - start > best.len() {
                best = start..end;
            }
            start = end;
        }
        // A short turn is cheaper to check step by step.
        if best.len() < 4 {
            return 0..0;
        }
        let poses: Option<Vec<_>> = std::iter::once(chain[best.start].0)
            .chain(chain[best.clone()].iter().map(|&(_, to, _)| to))
            .map(|joints| Some((tip(joints), self.orientation(joints)?)))
            .collect();
        let Some(poses) = poses else {
            return 0..0;
        };
        // A point carried a fixed distance up the tool, for a tip that lies
        // on the line itself.
        let reach = radius.max(1.0);
        let carried = |(tip, axis): (Point3, Unit3)| tip + axis.get() * reach;
        let n = poses.len() - 1;
        let picks = [poses[0], poses[n / 3], poses[2 * n / 3]];
        let line = [picks.map(|pose| pose.0), picks.map(carried)]
            .into_iter()
            .filter_map(|[a, b, c]| rotation_line(a, b, c))
            .max_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(center, direction, _)| (center, direction));
        let Some((center, direction)) = line else {
            return 0..0;
        };
        let d = direction.get();
        let place = |point: Point3| {
            let v = point - center;
            (v.dot(d), (v - d * v.dot(d)).length())
        };
        let scale = poses
            .iter()
            .map(|pose| pose.0.abs().max_element())
            .fold(reach, f64::max);
        let eps = 1e-9 * scale;
        // Which way the carried point lies round the line from the tip:
        // with the distances, this tells a turned pose from its mirror
        // image.
        let side = |pose: (Point3, Unit3)| {
            let off = |point: Point3| {
                let v = point - center;
                v - d * v.dot(d)
            };
            d.dot(off(pose.0).cross(off(carried(pose))))
        };
        let (tip0, carried0, side0) = (place(poses[0].0), place(carried(poses[0])), side(poses[0]));
        let rigid = poses.iter().all(|&pose| {
            let (a, b) = (place(pose.0), place(carried(pose)));
            (a.0 - tip0.0).abs() <= eps
                && (a.1 - tip0.1).abs() <= eps
                && (b.0 - carried0.0).abs() <= eps
                && (b.1 - carried0.1).abs() <= eps
                && (side(pose) - side0).abs() <= eps * scale
        });
        if !rigid {
            return 0..0;
        }
        // Within a leg the rotary turns evenly while the tip follows the
        // chord between its poses, so the tool is the turned tool moved by
        // the gap between chord and arc. A chord of a circle of radius r
        // over an angle t, travelled evenly, stays within r t^2 / 8 of the
        // point travelling the arc. The poses fit the turn to `eps`.
        let travel = chain[best.clone()]
            .iter()
            .map(|&(from, to, _)| {
                let turned = self.angular_span(from, to);
                tip0.1 * turned * turned / 8.0
            })
            .fold(0.0, f64::max)
            + 4.0 * eps;
        if provider.rotation_is_clear(center, direction, poses[0].0, poses[0].1, travel) {
            best
        } else {
            0..0
        }
    }

    pub(super) fn cycle(
        &mut self,
        start: &State,
        axis: Unit3,
        cycle: &HoleCycle,
        holes: &[HoleTarget],
        at: &Location,
    ) -> Result<(), LoweringError> {
        let mut trace = CycleTrace {
            joints: start.joints,
            poses: Vec::new(),
            flags: MoveFlags {
                singular_hold: start.singular,
                ..MoveFlags::default()
            },
            at: at.clone(),
        };
        for (index, hole) in holes.iter().enumerate() {
            trace.at.index =
                u32::try_from(index).map_err(|_| LoweringError::WorkLimit { at: at.clone() })?;
            trace.at.tip = hole.top;
            trace.hole(self, *cycle, *hole, axis)?;
        }
        let rotaries = with_tip(start.joints, Point3::ZERO);
        self.result.items.push(LoweredItem::Cycle(LoweredCycle {
            rotaries,
            axis,
            cycle: *cycle,
            holes: holes.to_vec(),
            source: Source {
                span: at.span,
                index: 0,
            },
            expanded: trace.poses,
        }));
        Ok(())
    }
}

/// The line a point turning about it passes `a`, `b` and `c` on: the axis
/// through the circle's centre, with the circle's size squared as a
/// measure of how well three points fix it.
fn rotation_line(a: Point3, b: Point3, c: Point3) -> Option<(Point3, Unit3, f64)> {
    let (u, v) = (b - a, c - a);
    let normal = u.cross(v);
    let area = normal.length_squared();
    if area <= 1e-18 * u.length_squared().max(v.length_squared()).powi(2) {
        return None;
    }
    let center = a
        + (v.cross(normal) * u.length_squared() + normal.cross(u) * v.length_squared())
            / (2.0 * area);
    Some((center, Unit3::new(normal)?, area))
}

fn raise(surface: Clearance, height: f64) -> Clearance {
    match surface {
        Clearance::Plane { point, normal } => Clearance::Plane {
            point: point + normal.get() * height,
            normal,
        },
        Clearance::Cylinder {
            point,
            axis,
            radius,
        } => Clearance::Cylinder {
            point,
            axis,
            radius: radius + height,
        },
        Clearance::Sphere { center, radius } => Clearance::Sphere {
            center,
            radius: radius + height,
        },
    }
}

fn ray_exit(surface: Clearance, tip: Point3, axis: Unit3) -> Option<Point3> {
    let direction = axis.get();
    let travel = match surface {
        Clearance::Plane { point, normal } => {
            let normal = normal.get();
            let height = (point - tip).dot(normal);
            if height <= 0.0 {
                return Some(tip);
            }
            let rise = direction.dot(normal);
            if rise <= 0.0 {
                return None;
            }
            height / rise
        }
        Clearance::Sphere { center, radius } => radial_exit(tip - center, direction, radius)?,
        Clearance::Cylinder {
            point,
            axis,
            radius,
        } => {
            let radial = |vector: Vec3| vector - axis.get() * axis.get().dot(vector);
            radial_exit(radial(tip - point), radial(direction), radius)?
        }
    };
    let point = tip + direction * travel;
    point.is_finite().then_some(point)
}

fn radial_exit(from: Vec3, direction: Vec3, radius: f64) -> Option<f64> {
    if !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let from = from / radius;
    let outside = from.length_squared() - 1.0;
    if outside >= 0.0 {
        return Some(0.0);
    }
    let perpendicular_speed = direction.length();
    if perpendicular_speed <= 1e-14 {
        return None;
    }
    let b = from.dot(direction / perpendicular_speed);
    let root = (b * b - outside).sqrt();
    // Rationalize the positive root when subtracting nearly equal terms.
    let exit = if b >= 0.0 {
        -outside / (root + b)
    } else {
        root - b
    };
    Some(exit * (radius / perpendicular_speed))
}

fn transfer(surface: Clearance, from: Point3, to: Point3) -> Option<Vec<Point3>> {
    match surface {
        Clearance::Plane { .. } => Some(vec![to]),
        Clearance::Sphere { center, radius } => radial_transfer(from, to, center, None, radius),
        Clearance::Cylinder {
            point,
            axis,
            radius,
        } => radial_transfer(from, to, point, Some(axis), radius),
    }
}

fn radial_transfer(
    from: Point3,
    to: Point3,
    origin: Point3,
    cylinder: Option<Unit3>,
    radius: f64,
) -> Option<Vec<Point3>> {
    let center_at = |point: Point3| {
        cylinder.map_or(origin, |axis| {
            origin + axis.get() * (point - origin).dot(axis.get())
        })
    };
    let a = center_at(from);
    let b = center_at(to);
    let radial_a = from - a;
    let radial_b = to - b;
    let delta = radial_b - radial_a;
    let length_sq = delta.length_squared();
    let nearest = if length_sq == 0.0 {
        radial_a
    } else {
        radial_a.lerp(radial_b, (-radial_a.dot(delta) / length_sq).clamp(0.0, 1.0))
    };
    if nearest.length() >= radius {
        return Some(vec![to]);
    }
    let unit = |radial: Vec3| Unit3::new(radial / radial.abs().max_element());
    let u = unit(radial_a)?;
    let v = unit(radial_b)?;
    let angle = u.angle_to(&v);
    let x = u.get();
    let y = if let Some(tangent) = normalized_tangent(x, v.get()) {
        tangent.get()
    } else if let Some(axis) = cylinder {
        axis.get().cross(x)
    } else {
        u.any_orthonormal_pair().0.get()
    };
    let intervals = (angle / FRAC_PI_4).ceil().max(1.0) as usize;
    let radial = |fraction: f64| {
        let (sin, cos) = chipwise_trig::sin_cos(angle * fraction);
        x * cos + y * sin
    };
    // Equal-radius adjacent surface points are joined through the intersection
    // of their tangents. Both straight moves stay outside even across a diameter.
    let outer = radial_a.length().max(radial_b.length()).max(radius);
    let extension = outer / chipwise_trig::cos(angle / (2.0 * intervals as f64));
    let mut waypoints = Vec::with_capacity(intervals * 2 + 2);
    waypoints.push(a + x * outer);
    for index in 0..intervals {
        let mid = (index as f64 + 0.5) / intervals as f64;
        waypoints.push(a.lerp(b, mid) + radial(mid) * extension);
        let end = (index + 1) as f64 / intervals as f64;
        let direction = if index + 1 == intervals {
            v.get()
        } else {
            radial(end)
        };
        waypoints.push(a.lerp(b, end) + direction * outer);
    }
    waypoints.push(to);
    waypoints
        .iter()
        .all(|point| point.is_finite())
        .then_some(waypoints)
}

fn normalized_tangent(a: Vec3, b: Vec3) -> Option<Unit3> {
    let tangent = a.cross(b).cross(a);
    let length = tangent.length();
    (length > 1e-14)
        .then(|| Unit3::new(tangent / length))
        .flatten()
}

struct CycleTrace {
    joints: Joints,
    poses: Vec<TcpMove>,
    flags: MoveFlags,
    at: Location,
}

impl CycleTrace {
    fn hole(
        &mut self,
        ctx: &mut Context<'_>,
        cycle: HoleCycle,
        hole: HoleTarget,
        axis: Unit3,
    ) -> Result<(), LoweringError> {
        let direction = axis;
        let axis = axis.get();
        let point = |offset| hole.top + axis * offset;
        let return_tip = point(hole.retract);
        let previous = tip(self.joints);
        let rise = (return_tip - previous).dot(axis);
        let plane_from = previous + axis * rise.max(0.0);
        let plane_to = return_tip + axis * (-rise).max(0.0);
        self.emit(ctx, plane_from, MoveKind::Retract, Feed::Rapid)?;
        self.emit(ctx, plane_to, MoveKind::Link, Feed::Rapid)?;
        self.emit(ctx, hole.top, MoveKind::Rapid, Feed::Rapid)?;

        let peck = cycle.peck.unwrap_or(hole.depth);
        let pecks = (hole.depth / peck).ceil();
        if pecks > MAX_CYCLE_MOVES as f64 {
            return Err(LoweringError::WorkLimit {
                at: self.at.clone(),
            });
        }
        let backoff = cycle.reentry.or(cycle.lift).unwrap_or(0.);
        let steps = (1..pecks as usize)
            .map(|i| i as f64 * peck)
            .take_while(|&depth| depth < hole.depth)
            .map(|depth| (depth, (depth - backoff).max(0.)));
        let stations = DrillStations::new(
            direction,
            ctx.setup.work_from_part,
            steps.clone().map(|(_, resume)| resume),
        );
        // A full peck can traverse all previous stations. Bound the
        // work even when nearly coincident rapid destinations collapse.
        let mut remaining = MAX_CYCLE_MOVES;
        let mut from = 0.;
        let mut stroke = |this: &mut Self, ctx: &mut Context<'_>, to, kind, feed| {
            for depth in stations.to(from, to) {
                if remaining == 0 {
                    return Err(LoweringError::WorkLimit {
                        at: this.at.clone(),
                    });
                }
                remaining -= 1;
                let before = this.poses.len();
                this.emit(ctx, point(-depth), kind, feed)?;
                // The post may expand the cycle. Preserve the declared
                // drill return even when there is no G73/G83 word to decode.
                if this.poses.len() > before
                    && (kind == MoveKind::Rapid || stations.returns_in_bore(kind, depth))
                {
                    this.poses[before].tag = Some(MoveTag {
                        chip_clearance: true,
                        ..Default::default()
                    });
                }
            }
            from = to;
            Ok::<(), LoweringError>(())
        };
        for (depth, resume) in steps {
            stroke(self, ctx, depth, MoveKind::Plunge, cycle.feed)?;
            if cycle.reentry.is_some() {
                stroke(self, ctx, 0., MoveKind::Retract, Feed::Rapid)?;
                stroke(self, ctx, resume, MoveKind::Rapid, Feed::Rapid)?;
            } else {
                stroke(self, ctx, resume, MoveKind::Retract, Feed::Rapid)?;
            }
        }
        let bottom = point(-hole.depth);
        stroke(self, ctx, hole.depth, MoveKind::Plunge, cycle.feed)?;
        if let Some(dwell) = cycle.dwell_s {
            ctx.result.total_time_s += dwell;
            if !ctx.result.total_time_s.is_finite() {
                return Err(LoweringError::Timing {
                    at: self.at.clone(),
                    message: "Cycle time overflow",
                });
            }
        }

        match cycle.kind {
            CycleKind::Bore | CycleKind::BoreDwell | CycleKind::RigidTap => {
                stroke(self, ctx, 0., MoveKind::Retract, cycle.feed)?;
            }
            CycleKind::FineBore => {
                let shift = fine_bore_shift(axis, cycle);
                let spindle = ctx.spindle.take();
                let outcome = self
                    .emit(ctx, bottom + shift, MoveKind::Link, Feed::Rapid)
                    .and_then(|()| self.emit(ctx, hole.top + shift, MoveKind::Retract, Feed::Rapid))
                    .and_then(|()| self.emit(ctx, hole.top, MoveKind::Link, Feed::Rapid));
                ctx.spindle = spindle;
                outcome?;
            }
            CycleKind::BoreStop => {
                let spindle = ctx.spindle.take();
                let outcome = stroke(self, ctx, 0., MoveKind::Retract, Feed::Rapid);
                ctx.spindle = spindle;
                outcome?;
            }
            _ => return stroke(self, ctx, -hole.retract, MoveKind::Retract, Feed::Rapid),
        }
        self.emit(ctx, return_tip, MoveKind::Retract, Feed::Rapid)
    }

    fn emit(
        &mut self,
        ctx: &mut Context<'_>,
        destination: Point3,
        semantic: MoveKind,
        feed: Feed,
    ) -> Result<(), LoweringError> {
        if !destination.is_finite() {
            return Err(LoweringError::Timing {
                at: self.at.clone(),
                message: "Cycle expansion exceeds the representable tip range",
            });
        }
        let next = with_tip(self.joints, destination);
        // Roundoff in constructing a common retract plane can create a
        // spurious sub-picometre rapid. Keep all distinct fed motion.
        if next != self.joints
            && (feed != Feed::Rapid || (tip(self.joints) - destination).abs().max_element() > 1e-12)
        {
            if self.poses.len() == MAX_CYCLE_MOVES {
                return Err(LoweringError::WorkLimit {
                    at: self.at.clone(),
                });
            }
            let movement = ctx.timed(
                Motion {
                    from: self.joints,
                    to: next,
                    semantic,
                    feed,
                    curve: None,
                    tag: None,
                    flags: self.flags,
                },
                &self.at,
            )?;
            self.poses.push(movement);
            self.joints = next;
        }
        Ok(())
    }
}

// This is the canonical part-frame convention. The equivalent helper in
// chipwise-toolpath is currently private.
fn fine_bore_shift(axis: Vec3, cycle: HoleCycle) -> Vec3 {
    let axis = axis.normalize();
    let reference = if axis.x.abs() > 0.99 {
        Vec3::Y
    } else {
        Vec3::X
    };
    let x = (reference - axis * axis.dot(reference)).normalize();
    let (sin, cos) = chipwise_trig::sin_cos(cycle.shift_angle.unwrap_or_default());
    -(x * cos + axis.cross(x) * sin) * cycle.shift.unwrap_or_default()
}
