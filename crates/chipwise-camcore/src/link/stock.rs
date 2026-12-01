use chipwise_contact::{
    ClearanceScene, ContactBackend, ContactError, DistanceSource, ObstacleKind,
};
use chipwise_geom::{Aabb3, Point3};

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
        solid.add_source("remaining stock", ObstacleKind::Fixture, source, 0.0, 0.0)?;
        cuttable.add_source("remaining stock", ObstacleKind::Stock, source, 0.0, 0.0)?;
        Ok(Self {
            source,
            solid,
            cuttable,
        })
    }
}
