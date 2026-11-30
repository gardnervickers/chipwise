//! Analytic part-frame lines, circular arcs and helices in millimetres.

use crate::{Aabb3, Frame, GeomError, Point3, PointIn, Rigid, Unit3, UnitIn, Vec3};
use serde::{Deserialize, Serialize};
use std::f64::consts::{FRAC_1_SQRT_2, PI, TAU};

/// A directed 3D curve parameterized by nominal arc length in millimetres.
///
/// Use the constructors or call [`Self::validate`] when reading literal or
/// deserialized curves. Queries assume validated geometry. The stored points
/// are the exact endpoints, even when validation allows small deviations from
/// the nominal circle or helix. Circular curves use the smaller projected
/// endpoint radius in either direction. The nominal path starts at the stored
/// start; a linear correction brings its other end to the stored endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Curve3 {
    /// A straight segment.
    Line {
        /// Start point.
        from: Point3,
        /// End point.
        to: Point3,
    },
    /// A circular arc sweeping right-handed about its normal.
    Arc {
        /// Start point.
        from: Point3,
        /// End point. An endpoint equal to `from` represents a full circle.
        to: Point3,
        /// Circle center.
        center: Point3,
        /// Positive sweep axis.
        normal: Unit3,
    },
    /// A constant-pitch circular helix sweeping right-handed about its normal.
    Helix {
        /// Start point.
        from: Point3,
        /// End point, with signed axial rise measured along `normal`.
        to: Point3,
        /// Helix axis point in the plane of `from`.
        center: Point3,
        /// Positive sweep axis.
        normal: Unit3,
        /// Full turns added to the planar sweep in `(0, 2π]`.
        turns: u32,
    },
}

impl Curve3 {
    /// Constructs a finite straight segment of nonzero length.
    pub fn line(from: Point3, to: Point3) -> Result<Self, GeomError> {
        let curve = Self::Line { from, to };
        curve.validate(0.0)?;
        Ok(curve)
    }

    /// Constructs an arc from endpoints and a center, checked to `tol` mm.
    ///
    /// If the endpoints are within `tol`, stores `from` at both ends to encode
    /// a full circle. This makes the full-circle decision survive serialization.
    pub fn arc_from_center(
        from: Point3,
        to: Point3,
        center: Point3,
        normal: Unit3,
        tol: f64,
    ) -> Result<Self, GeomError> {
        let curve = Self::Arc {
            from,
            to,
            center,
            normal,
        };
        curve.validate(tol)?;
        Ok(if vector_length(to - from) <= tol {
            Self::Arc {
                from,
                to: from,
                center,
                normal,
            }
        } else {
            curve
        })
    }

    /// Fits an arc through `from`, `mid` and `to`, in traversal order.
    ///
    /// `tol` is in millimetres. The fit rejects repeated endpoints and a middle
    /// point within `tol` of the infinite line through the endpoints.
    pub fn arc_through(from: Point3, mid: Point3, to: Point3, tol: f64) -> Result<Self, GeomError> {
        check_tolerance(tol)?;
        check_finite(from.is_finite(), "arc start point")?;
        check_finite(mid.is_finite(), "arc middle point")?;
        check_finite(to.is_finite(), "arc end point")?;

        let chord = to - from;
        let middle = mid - from;
        let chord_length = vector_length(chord);
        let middle_length = vector_length(middle);
        check_length(chord_length, "arc endpoint chord")?;
        check_length(middle_length, "arc start-to-middle chord")?;

        let chord = chord / chord_length;
        let middle = middle / middle_length;
        let cross = middle.cross(chord);
        let sine = vector_length(cross);
        if middle_length * sine <= tol {
            return Err(GeomError::Parallel { what: "arc chords" });
        }
        let normal = Unit3::new(cross / sine).ok_or(GeomError::Parallel { what: "arc chords" })?;
        let side = normal.get().cross(chord);
        // Intersect the two perpendicular bisectors in the circle's plane.
        let half_chord = chord_length * 0.5;
        let side_offset = (middle_length * 0.5 - half_chord * middle.dot(chord)) / middle.dot(side);
        let center = from + chord * half_chord + side * side_offset;
        Self::arc_from_center(from, to, center, normal, tol)
    }

    /// Constructs a helix, checking its plane and radii to `tol` mm.
    ///
    /// Tolerance-coincident projected endpoints are aligned to the start
    /// azimuth while retaining the rise. The planar sweep is then one full
    /// turn, so the helix has `1 + turns` turns around the axis.
    pub fn helix(
        from: Point3,
        to: Point3,
        center: Point3,
        normal: Unit3,
        turns: u32,
        tol: f64,
    ) -> Result<Self, GeomError> {
        check_tolerance(tol)?;
        let geometry = Circular::new(from, to, center, normal, Some(turns), Some(tol))?;
        let axial = geometry.normal * geometry.rise;
        let snapped = vector_length((to - from) - axial) <= tol;
        let curve = Self::Helix {
            from,
            to: if snapped { from + axial } else { to },
            center,
            normal,
            turns,
        };
        if snapped {
            curve.validate(tol)?;
        }
        Ok(curve)
    }

    /// Returns the stored start point.
    pub fn start(&self) -> Point3 {
        match *self {
            Self::Line { from, .. } | Self::Arc { from, .. } | Self::Helix { from, .. } => from,
        }
    }

    /// Returns the stored end point.
    pub fn end(&self) -> Point3 {
        match *self {
            Self::Line { to, .. } | Self::Arc { to, .. } | Self::Helix { to, .. } => to,
        }
    }

    /// Returns the nominal length in millimetres.
    ///
    /// For a circular curve, the sampled path's length differs from this by
    /// at most the distance between its nominal and stored end points.
    /// Returns `NaN` if a malformed circular curve has no representable length.
    pub fn length(&self) -> f64 {
        match self.circular(None) {
            Ok(None) => self.line_length(),
            Ok(Some(geometry)) => geometry.length(),
            Err(_) => f64::NAN,
        }
    }

    /// Returns the positive total sweep in radians, or `None` for a line.
    ///
    /// Malformed circular curves without a defined sweep yield `Some(NaN)`.
    pub fn sweep(&self) -> Option<f64> {
        match self.circular(None) {
            Ok(None) => None,
            Ok(Some(geometry)) => Some(geometry.sweep),
            Err(_) => Some(f64::NAN),
        }
    }

    /// Returns the smaller projected endpoint radius in millimetres, or
    /// `None` for a line.
    ///
    /// Malformed circular curves without a defined radius yield `Some(NaN)`.
    pub fn radius(&self) -> Option<f64> {
        match self.circular(None) {
            Ok(None) => None,
            Ok(Some(geometry)) => Some(geometry.radius),
            Err(_) => Some(f64::NAN),
        }
    }

    /// Evaluates the point at nominal arc length `s` in millimetres.
    ///
    /// Clamps `s` to the endpoints, with `NaN` treated as the start. Returns
    /// the start if a malformed curve has no representable length.
    pub fn point_at(&self, s: f64) -> Point3 {
        let Ok(circular) = self.circular(None) else {
            return self.start();
        };
        let length = circular.map_or_else(|| self.line_length(), |geometry| geometry.length());
        let fraction = arc_fraction(s, length);
        match (fraction, circular) {
            (0.0, _) => self.start(),
            (1.0, _) => self.end(),
            (_, None) => self.start().lerp(self.end(), fraction),
            (_, Some(geometry)) => geometry.point(fraction),
        }
    }

    /// Returns the forward unit tangent at nominal arc length `s` in millimetres.
    ///
    /// Clamps `s` to the endpoints, with `NaN` treated as the start.
    /// When the tangent is undefined, returns [`Unit3::X`].
    pub fn tangent_at(&self, s: f64) -> Unit3 {
        let direction = match self.circular(None) {
            Ok(None) => self.end() - self.start(),
            Ok(Some(geometry)) => geometry.tangent(arc_fraction(s, geometry.length())),
            Err(_) => return Unit3::X,
        };
        let scale = direction.abs().max_element();
        Unit3::new(direction / scale).unwrap_or(Unit3::X)
    }

    /// Traverses the curve in reverse, flipping the normal for arcs and helices.
    pub fn reversed(&self) -> Self {
        match *self {
            Self::Line { from, to } => Self::Line { from: to, to: from },
            Self::Arc {
                from,
                to,
                center,
                normal,
            } => Self::Arc {
                from: to,
                to: from,
                center,
                normal: -normal,
            },
            Self::Helix {
                from,
                to,
                center,
                normal,
                turns,
            } => {
                // Translate the axis point to the new start plane.
                let axis = normal.get().normalize();
                let center = center + axis * (to - from).dot(axis);
                Self::Helix {
                    from: to,
                    to: from,
                    center,
                    normal: -normal,
                    turns,
                }
            }
        }
    }

    /// Returns the axis-aligned bounds. These are exact for lines and arcs
    /// with zero endpoint correction, and conservative for other curves.
    pub fn bounds(&self) -> Aabb3 {
        let endpoints = Aabb3::from_points([self.start(), self.end()]);
        if let Ok(Some(geometry)) = self.circular(None)
            && let Ok(bounds) = geometry.bounds(matches!(self, Self::Helix { .. }))
        {
            return endpoints.union(&bounds);
        }
        endpoints
    }

    /// Applies a rigid transformation within the same coordinate frame.
    pub fn transformed<F: Frame>(&self, transform: &Rigid<F, F>) -> Self {
        let point = |p| transform.apply_point(PointIn::<F>::new(p)).into_inner();
        let unit = |u| transform.apply_unit(UnitIn::<F>::new(u)).into_inner();
        match *self {
            Self::Line { from, to } => Self::Line {
                from: point(from),
                to: point(to),
            },
            Self::Arc {
                from,
                to,
                center,
                normal,
            } => Self::Arc {
                from: point(from),
                to: point(to),
                center: point(center),
                normal: unit(normal),
            },
            Self::Helix {
                from,
                to,
                center,
                normal,
                turns,
            } => {
                let axis = normal.get().normalize();
                let rise = (to - from).dot(axis);
                let closed = helix_closes(from, to, axis * rise, 0.0);
                let start = point(from);
                let normal = unit(normal);
                // Re-encode closure at the destination scale. A direct
                // endpoint transform can carry rounding from the source.
                let end = if closed {
                    start + normal.get().normalize() * rise
                } else {
                    point(to)
                };
                Self::Helix {
                    from: start,
                    to: end,
                    center: point(center),
                    normal,
                    turns,
                }
            }
        }
    }

    /// Checks finite coordinates, nonzero length, and circular plane and
    /// radius errors against a finite, nonnegative tolerance in millimetres.
    /// The length and bounding box must be representable as finite values.
    ///
    /// Validation of a literal or deserialized curve leaves its stored geometry
    /// intact. The arc and helix constructors encode tolerance-based closure.
    pub fn validate(&self, tol: f64) -> Result<(), GeomError> {
        check_tolerance(tol)?;
        match self.circular(Some(tol))? {
            None => {
                check_finite(self.start().is_finite(), "line start point")?;
                check_finite(self.end().is_finite(), "line end point")?;
                check_length(self.line_length(), "line")
            }
            Some(_) => Ok(()),
        }
    }

    /// Returns a uniform segment count meeting chord error `tol` in millimetres.
    ///
    /// Returns zero if `tol` is invalid for the curve, the curve has no valid
    /// length, or the point count is unrepresentable.
    /// Zero tolerance is supported for lines.
    pub fn segments_for_chord_error(&self, tol: f64) -> usize {
        match self.circular(None) {
            Ok(None) => usize::from(
                check_tolerance(tol).is_ok() && check_length(self.line_length(), "line").is_ok(),
            ),
            Ok(Some(geometry)) => geometry.segments(tol),
            Err(_) => 0,
        }
    }

    /// Samples a polyline with the requested maximum chord error in millimetres.
    ///
    /// The first and last samples are the stored endpoints. Returns an empty
    /// vector if a segment count cannot be computed or allocated.
    pub fn flatten(&self, tol: f64) -> Vec<Point3> {
        match self.circular(None) {
            Ok(None) if self.segments_for_chord_error(tol) == 1 => vec![self.start(), self.end()],
            Ok(Some(geometry)) => {
                let segments = geometry.segments(tol);
                let mut points = Vec::new();
                if segments > 0 && points.try_reserve_exact(segments + 1).is_ok() {
                    points.push(self.start());
                    points
                        .extend((1..segments).map(|i| geometry.point(i as f64 / segments as f64)));
                    points.push(self.end());
                }
                points
            }
            _ => Vec::new(),
        }
    }

    fn line_length(&self) -> f64 {
        vector_length(self.end() - self.start())
    }

    fn circular(&self, tol: Option<f64>) -> Result<Option<Circular>, GeomError> {
        match *self {
            Self::Line { .. } => Ok(None),
            Self::Arc {
                from,
                to,
                center,
                normal,
            } => Circular::new(from, to, center, normal, None, tol).map(Some),
            Self::Helix {
                from,
                to,
                center,
                normal,
                turns,
            } => Circular::new(from, to, center, normal, Some(turns), tol).map(Some),
        }
    }
}

#[derive(Clone, Copy)]
struct Circular {
    center: Point3,
    normal: Vec3,
    radial: Vec3,
    quadrature: Vec3,
    radius: f64,
    rise: f64,
    sweep: f64,
    correction: Vec3,
}

impl Circular {
    fn new(
        from: Point3,
        to: Point3,
        center: Point3,
        normal: Unit3,
        turns: Option<u32>,
        tol: Option<f64>,
    ) -> Result<Self, GeomError> {
        let (start_name, end_name) = if turns.is_some() {
            ("helix start point", "helix end point")
        } else {
            ("arc start point", "arc end point")
        };
        check_finite(from.is_finite(), start_name)?;
        check_finite(to.is_finite(), end_name)?;
        check_finite(center.is_finite(), "circular curve center")?;

        // Unit3 preserves imported values within a unit-length guard.
        let normal = normal.get().normalize();
        let start_offset = from - center;
        let end_offset = to - center;
        let start_height = start_offset.dot(normal);
        let end_height = end_offset.dot(normal);
        check_finite(
            start_height.is_finite(),
            "circular curve start plane offset",
        )?;
        check_finite(end_height.is_finite(), "circular curve end plane offset")?;

        let radial = start_offset - normal * start_height;
        let end_radial = end_offset - normal * end_height;
        let start_radius = vector_length(radial);
        let end_radius = vector_length(end_radial);
        check_length(start_radius, "circular curve start radius")?;
        check_length(end_radius, "circular curve end radius")?;
        if let Some(tol) = tol {
            check_plane(start_height, tol, start_name)?;
            if turns.is_none() {
                check_plane(end_height, tol, end_name)?;
            }
            if (start_radius - end_radius).abs() > tol {
                return Err(GeomError::RadiusMismatch {
                    start_mm: start_radius,
                    end_mm: end_radius,
                });
            }
        }

        let height_change = (to - from).dot(normal);
        let rise = if turns.is_some() { height_change } else { 0.0 };
        let start_direction = radial / start_radius;
        let end_direction = end_radial / end_radius;
        let signed_angle = normal
            .dot(start_direction.cross(end_direction))
            .atan2(start_direction.dot(end_direction));
        let axial = normal * rise;
        let closes = if turns.is_some() {
            helix_closes(from, to, axial, tol.unwrap_or(0.0))
        } else {
            from == to || tol.is_some_and(|tol| vector_length(to - from) <= tol)
        } || signed_angle == 0.0;
        let planar_sweep = if closes {
            TAU
        } else if signed_angle < 0.0 {
            TAU + signed_angle
        } else {
            signed_angle
        };
        // Share the nominal radius across traversal directions. Shift the
        // nominal center to preserve the stored start at this radius.
        let radius = start_radius.min(end_radius);
        let start_shift = start_direction * (start_radius - radius);
        let radial = if radius == start_radius {
            radial
        } else {
            start_direction * radius
        };
        let correction = if closes {
            (to - from) - axial
        } else {
            // Compute the endpoint residual from the projections, avoiding
            // spurious correction from evaluating sin/cos at the endpoint.
            let end_shift = end_direction * (end_radius - radius);
            let plane_shift = if turns.is_some() {
                Vec3::ZERO
            } else {
                normal * height_change
            };
            end_shift - start_shift + plane_shift
        };
        check_finite(correction.is_finite(), "circular curve endpoint correction")?;
        let geometry = Self {
            center: center + normal * start_height + start_shift,
            normal,
            radial,
            quadrature: normal.cross(start_direction) * radius,
            radius,
            rise,
            sweep: planar_sweep + TAU * f64::from(turns.unwrap_or(0)),
            correction,
        };
        check_length(geometry.length(), "circular curve")?;
        if tol.is_some() {
            geometry.bounds(turns.is_some())?;
        }
        Ok(geometry)
    }

    fn length(&self) -> f64 {
        (self.radius * self.sweep).hypot(self.rise)
    }

    fn point(&self, fraction: f64) -> Point3 {
        self.nominal_point(fraction) + self.correction * fraction
    }

    fn nominal_point(&self, fraction: f64) -> Point3 {
        let (sin, cos) = (self.sweep * fraction).sin_cos();
        let axis_point = self.center + self.normal * (self.rise * fraction);
        axis_point + (self.radial * cos + self.quadrature * sin)
    }

    fn tangent(&self, fraction: f64) -> Vec3 {
        let (sin, cos) = (self.sweep * fraction).sin_cos();
        let scale = self.length().max(self.correction.abs().max_element());
        let arc_run = self.radius * self.sweep;
        let radial_tangent =
            (self.quadrature / self.radius) * cos - (self.radial / self.radius) * sin;
        radial_tangent * (arc_run / scale)
            + self.normal * (self.rise / scale)
            + self.correction / scale
    }

    fn extent(&self, axis: usize) -> f64 {
        self.radial[axis].hypot(self.quadrature[axis])
    }

    fn bounds(&self, helical: bool) -> Result<Aabb3, GeomError> {
        let mut bounds = if helical {
            let extent = Vec3::from_array(std::array::from_fn(|axis| self.extent(axis)));
            let far_center = self.center + self.normal * self.rise;
            check_finite(
                self.center.is_finite() && far_center.is_finite(),
                "helix axis endpoints",
            )?;
            Aabb3 {
                min: self.center.min(far_center) - extent,
                max: self.center.max(far_center) + extent,
            }
        } else {
            let start = self.nominal_point(0.0);
            let end = self.nominal_point(1.0);
            check_finite(start.is_finite() && end.is_finite(), "arc bounds")?;
            let mut bounds = Aabb3::from_points([start, end]);
            for axis in 0..3 {
                let maximum = self.quadrature[axis].atan2(self.radial[axis]);
                let minimum = maximum + PI;
                let extent = self.extent(axis);
                if maximum.rem_euclid(TAU) <= self.sweep {
                    bounds.max[axis] = bounds.max[axis].max(self.center[axis] + extent);
                }
                if minimum.rem_euclid(TAU) <= self.sweep {
                    bounds.min[axis] = bounds.min[axis].min(self.center[axis] - extent);
                }
            }
            bounds
        };
        // Each component of the correction runs from zero to its end value.
        bounds.min += self.correction.min(Vec3::ZERO);
        bounds.max += self.correction.max(Vec3::ZERO);
        check_finite(!bounds.is_empty(), "circular curve bounds")?;
        Ok(bounds)
    }

    fn segments(&self, tol: f64) -> usize {
        if !tol.is_finite() || tol <= 0.0 {
            return 0;
        }
        // s = r * (1 - cos(θ/2)) = 2r * sin²(θ/4). A helix has the
        // same bound: the chord interpolates both the rise and the affine
        // endpoint correction exactly.
        let max_step = if tol >= self.radius {
            PI
        } else {
            4.0 * (FRAC_1_SQRT_2 * (tol.sqrt() / self.radius.sqrt())).asin()
        };
        let count = (self.sweep / max_step).ceil();
        let max_points = isize::MAX as usize / std::mem::size_of::<Point3>();
        if !count.is_finite() || count >= max_points as f64 {
            return 0;
        }
        (count as usize).max(1)
    }
}

fn helix_closes(from: Point3, to: Point3, axial: Vec3, tol: f64) -> bool {
    // Detect coincidence at the precision of the endpoints. The same scale
    // applies after reversal, independent of the axis point's coordinates.
    let coordinate_scale = from.abs().max_element().max(to.abs().max_element());
    let roundoff = (f64::EPSILON * coordinate_scale) * 4.0;
    vector_length((to - from) - axial) <= tol.max(roundoff)
}

fn vector_length(vector: Vec3) -> f64 {
    vector.x.hypot(vector.y).hypot(vector.z)
}

fn arc_fraction(s: f64, length: f64) -> f64 {
    if !length.is_finite() || length <= 0.0 || s.is_nan() {
        return 0.0;
    }
    (s / length).clamp(0.0, 1.0)
}

fn check_finite(finite: bool, what: &'static str) -> Result<(), GeomError> {
    if finite {
        Ok(())
    } else {
        Err(GeomError::NonFinite { what })
    }
}

fn check_length(length: f64, what: &'static str) -> Result<(), GeomError> {
    check_finite(length.is_finite(), what)?;
    if length > 0.0 {
        Ok(())
    } else {
        Err(GeomError::Degenerate {
            what,
            value_mm: length,
        })
    }
}

fn check_tolerance(tol: f64) -> Result<(), GeomError> {
    let what = "curve tolerance";
    check_finite(tol.is_finite(), what)?;
    if tol >= 0.0 {
        Ok(())
    } else {
        Err(GeomError::OutOfRange {
            what,
            value: tol,
            min: 0.0,
            max: f64::MAX,
        })
    }
}

fn check_plane(height: f64, tol: f64, what: &'static str) -> Result<(), GeomError> {
    let distance_mm = height.abs();
    if distance_mm <= tol {
        Ok(())
    } else {
        Err(GeomError::OffPlane { what, distance_mm })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilted_full_turn_helix_reverses_with_its_axis_point_in_the_new_start_plane() {
        let normal = Unit3::new(Vec3::new(1.0, 2.0, 3.0)).unwrap();
        let center = Point3::new(-10.0, 6.0, 4.0);
        let from = center + normal.any_orthonormal_pair().0.get() * 4.0;
        let to = from + normal.get() * 7.0;
        let helix = Curve3::helix(from, to, center, normal, 2, 1e-12).unwrap();
        let reversed = helix.reversed();

        assert_eq!(helix.sweep(), Some(3.0 * TAU));
        assert_eq!(reversed.sweep(), helix.sweep());
        assert!(reversed.validate(1e-12).is_ok());
        for i in 0..=100 {
            let t = f64::from(i) / 100.0;
            let point = helix.point_at(t * helix.length());
            let reverse_point = reversed.point_at((1.0 - t) * reversed.length());
            assert!(point.distance(reverse_point) <= 1e-12);
        }
    }

    #[test]
    fn validation_checks_the_length_of_a_tolerance_closed_circle() {
        let arc = Curve3::Arc {
            from: Point3::new(4e307, 0.0, 0.0),
            to: Point3::new(4e307, 1e300, 0.0),
            center: Point3::ZERO,
            normal: Unit3::Z,
        };
        assert!(arc.length().is_finite());
        assert!(matches!(
            arc.validate(1e301),
            Err(GeomError::NonFinite { .. })
        ));
    }

    #[test]
    fn validation_rejects_an_overflowing_arc_extremum() {
        let arc = Curve3::Arc {
            from: Point3::new(1.7e308, -1e307, 0.0),
            to: Point3::new(1.7e308, 1e307, 0.0),
            center: Point3::new(1.7e308, 0.0, 0.0),
            normal: Unit3::Z,
        };
        assert!(matches!(
            arc.validate(0.0),
            Err(GeomError::NonFinite { .. })
        ));
    }
}
