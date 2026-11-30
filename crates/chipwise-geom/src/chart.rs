//! The geometry of two-dimensional coordinates and their offset levels in the part frame.

use crate::{Aabb2, Chart, GeomError, Part, Point2, Point3, Rigid, Unit2, Unit3, Vec2};

/// Coordinate lengths under a symmetric positive-definite first fundamental form.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metric2 {
    /// Squared stretch in the first chart coordinate.
    pub uu: f64,
    /// Mixed coefficient.
    pub uv: f64,
    /// Squared stretch in the second chart coordinate.
    pub vv: f64,
}

impl Metric2 {
    /// Metric for an isometric chart.
    pub const IDENTITY: Self = Self {
        uu: 1.0,
        uv: 0.0,
        vv: 1.0,
    };

    /// Part-frame length of a local chart displacement.
    pub fn length(self, delta: Vec2) -> f64 {
        (self.uu * delta.x * delta.x
            + 2.0 * self.uv * delta.x * delta.y
            + self.vv * delta.y * delta.y)
            .sqrt()
    }

    /// Part-frame separation per unit chart separation between parallel lines.
    /// Supply a unit chart-space line tangent.
    pub fn transverse_stretch(self, tangent: Vec2) -> f64 {
        (self.uu * self.vv - self.uv * self.uv).sqrt() / self.length(tangent)
    }
}

/// One point on a chart level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChartPoint {
    /// Part-frame guide point in mm.
    pub point: Point3,
    /// Unit direction toward the tool.
    pub normal: Unit3,
    /// Local metric at the requested depth.
    pub metric: Metric2,
}

/// Analytic geometry that exactly represents a chart's lift and coordinates.
/// Consumers can use these parameters to select specialized algorithms.
#[derive(Debug, Clone, Copy)]
pub enum StandardChart {
    /// Local coordinates are (u, v, depth) in this frame.
    Plane(Rigid<Chart, Part>),
    /// Coordinates are axial distance and arc length at the reference radius.
    /// The level radius is reference radius plus depth.
    Cylinder {
        /// Part-frame origin on the cylinder axis.
        origin: Point3,
        /// Positive axial direction.
        axis: Unit3,
        /// Positive reference radius in mm.
        radius: f64,
        /// Outward unit normal at the seam.
        radial: Unit3,
        /// Positive unit tangent at the seam, equal to axis × radial.
        circumferential: Unit3,
    },
}

/// Geometry shared by planning, retained-part contact and stock queries.
///
/// The lift accepts continuous coordinates, including unwrapped periodic
/// coordinates. The inverse returns periodic coordinates on the principal
/// branch. A chart point's metric is the first fundamental form of the lift
/// at that point and level.
pub trait ChartGeometry: Send + Sync {
    /// Inverse chart coordinates, independent of the point's depth.
    fn to_chart(&self, p: Point3) -> Result<Point2, GeomError>;
    /// Lift at the signed depth offset. Positive depth is toward the tool.
    fn lift(&self, q: Point2, depth: f64) -> Result<ChartPoint, GeomError>;
    /// Local metric at the requested depth.
    fn metric(&self, q: Point2, depth: f64) -> Result<Metric2, GeomError> {
        Ok(self.lift(q, depth)?.metric)
    }
    /// Push a directed chart tangent through the lift and normalize it in the part frame.
    ///
    /// At a regular point the default uses a central difference along the given
    /// chart direction. Charts with a known differential should override this.
    fn lift_tangent(&self, q: Point2, depth: f64, direction: Unit2) -> Result<Unit3, GeomError> {
        let step = 1.0e-4_f64.max(16.0 * f64::EPSILON * q.abs().max_element());
        let offset = direction.get() * step;
        let before = self.lift(q - offset, depth)?.point;
        let after = self.lift(q + offset, depth)?.point;
        let vector = after - before;
        if !vector.is_finite() {
            return Err(GeomError::NonFinite {
                what: "chart tangent",
            });
        }
        Unit3::new(vector / vector.abs().max_element()).ok_or(GeomError::Degenerate {
            what: "chart tangent",
            value_mm: 0.0,
        })
    }
    /// Coordinate periods in chart mm, with zero for a nonperiodic coordinate.
    /// The principal branch of a periodic coordinate is `[0, period)`.
    fn period(&self) -> Option<Vec2> {
        None
    }
    /// Default finite region if provided. An unbounded chart requires a region
    /// for area patterns.
    fn domain(&self) -> Option<Aabb2> {
        None
    }
    /// Whether the local metric is constant over the entire level.
    fn uniform_metric(&self) -> bool {
        false
    }
    /// Move periodic coordinates to the branch nearest the reference.
    /// Half-period ties round away from zero in the branch displacement.
    fn unwrap_near(&self, point: Point2, reference: Point2) -> Point2 {
        let Some(period) = self.period() else {
            return point;
        };
        let nearest = |q: f64, near: f64, step: f64| {
            if step > 0.0 {
                q + ((near - q) / step).round() * step
            } else {
                q
            }
        };
        Point2::new(
            nearest(point.x, reference.x, period.x),
            nearest(point.y, reference.y, period.y),
        )
    }
    /// Return analytic geometry when it exactly matches this chart.
    fn standard(&self) -> Option<StandardChart> {
        None
    }

    /// Upper bound in mm on the speed of the lifted segment from `from` to
    /// `to`, parametrized linearly over `[0, 1]` at the given depth.
    ///
    /// A bound must hold throughout the segment. Pointwise metric samples
    /// alone cannot certify it on a chart with a varying metric. Return
    /// `None` when no bound is available.
    fn lift_speed_bound(
        &self,
        from: Point2,
        to: Point2,
        depth: f64,
    ) -> Result<Option<f64>, GeomError> {
        if self.uniform_metric() {
            Ok(Some(self.metric(from, depth)?.length(to - from)))
        } else {
            Ok(None)
        }
    }

    /// Upper bound in mm on the deviation between the lift and its chord,
    /// comparing at the same linear fraction along each. The default uses
    /// the speed bound: at fraction t the deviation is at most
    /// `2 * t * (1 - t)` times that bound.
    fn lift_chord_deviation(
        &self,
        from: Point2,
        to: Point2,
        depth: f64,
    ) -> Result<Option<f64>, GeomError> {
        Ok(self
            .lift_speed_bound(from, to, depth)?
            .map(|speed| speed * 0.5))
    }
}
