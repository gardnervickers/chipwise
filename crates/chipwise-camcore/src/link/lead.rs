//! Geometry of a composed lead: a horizontal arc tangent to the cut, a
//! straight segment on its outer end and a vertical arc that brings the tool
//! to depth away from the cut.

use chipwise_geom::{Curve3, Point3, Unit3, Vec3};

use super::{LeadShape, check::CURVE_EPS};

/// Curves of a lead at a cut endpoint, each in its direction of travel and
/// listed from the cut outward: the horizontal arc, the line, then the
/// vertical arc. `tangent` is the cut's travel direction at `end`, `side` the
/// unit direction of the clear side and `axis` the tool axis.
pub(super) fn curves(
    shape: LeadShape,
    scale: f64,
    end: Point3,
    tangent: Vec3,
    side: Vec3,
    axis: Vec3,
    incoming: bool,
) -> Option<[Option<Curve3>; 3]> {
    // A lead-in lies behind the start of the cut and a lead-out ahead of its end.
    let away = tangent * if incoming { -1.0 } else { 1.0 };
    let directed = |inner: Point3, outer: Point3| {
        if incoming {
            (outer, inner)
        } else {
            (inner, outer)
        }
    };
    let arc = |inner: Point3, outer: Point3, center: Point3| {
        let (from, to) = directed(inner, outer);
        let normal = Unit3::new((from - center).cross(to - center))?;
        Curve3::arc_from_center(from, to, center, normal, CURVE_EPS).ok()
    };
    let mut outer = end;
    // Unit direction in which the lead leaves its outer end.
    let mut leaving = away;
    let mut curves = [None; 3];

    let radius = shape.radius * scale;
    if radius > 0.0 {
        let (sin, cos) = chipwise_trig::sin_cos(shape.sweep);
        let center = end + side * radius;
        let radial = away * sin - side * cos;
        let start = center + radial * radius;
        // The same turn serves both ends, and it also fixes the plane of a
        // half circle, whose endpoints alone do not.
        let (from, to) = directed(end, start);
        let normal = Unit3::new(tangent.cross(side))?;
        curves[0] = Some(Curve3::arc_from_center(from, to, center, normal, CURVE_EPS).ok()?);
        outer = start;
        leaving = if shape.perpendicular {
            radial
        } else {
            away * cos + side * sin
        };
    } else if shape.perpendicular {
        leaving = side;
    }

    let length = shape.line_length * scale;
    if length > 0.0 {
        let start = outer + leaving * length;
        let (from, to) = directed(outer, start);
        curves[1] = Some(Curve3::line(from, to).ok()?);
        outer = start;
    }

    let rise = shape.vertical_radius * scale;
    if rise > 0.0 {
        let center = outer + axis * rise;
        curves[2] = Some(arc(outer, center + leaving * rise, center)?);
    }
    curves.iter().any(Option::is_some).then_some(curves)
}
