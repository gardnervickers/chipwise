//! Spatial and operation scopes for volumetric machining error.

use std::collections::BTreeSet;

use rayon::prelude::*;
use serde::Serialize;

use super::{Material, NEVER_CANCELED, Simulation, part_crossings};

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
        let crossings = part_crossings(grid, part, &NEVER_CANCELED)?;
        let samples = (0..nz)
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
                        let (material, gouge, permitted_distance) =
                            match self.material(point, indices) {
                                Material::Air => continue,
                                Material::Stock => (true, false, f64::INFINITY),
                                Material::Removed { source, .. } => {
                                    let sweep = &self.sweeps[source as usize];
                                    let motion = sweep.motion;
                                    if last_move.is_some_and(|last| motion > last) {
                                        (true, false, f64::INFINITY)
                                    } else {
                                        let operation = self.moves[motion].op;
                                        (
                                            false,
                                            scope.operation.is_none_or(|op| operation == Some(op)),
                                            self.authorized_distance(sweep, point),
                                        )
                                    }
                                }
                            };
                        if material == inside
                            || inside && (!gouge || permitted_distance <= self.finish_tolerance)
                        {
                            continue;
                        }
                        let distance = if let Some(faces) = scope.faces {
                            let Some(hit) = part
                                .nearest_surface(point)
                                .filter(|hit| faces.contains(&hit.face))
                            else {
                                continue;
                            };
                            hit.distance
                        } else {
                            part.distance(point)
                        };
                        let distance = distance.min(permitted_distance);
                        if distance <= self.finish_tolerance {
                            continue;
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
                samples
            })
            .reduce(Samples::default, Samples::merge);
        let volume = grid.pitch.into_iter().product::<f64>();
        Ok(DeviationMetrics {
            leftover_max_mm: samples.leftover_max_mm,
            leftover_volume_mm3: samples.leftover_count as f64 * volume,
            gouge_max_mm: samples.gouge_max_mm,
            gouge_volume_mm3: samples.gouge_count as f64 * volume,
        })
    }
}
