//! Transfer distance eligibility before any stock or scene query.

use super::{Motion, MoveKind};
use crate::link::LinkOptions;
use chipwise_contact::ToolPose;
use chipwise_geom::Curve3;

/// An authored reach is inclusive and measures tip travel along the offered
/// connector. For a spline the caller supplies an upper length bound.
pub(super) fn within_stay_down(options: &LinkOptions, length_mm: impl FnOnce() -> f64) -> bool {
    options
        .transfers
        .max_stay_down_distance
        .is_none_or(|cap| length_mm() <= cap)
}

pub(super) struct TangentExtension {
    pub(super) index: usize,
    /// Nominal tangent translation used to construct the line. Measuring
    /// rounded endpoints again can move an exact-boundary step over its cap.
    pub(super) length_mm: f64,
}

/// Use the directed lengths of the constructed connector. Only a staggered
/// row return may charge its tangent line to the separate extension limit.
/// It still counts toward the stay-down limit for the whole connector.
pub(super) fn cutting_step(
    options: &LinkOptions,
    from: ToolPose,
    to: ToolPose,
    motions: &[Motion],
    tangent_extension: Option<TangentExtension>,
) -> bool {
    if let Some(extension) = &tangent_extension
        && (!matches!(
            motions.get(extension.index).map(|m| m.curve),
            Some(Curve3::Line { .. })
        ) || !options.transfers.row_turn_extension.is_some_and(|cap| {
            extension.length_mm.is_finite()
                && extension.length_mm > 0.0
                && extension.length_mm <= cap
        }))
    {
        return false;
    }
    let mut end = from;
    let mut step_mm = 0.0;
    for (index, motion) in motions.iter().enumerate() {
        if motion.start() != end || motion.axis != from.axis || motion.kind != MoveKind::Lead {
            return false;
        }
        let length = match motion.curve {
            Curve3::Line { from, to } => from.distance(to),
            Curve3::Arc { .. } => motion.curve.length(),
            Curve3::Helix { .. } => return false,
        };
        if !length.is_finite() || length <= 0.0 {
            return false;
        }
        if let Some(extension) = &tangent_extension
            && extension.index == index
        {
            // Allow floating-point endpoint reconstruction, including
            // translations of the setup. This is an arithmetic allowance,
            // independent of the shop tolerances and length caps.
            let scale = motion
                .curve
                .start()
                .abs()
                .max(motion.curve.end().abs())
                .max_element()
                .max(length);
            if (length - extension.length_mm).abs() > 4.0 * f64::EPSILON * scale {
                return false;
            }
        } else {
            step_mm += length;
        }
        end = motion.end();
    }
    end == to
        && step_mm > 0.0
        && step_mm <= options.cutting_step_reach()
        && tangent_extension
            .is_none_or(|extension| within_stay_down(options, || step_mm + extension.length_mm))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::{Point3, Unit3};

    #[test]
    fn a_tangent_allowance_must_match_the_emitted_line() {
        let from = ToolPose {
            tip: Point3::new(-10., 0., 0.),
            axis: Unit3::Z,
        };
        let join = Point3::new(-9., 0., 0.);
        let to = ToolPose {
            tip: Point3::new(-9., 0.2, 0.),
            ..from
        };
        let line = Motion::line(from.tip, join, from.axis, MoveKind::Lead).unwrap();
        let arc = Motion {
            curve: Curve3::arc_from_center(join, to.tip, join.midpoint(to.tip), Unit3::Z, 0.)
                .unwrap(),
            axis: from.axis,
            kind: MoveKind::Lead,
        };
        let mut options = LinkOptions::default();
        options.transfers.cutting_step_max_length = 0.4;
        options.transfers.row_turn_extension = Some(1.0);
        let eligible = |length_mm| {
            cutting_step(
                &options,
                from,
                to,
                &[line, arc],
                Some(TangentExtension {
                    index: 0,
                    length_mm,
                }),
            )
        };
        assert!(eligible(1.0));
        for wrong in [1.0 - 1e-6, 0.5, f64::NAN, f64::INFINITY] {
            assert!(!eligible(wrong));
        }
    }

    #[test]
    fn a_step_must_join_the_offered_poses_in_the_cutting_mode() {
        let from = ToolPose {
            tip: Point3::ZERO,
            axis: Unit3::Y,
        };
        let to = ToolPose {
            tip: Point3::new(2., 0., 0.),
            ..from
        };
        let line = Motion::line(from.tip, to.tip, from.axis, MoveKind::Lead).unwrap();
        let mut options = LinkOptions::default();
        options.transfers.cutting_step_max_length = 2.0;
        assert!(cutting_step(&options, from, to, &[line], None));

        let fed_travel = Motion {
            kind: MoveKind::Link,
            ..line
        };
        let off_axis = ToolPose {
            axis: Unit3::Z,
            ..to
        };
        assert!(!cutting_step(&options, from, to, &[fed_travel], None));
        assert!(!cutting_step(&options, from, off_axis, &[line], None));
        assert!(!cutting_step(&options, to, from, &[line], None));

        options.transfers.cutting_step_max_length = 2.0f64.next_down();
        assert!(!cutting_step(&options, from, to, &[line], None));
        options.transfers.cutting_step_max_length = 2.0;
        options.transfers.full_retract_between_pieces = true;
        assert!(!cutting_step(&options, from, to, &[line], None));
    }
}
