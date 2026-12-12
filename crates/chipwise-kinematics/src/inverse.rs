//! Principal inverse branches and physical winding ranges.
#![warn(missing_docs)]

use chipwise_geom::{Unit3, Vec3};
use chipwise_tools::RotarySide;

use crate::profile::zero_spindle;
use crate::{
    Error, JointName, Joints, Kinematics, MachineModel, Pose, RotaryTravel, Setup, rotate,
};

/// Local orientation branch, independent of rotary winding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum OrientationBranch {
    /// Negative inclination derivative in orientation-stage order.
    Negative,
    /// Positive inclination derivative in orientation-stage order.
    Positive,
    /// A single branch or merging branches at a singularity.
    Common,
}

impl OrientationBranch {
    pub(crate) fn connects(self, other: Self) -> bool {
        self == other || self == Self::Common || other == Self::Common
    }
}

/// Feasible full turns for an angle representative.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Winding {
    /// Rotary joint.
    pub joint: JointName,
    /// Representative angle in degrees.
    pub degrees: f64,
    /// Inclusive turn bounds. None means any integer turn is allowed.
    pub turns: Option<(f64, f64)>,
}

impl Winding {
    /// The nearest legal equivalent angle to an unwrapped reference.
    /// An invalid manually constructed range or reference yields NaN.
    pub fn nearest(self, reference: f64) -> f64 {
        let turn = ((reference - self.degrees) / 360.0).round();
        if !turn.is_finite() {
            return f64::NAN;
        }
        self.at(match self.turns {
            None => turn,
            Some((lo, hi)) if lo.is_finite() && hi.is_finite() && lo <= hi => turn.clamp(lo, hi),
            Some(_) => return f64::NAN,
        })
    }

    pub(crate) fn at(self, turn: f64) -> f64 {
        self.degrees + 360.0 * turn
    }
}

/// An inverse branch in one turn, plus descriptions of its feasible windings.
#[derive(Debug, Clone, PartialEq)]
pub struct RotarySolution {
    /// Stable local orientation branch.
    pub branch: OrientationBranch,
    /// Joints representing the pose, including the TCP inverse Cartesian result
    /// for the legal winding nearest the reference.
    pub joints: Joints,
    /// Feasible independent windings, in profile order. Free and coupled
    /// axes are represented by the selected joints instead.
    pub windings: Vec<Winding>,
    /// Joints that can vary independently without changing the direction.
    pub free_joints: Vec<JointName>,
    /// Whether infinitely many rotary configurations realize this direction.
    pub continuous: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Principal {
    pub branch: OrientationBranch,
    pub angles: Joints,
    pub windings: Vec<Winding>,
    pub free: [bool; 6],
    pub continuous: bool,
    pub coupled: bool,
}

pub(crate) fn nearest_equivalent(degrees: f64, reference: f64) -> f64 {
    degrees + 360.0 * ((reference - degrees) / 360.0).round()
}

impl MachineModel {
    /// Part directions of linear joints for nominal translation rate limits.
    /// Row signs are arbitrary, since only absolute velocity matters. With
    /// a held tool axis, all inverse branches must agree up to sign. Without
    /// a held axis, only a frame independent of rotary state is returned.
    /// These rows exclude any travel induced by rotary motion itself.
    pub fn linear_rate_axes(&self, setup: &Setup, held_axis: Option<Unit3>) -> Option<[Vec3; 3]> {
        if !self
            .rotaries()
            .iter()
            .any(|stage| stage.side == RotarySide::Table)
        {
            let frame = crate::WorkFrame::new(setup.work_from_part).ok()?;
            return Some(
                [Vec3::X, Vec3::Y, Vec3::Z]
                    .map(|unit| Vec3::from_array(frame.part_vector(unit.to_array()))),
            );
        }
        let axis = held_axis?;
        let pose = Pose {
            tip: [0.0; 3],
            axis: axis.get().to_array(),
        };
        let near = setup.start_joints.unwrap_or([0.0; 6]);
        let solutions = self.inverse(setup, pose, near, 0.0).ok()?;
        let kinematics = self.kinematics(setup).ok()?;
        let rows_at = |joints| {
            let [x, y, z] = [Vec3::X, Vec3::Y, Vec3::Z].map(|unit| {
                Vec3::from_array(crate::joint_delta(&*kinematics, unit.to_array(), joints))
            });
            [
                Vec3::new(x.x, y.x, z.x),
                Vec3::new(x.y, y.y, z.y),
                Vec3::new(x.z, y.z, z.z),
            ]
        };
        let table = |name| {
            self.rotaries()
                .iter()
                .any(|rotary| rotary.name == name && rotary.side == RotarySide::Table)
        };
        let mut rows = solutions.iter().map(|solution| {
            let free_table = solution.free_joints.iter().any(|&name| table(name));
            let coupled = solution.continuous && solution.free_joints.is_empty();
            (!free_table && !coupled).then(|| rows_at(solution.joints))
        });
        let first = rows.next()??;
        let agree = |a: Vec3, b: Vec3| (a - b).length() <= 1e-9 || (a + b).length() <= 1e-9;
        rows.all(|other| other.is_some_and(|other| (0..3).all(|i| agree(first[i], other[i]))))
            .then_some(first)
    }

    /// Enumerates one inverse branch per distinct solution modulo a turn.
    /// Each result describes all independent full turns within physical travel.
    /// A continuous inverse returns a representative near the supplied joints.
    pub fn inverse(
        &self,
        setup: &Setup,
        pose: Pose,
        near: Joints,
        gauge_length: f64,
    ) -> Result<Vec<RotarySolution>, Error> {
        if !gauge_length.is_finite() || gauge_length < 0.0 || !near.iter().all(|v| v.is_finite()) {
            return Err(Error::InvalidPose);
        }
        let kin = self.kinematics(setup)?;
        let principal = self.principal_kinematics(setup)?;
        let bases = self.principal_solutions(principal.as_ref(), pose)?;
        let mut output = Vec::with_capacity(bases.len());
        for base in bases {
            let mut angles = base.angles;
            for (axis, winding) in self.rotaries().iter().zip(&base.windings) {
                let at = axis.name.index();
                angles[at] = if base.free[at] {
                    match axis.travel {
                        RotaryTravel::Continuous => near[at],
                        RotaryTravel::Limited { min, max } => near[at].clamp(min, max),
                    }
                } else {
                    winding.nearest(near[at])
                };
                angles[at] = fit_angle(axis.travel, angles[at]);
            }
            // Parallel-axis continua couple the two individual angles. The
            // shared solver has the travel-aware representative for this case.
            let joints = if base.coupled {
                kin.inverse_with_gauge(pose, near, gauge_length)?.best
            } else {
                kin.joints_for_tip(pose.tip, angles, gauge_length)
            };
            output.push(RotarySolution {
                branch: base.branch,
                joints,
                windings: base
                    .windings
                    .into_iter()
                    .filter(|winding| !base.free[winding.joint.index()])
                    .collect(),
                free_joints: self
                    .rotaries()
                    .iter()
                    .filter_map(|axis| base.free[axis.name.index()].then_some(axis.name))
                    .collect(),
                continuous: base.continuous,
            });
        }
        if output.is_empty() {
            Err(Error::UnreachablePosition)
        } else if output
            .iter()
            .flat_map(|sol| sol.joints)
            .any(|v| !v.is_finite())
        {
            Err(Error::InvalidPose)
        } else {
            Ok(output)
        }
    }

    pub(crate) fn principal_solutions(
        &self,
        kin: &dyn Kinematics,
        pose: Pose,
    ) -> Result<Vec<Principal>, Error> {
        let solved = kin.inverse(pose, [0.0; 6])?;
        let continuous = solved.continuous;
        let mut result: Vec<Principal> = Vec::new();
        for candidate in solved.candidates() {
            let mut angles = [0.0; 6];
            let mut free = [false; 6];
            let mut windings = Vec::new();
            for axis in self.rotaries() {
                let at = axis.name.index();
                let principal = (candidate[at] + 180.0).rem_euclid(360.0) - 180.0;
                angles[at] = principal;
                if continuous {
                    let mut perturbed = candidate;
                    perturbed[at] += 90.0;
                    let actual = kin.forward(perturbed).axis;
                    free[at] =
                        Vec3::from_array(actual).distance(Vec3::from_array(pose.axis)) <= 1e-10;
                }
                let turns = match axis.travel {
                    RotaryTravel::Continuous => None,
                    RotaryTravel::Limited { min, max } if free[at] => {
                        let turns = winding_range(0.0, min, max);
                        Some(turns)
                    }
                    RotaryTravel::Limited { min, max } => Some(winding_range(principal, min, max)),
                };
                windings.push(Winding {
                    joint: axis.name,
                    degrees: principal,
                    turns,
                });
            }
            let coupled = continuous && !free.iter().any(|&joint| joint);
            if (!coupled
                && windings
                    .iter()
                    .any(|w| !free[w.joint.index()] && w.turns.is_some_and(|(lo, hi)| lo > hi)))
                || result.iter().any(|base| {
                    self.rotaries().iter().all(|r| {
                        let i = r.name.index();
                        (nearest_equivalent(angles[i], base.angles[i]) - base.angles[i]).abs()
                            < 1e-9
                    })
                })
            {
                continue;
            }
            if coupled {
                windings.clear();
            }
            result.push(Principal {
                branch: self.branch(angles),
                angles,
                windings,
                free,
                continuous,
                coupled,
            });
        }
        Ok(result)
    }

    pub(crate) fn swivel_pole(&self, setup: &Setup) -> Option<(JointName, Unit3)> {
        let outer = self.orientation_stages().last()?;
        let pole = crate::profile::part_direction(setup.work_from_part, outer.direction);
        Some((outer.name, pole))
    }

    pub(crate) fn pole_joint(&self, axis: Unit3, setup: &Setup, cone: f64) -> Option<JointName> {
        let (joint, pole) = self.swivel_pole(setup)?;
        (pole.angle_to(&axis).min((-pole).angle_to(&axis)) <= cone).then_some(joint)
    }

    fn branch(&self, angles: Joints) -> OrientationBranch {
        let mut stages = self.orientation_stages();
        let Some((inner, outer)) = stages.next().zip(stages.next()) else {
            return OrientationBranch::Common;
        };
        let a = inner.direction.get();
        let b = outer.direction.get();
        let sign = if inner.side == RotarySide::Table {
            -inner.sign
        } else {
            inner.sign
        };
        let middle = Vec3::from_array(rotate(
            zero_spindle().get().to_array(),
            a.to_array(),
            (sign * angles[inner.name.index()]).to_radians(),
        ));
        let derivative = b.dot(a.cross(middle));
        if derivative < -1e-12 {
            OrientationBranch::Negative
        } else if derivative > 1e-12 {
            OrientationBranch::Positive
        } else {
            OrientationBranch::Common
        }
    }
}

pub(crate) fn winding_range(degrees: f64, min: f64, max: f64) -> (f64, f64) {
    (
        ((min - degrees - 1e-9) / 360.0).ceil(),
        ((max - degrees + 1e-9) / 360.0).floor(),
    )
}

pub(crate) fn fit_angle(travel: RotaryTravel, degrees: f64) -> f64 {
    match travel {
        RotaryTravel::Continuous => degrees,
        RotaryTravel::Limited { min, max } => degrees.clamp(min, max),
    }
}
