//! Area-weighted suggestions for fixed-axis operations in one part mounting.

#![deny(missing_docs)]

mod assign;
mod candidates;
mod sample;

use std::{collections::BTreeMap, fmt, time::Instant};

use chipwise_camcore::select::Selection;
use chipwise_contact::{
    ContactError,
    clearance::{ClearanceScene, MapOptions, ObstacleKind, accessibility_map},
};
use chipwise_cutter::Assembly;
use chipwise_geom::{FaceId, Point3, TriMesh, Unit3};
use chipwise_kinematics::{Joints, MachineModel, Setup};
use serde::{Serialize, Serializer};

use crate::indexed::{Index, IndexError, Orientation};
use candidates::{Candidate, Coverage, choose_indexes, rotary_travel};
use sample::{MAX_SURFACE_SAMPLES, SelectedSurface, sample_selected};

/// Search density, angular limits and stopping conditions for a suggestion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoIndexOptions {
    /// Maximum number of distinct fixed-axis operations.
    pub max_indexes: usize,
    /// Minimum newly covered fraction of the selected area per suggestion.
    pub min_gain_fraction: f64,
    /// Largest allowed contact-normal angle, in radians, from zero through π/2.
    pub allowed_normal_angle_rad: f64,
    /// Draw one area stratum per spacing squared, rounded up separately per face.
    /// The search supports at most 8192 samples per request.
    pub sample_spacing_mm: f64,
    /// Maximum radius of unresolved cells, in radians, from 0.5° through 180°.
    pub angular_resolution_rad: f64,
    /// Additional gain required to justify each index after the first, as a fraction of selected area.
    pub additional_index_penalty_fraction: f64,
    /// Contact query tolerance, in millimetres.
    pub tolerance_mm: f64,
    /// Test each orientation with the cutter posed tangent to the surface at
    /// the sample, instead of with its tip on the sample. With the tip on
    /// the sample a tilted cutter cuts into the surface, so only faces
    /// nearly normal to an orientation are ever covered. Tangent contact
    /// covers sloped and curved surfaces at the cost of one clearance query
    /// per sample and orientation inside the allowed angle.
    pub tangent_contact: bool,
}

impl Default for AutoIndexOptions {
    fn default() -> Self {
        Self {
            max_indexes: 5,
            min_gain_fraction: 0.02,
            allowed_normal_angle_rad: std::f64::consts::FRAC_PI_8,
            sample_spacing_mm: 8.0,
            angular_resolution_rad: 12.0_f64.to_radians(),
            additional_index_penalty_fraction: 0.01,
            tolerance_mm: 0.003,
            tangent_contact: false,
        }
    }
}

impl AutoIndexOptions {
    fn validate(self) -> Result<(), AutoIndexError> {
        for (field, valid) in [
            (
                "min_gain_fraction",
                (0.0..=1.0).contains(&self.min_gain_fraction),
            ),
            (
                "allowed_normal_angle_rad",
                (0.0..=std::f64::consts::FRAC_PI_2).contains(&self.allowed_normal_angle_rad),
            ),
            (
                "sample_spacing_mm",
                self.sample_spacing_mm.is_finite() && self.sample_spacing_mm > 0.0,
            ),
            (
                "angular_resolution_rad",
                (0.5_f64.to_radians()..=std::f64::consts::PI)
                    .contains(&self.angular_resolution_rad),
            ),
            (
                "additional_index_penalty_fraction",
                (0.0..=1.0).contains(&self.additional_index_penalty_fraction),
            ),
            (
                "tolerance_mm",
                self.tolerance_mm.is_finite() && self.tolerance_mm > 0.0,
            ),
        ] {
            if !valid {
                return Err(AutoIndexError::InvalidOption(field));
            }
        }
        Ok(())
    }
}

/// A ranked fixed-axis operation and its incremental sampled coverage.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexSuggestion {
    /// Exact fixed orientation in the part frame, accepted by [crate::indexed::resolve].
    pub orientation: Orientation,
    /// Chart and unwrapped rotary joints, using the prior selected index as reference.
    #[serde(serialize_with = "serialize_index")]
    pub index: Index,
    /// Estimated area in square millimetres newly covered by this index.
    pub covered_area_mm2: f64,
    /// Newly covered area as a fraction of the total selected area.
    pub covered_fraction: f64,
    /// Sorted source faces with any newly covered area. A face may appear more than once.
    pub faces: Vec<FaceId>,
}

fn serialize_index<S: Serializer>(index: &Index, serializer: S) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Resolved {
        axis: [f64; 3],
        joints: [f64; 6],
        part_from_index: [f64; 16],
    }
    Resolved {
        axis: index.axis.get().to_array(),
        joints: index.joints,
        part_from_index: index.frame.to_matrix().to_cols_array(),
    }
    .serialize(serializer)
}

/// Reason a sampled region was left out of the fixed-axis suggestions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UncoveredReason {
    /// No machine axis is within the allowed angle of the sample normal.
    NoAdmissibleDirection,
    /// No tested machine axis passed the static accessibility checks for the sample.
    NoCertifiedAccess,
    /// Accessible to a candidate that was excluded by the maximum index count.
    IndexLimit,
    /// Accessible to a candidate whose additional coverage fell below the gain threshold.
    BelowMinimumGain,
}

/// Area with one refusal reason on a source face.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UncoveredArea {
    /// Why the samples could not be covered by the selected indexes.
    pub reason: UncoveredReason,
    /// Estimated uncovered area sharing this reason, in square millimetres.
    pub area_mm2: f64,
    /// An affected sample position in the part frame.
    pub location: Point3,
}

/// Uncovered sampled area for a source face.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UncoveredFace {
    /// Source part face.
    pub face: FaceId,
    /// Estimated total uncovered area of this face in square millimetres.
    pub area_mm2: f64,
    /// Area grouped by the reported reason.
    pub reasons: Vec<UncoveredArea>,
}

/// Deterministic work recorded during the suggestion.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoIndexWork {
    /// Surface samples used to estimate coverage.
    pub surface_samples: usize,
    /// Spherical cells tested by the accessibility map builder.
    pub cells_tested: usize,
    /// Spherical cells subdivided by the map builder.
    pub cells_refined: usize,
    /// Spherical cells pruned by the normal cones.
    pub cells_pruned: usize,
    /// Spherical cells reusing an existing clearance certificate.
    pub cells_reused: usize,
    /// Candidate directions accepted by indexed kinematics.
    pub candidates: usize,
    /// Additional discrete pose queries for normals and machine anchors.
    pub exact_queries: usize,
}

/// Suggestion wall times, which vary with the host and thread count.
#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoIndexTimings {
    /// Time to build the accessibility maps, in milliseconds.
    pub map_ms: f64,
    /// Total suggestion time, including surface sampling and ranking, in milliseconds.
    pub total_ms: f64,
}

/// Ranked fixed-axis suggestions and estimated coverage of the selected surface.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoIndexReport {
    /// Indexes in the order selected by weighted greedy coverage.
    pub suggestions: Vec<IndexSuggestion>,
    /// Selected surface area in square millimetres.
    pub sampled_area_mm2: f64,
    /// Estimated union of the covered area in square millimetres.
    pub covered_area_mm2: f64,
    /// Estimated fraction of the selected area covered by the union of the indexes.
    pub covered_fraction: f64,
    /// Estimated uncovered area in square millimetres.
    pub uncovered_area_mm2: f64,
    /// Uncovered area by source face and reason, sorted by face ID.
    pub uncovered: Vec<UncoveredFace>,
    /// Reproducible work counters.
    pub work: AutoIndexWork,
    /// Wall-clock plan-time measurements.
    pub timings: AutoIndexTimings,
}

/// A fixed-axis suggestion request that could not be evaluated.
#[derive(Debug)]
pub enum AutoIndexError {
    /// One of the numeric suggestion options was outside its supported range.
    InvalidOption(&'static str),
    /// The supplied selection included a constraint that requires an operation chart.
    UnsupportedSelection,
    /// A requested source face was missing from the supplied part.
    UnknownFace(FaceId),
    /// The requested selection has no nondegenerate surface.
    NoSelectedArea,
    /// The scene lacks a part obstacle sourced from the supplied part mesh.
    MissingPartObstacle,
    /// An area or sample count exceeded the representable range.
    Sampling {
        /// Source face being sampled.
        face: FaceId,
        /// A point on the affected face.
        location: Point3,
    },
    /// The requested sampling density exceeds the supported workload.
    SampleLimit {
        /// Source face where the accumulated sample count exceeds the limit.
        face: FaceId,
        /// A point on the affected face.
        location: Point3,
    },
    /// A fixed-pose clearance query failed.
    Contact(ContactError),
    /// The setup or a candidate's physical index could not be evaluated.
    Index {
        /// Source location for a candidate, when available.
        location: Option<Point3>,
        /// Cause reported by indexed kinematics.
        error: IndexError,
    },
}

impl fmt::Display for AutoIndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidOption(field) => write!(f, "Invalid fixed-axis suggestion option {field}"),
            Self::UnsupportedSelection => write!(
                f,
                "Fixed-axis suggestions accept whole-part or face-only selections"
            ),
            Self::UnknownFace(face) => {
                write!(f, "Selected face {} is missing from the part", face.0)
            }
            Self::NoSelectedArea => write!(f, "Select at least one face with surface area"),
            Self::MissingPartObstacle => write!(
                f,
                "Register the part mesh as a part obstacle in the suggestion scene"
            ),
            Self::Sampling { face, location } => write!(
                f,
                "The requested surface sampling exceeds representable limits on face {} at {location}",
                face.0
            ),
            Self::SampleLimit { face, location } => write!(
                f,
                "The suggestion exceeds {MAX_SURFACE_SAMPLES} surface samples at face {} near {location}. Increase the sample spacing or select fewer faces.",
                face.0
            ),
            Self::Contact(error) => error.fmt(f),
            Self::Index { location, error } => {
                error.fmt(f)?;
                if let Some(point) = location {
                    write!(f, " at {point}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for AutoIndexError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Contact(error) => Some(error),
            Self::Index { error, .. } => Some(error),
            _ => None,
        }
    }
}

/// Suggest a short sequence of fixed tool axes for a selected part surface.
///
/// Register the supplied mesh as a part obstacle in `scene` together with
/// any fixtures, stock or other fixed obstacles to include. The target of the
/// face selection does not alter the obstacles. The assembly includes all
/// available cutter, shank, holder and spindle geometry. Directions are
/// resolved against the mounted machine model. Ranking starts from zero
/// rotary reference and uses the previous index's physical winding after that.
///
/// Coverage is an area-weighted estimate from certified static poses at
/// sampled surface positions. A strategy must still locate contact, plan
/// entries and links, and certify the resulting operation and machine motion.
pub fn suggest(
    part: &TriMesh,
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    machine: &MachineModel,
    setup: &Setup,
    selection: &Selection,
    options: &AutoIndexOptions,
) -> Result<AutoIndexReport, AutoIndexError> {
    evaluate(part, scene, assembly, machine, setup, selection, options)
        .map(|evaluation| evaluation.report)
}

/// A suggestion together with the evidence the assignment stage reuses.
struct Evaluation {
    report: AutoIndexReport,
    surface: SelectedSurface,
    candidates: Vec<Candidate>,
    coverage: Coverage,
    /// Candidate behind each suggestion.
    chosen: Vec<usize>,
}

fn evaluate(
    part: &TriMesh,
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    machine: &MachineModel,
    setup: &Setup,
    selection: &Selection,
    options: &AutoIndexOptions,
) -> Result<Evaluation, AutoIndexError> {
    let start = Instant::now();
    options.validate()?;
    let kinematics = machine
        .kinematics(setup)
        .map_err(|error| AutoIndexError::Index {
            location: None,
            error: IndexError::Kinematics(error),
        })?;
    if scene.part_bvh(part).is_none()
        && !scene.obstacles().any(|obstacle| {
            obstacle.kind == ObstacleKind::Part && obstacle.source.fingerprint_mesh() == Some(part)
        })
    {
        return Err(AutoIndexError::MissingPartObstacle);
    }
    let surface = sample_selected(part, selection, options.sample_spacing_mm)?;
    let map_options = MapOptions {
        tolerance: options.tolerance_mm,
        max_angle: options.allowed_normal_angle_rad,
        resolution: options.angular_resolution_rad,
    };
    let begin_maps = Instant::now();
    let points: Vec<_> = surface.samples.iter().map(|sample| sample.access).collect();
    // Tip-on-sample maps certify almost nothing off the normal, so tangent
    // contact skips them and certifies candidates as the cover asks for them.
    let maps = if options.tangent_contact {
        Vec::new()
    } else {
        accessibility_map(scene, assembly, &points, &map_options)
            .map_err(AutoIndexError::Contact)?
    };
    let map_ms = begin_maps.elapsed().as_secs_f64() * 1_000.0;
    let mut work = AutoIndexWork {
        surface_samples: surface.samples.len(),
        ..AutoIndexWork::default()
    };
    for map in &maps {
        work.cells_tested += map.counters.cells_tested;
        work.cells_refined += map.counters.cells_refined;
        work.cells_pruned += map.counters.cells_pruned;
        work.cells_reused += map.counters.cells_reused;
    }
    let home = Unit3::new(Point3::from_array(kinematics.forward([0.0; 6]).axis)).ok_or(
        AutoIndexError::Index {
            location: None,
            error: IndexError::InvalidMount,
        },
    )?;
    let (candidates, admission) = Candidate::build(machine, setup, home, &surface, &maps, options)?;
    work.candidates = candidates.len();
    let choose = |coverage: &Coverage| {
        choose_indexes(
            machine,
            setup,
            &surface,
            &candidates,
            &admission,
            coverage,
            options,
        )
    };
    let (covered, outcome) = if options.tangent_contact {
        // Lazy greedy cover. Untested candidates count every sample inside
        // their allowed angle, which can only overstate them. A candidate
        // that wins against those bounds is tested and the cover repeated,
        // until every chosen candidate is tested. The result is the greedy
        // cover on true certificates, with few candidates ever tested.
        let mut coverage = candidates::potential(&surface, &candidates, options);
        let mut tested = vec![false; candidates.len()];
        loop {
            let outcome = choose(&coverage)?;
            let pending: Vec<usize> = outcome
                .chosen
                .iter()
                .copied()
                .filter(|&candidate| !tested[candidate])
                .collect();
            if pending.is_empty() {
                break;
            }
            for candidate in pending {
                let samples: Vec<usize> = coverage[candidate].iter().map(|&(s, _)| s).collect();
                work.exact_queries += samples.len();
                coverage[candidate] = candidates::certify_tangent(
                    scene,
                    assembly,
                    &surface,
                    &candidates[candidate],
                    &samples,
                    options,
                )?;
                tested[candidate] = true;
            }
        }
        // Report only tested certificates.
        for (entries, tested) in coverage.iter_mut().zip(&tested) {
            if !tested {
                entries.clear();
            }
        }
        let outcome = choose(&coverage)?;
        (coverage, outcome)
    } else {
        let (covered, exact_queries) = candidates::certify(
            scene,
            assembly,
            &surface,
            &maps,
            &candidates,
            &admission,
            options,
        )?;
        work.exact_queries = exact_queries;
        let outcome = choose(&covered)?;
        (covered, outcome)
    };

    let mut per_face = BTreeMap::<FaceId, BTreeMap<UncoveredReason, UncoveredArea>>::new();
    for (sample, reason) in surface.samples.iter().zip(outcome.uncovered) {
        if let Some(reason) = reason {
            per_face
                .entry(sample.face)
                .or_default()
                .entry(reason)
                .or_insert(UncoveredArea {
                    reason,
                    area_mm2: 0.0,
                    location: sample.access.point,
                })
                .area_mm2 += sample.area;
        }
    }
    let uncovered: Vec<_> = per_face
        .into_iter()
        .map(|(face, reasons)| {
            let reasons: Vec<_> = reasons.into_values().collect();
            UncoveredFace {
                face,
                area_mm2: reasons.iter().map(|reason| reason.area_mm2).sum(),
                reasons,
            }
        })
        .collect();
    let uncovered_area_mm2: f64 = uncovered.iter().map(|face| face.area_mm2).sum();
    let covered_area_mm2 = outcome
        .suggestions
        .iter()
        .map(|suggestion| suggestion.covered_area_mm2)
        .sum();
    let report = AutoIndexReport {
        suggestions: outcome.suggestions,
        sampled_area_mm2: surface.area,
        covered_area_mm2,
        covered_fraction: (covered_area_mm2 / surface.area).min(1.0),
        uncovered_area_mm2,
        uncovered,
        work,
        timings: AutoIndexTimings {
            map_ms,
            total_ms: start.elapsed().as_secs_f64() * 1_000.0,
        },
    };
    Ok(Evaluation {
        report,
        surface,
        candidates,
        coverage: covered,
        chosen: outcome.chosen,
    })
}

/// Recentring passes after each change to the set of orientations.
const REFINE_ROUNDS: usize = 3;

/// How the surface is divided once orientations are chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartitionOptions {
    /// Weight of keeping neighbouring surface on the same orientation,
    /// against choosing the best-aligned orientation point by point. Zero
    /// assigns every point independently.
    pub contiguity: f64,
    /// A face goes wholly to one orientation when that orientation can reach
    /// all of it and already holds at least this fraction of its area.
    pub whole_face_fraction: f64,
    /// Physical rotary position before the first visit, in degrees.
    pub start_joints: Joints,
}

impl Default for PartitionOptions {
    fn default() -> Self {
        Self {
            contiguity: 0.6,
            whole_face_fraction: 0.7,
            start_joints: [0.0; 6],
        }
    }
}

/// Part of a face assigned to one orientation while other visits take the rest.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FaceShare {
    /// Source part face.
    pub face: FaceId,
    /// Estimated area of the face assigned to this orientation, in square millimetres.
    pub area_mm2: f64,
}

/// One fixed orientation and the surface it is responsible for.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexVisit {
    /// Fixed orientation in the part frame, accepted by [crate::indexed::resolve].
    pub orientation: Orientation,
    /// Chart and unwrapped rotary joints, resolved from the previous visit.
    #[serde(serialize_with = "serialize_index")]
    pub index: Index,
    /// Faces whose covered area is assigned wholly to this orientation, sorted.
    pub faces: Vec<FaceId>,
    /// Faces this orientation shares with other visits, sorted by face.
    pub shared_faces: Vec<FaceShare>,
    /// Estimated assigned area in square millimetres.
    pub area_mm2: f64,
    /// Area-weighted mean angle between the tool axis and the surface normal, in radians.
    pub mean_normal_angle_rad: f64,
}

/// Chosen orientations in visiting order, each with its own share of the surface.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexPartition {
    /// Visits in the order that needs the least rotary travel from the start.
    pub visits: Vec<IndexVisit>,
    /// Total rotary travel between visits, including from the start, in degrees.
    pub rotary_travel_deg: f64,
    /// Weighted share of neighbouring sample pairs on different orientations.
    /// Lower means fewer, larger pieces.
    pub boundary_fraction: f64,
    /// The suggestion the partition was derived from.
    pub report: AutoIndexReport,
}

/// Choose fixed orientations for a selected surface and divide the surface
/// among them.
///
/// Orientations start from [suggest]. Every sample is then assigned to one
/// orientation that holds a clearance certificate for it, preferring good
/// alignment with the surface normal and agreement with neighbouring
/// samples, so that each orientation works a few contiguous regions. With
/// tangent contact the orientations are then balanced: each moves to the
/// middle of its surface, and an orientation is removed whenever the others
/// still reach everything the cover reached. Visits are ordered for the
/// least rotary travel. Surface that the starting cover could not reach is
/// listed as uncovered in the report.
///
/// The partition is a proposal. Each operation planned at a visit is still
/// certified by the ordinary planning, linking and lowering checks.
#[allow(clippy::too_many_arguments)]
pub fn partition(
    part: &TriMesh,
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    machine: &MachineModel,
    setup: &Setup,
    selection: &Selection,
    options: &AutoIndexOptions,
    partition: &PartitionOptions,
) -> Result<IndexPartition, AutoIndexError> {
    if !(partition.contiguity.is_finite() && partition.contiguity >= 0.0) {
        return Err(AutoIndexError::InvalidOption("contiguity"));
    }
    if !(0.0..=1.0).contains(&partition.whole_face_fraction) {
        return Err(AutoIndexError::InvalidOption("whole_face_fraction"));
    }
    if !partition.start_joints.iter().all(|value| value.is_finite()) {
        return Err(AutoIndexError::InvalidOption("start_joints"));
    }
    let Evaluation {
        report,
        surface,
        candidates,
        coverage,
        chosen,
    } = evaluate(part, scene, assembly, machine, setup, selection, options)?;
    let mut current: Vec<Candidate> = chosen.iter().map(|&c| candidates[c].clone()).collect();
    let mut cover: Vec<Vec<(usize, f64)>> = chosen.iter().map(|&c| coverage[c].clone()).collect();
    let allowed = options.allowed_normal_angle_rad.max(f64::MIN_POSITIVE);
    let build_sites = |current: &[Candidate], cover: &[Vec<(usize, f64)>]| {
        let mut sites: Vec<assign::Site> = surface
            .samples
            .iter()
            .map(|sample| assign::Site {
                point: sample.access.point,
                normal: sample.access.normal,
                area: sample.area,
                choices: Vec::new(),
            })
            .collect();
        for (label, entries) in cover.iter().enumerate() {
            for &(sample, _) in entries {
                let angle = sites[sample].normal.angle_to(&current[label].index.axis);
                sites[sample]
                    .choices
                    .push((label, (angle / allowed).min(1.0)));
            }
        }
        sites
    };
    let mut sites = build_sites(&current, &cover);
    let links = assign::neighbours(&sites, options.sample_spacing_mm);
    let mut labels = assign::label(&sites, &links, partition.contiguity);
    let covered_area = |sites: &[assign::Site], labels: &[Option<usize>]| -> f64 {
        sites
            .iter()
            .zip(labels)
            .filter(|(_, label)| label.is_some())
            .map(|(site, _)| site.area)
            .sum()
    };

    if options.tangent_contact {
        // Balance the cover. Move each orientation to the middle of the
        // surface it was given and certify it there, then try to do without
        // the orientation holding the least surface. A step is kept only if
        // no covered surface is lost, so the greedy cover's reach is a floor.
        let recentre =
            |current: &[Candidate],
             labels: &[Option<usize>],
             sites: &[assign::Site]|
             -> Result<(Vec<Candidate>, Vec<Vec<(usize, f64)>>), AutoIndexError> {
                let mut moved = Vec::with_capacity(current.len());
                for (label, candidate) in current.iter().enumerate() {
                    let mean = sites
                        .iter()
                        .zip(labels)
                        .filter(|&(_, &theirs)| theirs == Some(label))
                        .fold(Point3::ZERO, |sum, (site, _)| {
                            sum + site.normal.get() * site.area
                        });
                    let target = match Unit3::new(mean) {
                        Some(mean) => Candidate::near(machine, setup, mean)?,
                        None => None,
                    };
                    moved.push(target.unwrap_or_else(|| candidate.clone()));
                }
                let potential = candidates::potential(&surface, &moved, options);
                let mut cover = Vec::with_capacity(moved.len());
                for (candidate, potential) in moved.iter().zip(potential) {
                    let samples: Vec<usize> = potential.iter().map(|&(sample, _)| sample).collect();
                    cover.push(candidates::certify_tangent(
                        scene, assembly, &surface, candidate, &samples, options,
                    )?);
                }
                Ok((moved, cover))
            };
        let floor = covered_area(&sites, &labels) * (1.0 - 1e-9);
        loop {
            // A trial drops the smallest holder, if any can go, then recentres.
            let mut trial = current.clone();
            let mut trial_labels = labels.clone();
            let mut trial_sites = build_sites(&trial, &cover);
            let mut trial_cover = cover.clone();
            let mut held = vec![0.0; trial.len()];
            for (site, label) in sites.iter().zip(&labels) {
                if let &Some(label) = label {
                    held[label] += site.area;
                }
            }
            let smallest = (0..trial.len()).min_by(|&a, &b| held[a].total_cmp(&held[b]));
            let dropped = trial.len() > 1 && smallest.is_some();
            if let Some(smallest) = smallest.filter(|_| dropped) {
                trial.remove(smallest);
                trial_cover.remove(smallest);
                trial_sites = build_sites(&trial, &trial_cover);
                trial_labels = assign::label(&trial_sites, &links, partition.contiguity);
            }
            for _ in 0..REFINE_ROUNDS {
                let (moved, moved_cover) = recentre(&trial, &trial_labels, &trial_sites)?;
                let moved_sites = build_sites(&moved, &moved_cover);
                let moved_labels = assign::label(&moved_sites, &links, partition.contiguity);
                (trial, trial_cover, trial_sites, trial_labels) =
                    (moved, moved_cover, moved_sites, moved_labels);
            }
            if covered_area(&trial_sites, &trial_labels) >= floor {
                (current, cover, sites, labels) = (trial, trial_cover, trial_sites, trial_labels);
                if !dropped {
                    break;
                }
            } else {
                break;
            }
        }
    }
    let axes: Vec<Unit3> = current
        .iter()
        .map(|candidate| candidate.index.axis)
        .collect();

    // Strategies take faces, so prefer whole faces where one orientation can
    // reach all of a face and already holds most of it.
    let mut by_face = BTreeMap::<FaceId, Vec<usize>>::new();
    for (index, sample) in surface.samples.iter().enumerate() {
        by_face.entry(sample.face).or_default().push(index);
    }
    for members in by_face.values() {
        let mut held = BTreeMap::<usize, f64>::new();
        for &site in members {
            if let Some(label) = labels[site] {
                *held.entry(label).or_default() += sites[site].area;
            }
        }
        let total: f64 = members.iter().map(|&site| sites[site].area).sum();
        let owner = held
            .iter()
            .filter(|&(&label, &area)| {
                area >= partition.whole_face_fraction * total
                    && members
                        .iter()
                        .all(|&site| sites[site].choices.iter().any(|&(l, _)| l == label))
            })
            .max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(a.0)))
            .map(|(&label, _)| label);
        if let Some(owner) = owner {
            for &site in members {
                labels[site] = Some(owner);
            }
        }
    }

    let boundary_fraction = assign::boundary_fraction(&links, &labels);
    struct Share {
        area: f64,
        angle_area: f64,
        faces: BTreeMap<FaceId, f64>,
    }
    let mut shares: Vec<Share> = axes
        .iter()
        .map(|_| Share {
            area: 0.0,
            angle_area: 0.0,
            faces: BTreeMap::new(),
        })
        .collect();
    for (site, label) in sites.iter().zip(&labels) {
        if let &Some(label) = label {
            let share = &mut shares[label];
            share.area += site.area;
            share.angle_area += site.area * site.normal.angle_to(&axes[label]);
        }
    }
    for (index, sample) in surface.samples.iter().enumerate() {
        if let Some(label) = labels[index] {
            *shares[label].faces.entry(sample.face).or_default() += sample.area;
        }
    }
    // Area of each face that some visit received. Uncovered area is in the report.
    let mut face_area = BTreeMap::<FaceId, f64>::new();
    for share in &shares {
        for (&face, &area) in &share.faces {
            *face_area.entry(face).or_default() += area;
        }
    }

    // Order the visits that received surface for the least rotary travel.
    let used: Vec<usize> = (0..axes.len()).filter(|&k| shares[k].area > 0.0).collect();
    let from = |near: Joints, label: usize| {
        current[label]
            .resolve_from(machine, setup, near)
            .map(|index| index.joints)
    };
    let mut from_start = Vec::with_capacity(used.len());
    let mut homes = Vec::with_capacity(used.len());
    for &label in &used {
        let joints = from(partition.start_joints, label)?;
        from_start.push(rotary_travel(machine, partition.start_joints, joints));
        homes.push(joints);
    }
    let mut between = vec![vec![0.0; used.len()]; used.len()];
    for (a, &home) in homes.iter().enumerate() {
        for (b, &label) in used.iter().enumerate() {
            if a != b {
                between[a][b] = rotary_travel(machine, home, from(home, label)?);
            }
        }
    }
    let mut visits = Vec::with_capacity(used.len());
    let mut near = partition.start_joints;
    let mut rotary_travel_deg = 0.0;
    for position in assign::shortest_order(&from_start, &between) {
        let label = used[position];
        let candidate = &current[label];
        let index = candidate.resolve_from(machine, setup, near)?;
        rotary_travel_deg += rotary_travel(machine, near, index.joints);
        near = index.joints;
        let share = &shares[label];
        let (mut faces, mut shared_faces) = (Vec::new(), Vec::new());
        for (&face, &area) in &share.faces {
            if area >= face_area[&face] * (1.0 - 1e-9) {
                faces.push(face);
            } else {
                shared_faces.push(FaceShare {
                    face,
                    area_mm2: area,
                });
            }
        }
        visits.push(IndexVisit {
            orientation: candidate.orientation,
            index,
            faces,
            shared_faces,
            area_mm2: share.area,
            mean_normal_angle_rad: share.angle_area / share.area,
        });
    }
    Ok(IndexPartition {
        visits,
        rotary_travel_deg,
        boundary_fraction,
        report,
    })
}

#[cfg(test)]
mod tests;
