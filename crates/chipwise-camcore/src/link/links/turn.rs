//! Short surface returns between directed strokes.

use super::{CURVE_EPS, Motion, SplitReason};
use crate::{link::LinkOptions, pipeline::OpInput};
use chipwise_contact::ToolPose;
use chipwise_geom::{Curve3, Point3, Unit3};
use chipwise_toolpath::MoveKind;

pub(in crate::link) fn permitted(
    job: &OpInput<'_>,
    after: Option<SplitReason>,
    before: Option<SplitReason>,
) -> bool {
    job.region.is_none()
        && job.selection().containment.is_empty()
        && [after, before]
            .into_iter()
            .all(|reason| matches!(reason, None | Some(SplitReason::OffTarget)))
}

pub(in crate::link) fn connect(
    from: ToolPose,
    start: Unit3,
    to: ToolPose,
    end: Unit3,
    options: &LinkOptions,
    min_length: f64,
) -> Option<[Motion; 2]> {
    let step = options.cutting_step_reach();
    let extension = options.transfers.row_turn_extension?;
    if from.axis != to.axis || step == 0. {
        return None;
    }
    // Aligned rows, including roundoff-sized differences, need no
    // extension. Joining them directly also avoids sub-resolution lines.
    if let Some(pair) = biarc(from, start, to, end, step)
        && pair.iter().all(|m| m.curve.length() > min_length)
    {
        return Some(pair);
    }
    // Align staggered, parallel rows before rounding the end. Bound
    // the tangent extension and the transverse step independently.
    if (start.get() + end.get()).length() >= CURVE_EPS {
        return None;
    }
    let along = (to.tip - from.tip).dot(start.get());
    let a = from.tip + along.max(0.) * start.get();
    let b = to.tip - along.min(0.) * start.get();
    if along.abs() <= min_length
        || along.abs() > extension
        || a.distance(b) <= min_length.max(CURVE_EPS)
    {
        return None;
    }
    let normal = Unit3::new(start.get().cross(b - a))?;
    let arc = Curve3::arc_from_center(a, b, a.midpoint(b), normal, CURVE_EPS).ok()?;
    if arc.length() > step || arc.length() + along.abs() > options.stay_down_reach() {
        return None;
    }
    let kind = MoveKind::Lead;
    let axis = from.axis;
    let turn = Motion {
        curve: arc,
        axis,
        kind,
    };
    Some(if along > 0. {
        [Motion::line(from.tip, a, axis, kind)?, turn]
    } else {
        [turn, Motion::line(b, to.tip, axis, kind)?]
    })
}

/// Interpolate both directed endpoints with two tangent circular arcs.
/// The arcs can lie in different planes. Neither cuts back into a row.
/// As for a straight step, the caller must sweep the actual curves.
fn biarc(
    from: ToolPose,
    start: Unit3,
    to: ToolPose,
    end: Unit3,
    reach: f64,
) -> Option<[Motion; 2]> {
    let u = start.get();
    let v = end.get();
    let chord = to.tip - from.tip;
    if u.dot(v) >= 0.0 || from.axis != to.axis {
        return None;
    }
    // Extend each tangent by d towards the join. Their outer points
    // must be 2d apart. Their midpoint is then on both tangent circles,
    // and the line through them gives both arcs the same join tangent.
    let a = 2.0 * (1.0 - u.dot(v));
    let b = chord.dot(u + v);
    let d = ((b * b + a * chord.length_squared()).sqrt() - b) / a;
    let join = from.tip.midpoint(to.tip) + (u - v) * (0.5 * d);
    let first = arc(from.tip, start, join)?;
    let second = arc(to.tip, -end, join)?.reversed();
    if first.length() + second.length() > reach
        || first
            .tangent_at(first.length())
            .get()
            .distance(second.tangent_at(0.).get())
            > CURVE_EPS
    {
        return None;
    }
    Some([first, second].map(|curve| Motion {
        curve,
        axis: from.axis,
        kind: MoveKind::Lead,
    }))
}

fn arc(p: Point3, tangent: Unit3, join: Point3) -> Option<Curve3> {
    let chord = join - p;
    // Exclude loops, singular circles and turns that curl back past
    // the endpoint. The centre lies on the perpendicular bisector.
    if chord.dot(tangent.get()) <= CURVE_EPS {
        return None;
    }
    let normal = Unit3::new(tangent.get().cross(chord))?;
    let radial = normal.get().cross(tangent.get());
    let radius = 0.5 * chord.length_squared() / radial.dot(chord);
    Curve3::arc_from_center(p, join, p + radial * radius, normal, CURVE_EPS).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oblique_and_level_turns_preserve_the_three_tangent_joins() {
        let from = ToolPose {
            tip: Point3::new(-2., 3., -4.),
            axis: Unit3::Z,
        };
        let to = ToolPose {
            tip: from.tip + Point3::new(0.02, 0.2, 0.04),
            ..from
        };
        let mut options = LinkOptions::default();
        options.transfers.row_turn_extension = Some(0.);
        options.transfers.cutting_step_max_length = 0.5;
        for end in [-Unit3::X, Unit3::new(Point3::new(-1., 0., 0.3)).unwrap()] {
            let [a, b] = connect(from, Unit3::X, to, end, &options, 1e-7).unwrap();
            assert_eq!(a.start(), from);
            assert_eq!(b.end(), to);
            assert_eq!(a.end(), b.start());
            assert!(a.curve.tangent_at(0.).angle_to(&Unit3::X) < 1e-7);
            assert!(b.curve.tangent_at(b.curve.length()).angle_to(&end) < 1e-7);
            assert!(
                a.curve
                    .tangent_at(a.curve.length())
                    .angle_to(&b.curve.tangent_at(0.))
                    < 1e-7
            );
        }
        assert!(connect(from, Unit3::X, to, Unit3::X, &options, 1e-7).is_none());
        assert!(
            connect(
                from,
                Unit3::X,
                ToolPose {
                    axis: Unit3::Y,
                    ..to
                },
                -Unit3::X,
                &options,
                1e-7
            )
            .is_none()
        );
    }
}
