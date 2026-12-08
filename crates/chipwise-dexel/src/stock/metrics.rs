//! Spatial and operation scopes for volumetric machining error.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_geom::array::Point;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::{LEFTOVER, Material, NEVER_CANCELED, RecordedSweep, Simulation, profile_phase};

/// Final-stock scope machined by an automatic flip setup.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlipCleanupScope {
    pub bottom_z: f64,
    pub bottom_faces: BTreeSet<usize>,
    pub profile_floor_z: Option<f64>,
    pub profile_faces: BTreeSet<usize>,
}

impl FlipCleanupScope {
    pub fn contains(&self, point: Point, face: usize) -> bool {
        point[2] > self.bottom_z + 1e-6
            || self.bottom_faces.contains(&face)
            || self
                .profile_floor_z
                .is_some_and(|floor| point[2] >= floor && self.profile_faces.contains(&face))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DeviationScope<'a> {
    /// Operation index as stored on the moves. The last move with this index
    /// sets the stock state for leftover. Gouges use this removal source.
    pub operation: Option<usize>,
    /// Restrict by closest surface face, using the IDs supplied to PartMesh.
    pub faces: Option<&'a BTreeSet<usize>>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviationMetrics {
    pub leftover_max_mm: f64,
    pub leftover_volume_mm3: f64,
    pub gouge_max_mm: f64,
    pub gouge_volume_mm3: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct DeviationQuery<'a> {
    pub scope: DeviationScope<'a>,
    /// Additional threshold for leftover volume and the final-stock witness.
    pub allowance_mm: f64,
    /// Resolve the connected-region witness for filtered final stock.
    pub witness: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct DeviationMeasurement {
    pub raw: DeviationMetrics,
    pub leftover_above_allowance_mm3: f64,
    /// Worst qualifying final-stock location, with connected region tie order.
    pub leftover_witness: Option<Point>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Samples {
    leftover_count: usize,
    leftover_max_mm: f64,
    gouge_count: usize,
    gouge_max_mm: f64,
    pub(super) authorized_gouge_max_mm: f64,
    allowance_count: usize,
    witness: Witness,
}

impl Samples {
    pub(super) fn observe(&mut self, gouge: bool, distance: f64) {
        if gouge {
            self.gouge_count += 1;
            self.gouge_max_mm = self.gouge_max_mm.max(distance);
        } else {
            self.leftover_count += 1;
            self.leftover_max_mm = self.leftover_max_mm.max(distance);
        }
    }

    /// A gouge depth measured along a ray. It has no cell volume.
    pub(super) fn observe_gouge_depth(&mut self, distance: f64) {
        self.gouge_max_mm = self.gouge_max_mm.max(distance);
    }

    pub(super) fn observe_authorized_gouge(&mut self, distance: f64) {
        self.authorized_gouge_max_mm = self.authorized_gouge_max_mm.max(distance);
    }

    fn metrics(self, voxel_volume: f64) -> DeviationMetrics {
        DeviationMetrics {
            leftover_max_mm: self.leftover_max_mm,
            leftover_volume_mm3: self.leftover_count as f64 * voxel_volume,
            gouge_max_mm: self.gouge_max_mm,
            gouge_volume_mm3: self.gouge_count as f64 * voxel_volume,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Witness {
    distance: f32,
    index: Option<usize>,
    tied: bool,
}

impl Witness {
    fn merge(self, other: Self) -> Self {
        match (self.index, other.index) {
            (None, _) => other,
            (_, None) => self,
            _ if self.distance < other.distance => other,
            _ if self.distance == other.distance => Self { tied: true, ..self },
            _ => self,
        }
    }
}

impl Samples {
    pub(super) fn merge(&mut self, other: Self) {
        self.leftover_count += other.leftover_count;
        self.leftover_max_mm = self.leftover_max_mm.max(other.leftover_max_mm);
        self.gouge_count += other.gouge_count;
        self.gouge_max_mm = self.gouge_max_mm.max(other.gouge_max_mm);
        self.observe_authorized_gouge(other.authorized_gouge_max_mm);
        self.allowance_count += other.allowance_count;
        self.witness = self.witness.merge(other.witness);
    }
}

// Bound the scratch cache independently of the native grid budget. Larger
// replays can do the same scoped review directly from their classified voxels.
const MAX_CACHED_LEFTOVER_VOXELS: usize = 4_000_000;
const MAX_CACHED_ROWS: usize = 250_000;

struct ScopedSample {
    distance: f64,
    face: usize,
    x: usize,
}

struct Query<'a> {
    filter: DeviationQuery<'a>,
    last_move: Option<usize>,
    final_stock: bool,
    witness: bool,
}

impl Simulation {
    /// First-removal volume attributed to each replay line. Multiple sweep
    /// subdivisions of a move share its line. Integrate the archived cutting
    /// interval lengths across each dexel grid and average the three volume
    /// estimates. Stock intersections from collisions are excluded.
    pub fn removed_volume_by_line(&self) -> BTreeMap<usize, f64> {
        let mut by_move = vec![0.0; self.moves.len()];
        for (axis, rays) in self.rays.iter().enumerate() {
            let (u, v) = super::axes(axis);
            let area = self.grid.pitch[u] * self.grid.pitch[v] / 3.0;
            for ray in rays.iter() {
                for interval in ray
                    .intervals
                    .iter()
                    .filter(|entry| entry.source != super::UNCUT)
                {
                    let sweep = &self.sweeps[interval.source as usize];
                    if !sweep.collision {
                        by_move[sweep.motion] += (interval.range.high - interval.range.low) * area;
                    }
                }
            }
        }
        let mut by_line = BTreeMap::new();
        for (movement, volume) in self.moves.iter().zip(by_move) {
            *by_line.entry(movement.line).or_insert(0.0) += volume;
        }
        by_line
    }

    /// Compare the stock with the target mesh on the native voxel-centre
    /// grid. With an operation, leftover uses the state immediately after its
    /// last move; supply the operation's target faces for a local comparison.
    /// Gouge counts only voxels whose removal is attributed to that operation.
    /// Without an operation, use final stock and include all removal sources.
    /// Authorized cutting is excluded from gouge in either scope.
    pub fn deviation_metrics(&self, scope: DeviationScope<'_>) -> Result<DeviationMetrics, String> {
        Ok(self.deviation_metrics_batch(&[DeviationQuery {
            scope,
            allowance_mm: 0.0,
            witness: false,
        }])?[0]
            .raw)
    }

    /// Measure several face and operation scopes in one native-grid pass.
    pub fn deviation_metrics_batch(
        &self,
        filters: &[DeviationQuery<'_>],
    ) -> Result<Vec<DeviationMeasurement>, String> {
        if filters.is_empty() {
            return Ok(Vec::new());
        }
        let part = self
            .part
            .as_ref()
            .ok_or("Deviation metrics require a part mesh")?;
        let cached = |filter: &DeviationQuery<'_>| {
            filter.scope.operation.is_none()
                && filter.scope.faces.is_none()
                && filter.allowance_mm == 0.0
                && !filter.witness
        };
        let grid = self.grid;
        let volume = grid.pitch.into_iter().product::<f64>();
        let whole = self.final_deviation.metrics(volume);
        let queries = filters
            .iter()
            .filter(|filter| !cached(filter))
            .map(|&filter| {
                let last_move = filter
                    .scope
                    .operation
                    .map(|op| {
                        (0..self.moves.len())
                            .rev()
                            .find(|&index| self.moves[index].op == Some(op))
                            .ok_or_else(|| format!("No stock moves for operation {op}"))
                    })
                    .transpose()?;
                let final_stock = last_move.is_none_or(|last| last + 1 == self.moves.len());
                Ok(Query {
                    filter,
                    last_move,
                    final_stock,
                    witness: final_stock && filter.witness,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let whole = DeviationMeasurement {
            raw: whole,
            leftover_above_allowance_mm3: whole.leftover_volume_mm3,
            leftover_witness: None,
        };
        if queries.is_empty() {
            return Ok(vec![whole; filters.len()]);
        }
        let historical = queries.iter().any(|query| !query.final_stock);
        let attributed_gouges =
            self.removal.is_some() || queries.iter().any(|query| query.last_move.is_some());
        let earliest = queries.iter().filter_map(|query| query.last_move).min();
        let [nx, ny, nz] = grid.dims;
        let started = std::time::Instant::now();
        let mut cache = (queries.iter().any(|query| query.witness)
            && self.final_deviation.leftover_count <= MAX_CACHED_LEFTOVER_VOXELS
            && ny * nz <= MAX_CACHED_ROWS)
            .then(|| (0..ny * nz).map(|_| Vec::new()).collect::<Vec<_>>());
        let scan = |mut samples: Vec<Samples>, row, mut cache: Option<&mut Vec<ScopedSample>>| {
            let y = row % ny;
            let z = row / ny;
            let mut visit = |x: usize,
                             point: Point,
                             inside: bool,
                             sweep: Option<&RecordedSweep>| {
                let permitted_distance = if inside {
                    sweep.map_or(f64::INFINITY, |sweep| {
                        self.authorized_distance(sweep, point)
                    })
                } else {
                    f64::INFINITY
                };
                if permitted_distance <= self.finish_tolerance {
                    return;
                }
                let (distance, face) = part.distance_and_face(point);
                let distance = distance.min(permitted_distance);
                let motion = sweep.map(|sweep| sweep.motion);
                if distance <= self.finish_tolerance {
                    return;
                }
                if !inside
                    && motion.is_none()
                    && let Some(row) = &mut cache
                {
                    row.push(ScopedSample { distance, face, x });
                }
                for (query, sample) in queries.iter().zip(&mut samples) {
                    if query
                        .filter
                        .scope
                        .faces
                        .is_some_and(|faces| !faces.contains(&face))
                    {
                        continue;
                    }
                    if inside {
                        if query.filter.scope.operation.is_none_or(|op| {
                            motion.is_some_and(|m: usize| self.moves[m].op == Some(op))
                        }) {
                            sample.observe(true, distance);
                        }
                    } else if motion.is_none_or(|m| query.last_move.is_some_and(|last| m > last)) {
                        sample.observe(false, distance);
                        if distance > query.filter.allowance_mm {
                            sample.allowance_count += 1;
                            if query.witness {
                                sample.witness = sample.witness.merge(Witness {
                                    distance: distance as f32,
                                    index: Some(row * nx + x),
                                    tied: false,
                                });
                            }
                        }
                    }
                }
            };
            if historical {
                for x in 0..nx {
                    let indices = [x, y, z];
                    let point = grid.point(indices);
                    let material = self.material(point, indices);
                    let sweep = match material {
                        Material::Air => continue,
                        Material::Stock => None,
                        Material::Removed { source, .. } => Some(&self.sweeps[source as usize]),
                    };
                    let Some(inside) =
                        part.contains_with_vertical(point, &self.part_columns[x + nx * y])
                    else {
                        continue;
                    };
                    // An interior voxel can only be a gouge of the
                    // operation that removed it. An exterior voxel
                    // contributes through checkpoints before removal.
                    if inside {
                        if sweep.is_none() {
                            continue;
                        }
                    } else if sweep
                        .is_some_and(|sweep| earliest.is_none_or(|last| sweep.motion <= last))
                    {
                        continue;
                    }
                    visit(x, point, inside, sweep);
                }
            } else {
                self.classes.deviation_candidates(row, nx, |x, class| {
                    let indices = [x, y, z];
                    let point = grid.point(indices);
                    let inside = class != LEFTOVER;
                    let sweep = if inside && attributed_gouges {
                        let Material::Removed { source, .. } = self.material(point, indices) else {
                            return;
                        };
                        Some(&self.sweeps[source as usize])
                    } else {
                        None
                    };
                    visit(x, point, inside, sweep);
                });
            }
            samples
        };
        let empty = || vec![Samples::default(); queries.len()];
        let merge = |mut left: Vec<Samples>, right| {
            for (left, right) in left.iter_mut().zip(right) {
                left.merge(right);
            }
            left
        };
        let samples = if let Some(rows) = &mut cache {
            rows.par_iter_mut()
                .enumerate()
                .fold(empty, |samples, (row, cache)| {
                    scan(samples, row, Some(cache))
                })
                .reduce(empty, merge)
        } else {
            (0..ny * nz)
                .into_par_iter()
                .fold(empty, |samples, row| scan(samples, row, None))
                .reduce(empty, merge)
        };
        profile_phase("batched voxel deviations", started);
        let mut samples = samples;
        for (sample, query) in samples.iter_mut().zip(&queries) {
            for gouge in &self.surface_gouges {
                let op = self.moves[self.sweeps[gouge.sweep as usize].motion].op;
                if query
                    .filter
                    .scope
                    .operation
                    .is_none_or(|scope| op == Some(scope))
                    && query
                        .filter
                        .scope
                        .faces
                        .is_none_or(|faces| faces.contains(&gouge.face))
                {
                    sample.observe_gouge_depth(gouge.depth);
                }
            }
        }
        let mut measured = samples.into_iter().zip(queries);
        filters
            .iter()
            .map(|filter| {
                if cached(filter) {
                    return Ok(whole);
                }
                let (sample, query) = measured.next().unwrap();
                let leftover_witness = if sample.witness.tied {
                    let filter = query.filter;
                    let distance_at = |index: usize| {
                        let (distance, face) = if let Some(rows) = &cache {
                            let x = index % nx;
                            let row = &rows[index / nx];
                            let found = row.binary_search_by_key(&x, |voxel| voxel.x).ok()?;
                            let voxel = &row[found];
                            (voxel.distance, voxel.face)
                        } else {
                            part.distance_and_face(grid.point(grid.xyz(index)))
                        };
                        (distance > filter.allowance_mm
                            && filter.scope.faces.is_none_or(|faces| faces.contains(&face)))
                        .then_some(distance as f32)
                    };
                    let started = std::time::Instant::now();
                    let witness = self.scoped_leftover_witness(distance_at, &NEVER_CANCELED)?;
                    if std::env::var_os("CHIPWISE_PREVIEW_PROFILE").is_some_and(|value| value == "1") {
                        eprintln!(
                            "preview leftover_review_where op={:?} faces={:?} allowance={}: {:.3} ms",
                            filter.scope.operation, filter.scope.faces, filter.allowance_mm,
                            started.elapsed().as_secs_f64() * 1000.0
                        );
                    }
                    witness
                } else {
                    sample.witness.index.map(|index| grid.point(grid.xyz(index)))
                };
                Ok(DeviationMeasurement {
                    raw: sample.metrics(volume),
                    leftover_above_allowance_mm3: sample.allowance_count as f64 * volume,
                    leftover_witness,
                })
            })
            .collect()
    }
}
