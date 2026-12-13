use chipwise_cutter::{Assembly, ComponentKind, Cutter, Profile, SegmentRole};
use chipwise_geom::{FaceId, Point3};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::{
    extended,
    narrow::{self, OpenProbe, Precision, Separation, Witness},
    removal, removal_cylinder,
    scene::{ClearanceScene, Obstacle, ObstacleKind},
    solid::{
        Exclusion, Feature, MAX_COORDINATE, PlacedTool, Prepared, Solid, prepare_assembly,
        prepare_cutting,
    },
    support::{ContactError, ToolPose, invalid},
    threshold,
};

/// Tool geometry with surfaces usable by the gouge query.
pub trait GougeTool: Sync {
    /// Profile in tool coordinates with its cutting roles marked.
    fn cutting_profile(&self) -> &Profile;
}

impl GougeTool for Cutter {
    fn cutting_profile(&self) -> &Profile {
        self.profile()
    }
}

impl GougeTool for Assembly {
    fn cutting_profile(&self) -> &Profile {
        self.profile()
    }
}

/// A sample of signed distance between one tool component and an obstacle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Contact {
    /// Name supplied when the obstacle was registered.
    pub obstacle_name: String,
    /// Classification supplied when the obstacle was registered.
    pub obstacle_kind: ObstacleKind,
    /// Component that supplied the tool witness.
    pub tool_component: ComponentKind,
    /// Whether the component surface is cutting or non-cutting.
    pub surface_class: SegmentRole,
    /// Boundary witness on the obstacle, in the part frame.
    pub witness_part_point: Point3,
    /// Tool witness in the part frame. May be an interior point for burial.
    pub witness_tool_point: Point3,
    /// Obstacle face that supplied the witness, if available.
    pub face_id: Option<FaceId>,
    /// Sampled signed distance before subtracting clearance or allowance.
    pub distance: f64,
    /// Sampled signed distance less the applicable clearance or allowance.
    #[serde(with = "extended")]
    pub margin: f64,
    /// The witness was a tool point inside the obstacle.
    pub buried: bool,
}

impl Contact {
    /// Clearance or allowance debited from the signed distance, in mm.
    /// An unbounded margin does not supply a finite threshold.
    pub fn required_clearance_mm(&self) -> Option<f64> {
        let required = self.distance - self.margin;
        required.is_finite().then_some(required)
    }
}

/// Cutting surfaces checked against the finished part and its allowance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GougeReport {
    /// Sampled minimum signed distance minus allowance, or positive infinity.
    #[serde(with = "extended")]
    pub min_distance: f64,
    /// Certified lower bound on the same distance.
    #[serde(with = "extended")]
    pub lower_bound: f64,
    /// The lower bound falls below the allowed penetration of `tol` mm.
    pub gouging: bool,
    /// Witnessed depth below allowance, without subtracting the query tolerance.
    pub depth: f64,
    /// Witness on the part boundary, if one was found.
    pub witness_part_point: Option<Point3>,
    /// Witness on or in the cutter, in the part frame.
    pub witness_tool_point: Option<Point3>,
    /// Face associated with the reported witness, if available.
    pub face_id: Option<FaceId>,
    /// Depth came from a probe inside the part. It is a lower bound on penetration.
    pub buried: bool,
}

/// Clearance against one obstacle over the relevant tool surfaces.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ObstacleClearance {
    /// Name supplied when the obstacle was registered.
    pub obstacle_name: String,
    /// Rule applied to the obstacle.
    pub obstacle_kind: ObstacleKind,
    /// Smallest sampled distance less required clearance, or positive infinity.
    #[serde(with = "extended")]
    pub min_margin: f64,
    /// Certified lower bound on the same margin.
    #[serde(with = "extended")]
    pub lower_bound: f64,
    /// Witness with the smallest sampled margin, if any surface was queried.
    pub worst: Option<Contact>,
}

/// Collision clearance at a pose. Cutting against the part is covered by [gouge].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClearanceReport {
    /// Minimum sampled collision margin, or positive infinity.
    #[serde(with = "extended")]
    pub min_margin: f64,
    /// Certified lower bound on the collision margin.
    #[serde(with = "extended")]
    pub lower_bound: f64,
    /// Every applicable surface is proved to satisfy the required clearance.
    pub ok: bool,
    /// Witness with the smallest sampled margin amongst the evaluated surfaces.
    pub worst: Option<Contact>,
    /// Reports in scene insertion order, including any partially checked obstacle.
    pub per_obstacle: Vec<ObstacleClearance>,
    /// All surfaces were evaluated. Early exits mark the report incomplete.
    pub complete: bool,
}

/// Options for a single collision query.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClearanceOptions {
    /// Stop as soon as a witness proves a clearance violation.
    pub stop_at_first_violation: bool,
    /// Stop scanning an obstacle once a witness is below its required
    /// clearance plus the motion margin. Whether a margin is violated stays
    /// the same, but reported margins and lower bounds can be less refined.
    pub stop_at_margin_witness: bool,
}

/// Both checks needed before accepting a tool pose against the scene.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PoseReport {
    /// Collision clearances.
    pub clearance: ClearanceReport,
    /// Cutting contact with the finished part.
    pub gouge: GougeReport,
}

/// Checks the exposed cutting surfaces of a cutter or an assembly at a pose.
pub fn gouge(
    scene: &ClearanceScene<'_>,
    tool: &dyn GougeTool,
    pose: ToolPose,
    tol: f64,
) -> Result<GougeReport, ContactError> {
    let solids = prepare_cutting(tool.cutting_profile())?;
    query(scene, &solids, pose, tol, Query::Gouge).map(|result| result.gouge)
}

/// Parallel gouge checks in input order, using the same prepared tool geometry.
pub fn gouge_batch(
    scene: &ClearanceScene<'_>,
    tool: &dyn GougeTool,
    poses: &[ToolPose],
    tol: f64,
) -> Vec<Result<GougeReport, ContactError>> {
    let solids = prepare_cutting(tool.cutting_profile());
    poses
        .par_iter()
        .map(|&pose| {
            let solids = solids.as_ref().map_err(Clone::clone)?;
            query(scene, solids, pose, tol, Query::Gouge).map(|result| result.gouge)
        })
        .collect()
}

/// Checks collision clearance for an assembly at a pose.
pub fn clearance(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    pose: ToolPose,
    tol: f64,
) -> Result<ClearanceReport, ContactError> {
    clearance_with_options(scene, assembly, pose, tol, ClearanceOptions::default())
}

/// Checks collision clearance with an optional early exit.
pub fn clearance_with_options(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    pose: ToolPose,
    tol: f64,
    options: ClearanceOptions,
) -> Result<ClearanceReport, ContactError> {
    let solids = prepare_assembly(assembly)?;
    query(scene, &solids, pose, tol, Query::Collision(options)).map(|result| result.clearance)
}

/// Parallel collision checks in input order, using the same prepared assembly.
pub fn clearance_batch(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    poses: &[ToolPose],
    tol: f64,
) -> Vec<Result<ClearanceReport, ContactError>> {
    let solids = prepare_assembly(assembly);
    poses
        .par_iter()
        .map(|&pose| {
            let solids = solids.as_ref().map_err(Clone::clone)?;
            query(
                scene,
                solids,
                pose,
                tol,
                Query::Collision(ClearanceOptions::default()),
            )
            .map(|result| result.clearance)
        })
        .collect()
}

#[derive(Clone, Copy)]
pub(super) enum Query {
    Gouge,
    Collision(ClearanceOptions),
    All,
    Access(Exclusion),
}

impl Query {
    pub(super) fn solids(self, tool: &Prepared, kind: ObstacleKind) -> [(&[Solid], bool); 2] {
        let cutting = if matches!(kind, ObstacleKind::Part) && !matches!(self, Self::Collision(_)) {
            tool.cutting.as_slice()
        } else {
            &[]
        };
        let collision = if matches!(self, Self::Gouge) {
            &[]
        } else {
            match kind {
                ObstacleKind::Part | ObstacleKind::Stock => tool.non_cutting.as_slice(),
                ObstacleKind::Fixture | ObstacleKind::Machine => tool.full.as_slice(),
            }
        };
        [(cutting, true), (collision, false)]
    }
}

struct Summary {
    lower: f64,
    worst: Option<Contact>,
}

impl Default for Summary {
    fn default() -> Self {
        Self {
            lower: f64::INFINITY,
            worst: None,
        }
    }
}

impl Summary {
    fn upper(&self) -> f64 {
        self.worst
            .as_ref()
            .map_or(f64::INFINITY, |contact| contact.margin)
    }

    fn record(&mut self, lower: f64, contact: Option<Contact>) {
        self.lower = self.lower.min(lower);
        if let Some(contact) = contact
            && contact.margin < self.upper()
        {
            self.worst = Some(contact);
        }
    }
}

#[derive(Clone)]
pub(super) struct Certificate {
    pub continuous_lower: f64,
    pub legacy_lower_range: [f64; 2],
    pub open_probes: Vec<OpenProbe>,
}

pub(super) struct Evaluated {
    pub clearance: ClearanceReport,
    pub gouge: GougeReport,
    pub certificate: Certificate,
    pub blocker: Option<Contact>,
}

impl Evaluated {
    pub fn report(self) -> PoseReport {
        PoseReport {
            clearance: self.clearance,
            gouge: self.gouge,
        }
    }
}

pub(super) fn validate_pose(pose: ToolPose, tol: f64) -> Result<(), ContactError> {
    if !pose.tip.is_finite() || pose.tip.abs().max_element() > MAX_COORDINATE {
        return Err(invalid(
            pose.tip,
            "Supply a finite programmed tool tip within the supported coordinate range",
        ));
    }
    if !tol.is_finite() || tol <= 0.0 {
        return Err(invalid(
            pose.tip,
            "Supply a finite, positive clearance tolerance",
        ));
    }
    Ok(())
}

pub(super) fn query(
    scene: &ClearanceScene<'_>,
    tool: &Prepared,
    pose: ToolPose,
    tol: f64,
    mode: Query,
) -> Result<Evaluated, ContactError> {
    evaluate(scene, tool, pose, tol, mode, None, threshold::enabled())
}

pub(super) fn intersects_convex_removal(
    scene: &ClearanceScene<'_>,
    placed: &PlacedTool,
    solid: &Solid,
    tolerance: f64,
) -> bool {
    if scene.authorized_removal.is_empty() {
        return false;
    }
    let bounds = placed.bounds(solid).expanded(tolerance);
    scene
        .authorized_removal
        .cells()
        .any(|cell| cell.bounds().intersects(&bounds))
}

pub(super) fn evaluate(
    scene: &ClearanceScene<'_>,
    tool: &Prepared,
    pose: ToolPose,
    tol: f64,
    mode: Query,
    motion_margin: Option<f64>,
    cartesian: bool,
) -> Result<Evaluated, ContactError> {
    evaluate_until(scene, tool, pose, tol, mode, motion_margin, cartesian, None)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn evaluate_until(
    scene: &ClearanceScene<'_>,
    tool: &Prepared,
    pose: ToolPose,
    tol: f64,
    mode: Query,
    motion_margin: Option<f64>,
    cartesian: bool,
    canceled: Option<&std::sync::atomic::AtomicBool>,
) -> Result<Evaluated, ContactError> {
    #[cfg(test)]
    super::profile::count_pose();
    validate_pose(pose, tol)?;
    let placed = PlacedTool::new(pose);
    let mut collision = Summary::default();
    let mut cutting = Summary::default();
    let mut blocker_bound = f64::INFINITY;
    let mut blocker = None;
    let mut per_obstacle = Vec::new();
    let mut certificate = Certificate {
        continuous_lower: f64::INFINITY,
        legacy_lower_range: [f64::INFINITY; 2],
        open_probes: Vec::new(),
    };
    let mut complete = true;
    let simd = scene.backend() == crate::ContactBackend::Simd;
    for obstacle in &scene.obstacles {
        let mut summary = Summary::default();
        let source = obstacle.source.as_ref();
        let permits_cut =
            obstacle.kind == ObstacleKind::Part && !scene.removal_cylinders.is_empty();
        let axial = (motion_margin.is_some() || permits_cut)
            .then(|| obstacle.axial_cache.get(source, &placed))
            .flatten();
        let separation = Separation {
            canceled,
            threshold_only: false,
            stop_below_cutoff: false,
            axial: axial.as_ref(),
            cartesian,
            simd,
        };
        for (solid, is_gouge) in mode
            .solids(tool, obstacle.kind)
            .into_iter()
            .flat_map(|(solids, gouge)| solids.iter().map(move |solid| (solid, gouge)))
        {
            let (debit, penetration, exclusion) = if is_gouge {
                let exclusion = if let Query::Access(ball) = mode {
                    Some(ball)
                } else {
                    None
                };
                (obstacle.allowance, tol, exclusion)
            } else {
                (obstacle.required_clearance, 0.0, None)
            };
            let threshold = debit - penetration;
            let precision = Precision {
                tolerance: tol,
                cutoff: threshold + motion_margin.unwrap_or(0.0),
                motion: motion_margin.is_some(),
            };
            let pilot_margin = if !is_gouge {
                removal_cylinder::pilot_margin(&obstacle.pilot_columns, &placed, solid)
            } else {
                f64::NEG_INFINITY
            };
            let overlaps_convex = || intersects_convex_removal(scene, &placed, solid, tol);
            let distance = if pilot_margin >= precision.cutoff {
                narrow::Distance {
                    witness: None,
                    lower: pilot_margin,
                    continuous_lower: pilot_margin,
                    open_probe: None,
                    legacy_lower_range: None,
                }
            } else if is_gouge && exclusion.is_none() && permits_cut {
                let headroom = removal_cylinder::headroom(
                    obstacle,
                    &scene.removal_cylinders,
                    &placed,
                    solid,
                    simd,
                );
                let mut distance = removal_cylinder::distance(
                    source,
                    &placed,
                    solid,
                    precision,
                    separation,
                    &scene.removal_cylinders,
                    &headroom,
                )?;
                if distance.lower < precision.cutoff && overlaps_convex() {
                    let convex = removal::distance(
                        source,
                        &scene.authorized_removal,
                        &placed,
                        solid,
                        precision,
                    );
                    if convex.lower > distance.lower {
                        distance = convex;
                    }
                    // Either proof can certify the original part minus its
                    // subset. An individual failure cannot witness a gouge
                    // in the part minus the union.
                    distance.witness = None;
                }
                distance
            } else if is_gouge && overlaps_convex() {
                removal::distance(source, &scene.authorized_removal, &placed, solid, precision)
            } else {
                let separation = Separation {
                    stop_below_cutoff: !is_gouge
                        && matches!(
                            mode,
                            Query::Collision(ClearanceOptions {
                                stop_at_margin_witness: true,
                                ..
                            })
                        ),
                    ..separation
                };
                narrow::query_distance(source, &placed, solid, exclusion, precision, separation)?
            };
            let lower = distance.lower - debit;
            let sampled = distance
                .witness
                .map(|(point, feature)| contact(point, feature, obstacle, debit));
            if matches!(mode, Query::Access(_)) && lower + penetration < blocker_bound {
                blocker.clone_from(&sampled);
                blocker_bound = lower + penetration;
            }
            if is_gouge {
                cutting.record(lower, sampled);
            } else {
                summary.record(lower, sampled);
                if matches!(
                    mode,
                    Query::Collision(ClearanceOptions {
                        stop_at_first_violation: true,
                        ..
                    })
                ) && summary.upper() < 0.0
                {
                    complete = false;
                    break;
                }
            }
            if motion_margin.is_some() {
                certificate.continuous_lower = certificate
                    .continuous_lower
                    .min(distance.continuous_lower - debit + penetration);
                let range = distance
                    .legacy_lower_range
                    .unwrap_or([distance.continuous_lower; 2]);
                for (bound, value) in certificate.legacy_lower_range.iter_mut().zip(range) {
                    *bound = bound.min(value - debit + penetration);
                }
                if let Some(mut probe) = distance.open_probe {
                    probe.threshold = threshold;
                    certificate.open_probes.push(probe);
                }
            }
        }
        if matches!(mode, Query::Collision(_) | Query::All | Query::Access(_)) {
            per_obstacle.push(ObstacleClearance {
                obstacle_name: obstacle.name.clone(),
                obstacle_kind: obstacle.kind,
                min_margin: summary.upper(),
                lower_bound: summary.lower,
                worst: summary.worst.clone(),
            });
            collision.record(summary.lower, summary.worst);
        }
        if !complete {
            break;
        }
    }
    let closest = cutting.worst.as_ref();
    let min_distance = cutting.upper();
    Ok(Evaluated {
        clearance: ClearanceReport {
            min_margin: collision.upper(),
            lower_bound: if complete {
                collision.lower
            } else {
                f64::NEG_INFINITY
            },
            ok: complete && collision.lower >= 0.0,
            worst: collision.worst,
            per_obstacle,
            complete,
        },
        gouge: GougeReport {
            min_distance,
            lower_bound: cutting.lower,
            gouging: cutting.lower < -tol,
            depth: (-min_distance).max(0.0),
            witness_part_point: closest.map(|c| c.witness_part_point),
            witness_tool_point: closest.map(|c| c.witness_tool_point),
            face_id: closest.and_then(|c| c.face_id),
            buried: closest.is_some_and(|c| c.buried),
        },
        certificate,
        blocker,
    })
}

pub(super) fn contact(
    witness: Witness,
    feature: Feature,
    obstacle: &Obstacle<'_>,
    debit: f64,
) -> Contact {
    Contact {
        obstacle_name: obstacle.name.clone(),
        obstacle_kind: obstacle.kind,
        tool_component: feature.0,
        surface_class: feature.1,
        witness_part_point: witness.obstacle,
        witness_tool_point: witness.tool,
        face_id: witness.face_id,
        distance: witness.distance,
        margin: witness.distance - debit,
        buried: witness.buried,
    }
}
