use std::sync::{Arc, OnceLock};

use chipwise_contact::ContactBackend;
use chipwise_geom::{Aabb2, Aabb3, Point2, Point3, Rigid, Unit3};
use chipwise_stockview::{Grid2, LocalStockClearance, Region, StockScenes, StockView};

/// Measure the stock column through a reported location along the tool axis.
pub(super) fn stock_height(stock: &dyn StockView, point: Point3, axis: Unit3) -> Option<f64> {
    let (u, v) = axis.any_orthonormal_pair();
    let frame = Rigid::from_axes(point, u, v, 1e-9).ok()?;
    let cell = Grid2::new(
        Aabb2 {
            min: -Point2::ONE,
            max: Point2::ONE,
        },
        [1, 1],
    )
    .ok()?;
    stock.heightfield(&frame, cell).ok()?.heights_mm[0]
}

/// Minimum travel margin over stock that the operation has not cut, in mm.
/// A grazing contact can fall between sampled rays, and replay may use
/// another sampling grid. Reserve at least half a cell's space diagonal
/// at the coarsest pitch, or the model's declared error if larger, plus
/// tolerance. This accounts for sampling near a resolved boundary, not a
/// feature absent from the stock model. Exact stock needs no such reserve.
pub fn travel_clearance(stock: Option<&dyn StockView>, tolerance: f64) -> f64 {
    let Some(stock) = stock else {
        return 0.0;
    };
    let diagonal = stock
        .sampling_pitch()
        .map_or(0.0, |pitch| 0.5 * 3.0_f64.sqrt() * pitch);
    let error = stock.sampling_error().max(diagonal);
    if error > 0.0 { error + tolerance } else { 0.0 }
}

/// Stock at a fixed-axis operation boundary, with an optional lazy mesh
/// fallback for hole making.
pub(super) struct LocalStock<'a> {
    pub(super) view: &'a dyn StockView,
    pub(super) scoped: Option<&'a LocalStockClearance<'a>>,
    backend: ContactBackend,
    fallback: Option<OnceLock<Result<Arc<StockScenes<'a>>, String>>>,
}

impl<'a> LocalStock<'a> {
    pub(super) fn new(
        view: &'a dyn StockView,
        allow_boundary_fallback: bool,
        backend: ContactBackend,
    ) -> Self {
        Self {
            view,
            scoped: None,
            backend,
            fallback: allow_boundary_fallback.then(OnceLock::new),
        }
    }

    pub(super) fn with_scope(mut self, scoped: Option<&'a LocalStockClearance<'a>>) -> Self {
        self.scoped = scoped;
        self
    }

    pub(super) fn allows_boundary_fallback(&self) -> bool {
        self.fallback.is_some()
    }

    pub(super) fn excludes(&self, bounds: Aabb3) -> bool {
        self.view.probe(&Region::Box(bounds), 0.0).is_clear()
    }

    pub(super) fn excludes_axial_cylinder(&self, start: Point3, end: Point3, radius: f64) -> bool {
        let cylinder = Region::Cylinder { start, end, radius };
        self.view.probe(&cylinder, 0.0).is_clear()
    }

    pub(super) fn fallback(&self) -> Result<Option<&StockScenes<'a>>, &str> {
        self.fallback
            .as_ref()
            .map(|fallback| {
                fallback
                    .get_or_init(|| {
                        self.view
                            .clearance_scenes(self.backend)
                            .map_err(|e| e.to_string())
                    })
                    .as_ref()
                    .map(Arc::as_ref)
                    .map_err(String::as_str)
            })
            .transpose()
    }
}

pub(super) fn corners(bounds: Aabb3) -> [Point3; 8] {
    let [min, max] = [bounds.min, bounds.max];
    std::array::from_fn(|i| {
        Point3::new(
            if i & 1 == 0 { min.x } else { max.x },
            if i & 2 == 0 { min.y } else { max.y },
            if i & 4 == 0 { min.z } else { max.z },
        )
    })
}
