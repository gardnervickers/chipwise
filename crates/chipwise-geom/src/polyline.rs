//! Piecewise linear paths parameterized by cumulative arc length in millimetres.

use crate::{Aabb2, Aabb3, GeomError, Point2, Point3, Unit2, Unit3};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Points<P> {
    points: Vec<P>,
}

// Keep arc-length sampling and simplification identical in both dimensions.
macro_rules! polyline {
    ($name:ident, $point:ty, $unit:ty, $bounds:ty, $serde_from:literal, $norm:expr) => {
        /// A polyline with cached cumulative arc lengths.
        ///
        /// Serialized as an object containing only its `points` array. The
        /// cache is rebuilt by the validating constructor when deserialized.
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(try_from = $serde_from)]
        pub struct $name {
            points: Vec<$point>,
            #[serde(skip)]
            cumulative: Vec<f64>,
        }

        impl TryFrom<Points<$point>> for $name {
            type Error = GeomError;

            fn try_from(data: Points<$point>) -> Result<Self, Self::Error> {
                Self::new(data.points)
            }
        }

        impl $name {
            /// Creates a path, dropping exact duplicate consecutive points.
            ///
            /// Empty input, non-finite points and unrepresentable lengths are
            /// rejected. A single point is a valid path of length zero.
            pub fn new(mut points: Vec<$point>) -> Result<Self, GeomError> {
                if points.is_empty() {
                    return Err(GeomError::Degenerate {
                        what: "empty polyline",
                        value_mm: 0.0,
                    });
                }
                if points.iter().any(|point| !point.is_finite()) {
                    return Err(GeomError::NonFinite {
                        what: "polyline point",
                    });
                }
                points.dedup();
                let cumulative = Self::cumulative_lengths(&points)?;
                Ok(Self { points, cumulative })
            }

            fn cumulative_lengths(points: &[$point]) -> Result<Vec<f64>, GeomError> {
                let mut cumulative = Vec::with_capacity(points.len());
                let mut length = 0.0;
                cumulative.push(length);
                for pair in points.windows(2) {
                    length += ($norm)(pair[1] - pair[0]);
                    if !length.is_finite() {
                        return Err(GeomError::NonFinite {
                            what: "polyline length",
                        });
                    }
                    cumulative.push(length);
                }
                Ok(cumulative)
            }

            /// Returns the vertices in traversal order.
            pub fn points(&self) -> &[$point] {
                &self.points
            }

            /// Returns the total path length in millimetres.
            pub fn length(&self) -> f64 {
                self.cumulative[self.cumulative.len() - 1]
            }

            /// Returns the point at arc length `s`, clamped to the endpoints.
            ///
            /// A NaN parameter evaluates to the first point.
            pub fn point_at(&self, s: f64) -> $point {
                if s.is_nan() || s <= 0.0 {
                    return self.points[0];
                }
                if s >= self.length() {
                    return self.points[self.points.len() - 1];
                }
                let i = self.cumulative.partition_point(|&distance| distance <= s) - 1;
                let start = self.cumulative[i];
                let fraction = (s - start) / (self.cumulative[i + 1] - start);
                self.points[i] + (self.points[i + 1] - self.points[i]) * fraction
            }

            /// Returns the segment's unit tangent at arc length `s`.
            ///
            /// Parameters clamp as in [`Self::point_at`]. At a vertex the
            /// outgoing segment supplies the tangent, except at the final
            /// vertex where the incoming segment supplies it. A single-point
            /// path has no tangent.
            pub fn tangent_at(&self, s: f64) -> Result<$unit, GeomError> {
                if self.points.len() == 1 {
                    return Err(GeomError::Degenerate {
                        what: "single-point polyline tangent",
                        value_mm: 0.0,
                    });
                }
                let i = if s.is_nan() || s <= 0.0 {
                    0
                } else if s >= self.length() {
                    self.points.len() - 2
                } else {
                    self.cumulative.partition_point(|&distance| distance <= s) - 1
                };
                let delta = self.points[i + 1] - self.points[i];
                <$unit>::new(delta / delta.abs().max_element()).ok_or(GeomError::Degenerate {
                    what: "polyline tangent",
                    value_mm: 0.0,
                })
            }

            /// Returns the arc length at a zero-based vertex index.
            pub fn param_of_vertex(&self, i: usize) -> Result<f64, GeomError> {
                self.cumulative
                    .get(i)
                    .copied()
                    .ok_or(GeomError::OutOfRange {
                        what: "polyline vertex index",
                        value: i as f64,
                        min: 0.0,
                        max: (self.points.len() - 1) as f64,
                    })
            }

            /// Returns the arc length, point and distance of the closest position.
            ///
            /// Equal distances favor the earliest path position. For a
            /// non-finite query the distance is infinite and the returned
            /// position is the first vertex.
            pub fn closest_point(&self, p: $point) -> (f64, $point, f64) {
                let start = self.points[0];
                if !p.is_finite() {
                    return (0.0, start, f64::INFINITY);
                }
                let mut closest = (0.0, start, ($norm)(p - start));
                for (i, pair) in self.points.windows(2).enumerate() {
                    let (fraction, point, distance) = Self::project(p, pair[0], pair[1]);
                    if distance < closest.2 {
                        let start = self.cumulative[i];
                        let end = self.cumulative[i + 1];
                        closest = (start + (end - start) * fraction, point, distance);
                    }
                }
                closest
            }

            fn project(p: $point, start: $point, end: $point) -> (f64, $point, f64) {
                let delta = end - start;
                let scale = delta.abs().max_element();
                if scale == 0.0 {
                    return (0.0, start, ($norm)(p - start));
                }
                if !scale.is_finite() {
                    return (0.0, start, f64::INFINITY);
                }
                let scaled_delta = delta / scale;
                let squared_length = scaled_delta.length_squared();
                let mut projection = ((p - start) / scale).dot(scaled_delta);
                if !projection.is_finite() {
                    // Scale before subtracting or taking the dot product when
                    // the query and segment have very different magnitudes.
                    let input_scale = p.abs().max_element().max(start.abs().max_element());
                    let along = (p / input_scale - start / input_scale).dot(scaled_delta);
                    projection = if along == 0.0 {
                        0.0
                    } else {
                        along / (scale / input_scale)
                    };
                }
                let fraction = (projection / squared_length).clamp(0.0, 1.0);
                let point = if fraction == 1.0 {
                    end
                } else {
                    start + delta * fraction
                };
                (fraction, point, ($norm)(p - point))
            }

            /// Samples at equal arc-length intervals of at most `spacing` mm.
            ///
            /// Both endpoints are included. A single-point path is returned
            /// unchanged. Spacing must be finite and strictly positive.
            pub fn resample_uniform(&self, spacing: f64) -> Result<Self, GeomError> {
                if !spacing.is_finite() {
                    return Err(GeomError::NonFinite {
                        what: "polyline sample spacing",
                    });
                }
                if spacing <= 0.0 {
                    return Err(GeomError::OutOfRange {
                        what: "polyline sample spacing",
                        value: spacing,
                        min: f64::from_bits(1),
                        max: f64::MAX,
                    });
                }
                if self.points.len() == 1 {
                    return Ok(self.clone());
                }
                let intervals = (self.length() / spacing).ceil().max(1.0);
                let max_intervals = isize::MAX as usize / std::mem::size_of::<$point>() - 1;
                let capacity_error = || GeomError::OutOfRange {
                    what: "polyline sample interval count",
                    value: intervals,
                    min: 1.0,
                    max: max_intervals as f64,
                };
                if intervals > max_intervals as f64 {
                    return Err(capacity_error());
                }
                let mut points = Vec::new();
                points
                    .try_reserve_exact(intervals as usize + 1)
                    .map_err(|_| capacity_error())?;
                for i in 0..=intervals as usize {
                    points.push(self.point_at(self.length() * (i as f64 / intervals)));
                }
                Self::new(points)
            }

            /// Applies Douglas–Peucker simplification with a deviation of at most `tol` mm.
            ///
            /// Endpoints are kept. The earliest vertex wins ties when a span
            /// must be split. Tolerance must be finite and nonnegative.
            pub fn simplify(&self, tol: f64) -> Result<Self, GeomError> {
                if !tol.is_finite() {
                    return Err(GeomError::NonFinite {
                        what: "polyline simplification tolerance",
                    });
                }
                if tol < 0.0 {
                    return Err(GeomError::OutOfRange {
                        what: "polyline simplification tolerance",
                        value: tol,
                        min: 0.0,
                        max: f64::MAX,
                    });
                }
                let last = self.points.len() - 1;
                let mut stack = vec![(0, last)];
                let mut kept = vec![false; self.points.len()];
                kept[0] = true;
                kept[last] = true;
                while let Some((start, end)) = stack.pop() {
                    let mut greatest = tol;
                    let mut split = None;
                    for i in start + 1..end {
                        let (_, _, distance) =
                            Self::project(self.points[i], self.points[start], self.points[end]);
                        if distance > greatest {
                            greatest = distance;
                            split = Some(i);
                        }
                    }
                    if let Some(i) = split {
                        kept[i] = true;
                        stack.extend([(i, end), (start, i)]);
                    }
                }
                Self::new(
                    self.points
                        .iter()
                        .zip(kept)
                        .filter_map(|(&p, keep)| keep.then_some(p))
                        .collect(),
                )
            }

            /// Returns the same path traversed in the opposite direction.
            pub fn reversed(&self) -> Self {
                let points: Vec<_> = self.points.iter().rev().copied().collect();
                let cumulative = Self::cumulative_lengths(&points).unwrap_or_else(|_| {
                    // The original total is finite even if adding the same
                    // segment lengths in reverse order rounds to infinity.
                    self.cumulative
                        .iter()
                        .rev()
                        .map(|s| self.length() - s)
                        .collect()
                });
                Self { points, cumulative }
            }

            /// Returns the axis-aligned bounds of all vertices.
            pub fn bounds(&self) -> $bounds {
                <$bounds>::from_points(self.points.iter().copied())
            }
        }
    };
}

polyline!(
    Polyline2,
    Point2,
    Unit2,
    Aabb2,
    "Points<Point2>",
    |v: Point2| v.x.hypot(v.y)
);
polyline!(
    Polyline3,
    Point3,
    Unit3,
    Aabb3,
    "Points<Point3>",
    |v: Point3| { v.x.hypot(v.y).hypot(v.z) }
);

impl Polyline2 {
    /// Returns the signed area in square millimetres of an exactly closed path.
    ///
    /// Counterclockwise traversal gives positive area. Open paths return
    /// `None` and a single-point path has zero area.
    pub fn signed_area(&self) -> Option<f64> {
        let origin = self.points[0];
        if self.points.last() != Some(&origin) {
            return None;
        }
        let twice_area: f64 = self
            .points
            .windows(2)
            .map(|pair| (pair[0] - origin).perp_dot(pair[1] - origin))
            .sum();
        Some(0.5 * twice_area)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use proptest::test_runner::RngSeed;

    #[test]
    fn sampling_uses_arc_length_and_caches_vertex_parameters() {
        let corner = Point3::new(3.0, 0.0, 0.0);
        let end = Point3::new(3.0, 0.0, 4.0);
        let path = Polyline3::new(vec![Point3::ZERO, corner, corner, end]).unwrap();
        assert_eq!(path.points(), &[Point3::ZERO, corner, end]);
        assert_eq!(path.length(), 7.0);
        assert_eq!(path.point_at(4.0), Point3::new(3.0, 0.0, 1.0));
        assert_eq!(path.point_at(f64::NAN), Point3::ZERO);
        assert_eq!(path.point_at(-1.0), Point3::ZERO);
        assert_eq!(path.point_at(8.0), end);
        assert_eq!(path.param_of_vertex(1).unwrap(), 3.0);
        assert!(path.param_of_vertex(3).is_err());
        assert_eq!(path.tangent_at(2.0).unwrap(), Unit3::X);
        assert_eq!(path.tangent_at(3.0).unwrap(), Unit3::Z);
        assert_eq!(path.tangent_at(7.0).unwrap(), Unit3::Z);
        assert_eq!(path.reversed().point_at(3.0), path.point_at(4.0));
        assert_eq!(path.bounds().min, Point3::ZERO);
        assert_eq!(path.bounds().max, end);

        let samples = path.resample_uniform(2.0).unwrap();
        assert_eq!(samples.points().len(), 5);
        for (i, p) in samples.points().iter().enumerate() {
            assert_eq!(*p, path.point_at(1.75 * i as f64));
        }
        assert!(path.resample_uniform(f64::from_bits(1)).is_err());
    }

    #[test]
    fn closed_planar_area_is_signed_and_open_area_is_absent() {
        let start = Point2::splat(1e10);
        let open = vec![
            start,
            start + Point2::X,
            start + Point2::ONE,
            start + Point2::Y,
        ];
        assert_eq!(Polyline2::new(open.clone()).unwrap().signed_area(), None);
        let mut closed = open;
        closed.push(start);
        let path = Polyline2::new(closed).unwrap();
        assert_eq!(path.length(), 4.0);
        assert_eq!(path.signed_area(), Some(1.0));
        assert_eq!(path.reversed().signed_area(), Some(-1.0));
    }

    #[test]
    fn serde_rebuilds_cache_and_rejects_invalid_data() {
        let a = Polyline2::new(vec![Point2::ZERO, Point2::X]).unwrap();
        let b = Polyline3::new(vec![Point3::ZERO, Point3::Y]).unwrap();
        let json = serde_json::to_string(&(&a, &b)).unwrap();
        assert_eq!(
            json,
            r#"[{"points":[[0.0,0.0],[1.0,0.0]]},{"points":[[0.0,0.0,0.0],[0.0,1.0,0.0]]}]"#
        );
        assert_eq!(
            serde_json::from_str::<(Polyline2, Polyline3)>(&json).unwrap(),
            (a, b)
        );
        assert!(serde_json::from_str::<Polyline3>(r#"{"points":[]}"#).is_err());
        assert!(Polyline3::new(vec![Point3::NAN]).is_err());
        assert!(Polyline2::new(vec![Point2::splat(f64::MAX), Point2::splat(-f64::MAX)]).is_err());
    }

    #[test]
    fn closest_point_prefers_the_earliest_position_on_a_retraced_edge() {
        let path = Polyline3::new(vec![Point3::ZERO, Point3::X, Point3::ZERO]).unwrap();
        let query = Point3::new(0.25, 1.0, 0.0);
        assert_eq!(path.closest_point(query), (0.25, Point3::X * 0.25, 1.0));
        assert!(path.simplify(-0.1).is_err());
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 100,
            rng_seed: RngSeed::Fixed(0xA7C1_70FE),
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn closest_point_agrees_with_dense_sampling(
            points in prop::collection::vec((-10.0..10.0, -10.0..10.0, -10.0..10.0), 2..12),
            query in (-10.0..10.0, -10.0..10.0, -10.0..10.0),
        ) {
            let path = Polyline3::new(points.into_iter().map(Point3::from).collect()).unwrap();
            let query = Point3::from(query);
            let (s, point, distance) = path.closest_point(query);
            let sample_step = path.length() / 1024.0;
            let brute_distance = (0..=1024)
                .map(|i| path.point_at(sample_step * f64::from(i)).distance(query))
                .fold(f64::INFINITY, f64::min);
            prop_assert!(distance <= brute_distance + 1e-12);
            prop_assert!(brute_distance - distance <= sample_step / 2.0 + 1e-12);
            prop_assert!(path.point_at(s).distance(point) <= 1e-12);
            prop_assert!((distance - point.distance(query)).abs() <= 1e-12);
        }

        #[test]
        fn simplification_respects_the_deviation_limit(
            vertices in prop::collection::vec((-20.0..20.0, -10.0..10.0, -5.0..5.0), 2..40),
            tolerance in 0.0..20.0,
        ) {
            let path = Polyline3::new(vertices.into_iter().map(Point3::from).collect()).unwrap();
            let simplified = path.simplify(tolerance).unwrap();
            prop_assert_eq!(path.points().first(), simplified.points().first());
            prop_assert_eq!(path.points().last(), simplified.points().last());
            for pair in path.points().windows(2) {
                for i in 0..=8 {
                    let point = pair[0].lerp(pair[1], f64::from(i) / 8.0);
                    prop_assert!(simplified.closest_point(point).2 <= tolerance + 1e-12);
                }
            }
        }
    }
}
