//! Rigid machine-link clearance over the controller's interpolated TCP trace.

use std::{
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

use chipwise_contact::{
    ContactBackend, ToolPose,
    clearance::{BodyAssembly, BodyMesh, ClearanceScene, DistanceSource, SceneObstacle},
};
use chipwise_cutter::Assembly;
use chipwise_geom::{Aabb3, Part, Point3, PointIn, Rigid, Unit3, Vec3, glam::DQuat};
use chipwise_tools::RotarySide;

use crate::{BodyMount, Error, Frame, Joints, MachineModel, RotaryProfile, Setup};

type Pose = Rigid<Part, Part>;
const STOCK_NAME: &str = "in-process stock";
const MAX_DEPTH: u8 = 20;
const MAX_QUERIES_PER_PAIR: usize = 4096;

/// Active assembly, part-frame workholding and stock for machine clearance.
pub struct MachineGeometry<'a> {
    /// The current cutter, holder and spindle envelope.
    pub assembly: &'a Assembly,
    /// Obstacles mounted to the workpiece side of the chain.
    pub scene: &'a ClearanceScene<'a>,
    /// Optional incoming material snapshot, in the same part frame.
    pub stock: Option<&'a dyn DistanceSource>,
}

/// Named contact or an interval whose clearance could not be certified.
#[derive(Debug, Clone, PartialEq)]
pub struct MachineCollision {
    /// Name of the first checked body or tool component.
    pub first: String,
    /// Name of the other body, fixture, part or stock.
    pub second: String,
    /// Programmed part-frame tip at the witness.
    pub tip: Point3,
    /// Interpolation fraction within the move.
    pub fraction: f64,
    /// The subdivision limit was reached without establishing clearance.
    pub unresolved: bool,
}

impl std::fmt::Display for MachineCollision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let finding = if self.unresolved {
            "Unresolved machine clearance"
        } else {
            "Machine collision or clearance violation"
        };
        write!(
            f,
            "{finding} between {:?} and {:?}",
            self.first, self.second
        )
    }
}

/// The moving frames installed by one machine profile, prepared once for a program.
pub struct MachineBodyChecker<'a> {
    model: &'a MachineModel,
    mounting: Pose,
    table: Link,
    head: Link,
    bodies: Vec<Body<'a>>,
    pairs: Vec<(usize, usize)>,
    // Nanoseconds, shared by planning threads.
    elapsed: Option<AtomicU64>,
}

#[derive(Clone, Copy, PartialEq)]
struct Link {
    // Each Cartesian joint is assigned to one side. Its positive command
    // advances the head or retreats the table.
    linear: Vec3,
    stages: u8,
}

struct Body<'a> {
    name: &'a str,
    link: Link,
    mesh: BodyMesh<'a>,
    radius: f64,
    margin: f64,
}

impl<'a> MachineBodyChecker<'a> {
    /// Prepare the profile's body meshes and resolve the setup transform.
    pub fn new(model: &'a MachineModel, setup: &Setup) -> Result<Self, Error> {
        Self::with_backend(model, setup, ContactBackend::default())
    }

    /// Prepare profile meshes with the clearance scene's contact backend.
    pub fn with_backend(
        model: &'a MachineModel,
        setup: &Setup,
        backend: ContactBackend,
    ) -> Result<Self, Error> {
        let frame = Frame::new(setup.work_from_part)?;
        let origin = Vec3::from_array(frame.work_point([0.0; 3]))
            + Vec3::from_array(setup.table_from_work.unwrap_or_default());
        let x = Unit3::new(Vec3::from_array(frame.work_vector([1.0, 0.0, 0.0])))
            .ok_or(Error::InvalidPose)?;
        let y = Unit3::new(Vec3::from_array(frame.work_vector([0.0, 1.0, 0.0])))
            .ok_or(Error::InvalidPose)?;
        let mounting = Pose::from_axes(origin, x, y, 1e-8).map_err(|_| Error::InvalidPose)?;
        let table_linear = Vec3::from_array(
            model
                .table_linear()
                .map(|table| if table { -1.0 } else { 0.0 }),
        );
        let table_stages = model
            .rotaries()
            .iter()
            .enumerate()
            .fold(0, |mask, (i, axis)| {
                if axis.side == RotarySide::Table {
                    mask | 1 << i
                } else {
                    mask
                }
            });
        let table = Link {
            linear: table_linear,
            stages: table_stages,
        };
        let head = Link {
            linear: Vec3::ONE + table_linear,
            stages: ((1 << model.rotaries().len()) - 1) & !table_stages,
        };
        let bodies: Vec<_> = model
            .bodies()
            .iter()
            .map(|body| {
                let link = match body.mount {
                    BodyMount::Fixed => Link {
                        linear: Vec3::ZERO,
                        stages: 0,
                    },
                    BodyMount::Linear(joint) => {
                        let i = joint.index();
                        let side = if model.table_linear()[i] { table } else { head };
                        let prefix =
                            Vec3::from_array(std::array::from_fn(
                                |j| if j <= i { 1.0 } else { 0.0 },
                            ));
                        Link {
                            linear: side.linear * prefix,
                            stages: 0,
                        }
                    }
                    BodyMount::Rotary(joint) => {
                        let i = model
                            .rotaries()
                            .iter()
                            .position(|r| r.name == joint)
                            .expect("validated mount");
                        let side = if table.stages & (1 << i) != 0 {
                            table
                        } else {
                            head
                        };
                        Link {
                            stages: side.stages & (!0 << i),
                            ..side
                        }
                    }
                };
                let mesh = BodyMesh::with_backend(&body.mesh, backend);
                Body {
                    name: &body.name,
                    link,
                    radius: bounds_radius(mesh.bounds()),
                    mesh,
                    margin: body.clearance_mm,
                }
            })
            .collect();
        let mut pairs = Vec::new();
        for (i, first) in bodies.iter().enumerate() {
            for (j, second) in bodies.iter().enumerate().skip(i + 1) {
                if first.link != second.link && !model.body_pair_excluded(first.name, second.name) {
                    pairs.push((i, j));
                }
            }
        }
        static TIMINGS: OnceLock<bool> = OnceLock::new();
        let elapsed = (!bodies.is_empty()
            && *TIMINGS.get_or_init(|| std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some()))
        .then(AtomicU64::default);
        Ok(Self {
            model,
            mounting,
            table,
            head,
            bodies,
            pairs,
            elapsed,
        })
    }

    /// Sweep interpolation in the part frame with linearly interpolated physical angles.
    ///
    /// `tip_speed` bounds tip travel per unit fraction, including on arcs and
    /// helices. Set `linear_tip` only when the tip follows the endpoint chord.
    #[allow(clippy::too_many_arguments)]
    pub fn check_motion(
        &self,
        assembly: Option<&BodyAssembly>,
        obstacles: &[SceneObstacle<'_>],
        gauge: f64,
        from: Joints,
        to: Joints,
        tip_at: impl Fn(f64) -> Vec3,
        tip_speed: f64,
        linear_tip: bool,
    ) -> Option<MachineCollision> {
        if self.bodies.is_empty() {
            return None;
        }
        let start = self.elapsed.as_ref().map(|_| Instant::now());
        let tip_at_middle = tip_at(0.5);
        let invalid = || MachineCollision {
            first: self.bodies[0].name.into(),
            second: "motion".into(),
            tip: tip_at_middle,
            fraction: 0.5,
            unresolved: true,
        };
        if !gauge.is_finite() || !tip_speed.is_finite() || tip_speed < 0.0 {
            return Some(invalid());
        }
        let stages = self.model.body_rotaries();
        let angles = |f: f64| {
            std::array::from_fn(|i| {
                stages.get(i).map_or(0.0, |stage| {
                    let joint = stage.name.index();
                    from[joint] % 360.0 + (to[joint] - from[joint]) * f
                })
            })
        };
        let rates: [f64; 2] = std::array::from_fn(|i| {
            stages.get(i).map_or(0.0, |stage| {
                let j = stage.name.index();
                (to[j] - from[j]).to_radians().abs()
            })
        });
        let gauge_tip = -Vec3::Z * gauge;
        let evaluate = |f| {
            let tip = if f == 0.5 { tip_at_middle } else { tip_at(f) };
            let rotaries = stage_poses(stages, angles(f))?;
            let table = rotation(self.table, &rotaries);
            let head = rotation(self.head, &rotaries);
            let world_tip = point(self.mounting.then(table), tip);
            let carriage = world_tip - point(head, gauge_tip);
            carriage.is_finite().then_some(Sample {
                rotaries,
                carriage,
                tip,
                table,
                head,
                world_tip,
            })
        };
        let Some(middle) = evaluate(0.5) else {
            return Some(invalid());
        };
        let work_radius = point(self.mounting, middle.tip).length() + 0.5 * tip_speed;
        let speed = tip_speed
            + rotary_speed(self.table, work_radius, stages, rates)
            + rotary_speed(self.head, gauge.abs(), stages, rates);
        let linear_delta = (linear_tip && rates == [0.0; 2])
            .then(|| vector(self.mounting.then(middle.table), tip_at(1.0) - tip_at(0.0)));
        let trace = Trace {
            middle,
            evaluate: &evaluate,
            stages,
            rates,
            speed,
            linear_delta,
            single_query: false,
        };
        let result = self.check_pairs(assembly, obstacles, gauge, &trace);
        self.record(start);
        result
    }

    /// Certify every tip in a part-frame box at fixed physical angles with
    /// one padded query per pair. `None` proves the whole box clear. A
    /// finding is inconclusive unless it is resolved, which reports contact
    /// at the box centre.
    pub fn check_box(
        &self,
        assembly: Option<&BodyAssembly>,
        obstacles: &[SceneObstacle<'_>],
        gauge: f64,
        joints: Joints,
        center: Point3,
        half_extents: Vec3,
    ) -> Option<MachineCollision> {
        if self.bodies.is_empty() {
            return None;
        }
        let start = self.elapsed.as_ref().map(|_| Instant::now());
        let stages = self.model.body_rotaries();
        let angles = std::array::from_fn(|i| {
            stages
                .get(i)
                .map_or(0.0, |stage| joints[stage.name.index()] % 360.0)
        });
        let sample = stage_poses(stages, angles)
            .filter(|_| gauge.is_finite() && center.is_finite() && half_extents.is_finite())
            .and_then(|rotaries| {
                let table = rotation(self.table, &rotaries);
                let head = rotation(self.head, &rotaries);
                let world_tip = point(self.mounting.then(table), center);
                let carriage = world_tip - point(head, -Vec3::Z * gauge);
                carriage.is_finite().then_some(Sample {
                    rotaries,
                    carriage,
                    tip: center,
                    table,
                    head,
                    world_tip,
                })
            });
        let Some(middle) = sample else {
            return Some(MachineCollision {
                first: self.bodies[0].name.into(),
                second: "motion".into(),
                tip: center,
                fraction: 0.5,
                unresolved: true,
            });
        };
        // With frozen angles each relative pose translates by the carriage
        // offset, which is the rotated tip offset. Bound it on each machine axis.
        let part = self.mounting.then(middle.table);
        let reach = vector(part, Vec3::X).abs() * half_extents.x.abs()
            + vector(part, Vec3::Y).abs() * half_extents.y.abs()
            + vector(part, Vec3::Z).abs() * half_extents.z.abs();
        let evaluate = |_| Some(middle);
        let trace = Trace {
            middle,
            evaluate: &evaluate,
            stages,
            rates: [0.0; 2],
            speed: 0.0,
            // The search pads by half of this full extent at the centre.
            linear_delta: Some(2.0 * reach),
            single_query: true,
        };
        let result = self.check_pairs(assembly, obstacles, gauge, &trace);
        self.record(start);
        result
    }

    fn record(&self, start: Option<Instant>) {
        if let (Some(elapsed), Some(start)) = (&self.elapsed, start) {
            let nanos = u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX);
            elapsed.fetch_add(nanos, Ordering::Relaxed);
        }
    }

    fn check_pairs(
        &self,
        assembly: Option<&BodyAssembly>,
        obstacles: &[SceneObstacle<'_>],
        gauge: f64,
        trace: &Trace<'_>,
    ) -> Option<MachineCollision> {
        for &(i, j) in &self.pairs {
            let [a, b] = [&self.bodies[i], &self.bodies[j]];
            let margin = a.margin + b.margin;
            let travel = trace.travel(a.link, a.radius, b.link, b.radius);
            if let Some(hit) = trace.search(travel, a.name, b.name, |sample, pad, threshold| {
                let relative = sample.pose(a.link).then(sample.pose(b.link).inverse());
                let bounds = a.mesh.placed_bounds(&relative);
                let local_pad = local_padding(pad, sample.pose(b.link));
                if bounds_separated(bounds, b.mesh.bounds(), local_pad, margin + threshold) {
                    return None;
                }
                (!a.mesh.clear_of(
                    b.mesh.source(),
                    &relative,
                    margin + pad.length() + threshold,
                ))
                .then_some(a.name)
            }) {
                return Some(hit);
            }
        }
        for body in &self.bodies {
            if body.link != self.table {
                for obstacle in obstacles {
                    let Some(bounds) = obstacle.source.bounds() else {
                        continue;
                    };
                    let radius = point(self.mounting, bounds.center()).length()
                        + (bounds.max - bounds.min).length() * 0.5;
                    let travel = trace.travel(body.link, body.radius, self.table, radius);
                    let margin =
                        body.margin + obstacle.required_clearance + obstacle.allowance.max(0.0);
                    if let Some(hit) = trace.search(
                        travel,
                        body.name,
                        obstacle.name,
                        |sample, pad, threshold| {
                            let part = self.mounting.then(translated(
                                sample.table,
                                self.table.linear * sample.carriage,
                            ));
                            let relative = sample.pose(body.link).then(part.inverse());
                            if bounds_separated(
                                body.mesh.placed_bounds(&relative),
                                bounds,
                                local_padding(pad, part),
                                margin + threshold,
                            ) {
                                return None;
                            }
                            (!body.mesh.clear_of(
                                obstacle.source,
                                &relative,
                                margin + pad.length() + threshold,
                            ))
                            .then_some(body.name)
                        },
                    ) {
                        return Some(hit);
                    }
                }
            }
            if let Some(assembly) = assembly {
                if body.link == self.head {
                    continue;
                }
                let travel = trace.travel(
                    self.head,
                    gauge.abs() + assembly.radius(),
                    body.link,
                    body.radius,
                );
                if let Some(hit) = trace.search(
                    travel,
                    "tool assembly",
                    body.name,
                    |sample, pad, threshold| {
                        let frame = sample.pose(body.link);
                        let inverse = frame.inverse();
                        let axis = vector(inverse, vector(sample.head, Vec3::Z));
                        let Some(axis) = Unit3::new(axis) else {
                            return Some("tool assembly");
                        };
                        let pose = ToolPose {
                            tip: point(
                                inverse,
                                sample.world_tip + self.table.linear * sample.carriage,
                            ),
                            axis,
                        };
                        if bounds_separated(
                            assembly.bounds(pose),
                            body.mesh.bounds(),
                            local_padding(pad, frame),
                            body.margin + threshold,
                        ) {
                            return None;
                        }
                        assembly.blocker(
                            body.mesh.source(),
                            pose,
                            body.margin + pad.length() + threshold,
                        )
                    },
                ) {
                    return Some(hit);
                }
            }
        }
        None
    }
}

impl Drop for MachineBodyChecker<'_> {
    fn drop(&mut self) {
        if let Some(elapsed) = &self.elapsed {
            eprintln!(
                "chipwise-cam timing: machine_bodies {:.3} ms",
                elapsed.load(Ordering::Relaxed) as f64 / 1.0e6
            );
        }
    }
}

#[derive(Clone, Copy)]
struct Sample {
    rotaries: [Pose; 2],
    carriage: Vec3,
    tip: Point3,
    table: Pose,
    head: Pose,
    world_tip: Point3,
}

impl Sample {
    fn pose(self, link: Link) -> Pose {
        translated(rotation(link, &self.rotaries), link.linear * self.carriage)
    }
}

struct Trace<'a> {
    middle: Sample,
    evaluate: &'a dyn Fn(f64) -> Option<Sample>,
    stages: &'a [RotaryProfile],
    rates: [f64; 2],
    speed: f64,
    linear_delta: Option<Vec3>,
    // Report the first inconclusive padded query instead of subdividing.
    single_query: bool,
}

#[derive(Clone, Copy)]
struct Travel {
    linear: Option<Vec3>,
    rate: f64,
}

impl Trace<'_> {
    fn travel(&self, a: Link, a_radius: f64, b: Link, b_radius: f64) -> Travel {
        let difference = a.linear - b.linear;
        let linear = self.linear_delta.map(|delta| (difference * delta).abs());
        let rate = if linear.is_some() {
            0.0
        } else {
            // Common Cartesian translations cancel. Each remaining rotary
            // contribution bounds point speed about its current pivot.
            difference.abs().max_element() * self.speed
                + rotary_speed(a, a_radius, self.stages, self.rates)
                + rotary_speed(b, b_radius, self.stages, self.rates)
        };
        Travel { linear, rate }
    }

    fn search<'name>(
        &self,
        travel: Travel,
        first: &'name str,
        second: &str,
        query: impl Fn(Sample, Vec3, f64) -> Option<&'name str>,
    ) -> Option<MachineCollision> {
        let mut remaining = MAX_QUERIES_PER_PAIR;
        let mut intervals = [(0.0_f64, 1.0_f64, 0_u8); MAX_DEPTH as usize + 1];
        let mut len = 1;
        while len > 0 {
            len -= 1;
            let (lo, hi, depth) = intervals[len];
            let fraction = lo.midpoint(hi);
            let sample = if depth == 0 {
                Some(self.middle)
            } else {
                (self.evaluate)(fraction)
            };
            let Some(sample) = sample else {
                return Some(MachineCollision {
                    first: first.into(),
                    second: second.into(),
                    tip: self.middle.tip,
                    fraction,
                    unresolved: true,
                });
            };
            let half = (hi - lo) * 0.5;
            let pad = travel.linear.unwrap_or(Vec3::ZERO) * half;
            let distance = travel.rate * half;
            if distance.is_finite() && pad.is_finite() && query(sample, pad, distance).is_none() {
                continue;
            }
            let actual = query(sample, Vec3::ZERO, 0.0);
            if actual.is_some()
                || self.single_query
                || depth == MAX_DEPTH
                || remaining == 0
                || !distance.is_finite()
                || !pad.is_finite()
            {
                return Some(MachineCollision {
                    first: actual.unwrap_or(first).into(),
                    second: second.into(),
                    tip: sample.tip,
                    fraction,
                    unresolved: actual.is_none(),
                });
            }
            remaining -= 1;
            intervals[len] = (fraction, hi, depth + 1);
            intervals[len + 1] = (lo, fraction, depth + 1);
            len += 2;
        }
        None
    }
}

fn stage_poses(stages: &[RotaryProfile], angles: [f64; 2]) -> Option<[Pose; 2]> {
    let mut poses = [Pose::identity(); 2];
    for (i, stage) in stages.iter().enumerate() {
        let pivot = Vec3::from_array(stage.pivot);
        let radians = (angles[i] % 360.0 * stage.sign).to_radians();
        if !radians.is_finite() {
            return None;
        }
        let rotation = DQuat::from_axis_angle(stage.direction.get().normalize(), radians);
        poses[i] = Pose::from_rotation_translation(rotation, pivot - rotation * pivot).ok()?;
    }
    Some(poses)
}

fn rotation(link: Link, poses: &[Pose; 2]) -> Pose {
    match link.stages {
        0 => Pose::identity(),
        1 => poses[0],
        2 => poses[1],
        _ => poses[0].then(poses[1]),
    }
}

fn rotary_speed(link: Link, mut radius: f64, stages: &[RotaryProfile], rates: [f64; 2]) -> f64 {
    if rates == [0.0; 2] {
        return 0.0;
    }
    let mut speed = 0.0;
    for (i, stage) in stages.iter().enumerate() {
        if link.stages & (1 << i) != 0 {
            let pivot = Vec3::from_array(stage.pivot).length();
            if rates[i] > 0.0 {
                speed += rates[i] * (radius + pivot);
            }
            radius += 2.0 * pivot;
        }
    }
    speed
}

fn point(pose: Pose, point: Point3) -> Point3 {
    pose.apply_point(PointIn::new(point)).into_inner()
}

fn vector(pose: Pose, vector: Vec3) -> Vec3 {
    pose.apply_vec(chipwise_geom::VecIn::new(vector))
        .into_inner()
}

fn translated(pose: Pose, offset: Vec3) -> Pose {
    pose.then(Pose::from_rotation_translation(DQuat::IDENTITY, offset).expect("finite carriage"))
}

fn bounds_radius(bounds: Aabb3) -> f64 {
    bounds.min.abs().max(bounds.max.abs()).length()
}

fn local_padding(pad: Vec3, frame: Pose) -> Vec3 {
    if pad == Vec3::ZERO {
        return pad;
    }
    let inverse = frame.inverse();
    vector(inverse, Vec3::X).abs() * pad.x
        + vector(inverse, Vec3::Y).abs() * pad.y
        + vector(inverse, Vec3::Z).abs() * pad.z
}

fn bounds_separated(a: Aabb3, b: Aabb3, padding: Vec3, margin: f64) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let roundoff = 128.0
        * f64::EPSILON
        * (1.0
            + a.min
                .abs()
                .max(a.max.abs())
                .max(b.min.abs())
                .max(b.max.abs())
                .max_element());
    let offset = padding + Vec3::splat(margin + roundoff);
    let expanded = Aabb3 {
        min: a.min - offset,
        max: a.max + offset,
    };
    !expanded.is_empty() && !expanded.intersects(&b)
}

pub(crate) fn stock_obstacle(source: &dyn DistanceSource) -> SceneObstacle<'_> {
    SceneObstacle {
        name: STOCK_NAME,
        kind: chipwise_contact::clearance::ObstacleKind::Stock,
        required_clearance: 0.0,
        allowance: 0.0,
        source,
    }
}
