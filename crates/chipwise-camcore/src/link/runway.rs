//! Fed approaches and withdrawals over the planar portion of a resolved cut.
//! Construct candidates here. Clearance and stock checks run in the linker.

use crate::pipeline::{PlanError, ResolvedPass, resolved_curve};
use chipwise_contact::ToolPose;
use chipwise_geom::{Curve3, Unit3};
use chipwise_toolpath::{Move, MoveKind};

use super::{
    check::{ANGULAR_EPS, CURVE_EPS, Checks, Motion},
    entry::{exact_helix, split},
};

pub(super) const MAX_RAMP_MOVES: usize = 4096;

/// Only level lines and circles normal to the tool have an exact ramp
/// with the same projection and constant slope.
fn level(curve: Curve3, at: ToolPose) -> bool {
    let axis = at.axis.get();
    [curve.start(), curve.end()]
        .into_iter()
        .all(|p| (p - at.tip).dot(axis).abs() <= CURVE_EPS)
        && match curve {
            Curve3::Line { .. } => true,
            Curve3::Arc { normal, .. } => normal.get().cross(axis).length() <= ANGULAR_EPS,
            Curve3::Helix { .. } => false,
        }
}

/// The contiguous planar prefix of the actual resolved piece, in its
/// tool frame. Never carry a ramp through a clipped gap or an axis change.
pub(super) fn level_runway(
    pass: &ResolvedPass,
    target: ToolPose,
    needed: f64,
) -> (Vec<Curve3>, f64) {
    let axis = target.axis;
    let mut runway = Vec::new();
    let mut length = 0.0;
    for (index, pair) in pass.samples.windows(2).take(MAX_RAMP_MOVES).enumerate() {
        let curve = resolved_curve(pass, index, pair);
        if pair
            .iter()
            .any(|point| point.axis.angle_to(&axis) > ANGULAR_EPS)
            || !level(curve, target)
        {
            break;
        }
        length += curve.length();
        runway.push(curve);
        if length >= needed {
            break;
        }
    }
    (runway, length)
}

/// A straight finishing row can be approached along its whole length
/// from the other end. Do not draw a chord across a turn, an axis
/// change, a split or an out-and-back pass.
pub(super) fn open_row(pass: &ResolvedPass, target: ToolPose) -> Option<(Unit3, f64)> {
    if pass.split_after.is_some() || pass.samples.len() > MAX_RAMP_MOVES + 1 {
        return None;
    }
    let run = pass.samples.last()?.tip - target.tip;
    let direction = Unit3::new(run)?;
    let mut previous = 0.;
    for (i, pair) in pass.samples.windows(2).enumerate() {
        let curve = resolved_curve(pass, i, pair);
        let delta = curve.end() - target.tip;
        let along = delta.dot(direction.get());
        if !matches!(curve, Curve3::Line { .. })
            || !level(curve, target)
            || pair[1].axis.angle_to(&target.axis) > ANGULAR_EPS
            || along < previous
            || (delta - direction.get() * along).length() > CURVE_EPS
        {
            return None;
        }
        previous = along;
    }
    Some((direction, run.length()))
}

/// Offer local descents through the finishing layer. Stock standing next
/// to a row can extend to the top of the blank. It constrains the approach
/// column, but does not set the height to ramp through on the floor.
pub(super) fn skin_ramps(
    pass: &ResolvedPass,
    target: ToolPose,
    angle: f64,
    limits: super::FinishStockLimits,
    tolerance: f64,
    mut offer: impl FnMut(Vec<Motion>),
) {
    let slope = chipwise_trig::tan(angle);
    let (row, _) = level_runway(pass, target, (limits.max_depth_mm + tolerance) / slope);
    let across = pass.info.entry_runway.and_then(|line| {
        let curve = Curve3::line(target.tip, line.inside).ok()?;
        (pass.split_before.is_none()
            && line.join.distance(target.tip) <= CURVE_EPS
            && level(curve, target))
        .then_some(curve)
    });
    let mut rises = [
        limits.skin_mm,
        limits.skin_mm + tolerance,
        limits.max_depth_mm + tolerance,
    ];
    rises.sort_by(f64::total_cmp);
    // A single descent is best. On a short row a return, or a return
    // starting inside the row, can also reach an open approach column.
    // Never turn a finishing entry into a long sequence of reversals.
    for legs in 1..=3 {
        for (i, &rise) in rises.iter().enumerate() {
            if rise <= CURVE_EPS || (i > 0 && rise == rises[i - 1]) {
                continue;
            }
            let length = rise / (slope * legs as f64);
            for route in [row.as_slice(), across.as_slice()] {
                if let Some(runway) = runway_prefix(route, length)
                    && runway.len() * legs <= MAX_RAMP_MOVES
                    && let Some(moves) = ramp_on_runway(&runway, rise, legs, target.axis)
                {
                    offer(moves);
                }
            }
        }
        // The pattern found this column using the requested skin. A retry
        // for excess stock can permit a deeper cut than this runway spans.
        // Keep the original approach available at its own rise. The column,
        // actual material and every move still have to pass the link checks.
        if let Some(line) = across {
            let rise = line.length() * slope * legs as f64;
            if rise > CURVE_EPS
                && rise <= limits.max_depth_mm + tolerance + CURVE_EPS
                && rises.iter().all(|r| (r - rise).abs() > CURVE_EPS)
                && let Some(moves) = ramp_on_runway(&[line], rise, legs, target.axis)
            {
                offer(moves);
            }
        }
    }
}

/// Clip only the approach. Even when one curve is longer than the
/// descent needs, the entire original cut will still run at depth.
fn runway_prefix(route: &[Curve3], mut remaining: f64) -> Option<Vec<Curve3>> {
    let mut runway = Vec::new();
    for &curve in route {
        let length = curve.length();
        if remaining < length - CURVE_EPS {
            runway.push(split(curve, remaining)?.0);
            return Some(runway);
        }
        runway.push(curve);
        remaining -= length;
        if remaining <= CURVE_EPS {
            return Some(runway);
        }
    }
    None
}

/// Descend along alternating traversals, finishing at the start of the runway.
pub(super) fn ramp_on_runway(
    runway: &[Curve3],
    rise: f64,
    traversals: usize,
    axis: Unit3,
) -> Option<Vec<Motion>> {
    let length: f64 = runway.iter().map(Curve3::length).sum();
    if length <= CURVE_EPS {
        return None;
    }
    let direction = axis.get();
    let run = length * traversals as f64;
    let mut travelled = 0.0;
    let mut current_rise = rise;
    let mut moves = Vec::with_capacity(runway.len() * traversals);
    for traversal in (1..=traversals).rev() {
        for index in 0..runway.len() {
            let source = if traversal % 2 == 0 {
                runway[index]
            } else {
                runway[runway.len() - 1 - index].reversed()
            };
            travelled += source.length();
            let end_rise = if traversal == 1 && index == runway.len() - 1 {
                0.0
            } else {
                rise * (1.0 - travelled / run).max(0.0)
            };
            let from = source.start() + direction * current_rise;
            let to = source.end() + direction * end_rise;
            let curve = match source {
                Curve3::Line { .. } => Curve3::line(from, to).ok()?,
                Curve3::Arc { center, normal, .. } => {
                    exact_helix(from, to, center + direction * current_rise, normal, 1)?
                }
                Curve3::Helix { .. } => return None,
            };
            moves.push(Motion {
                axis,
                curve,
                kind: MoveKind::Ramp,
            });
            current_rise = end_rise;
        }
    }
    Some(moves)
}

/// An exit follows only the cut already made. Start rising immediately,
/// even when the first clear withdrawal column is several moves back.
/// Keep the same projection for arcs as well as lines.
pub(super) fn rising_exits(
    moves: &[Move],
    from: ToolPose,
    radius: f64,
    lift: f64,
    angle: f64,
) -> impl Iterator<Item = Vec<Motion>> {
    let mut tail = Vec::new();
    let mut length = 0.;
    for cut in moves.iter().rev().take(MAX_RAMP_MOVES) {
        let curve = cut.curve.reversed();
        if cut.kind != MoveKind::Cut || !level(curve, from) {
            break;
        }
        length += curve.length();
        tail.push(curve);
    }
    // Try nearby columns first, then back up to the start of this run.
    let mut run = radius.min(length);
    let slope = chipwise_trig::tan(angle);
    let mut remaining = 8;
    std::iter::from_fn(move || {
        while remaining > 0 && run > CURVE_EPS {
            remaining -= 1;
            let distance = if remaining == 0 { length } else { run };
            run = if distance == length {
                0.
            } else {
                (2. * run).min(length)
            };
            let rise = lift.min(distance * slope);
            if let Some(route) = runway_prefix(&tail, distance)
                && let Some(last) = route.last()
                && let Some(down) = ramp_on_runway(&route, rise, 1, from.axis)
            {
                let lifted = ToolPose {
                    tip: last.end() + from.axis.get() * rise,
                    ..from
                };
                let up: Vec<_> = down
                    .into_iter()
                    .rev()
                    .map(|motion| Motion {
                        curve: motion.curve.reversed(),
                        kind: MoveKind::Lead,
                        ..motion
                    })
                    .collect();
                if super::attachment::connects(from, lifted, up.iter().copied()) {
                    return Some(up);
                }
            }
        }
        None
    })
}

/// Verify the entire proposed ramp. A connection can have free access
/// and still be unsuitable for the requested finishing engagement.
pub(super) fn check_limits(
    checks: &Checks<'_, '_, '_>,
    moves: &[Motion],
    pass: u32,
) -> Result<(), PlanError> {
    if let Some(finish) = checks.finish_stock {
        for motion in moves {
            finish.check_link(motion.curve, motion.axis, pass)?;
        }
    }
    Ok(())
}

pub(super) fn within_limits(
    checks: &Checks<'_, '_, '_>,
    moves: &[Motion],
    pass: u32,
) -> Result<bool, PlanError> {
    match check_limits(checks, moves, pass) {
        Ok(()) => Ok(true),
        Err(error) if error.kind.is_finish_stock_refusal() => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::Point3;
    use chipwise_toolpath::Feed;

    #[test]
    fn rising_exit_stops_before_a_disconnected_earlier_run() {
        let tip = Point3::new(2.0, 5.0, 8.0);
        let axis = Unit3::Y;
        let from = ToolPose { tip, axis };
        let prior = tip - Point3::X;
        let cut = |a, b| Move {
            curve: Curve3::line(a, b).unwrap(),
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(100.0),
            tag: Default::default(),
        };
        let earlier = cut(prior - 2.0 * Point3::X, prior - 0.1 * Point3::X);
        let latest = cut(prior, tip);
        let angle = 0.1;
        let exits = rising_exits(&[earlier, latest], from, 0.75, 0.5, angle).collect::<Vec<_>>();
        assert_eq!(exits.len(), 1);
        let [motion] = exits[0].as_slice() else {
            panic!("a shorter exit should use only the latest cut");
        };
        assert_eq!(motion.start(), from);
        assert!(
            motion
                .end()
                .tip
                .distance(tip - 0.75 * Point3::X + (0.75 * chipwise_trig::tan(angle)) * Point3::Y)
                <= CURVE_EPS
        );

        let joined = cut(prior - 2.0 * Point3::X, prior);
        let exits =
            rising_exits(&[joined, cut(prior, tip)], from, 0.75, 0.5, angle).collect::<Vec<_>>();
        assert!(exits.last().unwrap().len() > 1);
    }
}
