//! How far the tool axis a program commands is from the planned one.
//!
//! The post's readback and the replay both judge a decoded program with
//! [axis_departure_deg] against [AXIS_DEPARTURE_TOLERANCE_DEG], so the
//! setup sheet and the replay cannot disagree about it.

use crate::{Joints, Kinematics, Point, cross, dot, norm};

/// Largest angle, in degrees, between the commanded and the planned tool
/// axis that is still the planned axis.
///
/// It is 200 times the worst rounding of a posted rotary word (four
/// decimals, so at most 0.00005°), so rounding never reaches it. At the
/// default 50 mm axis lever it moves the tool by 0.009 mm, under the
/// finishing tolerance, so a departure it lets through is still judged by
/// the stock and part sweeps. Anything a program gets wrong about the axis
/// itself, a missing or wrong rotary word, is degrees.
pub const AXIS_DEPARTURE_TOLERANCE_DEG: f64 = 0.01;

/// Planned axes sampled along a move whose rotaries turn.
const SAMPLES: usize = 16;

/// The angle, in degrees, between the tool axis `kin` gives for the
/// commanded joints `actual` and the nearest tool axis of a planned move
/// from `from` to `to`, whose rotaries turn linearly.
///
/// Rotary angles are compared only through the axes they give, so an
/// equivalent rotary solution departs by nothing. A move whose rotaries turn
/// is sampled; the result is less the half largest step between samples,
/// so it never overstates the departure. Zero on a machine with no rotary
/// axis, without evaluating anything.
pub fn axis_departure_deg(kin: &dyn Kinematics, from: Joints, to: Joints, actual: Joints) -> f64 {
    if kin.rotary().is_empty() {
        return 0.0;
    }
    let axis = |joints: Joints| kin.forward(joints).axis;
    let commanded = axis(actual);
    if from[3..] == to[3..] {
        return angle_deg(commanded, axis(from));
    }
    let at = |fraction: f64| {
        let mut joints = from;
        for i in 3..6 {
            joints[i] = from[i] + (to[i] - from[i]) * fraction;
        }
        axis(joints)
    };
    let mut previous = at(0.0);
    let mut nearest = angle_deg(commanded, previous);
    let mut step: f64 = 0.0;
    for k in 1..=SAMPLES {
        let next = at(k as f64 / SAMPLES as f64);
        nearest = nearest.min(angle_deg(commanded, next));
        step = step.max(angle_deg(previous, next));
        previous = next;
    }
    (nearest - step / 2.0).max(0.0)
}

fn angle_deg(a: Point, b: Point) -> f64 {
    chipwise_trig::atan2(norm(cross(a, b)), dot(a, b)).to_degrees()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Setup, profiles};

    fn kin(profile: &str) -> Box<dyn Kinematics> {
        profiles::named(profile)
            .unwrap()
            .kinematics(&Setup::default())
            .unwrap()
    }

    #[test]
    fn axis_departure_compares_axes_not_angles() {
        let ac = kin("xyzac-table-table");
        let tilted = [1.0, 2.0, 3.0, -30.0, 0.0, 0.0];
        let vertical = [7.0, 8.0, 9.0, 0.0, 0.0, 0.0];
        let departure = axis_departure_deg(ac.as_ref(), tilted, tilted, vertical);
        assert!((departure - 30.0).abs() < 1e-9, "{departure}");
        // C turns the part about the vertical tool: the same axis.
        let turned = [0.0, 0.0, 0.0, 0.0, 0.0, 137.0];
        assert_eq!(
            axis_departure_deg(ac.as_ref(), vertical, vertical, turned),
            0.0
        );
        // A commanded axis met part way through a turning move departs by nothing.
        let from = [0.0; 6];
        let to = [0.0, 0.0, 0.0, -40.0, 0.0, 0.0];
        let middle = [0.0, 0.0, 0.0, -17.3, 0.0, 0.0];
        assert_eq!(axis_departure_deg(ac.as_ref(), from, to, middle), 0.0);
        let beyond = [0.0, 0.0, 0.0, -50.0, 0.0, 0.0];
        assert!(axis_departure_deg(ac.as_ref(), from, to, beyond) > 8.0);
    }

    #[test]
    fn a_machine_without_rotaries_never_departs() {
        let xyz = kin("xyz");
        let a = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let b = [5.0, 0.0, 0.0, 30.0, 0.0, 0.0];
        assert_eq!(axis_departure_deg(xyz.as_ref(), a, a, b), 0.0);
    }
}
