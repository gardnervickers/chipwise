//! Stock, time, crest, and validation observations with canonical provenance.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_geom::{
    FaceId, MeshSubset, Point3, SurfaceSample, sample_surface,
    tolerance::{ToleranceBudget, ToleranceUse},
};
use chipwise_sim::{
    stock::{DeviationScope, RegionKind, Simulation},
    tool::Component,
};
use chipwise_toolpath::{Span, ValidateOptions, ValidationError};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    Case, Error,
    benchmark::{CycleTimeModel, PostedMotion},
    case::{geom_error, stock_volume},
    cusp::{self, CuspMetrics},
    gate::{Location, Measurement, measure_expectations},
    sweep::{Motion, Sweep, simulate},
};

/// Serialized L1 failure and its canonical source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidationFinding {
    /// Toolpath validator diagnostic.
    pub error: ValidationError,
    /// Operation and source indices known to the validator.
    pub location: Location,
}

/// Run L1 with each operation's assembly reach as the angular spacing lever.
pub fn validate(case: &Case) -> Result<Vec<ValidationFinding>, Error> {
    case.check_inputs()?;
    let budget = match case.validation_budget {
        Some(budget) => budget,
        None => ToleranceBudget::finishing()
            .scaled_to(case.tolerance_mm)
            .map_err(|err| Error::Invalid(err.to_string()))?,
    };
    let mut findings = Vec::new();
    for op in &case.operations {
        let tool = case
            .tool(&op.path.tool.0)
            .ok_or_else(|| Error::Invalid(format!("Tool {} is missing", op.path.tool.0)))?;
        let options = ValidateOptions {
            budget,
            axis_lever: tool.assembly()?.reach(),
            ..ValidateOptions::default()
        };
        if let Err(errors) = op.path.validate(&options) {
            findings.extend(errors.into_iter().map(|error| ValidationFinding {
                location: Location {
                    op_id: Some(op.path.op.0.clone()),
                    span: error.span,
                    item: error.item,
                    point_mm: error.location,
                },
                error,
            }));
        }
    }
    Ok(findings)
}

/// Category of volumetric or fixture evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollisionKind {
    /// Non-cutting shaft or neck touched stock.
    Shank,
    /// Holder touched stock.
    Holder,
    /// Cutter intersected stock on a clearance-intent move.
    RapidThroughStock,
    /// Whole assembly touched a fixture or clearance could not be certified.
    Fixture,
    /// Non-cutting assembly touched the finished part or clearance could not be certified.
    Part,
    /// A machine body and another component failed the posted clearance check.
    MachineBody,
}

/// Collision evidence from the stock or fixture oracle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Collision {
    /// Collision category.
    pub kind: CollisionKind,
    /// Cutter, shank, holder, or another named component.
    pub component: String,
    /// The witness occurred on a clearance-intent move.
    pub rapid: bool,
    /// Name of the opposing fixture or component, when the oracle identifies both.
    pub fixture: Option<String>,
    /// True if a machine-body sweep could not certify separation at its refinement limit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unresolved: bool,
    /// Nominal program time of the witness, in seconds.
    pub time_s: f64,
    /// One-based index in the replay origin table.
    pub line: usize,
    /// Part-frame witness and canonical indices.
    pub location: Location,
    /// Volume of affected stock. Fixture contacts have no stock volume.
    pub volume_mm3: Option<f64>,
}

/// A contiguous stock error returned by the simulator.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Region {
    /// Whether the region is missing or excess stock.
    pub gouge: bool,
    /// Cell bounds in part-frame mm.
    pub bounds_mm: [Point3; 2],
    /// Error at the deepest voxel centre in mm.
    pub max_mm: f64,
    /// Native voxel volume in mm³.
    pub volume_mm3: f64,
    /// Program time of the witness in seconds.
    pub time_s: f64,
    /// One-based replay origin, absent for excess stock.
    pub line: Option<usize>,
    /// Deepest voxel and its source when known.
    pub location: Location,
}

/// Deviation from the target mesh and operation allowance.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Deviation {
    /// Maximum voxel-centre gouge in mm.
    pub gouge_max_mm: f64,
    /// Volume classified as gouged in mm³.
    pub gouge_volume_mm3: f64,
    /// Maximum positive excess beyond the allowance in mm.
    pub leftover_max_mm: f64,
    /// Area-weighted p95 positive excess beyond the allowance in mm.
    pub leftover_p95_mm: f64,
    /// Area-weighted mean positive excess beyond the allowance in mm, when enabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leftover_mean_mm: Option<f64>,
    /// Volume of leftover cells above the allowance in mm³.
    pub leftover_volume_mm3: f64,
    /// Worst scoped leftover witness, if any.
    pub leftover_location: Option<Location>,
}

/// Operation-specific stock observations.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OperationMetrics {
    /// Intended stock above the part, in mm.
    pub allowance_mm: f64,
    /// All-face deviation immediately after the operation.
    pub deviation: Deviation,
    /// Same measurement restricted to the operation's named face sets.
    pub faces: BTreeMap<String, Deviation>,
    /// Collisions attributed to this operation.
    pub collision_count: usize,
    /// Elapsed time between first and last move of this operation, in seconds.
    pub motion_window_s: f64,
}

/// Stable oracle measurements. Wall-clock fields live in the report timing object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    /// Maximum gouge from the final target, in mm.
    pub gouge_max_mm: f64,
    /// Volume gouged from the final target, in mm³.
    pub gouge_volume_mm3: f64,
    /// Source of the maximum gouge, where available.
    pub gouge_location: Option<Location>,
    /// Maximum excess from the final target without an operation allowance, in mm.
    pub leftover_max_mm: f64,
    /// Area-weighted p95 final excess from the target, in mm.
    pub leftover_p95_mm: f64,
    /// Volume of excess final stock, in mm³.
    pub leftover_volume_mm3: f64,
    /// Final-stock deviations by named face set, before operation allowances.
    pub faces: BTreeMap<String, Deviation>,
    /// Operation checkpoints and allowances by stable operation ID.
    pub per_operation: BTreeMap<String, OperationMetrics>,
    /// Inter-pass crest measurements by named face set.
    pub cusp_height_mm: BTreeMap<String, CuspMetrics>,
    /// Stock, fixture and machine-body collisions in program order.
    pub collisions: Vec<Collision>,
    /// Connected voxel regions and the source of each worst witness.
    pub regions: Vec<Region>,
    /// Maximum angular engagement, unavailable until WP-13.
    pub engagement_max_deg: Option<f64>,
    /// p95 angular engagement, unavailable until WP-13.
    pub engagement_p95_deg: Option<f64>,
    /// Maximum axial engagement, unavailable until WP-13.
    pub axial_engagement_max_mm: Option<f64>,
    /// Cutting-feed time without removal. Unavailable until per-move material
    /// removal can be reported; isolated occupancy probes cannot establish it.
    pub air_cut_fraction: Option<f64>,
    /// Analytic initial stock less integrated dexel volume, in mm³.
    pub removed_volume_mm3: f64,
    /// Achievable duration at L4, or nominal duration at L3, including event gaps, in seconds.
    pub cycle_time_s: f64,
    /// Canonical L3 duration in seconds, shown alongside the achievable L4 time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nominal_cycle_time_s: Option<f64>,
    /// Achievable duration divided by nonzero nominal duration, available at L4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycle_time_ratio: Option<f64>,
    /// Modeled jerk-limited duration in seconds for L4 spline paths or when
    /// selected by a benchmark. Absent when the estimate is unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycle_time_jerk_s: Option<f64>,
    /// Maximum angular rate in deg/s, of the part-frame tool axis at L3 or a
    /// physical rotary joint at L4.
    pub rotary_rate_max: f64,
    /// Posted smoothness and rewind observations for benchmark cases at L4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub posted_motion: Option<PostedMotion>,
    /// Minimum joint limit margin, unavailable for part-frame L3.
    pub joint_limit_margin: Option<f64>,
    /// Maximum absolute unwrapped rotary commands by joint, in degrees, at L4.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub max_winding_deg: BTreeMap<String, f64>,
    /// Number of joint velocity warnings from the independent decoder at L4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joint_velocity_warnings: Option<usize>,
    /// Recorded canonical stage error by operation.
    pub tolerance_used: BTreeMap<String, ToleranceUse>,
    /// Optional strategy-supplied point count.
    pub point_count: Option<usize>,
    /// Explicitly emitted replay segment count, separate from planner count.
    pub sweep_move_count: usize,
    /// Requested dexel spacing upper bound in mm.
    pub sim_spacing_mm: f64,
    /// L1 diagnostics. A valid replay has an empty list.
    pub validation: Vec<ValidationFinding>,
    /// Analytic observations by expectation name.
    pub expectations: BTreeMap<String, Measurement>,
}

struct Scope<'a> {
    ids: Option<&'a BTreeSet<usize>>,
    samples: &'a [SurfaceSample],
    operation: Option<(usize, &'a str, f64)>,
    allowance_mm: f64,
    mean: bool,
}

/// Extract the stable observations from an L3 or L4 replay.
pub fn measure(
    case: &Case,
    sweep: &Sweep,
    spacing_mm: f64,
    point_count: Option<usize>,
) -> Result<Metrics, Error> {
    if !spacing_mm.is_finite() || spacing_mm <= 0.0 {
        return Err(Error::Invalid(
            "metrics need a finite positive spacing".into(),
        ));
    }
    let sim = &sweep.simulation;
    let probe_pitch = spacing_mm.max(0.35);
    let benchmark = case.benchmark.is_some();
    let report_jerk = case
        .benchmark
        .is_some_and(|limits| limits.cycle_time_model == CycleTimeModel::JerkLimited)
        || case.operations.iter().any(|operation| {
            operation
                .path
                .spans
                .iter()
                .any(|span| matches!(span, Span::Spline { .. }))
        });
    let whole_samples = samples(&case.part, probe_pitch)?;
    let whole = deviation(
        sweep,
        sim,
        Scope {
            ids: None,
            samples: &whole_samples,
            operation: None,
            allowance_mm: 0.0,
            mean: false,
        },
    )?;
    let mut face_inputs = BTreeMap::new();
    for (name, faces) in &case.face_sets {
        let mesh = MeshSubset {
            triangles: case
                .part
                .face_of()
                .iter()
                .enumerate()
                .filter(|(_, face)| faces.contains(face))
                .map(|(i, _)| i as u32)
                .collect(),
        }
        .materialize(&case.part)
        .map_err(geom_error)?;
        face_inputs.insert(
            name.as_str(),
            (face_ids(faces), samples(&mesh, probe_pitch)?),
        );
    }
    let mut faces = BTreeMap::new();
    for (&name, (ids, samples)) in &face_inputs {
        faces.insert(
            name.to_owned(),
            deviation(
                sweep,
                sim,
                Scope {
                    ids: Some(ids),
                    samples,
                    operation: None,
                    allowance_mm: 0.0,
                    mean: benchmark,
                },
            )?,
        );
    }
    let collisions = collect_collisions(sweep);
    let regions = collect_regions(sweep);
    let gouge_location = regions
        .iter()
        .filter(|r| r.gouge)
        .max_by(|a, b| a.max_mm.total_cmp(&b.max_mm))
        .map(|r| r.location.clone());
    let mut per_operation = BTreeMap::new();
    let mut tolerance_used = BTreeMap::new();
    let mut alternate = BTreeMap::new();
    for (index, op) in case.operations.iter().enumerate() {
        let id = &op.path.op.0;
        let mut moves = sweep.motion.moves.iter().filter(|m| m.op == Some(index));
        let first = moves
            .next()
            .ok_or_else(|| Error::Invalid(format!("Operation {id} has no replay motion")))?;
        let end_s = moves.next_back().unwrap_or(first).t1;
        let operation = Some((index, id.as_str(), end_s));
        let allowance = op.allowance_mm;
        // With only one operation and all removal attributed to it, the
        // zero-allowance checkpoint is exactly the final stock measurement.
        let reuse_final = allowance == 0.0
            && case.operations.len() == 1
            && sweep
                .motion
                .moves
                .iter()
                .all(|movement| movement.op == Some(index));
        let volume_sim = if allowance == 0.0 {
            sim
        } else {
            let key = allowance.to_bits();
            match alternate.entry(key) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    // This alternate replay supplies only leftover volume,
                    // which is independent of authorized removal.
                    entry.insert(simulate(
                        case,
                        &sweep.motion,
                        spacing_mm,
                        allowance,
                        sweep.incoming.as_deref(),
                        None,
                    )?)
                }
            }
        };
        let checkpoint =
            |final_deviation: &Deviation, ids, samples, mean| -> Result<Deviation, Error> {
                if reuse_final {
                    let mut observed = final_deviation.clone();
                    if let Some(location) = &mut observed.leftover_location {
                        location.op_id = Some(id.clone());
                    }
                    return Ok(observed);
                }
                deviation(
                    sweep,
                    volume_sim,
                    Scope {
                        ids,
                        samples,
                        operation,
                        allowance_mm: allowance,
                        mean,
                    },
                )
            };
        let mut op_faces = BTreeMap::new();
        for name in &op.target_faces {
            let (ids, samples) = face_inputs
                .get(name.as_str())
                .ok_or_else(|| Error::Invalid(format!("Unknown operation face set {name}")))?;
            op_faces.insert(
                name.clone(),
                checkpoint(&faces[name], Some(ids), samples, benchmark)?,
            );
        }
        per_operation.insert(
            id.clone(),
            OperationMetrics {
                allowance_mm: allowance,
                deviation: checkpoint(&whole, None, &whole_samples, false)?,
                faces: op_faces,
                collision_count: collisions
                    .iter()
                    .filter(|c| c.location.op_id.as_ref() == Some(id))
                    .count(),
                motion_window_s: end_s - first.t0,
            },
        );
        tolerance_used.insert(id.clone(), op.path.tolerance);
    }
    let cycle_time_s = sweep.motion.cycle_time_s;
    let nominal_cycle_time_s = sweep
        .motion
        .posted_motion
        .as_ref()
        .map(|_| crate::sweep::motion(case, crate::sweep::Level::L3).map(|m| m.cycle_time_s))
        .transpose()?;
    let mut metrics = Metrics {
        gouge_max_mm: whole.gouge_max_mm,
        gouge_volume_mm3: whole.gouge_volume_mm3,
        gouge_location,
        leftover_max_mm: whole.leftover_max_mm,
        leftover_p95_mm: whole.leftover_p95_mm,
        leftover_volume_mm3: whole.leftover_volume_mm3,
        faces,
        per_operation,
        cusp_height_mm: cusp::measure(case, sim, spacing_mm)?,
        collisions,
        regions,
        engagement_max_deg: None,
        engagement_p95_deg: None,
        axial_engagement_max_mm: None,
        air_cut_fraction: None,
        joint_limit_margin: sweep.motion.joint_limit_margin,
        removed_volume_mm3: stock_volume(case.stock) - sim.summary.remaining_mm3,
        cycle_time_s,
        nominal_cycle_time_s,
        cycle_time_ratio: nominal_cycle_time_s
            .filter(|nominal| *nominal > 0.0)
            .map(|nominal| cycle_time_s / nominal),
        cycle_time_jerk_s: sweep.motion.cycle_time_jerk_s.filter(|_| report_jerk),
        rotary_rate_max: sweep.motion.rotary_rate_max,
        max_winding_deg: sweep.motion.max_winding_deg.clone(),
        joint_velocity_warnings: sweep.motion.joint_velocity_warnings,
        posted_motion: if benchmark {
            sweep.motion.posted_motion.clone()
        } else {
            None
        },
        tolerance_used,
        point_count,
        sweep_move_count: sweep.motion.moves.len(),
        sim_spacing_mm: spacing_mm,
        validation: Vec::new(),
        expectations: BTreeMap::new(),
    };
    metrics.expectations = measure_expectations(case, &metrics, sweep)?;
    Ok(metrics)
}

fn face_ids(ids: &BTreeSet<FaceId>) -> BTreeSet<usize> {
    ids.iter().map(|id| id.0 as usize).collect()
}

fn samples(mesh: &chipwise_geom::TriMesh, pitch: f64) -> Result<Vec<SurfaceSample>, Error> {
    // Density is capped for imported tessellations. Sampling remains uniform in
    // cumulative triangle area across the whole requested scope.
    let area: f64 = (0..mesh.triangles().len() as u32)
        .filter_map(|i| mesh.triangle_area(i))
        .sum();
    sample_surface(mesh, pitch.max((area / 12_000.0).sqrt()), 0x5eed).map_err(geom_error)
}

fn deviation(sweep: &Sweep, volume_sim: &Simulation, scope: Scope<'_>) -> Result<Deviation, Error> {
    let sim = &sweep.simulation;
    let op = scope.operation.map(|(index, _, _)| index);
    let simulator_scope = DeviationScope {
        operation: op,
        faces: scope.ids,
    };
    let raw = sim
        .deviation_metrics(simulator_scope)
        .map_err(Error::Oracle)?;
    let leftover_volume_mm3 = if scope.allowance_mm == 0.0 {
        raw.leftover_volume_mm3
    } else {
        volume_sim
            .deviation_metrics(simulator_scope)
            .map_err(Error::Oracle)?
            .leftover_volume_mm3
    };
    let leftover_max_mm = (raw.leftover_max_mm - scope.allowance_mm).max(0.0);
    let after_last = scope.operation.is_none_or(|(index, _, _)| {
        sweep
            .motion
            .moves
            .last()
            .is_some_and(|m| m.op == Some(index))
    });
    let pitch = sim
        .sampling_grid()
        .pitch
        .into_iter()
        .reduce(f64::max)
        .unwrap_or(0.0);
    let limit = raw.leftover_max_mm + raw.gouge_max_mm + 3.0 * pitch;
    let time = scope.operation.map_or(f64::INFINITY, |(_, _, time)| time);
    let heights = scope
        .samples
        .par_iter()
        .map(|sample| {
            if after_last {
                cusp::normal_height(sim, sample.point, sample.normal, limit)
            } else {
                Ok(checkpoint_height(sim, sample, time, limit, pitch))
            }
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let mut ordered: Vec<_> = heights
        .iter()
        .map(|height| (height - scope.allowance_mm).max(0.0))
        .collect();
    ordered.sort_by(f64::total_cmp);
    let rank = (ordered.len() * 95).div_ceil(100).saturating_sub(1);
    let leftover_p95_mm = ordered.get(rank).copied().unwrap_or(0.0);
    let leftover_mean_mm = (scope.mean && !ordered.is_empty())
        .then(|| ordered.iter().sum::<f64>() / ordered.len() as f64);
    let mut location = None;
    if leftover_max_mm > 0.0 {
        if after_last {
            // The replay already grouped the unfiltered final stock. A face
            // scope or allowance can change which voxels connect.
            let review;
            let regions = if scope.ids.is_none() && scope.allowance_mm == 0.0 {
                &sim.regions
            } else {
                let keep = |_, nearest: &chipwise_sim::part::SurfaceHit| {
                    scope.ids.is_none_or(|ids| ids.contains(&nearest.face))
                        && nearest.distance > scope.allowance_mm
                };
                review = sim
                    .leftover_review_where(
                        keep,
                        |_, _| false,
                        &std::sync::atomic::AtomicBool::new(false),
                    )
                    .map_err(Error::Oracle)?;
                &review.regions
            };
            location = regions
                .iter()
                .filter(|r| r.kind == RegionKind::Leftover)
                .max_by(|a, b| a.max_mm.total_cmp(&b.max_mm))
                .map(|r| Location::at(Point3::from_array(r.location)));
        } else if let Some((i, height)) =
            heights.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))
            && *height > scope.allowance_mm
        {
            let sample = &scope.samples[i];
            location = Some(Location::at(sample.point + sample.normal.get() * *height));
        }
    }
    if let Some((_, id, _)) = scope.operation {
        location = location.map(|loc| loc.with_operation(id));
    }
    Ok(Deviation {
        gouge_max_mm: raw.gouge_max_mm,
        gouge_volume_mm3: raw.gouge_volume_mm3,
        leftover_max_mm,
        leftover_volume_mm3,
        leftover_p95_mm,
        leftover_mean_mm,
        leftover_location: location,
    })
}

fn checkpoint_height(
    sim: &Simulation,
    sample: &SurfaceSample,
    time: f64,
    reach: f64,
    pitch: f64,
) -> f64 {
    let occupied = |height: f64| {
        sim.contains(
            (sample.point + sample.normal.get() * height).to_array(),
            time,
        )
    };
    let steps = (reach / (pitch * 0.5)).ceil().clamp(1.0, 8192.0) as usize;
    let mut current = -reach;
    let mut was_occupied = occupied(current);
    let mut result = -reach;
    for index in 1..=steps * 2 {
        let next = -reach + reach * index as f64 / steps as f64;
        let is_occupied = occupied(next);
        if was_occupied && !is_occupied {
            let (mut lo, mut hi) = (current, next);
            for _ in 0..12 {
                let mid = lo.midpoint(hi);
                if occupied(mid) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            result = lo.midpoint(hi);
            if result >= 0.0 {
                break;
            }
        }
        if next >= 0.0 && !was_occupied && !is_occupied {
            break;
        }
        current = next;
        was_occupied = is_occupied;
        if index == steps * 2 && is_occupied {
            result = reach;
        }
    }
    result
}

fn location(motion: &Motion, line: usize, point: Point3) -> Location {
    motion.origin(line).map_or_else(
        || Location::at(point),
        |source| Location::from_origin(source, point),
    )
}

fn collect_collisions(sweep: &Sweep) -> Vec<Collision> {
    let rapid = |line: usize| {
        sweep
            .motion
            .origin(line)
            .is_some_and(|source| !source.kind.is_cutting())
    };
    let mut result: Vec<_> = sweep
        .simulation
        .collisions
        .iter()
        .map(|collision| {
            let (kind, component) = match collision.component {
                Component::Cutter => (CollisionKind::RapidThroughStock, "cutter"),
                Component::Shank => (CollisionKind::Shank, "shank"),
                Component::Holder => (CollisionKind::Holder, "holder"),
            };
            Collision {
                kind,
                component: component.into(),
                rapid: rapid(collision.line),
                fixture: None,
                unresolved: false,
                time_s: collision.t,
                line: collision.line,
                location: location(
                    &sweep.motion,
                    collision.line,
                    Point3::from_array(collision.location),
                ),
                volume_mm3: Some(collision.volume_mm3),
            }
        })
        .collect();
    result.extend(sweep.fixture_collisions.iter().map(|collision| Collision {
        kind: CollisionKind::Fixture,
        component: collision.component.clone(),
        rapid: rapid(collision.line),
        fixture: Some(collision.fixture.clone()),
        unresolved: false,
        time_s: collision.time_s,
        line: collision.line,
        location: location(&sweep.motion, collision.line, collision.point_mm),
        volume_mm3: None,
    }));
    result.extend(sweep.part_collisions.iter().map(|collision| Collision {
        kind: CollisionKind::Part,
        component: collision.component.clone(),
        rapid: rapid(collision.line),
        fixture: None,
        unresolved: false,
        time_s: collision.time_s,
        line: collision.line,
        location: location(&sweep.motion, collision.line, collision.point_mm),
        volume_mm3: None,
    }));
    result.extend(sweep.machine_collision.iter().map(|collision| Collision {
        kind: CollisionKind::MachineBody,
        component: collision.first.clone(),
        rapid: rapid(collision.line),
        fixture: Some(collision.second.clone()),
        unresolved: collision.unresolved,
        time_s: collision.time_s,
        line: collision.line,
        location: location(&sweep.motion, collision.line, collision.point_mm),
        volume_mm3: None,
    }));
    result.sort_by(|a, b| {
        a.time_s
            .total_cmp(&b.time_s)
            .then(a.line.cmp(&b.line))
            .then(a.component.cmp(&b.component))
    });
    result
}

fn collect_regions(sweep: &Sweep) -> Vec<Region> {
    sweep
        .simulation
        .regions
        .iter()
        .map(|region| Region {
            gouge: region.kind == RegionKind::Gouge,
            bounds_mm: [region.min, region.max].map(Point3::from_array),
            max_mm: region.max_mm,
            volume_mm3: region.volume_mm3,
            time_s: region.t,
            line: (region.line != 0).then_some(region.line),
            location: location(
                &sweep.motion,
                region.line,
                Point3::from_array(region.location),
            ),
        })
        .collect()
}
