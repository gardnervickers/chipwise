//! Pivot arithmetic for controllers without tool-centre-point control.
//!
//! Lowered motion states the tool tip in the part frame together with the
//! rotary angles, which is what a TCP controller is programmed in. A
//! controller with identity kinematics instead moves each axis linearly
//! between programmed values, so the post has to write where the linear
//! axes must be for the tip to be in the right place on the turned part,
//! and has to break a turning move into blocks short enough that linear
//! axis motion stays on the intended path.
#![forbid(unsafe_code)]

use chipwise_kinematics::{
    Joints, Kinematics, MachineModel, Point, add, cross, lower::timing::Rates, norm, scale, sub,
};
use chipwise_tools::RotarySide;

use super::{joints, xyz};

/// Largest deviation of a rapid from its lowered path caused by linear axis
/// interpolation, in millimetres. Feed moves use the post's chord budget.
pub(super) const RAPID_CHORD_MM: f64 = 0.05;

/// Most blocks one lowered move may become.
pub(super) const MAX_PIECES: f64 = 100_000.0;

/// Programmed linear coordinates, in the work frame with tool length
/// compensation active, that put the tip at `tip` with the rotaries at
/// `angles` degrees.
pub(super) fn carriage(kin: &dyn Kinematics, tip: Point, angles: Point, gauge: f64) -> Point {
    xyz(kin.joints_for_tip(tip, joints(tip, angles), gauge))
}

/// Linear interpolation of rotary angles in degrees.
pub(super) fn angles_at(from: Point, to: Point, fraction: f64) -> Point {
    add(from, scale(sub(to, from), fraction))
}

/// Upper bound, in millimetres, on how far the tip leaves its lowered path
/// relative to the part when one block moves the linear axes and rotaries
/// linearly between two states that lowering joined with a straight tip
/// path and linear angles.
///
/// The programmed point is a rotation of the tip about the pivot, plus the
/// tool lever when the rotary carries the tool, and a chord deviates from a
/// curve by at most an eighth of the curve's largest second derivative
/// along the move. Both bounds fall with the square of the block count.
pub(super) fn chord_bound(
    machine: &MachineModel,
    gauge: f64,
    tips: [Point; 2],
    angles: [Point; 2],
) -> f64 {
    let angular: f64 = sub(angles[1], angles[0])
        .into_iter()
        .map(|degrees| degrees.abs().to_radians())
        .sum();
    if angular == 0.0 {
        return 0.0;
    }
    // One table rotary programs c = p + R x, with R the turn by the signed
    // angle about the zero-angle axis a and x = tip - p affine in the move
    // fraction. For w = sign × angular travel in radians,
    // c'' = R (2 w a × x' + w² a × (a × x)). R keeps lengths and the rest is
    // affine in the fraction, so its norm is convex and peaks at an end.
    if let [axis] = machine.rotaries()
        && axis.side == RotarySide::Table
    {
        let i = axis.name.index();
        let turn = joints(tips[1], angles[1])[i] - joints(tips[0], angles[0])[i];
        let w = (axis.sign * turn).to_radians();
        let a = axis.direction.get().to_array();
        let swing = scale(cross(a, sub(tips[1], tips[0])), 2.0 * w);
        let peak = tips
            .into_iter()
            .map(|tip| {
                let x = sub(tip, axis.pivot);
                norm(add(swing, scale(cross(a, cross(a, x)), w * w)))
            })
            .fold(0.0, f64::max);
        return peak / 8.0;
    }
    // Otherwise bound the second derivative by `w² (r + lever) + 2 w v`, for
    // total angular travel `w`, tip travel `v` and greatest distance `r`
    // from the pivot.
    let lever = if machine
        .rotaries()
        .iter()
        .any(|axis| axis.side != RotarySide::Table)
    {
        gauge.abs()
    } else {
        0.0
    };
    // A pivot post has one rotary, and distance from its pivot bounds the
    // distance from its axis.
    let reach: f64 = machine
        .rotaries()
        .iter()
        .map(|axis| norm(sub(tips[0], axis.pivot)).max(norm(sub(tips[1], axis.pivot))))
        .sum();
    let radius = reach + lever;
    let speed = norm(sub(tips[1], tips[0]));
    (angular * angular * radius + 2.0 * angular * speed) / 8.0
}

/// Time, in seconds, that one exact-stop block needs to move every joint
/// linearly between two states, when it would take `nominal` seconds at the
/// requested feed with unlimited acceleration. The simulator times a block
/// with the same model and refuses an inverse-time word it cannot achieve.
pub(super) fn exact_stop_seconds(
    kin: &dyn Kinematics,
    from: Joints,
    to: Joints,
    nominal: f64,
) -> f64 {
    let mut rates = Rates::default();
    for &joint in kin.joints() {
        let i = joint.name.index();
        rates.constrain(joint, (to[i] - from[i]).abs(), 0.0);
    }
    let limited = rates.profile(f64::INFINITY).duration();
    // A block held to a joint's limit keeps a small margin, so rounding of
    // the programmed coordinates cannot push the decoded block over it.
    if limited >= nominal {
        limited * (1.0 + RATE_MARGIN)
    } else {
        rates.profile(nominal.recip()).duration()
    }
}

/// Relative margin kept below a joint's velocity limit on a rate-limited block.
const RATE_MARGIN: f64 = 1e-3;

/// Number of equal blocks that keeps each block's [chord_bound] within a
/// tolerance. The bound falls with the square of the count.
pub(super) fn pieces(bound: f64, tolerance: f64) -> Option<usize> {
    let count = (bound / tolerance).sqrt().ceil().max(1.0);
    (count.is_finite() && count <= MAX_PIECES).then_some(count as usize)
}
