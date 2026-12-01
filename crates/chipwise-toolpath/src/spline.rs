//! Regular clamped cubic splines in toolpath coordinates.

use crate::geometry::{Aabb3, Point3, Vec3};
use serde::{Deserialize, Serialize};
use std::fmt;

const MAX_DEPTH: u8 = 20;

/// A single clamped cubic B-spline knot interval with unit weights, equivalently
/// a cubic Bézier. The first and last controls are the exact tip endpoints.
/// All controls are finite and their edges project forward onto the endpoint
/// chord (strictly so for the first and last edge). This ensures a nonzero
/// tangent on the closed parameter interval, with no reversal along the chord.
///
/// The parameter is dimensionless and generally differs from normalized arc
/// length. A span's feed describes speed along the curve.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "[Point3; 4]", into = "[Point3; 4]")]
pub struct CubicSpline([Point3; 4]);

/// Failure to represent or approximate a regular cubic spline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplineError {
    /// A control or the derived geometry is outside the finite numeric range.
    NonFinite,
    /// Endpoints coincide, or the controls do not give a regular forward tangent.
    NonRegular,
    /// Chordal tolerance must be finite and strictly positive, in millimetres.
    InvalidTolerance,
    /// Certification exceeded the subdivision or floating-point resolution limit.
    Resolution,
}

impl fmt::Display for SplineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NonFinite => "Spline geometry exceeds the finite numeric range",
            Self::NonRegular => "Spline control edges must give a regular forward tangent",
            Self::InvalidTolerance => "Spline chordal tolerance must be finite and positive",
            Self::Resolution => "Spline cannot be resolved within the chordal tolerance",
        })
    }
}

impl std::error::Error for SplineError {}

/// Deterministic ordered chords enclosing the same parametrized tip motion
/// within the reported positional deviation.
#[derive(Debug, Clone, PartialEq)]
pub struct SplinePolyline {
    /// Ordered tip coordinates including the original endpoints.
    pub points: Vec<Point3>,
    /// Maximum bound over the accepted chords, in millimetres.
    pub deviation_mm: f64,
}

impl TryFrom<[Point3; 4]> for CubicSpline {
    type Error = SplineError;

    fn try_from(points: [Point3; 4]) -> Result<Self, Self::Error> {
        Self::new(points)
    }
}

impl From<CubicSpline> for [Point3; 4] {
    fn from(curve: CubicSpline) -> Self {
        curve.0
    }
}

impl CubicSpline {
    /// Checks the geometry and creates a spline from its ordered controls.
    pub fn new(points: [Point3; 4]) -> Result<Self, SplineError> {
        let [a, b, c, d] = points;
        let edges = [b - a, c - b, d - c];
        let chord = d - a;
        let distance = norm(chord);
        // Leave headroom for derivatives, lerp and length bounds.
        if !points.iter().all(|p| p.is_finite())
            || !(32.0 * (distance + edges.into_iter().map(norm).sum::<f64>())).is_finite()
        {
            return Err(SplineError::NonFinite);
        }
        if distance == 0.0 {
            return Err(SplineError::NonRegular);
        }
        let along = Vec3::new(chord.x / distance, chord.y / distance, chord.z / distance);
        let [first, middle, last] = edges.map(|edge| edge.dot(along));
        if first <= 0.0 || middle < 0.0 || last <= 0.0 {
            return Err(SplineError::NonRegular);
        }
        Ok(Self(points))
    }

    /// Ordered Bézier controls in millimetres.
    pub fn control_points(&self) -> [Point3; 4] {
        self.0
    }

    /// First tip position in millimetres.
    pub fn start(&self) -> Point3 {
        self.0[0]
    }

    /// Last tip position in millimetres.
    pub fn end(&self) -> Point3 {
        self.0[3]
    }

    /// Evaluates the cubic up to floating-point rounding for 0 <= t <= 1.
    pub fn point(&self, t: f64) -> Point3 {
        if t == 0.0 {
            self.start()
        } else if t == 1.0 {
            self.end()
        } else {
            split(self.0, t).0[3]
        }
    }

    /// First derivative with respect to the spline parameter.
    pub fn derivative(&self, t: f64) -> Vec3 {
        let [a, b, c, d] = self.0;
        3.0 * (b - a).lerp(c - b, t).lerp((c - b).lerp(d - c, t), t)
    }

    /// Second derivative with respect to the spline parameter.
    pub fn second_derivative(&self, t: f64) -> Vec3 {
        let [a, b, c, d] = self.0;
        6.0 * ((c - b) - (b - a)).lerp((d - c) - (c - b), t)
    }

    /// Constant third derivative with respect to the spline parameter.
    pub fn third_derivative(&self) -> Vec3 {
        let [a, b, c, d] = self.0;
        6.0 * (((d - c) - (c - b)) - ((c - b) - (b - a)))
    }

    /// Conservative bounds in millimetres, from the convex hull of the controls.
    pub fn bounds(&self) -> Aabb3 {
        let mut bounds = Aabb3::empty();
        for point in self.0 {
            bounds.include_point(point);
        }
        bounds
    }

    /// Lower and upper arc length bounds in millimetres, up to floating-point
    /// rounding. Subdivision stops when the local bounds agree to relative
    /// precision within 1e-7, or the work limit is reached.
    pub fn length_bounds(&self) -> [f64; 2] {
        // Subdivide in local coordinates to retain small control edges even
        // when the entire curve has a large absolute work offset.
        length_bounds(self.0.map(|p| p - self.start()), 0)
    }

    /// Arc length in millimetres, the midpoint of the length bounds.
    pub fn length(&self) -> f64 {
        let [lower, upper] = self.length_bounds();
        lower.midpoint(upper)
    }

    /// Subdivides at dyadic parameters in execution order. Each chord and its
    /// cubic use the same local parameter. Their difference is itself a cubic
    /// whose control hull bounds positional error in both directions.
    ///
    /// The subdivision budget is finite. Requests that cannot be certified
    /// within tolerance or yield a zero-length chord fail with a typed error.
    pub fn linearize(&self, tolerance_mm: f64) -> Result<SplinePolyline, SplineError> {
        if !tolerance_mm.is_finite() || tolerance_mm <= 0.0 {
            return Err(SplineError::InvalidTolerance);
        }
        let mut result = SplinePolyline {
            points: vec![self.start()],
            deviation_mm: 0.0,
        };
        let mut pending = vec![(self.0, 0)];
        while let Some((points @ [a, b, c, d], depth)) = pending.pop() {
            let third = (d - a) / 3.0;
            let bound = norm((b - a) - third).max(norm((d - c) - third));
            // Allow for rounding in the world-coordinate subdivision.
            let coordinate_scale = points
                .iter()
                .map(|point| point.abs().max_element())
                .fold(0.0, f64::max);
            let roundoff = (32.0 * (1.0 + f64::from(depth)) * f64::EPSILON) * coordinate_scale;
            if bound + roundoff <= tolerance_mm && a != d {
                result.deviation_mm = result.deviation_mm.max(bound + roundoff);
                result.points.push(d);
            } else {
                if depth == MAX_DEPTH || a == d || roundoff >= tolerance_mm {
                    return Err(SplineError::Resolution);
                }
                let (left, right) = split(points, 0.5);
                pending.push((right, depth + 1));
                pending.push((left, depth + 1));
            }
        }
        Ok(result)
    }
}

fn split([a, b, c, d]: [Point3; 4], t: f64) -> ([Point3; 4], [Point3; 4]) {
    let [ab, bc, cd] = [a.lerp(b, t), b.lerp(c, t), c.lerp(d, t)];
    let [abc, bcd] = [ab.lerp(bc, t), bc.lerp(cd, t)];
    let mid = abc.lerp(bcd, t);
    ([a, ab, abc, mid], [mid, bcd, cd, d])
}

fn norm(v: Vec3) -> f64 {
    v.x.hypot(v.y).hypot(v.z)
}

fn length_bounds(points @ [a, b, c, d]: [Point3; 4], depth: u8) -> [f64; 2] {
    let lower = norm(d - a);
    let upper = (norm(b - a) + norm(c - b) + norm(d - c)).max(lower);
    if depth >= MAX_DEPTH || upper - lower <= upper * 1e-7 {
        return [lower, upper];
    }
    let (left, right) = split(points, 0.5);
    let [llo, lhi] = length_bounds(left, depth + 1);
    let [rlo, rhi] = length_bounds(right, depth + 1);
    [llo + rlo, lhi + rhi]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        DocumentError, Feed, MoveKind, MoveTag, OpId, Span, ToolId, Toolpath, ToolpathDocument,
        ValidateOptions,
    };

    #[test]
    fn spline_geometry_and_wire_version() {
        let curve = CubicSpline::new([
            Point3::ZERO,
            Point3::X,
            Point3::new(2.0, 1.0, 0.0),
            Point3::new(3.0, 1.0, 0.0),
        ])
        .unwrap();
        assert_eq!(curve.point(0.5), Point3::new(1.5, 0.5, 0.0));
        assert_eq!(curve.derivative(0.5), Vec3::new(3.0, 1.5, 0.0));
        assert_eq!(curve.second_derivative(0.5), Vec3::ZERO);
        let [lo, hi] = curve.length_bounds();
        assert!(lo > 10.0_f64.sqrt() && hi - lo < 4e-7);
        let path = Toolpath {
            op: OpId("spline".into()),
            tool: ToolId("1".into()),
            spans: vec![Span::Spline {
                axis: crate::geometry::Unit3::new(Vec3::Z).unwrap(),
                curve,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(300.0),
                tag: MoveTag {
                    pass: Some(3),
                    source: vec![1, 5],
                    ..MoveTag::default()
                },
            }],
            tolerance: Default::default(),
        };
        assert_eq!(path.start_pose().unwrap().tip, curve.start());
        assert_eq!(path.end_pose().unwrap().tip, curve.end());
        assert_eq!(path.bounds(), curve.bounds());
        assert_eq!(path.cutting_length(), curve.length());
        let mut document = ToolpathDocument::new(vec![path]);
        document.validate(&ValidateOptions::default()).unwrap();
        assert_eq!(document.version, 2);
        let wire = document.to_json_string().unwrap();
        assert_eq!(ToolpathDocument::from_json_str(&wire).unwrap(), document);
        document.version = 1;
        assert_eq!(
            document.to_json_string(),
            Err(DocumentError::SplineRequiresVersion2)
        );
    }

    #[test]
    fn spline_linearization_is_deterministic_and_bounded() {
        let curve = CubicSpline::new([
            Point3::ZERO,
            Point3::new(3.0, 3.0, 1.0),
            Point3::new(6.0, -3.0, 1.0),
            Point3::X * 9.0,
        ])
        .unwrap();
        let tolerance = 0.005;
        let polyline = curve.linearize(tolerance).unwrap();
        assert_eq!(curve.linearize(tolerance).unwrap(), polyline);
        assert_eq!(polyline.points.first(), Some(&curve.start()));
        assert_eq!(polyline.points.last(), Some(&curve.end()));
        assert!(polyline.deviation_mm <= tolerance);
        for index in 0..=1000 {
            let p = curve.point(f64::from(index) / 1000.0);
            let distance = polyline
                .points
                .windows(2)
                .map(|pair| {
                    let delta = pair[1] - pair[0];
                    let f = ((p - pair[0]).dot(delta) / delta.length_squared()).clamp(0.0, 1.0);
                    p.distance(pair[0] + delta * f)
                })
                .fold(f64::INFINITY, f64::min);
            assert!(distance <= polyline.deviation_mm);
        }
        assert_eq!(curve.linearize(0.0), Err(SplineError::InvalidTolerance));
        assert_eq!(
            CubicSpline::new([Vec3::ZERO, Vec3::NEG_X, Vec3::X, 2.0 * Vec3::X]),
            Err(SplineError::NonRegular)
        );
        assert!(serde_json::from_str::<CubicSpline>("[[0,0,0],[-1,0,0],[1,0,0],[2,0,0]]").is_err());
    }
}
