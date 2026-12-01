use std::sync::{Arc, OnceLock};

use chipwise_contact::{
    BoundaryPoint, BoundaryTriangle, ClearanceScene, ContactBackend, ContactError, DistanceSource,
    ObstacleKind,
};
use chipwise_geom::{Aabb2, Aabb3, Bvh, Point2, Point3, Rigid, TriMesh, Unit3};
use chipwise_stockview::{Grid2, LocalStockClearance, StockDistance, StockView};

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

/// Stock at a fixed-axis operation boundary, with an optional lazy mesh
/// fallback for hole making.
pub(super) struct LocalStock<'a> {
    pub(super) view: &'a dyn StockView,
    pub(super) scoped: Option<&'a LocalStockClearance<'a>>,
    backend: ContactBackend,
    fallback: Option<OnceLock<Result<StockScenes<'a>, String>>>,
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
        self.view.excludes_box(bounds)
    }

    pub(super) fn excludes_axial_cylinder(&self, start: Point3, end: Point3, radius: f64) -> bool {
        self.view.excludes_axial_cylinder(start, end, radius)
    }

    pub(super) fn fallback(&self) -> Result<Option<&StockScenes<'a>>, &str> {
        self.fallback
            .as_ref()
            .map(|fallback| {
                fallback
                    .get_or_init(|| {
                        let source = self
                            .view
                            .distance_source()
                            .map_err(|error| error.to_string())?;
                        StockScenes::from_source(
                            StockSource::Shared(Arc::new(source)),
                            self.backend,
                        )
                        .map_err(|error| error.to_string())
                    })
                    .as_ref()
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

#[derive(Clone)]
pub(super) enum StockSource<'a> {
    Distance(&'a StockDistance<'a>),
    Shared(Arc<StockDistance<'a>>),
}

impl StockSource<'_> {
    fn source(&self) -> &dyn DistanceSource {
        match self {
            Self::Distance(source) => *source,
            Self::Shared(source) => source.as_ref(),
        }
    }

    /// Analytic support of a cylindrical blank, when the stock model has one.
    pub(super) fn cylinder_support(&self, origin: Point3, direction: Unit3) -> Option<f64> {
        match self {
            Self::Distance(source) => source.cylinder_support(origin, direction),
            Self::Shared(source) => source.cylinder_support(origin, direction),
        }
    }
}

impl DistanceSource for StockSource<'_> {
    fn bounds(&self) -> Option<Aabb3> {
        self.source().bounds()
    }

    fn nearest_boundary(&self, point: Point3) -> Option<BoundaryPoint> {
        self.source().nearest_boundary(point)
    }

    fn nearest_boundary_batch(&self, points: &[Point3]) -> Vec<Option<BoundaryPoint>> {
        self.source().nearest_boundary_batch(points)
    }

    fn boundary_candidates(
        &self,
        bounds: &Aabb3,
        visit: &mut dyn FnMut(BoundaryTriangle),
    ) -> Result<(), ContactError> {
        self.source().boundary_candidates(bounds, visit)
    }

    fn boundary_bvh(&self) -> Option<&Bvh<'_>> {
        self.source().boundary_bvh()
    }

    fn fingerprint_mesh(&self) -> Option<&TriMesh> {
        self.source().fingerprint_mesh()
    }

    fn contains(&self, point: Point3) -> bool {
        self.source().contains(point)
    }

    fn contains_batch(&self, points: &[Point3]) -> Vec<bool> {
        self.source().contains_batch(points)
    }

    fn signed_distance_is_lipschitz(&self) -> bool {
        self.source().signed_distance_is_lipschitz()
    }

    fn outside_radius(&self, point: Point3, distance: f64) -> f64 {
        self.source().outside_radius(point, distance)
    }

    fn open_probe(&self, point: Point3, distance: f64) -> (bool, f64) {
        self.source().open_probe(point, distance)
    }
}

pub(super) struct StockScenes<'a> {
    pub(super) source: StockSource<'a>,
    pub(super) solid: ClearanceScene<'a>,
    pub(super) cuttable: ClearanceScene<'a>,
}

impl<'a> StockScenes<'a> {
    pub(super) fn new(
        source: &'a StockDistance<'a>,
        backend: ContactBackend,
    ) -> Result<Self, ContactError> {
        Self::from_source(StockSource::Distance(source), backend)
    }

    fn from_source(source: StockSource<'a>, backend: ContactBackend) -> Result<Self, ContactError> {
        let mut solid = ClearanceScene::with_backend(backend);
        let mut cuttable = ClearanceScene::with_backend(backend);
        solid.add_source(
            "remaining stock",
            ObstacleKind::Fixture,
            source.clone(),
            0.0,
            0.0,
        )?;
        cuttable.add_source(
            "remaining stock",
            ObstacleKind::Stock,
            source.clone(),
            0.0,
            0.0,
        )?;
        Ok(Self {
            solid,
            cuttable,
            source,
        })
    }
}
