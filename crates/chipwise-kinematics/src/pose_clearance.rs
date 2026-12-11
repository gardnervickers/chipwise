//! Machine travel and body clearance at part-frame tool poses, for planning.
//!
//! Lowering remains the authority for emitted motion. It sweeps the actual
//! joint interpolation and selects the final inverse branch. This oracle
//! predicts that decision early enough for a planner to tilt, lift, trim or
//! reroute. A missed hit here is still refused by lowering. A hit that
//! lowering would not report costs availability only.
//!
//! With frozen rotary angles every relative body pose is a translation by the
//! tip position, so one padded query certifies a whole box of tips. Certified
//! boxes are aligned to a fixed grid and each verdict depends only on its
//! cell, so results do not depend on query or thread order.

use std::{
    cell::Cell,
    collections::HashMap,
    sync::{
        RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

use chipwise_contact::{
    ContactBackend,
    clearance::{BodyAssembly, ClearanceScene, DistanceSource, SceneObstacle},
};
use chipwise_cutter::Assembly;
use chipwise_geom::{Point3, Unit3, Vec3};

use crate::{
    Error, JointName, Joints, Kinematics, MachineBodyChecker, MachineCollision, MachineModel, Pose,
    Setup, machine_clearance::stock_obstacle, profile::zero_spindle,
};

// Cell sizes in mm, coarsest first. Each level is tried before an exact query.
const CELLS: [f64; 4] = [64.0, 16.0, 4.0, 1.0];
// Operations with a varying axis would otherwise add a cell per sample.
const MAX_CELLS: usize = 1 << 16;
// Interior stations for travel on a chord with rotary motion.
const TRAVEL_STATIONS: u32 = 8;
// Joint motion in mm per mm of retract below which a joint does not move.
const RATE_EPS: f64 = 1e-9;

/// Why a pose or chord is unavailable on the machine.
#[derive(Debug, Clone, PartialEq)]
pub enum MachineHit {
    /// A machine body, the tool assembly, a fixture, the part or stock
    /// touch or cannot be certified clear.
    Collision(MachineCollision),
    /// A linear joint would leave its travel.
    Travel {
        /// The joint that leaves travel.
        joint: JointName,
        /// Its machine coordinate in mm.
        position: f64,
        /// Programmed part-frame tip.
        tip: Point3,
    },
}

impl MachineHit {
    /// Programmed part-frame tip at the finding.
    pub fn tip(&self) -> Point3 {
        match self {
            Self::Collision(collision) => collision.tip,
            Self::Travel { tip, .. } => *tip,
        }
    }
}

impl std::fmt::Display for MachineHit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Collision(collision) => collision.fmt(f),
            Self::Travel {
                joint, position, ..
            } => write!(
                f,
                "{} would reach {position:.3} mm, outside its travel",
                joint.as_str()
            ),
        }
    }
}

type CellKey = ([u64; 3], u8, [i64; 3]);

static INSTANCES: AtomicU64 = AtomicU64::new(0);

thread_local! {
    // Consecutive samples usually share an axis and a certified cell. Each
    // entry is tagged with its oracle, so a stale entry never answers.
    static LAST_JOINTS: Cell<Option<(u64, [u64; 3], [u64; 6])>> = const { Cell::new(None) };
    static LAST_CLEAR: Cell<Option<(u64, CellKey)>> = const { Cell::new(None) };
}

/// Travel and machine-body clearance for one tool in one setup.
pub struct MachinePoseClearance<'a> {
    checker: MachineBodyChecker<'a>,
    kin: Box<dyn Kinematics>,
    model: &'a MachineModel,
    assembly: BodyAssembly,
    obstacles: Vec<SceneObstacle<'a>>,
    gauge: f64,
    // Machine minus work coordinates including the gauge length, when known.
    carriage_offset: Option<Vec3>,
    near: Joints,
    cells: RwLock<HashMap<CellKey, bool>>,
    id: u64,
}

impl<'a> MachinePoseClearance<'a> {
    /// Prepare the profile's bodies against the planner's part-frame scene.
    ///
    /// `near` selects the inverse branch, as lowering does from the preceding
    /// machine position. Returns `None` when the profile and setup leave
    /// nothing to check: no bodies and no known linear travel.
    pub fn new(
        model: &'a MachineModel,
        setup: &Setup,
        tool: &str,
        assembly: &Assembly,
        scene: &'a ClearanceScene<'a>,
        stock: Option<&'a dyn DistanceSource>,
        near: Joints,
    ) -> Result<Option<Self>, Error> {
        let gauge = setup.gauge_lengths.get(tool).copied();
        let limited = model
            .linear()
            .iter()
            .any(|joint| joint.min.is_some() || joint.max.is_some());
        let carriage_offset = setup
            .work_offset
            .zip(gauge)
            .filter(|_| limited)
            .map(|(offset, gauge)| Vec3::from_array(offset) + zero_spindle().get() * gauge);
        if model.bodies().is_empty() && carriage_offset.is_none() {
            return Ok(None);
        }
        let backend: ContactBackend = scene.backend();
        Ok(Some(Self {
            checker: MachineBodyChecker::with_backend(model, setup, backend)?,
            kin: model.kinematics(setup)?,
            model,
            assembly: BodyAssembly::with_backend(assembly, backend)
                .map_err(|_| Error::InvalidPose)?,
            obstacles: scene.obstacles().chain(stock.map(stock_obstacle)).collect(),
            gauge: gauge.unwrap_or(0.0),
            carriage_offset,
            near,
            cells: RwLock::default(),
            id: INSTANCES.fetch_add(1, Ordering::Relaxed),
        }))
    }

    /// The first finding at a pose, or `None` when travel and every body
    /// pair are certified. An orientation the machine cannot reach has no
    /// finding here. Admissible-axis projection owns that decision.
    pub fn pose_hit(&self, tip: Point3, axis: Unit3) -> Option<MachineHit> {
        let joints = self.joints(tip, axis, self.near)?;
        self.travel_hit(tip, joints)
            .or_else(|| self.body_hit(tip, joints))
    }

    /// The first finding on the chord between two poses. The tip moves on
    /// the line and physical angles interpolate linearly.
    pub fn motion_hit(&self, from: (Point3, Unit3), to: (Point3, Unit3)) -> Option<MachineHit> {
        self.path_hit_from(from, [from, to])
    }

    /// The first finding on the chords through `poses`, in order, on the
    /// rotary branch the machine continues on from `near`, the pose the
    /// motion starts from in the program. Each pose takes the inverse
    /// solution nearest the joints before it, as lowering keeps the joints
    /// continuous. With `near` at the first pose the first chord is judged
    /// as [`Self::motion_hit`] judges it. A pose the machine cannot reach
    /// has no finding.
    pub fn path_hit_from(
        &self,
        near: (Point3, Unit3),
        poses: impl IntoIterator<Item = (Point3, Unit3)>,
    ) -> Option<MachineHit> {
        let mut poses = poses.into_iter();
        let mut from = poses.next()?;
        let reference = if from == near {
            self.near
        } else {
            // An unreachable seed leaves the setup's branch reference.
            self.joints(near.0, near.1, self.near).unwrap_or(self.near)
        };
        let mut joints = self.joints(from.0, from.1, reference)?;
        for to in poses {
            let end = self.joints(to.0, to.1, joints)?;
            if let Some(hit) = self.chord_hit(from, to, joints, end) {
                return Some(hit);
            }
            (from, joints) = (to, end);
        }
        None
    }

    /// How far along `axis` a straight retract from `tip` can go before a
    /// linear joint reaches the end of its travel: the machine's own safe
    /// height, such as home Z, for this pose. `None` when travel is not
    /// known for the setup, when no limited joint moves along the retract,
    /// when the pose is already outside travel, or when a machine body is
    /// met on the way up. The angles are those of the setup's branch.
    pub fn safe_height(&self, tip: Point3, axis: Unit3) -> Option<f64> {
        let offset = self.carriage_offset?;
        let joints = self.joints(tip, axis, self.near)?;
        let carriage = |tip: Point3| {
            let solved = self.kin.joints_for_tip(tip.to_array(), joints, self.gauge);
            Vec3::new(solved[0], solved[1], solved[2]) + offset
        };
        // At fixed angles the carriage is affine in the tip.
        let base = carriage(tip);
        let rate = carriage(tip + axis.get()) - base;
        let mut height = f64::INFINITY;
        for joint in self.model.linear() {
            let index = joint.name.index();
            let (position, rate) = (base[index], rate[index]);
            if !joint.contains(position) {
                return None;
            }
            let limit = if rate > RATE_EPS {
                joint.max
            } else if rate < -RATE_EPS {
                joint.min
            } else {
                None
            };
            if let Some(limit) = limit {
                height = height.min(((limit - position) / rate).max(0.0));
            }
        }
        if !height.is_finite() || height <= 0.0 {
            return None;
        }
        let top = tip + axis.get() * height;
        if self
            .checker
            .check_motion(
                Some(&self.assembly),
                &self.obstacles,
                self.gauge,
                joints,
                joints,
                |fraction| tip.lerp(top, fraction),
                height,
                true,
            )
            .is_some()
        {
            return None;
        }
        Some(height)
    }

    fn chord_hit(
        &self,
        from: (Point3, Unit3),
        to: (Point3, Unit3),
        start: Joints,
        end: Joints,
    ) -> Option<MachineHit> {
        let turning = start[3..] != end[3..];
        let at = |fraction: f64| -> (Point3, Joints) {
            let joints = std::array::from_fn(|i| start[i] + (end[i] - start[i]) * fraction);
            (from.0.lerp(to.0, fraction), joints)
        };
        // The carriage is affine in the tip at fixed angles, so the ends
        // bound a translation. Sample a turning chord.
        let stations = if turning { TRAVEL_STATIONS } else { 1 };
        for station in 0..=stations {
            let (tip, joints) = at(f64::from(station) / f64::from(stations));
            if let Some(hit) = self.travel_hit(tip, joints) {
                return Some(hit);
            }
        }
        if !turning
            && (self.model.bodies().is_empty()
                || CELLS.iter().enumerate().any(|(level, &size)| {
                    let cell = cell_of(from.0, size);
                    cell == cell_of(to.0, size) && self.cell_clear(start, level, cell) == Some(true)
                }))
        {
            return None;
        }
        self.checker
            .check_motion(
                Some(&self.assembly),
                &self.obstacles,
                self.gauge,
                start,
                end,
                |fraction| at(fraction).0,
                from.0.distance(to.0),
                true,
            )
            .map(MachineHit::Collision)
    }

    fn joints(&self, tip: Point3, axis: Unit3, near: Joints) -> Option<Joints> {
        // The physical angles depend on the axis and the branch reference.
        let seeded = near == self.near;
        let direction = axis.get().to_array().map(f64::to_bits);
        if seeded {
            if let Some((_, _, joints)) = LAST_JOINTS
                .get()
                .filter(|&(id, cached, _)| id == self.id && cached == direction)
            {
                return Some(joints.map(f64::from_bits));
            }
        }
        let pose = Pose {
            tip: tip.to_array(),
            axis: axis.get().to_array(),
        };
        let solved = self.kin.inverse_with_gauge(pose, near, self.gauge).ok()?;
        let mut joints = solved.best;
        // Only the physical angles are used. The tip is supplied separately.
        joints[..3].fill(0.0);
        if seeded {
            LAST_JOINTS.set(Some((self.id, direction, joints.map(f64::to_bits))));
        }
        Some(joints)
    }

    fn travel_hit(&self, tip: Point3, joints: Joints) -> Option<MachineHit> {
        let offset = self.carriage_offset?;
        let solved = self.kin.joints_for_tip(tip.to_array(), joints, self.gauge);
        let carriage = Vec3::new(solved[0], solved[1], solved[2]) + offset;
        self.model.linear().iter().find_map(|joint| {
            let position = carriage[joint.name.index()];
            (!joint.contains(position)).then_some(MachineHit::Travel {
                joint: joint.name,
                position,
                tip,
            })
        })
    }

    fn body_hit(&self, tip: Point3, joints: Joints) -> Option<MachineHit> {
        if self.model.bodies().is_empty() {
            return None;
        }
        for (level, &size) in CELLS.iter().enumerate() {
            let cell = cell_of(tip, size);
            let clear = self.cell_clear(joints, level, cell).unwrap_or_else(|| {
                let half = Vec3::splat(0.5 * size);
                let center =
                    Vec3::new(cell[0] as f64, cell[1] as f64, cell[2] as f64) * size + half;
                let clear = self
                    .checker
                    .check_box(
                        Some(&self.assembly),
                        &self.obstacles,
                        self.gauge,
                        joints,
                        center,
                        half,
                    )
                    .is_none();
                let mut cells = self.cells.write().unwrap_or_else(|e| e.into_inner());
                if cells.len() < MAX_CELLS {
                    cells.insert(key(joints, level, cell), clear);
                }
                clear
            });
            if clear {
                return None;
            }
        }
        self.checker
            .check_motion(
                Some(&self.assembly),
                &self.obstacles,
                self.gauge,
                joints,
                joints,
                |_| tip,
                0.0,
                true,
            )
            .map(MachineHit::Collision)
    }

    fn cell_clear(&self, joints: Joints, level: usize, cell: [i64; 3]) -> Option<bool> {
        let key = key(joints, level, cell);
        if LAST_CLEAR.get() == Some((self.id, key)) {
            return Some(true);
        }
        let clear = self
            .cells
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .copied();
        if clear == Some(true) {
            LAST_CLEAR.set(Some((self.id, key)));
        }
        clear
    }
}

fn key(joints: Joints, level: usize, cell: [i64; 3]) -> CellKey {
    (
        // Negative zero and zero are the same physical angle.
        [joints[3], joints[4], joints[5]].map(|angle| (angle + 0.0).to_bits()),
        level as u8,
        cell,
    )
}

fn cell_of(tip: Point3, size: f64) -> [i64; 3] {
    (tip / size).floor().to_array().map(|index| index as i64)
}
