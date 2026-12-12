//! Air transfers between stations cut earlier in a fixed-axis roughing piece.

use std::collections::HashSet;

use chipwise_contact::ToolPose;
use chipwise_cutter::CutterShape;
use chipwise_geom::{Curve3, Vec3};
use chipwise_toolpath::{Clearance, CompensationSide, Feed, Move, MoveKind, Span};

use crate::{
    axis::MachineAdmissible,
    pipeline::{PlanError, ResolvedPass, resolved_curve},
};

use super::{
    ClearanceChoice,
    check::{CURVE_EPS, Checks, Motion, at, raised},
    clearance::exit,
    motion_move,
    timing::seconds,
};

pub(super) fn air_transfers(
    checks: &Checks<'_, '_, '_>,
    pass: &ResolvedPass,
    upper: Clearance,
) -> Result<Option<Span>, PlanError> {
    let axis = pass.samples[0].axis;
    let cavity_depth = pass
        .info
        .closed_cavity_depth_mm
        .filter(|_| checks.options.transfers.chip_clearance);
    if (!checks.options.transfers.rapid_air_links && cavity_depth.is_none())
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
    let interval = cavity_depth.map(|depth| {
        let flute = checks.env.assembly.cutter().flute_length();
        (20.0 / (1.0 + depth / flute)).clamp(5.0, 20.0)
    });
    if interval.is_some()
        && let Some(log) = &checks.options.runtime.timing_log
    {
        // A feed change can move the chip-clearing station.
        log.fixed();
    }
    let mut cut_seconds = 0.0;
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
        if checks.options.transfers.rapid_air_links && sample.kind == MoveKind::Link {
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
                    && let Some(transfer) =
                        transfer(checks, pass, start..end, machine, from, to, upper)?
                {
                    moves.extend(transfer.into_iter().flatten().map(|motion| {
                        let mut tag = sample.tag.clone();
                        tag.rapid_clearance_certified = motion.kind == MoveKind::Rapid;
                        motion_move(motion, checks.job, tag)
                    }));
                    start = end;
                    continue;
                }
            }
            if end > start {
                moves.extend((start..end).map(original));
                start = end;
                continue;
            }
        } else if checks.options.transfers.rapid_air_links
            && matches!(sample.kind, MoveKind::Cut | MoveKind::Ramp)
        {
            stations.insert(key(at(&pass.samples[start - 1])));
            stations.insert(key(at(sample)));
        }
        let motion = original(start);
        if let Some(interval) = interval
            && let (MoveKind::Cut, Feed::PerMinute(feed), Curve3::Line { from, to }) =
                (motion.kind, motion.feed, motion.curve)
            && feed > 0.0
            && (to - from).dot(axis.get()).abs() <= CURVE_EPS
        {
            cut_seconds += 60.0 * from.distance(to) / feed;
            let allow_clear = start + 1 < pass.samples.len() && cut_seconds >= interval;
            let transfer = if allow_clear {
                chip_clearance(checks, upper, at(sample), &motion)?
            } else {
                None
            };
            moves.push(motion);
            if let Some(transfer) = transfer {
                moves.extend(transfer);
                cut_seconds = 0.0;
            }
        } else {
            moves.push(motion);
        }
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

fn chip_clearance(
    checks: &Checks<'_, '_, '_>,
    upper: Clearance,
    station: ToolPose,
    arriving: &Move,
) -> Result<Option<[Move; 2]>, PlanError> {
    let Some(clear) = exit(upper, station) else {
        return Ok(None);
    };
    let Some(up) = Motion::line(station.tip, clear.tip, station.axis, MoveKind::Retract) else {
        return Ok(None);
    };
    let stock_top = checks.stock_top(station);
    if matches!(
        checks.options.clearance.surface,
        ClearanceChoice::Explicit(_)
    ) {
        // The automatic surface already encloses the part and incoming stock.
        // An explicit surface might be below either one.
        let height = (clear.tip - station.tip).dot(station.axis.get());
        let part_top = checks
            .env
            .part
            .vertices()
            .iter()
            .fold(stock_top, |top, point| {
                top.max((*point - station.tip).dot(station.axis.get()))
            });
        let required = part_top
            + checks.options.clearance.safe_distance
            + checks.options.clearance.retract_distance
            + checks.options.stock.margin
            + checks.job.clearance_margin
            + checks.env.tolerance.total();
        if height < required {
            return Ok(None);
        }
    }
    // The just-completed horizontal cut certifies its flat cutter column.
    // Check that the stock above the flute end is outside that footprint,
    // and check the full stroke for the holder, shank, part and fixtures.
    if !checks.withdrawal_above_flutes_is_clear(station, stock_top, 0.0)
        || !checks.stock_clear(up, true, 0.0)?
        || !checks.line_clear(up)?
    {
        return Ok(None);
    }
    let down = Motion {
        curve: Curve3::Line {
            from: clear.tip,
            to: station.tip,
        },
        kind: MoveKind::Link,
        ..up
    };
    let mut tag = arriving.tag.clone();
    tag.chip_clearance = true;
    let mut back = motion_move(down, checks.job, tag.clone());
    back.feed = Feed::PerMinute(checks.job.feeds.plunge);
    Ok(Some([motion_move(up, checks.job, tag), back]))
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

type Leg = ([f64; 3], [f64; 3], Feed);

/// Time a run from rest to rest in the same controller mode as the
/// post. Without a jerk profile retain the axis-limited block estimate.
pub(super) fn polyline_seconds(
    machine: Option<MachineAdmissible<'_>>,
    exact: bool,
    legs: &[Leg],
    rapid: f64,
) -> f64 {
    if let Some(machine) = machine {
        let deviation = if exact {
            0.0
        } else {
            machine
                .model
                .machine()
                .controller_blend_mm()
                .unwrap_or(f64::INFINITY)
        };
        // Lowering ends the blend run at each feed/rapid transition.
        let runs = legs.chunk_by(|a, b| (a.2 == Feed::Rapid) == (b.2 == Feed::Rapid));
        let time = runs
            .map(|run| {
                chipwise_kinematics::jerk_time::polyline_seconds(machine.model, run, deviation)
                    .ok()
                    .flatten()
            })
            .sum::<Option<f64>>();
        if let Some(time) = time {
            return time;
        }
    }
    legs.iter()
        .map(|&(from, to, feed)| {
            let rate = match feed {
                Feed::PerMinute(rate) => rate,
                Feed::Rapid => rapid,
                Feed::PerRevolution(_) => return f64::INFINITY,
            };
            seconds(machine, Vec3::from_array(to) - Vec3::from_array(from), rate)
        })
        .sum()
}

fn transfer(
    checks: &Checks<'_, '_, '_>,
    pass: &ResolvedPass,
    retrace: std::ops::Range<usize>,
    machine: Option<MachineAdmissible<'_>>,
    from: ToolPose,
    to: ToolPose,
    upper: Clearance,
) -> Result<Option<[Option<Motion>; 3]>, PlanError> {
    let axial = (to.tip - from.tip).dot(from.axis.get());
    if axial.abs() > CURVE_EPS {
        return Ok(None);
    }
    let lateral = from.tip != to.tip;
    if lateral && from.tip.distance(to.tip) <= checks.options.transfers.direct_link_max_length {
        // Keep the already checked retrace for a short displacement.
        return Ok(None);
    }
    let stock_top = checks.stock_top(from).max(checks.stock_top(to));
    let margin = checks.rapid_margin();
    let flute = checks.env.assembly.cutter().flute_length();
    if stock_top + margin >= flute || flute > checks.env.assembly.stickout() {
        return Ok(None);
    }
    let height = if !lateral {
        checks.options.transfers.min_lift_height
    } else {
        (stock_top + margin + 4.0 * CURVE_EPS).max(checks.options.transfers.min_lift_height)
    };
    let mut a = raised(from, height);
    if lateral
        && checks
            .options
            .clearance
            .minimum_transfer_plane_point
            .is_some()
    {
        let Some(clear) = exit(upper, a) else {
            return Ok(None);
        };
        a = clear;
    }
    let b = raised(to, (a.tip - to.tip).dot(from.axis.get()));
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
    let mut route = Vec::with_capacity(retrace.len() + 3);
    for i in retrace {
        let feed @ Feed::PerMinute(_) = pass.samples[i].feed else {
            return Ok(None);
        };
        let Curve3::Line { from, to } = resolved_curve(pass, i - 1, &pass.samples[i - 1..=i])
        else {
            return Ok(None);
        };
        route.push((from.to_array(), to.to_array(), feed));
    }
    let split = route.len();
    route.extend(transfer.iter().flatten().map(|motion| {
        (
            motion.curve.start().to_array(),
            motion.curve.end().to_array(),
            checks.job.feeds.for_kind(motion.kind),
        )
    }));
    let exact = checks.options.transfers.exact_link_corners;
    let quicker = move |machine: Option<MachineAdmissible<'_>>, route: &[Leg], rapid| {
        let time = |legs: &[Leg]| polyline_seconds(machine, exact, legs, rapid);
        time(&route[..split]) > 1.10 * time(&route[split..])
    };
    let lift = quicker(machine, &route, super::timing::rapid_rate(checks));
    if let Some(log) = &checks.options.runtime.timing_log {
        if route
            .iter()
            .all(|leg| leg.2 == Feed::Rapid || leg.2 == Feed::PerMinute(checks.job.feeds.link))
        {
            // Both alternatives must be timed on exactly the same machine
            // and with the same rapid fallback as the original comparison.
            let rapid = checks
                .env
                .admissible
                .machine()
                .and_then(|m| m.model.machine().max_rapid_mm_min);
            let owned = machine.map(|m| log.machine(m));
            log.record(route.capacity() * size_of::<Leg>(), move |feeds| {
                let machine = owned
                    .as_deref()
                    .map(|(model, setup)| MachineAdmissible { model, setup });
                let rapid = feeds.rapid.or(rapid).unwrap_or(feeds.link);
                let route = route
                    .iter()
                    .map(|&(from, to, feed)| {
                        let rate = if feed == Feed::Rapid {
                            feed
                        } else {
                            Feed::PerMinute(feeds.link)
                        };
                        (from, to, rate)
                    })
                    .collect::<Vec<_>>();
                quicker(machine, &route, rapid) == lift
            });
        } else {
            log.fixed();
        }
    }
    if !lift {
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
            && !checks.lateral_air_rapid(across)?
        {
            return Ok(None);
        }
        return Ok(Some(transfer));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_time_respects_the_controller_and_exact_link_override() {
        let profile = chipwise_kinematics::profiles::named("xyz").unwrap();
        let setup = chipwise_kinematics::Setup::default();
        let machine = Some(MachineAdmissible {
            model: &profile,
            setup: &setup,
        });
        let feed = Feed::PerMinute(3000.0);
        let run = [
            ([0.0; 3], [0.0, 0.0, 5.0], feed),
            ([0.0, 0.0, 5.0], [20.0, 0.0, 5.0], feed),
            ([20.0, 0.0, 5.0], [20.0, 0.0, 0.0], feed),
        ];
        let exact = polyline_seconds(machine, true, &run, 6000.);
        let blended = polyline_seconds(machine, false, &run, 6000.);
        assert!(0.0 < blended && blended < exact, "{blended} {exact}");
        let mut run = run;
        run[1].2 = Feed::Rapid;
        assert_eq!(
            polyline_seconds(machine, false, &run, 6000.),
            polyline_seconds(machine, true, &run, 6000.)
        );
        assert!((polyline_seconds(None, false, &run, 6000.) - 0.4).abs() < 1e-9);
    }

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
