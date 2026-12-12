//! Intersect certified accessibility samples and choose a continuous axis field.

use std::{f64::consts::PI, fmt, ops::Range};

use chipwise_contact::clearance::{AccessMap, MapOptions};
use chipwise_geom::{Point3, Unit3};
use chipwise_kinematics::{OrientationBranch, Pose, RotarySolution, RotaryTravel};
use serde::{Deserialize, Serialize};

use super::{
    Admissible, AdmissibleAxes, AxisCtx, AxisFreedom, AxisPolicy, AxisPolicyError, AxisRequest,
    MachineAdmissible, PassPoint,
};
use crate::pipeline::FingerprintHasher;

const AXIS_EPS: f64 = 1e-12;

/// Accessibility search and graph costs for a pass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AccessibleOptions {
    /// Contact-map resolution, normal cone, and numerical tolerance.
    pub map: MapOptions,
    /// Maximum tool-axis turn in radians per millimetre of guide and tip travel.
    pub max_turn_per_mm: f64,
    /// Search radius about the requested direction, in radians.
    pub search_angle: f64,
    /// Maximum distinct direction alternatives retained per guide sample.
    pub max_candidates: usize,
    /// Edge cost per radian of tool-axis turn.
    pub angular_weight: f64,
    /// Edge cost per radian of summed rotary-joint travel.
    pub rotary_weight: f64,
}

impl Default for AccessibleOptions {
    fn default() -> Self {
        Self {
            map: MapOptions::default(),
            max_turn_per_mm: 0.25,
            search_angle: 60.0_f64.to_radians(),
            max_candidates: 32,
            angular_weight: 1.0,
            rotary_weight: 0.05,
        }
    }
}

impl AccessibleOptions {
    pub(crate) fn validate(self) -> Result<(), AxisPolicyError> {
        if !self.max_turn_per_mm.is_finite()
            || self.max_turn_per_mm < 0.0
            || !(0.0..=PI).contains(&self.search_angle)
            || self.max_candidates == 0
            || [self.angular_weight, self.rotary_weight]
                .into_iter()
                .any(|value| !value.is_finite() || value < 0.0)
        {
            Err(AxisPolicyError::new(
                "Supply finite nonnegative accessibility rates and weights, a search angle from zero through π, and at least one graph candidate.",
            ))
        } else {
            Ok(())
        }
    }

    pub(crate) fn can_turn(self, from: Unit3, to: Unit3, guide: f64, tip: f64) -> bool {
        let angle = from.angle_to(&to);
        angle < PI - AXIS_EPS && angle <= self.max_turn_per_mm * guide.min(tip) + AXIS_EPS
    }
}

/// A verified direction in the intersection of an access map and a reachable set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AccessCandidate {
    /// Exact reachable direction, toward the spindle in the part frame.
    pub axis: Unit3,
    /// Lower bound on clearance at the map's fixed tip, in millimetres.
    pub min_margin: f64,
}

/// Sample the intersection of the certified map and any reachable-axis set.
///
/// Tests each cell's centre and its projection. Each returned direction itself
/// has a certificate, including separately certified centre samples of cells
/// whose full angular extent remains unknown. Narrow or disconnected
/// intersections can be missed.
pub fn intersect_access_map(
    map: &AccessMap,
    admissible: &dyn AdmissibleAxes,
) -> Vec<AccessCandidate> {
    let mut candidates = Vec::new();
    for cell in &map.cells {
        let projected = admissible.project(cell.center);
        if projected.error_rad <= AXIS_EPS {
            if let Some(min_margin) = cell.center_margin {
                candidates.push(AccessCandidate {
                    axis: cell.center,
                    min_margin,
                });
            }
        } else if projected.error_rad.is_finite()
            && admissible.contains(projected.axis, AXIS_EPS)
            && let Some(min_margin) = map.certified_margin(projected.axis)
        {
            candidates.push(AccessCandidate {
                axis: projected.axis,
                min_margin,
            });
        }
    }
    if let Some(min_margin) = map.normal_margin
        && admissible.contains(map.point.normal, AXIS_EPS)
    {
        candidates.push(AccessCandidate {
            axis: map.point.normal,
            min_margin,
        });
    }
    // Projected centres often coincide on a limit or singularity.
    candidates.sort_by(|a, b| {
        a.axis
            .get()
            .to_array()
            .into_iter()
            .zip(b.axis.get().to_array())
            .map(|(x, y)| x.total_cmp(&y))
            .find(|order| !order.is_eq())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    candidates.dedup_by(|a, b| a.axis == b.axis);
    candidates
}

/// A located guide sample for a standalone accessibility solve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AccessGuideSample {
    /// Part-frame point on the guide, in millimetres.
    pub guide: Point3,
    /// Arc length along the original pass, in millimetres.
    pub guide_parameter: f64,
    /// Axis preference and freedom at this sample.
    pub request: AxisRequest,
}

/// Why an accessible pass was interrupted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AccessRefusalReason {
    /// No candidate orientation near the request had certified clearance.
    NoAccess,
    /// Certified candidates failed the operation or machine orientation limits.
    NoAdmissible,
    /// No transition could meet the requested axis rate.
    RateLimit,
}

impl fmt::Display for AccessRefusalReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NoAccess => "assembly clearance could not be certified",
            Self::NoAdmissible => "no accessible orientation satisfies the axis limits",
            Self::RateLimit => "accessible orientations exceed the axis turn limit",
        })
    }
}

/// Located refusal at a graph sample. A transition refusal names its endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AccessRefusal {
    /// Operation-local pass identifier when resolved by a pipeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pass: Option<u32>,
    /// Zero-based sample index within the input guide piece.
    pub sample: usize,
    /// Arc length along the original pass, in millimetres.
    pub guide_parameter: f64,
    /// Part-frame location on the guide.
    pub location: Point3,
    /// Reason the sample or its incoming edge was refused.
    pub reason: AccessRefusalReason,
    /// Whether the incoming edge was refused and the sample can start a new piece.
    pub incoming: bool,
}

impl AccessGuideSample {
    pub(crate) fn refusal(
        self,
        sample: usize,
        reason: AccessRefusalReason,
        incoming: bool,
    ) -> AccessRefusal {
        AccessRefusal {
            pass: None,
            sample,
            guide_parameter: self.guide_parameter,
            location: self.guide,
            reason,
            incoming,
        }
    }
}

/// Part of a pass that can be traversed without restarting the graph.
#[derive(Debug, Clone, PartialEq)]
pub struct AccessiblePiece {
    /// Half-open range of input samples in this piece.
    pub samples: Range<usize>,
    /// One selected axis per sample, in pass order.
    pub axes: Vec<Unit3>,
}

/// Accessible pieces and refused samples or transitions, in input order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AccessiblePass {
    /// Axis sequences to feed to the contact resolver.
    pub pieces: Vec<AccessiblePiece>,
    /// Located gaps and rejected transitions.
    pub refusals: Vec<AccessRefusal>,
}

/// Retarget a primary axis policy with a pass-wide accessibility graph.
///
/// Use as the operation's policy to search with actual assembly clearance and
/// re-locate changed samples. The single-point policy methods delegate to
/// the primary policy. [Self::solve] also works on standalone access maps.
pub struct Accessible<'a> {
    /// Policy whose requests define the orientation preference.
    pub primary: &'a dyn AxisPolicy,
    /// Accessibility search and transition limits.
    pub options: AccessibleOptions,
}

impl AxisPolicy for Accessible<'_> {
    fn supports_guides(&self) -> bool {
        self.primary.supports_guides()
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/accessible-axis");
        h.write_value(&self.options.map);
        h.write_value(&self.options.max_candidates);
        h.write_value(&[
            self.options.max_turn_per_mm,
            self.options.search_angle,
            self.options.angular_weight,
            self.options.rotary_weight,
        ]);
        self.primary.fingerprint(h);
    }

    fn axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> AxisRequest {
        self.primary.axis(at, ctx)
    }

    fn try_axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> Result<AxisRequest, AxisPolicyError> {
        self.options.validate()?;
        self.primary.try_axis(at, ctx)
    }

    fn needs_contact_normal(&self) -> bool {
        self.primary.needs_contact_normal()
    }

    fn prefers_source_normal(&self) -> bool {
        self.primary.prefers_source_normal()
    }

    fn needs_contact(&self) -> bool {
        self.primary.needs_contact()
    }

    fn guide_keys(&self) -> &[(f64, Unit3)] {
        self.primary.guide_keys()
    }

    fn is_constant(&self) -> bool {
        self.primary.is_constant()
    }

    fn tilt_limit(&self) -> Option<Admissible> {
        self.primary.tilt_limit()
    }

    fn accessible_options(&self) -> Option<&AccessibleOptions> {
        Some(&self.options)
    }
}

impl Accessible<'_> {
    /// Choose a deterministic axis sequence from precomputed maps.
    ///
    /// Samples and maps must correspond one-to-one and guide parameters must
    /// increase strictly. The map only certifies its original tip. Re-locate
    /// contact after changing an axis and certify cutting moves before use.
    pub fn solve(
        &self,
        samples: &[AccessGuideSample],
        maps: &[AccessMap],
        admissible: &dyn AdmissibleAxes,
    ) -> Result<AccessiblePass, AxisPolicyError> {
        self.options.validate()?;
        if samples.len() != maps.len()
            || samples
                .iter()
                .any(|sample| !sample.guide.is_finite() || !sample.guide_parameter.is_finite())
            || samples
                .windows(2)
                .any(|pair| pair[0].guide_parameter >= pair[1].guide_parameter)
        {
            return Err(AxisPolicyError::new(
                "Match each accessibility map to a finite, strictly ordered guide sample.",
            ));
        }
        let limit = self.tilt_limit();
        let machine = admissible.machine();
        let direct: Vec<_> = samples
            .iter()
            .zip(maps)
            .map(|(&sample, map)| {
                let mut layer = Layer::new(sample, AccessRefusalReason::NoAccess);
                let axis = sample.request.desired;
                if map.certified_margin(axis).is_some()
                    && admissible.contains(axis, AXIS_EPS)
                    && limit
                        .as_ref()
                        .is_none_or(|set| set.contains(axis, AXIS_EPS))
                {
                    layer.add(
                        map.point.point + map.point.tip_offset.unwrap_or_default(),
                        axis,
                        machine,
                    );
                }
                layer
            })
            .collect();
        if direct.iter().all(|layer| !layer.is_empty()) {
            let requested = choose(&direct, admissible, limit.as_ref(), self.options, &[]);
            if requested.refusals.is_empty() {
                return Ok(requested);
            }
        }
        let rows: Vec<_> = samples
            .iter()
            .zip(maps)
            .map(|(&sample, map)| {
                let tip = map.point.point + map.point.tip_offset.unwrap_or_default();
                let proposals = proposals(
                    map,
                    sample.request,
                    admissible,
                    limit.as_ref(),
                    self.options,
                );
                let mut layer = Layer::new(sample, proposals.reason);
                for candidate in proposals.candidates {
                    layer.add(tip, candidate.axis, machine);
                }
                layer
            })
            .collect();
        Ok(choose(&rows, admissible, limit.as_ref(), self.options, &[]))
    }
}

pub(crate) struct Proposals {
    pub candidates: Vec<AccessCandidate>,
    pub reason: AccessRefusalReason,
}

pub(crate) fn proposals(
    map: &AccessMap,
    request: AxisRequest,
    admissible: &dyn AdmissibleAxes,
    limit: Option<&Admissible>,
    options: AccessibleOptions,
) -> Proposals {
    let wanted = |axis: Unit3| {
        let angle = request.desired.angle_to(&axis);
        angle <= options.search_angle
            && (request.freedom != AxisFreedom::Exact || axis == request.desired)
    };
    let available = map.certified_margin(request.desired).is_some()
        || (request.freedom == AxisFreedom::Flexible
            && map.normal_margin.is_some()
            && request.desired.angle_to(&map.point.normal) <= options.search_angle)
        || map.cells.iter().any(|cell| {
            cell.center_margin.is_some()
                && request.desired.angle_to(&cell.center) <= options.search_angle + cell.radius
                && request.freedom == AxisFreedom::Flexible
        });
    let mut candidates = intersect_access_map(map, admissible);
    if let Some(min_margin) = map.certified_margin(request.desired)
        && admissible.contains(request.desired, AXIS_EPS)
    {
        candidates.push(AccessCandidate {
            axis: request.desired,
            min_margin,
        });
    }
    candidates.retain(|entry| {
        wanted(entry.axis) && limit.is_none_or(|set| set.contains(entry.axis, AXIS_EPS))
    });
    candidates.sort_by(|a, b| {
        request
            .desired
            .angle_to(&a.axis)
            .total_cmp(&request.desired.angle_to(&b.axis))
            .then_with(|| b.min_margin.total_cmp(&a.min_margin))
    });
    candidates.dedup_by(|a, b| a.axis == b.axis);
    candidates.truncate(options.max_candidates);
    Proposals {
        candidates,
        reason: if available {
            AccessRefusalReason::NoAdmissible
        } else {
            AccessRefusalReason::NoAccess
        },
    }
}

pub(crate) struct Layer {
    pub sample: AccessGuideSample,
    pub reason: AccessRefusalReason,
    nodes: Vec<Node>,
}

impl Layer {
    pub(crate) fn new(sample: AccessGuideSample, reason: AccessRefusalReason) -> Self {
        Self {
            sample,
            reason,
            nodes: Vec::new(),
        }
    }

    pub(crate) fn add(&mut self, tip: Point3, axis: Unit3, machine: Option<MachineAdmissible<'_>>) {
        let cost = self.sample.request.desired.angle_to(&axis);
        if let Some(machine) = machine {
            let pose = Pose {
                tip: tip.to_array(),
                axis: axis.get().to_array(),
            };
            let near = machine.setup.start_joints.unwrap_or([0.0; 6]);
            if let Ok(solutions) = machine.model.inverse(machine.setup, pose, near, 0.0) {
                self.nodes.extend(solutions.into_iter().map(|rotary| Node {
                    tip,
                    axis,
                    cost,
                    rotary: Some(rotary),
                }));
            }
        } else {
            self.nodes.push(Node {
                tip,
                axis,
                cost,
                rotary: None,
            });
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

struct Node {
    tip: Point3,
    axis: Unit3,
    cost: f64,
    rotary: Option<RotarySolution>,
}

struct Score {
    cost: f64,
    predecessor: usize,
}

type Scores = Vec<Option<Score>>;

pub(crate) fn choose(
    layers: &[Layer],
    admissible: &dyn AdmissibleAxes,
    limit: Option<&Admissible>,
    options: AccessibleOptions,
    split_before: &[bool],
) -> AccessiblePass {
    let mut result = AccessiblePass::default();
    let mut run: Vec<Scores> = Vec::new();
    let mut start = 0;
    let machine = admissible.machine();
    for (i, layer) in layers.iter().enumerate() {
        if split_before.get(i).copied().unwrap_or_default() || layer.nodes.is_empty() {
            finish(layers, start, &mut run, &mut result);
        }
        if layer.nodes.is_empty() {
            result
                .refusals
                .push(layer.sample.refusal(i, layer.reason, false));
            continue;
        }
        if let Some(previous) = run.last() {
            let before = &layers[i - 1];
            let gap = layer.sample.guide_parameter - before.sample.guide_parameter;
            let mut turn_possible = false;
            let scores: Scores = layer
                .nodes
                .iter()
                .map(|next| {
                    previous
                        .iter()
                        .zip(&before.nodes)
                        .enumerate()
                        .filter_map(|(index, (score, node))| {
                            let score = score.as_ref()?;
                            if !options.can_turn(
                                node.axis,
                                next.axis,
                                gap,
                                node.tip.distance(next.tip),
                            ) {
                                return None;
                            }
                            turn_possible = true;
                            if !chord_reachable(node.axis, next.axis, admissible, limit) {
                                return None;
                            }
                            let joints = rotary_change(node, next, machine)?;
                            Some(Score {
                                cost: score.cost
                                    + next.cost
                                    + options.angular_weight * node.axis.angle_to(&next.axis)
                                    + options.rotary_weight * joints,
                                predecessor: index,
                            })
                        })
                        .min_by(|a, b| a.cost.total_cmp(&b.cost))
                })
                .collect();
            if scores.iter().any(Option::is_some) {
                run.push(scores);
                continue;
            }
            finish(layers, start, &mut run, &mut result);
            let reason = if turn_possible {
                AccessRefusalReason::NoAdmissible
            } else {
                AccessRefusalReason::RateLimit
            };
            result.refusals.push(layer.sample.refusal(i, reason, true));
        }
        start = i;
        run.push(
            layer
                .nodes
                .iter()
                .map(|node| {
                    Some(Score {
                        cost: node.cost,
                        predecessor: 0,
                    })
                })
                .collect(),
        );
    }
    finish(layers, start, &mut run, &mut result);
    result
}

pub(crate) fn chord_reachable(
    from: Unit3,
    to: Unit3,
    admissible: &dyn AdmissibleAxes,
    limit: Option<&Admissible>,
) -> bool {
    if from == to {
        return true;
    }
    // Normalized linear interpolation visits the same great-circle arc.
    // The downstream pipeline and lowering certify/split the actual motion.
    [0.25, 0.5, 0.75].into_iter().all(|t| {
        Unit3::new(from.get().lerp(to.get(), t)).is_some_and(|axis| {
            admissible.contains(axis, AXIS_EPS)
                && limit.is_none_or(|set| set.contains(axis, AXIS_EPS))
        })
    })
}

fn rotary_change(a: &Node, b: &Node, machine: Option<MachineAdmissible<'_>>) -> Option<f64> {
    let (Some(a), Some(b), Some(machine)) = (&a.rotary, &b.rotary, machine) else {
        return Some(0.0);
    };
    if a.branch != b.branch
        && a.branch != OrientationBranch::Common
        && b.branch != OrientationBranch::Common
    {
        return None;
    }
    Some(
        machine
            .model
            .rotaries()
            .iter()
            .map(|joint| {
                let name = joint.name;
                if a.free_joints.contains(&name) || b.free_joints.contains(&name) {
                    return 0.0;
                }
                let at = name.index();
                let difference = b.joints[at] - a.joints[at];
                match joint.travel {
                    RotaryTravel::Continuous => {
                        ((difference + 180.0).rem_euclid(360.0) - 180.0).abs()
                    }
                    RotaryTravel::Limited { .. } => a
                        .windings
                        .iter()
                        .find(|winding| winding.joint == name)
                        .zip(b.windings.iter().find(|winding| winding.joint == name))
                        .and_then(|(from, to)| {
                            let ((from_min, from_max), (to_min, to_max)) =
                                from.turns.zip(to.turns)?;
                            let delta = to.degrees - from.degrees;
                            let turns = (-delta / 360.0)
                                .round()
                                .clamp(to_min - from_max, to_max - from_min);
                            Some((delta + turns * 360.0).abs())
                        })
                        .unwrap_or(difference.abs()),
                }
                .to_radians()
            })
            .sum(),
    )
}

fn finish(layers: &[Layer], start: usize, run: &mut Vec<Scores>, result: &mut AccessiblePass) {
    let Some(last) = run.last() else {
        return;
    };
    let Some(mut node) = last
        .iter()
        .enumerate()
        .filter_map(|(index, score)| score.as_ref().map(|score| (index, score.cost)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index)
    else {
        return;
    };
    let end = start + run.len();
    let mut axes = Vec::with_capacity(run.len());
    for (layer, scores) in layers[start..end].iter().zip(run.drain(..)).rev() {
        axes.push(layer.nodes[node].axis);
        if let Some(score) = &scores[node] {
            node = score.predecessor;
        }
    }
    axes.reverse();
    result.pieces.push(AccessiblePiece {
        samples: start..end,
        axes,
    });
}
