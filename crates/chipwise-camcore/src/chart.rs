//! Oriented planning charts in part-frame millimetres. Positive depth moves
//! toward the tool. A future surface chart can supply the same contract.

use std::f64::consts::TAU;

use chipwise_geom::{
    Aabb2, Chart as Local, GeomError, Part, Point2, Point3, PointIn, Polyline2, Rigid, Unit2,
    Unit3, UnitIn, Vec2, Vec3,
};

pub use chipwise_geom::{ChartGeometry, ChartPoint, Metric2, StandardChart};

use crate::pipeline::FingerprintHasher;

/// A sampled chart polyline and its certified curve-to-chord bound.
#[derive(Debug, Clone, PartialEq)]
pub struct LiftedPolyline {
    /// Unwrapped chart coordinates paired with their lifted values, in travel order.
    pub vertices: Vec<(Point2, ChartPoint)>,
    /// Maximum lifted deviation in mm between each curve and its sampled chord.
    pub chord_bound_mm: f64,
}

/// A planning chart with certified polyline lifting.
pub trait Chart: ChartGeometry {
    /// Append this chart's stable identity and all planning parameters.
    /// The default opts the operation out of caching.
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.mark_uncacheable();
    }

    /// Nominal tool axis at a chart location.
    fn nominal_axis(&self, q: Point2, depth: f64) -> Result<Unit3, GeomError> {
        Ok(self.lift(q, depth)?.normal)
    }
    /// Lift a polyline expressed in continuous chart coordinates. A wrapped
    /// input can be unwrapped with [ChartGeometry::unwrap_near] before calling this.
    /// Implementations certify the entire curve between consecutive vertices.
    fn lift_polyline(
        &self,
        path: &Polyline2,
        depth: f64,
        tolerance: f64,
    ) -> Result<LiftedPolyline, GeomError>;

    /// Analytic offset model for certifying lifted curves and varying depths.
    /// The model must describe [`Self::lift`] over all valid coordinates and depths.
    fn offset_model(&self) -> Option<OffsetModel> {
        None
    }
}

/// Analytic offset geometry in the chart's local coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum OffsetModel {
    /// An isometric plane with depth along its fixed, oriented normal.
    Plane,
    /// A cylinder with coordinates (axial distance, arc length at the reference radius).
    Cylinder {
        /// Reference radius in millimetres. Depth adds to this radius.
        radius: f64,
    },
}

/// A plane at an arbitrary orientation in the part frame.
#[derive(Debug, Clone, Copy)]
pub struct PlaneChart {
    frame: Rigid<Local, Part>,
    domain: Option<Aabb2>,
}

impl PlaneChart {
    /// Construct an unbounded plane from its oriented local frame.
    pub const fn new(frame: Rigid<Local, Part>) -> Self {
        Self {
            frame,
            domain: None,
        }
    }

    /// Set default chart limits for area patterns.
    pub fn with_domain(mut self, domain: Aabb2) -> Result<Self, GeomError> {
        self.domain = Some(check_domain(domain)?);
        Ok(self)
    }
}

impl ChartGeometry for PlaneChart {
    fn to_chart(&self, p: Point3) -> Result<Point2, GeomError> {
        let q = self
            .frame
            .inverse()
            .apply_point(PointIn::new(p))
            .into_inner();
        finite(q.is_finite(), "plane chart coordinates")?;
        Ok(q.truncate())
    }

    fn lift(&self, q: Point2, depth: f64) -> Result<ChartPoint, GeomError> {
        let point = self
            .frame
            .apply_point(PointIn::new(q.extend(depth)))
            .into_inner();
        finite(point.is_finite(), "plane chart lift")?;
        Ok(ChartPoint {
            point,
            normal: self.frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner(),
            metric: Metric2::IDENTITY,
        })
    }

    fn lift_tangent(&self, q: Point2, depth: f64, direction: Unit2) -> Result<Unit3, GeomError> {
        finite(q.is_finite() && depth.is_finite(), "plane chart tangent")?;
        let axis = tangent_unit(direction.get().extend(0.0))?;
        Ok(self.frame.apply_unit(UnitIn::new(axis)).into_inner())
    }

    fn domain(&self) -> Option<Aabb2> {
        self.domain
    }

    fn uniform_metric(&self) -> bool {
        true
    }

    fn standard(&self) -> Option<StandardChart> {
        Some(StandardChart::Plane(self.frame))
    }

    fn lift_chord_deviation(
        &self,
        from: Point2,
        to: Point2,
        depth: f64,
    ) -> Result<Option<f64>, GeomError> {
        finite(
            from.is_finite() && to.is_finite() && depth.is_finite(),
            "plane chart chord",
        )?;
        Ok(Some(0.0))
    }
}

impl Chart for PlaneChart {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/plane-chart");
        h.write_value(&self.frame);
        h.write_value(&self.domain.map(|bounds| [bounds.min, bounds.max]));
    }

    fn lift_polyline(
        &self,
        path: &Polyline2,
        depth: f64,
        tolerance: f64,
    ) -> Result<LiftedPolyline, GeomError> {
        positive(tolerance, "lift tolerance")?;
        let vertices = path
            .points()
            .iter()
            .map(|&q| Ok((q, self.lift(q, depth)?)))
            .collect::<Result<_, GeomError>>()?;
        Ok(LiftedPolyline {
            vertices,
            chord_bound_mm: 0.0,
        })
    }

    fn offset_model(&self) -> Option<OffsetModel> {
        Some(OffsetModel::Plane)
    }
}

/// A circular cylinder chart with coordinates (axial position, arc length at
/// the reference radius). The inverse uses the half-open branch `[0, 2πr)`.
#[derive(Debug, Clone, Copy)]
pub struct CylinderChart {
    origin: Point3,
    axis: Unit3,
    radius: f64,
    radial: Unit3,
    circumferential: Unit3,
    domain: Option<Aabb2>,
}

impl CylinderChart {
    /// Construct a chart. The seam angle is measured from the first vector
    /// of [Unit3::any_orthonormal_pair], about the positive cylinder axis.
    pub fn new(
        origin: Point3,
        axis: Unit3,
        radius: f64,
        seam_angle: f64,
    ) -> Result<Self, GeomError> {
        finite(
            origin.is_finite() && seam_angle.is_finite(),
            "cylinder origin and seam angle",
        )?;
        positive(radius, "cylinder radius")?;
        finite((TAU * radius).is_finite(), "cylinder period")?;
        let (x, _) = axis.any_orthonormal_pair();
        Self::with_seam(
            origin,
            axis,
            radius,
            Unit3::new(x.get() * seam_angle.cos() + axis.get().cross(x.get()) * seam_angle.sin())
                .ok_or(GeomError::Parallel {
                what: "cylinder seam",
            })?,
        )
    }

    /// Construct with a part-frame seam direction. Its projection onto the
    /// radial plane defines the seam, so it can rotate rigidly with a setup.
    pub fn with_seam(
        origin: Point3,
        axis: Unit3,
        radius: f64,
        seam: Unit3,
    ) -> Result<Self, GeomError> {
        finite(origin.is_finite(), "cylinder origin")?;
        positive(radius, "cylinder radius")?;
        finite((TAU * radius).is_finite(), "cylinder period")?;
        let circumferential =
            Unit3::new(axis.get().cross(seam.get())).ok_or(GeomError::Parallel {
                what: "cylinder axis and seam",
            })?;
        let radial =
            Unit3::new(circumferential.get().cross(axis.get())).ok_or(GeomError::Parallel {
                what: "cylinder axis and tangent",
            })?;
        Ok(Self {
            origin,
            axis,
            radius,
            radial,
            circumferential,
            domain: None,
        })
    }

    /// Set default limits in one continuous chart branch.
    pub fn with_domain(mut self, domain: Aabb2) -> Result<Self, GeomError> {
        self.domain = Some(check_domain(domain)?);
        Ok(self)
    }

    fn level_radius(&self, depth: f64) -> Result<f64, GeomError> {
        let radius = self.radius + depth;
        positive(radius, "cylinder radius at pass depth")?;
        Ok(radius)
    }
}

impl ChartGeometry for CylinderChart {
    fn to_chart(&self, p: Point3) -> Result<Point2, GeomError> {
        let offset = p - self.origin;
        let x = offset.dot(self.radial.get());
        let y = offset.dot(self.circumferential.get());
        let axial = offset.dot(self.axis.get());
        finite(
            x.is_finite() && y.is_finite() && axial.is_finite(),
            "cylinder chart coordinates",
        )?;
        // The axis itself has no unique inverse. Use the seam there.
        let arc = if x == 0.0 && y == 0.0 {
            0.0
        } else {
            y.atan2(x).rem_euclid(TAU) * self.radius
        };
        Ok(Point2::new(
            axial,
            if arc >= TAU * self.radius { 0.0 } else { arc },
        ))
    }

    fn lift(&self, q: Point2, depth: f64) -> Result<ChartPoint, GeomError> {
        finite(q.is_finite(), "cylinder chart point")?;
        let radius = self.level_radius(depth)?;
        let angle = q.y.rem_euclid(TAU * self.radius) / self.radius;
        let (sin, cos) = angle.sin_cos();
        let normal = Unit3::new(self.radial.get() * cos + self.circumferential.get() * sin).ok_or(
            GeomError::NonFinite {
                what: "cylinder normal",
            },
        )?;
        let point = self.origin + self.axis.get() * q.x + normal.get() * radius;
        let vv = (radius / self.radius).powi(2);
        finite(
            point.is_finite() && vv.is_finite(),
            "cylinder chart lift and metric",
        )?;
        positive(vv, "squared arc stretch")?;
        Ok(ChartPoint {
            point,
            normal,
            metric: Metric2 {
                uu: 1.0,
                uv: 0.0,
                vv,
            },
        })
    }

    fn lift_tangent(&self, q: Point2, depth: f64, direction: Unit2) -> Result<Unit3, GeomError> {
        let at = self.lift(q, depth)?;
        let direction = direction.get();
        let circumferential = self.axis.get().cross(at.normal.get());
        tangent_unit(
            self.axis.get() * direction.x + circumferential * (direction.y * at.metric.vv.sqrt()),
        )
    }

    fn period(&self) -> Option<Vec2> {
        Some(Vec2::new(0.0, TAU * self.radius))
    }

    fn domain(&self) -> Option<Aabb2> {
        self.domain
    }

    fn uniform_metric(&self) -> bool {
        true
    }

    fn standard(&self) -> Option<StandardChart> {
        Some(StandardChart::Cylinder {
            origin: self.origin,
            axis: self.axis,
            radius: self.radius,
            radial: self.radial,
            circumferential: self.circumferential,
        })
    }

    fn lift_chord_deviation(
        &self,
        from: Point2,
        to: Point2,
        depth: f64,
    ) -> Result<Option<f64>, GeomError> {
        finite(from.is_finite() && to.is_finite(), "cylinder chart chord")?;
        let angle = ((to.y - from.y) / self.radius).abs();
        let bound = self.level_radius(depth)? * (angle * angle / 8.0);
        finite(bound.is_finite(), "cylinder lift chord deviation")?;
        Ok(Some(bound))
    }
}

impl Chart for CylinderChart {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/cylinder-chart");
        h.write_value(&self.origin);
        h.write_value(&self.axis);
        h.write_f64(self.radius);
        h.write_value(&self.radial);
        h.write_value(&self.circumferential);
        h.write_value(&self.domain.map(|bounds| [bounds.min, bounds.max]));
    }

    fn lift_polyline(
        &self,
        path: &Polyline2,
        depth: f64,
        tolerance: f64,
    ) -> Result<LiftedPolyline, GeomError> {
        positive(tolerance, "lift tolerance")?;
        let radius = self.level_radius(depth)?;
        // The linear interpolation remainder is at most max |p''| / 8,
        // here radius * angular_span² / 8. The axial term is affine.
        let max_angle =
            ((tolerance / radius).sqrt() * 8.0_f64.sqrt()).min(std::f64::consts::FRAC_PI_2);
        let mut vertices = Vec::new();
        let first = path.points()[0];
        vertices.push((first, self.lift(first, depth)?));
        let mut bound: f64 = 0.0;
        for pair in path.points().windows(2) {
            let delta = pair[1] - pair[0];
            let angle = (delta.y / self.radius).abs();
            let pieces = (angle / max_angle).ceil().max(1.0);
            if !pieces.is_finite() || pieces >= 1_000_000.0 {
                return Err(GeomError::OutOfRange {
                    what: "cylinder lift subdivisions",
                    value: pieces,
                    min: 1.0,
                    max: 999_999.0,
                });
            }
            let pieces = pieces as usize;
            let mut previous = pair[0];
            for i in 1..=pieces {
                let q = if i == pieces {
                    pair[1]
                } else {
                    pair[0] + delta * (i as f64 / pieces as f64)
                };
                let step = ((q.y - previous.y) / self.radius).abs();
                bound = bound.max(radius * (step * step / 8.0));
                vertices.push((q, self.lift(q, depth)?));
                previous = q;
            }
        }
        if bound > tolerance * (1.0 + 16.0 * f64::EPSILON) {
            return Err(GeomError::OutOfRange {
                what: "cylinder lift chord deviation",
                value: bound,
                min: 0.0,
                max: tolerance,
            });
        }
        Ok(LiftedPolyline {
            vertices,
            chord_bound_mm: bound,
        })
    }

    fn offset_model(&self) -> Option<OffsetModel> {
        Some(OffsetModel::Cylinder {
            radius: self.radius,
        })
    }
}

fn tangent_unit(vector: Vec3) -> Result<Unit3, GeomError> {
    finite(vector.is_finite(), "chart tangent")?;
    Unit3::new(vector / vector.abs().max_element()).ok_or(GeomError::Degenerate {
        what: "chart tangent",
        value_mm: 0.0,
    })
}

fn finite(ok: bool, what: &'static str) -> Result<(), GeomError> {
    if ok {
        Ok(())
    } else {
        Err(GeomError::NonFinite { what })
    }
}

fn positive(value: f64, what: &'static str) -> Result<(), GeomError> {
    finite(value.is_finite(), what)?;
    if value > 0.0 {
        Ok(())
    } else {
        Err(GeomError::OutOfRange {
            what,
            value,
            min: f64::MIN_POSITIVE,
            max: f64::MAX,
        })
    }
}

fn check_domain(domain: Aabb2) -> Result<Aabb2, GeomError> {
    if domain.min.is_finite() && domain.max.is_finite() && domain.min.cmplt(domain.max).all() {
        Ok(domain)
    } else {
        Err(GeomError::Degenerate {
            what: "chart domain",
            value_mm: 0.0,
        })
    }
}
