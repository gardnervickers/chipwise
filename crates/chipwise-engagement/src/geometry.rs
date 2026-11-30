//! Geometry extensions are immutable and local to one motion program.
//! A geometry describes the continuously rotating cutting envelope in tool
//! coordinates (radius and height above the tip), with the spindle along ±Z.
pub use crate::axial_bands::{AxialBand, AxialBands};
use crate::{Move, Shape, Tool};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Fresh material at this azimuth, including stock cleared on this chord.
/// Radii and axial heights are measured in millimetres in the tool frame.
pub trait ContactProbe {
    /// Length of material intersecting the interval at the requested radius.
    fn length(&mut self, radius: f64, bottom: f64, top: f64) -> f64;
    /// Fresh material at the advancing face. Upward points toward the spindle.
    fn face(&mut self, radius: f64, height: f64, upward: bool) -> bool;
}

#[derive(Clone, Copy, Debug)]
pub struct SectorMotion {
    /// Radial projection of the unit feed vector at the sector midpoint.
    pub radial: f64,
    /// Axial projection of the unit feed vector, positive toward the spindle.
    pub axial: f64,
    /// Sector-average cosine divided by its midpoint value.
    pub mean_cosine: f64,
    pub bands: usize,
    pub rapid: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SectorContact {
    /// Sum of engaged axial heights at this azimuth, in mm.
    pub depth_mm: f64,
    /// Advancing end-face or nose area projected onto XY, per radian.
    pub projected_area_mm2_per_rad: f64,
    /// Fresh volume per unit tip travel, per radian.
    pub swept_area_mm2_per_rad: f64,
    /// Sampled physical overlap of the described envelope on a rapid.
    pub body_overlap: bool,
}

/// Implement both operations for the same finite envelope. `swept_column`
/// appends finite world-Z intervals occupied over the closed chord prefix.
/// At a stationary pose it gives the body’s static cross-section; the engine
/// skips stock removal on dwells and uses the section to check edge stations.
/// The
/// engine owns stock history, angular integration, and rapid semantics.
/// Providers must be deterministic and safe for concurrent read-only use.
pub trait CutterGeometry: Send + Sync {
    /// Bounding radius and maximum axial height. All geometry must lie in
    /// 0..=radius and 0..=height relative to the tool tip.
    fn dimensions(&self) -> (f64, f64);
    fn swept_column(&self, motion: &Move, fraction: f64, x: f64, y: f64, out: &mut Vec<[f64; 2]>);
    fn contact(&self, probe: &mut dyn ContactProbe, motion: SectorMotion) -> SectorContact;
}

#[derive(Default)]
pub struct GeometryCatalog {
    cutters: HashMap<usize, Box<dyn CutterGeometry>>,
}

impl GeometryCatalog {
    /// Obtain a tool handle for moves evaluated with this catalog.
    pub fn register(&mut self, geometry: impl CutterGeometry + 'static) -> Result<Tool, String> {
        let (radius, flute_length) = geometry.dimensions();
        if ![radius, flute_length]
            .iter()
            .all(|x| x.is_finite() && *x > 0.0)
        {
            return Err("geometry requires finite positive bounding radius and height".into());
        }
        // A move accidentally replayed with a different catalog must never
        // resolve to an unrelated cutter with identical bounding dimensions.
        static NEXT_HANDLE: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT_HANDLE
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| "cutter handle space exhausted")?;
        self.cutters.insert(id, Box::new(geometry));
        Ok(Tool {
            radius,
            flute_length,
            shape: Shape::Registered(id),
        })
    }

    pub fn get(&self, id: usize) -> Option<&dyn CutterGeometry> {
        self.cutters.get(&id).map(|g| g.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bounds, EngagementModel, Settings};

    #[test]
    fn same_bounds_in_independent_catalogs_do_not_alias() {
        let mut a = GeometryCatalog::default();
        let mut b = GeometryCatalog::default();
        let tool = a
            .register(
                AxialBands::new(vec![AxialBand {
                    bottom: 0.,
                    top: 2.,
                    radius: 2.,
                }])
                .unwrap(),
            )
            .unwrap();
        b.register(
            AxialBands::new(vec![AxialBand {
                bottom: 1.,
                top: 2.,
                radius: 2.,
            }])
            .unwrap(),
        )
        .unwrap();
        let motion = Move {
            from: [0.; 3],
            to: [2., 0., 0.],
            dir: 1,
            tool: Some(tool),
            rapid: false,
        };
        let stock = Bounds {
            min: [-4.; 3],
            max: [4.; 3],
        };
        let model =
            EngagementModel::with_geometries(vec![stock], vec![motion], Settings::default(), b);
        assert!(matches!(model, Err(ref message) if message.contains("catalog")));
    }
}
