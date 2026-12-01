//! Area-weighted suggestions for fixed-axis operations in one part mounting.

#![deny(missing_docs)]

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
use chipwise_kinematics::{MachineModel, Setup};
use serde::{Serialize, Serializer};

use crate::indexed::{Index, IndexError, Orientation};
use candidates::{Candidate, choose_indexes};
use sample::{MAX_SURFACE_SAMPLES, sample_selected};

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
    let maps = accessibility_map(scene, assembly, &points, &map_options)
        .map_err(AutoIndexError::Contact)?;
    let map_ms = begin_maps.elapsed().as_secs_f64() * 1_000.0;
    let mut work = AutoIndexWork {
        surface_samples: maps.len(),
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
    let outcome = choose_indexes(
        machine,
        setup,
        &surface,
        &candidates,
        &admission,
        &covered,
        options,
    )?;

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
    Ok(AutoIndexReport {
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
    })
}

#[cfg(test)]
mod tests;
