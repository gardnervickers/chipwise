//! Directed alternatives to the ordinary order. Move the boundary
//! strokes or runs and keep the intervening route in relative order.

use std::collections::{BTreeMap, BTreeSet};

use super::{PieceOrder, Regions, Schedule, endpoint};
use crate::{
    link::{LinkOptions, OrderingMode, PieceLinkReport, seam},
    pipeline::{OpInput, PlanEnv, PlanError, ResolvedPass, Stage},
};
use chipwise_geom::Point3;
use chipwise_toolpath::{CompensationSide, MoveKind};

#[derive(Clone, Copy)]
struct Choice {
    position: usize,
    gap: f64,
}

pub(in crate::link) fn positioned(
    schedule: &Schedule<'_>,
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    options: &LinkOptions,
    regions: &mut Regions,
) -> Result<Option<Vec<PieceOrder>>, PlanError> {
    let ordinary = &schedule.steps;
    let passes = schedule.passes;
    let settings = &options.schedule;
    let (start, end) = (settings.preferred_start, settings.preferred_end);
    if ordinary.len() < 2
        || (start.is_none() && end.is_none())
        || settings.winding_balance.is_some()
        || options.runtime.entry_probe.is_some()
        || !matches!(
            settings.ordering,
            OrderingMode::ShortestLink
                | OrderingMode::ContinuousRows
                | OrderingMode::ByDepth
                | OrderingMode::ByRegion
        )
    {
        return Ok(None);
    }

    // The graph only orders unequal depths and successive pieces of one
    // pass. Crossing neither preserves its topological order. Stay within
    // the boundary's section and, for area routing, its connected region.
    let mut nearest = |incoming: bool, point: Option<Point3>| -> Result<Vec<Choice>, PlanError> {
        let pos = |i| if incoming { i } else { ordinary.len() - 1 - i };
        let first = ordinary[pos(0)].index;
        let boundary = passes[first].info;
        let mut seen = BTreeSet::new();
        let mut best = Vec::<Choice>::with_capacity(2);
        for i in 0..ordinary.len() {
            env.cancellation.check(&job.op, Stage::Linking)?;
            let position = pos(i);
            let step = ordinary[position];
            let pass = &passes[step.index];
            let info = pass.info;
            if info.section != boundary.section
                || info.depth != boundary.depth
                || (settings.ordering == OrderingMode::ByRegion
                    && regions.root(first) != regions.root(step.index))
            {
                break;
            }
            let fixed = info.prepared_entry
                || info.wear.is_some()
                || info.closed_cavity_depth_mm.is_some()
                || info.kind != MoveKind::Cut
                || pass.samples.iter().any(|s| {
                    s.kind != MoveKind::Cut
                        || s.tag.wear.is_some()
                        || s.tag.compensation != CompensationSide::Off
                });
            if fixed && i != 0 {
                break;
            }
            if !seen.insert(info.id) {
                continue;
            }
            let gap = point.map_or(0., |p| {
                let ordinary = endpoint(pass, incoming != step.reversed).distance(p);
                if step.movable_start() && !step.reversed {
                    seam::preferred_gap(pass, p, incoming).unwrap_or(ordinary)
                } else {
                    ordinary
                }
            });
            offer(&mut best, position, gap);
            if fixed || (best.len() == 2 && best[1].gap == 0.) {
                break;
            }
        }
        Ok(best)
    };
    let Some((a, b)) = distinct(&nearest(true, start)?, &nearest(false, end)?) else {
        return Ok(None);
    };
    if a.position == 0 && b.position == ordinary.len() - 1 {
        return Ok(None);
    }
    let mut result = Vec::with_capacity(ordinary.len());
    result.push(ordinary[a.position]);
    for (i, &step) in ordinary.iter().enumerate() {
        if i != a.position && i != b.position {
            result.push(step);
        }
    }
    result.push(ordinary[b.position]);
    // Every step carries the original direction and seam choice, copied
    // from the ordinary schedule. Verify the reordered obligations before
    // offering it to the linker.
    let mut offered = vec![(false, false); ordinary.len()];
    for step in ordinary {
        offered[step.index] = (step.reversed, step.movable_start());
    }
    let allows = |step: PieceOrder| offered[step.index] == (step.reversed, step.movable_start());
    let check = || env.cancellation.check(&job.op, Stage::Linking);
    if schedule
        .obligations
        .accepts(&result, allows, |_, _| true, check)?
    {
        Ok(Some(result))
    } else {
        Ok(None)
    }
}

// The other endpoint excludes at most one item. Keeping just the best
// two on either side suffices even when both picks want the same item.
fn offer(best: &mut Vec<Choice>, position: usize, gap: f64) {
    let rank = best.partition_point(|b| b.gap <= gap);
    if rank < 2 {
        best.truncate(1);
        best.insert(rank, Choice { position, gap });
    }
}

fn distinct(starts: &[Choice], ends: &[Choice]) -> Option<(Choice, Choice)> {
    starts
        .iter()
        .flat_map(|&a| ends.iter().map(move |&b| (a, b)))
        .filter(|(a, b)| a.position != b.position)
        .min_by(|(a, b), (x, y)| (a.gap + b.gap).total_cmp(&(x.gap + y.gap)))
}

/// For independent raster rows only. Start from a complete route and
/// move the closest directed strokes, keeping the order of all the others.
/// If that strands a neighbour, whole runs have approaches of their own.
/// Prefer preserving connections when both choices fit the picks equally.
pub(in crate::link) fn positioned_rows(
    passes: &[ResolvedPass],
    pieces: &[PieceLinkReport],
    options: &LinkOptions,
    check: impl Fn() -> Result<(), PlanError>,
) -> Result<Vec<(f64, Vec<PieceOrder>)>, PlanError> {
    let mut proposals = vec![];
    let runs: Vec<_> = pieces.chunk_by(|_, next| !next.starts_run()).collect();
    if runs.len() < pieces.len()
        && let Some(whole) = move_ends(passes, &runs, options, &check)?
    {
        proposals.push(whole);
    }
    let strokes: Vec<_> = pieces.chunks(1).collect();
    if let Some(single) = move_ends(passes, &strokes, options, check)?
        && !proposals.contains(&single)
    {
        proposals.push(single);
    }
    proposals.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(proposals)
}

fn move_ends(
    passes: &[ResolvedPass],
    runs: &[&[PieceLinkReport]],
    options: &LinkOptions,
    check: impl Fn() -> Result<(), PlanError>,
) -> Result<Option<(f64, Vec<PieceOrder>)>, PlanError> {
    if runs.len() < 2 {
        return Ok(None);
    }
    let nearest = |incoming: bool, point: Option<Point3>| -> Result<_, PlanError> {
        let mut seen = BTreeMap::new();
        let mut choices = Vec::with_capacity(2);
        for i in 0..runs.len() {
            let index = if incoming { i } else { runs.len() - 1 - i };
            let run = runs[index];
            // Moving the whole run must respect every split pass in it.
            let mut free = true;
            for piece in run {
                check()?;
                if *seen.entry(piece.pass_id).or_insert(index) != index {
                    free = false;
                }
            }
            if free {
                let piece = if incoming {
                    &run[0]
                } else {
                    &run[run.len() - 1]
                };
                let distance = point.map_or(0., |p| {
                    endpoint(&passes[piece.piece_index], incoming != piece.reversed).distance(p)
                });
                offer(&mut choices, index, distance);
            }
        }
        Ok(choices)
    };
    let Some((front, back)) = distinct(
        &nearest(true, options.schedule.preferred_start)?,
        &nearest(false, options.schedule.preferred_end)?,
    ) else {
        return Ok(None);
    };
    if front.position == 0 && back.position == runs.len() - 1 {
        return Ok(None);
    }
    let middle = (0..runs.len()).filter(|&i| i != front.position && i != back.position);
    let steps = std::iter::once(front.position)
        .chain(middle)
        .chain([back.position])
        .flat_map(|i| runs[i])
        .map(|piece| PieceOrder {
            index: piece.piece_index,
            reversed: piece.reversed,
            start: super::Start::Fixed,
        })
        .collect();
    Ok(Some((front.gap + back.gap, steps)))
}
