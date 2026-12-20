use super::{
    Aabb3, BoundingCylinder, Cell, Curve3, Point3, PoseCurve, Region, StockView, Sweep, ToolPose,
    Unit3, band_sweep, box_is_clear, cutting_cylinder,
};
use crate::{Presence, clearance::probe_sweep::PROBE_TOLERANCE_MM, probe::sweep_axis};

/// A closed cylindrical band translated along a straight line in part-frame
/// millimetres. The fixed tool axis points from the tip to the spindle.
/// At fraction `t` the tip is `from.lerp(to, t)`. Equal endpoints query
/// a single pose, reported as fraction zero. Radius must be positive and
/// the finite axial heights must satisfy `0 <= low_mm < high_mm`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CuttingBand {
    pub from: Point3,
    pub to: Point3,
    pub axis: Unit3,
    pub radius_mm: f64,
    pub low_mm: f64,
    pub high_mm: f64,
}

/// Evidence from one immutable stock snapshot. A positive identifies one
/// point at one pose. Only `Clear` describes the entire swept volume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BandObservation {
    /// The model certifies the whole band clear along the move.
    Clear,
    /// The model reports material, without a certified interior margin.
    Sampled { fraction: f64, point: Point3 },
    /// A conservative margin inside both the tool band and material, after
    /// accounting for model sampling uncertainty and roundoff.
    Interior {
        fraction: f64,
        point: Point3,
        margin_mm: f64,
    },
    /// The input or the available evidence does not settle the question.
    Unresolved,
}

// The sweep clips its cells to the requested tips, radius and height. Its
// local offsets, extents and projected chords then combine those terms
// before taking squared norms. Reserve room for those intermediate sums,
// including all three squared components.
fn supports_squared_geometry(scale: f64) -> bool {
    let extent = 16.0 * scale;
    (extent * extent).is_finite()
}

impl CuttingBand {
    /// Ask for a whole-volume certificate, compensating for the probe's
    /// positive tolerance and the stock's sampling allowance on all faces.
    /// False includes unknown.
    pub fn proves_clear(self, stock: &dyn StockView, tolerance_mm: f64) -> bool {
        let Some(band) = self.checked() else {
            return false;
        };
        let Some(error) = band.sampling_error(stock) else {
            return false;
        };
        band.probe_region(tolerance_mm, error)
            .is_some_and(|region| stock.proves_clear(&region, tolerance_mm))
    }

    /// Clearance at the model's stock resolution. The probe can leave
    /// material within its sampling allowance. Adaptive uses this policy
    /// for the portion of a prepared straight leg above its axial limit.
    pub fn clear_at_stock_resolution(self, stock: &dyn StockView, tolerance_mm: f64) -> bool {
        self.checked()
            .and_then(|band| {
                band.sampling_error(stock)?;
                band.probe_region(tolerance_mm, 0.0)
            })
            .is_some_and(|region| stock.proves_clear(&region, tolerance_mm))
    }

    /// Seek a certificate or a located positive. Search is bounded and can
    /// miss real contact. The same view's [StockView::sampling_error] and
    /// [StockView::sampling_pitch] give the precision of the model.
    pub fn observe(self, stock: &dyn StockView) -> BandObservation {
        let Some(band) = self.checked() else {
            return BandObservation::Unresolved;
        };
        let Some(error) = band.sampling_error(stock) else {
            return BandObservation::Unresolved;
        };
        let mut first = BandObservation::Unresolved;
        if let Some(region) = band.probe_region(PROBE_TOLERANCE_MM, error) {
            match stock.probe(&region, PROBE_TOLERANCE_MM).presence {
                Presence::Clear => return BandObservation::Clear,
                Presence::Material {
                    witness, fraction, ..
                } => {
                    let fraction = fraction.or_else(|| (band.travel == 0.0).then_some(0.0));
                    if let Some(fraction) = fraction.filter(|t| (0.0..=1.0).contains(t)) {
                        first = band.sample(stock, error, fraction, witness);
                        if matches!(first, BandObservation::Interior { .. }) {
                            return first;
                        }
                    }
                }
                _ => {}
            }
        }
        let Some(bounds) = stock.material_bounds() else {
            return match first {
                BandObservation::Unresolved => BandObservation::Clear,
                hit => hit,
            };
        };
        let box_pad = if error > 0.0 {
            error + 64.0 * f64::EPSILON * (band.scale + error)
        } else {
            0.0
        };
        let Some(sweep) = Sweep::new(stock, bounds, &band, Some(band.tip_bounds()), 0.0, |cell| {
            // A sampled box verdict can leave material within the stock's
            // allowance of its boundary. Prior-cut coverage is tested
            // separately by Sweep on the actual closed cell.
            box_is_clear(stock, cell.expanded(box_pad))
        }) else {
            return first;
        };
        match band_sweep(sweep, band.cylinder(), self.axis.get()) {
            Cell::Clear if first == BandObservation::Unresolved => return BandObservation::Clear,
            Cell::Occupied { tip, point } => {
                let cell_sample = band.sample(stock, error, band.fraction(tip.tip), point);
                if matches!(cell_sample, BandObservation::Interior { .. }) {
                    return cell_sample;
                }
                if first == BandObservation::Unresolved {
                    first = cell_sample;
                }
            }
            _ => {}
        }
        band.search(stock, error, first)
    }

    fn checked(self) -> Option<CheckedBand> {
        let scale =
            1.0 + self.from.abs().max(self.to.abs()).max_element() + self.high_mm + self.radius_mm;
        let length_squared = (self.to - self.from).length_squared();
        (self.from.is_finite()
            && self.to.is_finite()
            && supports_squared_geometry(scale)
            && (self.axis.get().length_squared() - 1.0).abs() <= 16.0 * f64::EPSILON
            && self.radius_mm.is_finite()
            && self.radius_mm > 0.0
            && self.low_mm.is_finite()
            && self.low_mm >= 0.0
            && self.high_mm.is_finite()
            && self.high_mm > self.low_mm
            && length_squared.is_finite()
            && (length_squared >= f64::MIN_POSITIVE || self.from == self.to))
            .then_some(CheckedBand {
                request: self,
                scale,
                travel: length_squared.sqrt(),
            })
    }
}

struct CheckedBand {
    request: CuttingBand,
    scale: f64,
    travel: f64,
}

impl CheckedBand {
    fn tip_bounds(&self) -> Aabb3 {
        Aabb3 {
            min: self.request.from.min(self.request.to),
            max: self.request.from.max(self.request.to),
        }
        .expanded(64.0 * f64::EPSILON * self.scale)
    }

    fn cylinder(&self) -> BoundingCylinder {
        cutting_cylinder(
            self.request.low_mm,
            self.request.high_mm,
            self.request.radius_mm,
        )
    }

    fn sampling_error(&self, stock: &dyn StockView) -> Option<f64> {
        let error = stock.sampling_error();
        (error.is_finite() && error >= 0.0 && supports_squared_geometry(self.scale + error))
            .then_some(error)
    }

    fn probe_region(&self, tolerance: f64, sampling_error: f64) -> Option<Region> {
        if !tolerance.is_finite() || tolerance <= 0.0 {
            return None;
        }
        let CuttingBand {
            from,
            to,
            axis,
            radius_mm,
            low_mm,
            high_mm,
        } = self.request;
        let snapped = sweep_axis(axis);
        // Compare the original axis with the stock probe's axis. At any
        // original pose, rotating the local cylinder into this probe frame
        // can shift a point in either axial or radial direction.
        let axis_shift = (axis.get() - snapped.get()).length() * (high_mm + radius_mm);
        let inset = tolerance + sampling_error;
        let pad = inset + 64.0 * f64::EPSILON * (self.scale + inset) + 2.0 * axis_shift;
        let shift = (low_mm - pad) * snapped.get();
        let from = from + shift;
        let to = to + shift;
        let radius = radius_mm + pad;
        let flute = high_mm - low_mm + 2.0 * pad;
        if !from.is_finite()
            || !to.is_finite()
            || !radius.is_finite()
            || !flute.is_finite()
            || !supports_squared_geometry(from.abs().max(to.abs()).max_element() + radius + flute)
            || radius - inset <= 0.0
            || flute - 2.0 * inset <= 0.0
        {
            return None;
        }
        Some(Region::FlatCutterSweep {
            from,
            to,
            axis: snapped,
            radius,
            flute,
        })
    }

    fn fraction(&self, tip: Point3) -> f64 {
        if self.travel == 0.0 {
            return 0.0;
        }
        let delta = self.request.to - self.request.from;
        let dominant = delta.abs().max_position();
        ((tip[dominant] - self.request.from[dominant]) / delta[dominant]).clamp(0.0, 1.0)
    }

    fn sample(
        &self,
        stock: &dyn StockView,
        sampling_error: f64,
        fraction: f64,
        point: Point3,
    ) -> BandObservation {
        let fraction = if self.travel == 0.0 { 0.0 } else { fraction };
        let pose = self.pose(fraction);
        let axis = pose.axis.get();
        let offset = point - pose.tip;
        let z = offset.dot(axis);
        let radial = (offset - axis * z).length();
        let reserve = 128.0 * f64::EPSILON * (self.scale + point.abs().max_element());
        let band_depth = (self.request.radius_mm - radial)
            .min(z - self.request.low_mm)
            .min(self.request.high_mm - z);
        // A norm rounded onto the rim cannot confirm membership, even
        // when the point itself is known to be inside the stock.
        if !point.is_finite()
            || !z.is_finite()
            || !radial.is_finite()
            || !band_depth.is_finite()
            || band_depth <= reserve
        {
            return BandObservation::Unresolved;
        }
        let Ok(sample) = stock.occupied(point) else {
            return BandObservation::Unresolved;
        };
        if !sample.inside
            || stock.proves_clear(
                &Region::CutHistoryBox(Aabb3 {
                    min: point,
                    max: point,
                }),
                0.0,
            )
        {
            return BandObservation::Unresolved;
        }
        if let Some(distance) = sample.distance_lower_bound_mm.filter(|d| d.is_finite()) {
            let margin = (distance - sampling_error).min(band_depth) - reserve;
            if margin.is_finite() && margin > 0.0 {
                return BandObservation::Interior {
                    fraction,
                    point,
                    margin_mm: margin,
                };
            }
        }
        BandObservation::Sampled { fraction, point }
    }

    fn search(
        &self,
        stock: &dyn StockView,
        sampling_error: f64,
        mut best: BandObservation,
    ) -> BandObservation {
        let axis = self.request.axis;
        let up = axis.get();
        let delta = self.request.to - self.request.from;
        let (u, v) = axis.any_orthonormal_pair();
        let (u, v) = (u.get(), v.get());
        let travel = Unit3::new(up.cross(delta))
            .and_then(|v| Unit3::new(v.get().cross(up)).map(|u| (u.get(), v.get())));
        let diagonal = std::f64::consts::FRAC_1_SQRT_2;
        let rim = [
            u,
            -u,
            v,
            -v,
            (u + v) * diagonal,
            (u - v) * diagonal,
            (-u + v) * diagonal,
            (-u - v) * diagonal,
        ];
        let (along, across) = travel.unwrap_or((rim[4], rim[5]));
        let motion_rim = [along, -along, across, -across];
        let half = [u, -u, v, -v];
        // Cover the ends early and interleave later stations. Each station
        // tests three axial levels and 17 points per disk (510 total).
        let stations = [
            0.0, 1.0, 0.5, 0.25, 0.75, 0.125, 0.875, 0.375, 0.625, 0.9375,
        ];
        let stationary = self.travel == 0.0;
        for fraction in stations
            .into_iter()
            .take(if stationary { 1 } else { stations.len() })
        {
            let tip = self.pose(fraction).tip;
            for axial in [0.5, 0.125, 0.875] {
                let height =
                    self.request.low_mm + axial * (self.request.high_mm - self.request.low_mm);
                let base = tip + up * height;
                let probes = rim
                    .into_iter()
                    .chain(motion_rim)
                    .map(|spoke| base + spoke * (0.999 * self.request.radius_mm))
                    .chain(half.map(|spoke| base + spoke * (0.5 * self.request.radius_mm)));
                for point in std::iter::once(base).chain(probes) {
                    match self.sample(stock, sampling_error, fraction, point) {
                        hit @ BandObservation::Interior { .. } => return hit,
                        hit @ BandObservation::Sampled { .. }
                            if best == BandObservation::Unresolved =>
                        {
                            best = hit;
                        }
                        _ => {}
                    }
                }
            }
        }
        best
    }
}

impl PoseCurve for CheckedBand {
    fn pose(&self, fraction: f64) -> ToolPose {
        ToolPose {
            tip: self.request.from.lerp(self.request.to, fraction),
            axis: self.request.axis,
        }
    }

    fn displacement_bound(&self, start: f64, end: f64) -> f64 {
        self.travel * (end - start) + 64.0 * f64::EPSILON * self.scale
    }

    fn fixed_curve(&self) -> Option<(Curve3, Unit3)> {
        Some((
            Curve3::Line {
                from: self.request.from,
                to: self.request.to,
            },
            self.request.axis,
        ))
    }

    fn fixed_axis_bounds(&self) -> Option<(Aabb3, Unit3)> {
        Some((self.tip_bounds(), self.request.axis))
    }
}
