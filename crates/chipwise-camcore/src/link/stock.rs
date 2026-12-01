use chipwise_contact::{
    BoundaryPoint, BoundaryTriangle, ClearanceScene, ContactBackend, ContactError, DistanceSource,
    ObstacleKind,
};
use chipwise_geom::{Aabb2, Aabb3, Bvh, Point2, Point3, Rigid, Unit3};
use chipwise_stockview::{Grid2, StockView};

/// Height of the single stock column through a point, measured along the tool axis.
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

pub(super) struct BorrowedDistance<'a>(pub(super) &'a dyn DistanceSource);

impl DistanceSource for BorrowedDistance<'_> {
    fn bounds(&self) -> Option<Aabb3> {
        self.0.bounds()
    }

    fn nearest_boundary(&self, point: Point3) -> Option<BoundaryPoint> {
        self.0.nearest_boundary(point)
    }

    fn nearest_boundary_batch(&self, points: &[Point3]) -> Vec<Option<BoundaryPoint>> {
        self.0.nearest_boundary_batch(points)
    }

    fn boundary_candidates(
        &self,
        bounds: &Aabb3,
        visit: &mut dyn FnMut(BoundaryTriangle),
    ) -> Result<(), ContactError> {
        self.0.boundary_candidates(bounds, visit)
    }

    fn boundary_bvh(&self) -> Option<&Bvh<'_>> {
        self.0.boundary_bvh()
    }

    fn contains(&self, point: Point3) -> bool {
        self.0.contains(point)
    }

    fn contains_batch(&self, points: &[Point3]) -> Vec<bool> {
        self.0.contains_batch(points)
    }

    fn signed_distance_is_lipschitz(&self) -> bool {
        self.0.signed_distance_is_lipschitz()
    }

    fn outside_radius(&self, point: Point3, distance: f64) -> f64 {
        self.0.outside_radius(point, distance)
    }
}

pub(super) struct StockScenes<'a> {
    pub(super) source: &'a dyn DistanceSource,
    pub(super) solid: ClearanceScene<'a>,
    pub(super) cuttable: ClearanceScene<'a>,
}

impl<'a> StockScenes<'a> {
    pub(super) fn new(
        source: &'a dyn DistanceSource,
        backend: ContactBackend,
    ) -> Result<Self, ContactError> {
        let mut solid = ClearanceScene::with_backend(backend);
        let mut cuttable = ClearanceScene::with_backend(backend);
        solid.add_source(
            "remaining stock",
            ObstacleKind::Fixture,
            BorrowedDistance(source),
            0.0,
            0.0,
        )?;
        cuttable.add_source(
            "remaining stock",
            ObstacleKind::Stock,
            BorrowedDistance(source),
            0.0,
            0.0,
        )?;
        Ok(Self {
            source,
            solid,
            cuttable,
        })
    }
}
