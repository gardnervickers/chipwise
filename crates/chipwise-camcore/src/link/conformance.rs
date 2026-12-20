//! Compare a prescribed line or circular arc with its directed subdivision.
//! Length, support, or endpoint agreement alone is insufficient.

use chipwise_geom::Curve3;

use super::check::CURVE_EPS;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Conforms,
    Unresolved,
    Violates,
}

/// This caller has one immutable analytic prescription. Keep travel on its
/// support in execution order, including each turn of a circle. Unsupported
/// observations retain their endpoint constraints, but cannot prove travel.
/// The tolerances apply to analytic descriptors and joins in the part frame.
pub(super) fn subdivision(source: Curve3, observed: &[Curve3]) -> Verdict {
    use Verdict::{Conforms, Unresolved, Violates};

    let length = source.length();
    if source.validate(CURVE_EPS).is_err()
        || length <= CURVE_EPS
        || matches!(source, Curve3::Helix { .. })
        || observed.is_empty()
    {
        return Unresolved;
    }
    let near = |a: chipwise_geom::Point3, b| a.distance(b) <= CURVE_EPS;
    let possible_join = |a: chipwise_geom::Point3, b: chipwise_geom::Point3| {
        !a.is_finite() || !b.is_finite() || near(a, b)
    };
    let mut end = source.start();
    let mut travel = 0.0;
    let mut complete = true;
    for &curve in observed {
        if !possible_join(end, curve.start()) {
            return Violates;
        }
        end = curve.end();
        if curve.validate(CURVE_EPS).is_err()
            || curve.length() <= CURVE_EPS
            || matches!(curve, Curve3::Helix { .. })
        {
            complete = false;
            continue;
        }
        let step = match (source, curve) {
            (Curve3::Line { from, to }, Curve3::Line { from: a, to: b }) => {
                let axis = (to - from) / length;
                let step = (b - a).dot(axis);
                if step <= 0.0 || ((b - a) - axis * step).length() > CURVE_EPS {
                    return Violates;
                }
                step
            }
            (
                Curve3::Arc { center, normal, .. },
                Curve3::Arc {
                    center: other,
                    normal: other_normal,
                    ..
                },
            ) => {
                let Some((radius, other_radius)) = source.radius().zip(curve.radius()) else {
                    return Unresolved;
                };
                if !near(center, other)
                    || (radius - other_radius).abs() > CURVE_EPS
                    || normal.get().distance(other_normal.get()) * radius.max(other_radius)
                        > CURVE_EPS
                {
                    return Violates;
                }
                curve.sweep().unwrap() * radius
            }
            _ => return Violates,
        };
        // Known travel is a lower bound even after a gap. When every earlier
        // step is known, its endpoints must be at their prescribed stations.
        if travel + step > length + CURVE_EPS
            || (complete
                && (!near(source.point_at(travel), curve.start())
                    || !near(source.point_at(travel + step), end)))
        {
            return Violates;
        }
        travel += step;
    }
    if !possible_join(end, source.end()) {
        return Violates;
    }
    if !complete {
        return Unresolved;
    }
    if (length - travel).abs() > CURVE_EPS {
        return Violates;
    }
    Conforms
}

#[cfg(test)]
mod tests {
    use super::{Verdict::*, *};
    use chipwise_geom::{Point3, Unit3};

    #[test]
    fn an_indexed_arc_allows_rounded_supports_and_subdivision() {
        let center = Point3::new(4.0, 7.0, -3.0);
        let x = center + 4.0 * Point3::X;
        let z = center + 4.0 * Point3::Z;
        let arc = |a, b, c| Curve3::arc_from_center(a, b, c, -Unit3::Y, CURVE_EPS).unwrap();
        let circle = arc(x, x, center);
        let first = arc(x, z, center + 1e-12 * Point3::X);
        let last = arc(z, x, center);
        assert_eq!(subdivision(circle, &[first, last]), Conforms);
        assert_eq!(
            subdivision(circle, &[last.reversed(), first.reversed()]),
            Violates
        );
        assert_eq!(subdivision(circle, &[circle, first, last]), Violates);

        let unsupported = Curve3::Helix {
            from: x,
            to: z,
            center,
            normal: -Unit3::Y,
            turns: 0,
        };
        assert_eq!(subdivision(circle, &[unsupported, last]), Unresolved);
        let chord = Curve3::line(z, x).unwrap();
        assert_eq!(subdivision(circle, &[unsupported, chord]), Violates);
    }

    #[test]
    fn line_subdivision_preserves_direction_and_full_height() {
        let a = Point3::new(5.0, -12.0, 4.0);
        let b = a + Point3::new(3.0, 0.0, 5.0);
        let c = a.lerp(b, 0.3);
        let line = |a, b| Curve3::line(a, b).unwrap();
        let required = line(a, b);
        assert_eq!(subdivision(required, &[line(a, c), line(c, b)]), Conforms);
        assert_eq!(
            subdivision(required, &[line(a, c), line(c, a), line(a, b)]),
            Violates
        );
        let high = c + Point3::Z / 256.0;
        assert_eq!(
            subdivision(required, &[line(a, high), line(high, b)]),
            Violates
        );
    }
}
