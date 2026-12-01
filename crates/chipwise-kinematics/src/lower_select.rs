//! Select a connected path through inverse branches and physical windings.
#![warn(missing_docs)]

use std::cmp::Ordering;

use chipwise_geom::{Unit3, Vec3};
use chipwise_toolpath::{MoveKind, Pose};

use crate::{
    JointName, Joints, Kinematics, OrientationBranch, RotaryTravel,
    inverse::{Principal, fit_angle, nearest_equivalent},
};

use super::{Context, Location, LowerStage, LoweringError};

const MAX_STATES: usize = 4096;
const ANGULAR_EPS: f64 = 1e-9;

#[derive(Clone, Copy)]
pub(super) enum Arrival {
    Entry,
    Fixed,
    Simultaneous(MoveKind),
    Reposition,
}

pub(super) struct Node {
    pub pose: Pose,
    pub at: Location,
    pub arrival: Arrival,
}

#[derive(Clone, Debug)]
pub(super) struct State {
    pub pose: Pose,
    pub joints: Joints,
    pub branch: OrientationBranch,
    pub singular: bool,
}

impl State {
    pub(super) fn initial(joints: Joints, kin: &dyn Kinematics) -> Self {
        let actual = kin.forward(joints);
        Self {
            pose: Pose {
                tip: Vec3::new(joints[0], joints[1], joints[2]),
                axis: Unit3::new(Vec3::from_array(actual.axis)).unwrap_or(Unit3::Z),
            },
            joints,
            branch: OrientationBranch::Common,
            singular: false,
        }
    }

    pub(super) fn matches(&self, other: &Self) -> bool {
        self.pose.tip.distance(other.pose.tip) <= 1e-6
            && self.joints[3..]
                .iter()
                .zip(&other.joints[3..])
                .all(|(x, y)| (x - y).abs() <= ANGULAR_EPS)
    }
}

pub(super) struct Visit {
    pub node: usize,
    pub state: State,
    pub rewind: Option<State>,
}

struct Label {
    state: State,
    rewind: Option<State>,
    previous: usize,
    cost: Cost,
}

#[derive(Clone, Copy, Default)]
struct Cost {
    rewinds: usize,
    seconds: f64,
}

impl Cost {
    fn compare(self, other: Self) -> Ordering {
        self.rewinds
            .cmp(&other.rewinds)
            .then_with(|| self.seconds.total_cmp(&other.seconds))
    }
}

impl Context<'_> {
    fn bases(&self, node: &Node) -> Result<Vec<Principal>, LoweringError> {
        let at = || LoweringError::UnreachableOrientation {
            at: node.at.clone(),
        };
        if !self.admissible.contains(node.pose.axis, 1e-9) {
            return Err(at());
        }
        let bases = self
            .machine
            .principal_solutions(self.principal, inverse_pose(node.pose))
            .map_err(|_| at())?;
        if bases.is_empty() {
            Err(at())
        } else {
            Ok(bases)
        }
    }

    fn axis_cost(&self, from: Joints, to: Joints) -> f64 {
        self.machine
            .rotaries()
            .iter()
            .map(|axis| {
                let i = axis.name.index();
                (to[i] - from[i]).abs() / axis.max_rate.unwrap_or(1.0)
            })
            .sum()
    }

    fn has_short_step(&self, from: Joints, to: Joints) -> bool {
        self.machine.rotaries().iter().all(|axis| {
            let i = axis.name.index();
            (to[i] - from[i]).abs() <= 180.0 + ANGULAR_EPS
        })
    }

    fn crosses_pole(&self, from: &State, to: &State) -> bool {
        let Some((joint, pole)) = self.machine.swivel_pole(self.setup) else {
            return false;
        };
        let i = joint.index();
        if (from.joints[i] - to.joints[i]).abs() > 1e-6 {
            return false;
        }
        let total = from.pose.axis.angle_to(&to.pose.axis);
        [pole, -pole].into_iter().any(|pole| {
            let via = from.pose.axis.angle_to(&pole) + pole.angle_to(&to.pose.axis);
            (via - total).abs() <= 1e-10
        })
    }

    fn retain_label(&self, labels: &mut Vec<Label>, label: Label) {
        let equivalent = |other: &Label| {
            other.state.branch == label.state.branch
                && self.machine.rotaries().iter().all(|axis| {
                    let i = axis.name.index();
                    let a = other.state.joints[i];
                    let b = label.state.joints[i];
                    let delta = if axis.travel == RotaryTravel::Continuous {
                        nearest_equivalent(a, b) - b
                    } else {
                        a - b
                    };
                    delta.abs() < ANGULAR_EPS
                })
        };
        if let Some(old) = labels.iter_mut().find(|other| equivalent(other)) {
            if label.cost.compare(old.cost).is_lt() {
                *old = label;
            }
        } else {
            labels.push(label);
        }
    }

    fn candidates(
        &self,
        node: &Node,
        bases: &[Principal],
        reference: Joints,
        hold: Option<JointName>,
    ) -> Result<Vec<State>, LoweringError> {
        let mut result = Vec::new();
        for base in bases {
            let mut states = vec![base.angles];
            for (axis, winding) in self.machine.rotaries().iter().zip(&base.windings) {
                let index = axis.name.index();
                let angles = if hold == Some(axis.name) || base.free[index] {
                    vec![fit_angle(axis.travel, reference[index])]
                } else if let Some((first, last)) = winding.turns {
                    let count = (last - first + 1.0) as usize;
                    if count > MAX_STATES / states.len().max(1) {
                        return Err(LoweringError::WorkLimit {
                            at: node.at.clone(),
                        });
                    }
                    (0..count)
                        .map(|turn| fit_angle(axis.travel, winding.at(first + turn as f64)))
                        .collect()
                } else {
                    vec![winding.nearest(reference[index])]
                };
                states = states
                    .into_iter()
                    .flat_map(|state| {
                        angles.iter().map(move |angle| {
                            let mut joints = state;
                            joints[index] = *angle;
                            joints
                        })
                    })
                    .collect();
            }
            if base.coupled {
                states = self
                    .kin
                    .inverse(inverse_pose(node.pose), reference)
                    .ok()
                    .map(|solution| solution.best)
                    .into_iter()
                    .collect();
            }
            for mut joints in states {
                joints[..3].copy_from_slice(&node.pose.tip.to_array());
                let state = State {
                    pose: node.pose,
                    joints,
                    branch: base.branch,
                    singular: hold.is_some(),
                };
                if self.valid_axis(&state) {
                    result.push(state);
                }
            }
        }
        Ok(result)
    }

    fn valid_axis(&self, state: &State) -> bool {
        self.orientation(state.joints).is_some_and(|actual| {
            actual.angle_to(&state.pose.axis)
                <= if state.singular {
                    self.angular_share().max(1e-12)
                } else {
                    ANGULAR_EPS
                }
        })
    }

    pub(super) fn intermediate(
        &self,
        start: &State,
        end: &State,
        pose: Pose,
        hold: Option<JointName>,
        at: &Location,
    ) -> Result<State, LoweringError> {
        let node = Node {
            pose,
            at: Location {
                tip: pose.tip,
                ..at.clone()
            },
            arrival: Arrival::Entry,
        };
        let bases = self.bases(&node)?;
        let near = std::array::from_fn(|i| 0.5 * start.joints[i] + 0.5 * end.joints[i]);
        let mut reference = near;
        if let Some(axis) = hold {
            reference[axis.index()] = start.joints[axis.index()];
        }
        self.candidates(&node, &bases, reference, hold)?
            .into_iter()
            .filter(|state| {
                (state.branch.connects(start.branch) || self.crosses_pole(start, state))
                    && (state.branch.connects(end.branch) || self.crosses_pole(state, end))
                    && self.has_short_step(start.joints, state.joints)
                    && self.has_short_step(state.joints, end.joints)
            })
            .min_by(|a, b| {
                self.axis_cost(near, a.joints)
                    .total_cmp(&self.axis_cost(near, b.joints))
            })
            .ok_or_else(|| {
                if hold.is_some() {
                    LoweringError::Singular { at: node.at }
                } else {
                    LoweringError::OrientationTolerance { at: node.at }
                }
            })
    }
}

pub(super) fn inverse_pose(pose: Pose) -> crate::Pose {
    crate::Pose {
        tip: pose.tip.to_array(),
        axis: pose.axis.get().to_array(),
    }
}

pub(super) fn pinned(
    ctx: &Context<'_>,
    nodes: &[Node],
    initial: Option<&State>,
    index: Joints,
) -> Result<Vec<Visit>, LoweringError> {
    let Some(first) = nodes.first() else {
        return Ok(Vec::new());
    };
    if !ctx
        .machine
        .rotaries()
        .iter()
        .all(|rotary| rotary.travel.contains(index[rotary.name.index()]))
    {
        return Err(LoweringError::UnreachableOrientation {
            at: first.at.clone(),
        });
    }
    let leading_reposition = nodes.get(1).is_some_and(|node| {
        matches!(node.arrival, Arrival::Reposition)
            && initial.is_some_and(|state| {
                state.pose.tip.distance(first.pose.tip) <= 1e-6
                    && state.pose.axis.angle_to(&first.pose.axis) <= ANGULAR_EPS
            })
    });
    if ctx.op > 0
        && !leading_reposition
        && initial.is_some_and(|state| {
            ctx.machine.rotaries().iter().any(|rotary| {
                let slot = rotary.name.index();
                (state.joints[slot] - index[slot]).abs() > ANGULAR_EPS
            })
        })
    {
        return Err(LoweringError::MissingIndexReposition {
            at: first.at.clone(),
        });
    }
    nodes
        .iter()
        .enumerate()
        .map(|(offset, node)| {
            let mut joints = if offset == 0 && leading_reposition {
                initial.map_or(index, |state| state.joints)
            } else {
                index
            };
            joints[..3].copy_from_slice(&node.pose.tip.to_array());
            let state = State {
                pose: node.pose,
                joints,
                branch: OrientationBranch::Common,
                singular: false,
            };
            if !ctx.valid_axis(&state) {
                return Err(LoweringError::UnreachableOrientation {
                    at: node.at.clone(),
                });
            }
            Ok(Visit {
                node: offset,
                state,
                rewind: None,
            })
        })
        .collect()
}

pub(super) fn select(
    ctx: &Context<'_>,
    nodes: &[Node],
    initial: Option<&State>,
    allow_rewind: bool,
) -> Result<Vec<Visit>, LoweringError> {
    let Some(first) = nodes.first() else {
        return Ok(Vec::new());
    };
    let reference = initial.map_or([0.0; 6], |state| state.joints);
    let bases = ctx.bases(first)?;
    let initial_is_entry = initial.is_some_and(|state| {
        state.pose.tip.distance(first.pose.tip) <= 1e-6
            && state.pose.axis.angle_to(&first.pose.axis) <= ANGULAR_EPS
    });
    let hold = if initial_is_entry {
        ctx.machine
            .pole_joint(first.pose.axis, ctx.setup, ctx.options.pole_cone_rad)
    } else {
        None
    };
    let mut layers = vec![
        ctx.candidates(first, &bases, reference, hold)?
            .into_iter()
            .filter(|state| !initial_is_entry || initial.is_some_and(|start| start.matches(state)))
            .map(|state| Label {
                cost: Cost {
                    seconds: ctx.axis_cost(reference, state.joints),
                    ..Cost::default()
                },
                state,
                previous: 0,
                rewind: None,
            })
            .collect::<Vec<_>>(),
    ];
    if layers[0].is_empty() {
        return Err(LoweringError::Singular {
            at: first.at.clone(),
        });
    }
    let mut previous_bases = bases;
    for (index, pair) in nodes.windows(2).enumerate() {
        if index > 0 && index % 256 == 0 {
            ctx.control.report(
                ctx.op,
                LowerStage::Select,
                index as f64 / nodes.len() as f64,
            )?;
        }
        let from = &pair[0];
        let to = &pair[1];
        let earlier = &layers[index];
        let mut labels = Vec::new();
        let mut found_target = false;
        let target_pole =
            ctx.machine
                .pole_joint(to.pose.axis, ctx.setup, ctx.options.pole_cone_rad);
        let hold = target_pole.filter(|_| !matches!(to.arrival, Arrival::Reposition));
        let bases = if matches!(to.arrival, Arrival::Fixed) {
            Vec::new()
        } else {
            ctx.bases(to)?
        };
        for (previous, path) in earlier.iter().enumerate() {
            let start = &path.state;
            let candidates = if matches!(to.arrival, Arrival::Fixed) {
                let mut state = start.clone();
                state.pose = to.pose;
                state.joints[..3].copy_from_slice(&to.pose.tip.to_array());
                vec![state]
            } else {
                ctx.candidates(to, &bases, start.joints, hold)?
            };
            found_target |= !candidates.is_empty();
            for state in candidates {
                if regular(ctx, to.arrival, start, &state) {
                    ctx.retain_label(
                        &mut labels,
                        Label {
                            cost: Cost {
                                rewinds: path.cost.rewinds,
                                seconds: path.cost.seconds
                                    + ctx.axis_cost(start.joints, state.joints),
                            },
                            state,
                            previous,
                            rewind: None,
                        },
                    );
                }
            }
        }
        let min_incoming = earlier
            .iter()
            .map(|label| label.cost.rewinds)
            .min()
            .unwrap_or(0);
        let all_states_connected = target_pole.is_none()
            && bases.iter().all(|base| !base.continuous)
            && labels.len() == independent_state_count(&bases)
            && labels
                .iter()
                .all(|label| label.cost.rewinds == min_incoming);
        if allow_rewind
            && found_target
            && !all_states_connected
            && matches!(to.arrival, Arrival::Simultaneous(_))
        {
            // A rewind reaching a state with the same continuation as
            // an already cheaper state cannot improve the final path.
            let current_bases;
            let anchor_bases = if previous_bases.is_empty() {
                current_bases = ctx.bases(from)?;
                &current_bases
            } else {
                &previous_bases
            };
            for (previous, path) in earlier.iter().enumerate() {
                for alternate in ctx.candidates(from, anchor_bases, path.state.joints, None)? {
                    if path.state.matches(&alternate) {
                        continue;
                    }
                    for state in ctx.candidates(to, &bases, alternate.joints, hold)? {
                        if !regular(ctx, to.arrival, &alternate, &state) {
                            continue;
                        }
                        ctx.retain_label(
                            &mut labels,
                            Label {
                                cost: Cost {
                                    rewinds: path.cost.rewinds + 1,
                                    seconds: path.cost.seconds
                                        + ctx.axis_cost(path.state.joints, alternate.joints)
                                        + ctx.axis_cost(alternate.joints, state.joints),
                                },
                                state,
                                previous,
                                rewind: Some(alternate.clone()),
                            },
                        );
                    }
                }
            }
        }
        if labels.is_empty() {
            return Err(if !found_target && hold.is_some() {
                LoweringError::Singular { at: to.at.clone() }
            } else {
                LoweringError::WindingExhausted { at: to.at.clone() }
            });
        }
        if labels.len() > MAX_STATES {
            return Err(LoweringError::WorkLimit { at: to.at.clone() });
        }
        layers.push(labels);
        previous_bases = bases;
    }
    let mut selected = layers
        .last()
        .and_then(|last| {
            last.iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| a.cost.compare(b.cost))
                .map(|(index, _)| index)
        })
        .unwrap_or(0);
    let mut result = Vec::with_capacity(layers.len());
    for (node, mut labels) in layers.into_iter().enumerate().rev() {
        let label = labels.swap_remove(selected);
        selected = label.previous;
        result.push(Visit {
            node,
            state: label.state,
            rewind: label.rewind,
        });
    }
    result.reverse();
    Ok(result)
}

fn independent_state_count(bases: &[Principal]) -> usize {
    bases.iter().fold(0_usize, |sum, base| {
        sum.saturating_add(base.windings.iter().fold(1_usize, |product, wind| {
            product.saturating_mul(wind.turns.map_or(1, |(lo, hi)| (hi - lo + 1.0) as usize))
        }))
    })
}

fn regular(ctx: &Context<'_>, arrival: Arrival, from: &State, to: &State) -> bool {
    match arrival {
        Arrival::Entry | Arrival::Fixed | Arrival::Reposition => true,
        Arrival::Simultaneous(kind) => {
            ctx.has_short_step(from.joints, to.joints)
                && (from.branch.connects(to.branch)
                    || ctx.crosses_pole(from, to)
                    || (!kind.is_cutting() && from.singular && to.singular))
        }
    }
}
