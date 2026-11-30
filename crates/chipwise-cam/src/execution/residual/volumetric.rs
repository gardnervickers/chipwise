//! Preserve native machining intent and the exact cells represented by legacy reviews.

use super::{Bore, Intent, Review, Tab};
use crate::Bounds;
use camlib::{
    planar::{ConstructionOptions, PlanarRegion},
    stock::Stock,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::ops::RangeInclusive;

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct SavedScope {
    keepouts: Vec<Bounds>,
    skipped_bores: Vec<Bore>,
    through_profiles: Vec<PlanarRegion>,
    tabs: Vec<Tab>,
    held_to: Option<f64>,
    opposite_exterior: Option<(f64, f64)>,
    grid: Option<ReviewedColumns>,
}

#[derive(Deserialize, Serialize)]
struct ReviewedColumns {
    origin: [f64; 2],
    dimensions: [usize; 2],
    pitch: [f64; 2],
    residual: BTreeMap<usize, [f64; 2]>,
    opposing: BTreeMap<usize, f64>,
    /// One upper height per native column, with X varying fastest.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    upper_mm: Vec<f64>,
}

impl ReviewedColumns {
    fn index(&self, point: [f64; 3]) -> Option<usize> {
        let index = std::array::from_fn::<_, 2, _>(|axis| {
            ((point[axis] - self.origin[axis]) / self.pitch[axis]).floor()
        });
        (0..2)
            .all(|axis| index[axis] >= 0. && index[axis] < self.dimensions[axis] as f64)
            .then(|| index[0] as usize + index[1] as usize * self.dimensions[0])
    }

    fn cell_window(&self, axis: usize, value: f64, extent: f64) -> Option<RangeInclusive<usize>> {
        let cell = |coordinate: f64| ((coordinate - self.origin[axis]) / self.pitch[axis]).floor();
        let lo = cell(value - extent);
        let hi = cell(value + extent);
        let count = self.dimensions[axis];
        (count > 0 && hi >= 0.0 && lo < count as f64)
            .then(|| lo.max(0.0) as usize..=hi.min(count.saturating_sub(1) as f64) as usize)
    }
}

/// The native setup's material-review policy in setup coordinates.
pub struct StockReviewScope {
    intent: Intent,
    grid: Option<ReviewedColumns>,
}

impl StockReviewScope {
    /// Rehydrate the scope included with a checked native setup report.
    pub fn from_evidence(evidence: &Value) -> Result<Self, String> {
        let scope: SavedScope = if evidence.is_null() {
            SavedScope::default()
        } else {
            SavedScope::deserialize(evidence).map_err(|e| e.to_string())?
        };
        if scope.grid.as_ref().is_some_and(|grid| {
            let [nx, ny] = grid.dimensions;
            !grid.upper_mm.is_empty() && nx.checked_mul(ny) != Some(grid.upper_mm.len())
        }) {
            return Err("Invalid stock review height bounds".into());
        }
        let through_profiles = scope
            .through_profiles
            .iter()
            .map(|region| region.prepare(ConstructionOptions::default()))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            intent: Intent {
                keepouts: scope.keepouts,
                skipped_bores: scope.skipped_bores,
                tabs: scope.tabs,
                through_profiles,
                held_to: scope.held_to,
                opposite_exterior: scope.opposite_exterior,
                ..Intent::default()
            },
            grid: scope.grid,
        })
    }

    /// Whether excess at this point belongs to the setup's machining scope.
    /// The witness is the nearest design surface in the same frame.
    pub fn includes(&self, point: [f64; 3], witness: [f64; 3]) -> bool {
        let [x, y, z] = point;
        let protected = self
            .intent
            .permits_extent([x, y, x, y], [z, z], z.min(witness[2]));
        !protected
            && !self.grid.as_ref().is_some_and(|grid| {
                grid.index(point)
                    .and_then(|index| grid.opposing.get(&index))
                    .is_some_and(|upper| z <= *upper + 1e-6)
            })
    }

    /// Whether the point is in a definite excess interval already represented
    /// by a native heightfield review region.
    pub fn represents(&self, point: [f64; 3]) -> bool {
        self.grid.as_ref().is_some_and(|grid| {
            grid.index(point)
                .and_then(|index| grid.residual.get(&index))
                .is_some_and(|[lo, hi]| point[2] >= lo - 1e-6 && point[2] <= hi + 1e-6)
        })
    }

    /// Match a volumetric sample to a represented reference interval within
    /// the supplied transverse projection radius and half voxel height.
    pub fn represents_near(&self, point: [f64; 3], radius: f64, half_height: f64) -> bool {
        let Some(grid) = &self.grid else {
            return false;
        };
        let [x, y, z] = point;
        let Some((columns, rows)) = grid
            .cell_window(0, x, radius)
            .zip(grid.cell_window(1, y, radius))
        else {
            return false;
        };
        rows.into_iter().any(|row| {
            columns.clone().any(|column| {
                let index = row * grid.dimensions[0] + column;
                let Some(&[low, high]) = grid.residual.get(&index) else {
                    return false;
                };
                if z + half_height < low || z - half_height > high {
                    return false;
                }
                let distance = |axis: usize, index: usize| {
                    let min = grid.origin[axis] + grid.pitch[axis] * index as f64;
                    (min - point[axis])
                        .max(point[axis] - (min + grid.pitch[axis]))
                        .max(0.0)
                };
                distance(0, column).hypot(distance(1, row)) <= radius + 1e-9
            })
        })
    }

    /// Half the diagonal of a native heightfield cell.
    pub fn transverse_uncertainty_mm(&self) -> f64 {
        self.grid.as_ref().map_or(0.0, |grid| {
            let [x, y] = grid.pitch;
            x.hypot(y) * 0.5
        })
    }

    /// Whether any overlapping native column's upper bound permits stock
    /// in the sampled footprint. Checked plans persist these exact bounds.
    pub fn reference_admits(&self, point: [f64; 3], half_pitch: [f64; 3]) -> bool {
        let Some(grid) = &self.grid else {
            return false;
        };
        let [x, y, z] = point;
        let Some((columns, rows)) =
            grid.cell_window(0, x, half_pitch[0])
                .zip(grid.cell_window(1, y, half_pitch[1]))
        else {
            return false;
        };
        rows.into_iter().any(|row| {
            columns.clone().any(|column| {
                grid.upper_mm
                    .get(row * grid.dimensions[0] + column)
                    .is_some_and(|upper| z <= upper + half_pitch[2])
            })
        })
    }
}

impl Intent {
    pub(in crate::execution) fn volumetric_scope(
        &self,
        stock: &Stock,
        review: Option<&Review>,
    ) -> Value {
        let [x, y, _] = stock.spec().min_mm;
        let grid = review.map(|review| ReviewedColumns {
            origin: [x, y],
            dimensions: stock.dimensions(),
            pitch: stock.cell_widths_mm(),
            residual: review
                .grid
                .iter()
                .map(|(&i, cell)| (i, [cell.target[1], cell.actual[0]]))
                .collect(),
            opposing: review.opposing_cells.iter().copied().collect(),
            upper_mm: stock.cells().iter().map(|cell| cell.upper_mm).collect(),
        });
        serde_json::to_value(SavedScope {
            keepouts: self.keepouts.clone(),
            skipped_bores: self.skipped_bores.clone(),
            through_profiles: self.through_sources.clone(),
            tabs: self.tabs.clone(),
            held_to: self.held_to,
            opposite_exterior: self.opposite_exterior,
            grid,
        })
        .expect("checked stock review scope")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_scope_keeps_the_same_native_height_proof_after_serializing() {
        let stock = Stock::new(camlib::stock::StockSpec {
            version: 1,
            units: "mm".into(),
            min_mm: [0.; 3],
            max_mm: [4.; 3],
            cell_size_mm: 0.5,
            max_cells: 1024,
        })
        .unwrap();
        let evidence = Intent::default().volumetric_scope(&stock, Some(&Review::default()));
        let restored: Value =
            serde_json::from_slice(&serde_json::to_vec(&evidence).unwrap()).unwrap();
        let hot = StockReviewScope::from_evidence(&evidence).unwrap();
        let cold = StockReviewScope::from_evidence(&restored).unwrap();
        let pitch = [0.25; 3];
        assert_eq!(
            hot.transverse_uncertainty_mm(),
            cold.transverse_uncertainty_mm()
        );
        for (point, admitted) in [
            ([2.0, 2.0, 4.125], true),
            ([2.0, 2.0, 4.375], false),
            ([5.0, 2.0, 2.0], false),
        ] {
            assert_eq!(hot.reference_admits(point, pitch), admitted);
            assert_eq!(cold.reference_admits(point, pitch), admitted);
        }
        let mut legacy = evidence;
        legacy["grid"].as_object_mut().unwrap().remove("upper_mm");
        assert!(
            !StockReviewScope::from_evidence(&legacy)
                .unwrap()
                .reference_admits([2.0, 2.0, 4.125], pitch)
        );
    }
}
