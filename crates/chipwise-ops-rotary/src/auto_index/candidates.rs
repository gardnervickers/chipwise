use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

use chipwise_contact::clearance::{
    AccessMap, AccessStatus, AccessibilityOptions, ClearanceScene, accessibility,
};
use chipwise_cutter::Assembly;
use chipwise_geom::{Point3, Unit3, Vec3};
use chipwise_kinematics::{Admissible, Joints, MachineModel, Projection, Setup};
use rayon::prelude::*;

use crate::indexed::{self, Index, IndexError, Orientation};

use super::{
    AutoIndexError, AutoIndexOptions, IndexSuggestion, UncoveredReason, sample::SelectedSurface,
};

const ZERO: Joints = [0.0; 6];
const ANGLE_ROUNDOFF: f64 = 1e-10;
const DIRECTION_KEY_SCALE: f64 = 1e12;

type DirectionKey = [i64; 3];
type Coverage = Vec<Vec<(usize, f64)>>;

fn direction_key(direction: Unit3) -> DirectionKey {
    direction
        .get()
        .to_array()
        .map(|coordinate| (coordinate * DIRECTION_KEY_SCALE).round() as i64)
}

pub(super) struct SampleAdmission {
    /// Nearest machine direction falls within the allowed angle to this surface sample.
    in_cone: bool,
    /// Candidate for the nearest direction, when the index can be resolved.
    anchor: Option<usize>,
}

pub(super) struct Candidate {
    direction: Unit3,
    orientation: Orientation,
    index: Index,
    exact_anchor: bool,
    location: Option<Point3>,
    snap: Option<usize>,
}

struct Request {
    direction: Unit3,
    exact_anchor: bool,
    location: Option<Point3>,
    snap: Option<DirectionKey>,
}

impl Request {
    fn new(direction: Unit3, exact_anchor: bool, location: Option<Point3>) -> Self {
        Self {
            direction,
            exact_anchor,
            location,
            snap: None,
        }
    }
}

impl Candidate {
    pub(super) fn build(
        machine: &MachineModel,
        setup: &Setup,
        home: Unit3,
        surface: &SelectedSurface,
        maps: &[AccessMap],
        options: &AutoIndexOptions,
    ) -> Result<(Vec<Self>, Vec<SampleAdmission>), AutoIndexError> {
        let project = |direction| Admissible::project_for_machine(machine, setup, direction);
        let mut requests = BTreeMap::new();
        let mut planar = BTreeMap::new();
        for &(normal, location) in &surface.planar_normals {
            let projected = project(normal);
            if projected.error_rad <= ANGLE_ROUNDOFF {
                requests
                    .entry(direction_key(normal))
                    .or_insert_with(|| Request::new(normal, true, Some(location)));
                planar.entry(direction_key(normal)).or_insert(normal);
            }
        }
        let home = project(home).axis;
        requests
            .entry(direction_key(home))
            .or_insert_with(|| Request::new(home, true, None));
        let mut normal_projections = BTreeMap::<DirectionKey, Projection>::new();
        let mut sample_requests = Vec::with_capacity(surface.samples.len());
        for sample in &surface.samples {
            let normal = sample.access.normal;
            let projected = *normal_projections
                .entry(direction_key(normal))
                .or_insert_with(|| project(normal));
            let allowed = projected.error_rad <= options.allowed_normal_angle_rad + ANGLE_ROUNDOFF;
            let anchor = allowed.then(|| {
                let key = direction_key(projected.axis);
                requests.entry(key).or_insert_with(|| {
                    Request::new(projected.axis, false, Some(sample.access.point))
                });
                key
            });
            sample_requests.push((allowed, anchor));
        }
        let mut cells = BTreeMap::new();
        for map in maps {
            for cell in &map.cells {
                let whole_cell = matches!(cell.status, AccessStatus::Clear { .. });
                if !whole_cell && cell.center_margin.is_none() {
                    continue;
                }
                let projected = *cells.entry(cell.id).or_insert_with(|| project(cell.center));
                let direction = if whole_cell && projected.error_rad <= cell.radius {
                    projected.axis
                } else if projected.error_rad <= ANGLE_ROUNDOFF {
                    cell.center
                } else {
                    continue;
                };
                let key = direction_key(direction);
                requests.entry(key).or_insert_with(|| {
                    let mut request = Request::new(direction, false, Some(map.point.point));
                    // A nearby exact planar normal may stand in for this
                    // direction if its own certificates cover the same area.
                    request.snap = planar
                        .iter()
                        .filter_map(|(&planar_key, normal)| {
                            let angle = direction.angle_to(normal);
                            (planar_key != key && angle <= options.angular_resolution_rad)
                                .then_some((angle, planar_key))
                        })
                        .min_by(|left, right| left.0.total_cmp(&right.0))
                        .map(|(_, key)| key);
                    request
                });
            }
        }

        let mut candidates = Vec::with_capacity(requests.len());
        let mut resolved = BTreeMap::new();
        let mut snaps = Vec::with_capacity(requests.len());
        for (
            key,
            Request {
                direction,
                exact_anchor,
                location,
                snap,
            },
        ) in requests
        {
            let orientation = Orientation::ToolAxis {
                axis: direction.get().to_array(),
            };
            let index = match indexed::resolve(machine, setup, Some(orientation), ZERO) {
                Ok(index) => index,
                Err(IndexError::Unreachable { .. }) => continue,
                Err(error) => return Err(AutoIndexError::Index { location, error }),
            };
            resolved.insert(key, candidates.len());
            snaps.push(snap);
            candidates.push(Self {
                direction,
                orientation,
                index,
                exact_anchor,
                location,
                snap: None,
            });
        }
        for (candidate, snap) in candidates.iter_mut().zip(snaps) {
            candidate.snap = snap.and_then(|key| resolved.get(&key).copied());
        }
        let admission = sample_requests
            .into_iter()
            .map(|(in_cone, anchor)| SampleAdmission {
                in_cone,
                anchor: anchor.and_then(|key| resolved.get(&key).copied()),
            })
            .collect();
        Ok((candidates, admission))
    }

    fn resolve_from(
        &self,
        machine: &MachineModel,
        setup: &Setup,
        near: Joints,
    ) -> Result<Index, AutoIndexError> {
        if near == ZERO {
            return Ok(self.index);
        }
        indexed::resolve(machine, setup, Some(self.orientation), near).map_err(|error| {
            AutoIndexError::Index {
                location: self.location,
                error,
            }
        })
    }
}

pub(super) fn certify(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    surface: &SelectedSurface,
    maps: &[AccessMap],
    candidates: &[Candidate],
    admission: &[SampleAdmission],
    options: &AutoIndexOptions,
) -> Result<(Coverage, usize), AutoIndexError> {
    let rows: Vec<_> = surface
        .samples
        .par_iter()
        .zip(maps)
        .zip(admission)
        .map(|((sample, map), admission)| {
            let mut entries = Vec::new();
            let mut exact = Vec::new();
            for (index, candidate) in candidates.iter().enumerate() {
                let axis = candidate.index.axis;
                if sample.access.normal.angle_to(&axis)
                    > options.allowed_normal_angle_rad + ANGLE_ROUNDOFF
                {
                    continue;
                }
                if let Some(margin) = map.certified_margin(axis) {
                    entries.push((index, margin));
                } else if candidate.exact_anchor
                    || admission.anchor == Some(index)
                    || (candidate.direction != axis
                        && map.certified_margin(candidate.direction).is_some())
                {
                    exact.push((index, axis));
                }
            }
            if !exact.is_empty() {
                let axes: Vec<_> = exact.iter().map(|&(_, axis)| axis).collect();
                let access = accessibility(
                    scene,
                    assembly,
                    sample.access.point,
                    &axes,
                    AccessibilityOptions {
                        offset: sample.access.tip_offset.unwrap_or(Vec3::ZERO),
                        tolerance: options.tolerance_mm,
                    },
                )
                .map_err(AutoIndexError::Contact)?;
                entries.extend(
                    exact
                        .iter()
                        .zip(access)
                        .filter_map(|(&(index, _), result)| {
                            result.ok.then_some((index, result.min_margin))
                        }),
                );
            }
            Ok((entries, exact.len()))
        })
        .collect();
    let mut coverage = vec![Vec::new(); candidates.len()];
    let mut exact_queries = 0;
    for (sample, row) in rows.into_iter().enumerate() {
        let (entries, exact_count) = row?;
        exact_queries += exact_count;
        for (candidate, margin) in entries {
            coverage[candidate].push((sample, margin));
        }
    }
    Ok((coverage, exact_queries))
}

struct Ranked {
    candidate: usize,
    index: Index,
    area: f64,
    margin: f64,
    travel: f64,
}

pub(super) struct Outcome {
    pub suggestions: Vec<IndexSuggestion>,
    pub uncovered: Vec<Option<UncoveredReason>>,
}

pub(super) fn choose_indexes(
    machine: &MachineModel,
    setup: &Setup,
    surface: &SelectedSurface,
    candidates: &[Candidate],
    admission: &[SampleAdmission],
    coverage: &Coverage,
    options: &AutoIndexOptions,
) -> Result<Outcome, AutoIndexError> {
    let mut remaining = vec![true; surface.samples.len()];
    let mut suggestions = Vec::new();
    let mut near = ZERO;
    while suggestions.len() < options.max_indexes {
        let min_gain = options.min_gain_fraction
            + if suggestions.is_empty() {
                0.0
            } else {
                options.additional_index_penalty_fraction
            };
        let mut best: Option<Ranked> = None;
        for (candidate, (input, entries)) in candidates.iter().zip(coverage).enumerate() {
            if input.snap.is_some_and(|snap| {
                entries
                    .iter()
                    .filter(|&&(sample, _)| remaining[sample])
                    .all(|&(sample, _)| {
                        coverage[snap]
                            .binary_search_by_key(&sample, |&(sample, _)| sample)
                            .is_ok()
                    })
            }) {
                continue;
            }
            let (mut area, mut margin) = (0.0, f64::INFINITY);
            for &(sample, lower_bound) in entries {
                if remaining[sample] {
                    area += surface.samples[sample].area;
                    margin = margin.min(lower_bound);
                }
            }
            if area == 0.0 || area / surface.area < min_gain {
                continue;
            }
            let coverage_order = best.as_ref().map_or(Ordering::Greater, |best| {
                area.total_cmp(&best.area)
                    .then(margin.total_cmp(&best.margin))
            });
            if coverage_order == Ordering::Less {
                continue;
            }
            let index = input.resolve_from(machine, setup, near)?;
            let travel = machine
                .rotaries()
                .iter()
                .map(|axis| {
                    let slot = axis.name.index();
                    (index.joints[slot] - near[slot]).abs()
                })
                .sum::<f64>();
            if coverage_order == Ordering::Greater
                || best.as_ref().is_some_and(|best| travel < best.travel)
            {
                best = Some(Ranked {
                    candidate,
                    index,
                    area,
                    margin,
                    travel,
                });
            }
        }
        let Some(best) = best else {
            break;
        };
        near = best.index.joints;
        let mut faces = BTreeSet::new();
        for &(sample, _) in &coverage[best.candidate] {
            if remaining[sample] {
                remaining[sample] = false;
                faces.insert(surface.samples[sample].face);
            }
        }
        suggestions.push(IndexSuggestion {
            orientation: candidates[best.candidate].orientation,
            index: best.index,
            covered_area_mm2: best.area,
            covered_fraction: (best.area / surface.area).min(1.0),
            faces: faces.into_iter().collect(),
        });
    }
    let mut has_access = vec![false; remaining.len()];
    for &(sample, _) in coverage.iter().flatten() {
        has_access[sample] = true;
    }
    let stopping_reason = if suggestions.len() == options.max_indexes {
        UncoveredReason::IndexLimit
    } else {
        UncoveredReason::BelowMinimumGain
    };
    let uncovered = remaining
        .into_iter()
        .zip(admission)
        .zip(has_access)
        .map(|((remaining, admission), has_access)| {
            remaining.then_some(if has_access {
                stopping_reason
            } else if admission.in_cone {
                UncoveredReason::NoCertifiedAccess
            } else {
                UncoveredReason::NoAdmissibleDirection
            })
        })
        .collect();
    Ok(Outcome {
        suggestions,
        uncovered,
    })
}
