//! Air transfers between stations cut earlier in a fixed-axis roughing piece.

use std::collections::HashSet;

use chipwise_contact::ToolPose;
use chipwise_cutter::CutterShape;
use chipwise_geom::{Curve3, Vec3};
use chipwise_kinematics::lower::timing::Rates;
use chipwise_toolpath::{CompensationSide, Feed, Move, MoveKind, Span};

use crate::{
    axis::MachineAdmissible,
    pipeline::{PlanError, ResolvedPass, resolved_curve},
};

use super::{
    check::{CURVE_EPS, Checks, Motion, at, raised},
    motion_move,
};

pub(super) fn air_transfers(
    checks: &Checks<'_, '_, '_>,
    pass: &ResolvedPass,
) -> Result<Option<Span>, PlanError> {
    let axis = pass.samples[0].axis;
    if !checks.options.rapid_air_links
        || pass.info.wear.is_some()
        || !matches!(
            checks.env.assembly.cutter().shape(),
            CutterShape::Flat { .. }
        )
        || pass.samples.iter().any(|sample| {
            sample.axis != axis
                || sample.tag.compensation != CompensationSide::Off
                || sample.tag.wear.is_some()
        })
    {
        return Ok(None);
    }
    let original = |i: usize| {
        let sample = &pass.samples[i];
        Move {
            curve: resolved_curve(pass, i - 1, &pass.samples[i - 1..=i]),
            kind: sample.kind,
            feed: sample.feed,
            tag: sample.tag.clone(),
        }
    };
    let mut moves = Vec::with_capacity(pass.samples.len() - 1);
    let mut stations = HashSet::new();
    let machine = checks
        .env
        .admissible
        .machine()
        .filter(|machine| machine.model.rotaries().is_empty());
    let key = |pose: ToolPose| pose.tip.to_array().map(|value| (value + 0.0).to_bits());
    let mut start = 1;
    while start < pass.samples.len() {
        let sample = &pass.samples[start];
        if sample.kind == MoveKind::Link {
            let end = start
                + pass.samples[start..]
                    .iter()
                    .take_while(|sample| {
                        sample.kind == MoveKind::Link && matches!(sample.feed, Feed::PerMinute(_))
                    })
                    .count();
            // Short stays reuse the existing cut lanes. For longer detours,
            // compare the three-block transfer with the actual retrace.
            if end - start >= 4 {
                let from = at(&pass.samples[start - 1]);
                let to = at(&pass.samples[end - 1]);
                if stations.contains(&key(from))
                    && stations.contains(&key(to))
                    && let Some(transfer) = transfer(checks, pass, start, end, machine, from, to)?
                {
                    moves.extend(
                        transfer
                            .into_iter()
                            .flatten()
                            .map(|motion| motion_move(motion, checks.job, sample.tag.clone())),
                    );
                    start = end;
                    continue;
                }
            }
            if end > start {
                moves.extend((start..end).map(original));
                start = end;
                continue;
            }
        } else if matches!(sample.kind, MoveKind::Cut | MoveKind::Ramp) {
            stations.insert(key(at(&pass.samples[start - 1])));
            stations.insert(key(at(sample)));
        }
        moves.push(original(start));
        start += 1;
    }
    let aligned = machine.map_or([false; 3], |machine| {
        let transform = machine.setup.work_from_part;
        std::array::from_fn(|axis| {
            [transform[axis], transform[axis + 4], transform[axis + 8]]
                .into_iter()
                .filter(|&coefficient| coefficient != 0.0)
                .count()
                == 1
        })
    });
    Ok(Some(Span::ConstantAxis {
        axis,
        moves: compact_straight_moves(moves, aligned),
    }))
}

/// Coalesce axis-aligned feed moves after clearance checks. Coordinates
/// transverse to the line stay identical after posting, so a later link can
/// still reuse the cutter sweep through an omitted station.
fn compact_straight_moves(moves: Vec<Move>, aligned: [bool; 3]) -> Vec<Move> {
    let mut compact: Vec<Move> = Vec::with_capacity(moves.len());
    let mut moves = moves.into_iter().peekable();
    let straight = |motion: &Move| match motion.curve {
        Curve3::Line { from, to }
            if motion.kind == MoveKind::Cut && from.z == to.z
                || motion.kind == MoveKind::Link && motion.feed != Feed::Rapid =>
        {
            Some((from, to))
        }
        _ => None,
    };
    // At a non-obtuse join, increasing either adjacent chord length cannot
    // decrease the three-point radius. Keep the original cuts at other joins.
    let can_extend = |neighbor: &Move, direction: Vec3| {
        neighbor.kind != MoveKind::Cut
            || straight(neighbor).is_some_and(|(a, b)| (b - a).dot(direction) >= 0.0)
    };
    while let Some(next) = moves.next() {
        if let (Some(previous), Some((middle, to))) = (compact.last(), straight(&next))
            && let Some((from, last)) = straight(previous)
            && last == middle
            && previous.kind == next.kind
            && previous.feed == next.feed
            && previous.tag == next.tag
        {
            let first = middle - from;
            let second = to - middle;
            let axis = first.abs().max_position();
            let basis = Vec3::AXES[axis];
            if aligned[axis]
                && first == basis * first[axis]
                && second == basis * second[axis]
                && first[axis] * second[axis] > 0.0
                && (next.kind == MoveKind::Link
                    || compact
                        .iter()
                        .rev()
                        .nth(1)
                        .is_none_or(|m| can_extend(m, first))
                        && moves.peek().is_none_or(|m| can_extend(m, second)))
            {
                compact.last_mut().unwrap().curve = Curve3::Line { from, to };
                continue;
            }
        }
        compact.push(next);
    }
    compact
}

fn transfer(
    checks: &Checks<'_, '_, '_>,
    pass: &ResolvedPass,
    start: usize,
    end: usize,
    machine: Option<MachineAdmissible<'_>>,
    from: ToolPose,
    to: ToolPose,
) -> Result<Option<[Option<Motion>; 3]>, PlanError> {
    let axial = (to.tip - from.tip).dot(from.axis.get());
    if axial.abs() > CURVE_EPS {
        return Ok(None);
    }
    let stock_top = checks.stock_top(from).max(checks.stock_top(to));
    let margin = checks.rapid_margin();
    let flute = checks.env.assembly.cutter().flute_length();
    if stock_top + margin >= flute || flute > checks.env.assembly.stickout() {
        return Ok(None);
    }
    let height = if from.tip == to.tip {
        checks.options.min_lift_height
    } else {
        (stock_top + margin + 4.0 * CURVE_EPS).max(checks.options.min_lift_height)
    };
    let a = raised(from, height);
    let b = raised(to, height - axial);
    let across = Motion::line(a.tip, b.tip, from.axis, MoveKind::Rapid);
    let Some(up) = Motion::line(from.tip, a.tip, from.axis, MoveKind::Link) else {
        return Ok(None);
    };
    let Some(down) = Motion::line(b.tip, to.tip, to.axis, MoveKind::Link) else {
        return Ok(None);
    };
    let transfer = [Some(up), across, Some(down)];
    let continuity = crate::pipeline::validation_options(checks.env).continuity;
    if transfer
        .iter()
        .flatten()
        .any(|motion| motion.curve.length() <= continuity)
    {
        return Ok(None);
    }
    let retrace = (start..end).try_fold(0.0, |total, i| {
        let Feed::PerMinute(feed) = pass.samples[i].feed else {
            return None;
        };
        let Curve3::Line { from, to } = resolved_curve(pass, i - 1, &pass.samples[i - 1..=i])
        else {
            return None;
        };
        Some(total + seconds(machine, to - from, feed))
    });
    let rapid = checks
        .job
        .feeds
        .rapid
        .or_else(|| machine.and_then(|machine| machine.model.machine().max_rapid_mm_min))
        .unwrap_or(checks.job.feeds.link);
    let lift = transfer
        .iter()
        .flatten()
        .map(|motion| {
            let feed = if motion.kind == MoveKind::Rapid {
                rapid
            } else {
                checks.job.feeds.link
            };
            seconds(machine, motion.curve.end() - motion.curve.start(), feed)
        })
        .sum::<f64>();
    if retrace.is_none_or(|time| time <= 1.10 * lift) {
        return Ok(None);
    }
    // Each axial move stays in the flat cutter's earlier swept column
    // wherever it intersects incoming stock. The flute covers that whole
    // column, and the non-cutting assembly bands must stay above stock.
    // Keep these boundary-touching legs fed. Check all three segments
    // against the fixed scene and the rapid against the full current stock.
    if checks.above_stock_with_shank(up)
        && checks.above_stock_with_shank(down)
        && checks.line_clear(up)?
        && checks.line_clear(down)?
    {
        if let Some(across) = across
            && !checks.air_rapid(across)?
        {
            return Ok(None);
        }
        return Ok(Some(transfer));
    }
    Ok(None)
}

fn seconds(machine: Option<MachineAdmissible<'_>>, delta: Vec3, feed: f64) -> f64 {
    let length = delta.length();
    if length == 0.0 {
        return 0.0;
    }
    let requested = feed / (60.0 * length);
    let Some(machine) = machine else {
        return requested.recip();
    };
    let [xx, xy, xz, _, yx, yy, yz, _, zx, zy, zz, _, ..] = machine.setup.work_from_part;
    let work = Vec3::new(
        delta.dot(Vec3::new(xx, xy, xz)),
        delta.dot(Vec3::new(yx, yy, yz)),
        delta.dot(Vec3::new(zx, zy, zz)),
    );
    let mut rates = Rates::default();
    for &joint in machine.model.linear() {
        rates.constrain(joint, work[joint.name.index()].abs(), 0.0);
    }
    rates.profile(requested).duration()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalescing_cuts_preserves_a_link_back_to_an_intermediate_station() {
        let motion = |from, to, kind| Move {
            curve: Curve3::Line { from, to },
            kind,
            feed: Feed::PerMinute(5000.0),
            tag: Default::default(),
        };
        let [a, b, c, d] = [Vec3::ZERO, Vec3::X, 2.0 * Vec3::X, Vec3::Y];
        let link = motion(c, b, MoveKind::Link);
        let cut = motion(b, d, MoveKind::Cut);
        let compact = compact_straight_moves(
            vec![
                motion(a, b, MoveKind::Cut),
                motion(b, c, MoveKind::Cut),
                link.clone(),
                cut.clone(),
            ],
            [true; 3],
        );
        assert_eq!(compact, [motion(a, c, MoveKind::Cut), link, cut]);
    }

    #[test]
    fn coalescing_cuts_keeps_an_oblique_intermediate_station() {
        let cut = |from, to| Move {
            curve: Curve3::Line { from, to },
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(5000.0),
            tag: Default::default(),
        };
        let direction = Vec3::new(1.0, 0.123456, 0.0);
        let moves = vec![cut(Vec3::ZERO, direction), cut(direction, 2.0 * direction)];
        assert_eq!(compact_straight_moves(moves.clone(), [true; 3]), moves);
    }

    #[test]
    fn coalescing_fed_links_keeps_a_retracing_turn() {
        let link = |from, to| Move {
            curve: Curve3::Line { from, to },
            kind: MoveKind::Link,
            feed: Feed::PerMinute(5000.0),
            tag: Default::default(),
        };
        let [a, b, c] = [Vec3::ZERO, Vec3::X, 2.0 * Vec3::X];
        let moves = vec![link(a, b), link(b, c), link(c, b)];
        assert_eq!(
            compact_straight_moves(moves.clone(), [true; 3]),
            [link(a, c), link(c, b)]
        );
        assert_eq!(compact_straight_moves(moves.clone(), [false; 3]), moves);
    }
}
