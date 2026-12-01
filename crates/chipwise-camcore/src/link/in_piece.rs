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
    Ok(Some(Span::ConstantAxis { axis, moves }))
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
