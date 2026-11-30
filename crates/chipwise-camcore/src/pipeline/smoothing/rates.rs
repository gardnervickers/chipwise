//! Sample rotary and Cartesian motion on a continuous machine inverse
//! branch. The commanded tip feed fixes elapsed time. Each chord contributes
//! two half-step velocities computed from endpoint and midpoint inverse
//! solutions. Consecutive half-step velocities divided by the separation of
//! their time midpoints give the sampled acceleration.
//!
//! Reinterpreting equivalent full turns would hide rotary rate near a pole.
//! Each succeeding inverse is seeded from the last unwrapped joints. A
//! change of branch must go through a sampled common solution.

use chipwise_geom::{Point3, Unit3, Vec3};
use chipwise_kinematics::{JointName, Joints, Kinematics, OrientationBranch, Pose, RotarySolution};

use crate::axis::MachineAdmissible;

use super::{Chords, Limit, OpInput, PlanError, Violation, error, slerp};

const RATE_ROUNDOFF: f64 = 1e-9;

pub(super) struct MachineRates<'a> {
    profile: MachineAdmissible<'a>,
    kinematics: Box<dyn Kinematics>,
    gauge: f64,
    limits: Vec<(JointName, Option<f64>, Option<f64>)>,
}

impl<'a> MachineRates<'a> {
    pub(super) fn new(
        profile: MachineAdmissible<'a>,
        job: &OpInput<'_>,
        location: Option<Point3>,
    ) -> Result<Self, PlanError> {
        let kinematics = profile.model.kinematics(profile.setup).map_err(|failure| {
            error(
                job,
                location,
                format!("Cannot evaluate machine rates: {failure}."),
            )
        })?;
        let gauge = profile
            .setup
            .gauge_lengths
            .get(&job.tool.0)
            .copied()
            .unwrap_or(0.0);
        if !gauge.is_finite() || gauge < 0.0 {
            return Err(error(
                job,
                location,
                "Supply a finite nonnegative tool gauge length.",
            ));
        }
        let limits = profile
            .model
            .linear()
            .iter()
            .map(|joint| (joint.name, joint.max_velocity, joint.max_acceleration))
            .chain(
                profile
                    .model
                    .rotaries()
                    .iter()
                    .map(|joint| (joint.name, joint.max_rate, joint.max_acceleration)),
            )
            .collect();
        Ok(Self {
            profile,
            kinematics,
            gauge,
            limits,
        })
    }

    pub(super) fn axis(&self, joints: Joints) -> Option<Unit3> {
        Unit3::new(Vec3::from_array(self.kinematics.forward(joints).axis))
    }

    fn inverse(&self, tip: Point3, axis: Unit3, near: Joints) -> Option<Vec<RotarySolution>> {
        self.profile
            .model
            .inverse(
                self.profile.setup,
                Pose {
                    tip: tip.to_array(),
                    axis: axis.get().to_array(),
                },
                near,
                self.gauge,
            )
            .ok()
    }

    fn continued(&self, a: &RotarySolution, tip: Point3, axis: Unit3) -> Option<RotarySolution> {
        self.inverse(tip, axis, a.joints)?
            .into_iter()
            .filter(|b| {
                a.branch == b.branch
                    || a.branch == OrientationBranch::Common
                    || b.branch == OrientationBranch::Common
            })
            .filter(|b| {
                self.profile.model.rotaries().iter().all(|joint| {
                    let i = joint.name.index();
                    (b.joints[i] - a.joints[i]).abs() <= 180.0 + RATE_ROUNDOFF
                })
            })
            .min_by(|b, c| {
                let distance = |next: &RotarySolution| {
                    self.profile
                        .model
                        .rotaries()
                        .iter()
                        .map(|joint| {
                            let i = joint.name.index();
                            (next.joints[i] - a.joints[i]).abs()
                        })
                        .sum::<f64>()
                };
                distance(b).total_cmp(&distance(c))
            })
    }

    pub(super) fn trace(&self, path: &Chords, axes: &[Unit3]) -> JointTrace {
        let Some((&tip, &axis)) = path.tips.first().zip(axes.first()) else {
            return JointTrace {
                joints: Vec::new(),
                affected: Vec::new(),
                worst: None,
            };
        };
        let near = self.profile.setup.start_joints.unwrap_or([0.0; 6]);
        let first = self.inverse(tip, axis, near).unwrap_or_default();
        let mut best = JointTrace {
            joints: Vec::new(),
            affected: Vec::new(),
            worst: Some(Violation::new(0, Limit::Inverse)),
        };
        for start in first {
            let trial = self.follow(path, axes, start);
            if trial.worst.is_none() {
                return trial;
            }
            // Prefer a full branch over one that ran out of winding, then
            // choose the branch with the smallest worst normalized violation.
            if trial.joints.len() > best.joints.len()
                || (trial.joints.len() == best.joints.len() && trial.ratio() < best.ratio())
            {
                best = trial;
            }
        }
        best
    }

    fn follow(&self, path: &Chords, axes: &[Unit3], mut previous: RotarySolution) -> JointTrace {
        let mut trace = JointTrace {
            joints: vec![previous.joints],
            affected: vec![false; axes.len()],
            worst: None,
        };
        let mut incoming: Option<(Joints, f64)> = None;
        for (i, pair) in axes.windows(2).enumerate() {
            let at = i + 1;
            let Some(middle) = slerp(pair[0], pair[1], 0.5) else {
                trace.worst = Some(Violation::new(at, Limit::Inverse));
                break;
            };
            let mid_tip = path.tips[i].lerp(path.tips[at], 0.5);
            let seconds = (path.times[at] - path.times[i]) / 2.0;
            let mut failed = false;
            for (tip, axis) in [(mid_tip, middle), (path.tips[at], pair[1])] {
                let Some(next) = self.continued(&previous, tip, axis) else {
                    trace.worst = Some(Violation::new(at, Limit::Inverse));
                    failed = true;
                    break;
                };
                let speed =
                    std::array::from_fn(|j| quotient(next.joints[j] - previous.joints[j], seconds));
                for &(joint, rate, acceleration) in &self.limits {
                    let index = joint.index();
                    if let Some(rate) = rate {
                        trace.record(at, Limit::Rate(joint), speed[index].abs() / rate);
                    }
                    if let Some(acceleration) = acceleration
                        && let Some((before, before_seconds)) = incoming
                    {
                        let span = before_seconds.midpoint(seconds);
                        let change = (speed[index] - before[index]).abs();
                        trace.record(
                            at,
                            Limit::Acceleration(joint),
                            quotient(change, span) / acceleration,
                        );
                    }
                }
                previous = next;
                incoming = Some((speed, seconds));
            }
            if failed {
                break;
            }
            trace.joints.push(previous.joints);
        }
        trace
    }
}

fn quotient(numerator: f64, denominator: f64) -> f64 {
    if numerator == 0.0 {
        0.0
    } else if denominator > 0.0 {
        numerator / denominator
    } else {
        f64::INFINITY
    }
}

pub(super) struct JointTrace {
    pub(super) joints: Vec<Joints>,
    pub(super) worst: Option<Violation>,
    pub(super) affected: Vec<bool>,
}

impl JointTrace {
    fn ratio(&self) -> f64 {
        self.worst.as_ref().map_or(1.0, |failure| failure.ratio)
    }

    fn record(&mut self, at: usize, limit: Limit, ratio: f64) {
        if !ratio.is_finite() || ratio > 1.0 + RATE_ROUNDOFF {
            let start = at.saturating_sub(2);
            let end = (at + 1).min(self.affected.len() - 1);
            self.affected[start..=end].fill(true);
        }
        if !ratio.is_finite() || ratio > self.ratio().max(1.0 + RATE_ROUNDOFF) {
            self.worst = Some(Violation { at, limit, ratio });
        }
    }
}

#[cfg(test)]
mod tests {
    use chipwise_kinematics::{Setup, profiles};

    use super::*;

    fn trace_near_pole(
        machine: &str,
        swivel: [f64; 3],
        seconds: f64,
        start_swivel: f64,
    ) -> JointTrace {
        let model = profiles::named(machine).unwrap();
        let mut joints = [0.0; 6];
        joints[JointName::C.index()] = start_swivel;
        let setup = Setup {
            start_joints: Some(joints),
            ..Setup::default()
        };
        let profile = MachineAdmissible {
            model: &model,
            setup: &setup,
        };
        let kinematics = model.kinematics(&setup).unwrap();
        let limits = model
            .rotaries()
            .iter()
            .map(|joint| (joint.name, joint.max_rate, joint.max_acceleration))
            .collect();
        let rates = MachineRates {
            profile,
            kinematics,
            gauge: 0.0,
            limits,
        };
        let tilt = model
            .rotaries()
            .iter()
            .find(|r| r.name != JointName::C)
            .unwrap()
            .name;
        let axes = swivel.map(|azimuth| {
            let mut joints = [0.0; 6];
            joints[tilt.index()] = 1.0;
            joints[JointName::C.index()] = azimuth;
            rates.axis(joints).unwrap()
        });
        let path = Chords {
            tips: vec![Point3::ZERO, Point3::X, 2.0 * Point3::X],
            distances: vec![0.0, 1.0, 2.0],
            times: vec![0.0, seconds, 2.0 * seconds],
        };
        rates.trace(&path, &axes)
    }

    #[test]
    fn joint_acceleration_is_independent_of_the_speed_limit() {
        for name in ["xyzac-table-table", "xyzbc-head-head"] {
            let fast = trace_near_pole(name, [0.0, 1.0, 0.0], 0.05, 0.0);
            let worst = fast.worst.unwrap();
            assert!(matches!(worst.limit, Limit::Acceleration(JointName::C)));
            assert_eq!(worst.at, 2);
            assert!(
                trace_near_pole(name, [0.0, 1.0, 0.0], 0.2, 0.0)
                    .worst
                    .is_none()
            );
        }
    }

    #[test]
    fn rotary_rate_uses_unwrapped_inverse_deltas_near_the_pole() {
        for name in ["xyzac-table-table", "xyzbc-head-head"] {
            let fast = trace_near_pole(name, [178.0, 181.0, 184.0], 0.01, 0.0);
            assert!(matches!(
                fast.worst.unwrap().limit,
                Limit::Rate(JointName::C)
            ));
            let slow = trace_near_pole(name, [178.0, 181.0, 184.0], 0.1, 0.0);
            assert!(slow.worst.is_none());
            for pair in slow.joints.windows(2) {
                let index = JointName::C.index();
                assert!(((pair[1][index] - pair[0][index]).abs() - 3.0).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn inverse_continues_the_configured_winding_across_midpoints() {
        for name in ["xyzac-table-table", "xyzbc-head-head"] {
            // Both orientation branches start well outside the principal
            // turn. A zero seed cannot continue either branch across the
            // first midpoint, even though the commanded turn is only 3°.
            let trace = trace_near_pole(name, [898.0, 901.0, 904.0], 0.1, 898.0);
            assert!(trace.worst.is_none(), "{name}");
            let c = JointName::C.index();
            assert_eq!(trace.joints.len(), 3);
            for [from, to] in trace.joints.array_windows::<2>() {
                assert!(from[c].abs() >= 720.0 - 2.0, "{from:?}");
                assert!(((to[c] - from[c]).abs() - 3.0).abs() < 1e-9);
            }
        }
    }
}
