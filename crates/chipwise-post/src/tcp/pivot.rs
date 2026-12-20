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
    JointName, Joints, Kinematics, MachineModel, Point, add, cross, dot, lower::timing::Rates,
    norm, scale, sub,
};
use chipwise_tools::RotarySide;

use super::{curve::Curve, joints, xyz};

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

/// Fixed rotaries map a work-tip curve to the carriage by a proper
/// isometry. The head and gauge translate points only, and the table
/// rotation preserves the directed sweep and axial rise.
pub(super) fn carriage_curve(
    kin: &dyn Kinematics,
    curve: Curve,
    angles: Point,
    gauge: f64,
) -> Curve {
    let point = |p| carriage(kin, p, angles, gauge);
    Curve {
        from: point(curve.from),
        to: point(curve.to),
        center: point(curve.center),
        normal: kin.linear_delta_for_tip(curve.normal, joints([0.0; 3], angles)),
        sweep: curve.sweep,
    }
}

/// Maximum tip displacement per radian of rotary rounding for a pivot post.
/// On a table it is the distance to the axis. Distance is convex along a
/// line, including the centre line of a helix. Enclose each turn by its
/// radius around that line. A head rotates only its pivot-to-tool vector.
pub(super) fn tip_lever(
    machine: &MachineModel,
    gauge: f64,
    ends: [Point; 2],
    curve: Option<Curve>,
) -> f64 {
    let [axis] = machine.rotaries() else {
        return f64::INFINITY;
    };
    let distance = |p| norm(cross(axis.direction.get().to_array(), sub(p, axis.pivot)));
    if axis.side == RotarySide::Head {
        return distance([0., 0., -gauge]);
    }
    if let Some(c) = curve {
        let rise = dot(sub(c.to, c.from), c.normal);
        let end = add(c.center, scale(c.normal, rise));
        return distance(c.center).max(distance(end)) + c.radius();
    }
    distance(ends[0]).max(distance(ends[1]))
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

/// Upper bound on part-relative tip speed per unit of block progress.
/// Evaluate the actual rounded carriage words, including unwrapped turns.
fn tip_speed_bound(kin: &dyn Kinematics, from: Joints, to: Joints, gauge: f64) -> Option<f64> {
    let [axis] = kin.rotary() else { return None };
    let i = JointName::parse(&axis.name)?.index();
    let turn = (to[i] - from[i]).to_radians() * axis.sign;
    let omega = scale(axis.axis, turn);
    let delta = sub(xyz(to), xyz(from));
    match axis.moves {
        RotarySide::Table => {
            // Inverse rotation preserves the norm of c' - omega x (c-p).
            // This vector is affine, so its norm peaks at an endpoint.
            let speed = |q| norm(sub(delta, cross(omega, sub(xyz(q), axis.center))));
            Some(speed(from).max(speed(to)))
        }
        RotarySide::Head => {
            // The carriage is affine. Only the rotating gauge lever adds
            // curvature. A derivative with Lipschitz bound L differs from
            // its mean (the tip chord) by at most L/2 over a unit interval.
            let lever = sub([0., 0., -gauge], axis.center);
            let curvature = norm(cross(omega, cross(omega, lever)));
            let tip = |q| kin.forward_with_gauge(q, gauge).tip;
            Some(norm(sub(tip(to), tip(from))) + curvature * 0.5)
        }
    }
}

/// Exact-stop time for a turning block. The lowered duration is a floor,
/// and feed constrains peak tip speed even when joint acceleration alone
/// would already make the mean speed lower than the requested feed.
pub(super) fn exact_stop_seconds(
    kin: &dyn Kinematics,
    from: Joints,
    to: Joints,
    nominal: f64,
    gauge: f64,
    feed_mm_min: f64,
) -> Option<f64> {
    let travel = tip_speed_bound(kin, from, to, gauge)?;
    if !travel.is_finite() || !feed_mm_min.is_finite() || feed_mm_min <= 0. {
        return None;
    }
    let requested = nominal.max(60. * travel / feed_mm_min).recip();
    let mut rates = Rates::default();
    for &joint in kin.joints() {
        let i = joint.name.index();
        rates.constrain(joint, (to[i] - from[i]).abs(), 0.0);
    }
    let limited = rates.profile(f64::INFINITY).duration();
    // A block held to a joint's limit keeps a small margin, so rounding of
    // the programmed coordinates cannot push the decoded block over it.
    Some(
        rates
            .profile(requested)
            .duration()
            .max(limited * (1.0 + RATE_MARGIN)),
    )
}

/// Relative margin kept below a joint's velocity limit on a rate-limited block.
const RATE_MARGIN: f64 = 1e-3;

/// Number of equal blocks that keeps each block's [chord_bound] within a
/// tolerance. The bound falls with the square of the count.
pub(super) fn pieces(bound: f64, tolerance: f64) -> Option<usize> {
    let count = (bound / tolerance).sqrt().ceil().max(1.0);
    (count.is_finite() && count <= MAX_PIECES).then_some(count as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_kinematics::{IDENTITY, Joint, RotaryChain};
    use chipwise_tools::RotaryAxis;

    #[test]
    fn bounds_forward_tip_travel_on_skew_tables_and_heads_across_a_turn() {
        for side in [RotarySide::Table, RotarySide::Head] {
            let rotary = RotaryAxis {
                name: "B".into(),
                axis: [1., 2., -3.],
                parallel_to: None,
                moves: side,
                center: [-5., 7., 13.],
                sign: -1.,
                wrapped: false,
                min: -720.,
                max: 720.,
                continuous: false,
                winding_limit_deg: None,
                prefer_unwound: false,
                max_velocity: Some(100.),
                max_acceleration: Some(400.),
            };
            let linear = [JointName::X, JointName::Y, JointName::Z].map(Joint::new);
            let kin = RotaryChain::new(IDENTITY, linear, vec![rotary]).unwrap();
            let from = [-20., 6., 3., 0., 357., 0.];
            let to = [-18., 5., 4., 0., 362., 0.];
            for gauge in [0., 63.] {
                let bound = tip_speed_bound(&kin, from, to, gauge).unwrap();
                let mut prev = kin.forward_with_gauge(from, gauge).tip;
                let mut peak = 0_f64;
                for i in 1..=512 {
                    let joints =
                        std::array::from_fn(|j| from[j] + (to[j] - from[j]) * i as f64 / 512.);
                    let tip = kin.forward_with_gauge(joints, gauge).tip;
                    peak = peak.max(512. * norm(sub(tip, prev)));
                    prev = tip;
                }
                assert!(
                    peak <= bound + 1e-9 && bound < 1.1 * peak,
                    "{side:?} {gauge}: {peak} vs {bound}"
                );
            }
        }
    }
}
