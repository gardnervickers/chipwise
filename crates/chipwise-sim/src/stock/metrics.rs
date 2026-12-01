//! Spatial and operation scopes for volumetric machining error.

use std::collections::BTreeSet;

use rayon::prelude::*;
use serde::Serialize;

use super::{LEFTOVER, Material, NEVER_CANCELED, Simulation, part_crossings};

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

#[derive(Clone, Copy, Default)]
struct Samples {
    leftover_count: usize,
    leftover_max_mm: f64,
    gouge_count: usize,
    gouge_max_mm: f64,
}

impl Samples {
    fn merge(self, other: Self) -> Self {
        Self {
            leftover_count: self.leftover_count + other.leftover_count,
            leftover_max_mm: self.leftover_max_mm.max(other.leftover_max_mm),
            gouge_count: self.gouge_count + other.gouge_count,
            gouge_max_mm: self.gouge_max_mm.max(other.gouge_max_mm),
        }
    }
}

impl Simulation {
    /// Compare the stock with the target mesh on the native voxel-centre
    /// grid. With an operation, leftover uses the state immediately after its
    /// last move; supply the operation's target faces for a local comparison.
    /// Gouge counts only voxels whose removal is attributed to that operation.
    /// Without an operation, use final stock and include all removal sources.
    /// Authorized cutting is excluded from gouge in either scope.
    pub fn deviation_metrics(&self, scope: DeviationScope<'_>) -> Result<DeviationMetrics, String> {
        let part = self
            .part
            .as_ref()
            .ok_or("Deviation metrics require a part mesh")?;
        let last_move = scope
            .operation
            .map(|op| {
                self.moves
                    .iter()
                    .rposition(|movement| movement.op == Some(op))
                    .ok_or_else(|| format!("No stock moves for operation {op}"))
            })
            .transpose()?;
        let grid = self.grid;
        let [nx, ny, nz] = grid.dims;
        let samples = if last_move.is_none_or(|last| last + 1 == self.moves.len()) {
            self.final_deviations(part, scope)
        } else {
            let crossings = part_crossings(grid, part, &NEVER_CANCELED)?;
            (0..nz)
                .into_par_iter()
                .map(|z| {
                    let mut samples = Samples::default();
                    for y in 0..ny {
                        for x in 0..nx {
                            let indices = [x, y, z];
                            let point = grid.point(indices);
                            let Some(inside) =
                                part.contains_with_vertical(point, &crossings[x + nx * y])
                            else {
                                continue;
                            };
                            let (material, permitted_distance) = match self.material(point, indices)
                            {
                                Material::Air => continue,
                                Material::Stock => (true, f64::INFINITY),
                                Material::Removed { source, .. } => {
                                    let sweep = &self.sweeps[source as usize];
                                    let motion = sweep.motion;
                                    if last_move.is_some_and(|last| motion > last) {
                                        (true, f64::INFINITY)
                                    } else {
                                        if inside
                                            && scope
                                                .operation
                                                .is_some_and(|op| self.moves[motion].op != Some(op))
                                        {
                                            continue;
                                        }
                                        (
                                            false,
                                            if inside {
                                                self.authorized_distance(sweep, point)
                                            } else {
                                                f64::INFINITY
                                            },
                                        )
                                    }
                                }
                            };
                            if material == inside || permitted_distance <= self.finish_tolerance {
                                continue;
                            }
                            self.add_deviation(
                                &mut samples,
                                part,
                                scope,
                                point,
                                inside,
                                permitted_distance,
                            );
                        }
                    }
                    samples
                })
                .reduce(Samples::default, Samples::merge)
        };
        let volume = grid.pitch.into_iter().product::<f64>();
        Ok(DeviationMetrics {
            leftover_max_mm: samples.leftover_max_mm,
            leftover_volume_mm3: samples.leftover_count as f64 * volume,
            gouge_max_mm: samples.gouge_max_mm,
            gouge_volume_mm3: samples.gouge_count as f64 * volume,
        })
    }

    fn final_deviations(&self, part: &super::PartMesh, scope: DeviationScope<'_>) -> Samples {
        let grid = self.grid;
        let [nx, ny, nz] = grid.dims;
        (0..ny * nz)
            .into_par_iter()
            .fold(Samples::default, |mut samples, row| {
                self.classes.deviation_candidates(row, nx, |x, class| {
                    let indices = [x, row % ny, row / ny];
                    let point = grid.point(indices);
                    let inside = class != LEFTOVER;
                    let mut permitted_distance = f64::INFINITY;
                    if inside && (scope.operation.is_some() || self.removal.is_some()) {
                        let Material::Removed { source, .. } = self.material(point, indices) else {
                            return;
                        };
                        let sweep = &self.sweeps[source as usize];
                        if scope
                            .operation
                            .is_some_and(|op| self.moves[sweep.motion].op != Some(op))
                        {
                            return;
                        }
                        permitted_distance = self.authorized_distance(sweep, point);
                    }
                    self.add_deviation(
                        &mut samples,
                        part,
                        scope,
                        point,
                        inside,
                        permitted_distance,
                    );
                });
                samples
            })
            .reduce(Samples::default, Samples::merge)
    }

    fn add_deviation(
        &self,
        samples: &mut Samples,
        part: &super::PartMesh,
        scope: DeviationScope<'_>,
        point: chipwise_kinematics::Point,
        inside: bool,
        permitted_distance: f64,
    ) {
        let distance = if let Some(faces) = scope.faces {
            let Some(hit) = part
                .nearest_surface(point)
                .filter(|hit| faces.contains(&hit.face))
            else {
                return;
            };
            hit.distance
        } else {
            part.distance(point)
        };
        let distance = distance.min(permitted_distance);
        if distance <= self.finish_tolerance {
            return;
        }
        if inside {
            samples.gouge_count += 1;
            samples.gouge_max_mm = samples.gouge_max_mm.max(distance);
        } else {
            samples.leftover_count += 1;
            samples.leftover_max_mm = samples.leftover_max_mm.max(distance);
        }
    }
}
