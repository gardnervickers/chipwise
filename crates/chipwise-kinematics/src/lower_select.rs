//! Select a connected path through inverse branches and physical windings.
#![warn(missing_docs)]

use std::cmp::Ordering;

use chipwise_geom::{Unit3, Vec3};
use chipwise_toolpath::{Clearance, MoveKind, Pose};

use crate::{
    JointName, Joints, Kinematics, OrientationBranch, RotaryTravel, Winding,
    inverse::{Principal, fit_angle, nearest_equivalent, winding_range},
};

use super::{Context, Location, LowerStage, LoweringError};

const MAX_STATES: usize = 4096;
const ANGULAR_EPS: f64 = 1e-9;
const WINDING_COST_PER_TURN: f64 = 0.005;
#[derive(Clone, Copy)]
pub(super) enum Arrival {
    Entry,
    Fixed,
    Simultaneous(MoveKind),
    Reposition(Clearance),
}

pub(super) struct Node {
    pub pose: Pose,
    pub at: Location,
    pub arrival: Arrival,
    pub kind: Option<MoveKind>,
    pub pass: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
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

/// A failed emission invalidates this exact graph edge only. Keep distinct
/// windings, approaches and rewind anchors even for the same tool pose.
#[derive(PartialEq)]
struct Edge {
    node: usize,
    from: Option<Joints>,
    rewind: Option<Joints>,
    to: Joints,
}

/// Operation-local exclusions. A clean first pass never allocates an edge
/// list or performs a second sweep. Only the successful attempt is cached.
#[derive(Default)]
pub(super) struct Search {
    skipped: Vec<Joints>,
    pub more: bool,
    rejected: Vec<Edge>,
    pub selected: Vec<Visit>,
    pub node: usize,
}

impl Search {
    pub fn new(skipped: &[Joints]) -> Self {
        Self {
            skipped: skipped.to_vec(),
            ..Self::default()
        }
    }

    fn available(&self, joints: Joints) -> bool {
        self.skipped.iter().all(|other| joints[3..] != other[3..])
    }

    // A free-turn rotary normally contributes just its nearest lift. A
    // failed start or reposition can make rotation the other way essential.
    // Offer adjacent lifts only there, never during an uninterrupted cut.
    fn retry_turns(
        &self,
        ctx: &Context<'_>,
        node: usize,
        from: Joints,
        positions: &mut Vec<State>,
        at: &Location,
    ) -> Result<(), LoweringError> {
        if !self.rejected.iter().any(|edge| edge.node == node) {
            return Ok(());
        }
        for rotary in ctx
            .machine
            .rotaries()
            .iter()
            .filter(|r| r.travel == RotaryTravel::Continuous)
        {
            let slot = rotary.name.index();
            for k in 0..positions.len() {
                // The complementary route turns the other way. Winding
                // another full revolution in the same direction repeats
                // the blocked sweep. A stationary address stays still.
                let delta = positions[k].joints[slot] - from[slot];
                if delta.abs() < ANGULAR_EPS || delta.abs() >= 360.0 {
                    continue;
                }
                let mut other = positions[k].clone();
                other.joints[slot] -= 360.0 * delta.signum();
                if ctx.valid_axis(&other) {
                    if positions.len() >= MAX_STATES {
                        return Err(LoweringError::WorkLimit { at: at.clone() });
                    }
                    positions.push(other);
                }
            }
        }
        Ok(())
    }

    fn excludes(
        &self,
        node: usize,
        from: Option<&State>,
        rewind: Option<&State>,
        to: &State,
    ) -> bool {
        !self.rejected.is_empty()
            && self.rejected.contains(&Edge {
                node,
                from: from.map(|state| state.joints),
                rewind: rewind.map(|state| state.joints),
                to: to.joints,
            })
    }

    pub fn reject(&mut self, pinned: bool) -> bool {
        // Bound repeated full operation solves on infeasible paths.
        const MAX_RETRIES: usize = 8;
        let Some(visit) = self.selected.get(self.node) else {
            return false;
        };
        if self.rejected.len() == MAX_RETRIES {
            return false;
        }
        if pinned {
            self.skipped
                .push(self.selected.last().expect("selected index").state.joints);
        }
        self.rejected.push(Edge {
            node: self.node,
            from: self
                .node
                .checked_sub(1)
                .map(|i| self.selected[i].state.joints),
            rewind: visit.rewind.as_ref().map(|state| state.joints),
            to: visit.state.joints,
        });
        self.selected = Vec::new();
        self.node = 0;
        true
    }
}

struct Label {
    state: State,
    rewind: Option<State>,
    previous: usize,
    cost: Cost,
}

#[derive(Clone, Copy, Default)]
struct Cost {
    cut_interruptions: usize,
    pass_interruptions: usize,
    rewinds: usize,
    seconds: f64,
}

impl Cost {
    fn rewind_priority(self) -> (usize, usize, usize) {
        (
            self.cut_interruptions,
            self.pass_interruptions,
            self.rewinds,
        )
    }

    /// Compare accumulated time at nanosecond resolution. Rounding each
    /// edge would accumulate bias. Only the ranking uses this resolution,
    /// leaving elapsed time and the next frontier at full precision.
    fn compare(self, other: Self) -> Ordering {
        let tick = |cost: Self| (cost.seconds * 1e9).round();
        self.rewind_priority()
            .cmp(&other.rewind_priority())
            .then_with(|| tick(self).total_cmp(&tick(other)))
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

    fn winding_cost(&self, joints: Joints) -> f64 {
        self.machine
            .rotaries()
            .iter()
            .filter(|axis| axis.prefer_unwound)
            .map(|axis| joints[axis.name.index()].abs() / 360.0 * WINDING_COST_PER_TURN)
            .sum()
    }

    pub(super) fn changes_winding(&self, from: &State, to: &State) -> bool {
        self.machine.rotaries().iter().any(|axis| {
            let index = axis.name.index();
            (axis.winding_limit_deg.is_some() || axis.prefer_unwound)
                && (to.joints[index] - from.joints[index]).abs() > 180.0 + ANGULAR_EPS
        })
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

    /// Equivalent states retain the best verified arrival. Use one
    /// ordering for pruning, intermediate choices and the final layer.
    fn retain_label(
        &self,
        labels: &mut Vec<Label>,
        earlier: &[Label],
        label: Label,
        edge_clear: impl FnOnce(&State) -> Result<bool, LoweringError>,
    ) -> Result<bool, LoweringError> {
        // Whether `old` is kept over `new`.
        let keeps = |old: &Label, new: &Label| {
            old.cost
                .compare(new.cost)
                .then_with(|| self.tie_order(old, new, earlier))
                .then_with(|| old.cost.seconds.total_cmp(&new.cost.seconds))
                .is_le()
        };
        let equivalent = |other: &Label| {
            // An unbounded axis's turn count affects the soft winding cost but
            // cannot justify adding a higher-priority cutting interruption.
            let same_priority = other.cost.rewind_priority() == label.cost.rewind_priority();
            other.state.branch == label.state.branch
                && self.machine.rotaries().iter().all(|axis| {
                    let i = axis.name.index();
                    let a = other.state.joints[i];
                    let b = label.state.joints[i];
                    let delta = if axis.travel == RotaryTravel::Continuous
                        && (!axis.prefer_unwound || !same_priority)
                    {
                        nearest_equivalent(a, b) - b
                    } else {
                        a - b
                    };
                    delta.abs() < ANGULAR_EPS
                })
        };
        let mut existing = None;
        let mut multiple = false;
        for (i, other) in labels.iter().enumerate().filter(|(_, old)| equivalent(old)) {
            if keeps(other, &label) {
                return Ok(true);
            }
            if existing.is_none() {
                existing = Some(i);
            } else {
                multiple = true;
            }
        }
        if !edge_clear(&label.state)? {
            return Ok(false);
        }
        if let Some(i) = existing {
            if multiple {
                labels.retain(|old| !equivalent(old));
                labels.insert(i, label);
            } else {
                labels[i] = label;
            }
        } else {
            labels.push(label);
        }
        Ok(true)
    }

    /// The order that settles tied labels of equivalent states: the state,
    /// then a direct arrival before a rewind, then the state it came from
    /// and the rewind's anchor, each angle read to angular resolution.
    /// `select` visits arrivals in this order, so a later tie is dropped
    /// before its edge is certified.
    fn tie_order(&self, a: &Label, b: &Label, earlier: &[Label]) -> Ordering {
        let joints = |x, y| self.rotary_order(x, y);
        let from = |label: &Label| earlier[label.previous].state.joints;
        joints(a.state.joints, b.state.joints)
            .then_with(|| a.rewind.is_some().cmp(&b.rewind.is_some()))
            .then_with(|| joints(from(a), from(b)))
            .then_with(|| match (&a.rewind, &b.rewind) {
                (Some(x), Some(y)) => joints(x.joints, y.joints),
                _ => Ordering::Equal,
            })
    }

    fn rotary_order(&self, a: Joints, b: Joints) -> Ordering {
        self.machine
            .rotaries()
            .iter()
            .map(|axis| {
                let i = axis.name.index();
                crate::rotary_rank(a[i]).total_cmp(&crate::rotary_rank(b[i]))
            })
            .find(|order| order.is_ne())
            .unwrap_or(Ordering::Equal)
    }

    /// Visit likely winners first so a discarded tie needs no sweep.
    fn joint_order(&self, labels: &[Label]) -> Vec<usize> {
        let mut order: Vec<_> = (0..labels.len()).collect();
        order.sort_by(|&a, &b| self.rotary_order(labels[a].state.joints, labels[b].state.joints));
        order
    }

    fn cheapest(&self, costs: &[Cost], joints: impl Fn(usize) -> Joints) -> Option<usize> {
        (0..costs.len()).min_by(|&a, &b| {
            costs[a]
                .compare(costs[b])
                .then_with(|| self.rotary_order(joints(a), joints(b)))
                .then_with(|| costs[a].seconds.total_cmp(&costs[b].seconds))
        })
    }

    fn candidates(
        &self,
        node: &Node,
        bases: &[Principal],
        reference: Joints,
        hold: Option<JointName>,
        unwind: bool,
    ) -> Result<Vec<State>, LoweringError> {
        let mut result = Vec::new();
        for base in bases {
            let mut states = vec![base.angles];
            for (axis, winding) in self.machine.rotaries().iter().zip(&base.windings) {
                let index = axis.name.index();
                let mut angles = if hold == Some(axis.name) || base.free[index] {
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
                if unwind && axis.prefer_unwound && hold != Some(axis.name) {
                    let centered = if base.free[index] {
                        Some(fit_angle(axis.travel, 0.0))
                    } else if axis.travel == RotaryTravel::Continuous {
                        Some(winding.nearest(0.0))
                    } else {
                        None
                    };
                    if let Some(centered) = centered.filter(|angle| {
                        angles
                            .iter()
                            .all(|existing| (existing - angle).abs() > ANGULAR_EPS)
                    }) {
                        angles.push(centered);
                    }
                }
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
                if self.valid_axis(&state)
                    && self.machine.rotaries().iter().all(|axis| {
                        axis.winding_limit_deg.is_none()
                            || axis.travel.contains(joints[axis.name.index()])
                    })
                {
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
            kind: None,
            pass: None,
        };
        let bases = self.bases(&node)?;
        let near = std::array::from_fn(|i| 0.5 * start.joints[i] + 0.5 * end.joints[i]);
        let mut reference = near;
        if let Some(axis) = hold {
            reference[axis.index()] = start.joints[axis.index()];
        }
        let mut states: Vec<_> = self
            .candidates(&node, &bases, reference, hold, false)?
            .into_iter()
            .filter(|state| {
                (state.branch.connects(start.branch) || self.crosses_pole(start, state))
                    && (state.branch.connects(end.branch) || self.crosses_pole(state, end))
                    && self.has_short_step(start.joints, state.joints)
                    && self.has_short_step(state.joints, end.joints)
            })
            .collect();
        let costs: Vec<_> = states
            .iter()
            .map(|state| Cost {
                seconds: self.axis_cost(near, state.joints),
                ..Cost::default()
            })
            .collect();
        self.cheapest(&costs, |i| states[i].joints)
            .map(|i| states.swap_remove(i))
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
    search: &mut Search,
) -> Result<Vec<Visit>, LoweringError> {
    let Some(first) = nodes.first() else {
        return Ok(Vec::new());
    };
    let mut index = if ctx.options.exact_index_windings {
        index
    } else {
        nearest_turn(ctx, initial, index)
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
    let already_there = initial.is_some_and(|state| {
        state.pose.tip.distance(first.pose.tip) <= 1e-6
            && state.pose.axis.angle_to(&first.pose.axis) <= ANGULAR_EPS
    });
    let leading_reposition = already_there
        && nodes
            .get(1)
            .is_some_and(|node| matches!(node.arrival, Arrival::Reposition(_)));
    let can_turn = leading_reposition || (!ctx.started && !already_there);
    if !ctx.options.exact_index_windings && can_turn {
        // A typed or picked orientation fixes a branch. A continuous
        // address may reach its equivalent index on a different turn.
        // For unbounded travel only the adjacent turns are offered.
        // For bounded travel enumerate in increasing turn distance
        // without walking an arbitrarily large winding range.
        let mut candidates = vec![index];
        'axes: for rotary in ctx
            .machine
            .rotaries()
            .iter()
            .filter(|axis| axis.continuous && !axis.prefer_unwound)
        {
            let slot = rotary.name.index();
            let turns = match rotary.travel {
                RotaryTravel::Continuous => 1,
                RotaryTravel::Limited { .. } => search.skipped.len() + 1,
            };
            let count = candidates.len();
            for distance in 1..=turns {
                for direction in [-1., 1.] {
                    let angle = index[slot] + direction * distance as f64 * 360.;
                    if !rotary.travel.contains(angle) {
                        continue;
                    }
                    for k in 0..count {
                        let mut joints = candidates[k];
                        joints[slot] = angle;
                        candidates.push(joints);
                        if candidates.len() >= search.skipped.len() + 2 {
                            break 'axes;
                        }
                    }
                }
            }
        }
        let mut allowed = candidates
            .into_iter()
            .filter(|&joints| search.available(joints));
        index = allowed
            .next()
            .ok_or_else(|| LoweringError::WindingExhausted {
                at: first.at.clone(),
            })?;
        search.more = allowed.next().is_some();
    }
    if ctx.started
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

/// The index angles the machine reaches by the shortest turn from where
/// the previous operation left it. A continuous rotary that does not prefer
/// to unwind carries on from its current winding, so an index after many
/// turns is taken at the equivalent angle nearest the current one, within
/// travel and the winding limit. Other rotaries keep the given angle.
fn nearest_turn(ctx: &Context<'_>, initial: Option<&State>, mut index: Joints) -> Joints {
    let Some(initial) = initial else {
        return index;
    };
    for rotary in ctx.machine.rotaries() {
        if !rotary.continuous || rotary.prefer_unwound {
            continue;
        }
        let slot = rotary.name.index();
        // The nearest unconstrained turn can lie beyond a winding limit.
        // Choose among the legal equivalents before comparing distances.
        let winding = Winding {
            joint: rotary.name,
            degrees: index[slot],
            turns: match rotary.travel {
                RotaryTravel::Continuous => None,
                RotaryTravel::Limited { min, max } => Some(winding_range(index[slot], min, max)),
            },
        };
        let nearest = fit_angle(rotary.travel, winding.nearest(initial.joints[slot]));
        // Half a turn either way is as far: keep the given angle.
        let shorter = (initial.joints[slot] - nearest).abs()
            < (initial.joints[slot] - index[slot]).abs() - ANGULAR_EPS;
        if shorter
            && rotary.travel.contains(nearest)
            && rotary
                .winding_limit_deg
                .is_none_or(|limit| nearest.abs() <= limit)
        {
            index[slot] = nearest;
        }
    }
    index
}

pub(super) fn select(
    ctx: &Context<'_>,
    nodes: &[Node],
    initial: Option<&State>,
    allow_rewind: bool,
    search: &mut Search,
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
    let bounded = ctx
        .machine
        .rotaries()
        .iter()
        .any(|axis| axis.winding_limit_deg.is_some());
    let preferred = ctx
        .machine
        .rotaries()
        .iter()
        .any(|axis| axis.prefer_unwound);
    let winding_policy = bounded || preferred;
    let mut entry = Vec::new();
    let mut blocked = false;
    let mut machine_blocker = None;
    let mut starts = ctx.candidates(first, &bases, reference, hold, !initial_is_entry)?;
    if let Some(start) = initial.filter(|_| !initial_is_entry) {
        search.retry_turns(ctx, 0, start.joints, &mut starts, &first.at)?;
    }
    for state in starts {
        if initial_is_entry && initial.is_some_and(|start| !start.matches(&state)) {
            continue;
        }
        if search.excludes(0, None, None, &state)
            || !ctx.branch_in_travel(&state, &first.at, &mut machine_blocker)
        {
            continue;
        }
        if let Some(start) = initial.filter(|start| ctx.changes_winding(start, &state)) {
            let via = ctx.generated_clearance(start.pose, state.pose);
            if !ctx.rewind_is_clear(start, &state, via, &first.at, &mut machine_blocker)? {
                blocked = true;
                continue;
            }
        }
        entry.push(Label {
            cost: Cost {
                seconds: ctx.axis_cost(reference, state.joints) + ctx.winding_cost(state.joints),
                ..Cost::default()
            },
            state,
            previous: 0,
            rewind: None,
        });
    }
    if entry.is_empty() {
        let at = first.at.clone();
        return Err(if let Some(error) = machine_blocker {
            error
        } else if blocked {
            LoweringError::RepositionBlocked { at }
        } else {
            LoweringError::Singular { at }
        });
    }
    if entry.len() > MAX_STATES {
        return Err(LoweringError::WorkLimit {
            at: first.at.clone(),
        });
    }
    let mut layers = vec![entry];
    let mut previous_bases = bases;
    for (index, pair) in nodes.windows(2).enumerate() {
        if index > 0 && index % 256 == 0 {
            ctx.control.report(
                ctx.report_op,
                LowerStage::Select,
                index as f64 / nodes.len() as f64,
            )?;
        }
        let from = &pair[0];
        let to = &pair[1];
        let earlier = &layers[index];
        let mut labels = Vec::new();
        let mut found_target = false;
        let mut blocked = false;
        let mut machine_blocker = None;
        let at_clearance = matches!(from.kind, Some(MoveKind::Rapid | MoveKind::Retract))
            || matches!(to.kind, Some(MoveKind::Rapid));
        let pass_boundary = from.at.span != to.at.span
            || matches!((from.pass, to.pass), (Some(a), Some(b)) if a != b);
        let target_pole =
            ctx.machine
                .pole_joint(to.pose.axis, ctx.setup, ctx.options.pole_cone_rad);
        let reposition = match to.arrival {
            Arrival::Reposition(via) => Some(via),
            _ => None,
        };
        let hold = target_pole.filter(|_| reposition.is_none());
        let bases = if matches!(to.arrival, Arrival::Fixed) {
            Vec::new()
        } else {
            ctx.bases(to)?
        };
        let visits = ctx.joint_order(earlier);
        for (previous, path) in visits.iter().map(|&i| (i, &earlier[i])) {
            let start = &path.state;
            let mut candidates = if matches!(to.arrival, Arrival::Fixed) {
                let mut state = start.clone();
                state.pose = to.pose;
                state.joints[..3].copy_from_slice(&to.pose.tip.to_array());
                vec![state]
            } else {
                ctx.candidates(to, &bases, start.joints, hold, reposition.is_some())?
            };
            if reposition.is_some() {
                search.retry_turns(ctx, index + 1, start.joints, &mut candidates, &to.at)?;
            }
            found_target |= !candidates.is_empty();
            for state in candidates {
                if regular(ctx, to.arrival, start, &state)
                    && !search.excludes(index + 1, Some(start), None, &state)
                    && ctx.branch_in_travel(&state, &to.at, &mut machine_blocker)
                {
                    let via = reposition.filter(|_| ctx.changes_winding(start, &state));
                    let retained = ctx.retain_label(
                        &mut labels,
                        earlier,
                        Label {
                            cost: Cost {
                                seconds: path.cost.seconds
                                    + ctx.axis_cost(start.joints, state.joints)
                                    + ctx.winding_cost(state.joints),
                                ..path.cost
                            },
                            state,
                            previous,
                            rewind: None,
                        },
                        |position| match via {
                            Some(via) => ctx.rewind_is_clear(
                                start,
                                position,
                                via,
                                &to.at,
                                &mut machine_blocker,
                            ),
                            None => Ok(true),
                        },
                    )?;
                    blocked |= !retained;
                }
            }
        }
        let min_incoming = earlier
            .iter()
            .map(|label| label.cost.rewind_priority())
            .min()
            .unwrap_or_default();
        let all_states_connected = target_pole.is_none()
            && bases.iter().all(|base| !base.continuous)
            && labels.len() == independent_state_count(&bases)
            && labels
                .iter()
                .all(|label| label.cost.rewind_priority() == min_incoming);
        let reuse_clearance = preferred && at_clearance;
        if allow_rewind
            && found_target
            && (!all_states_connected || reuse_clearance)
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
            // Preserve the legacy cost for profiles without winding policy. For
            // bounded windings, prefer clearance and pass breaks before cutting.
            let interrupts = winding_policy && !at_clearance;
            for (previous, path) in visits.iter().map(|&i| (i, &earlier[i])) {
                for alternate in
                    ctx.candidates(from, anchor_bases, path.state.joints, None, reuse_clearance)?
                {
                    if path.state.matches(&alternate)
                        || !ctx.branch_in_travel(&alternate, &from.at, &mut machine_blocker)
                    {
                        continue;
                    }
                    let mut clear = None;
                    for state in ctx.candidates(to, &bases, alternate.joints, hold, false)? {
                        if !regular(ctx, to.arrival, &alternate, &state)
                            || search.excludes(
                                index + 1,
                                Some(&path.state),
                                Some(&alternate),
                                &state,
                            )
                            || !ctx.branch_in_travel(&state, &to.at, &mut machine_blocker)
                        {
                            continue;
                        }
                        let retained = ctx.retain_label(
                            &mut labels,
                            earlier,
                            Label {
                                cost: Cost {
                                    cut_interruptions: path.cost.cut_interruptions
                                        + usize::from(interrupts && !pass_boundary),
                                    pass_interruptions: path.cost.pass_interruptions
                                        + usize::from(interrupts && pass_boundary),
                                    rewinds: path.cost.rewinds + usize::from(!reuse_clearance),
                                    seconds: path.cost.seconds
                                        + ctx.axis_cost(path.state.joints, alternate.joints)
                                        + ctx.axis_cost(alternate.joints, state.joints)
                                        + ctx.winding_cost(state.joints),
                                },
                                state,
                                previous,
                                rewind: Some(alternate.clone()),
                            },
                            |_| {
                                if !winding_policy {
                                    return Ok(true);
                                }
                                if let Some(clear) = clear {
                                    return Ok(clear);
                                }
                                let via = ctx.generated_clearance(path.state.pose, alternate.pose);
                                let certified = ctx.rewind_is_clear(
                                    &path.state,
                                    &alternate,
                                    via,
                                    &to.at,
                                    &mut machine_blocker,
                                )?;
                                clear = Some(certified);
                                Ok(certified)
                            },
                        )?;
                        if !retained {
                            blocked = true;
                            break;
                        }
                    }
                }
            }
        }
        if labels.is_empty() {
            return Err(if let Some(error) = machine_blocker {
                error
            } else if blocked {
                LoweringError::RepositionBlocked {
                    at: from.at.clone(),
                }
            } else if !found_target && hold.is_some() {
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
    let last = layers.last_mut().expect("entry layer");
    last.retain(|label| search.available(label.state.joints));
    if last.is_empty() {
        return Err(LoweringError::WindingExhausted {
            at: nodes.last().expect("entry").at.clone(),
        });
    }
    search.more = last.len() > 1;
    let mut selected = layers
        .last()
        .and_then(|last| {
            let costs: Vec<_> = last.iter().map(|label| label.cost).collect();
            ctx.cheapest(&costs, |i| last[i].state.joints)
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
        Arrival::Entry | Arrival::Fixed | Arrival::Reposition(_) => true,
        Arrival::Simultaneous(kind) => {
            ctx.has_short_step(from.joints, to.joints)
                && (from.branch.connects(to.branch)
                    || ctx.crosses_pole(from, to)
                    || (!kind.is_cutting() && from.singular && to.singular))
        }
    }
}

#[cfg(test)]
mod ranking {
    use super::Cost;

    #[test]
    fn branch_cost_order_survives_chains_of_near_ties() {
        let costs = [0.0, 0.75e-9, 1.5e-9].map(|extra| Cost {
            seconds: 1.0 + extra,
            ..Cost::default()
        });
        // Prefer the later angle on ties. A pairwise epsilon would
        // choose 2 over 1, 1 over 0 and 0 over 2.
        let rank = |a: usize, b: usize| costs[a].compare(costs[b]).then_with(|| b.cmp(&a));
        for arrival in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let winner = arrival.into_iter().min_by(|&a, &b| rank(a, b));
            assert_eq!(winner, Some(0));
        }
        let faster = Cost {
            seconds: 0.0,
            cut_interruptions: 1,
            ..Cost::default()
        };
        assert!(costs[2].compare(faster).is_lt());
        assert_eq!(
            crate::rotary_rank(-1e-14).to_bits(),
            crate::rotary_rank(0.0).to_bits()
        );
    }
}
