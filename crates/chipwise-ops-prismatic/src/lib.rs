//! Facing, contour, roughing levels, holes, chamfer, slot, floor, wall and trace.
//!
//! Owned by WP-20 through WP-24.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod adaptive;
pub mod chamfer;
pub mod contour;
pub mod facing;
pub mod floor;
pub mod holes;
pub mod slot;
pub mod trace;
pub mod wall;

use chipwise_geom::{Point3, Unit3};
use chipwise_stockview::{StockBlank, StockError, StockView};

/// Directional material support for a schedule or approach. A model that
/// exceeds its boundary budget can still give a conservative enclosure.
/// Never treat a failed query as proof that the stock is empty.
fn stock_extent(
    stock: &dyn StockView,
    origin: Point3,
    axis: Unit3,
) -> Result<Option<[f64; 2]>, StockError> {
    match stock.material_extent(axis) {
        Err(StockError::BoundaryBudget(_) | StockError::LimitExceeded(_)) => {
            Ok(stock.material_bounds().map(|bounds| {
                let blank = StockBlank::Box(bounds);
                [
                    -blank.support_from(origin, -axis),
                    blank.support_from(origin, axis),
                ]
            }))
        }
        result => {
            let offset = origin.dot(axis.get());
            result.map(|extent| extent.map(|[lo, hi]| [lo - offset, hi - offset]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::{Aabb3, BoundaryBudget, TriMesh};
    use chipwise_stockview::{AnalyticStock, StockModel};

    // A host model with a working enclosure but no native support query.
    struct Unmeshed(AnalyticStock, StockError);

    impl StockModel for Unmeshed {
        fn bounds(&self) -> Aabb3 {
            self.0.bounds()
        }
        fn pitch(&self) -> f64 {
            self.0.pitch()
        }
        fn contains(&self, point: Point3) -> bool {
            self.0.contains(point)
        }
        fn height(&self, point: Point3, direction: Unit3) -> Result<Option<f64>, StockError> {
            StockModel::height(&self.0, point, direction)
        }
        fn mesh(&self) -> Result<Option<TriMesh>, StockError> {
            Err(self.1.clone())
        }
    }

    #[test]
    fn directional_stock_falls_back_only_on_a_budget_error() {
        let blank = StockBlank::Box(Aabb3 {
            min: Point3::ZERO,
            max: Point3::new(6., 4., 3.),
        });
        let mut model = Unmeshed(
            AnalyticStock::new(blank, 0.01).unwrap(),
            StockError::BoundaryBudget(BoundaryBudget::Triangles { limit: 7 }),
        );
        let axis = Unit3::new(Point3::new(-0.6, 0., 0.8)).unwrap();
        let origin = Point3::new(0., 0., 1.);
        let [low, high] = stock_extent(&model, origin, axis).unwrap().unwrap();
        assert!((low + 4.4).abs() < 1e-12 && (high - 1.6).abs() < 1e-12);
        model.1 = StockError::Geometry("invalid boundary".into());
        assert!(matches!(
            stock_extent(&model, origin, axis),
            Err(StockError::Geometry(_))
        ));
    }
}
