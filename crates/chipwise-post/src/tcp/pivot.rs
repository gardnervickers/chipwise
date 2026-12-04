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
    Joints, Kinematics, MachineModel, Point, add, lower::timing::Rates, norm, scale, sub,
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
/// The programmed point is a rotation of the tip about the pivots, plus the
/// tool lever when a rotary carries the tool. Its second derivative along
/// the move is at most `w² (r + lever) + 2 w v`, for total angular travel
/// `w`, tip travel `v` and greatest distance `r` from the pivots, and a
/// chord deviates from a curve by at most an eighth of that.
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
    let lever = if machine
        .rotaries()
        .iter()
        .any(|axis| axis.side != RotarySide::Table)
    {
        gauge.abs()
    } else {
        0.0
    };
    // Distance from a pivot bounds the distance from its axis. A stage that
    // rides on another also carries the offset between their pivots, which
    // is at most the two distances from the tip.
    let reach: f64 = machine
        .rotaries()
        .iter()
        .map(|axis| norm(sub(tips[0], axis.pivot)).max(norm(sub(tips[1], axis.pivot))))
        .sum();
    let stacked = if machine.rotaries().len() > 1 {
        2.0
    } else {
        1.0
    };
    let radius = stacked * reach + lever;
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
