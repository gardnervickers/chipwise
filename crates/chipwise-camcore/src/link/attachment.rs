//! Fixed-axis attachment eligibility. Callers own the source station and
//! choice of attachments. Stock and machine checks apply to the result.

use chipwise_contact::ToolPose;

use super::check::{CURVE_EPS, Motion};

/// The known endpoint poses and every join must agree in part coordinates.
/// The empty path is an explicit bare attachment, with the same pose at
/// both ends. Axial displacement counts even when the projection is equal.
pub(super) fn connects(
    from: ToolPose,
    to: ToolPose,
    moves: impl IntoIterator<Item = Motion>,
) -> bool {
    let same_pose =
        |a: ToolPose, b: ToolPose| a.axis == b.axis && a.tip.distance(b.tip) <= CURVE_EPS;
    let mut pose = from;
    for motion in moves {
        if !same_pose(pose, motion.start()) {
            return false;
        }
        pose = motion.end();
    }
    same_pose(pose, to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::{Point3, Unit3};
    use chipwise_toolpath::MoveKind;

    #[test]
    fn attachment_uses_directed_full_poses_in_an_indexed_frame() {
        let start = ToolPose {
            tip: Point3::new(3.0, 4.0, 8.0),
            axis: Unit3::Y,
        };
        let to = ToolPose {
            tip: start.tip + Point3::X,
            ..start
        };
        let middle = start.tip + 0.5 * Point3::X;
        let line = |a, b| Motion::line(a, b, start.axis, MoveKind::Lead).unwrap();
        let first = line(start.tip, middle);
        let last = line(middle, to.tip);
        assert!(connects(start, to, [first, last]));
        assert!(connects(to, to, []));
        assert!(!connects(start, to, []));
        assert!(!connects(start, to, [last, first]));
        // The path still has exactly the same projection in the tool plane.
        let high = middle + Point3::Y / 256.0;
        assert!(!connects(start, to, [first, line(high, to.tip)]));
        assert!(!connects(
            ToolPose {
                axis: -start.axis,
                ..start
            },
            to,
            [first, last]
        ));
    }
}
