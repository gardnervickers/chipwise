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
