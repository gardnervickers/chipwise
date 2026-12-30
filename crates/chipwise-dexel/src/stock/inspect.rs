//! Quantitative reducers over conservative classifications of a single
//! commanded prefix. No raster, projection votes or sampled contours enter.
//! Coordinates, heights and lengths are local millimetres. The supplied
//! coefficients define the frame map, including any rounding in those inputs.

use super::proof::{Bounds, Budget, Class, Domain, Prefix, Reason, Stop};
use chipwise_geom::array::Point;

mod interval;
mod peak;
mod region;
mod window;

pub use window::{SweepRange, Window};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Floor<'a> {
    /// Height c + ax + by + dxx + exy + fyy. Empty trim selects the
    /// whole rectangle. Otherwise select the union of closed triangles.
    Quadratic {
        constant: f64,
        linear: [f64; 2],
        square: [f64; 3],
        trim: &'a [[[f64; 2]; 3]],
    },
    /// Each projected triangle is measured against its own linear floor.
    /// Overlaps contribute the larger excess. Vertical facets are invalid.
    Triangles(&'a [[Point; 3]]),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Metric<'a> {
    /// Is there any material in the closed domain?
    Any,
    /// Is the entire closed domain strictly in material?
    All,
    /// Intrinsic length, area or volume. Width is in the output units.
    Measure { width: f64 },
    /// Maximum local coordinate of material, if it exists.
    Maximum { axis: usize, width: f64 },
    /// First connected length on a segment, starting from its minimum.
    Attached { width: f64 },
    /// Maximum nonnegative excess over floor plus allowance, vertically
    /// through the entire blank. Domain Z bounds are ignored. This includes
    /// floating material. It says nothing about gouges or reachability.
    Peak {
        floor: Floor<'a>,
        allowance_mm: f64,
        error_mm: f64,
        limit_mm: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request<'a> {
    pub domain: Domain,
    pub metric: Metric<'a>,
    /// Optional independent bound on input errors. This is not a
    /// displacement guarantee for the resulting stock boundary.
    pub source_precision_mm: Option<f64>,
}

impl Request<'_> {
    pub fn point(point: Point) -> Self {
        Self::region(point, point)
    }

    pub fn region(min: Point, max: Point) -> Self {
        Self {
            domain: Domain {
                origin: [0.; 3],
                axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
                local: Bounds { min, max },
            },
            metric: Metric::Any,
            source_precision_mm: None,
        }
    }

    fn validate(self) -> Result<(), Stop> {
        self.domain.enclosure()?;
        let bounds = self.domain.local;
        let valid = match self.metric {
            Metric::Any | Metric::All => true,
            Metric::Measure { width } => dimension(bounds) > 0 && positive_or_zero(width),
            Metric::Maximum { axis, width } => axis < 3 && positive_or_zero(width),
            Metric::Attached { width } => dimension(bounds) == 1 && positive_or_zero(width),
            Metric::Peak {
                allowance_mm,
                error_mm,
                limit_mm,
                ..
            } => {
                (0..2).all(|i| bounds.min[i] < bounds.max[i])
                    && allowance_mm.is_finite()
                    && positive_or_zero(error_mm)
                    && positive_or_zero(limit_mm)
            }
        };
        if !valid || !self.source_precision_mm.is_none_or(positive_or_zero) {
            return Err(Stop::Invalid);
        }
        Ok(())
    }
}

fn positive_or_zero(x: f64) -> bool {
    x.is_finite() && x >= 0.
}

fn dimension(bounds: Bounds) -> usize {
    (0..3).filter(|&i| bounds.min[i] < bounds.max[i]).count()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Presence {
    Material,
    Clear,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Witness {
    pub local: Point,
    /// An outward enclosure of the point in the source frame.
    pub source: Bounds,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval {
    pub low: f64,
    pub high: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Units {
    Mm,
    Mm2,
    Mm3,
}

/// Only the selected question is refined. Incidental witnesses also
/// answer one-sided membership questions. Peak never implies a complete
/// membership answer over a 3D domain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measurement {
    pub any: Presence,
    pub all: Option<bool>,
    pub solid: Option<Witness>,
    pub air: Option<Witness>,
    pub interval: Option<Interval>,
    pub units: Option<Units>,
    /// Whether the requested metric width or threshold was settled.
    pub achieved: bool,
    /// No strict air was proved before the end of the attachment segment.
    pub censored: bool,
    /// Upper bound on unresolved peak footprint area. May count overlaps.
    pub unresolved_area_mm2: Option<f64>,
    pub reason: Option<Reason>,
    pub source_error_mm: Option<f64>,
    pub source_met: Option<bool>,
    pub tiles: usize,
}

impl Measurement {
    pub fn unknown(reason: Reason) -> Self {
        Self {
            any: Presence::Unknown,
            all: None,
            solid: None,
            air: None,
            interval: None,
            units: None,
            achieved: false,
            censored: false,
            unresolved_area_mm2: None,
            reason: Some(reason),
            source_error_mm: None,
            source_met: None,
            tiles: 0,
        }
    }

    fn witness(&mut self, domain: Domain, point: Point, solid: bool) -> Result<(), Stop> {
        let witness = Witness {
            local: point,
            source: at(domain, point).enclosure()?,
        };
        if solid {
            self.solid = Some(witness);
            self.any = Presence::Material;
        } else {
            self.air = Some(witness);
            self.all = Some(false);
        }
        Ok(())
    }
}

fn at(domain: Domain, point: Point) -> Domain {
    Domain {
        local: Bounds {
            min: point,
            max: point,
        },
        ..domain
    }
}

struct Query<'a, 'b> {
    prefix: &'a Prefix,
    budget: &'a mut Budget<'b>,
    result: Measurement,
    domain: Domain,
}

impl Query<'_, '_> {
    fn classify(&mut self, bounds: Bounds) -> Result<Class, Stop> {
        self.budget.charge(1)?;
        self.result.tiles += 1;
        self.prefix.classify_oriented(
            Domain {
                local: bounds,
                ..self.domain
            },
            self.budget,
        )
    }
}

/// Reduce an immutable prefix, charging this request and all refinement
/// to one session. The fixed unknown response needs no dynamic storage.
/// A caller missing any part of history passes that cause instead of a
/// reconstructed prefix. Invalid inputs and cancellation yield no result.
pub fn measure(
    prefix: Result<&Prefix, Reason>,
    request: Request<'_>,
    budget: &mut Budget<'_>,
) -> Result<Measurement, Stop> {
    request.validate()?;
    let before = budget.stats().bytes;
    let evaluation = (|| {
        budget.charge(1)?;
        budget.reserve(size_of::<Measurement>())?;
        if let Metric::Peak { floor, .. } = request.metric {
            floor.validate(budget)?;
        }
        let prefix = prefix.map_err(Stop::Unknown)?;
        prefix.ready(budget)?;
        let mut query = Query {
            prefix,
            budget,
            result: Measurement::unknown(Reason::Boundary),
            domain: request.domain,
        };
        let progress = match request.metric {
            Metric::Peak {
                floor,
                allowance_mm,
                error_mm,
                limit_mm,
            } => query.peak(floor, allowance_mm, error_mm, limit_mm),
            metric => query.region(metric),
        };
        match progress {
            Err(Stop::Unknown(reason)) => query.result.reason = Some(reason),
            Err(stop) => return Err(stop),
            Ok(()) if query.result.achieved => query.result.reason = None,
            Ok(()) => {}
        }
        Ok(query.result)
    })();
    budget.release(budget.stats().bytes - before);
    let mut result = match evaluation {
        Ok(result) => result,
        Err(Stop::Unknown(reason)) => Measurement::unknown(reason),
        Err(stop) => return Err(stop),
    };
    if let Err(Stop::Canceled) = budget.charge(0) {
        return Err(Stop::Canceled);
    }
    result.source_error_mm = prefix.ok().and_then(Prefix::uncertainty);
    result.source_met = request
        .source_precision_mm
        .map(|max| result.source_error_mm.is_some_and(|error| error <= max));
    Ok(result)
}

#[cfg(test)]
mod tests;
