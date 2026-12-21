use std::sync::{Arc, OnceLock};

use chipwise_contact::{ContactBackend, PoseCurve};
use chipwise_geom::{Aabb2, Aabb3, Curve3, Point2, Point3, Rigid, Unit3};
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
        self.view.proves_clear(&Region::Box(bounds), 0.0)
    }

    pub(super) fn excludes_axial_cylinder(&self, start: Point3, end: Point3, radius: f64) -> bool {
        let cylinder = Region::Cylinder { start, end, radius };
        self.view.proves_clear(&cylinder, 0.0)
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

/// A constant pose or a straight descent. Equal endpoint poses alone
/// cannot rule out an intervening arc or change of tool axis.
pub(super) fn entry_column(path: &dyn PoseCurve) -> Option<(Point3, Point3, Unit3)> {
    match path.fixed_curve() {
        Some((Curve3::Line { from, to }, axis)) => {
            let travel = to - from;
            (travel.dot(axis.get()) <= 0.0
                && travel.cross(axis.get()).length() <= super::check::ANGULAR_EPS * travel.length())
            .then_some((from, to, axis))
        }
        Some(_) => None,
        None => {
            let (bounds, axis) = path.fixed_axis_bounds()?;
            (bounds.min == bounds.max).then_some((bounds.min, bounds.max, axis))
        }
    }
}

/// Whole-assembly proof for a fixed-axis column, including either endpoint.
/// Pad the caps as well as the sides. Horizontal faces with zero thickness
/// are covered only when a tested cylinder contains them.
pub(super) fn column_clear(
    stock: &dyn StockView,
    bands: &[chipwise_cutter::BoundingCylinder],
    from: Point3,
    to: Point3,
    axis: Unit3,
    margin: f64,
) -> bool {
    if !margin.is_finite() || margin < 0.0 {
        return false;
    }
    let shift = axis.get() * margin;
    // The probe requires positive tolerance. CuttingBand adds it back
    // along with sampling uncertainty and the axis and arithmetic guards.
    const PROBE_TOLERANCE_MM: f64 = 1e-6;
    !bands.is_empty()
        && bands.iter().all(|band| {
            if !band.z_low.is_finite() || !band.z_high.is_finite() || !band.r_max.is_finite() {
                return false;
            }
            if band.z_low == band.z_high {
                return bands.iter().any(|side| {
                    side.z_high > side.z_low
                        && side.z_low <= band.z_low
                        && side.z_high >= band.z_high
                        && side.r_max >= band.r_max
                });
            }
            chipwise_stockview::CuttingBand {
                from: from - shift,
                to: to - shift,
                axis,
                radius_mm: band.r_max + margin,
                low_mm: band.z_low,
                high_mm: band.z_high + 2.0 * margin,
            }
            .proves_clear(stock, PROBE_TOLERANCE_MM)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_contact::{LinearMove, PolylineMove, ToolPose};
    use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
    use chipwise_stockview::{DexelSettings, DexelStock, StockBlank};

    fn slab() -> DexelStock {
        DexelStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::ZERO,
                max: Point3::new(8., 8., 1.),
            }),
            DexelSettings {
                spacing: Some(0.1),
                finish_tolerance: 0.01,
            },
        )
        .unwrap()
    }

    fn mill() -> Assembly {
        Assembly::new(
            Cutter::new(CutterShape::Flat { diameter: 2. }, 2.).unwrap(),
            AssemblyGeometry {
                stickout: 5.,
                shank_diameter: 4.,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap()
    }

    fn pose(z: f64) -> ToolPose {
        ToolPose {
            tip: Point3::new(4., 4., z),
            axis: Unit3::Z,
        }
    }

    #[test]
    fn station_and_descent_reserve_the_margin_and_sampling_error_at_the_tip() {
        let stock = slab();
        let mill = mill();
        let bands = mill.bounding_cylinders();
        let proof = |a, b, margin| {
            let path = LinearMove::new(pose(a), pose(b), &mill).unwrap();
            let (from, to, axis) = entry_column(&path).unwrap();
            column_clear(&stock, &bands, from, to, axis, margin)
        };
        for start in [None, Some(8.)] {
            let clear = |z, margin| proof(start.unwrap_or(z), z, margin);
            assert!(clear(1.6, 0.4));
            assert!(clear(1.45, 0.));
            // A bare margin fits, but not with the stock's uncertainty.
            assert!(stock.sampling_error() > 0.05);
            assert!(!clear(1.45, 0.4));
            assert!(!clear(0.9, 0.));
            assert!(!clear(1.6, f64::NAN));
        }
        // A thin retained slab between completely clear endpoints.
        assert!(proof(-6., -6., 0.));
        assert!(!proof(8., -6., 0.));
    }

    #[test]
    fn every_band_including_the_shank_must_clear() {
        let stock = slab();
        let bands = mill().bounding_cylinders();
        let at = |x| Point3::new(x, 4., -2.5);
        let clear = |x, margin| column_clear(&stock, &bands, at(x), at(x), Unit3::Z, margin);
        // Only the large shank overlaps the slab at this depth.
        assert!(!clear(-1.5, 0.));
        assert!(clear(-2.25, 0.));
        assert!(!clear(-2.25, 0.4));
        assert!(clear(-2.6, 0.4));
        let mut unsupported = bands;
        unsupported[0].r_max = 10.;
        unsupported[0].z_high = unsupported[0].z_low;
        assert!(!column_clear(
            &stock,
            &unsupported,
            at(-20.),
            at(-20.),
            Unit3::Z,
            0.
        ));
    }

    #[test]
    fn equal_tips_cannot_hide_a_turn_or_an_excursion() {
        let mill = mill();
        let start = pose(3.);
        let linear = |end| LinearMove::new(start, end, &mill).unwrap();
        assert!(
            entry_column(&linear(ToolPose {
                axis: Unit3::X,
                ..start
            }))
            .is_none()
        );
        let loopback = PolylineMove::new(&[start, pose(0.5), start], &mill).unwrap();
        assert!(entry_column(&loopback).is_none());
        assert!(entry_column(&linear(pose(4.))).is_none());
        assert!(
            entry_column(&linear(ToolPose {
                tip: start.tip + Point3::X,
                ..start
            }))
            .is_none()
        );
    }
}
