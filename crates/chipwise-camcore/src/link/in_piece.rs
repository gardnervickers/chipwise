//! Air transfers between stations cut earlier in a fixed-axis roughing piece.

use std::{cell::LazyCell, collections::HashSet};

use chipwise_contact::ToolPose;
use chipwise_cutter::CutterShape;
use chipwise_geom::{Curve3, Vec3};
use chipwise_kinematics::straight::LinearWords;
use chipwise_toolpath::{Clearance, CompensationSide, Feed, Move, MoveKind, Span};

use crate::pipeline::{MoveFeeds, PlanError, ResolvedPass, resolved_curve};

use super::{
    ClearanceChoice,
    check::{CURVE_EPS, Checks, Motion, at, raised},
    clearance::exit,
    motion_move,
    timing::{Leg, TimingLog, Travel},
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
    let machine = checks.env.admissible.machine();
    // The span holds the rotaries. Solve for their frame once, if needed.
    let travel = LazyCell::new(|| Travel::held(machine, axis));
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
                        transfer(checks, pass, start..end, *travel, from, to, upper)?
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
    let words = machine.and_then(|machine| {
        LinearWords::of_mounting(machine.model, machine.setup, checks.env.tolerance)
    });
    Ok(Some(Span::ConstantAxis {
        axis,
        moves: compact_straight_moves(moves, words, axis.get()),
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

/// Coalesce each straight run every post writes along one linear word
/// ([LinearWords::runs]), after clearance checks. The posted line still
/// passes through each omitted station, so a later link can reuse the
/// cutter sweep through it. Where the mounting alone does not settle the
/// words, every move is kept for lowering, which knows where the rotaries
/// hold and runs the same stations as one command there.
fn compact_straight_moves(
    moves: Vec<Move>,
    words: Option<LinearWords<'_>>,
    axis: Vec3,
) -> Vec<Move> {
    let Some(words) = words else {
        return moves;
    };
    let mut starts = words.runs(axis, &moves).into_iter().peekable();
    let mut compact: Vec<Move> = Vec::with_capacity(moves.len());
    for (index, next) in moves.into_iter().enumerate() {
        if starts.next_if_eq(&index).is_none()
            && let (Some(run), Curve3::Line { to, .. }) = (compact.last_mut(), next.curve)
            && let Curve3::Line { from, .. } = run.curve
        {
            run.curve = Curve3::Line { from, to };
            continue;
        }
        compact.push(next);
    }
    compact
}

/// A leg of a route and the kind of move that sets its feed.
type Stroke = ([f64; 3], [f64; 3], Feed, MoveKind);

/// Whether the transfer `route[split..]` beats retracing `route[..split]`
/// by more than a tenth. A timing log replays the comparison with each
/// leg at the feed its kind takes from the new rates, as planning afresh
/// would. A leg at another feed fixes the original rates.
fn lift_is_quicker(
    travel: Travel<'_>,
    exact: bool,
    route: Vec<Stroke>,
    split: usize,
    feeds: MoveFeeds,
    log: Option<&TimingLog>,
) -> bool {
    let quicker = move |travel: Travel<'_>, legs: &[Leg], link| {
        let time = |legs: &[Leg]| travel.seconds(exact, legs, link);
        time(&legs[..split]) > 1.10 * time(&legs[split..])
    };
    let legs: Vec<Leg> = route.iter().map(|&(a, b, feed, _)| (a, b, feed)).collect();
    let lift = quicker(travel, &legs, feeds.link);
    let Some(log) = log else {
        return lift;
    };
    if route
        .iter()
        .all(|&(_, _, feed, kind)| feed == feeds.for_kind(kind))
    {
        let retained = travel.retain(log);
        log.record(size_of_val(route.as_slice()), move |now| {
            let legs: Vec<Leg> = route
                .iter()
                .map(|&(a, b, _, kind)| (a, b, now.for_kind(kind)))
                .collect();
            quicker(retained.travel(), &legs, now.link) == lift
        });
    } else {
        log.fixed();
    }
    lift
}

fn transfer(
    checks: &Checks<'_, '_, '_>,
    pass: &ResolvedPass,
    retrace: std::ops::Range<usize>,
    travel: Travel<'_>,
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
        route.push((from.to_array(), to.to_array(), feed, MoveKind::Link));
    }
    let split = route.len();
    route.extend(transfer.iter().flatten().map(|motion| {
        (
            motion.curve.start().to_array(),
            motion.curve.end().to_array(),
            checks.job.feeds.for_kind(motion.kind),
            motion.kind,
        )
    }));
    let lift = lift_is_quicker(
        travel,
        checks.options.transfers.exact_link_corners,
        route,
        split,
        checks.job.feeds,
        checks.options.runtime.timing_log.as_ref(),
    );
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
    use chipwise_geom::{
        Unit3,
        glam::{DMat4, DQuat},
        tolerance::{ToleranceBudget, ToleranceStage},
    };
    use chipwise_kinematics::{IDENTITY, Setup, Transform, precision::PostPrecision, profiles};

    use super::*;
    use crate::axis::MachineAdmissible;

    const FINISHING: ToleranceBudget = ToleranceBudget::finishing();

    /// Compact through the words of a fixed-axis machine mounted at
    /// `work_from_part`, or with no machine at all.
    fn compact_mounted(
        moves: Vec<Move>,
        work_from_part: Option<Transform>,
        axis: Vec3,
        tolerance: ToleranceBudget,
    ) -> Vec<Move> {
        let machine = profiles::named("xyz").unwrap();
        let words = work_from_part.and_then(|work_from_part| {
            let setup = Setup {
                work_from_part,
                ..Setup::default()
            };
            LinearWords::of_mounting(&machine, &setup, tolerance)
        });
        compact_straight_moves(moves, words, axis)
    }

    #[test]
    fn transfer_time_respects_the_controller_and_exact_link_override() {
        let profile = chipwise_kinematics::profiles::named("xyz").unwrap();
        let setup = chipwise_kinematics::Setup::default();
        let machine = Some(MachineAdmissible {
            model: &profile,
            setup: &setup,
        });
        let travel = Travel::held(machine, Unit3::Z);
        let feed = Feed::PerMinute(3000.0);
        let run = [
            ([0.0; 3], [0.0, 0.0, 5.0], feed),
            ([0.0, 0.0, 5.0], [20.0, 0.0, 5.0], feed),
            ([20.0, 0.0, 5.0], [20.0, 0.0, 0.0], feed),
        ];
        let exact = travel.seconds(true, &run, 6000.);
        let blended = travel.seconds(false, &run, 6000.);
        assert!(0.0 < blended && blended < exact, "{blended} {exact}");
        let mut run = run;
        run[1].2 = Feed::Rapid;
        assert_eq!(
            travel.seconds(false, &run, 6000.),
            travel.seconds(true, &run, 6000.)
        );
        let bare = Travel::held(None, Unit3::Z);
        assert!((bare.seconds(false, &run, 6000.) - 0.4).abs() < 1e-9);
    }

    /// A lift decision replayed at new rates answers as planning afresh at
    /// those rates would, whatever the machine. Changing the link feed or
    /// programming a rapid rate moves the answer in both directions, so
    /// the comparison is not vacuous.
    #[test]
    fn a_replayed_lift_decision_matches_a_fresh_one() {
        use MoveKind::{Link, Rapid};
        let profile = chipwise_kinematics::profiles::named("xyzbc-head-head").unwrap();
        let setup = chipwise_kinematics::Setup::default();
        let machine = MachineAdmissible {
            model: &profile,
            setup: &setup,
        };
        // A retrace over three sides of a 12 mm square, against a lift of
        // 4 mm, a 12 mm crossing and a drop.
        let strokes = |feeds: MoveFeeds| {
            let stroke = |a: [f64; 3], b: [f64; 3], kind| (a, b, feeds.for_kind(kind), kind);
            vec![
                stroke([0.0; 3], [0.0, 12.0, 0.0], Link),
                stroke([0.0, 12.0, 0.0], [12.0, 12.0, 0.0], Link),
                stroke([12.0, 12.0, 0.0], [12.0, 0.0, 0.0], Link),
                stroke([0.0; 3], [0.0, 0.0, 4.0], Link),
                stroke([0.0, 0.0, 4.0], [12.0, 0.0, 4.0], Rapid),
                stroke([12.0, 0.0, 4.0], [12.0, 0.0, 0.0], Link),
            ]
        };
        let original = MoveFeeds {
            cut: 2000.0,
            lead: 2000.0,
            plunge: 300.0,
            ramp: 500.0,
            retract: 1500.0,
            link: 2000.0,
            rapid: None,
        };
        let changes = [100.0, 400.0, 2000.0, 8000.0, 20000.0]
            .into_iter()
            .flat_map(|link| {
                [None, Some(50.0), Some(400.0), Some(link), Some(20000.0)].map(|rapid| MoveFeeds {
                    link,
                    rapid,
                    ..original
                })
            });
        for machine in [None, Some(machine)] {
            let travel = Travel::held(machine, Unit3::Z);
            for start in [
                original,
                MoveFeeds {
                    rapid: Some(2000.0),
                    ..original
                },
            ] {
                let log = TimingLog::new(start);
                let lift = lift_is_quicker(travel, false, strokes(start), 3, start, Some(&log));
                let mut answers = HashSet::new();
                for now in changes.clone() {
                    let fresh = lift_is_quicker(travel, false, strokes(now), 3, now, None);
                    answers.insert(fresh);
                    assert_eq!(log.holds(now), fresh == lift, "{now:?} from {start:?}");
                }
                assert_eq!(answers.len(), 2);
            }
        }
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
        let compact = compact_mounted(
            vec![
                motion(a, b, MoveKind::Cut),
                motion(b, c, MoveKind::Cut),
                link.clone(),
                cut.clone(),
            ],
            Some(IDENTITY),
            Vec3::Z,
            FINISHING,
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
        assert_eq!(
            compact_mounted(moves.clone(), Some(IDENTITY), Vec3::Z, FINISHING),
            moves
        );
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
            compact_mounted(moves.clone(), Some(IDENTITY), Vec3::Z, FINISHING),
            [link(a, c), link(c, b)]
        );
        assert_eq!(
            compact_mounted(moves.clone(), None, Vec3::Z, FINISHING),
            moves
        );
    }

    /// With a rotary the mounting does not say what a post writes: a pivot
    /// post states the linear axes behind the rotary, and lowering decides
    /// where the rotaries hold. Every station is kept for lowering to join.
    #[test]
    fn a_machine_with_rotaries_keeps_every_station_for_lowering() {
        let link = |from, to| Move {
            curve: Curve3::Line { from, to },
            kind: MoveKind::Link,
            feed: Feed::PerMinute(5000.0),
            tag: Default::default(),
        };
        let moves = vec![link(Vec3::ZERO, Vec3::X), link(Vec3::X, 2.0 * Vec3::X)];
        let setup = Setup::default();
        for (name, known) in [
            ("xyz", true),
            ("xyza-table", false),
            ("xyza-table-tcp", false),
            ("xyzac-table-table", false),
            ("xyzbc-head-table", false),
            ("xyzbc-head-head", false),
        ] {
            let machine = profiles::named(name).unwrap();
            let words = LinearWords::of_mounting(&machine, &setup, FINISHING);
            assert_eq!(words.is_some(), known, "{name}");
            let kept = compact_straight_moves(moves.clone(), words, Vec3::Z).len();
            assert_eq!(kept, if known { 1 } else { 2 }, "{name}");
        }
    }

    fn line(kind: MoveKind, from: Vec3, to: Vec3) -> Move {
        Move {
            curve: Curve3::Line { from, to },
            kind,
            feed: Feed::PerMinute(5000.0),
            tag: Default::default(),
        }
    }

    /// The part placed past a right angle about an oblique axis and away
    /// from the work origin, so no part axis lies along a work axis. Gives
    /// the row-major transform and the part point posted at a work point.
    fn turned() -> (Transform, impl Fn([f64; 3]) -> Vec3) {
        let rotation = DQuat::from_axis_angle(Vec3::new(-0.4, 0.7, 0.3).normalize(), 2.0);
        let work = DMat4::from_rotation_translation(rotation, Vec3::new(12.3, -4.56, 7.0));
        let part = work.inverse();
        (work.transpose().to_cols_array(), move |point| {
            part.transform_point3(Vec3::from_array(point))
        })
    }

    /// Compact a run written in work coordinates through the part frame.
    fn compact_in(
        frame: (Transform, impl Fn([f64; 3]) -> Vec3),
        run: &[(MoveKind, [f64; 3], [f64; 3])],
    ) -> (Vec<Move>, Vec<Move>) {
        let (transform, part) = frame;
        let moves: Vec<_> = run
            .iter()
            .map(|&(kind, from, to)| line(kind, part(from), part(to)))
            .collect();
        let axis = part([0.0, 0.0, 1.0]) - part([0.0; 3]);
        let compact = compact_mounted(moves.clone(), Some(transform), axis, FINISHING);
        (compact, moves)
    }

    fn identity() -> (Transform, impl Fn([f64; 3]) -> Vec3) {
        (IDENTITY, Vec3::from_array)
    }

    /// Work-axis rows and a fed rise compact alike after an oblique turn
    /// whenever their posted words agree. The original rise at Y=-1.5 can
    /// straddle an integer rounding tie after a round trip through the mount.
    /// Check its words by decimal formatting, independent of the grid proof.
    #[test]
    fn coalescing_follows_the_posted_work_axes_in_any_mount() {
        use MoveKind::{Cut, Link};
        let run = [
            (Cut, [-2.4, 0.44, 0.14], [0.0, 0.44, 0.14]),
            (Cut, [0.0, 0.44, 0.14], [2.4, 0.44, 0.14]),
            (Cut, [2.4, 0.44, 0.14], [2.4, -0.5, 0.14]),
            (Cut, [2.4, -0.5, 0.14], [2.4, -1.5, 0.14]),
            (Link, [2.4, -1.5, 0.14], [2.4, -1.5, 1.0]),
            (Link, [2.4, -1.5, 1.0], [2.4, -1.5, 2.0]),
        ];
        let expected = |moves: &[Move], tie: bool| {
            let join = |a: &Move, b: &Move| line(a.kind, a.curve.start(), b.curve.end());
            let mut wanted = vec![join(&moves[0], &moves[1]), join(&moves[2], &moves[3])];
            if tie {
                wanted.extend_from_slice(&moves[4..]);
            } else {
                wanted.push(join(&moves[4], &moves[5]));
            }
            wanted
        };
        let frame = chipwise_kinematics::WorkFrame::new(turned().0).unwrap();
        for (sign, shift) in [(1., 0.), (1., 0.123), (-1., -0.123)] {
            let row = run.map(|(kind, mut a, mut b)| {
                a[1] = sign * a[1] + shift;
                b[1] = sign * b[1] + shift;
                (kind, a, b)
            });
            let (upright, moves) = compact_in(identity(), &row);
            let tie = row[4].1[1].fract().abs() == 0.5;
            assert_eq!(upright, expected(&moves, tie));
            let (compact, moves) = compact_in(turned(), &row);
            assert!(moves.iter().all(|m| {
                let delta = m.curve.end() - m.curve.start();
                (0..3).filter(|&i| delta[i] != 0.0).count() == 3
            }));
            let rise = [
                moves[4].curve.start(),
                moves[4].curve.end(),
                moves[5].curve.end(),
            ]
            .map(|p| frame.work_point(p.to_array())[1]);
            let same_y = (0..=9).all(|digits| {
                let [a, b, c] = rise.map(|y| format!("{y:.digits$}"));
                a == b && b == c
            });
            assert!(tie || same_y);
            if tie {
                // Even one ulp either side gives different integer words.
                let y = row[4].1[1];
                assert_ne!(
                    format!("{:.0}", y.next_down()),
                    format!("{:.0}", y.next_up())
                );
            }
            assert_eq!(compact, expected(&moves, tie));
        }
    }

    /// Stations off the posted line, a cut down the tool axis and a cut
    /// that the next one retraces stay in every mount.
    #[test]
    fn coalescing_keeps_stations_the_posted_line_would_miss() {
        use MoveKind::{Cut, Link};
        let oblique = [
            (Cut, [0.0, 0.0, 0.0], [1.0, 0.123456, 0.0]),
            (Cut, [1.0, 0.123456, 0.0], [2.0, 0.246912, 0.0]),
        ];
        let axial = [
            (Cut, [1.0, 2.0, 0.5], [1.0, 2.0, 0.25]),
            (Cut, [1.0, 2.0, 0.25], [1.0, 2.0, 0.0]),
        ];
        let reversed = [
            (Cut, [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]),
            (Cut, [1.0, 1.0, 0.0], [2.0, 1.0, 0.0]),
            (Cut, [2.0, 1.0, 0.0], [1.5, 1.0, 0.0]),
        ];
        for run in [&oblique[..], &axial, &reversed] {
            for (compact, moves) in [compact_in(identity(), run), compact_in(turned(), run)] {
                assert_eq!(compact, moves);
            }
        }
        // A fed link may run along the tool axis.
        let lift = axial.map(|(_, from, to)| (Link, from, to));
        for (compact, _) in [compact_in(identity(), &lift), compact_in(turned(), &lift)] {
            assert_eq!(compact.len(), 1);
        }
    }

    /// The post rounding share admits four to nine decimals when
    /// finishing and three to nine when roughing, as the post decides.
    #[test]
    fn the_post_rounding_share_bounds_the_coarsest_precision() {
        for (budget, minimum) in [(FINISHING, 4), (ToleranceBudget::roughing(), 3)] {
            let precision = PostPrecision::new(budget.share(ToleranceStage::Post));
            for digits in 0..=10 {
                assert_eq!(
                    precision.allows_linear(digits),
                    (minimum..=9).contains(&digits)
                );
            }
        }
    }

    /// A station whose cross coordinate rounds to another word than the
    /// row's ends at a precision the post may use stays. One that rounds
    /// alike even after accounting for frame roundoff goes.
    #[test]
    fn coalescing_respects_every_post_rounding_of_the_cross_coordinates() {
        let compact = |y: [f64; 3], tolerance| {
            let row = [
                line(
                    MoveKind::Cut,
                    Vec3::new(0.0, y[0], 0.0),
                    Vec3::new(1.0, y[1], 0.0),
                ),
                line(
                    MoveKind::Cut,
                    Vec3::new(1.0, y[1], 0.0),
                    Vec3::new(2.0, y[2], 0.0),
                ),
            ];
            compact_mounted(row.to_vec(), Some(IDENTITY), Vec3::Z, tolerance).len()
        };
        let roughing = ToleranceBudget::roughing();
        let across = |boundary: f64| [boundary - 1e-12, boundary + 1e-12, boundary - 1e-12];
        // The fourth decimal's boundary splits words in both budgets.
        assert_eq!(compact(across(0.00005), FINISHING), 2);
        assert_eq!(compact(across(0.00005), roughing), 2);
        // A finishing row can still be reposted on the roughing grid.
        assert_eq!(compact(across(0.0005), FINISHING), 2);
        assert_eq!(compact(across(0.0005), roughing), 2);
        // The ninth decimal's in every post.
        assert_eq!(
            compact([0.44 + 4.9e-10, 0.44 + 5.1e-10, 0.44 + 4.9e-10], FINISHING),
            2
        );
        assert_eq!(compact([0.44 - 1e-12, 0.44 + 1e-12, 0.44], FINISHING), 1);
        assert_eq!(compact([0.00005; 3], FINISHING), 2);
        assert_eq!(compact([-1e-17, 1e-17, 0.0], FINISHING), 1);
    }
}
