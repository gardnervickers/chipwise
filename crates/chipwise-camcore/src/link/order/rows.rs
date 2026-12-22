//! A directed path cover of a clipped raster. The two sides of a hole
//! can be separate sweeps even though each scan line visits both sides.
//! Only the order is proposed here. The normal linker still has to find
//! and check every turn, entry and exit on the incoming stock.

use std::collections::VecDeque;

use super::{Piece, PieceOrder, ReadyEndpoints, Regions, Schedule, link_length};
use crate::{
    link::{
        LinkOptions, OrderingMode, StockLinking,
        check::at,
        links::{endpoint_tangent, turn},
    },
    pipeline::{OpInput, PlanEnv, PlanError, ResolvedPass, Stage, validation_options},
};
use chipwise_geom::Point3;
use chipwise_toolpath::{CompensationSide, MoveKind};

pub(in crate::link) struct Cover {
    pub steps: Vec<PieceOrder>,
    next: Vec<Option<usize>>,
}

impl Cover {
    /// A travel direction is free only for bidirectional rows. Starting an
    /// entire run from its far end keeps the same neighbouring endpoints
    /// and alternation. Never flip a single row out of a zigzag. Reuse
    /// clearance only for the identical line segments at a constant axis.
    pub(in crate::link) fn retry_from_tail(
        &self,
        passes: &[ResolvedPass],
        reached: &[bool],
    ) -> Option<Vec<PieceOrder>> {
        let mut retry = self.steps.clone();
        let mut changed = false;
        let mut start = 0;
        for (end, item) in self.steps.iter().enumerate() {
            if self.next[item.index].is_some() {
                continue;
            }
            let run = &mut retry[start..=end];
            start = end + 1;
            if run.iter().all(|s| reached[s.index])
                || run.iter().any(|s| !is_linear(&passes[s.index]))
            {
                continue;
            }
            run.reverse();
            for step in run {
                step.reversed = true;
            }
            changed = true;
        }
        changed.then_some(retry)
    }
}

pub(in crate::link) fn is_linear(pass: &ResolvedPass) -> bool {
    pass.curves
        .iter()
        .all(|curve| matches!(curve, chipwise_geom::Curve3::Line { .. }))
}

/// Directed rows may be swept in either transverse direction. This does
/// not reverse any of the authored cuts. A prepared pass or work with
/// material dependencies must use the ordinary precedence graph.
pub(in crate::link) fn candidates(
    schedule: &Schedule<'_>,
    options: &LinkOptions,
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
) -> Result<Vec<Cover>, PlanError> {
    let passes = schedule.passes;
    let reach = options.turn_reach();
    if options.schedule.ordering != OrderingMode::ContinuousRows
        || reach <= 0.
        || passes.len() < 2
        || options.stock.linking != StockLinking::Incoming
        || options.stock.finish.is_some()
        || options.runtime.entry_probe.is_some()
        || options.schedule.allow_reseam
        || options.schedule.winding_balance.is_some()
    {
        return Ok(vec![]);
    }

    let axis = passes[0].samples[0].axis;
    let mut pieces = Vec::with_capacity(passes.len());
    for pass in passes {
        env.cancellation.check(&job.op, Stage::Linking)?;
        let info = pass.info;
        if info.depth != passes[0].info.depth
            || info.section != passes[0].info.section
            || info.kind != MoveKind::Cut
            || info.prepared_entry
            || info.closed_cavity_depth_mm.is_some()
            || info.finish_axial_limit_mm.is_some()
            || info.wear.is_some()
            || info.finish_link.is_some()
            || info.loop_seam.is_some()
            || info.entry_runway.is_some()
            || pass.samples.iter().any(|sample| {
                sample.axis != axis
                    || sample.kind != MoveKind::Cut
                    || sample.tag.wear.is_some()
                    || sample.tag.compensation != CompensationSide::Off
            })
        {
            return Ok(vec![]);
        }
        pieces.push(Piece {
            pass: info.id,
            depth: info.depth,
            ends: [pass.samples[0].tip, pass.samples.last().unwrap().tip],
            reversible: false,
        });
    }

    let aligned_turn = |i: usize, j: usize| {
        let a = &passes[i];
        let b = &passes[j];
        let from = at(a.samples.last().unwrap());
        let to = at(&b.samples[0]);
        if from.tip.distance(to.tip) <= options.cutting_step_reach() {
            return true;
        }
        if !turn::permitted(job, a.split_after, b.split_before) {
            return false;
        }
        let (Some(start), Some(end)) = (
            endpoint_tangent(a, None, false),
            endpoint_tangent(b, None, true),
        ) else {
            return false;
        };
        turn::connect(
            from,
            start,
            to,
            end,
            options,
            validation_options(env).continuity,
        )
        .is_some()
    };
    let mut starts = ReadyEndpoints::new(&pieces, &(0..pieces.len()).collect::<Vec<_>>());
    for i in 0..pieces.len() {
        starts.mark(i, true);
    }
    let check = || env.cancellation.check(&job.op, Stage::Linking);
    let mut proposals = Vec::new();
    for ascending in [true, false] {
        let mut edges = vec![Vec::new(); pieces.len()];
        // A raster usually has at most one neighbour per side. Give
        // dense or degenerate input a linear space budget, then fall back
        // to nearest routing rather than materializing an all-pairs graph.
        let mut remaining = pieces.len().saturating_mul(64);
        for (i, piece) in pieces.iter().enumerate() {
            check()?;
            let end = piece.ends[1];
            let mut nearby = Vec::new();
            let full = starts.visit_near(starts.root, end, reach, &mut |j| {
                if remaining == 0 {
                    return false;
                }
                remaining -= 1;
                if i != j
                    && (i < j) == ascending
                    && passes[i].info.direction != passes[j].info.direction
                    && pieces[i].pass != pieces[j].pass
                    && aligned_turn(i, j)
                {
                    nearby.push(j);
                }
                true
            });
            if !full {
                return Ok(vec![]);
            }
            nearby.sort_unstable_by(|&a, &b| {
                end.distance(pieces[a].ends[0])
                    .total_cmp(&end.distance(pieces[b].ends[0]))
                    .then(a.cmp(&b))
            });
            edges[i] = nearby;
        }
        if edges.iter().all(Vec::is_empty) {
            continue;
        }
        let next = matching(&edges, check)?;
        let (runs, steps) = visit_runs(&pieces, &next, check)?;
        if schedule.accepts_rows(
            &steps,
            |item| !item.reversed && !item.movable_start(),
            check,
        )? {
            proposals.push((runs, link_length(&pieces, &steps), Cover { steps, next }));
        }
    }
    proposals.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    proposals.dedup_by(|a, b| a.2.steps == b.2.steps);
    Ok(proposals.into_iter().map(|(_, _, cover)| cover).collect())
}

/// Both monotone covers can leave inaccessible starts, on opposite
/// sides of different surfaces. Find components of the *union* of their
/// matched turns. Every run lies entirely in one component, so taking
/// all the matches of one cover there preserves the one-predecessor,
/// one-successor and acyclicity properties. There is no feature classifier
/// and no enumeration of the combinations of component directions.
pub(in crate::link) fn combine(
    passes: &[ResolvedPass],
    covers: &[Cover],
    reached: &[Option<Vec<bool>>; 2],
    check: impl Fn() -> Result<(), PlanError>,
) -> Result<Option<Vec<PieceOrder>>, PlanError> {
    let ([a, b], [Some(left), Some(right)]) = (covers, reached) else {
        return Ok(None);
    };
    let n = passes.len();
    let mut components = Regions::new(n);
    for cover in [a, b] {
        for (i, &j) in cover.next.iter().enumerate() {
            check()?;
            if let Some(j) = j {
                components.join(i, j);
            }
        }
    }
    let mut difference = vec![0isize; n];
    for (i, (l, r)) in left.iter().zip(right).enumerate() {
        difference[components.root(i)] += *l as isize - *r as isize;
    }
    if !difference.iter().any(|&d| d > 0) || !difference.iter().any(|&d| d < 0) {
        return Ok(None);
    }
    let next: Vec<_> = (0..n)
        .map(|i| {
            if difference[components.root(i)] < 0 {
                b.next[i]
            } else {
                a.next[i]
            }
        })
        .collect();
    let pieces: Vec<_> = passes
        .iter()
        .map(|p| Piece {
            pass: p.info.id,
            depth: p.info.depth,
            ends: [p.samples[0].tip, p.samples.last().unwrap().tip],
            reversible: false,
        })
        .collect();
    let (_, steps) = visit_runs(&pieces, &next, check)?;
    Ok(Some(steps))
}

impl ReadyEndpoints {
    fn visit_near(
        &self,
        id: Option<usize>,
        p: Point3,
        reach: f64,
        f: &mut impl FnMut(usize) -> bool,
    ) -> bool {
        let Some(id) = id else {
            return true;
        };
        let node = &self.nodes[id];
        if (node.bounds.min - p)
            .max(p - node.bounds.max)
            .max(Point3::ZERO)
            .length()
            > reach
        {
            return true;
        }
        let ((_, piece), _) = node.endpoint.key;
        if node.endpoint.point.distance(p) <= reach && !f(piece) {
            return false;
        }
        node.children
            .into_iter()
            .all(|child| self.visit_near(child, p, reach, f))
    }
}

/// Match stroke ends to starts. Edges are monotone in pattern order, so
/// the matching cannot contain a cycle. Every augmentation eliminates
/// one independent approach. Searching alternating paths lets a stroke
/// yield its nearest neighbour when another stroke has no alternative.
fn matching(
    edges: &[Vec<usize>],
    check: impl Fn() -> Result<(), PlanError>,
) -> Result<Vec<Option<usize>>, PlanError> {
    let n = edges.len();
    let mut next = vec![None; n];
    let mut prior = vec![None; n];
    let mut parent = vec![0; n];
    let mut seen = vec![n; n];
    let mut queue = VecDeque::new();
    for root in 0..n {
        queue.clear();
        queue.push_back(root);
        'search: while let Some(i) = queue.pop_front() {
            check()?;
            for &j in &edges[i] {
                if seen[j] == root {
                    continue;
                }
                seen[j] = root;
                parent[j] = i;
                if let Some(owner) = prior[j] {
                    queue.push_back(owner);
                    continue;
                }
                let mut end = j;
                loop {
                    let start = parent[end];
                    prior[end] = Some(start);
                    let Some(displaced) = next[start].replace(end) else {
                        break;
                    };
                    end = displaced;
                }
                break 'search;
            }
        }
    }
    Ok(next)
}

/// Contract each sweep before looking for the nearest start. No unrelated
/// cut can be inserted in the middle just because its start is closer.
fn visit_runs(
    pieces: &[Piece],
    next: &[Option<usize>],
    check: impl Fn() -> Result<(), PlanError>,
) -> Result<(usize, Vec<PieceOrder>), PlanError> {
    let mut head = vec![true; pieces.len()];
    for &j in next.iter().flatten() {
        head[j] = false;
    }
    let heads: Vec<_> = (0..head.len()).filter(|&i| head[i]).collect();
    let runs: Vec<_> = heads.iter().map(|&i| pieces[i]).collect();
    let mut ready = ReadyEndpoints::new(&runs, &heads);
    for i in 0..runs.len() {
        ready.mark(i, true);
    }
    let mut result = Vec::with_capacity(pieces.len());
    let mut run = 0;
    loop {
        ready.mark(run, false);
        let mut i = heads[run];
        loop {
            check()?;
            result.push(PieceOrder {
                index: i,
                reversed: false,
                start: super::Start::Fixed,
            });
            let Some(j) = next[i] else { break };
            i = j;
        }
        let Some(((_, j), _)) = ready.nearest(pieces[i].ends[1]) else {
            break;
        };
        run = j;
    }
    Ok((heads.len(), result))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Enumerate all partitions into directed paths by deciding, for every
    // stroke, whether to start another path or append it to an existing tail.
    fn fewest_paths(edges: &[Vec<usize>], i: usize, tails: &mut Vec<usize>) -> usize {
        if i == edges.len() {
            return tails.len();
        }
        tails.push(i);
        let mut best = fewest_paths(edges, i + 1, tails);
        tails.pop();
        for j in 0..tails.len() {
            let prior = tails[j];
            if edges[prior].contains(&i) {
                tails[j] = i;
                best = best.min(fewest_paths(edges, i + 1, tails));
                tails[j] = prior;
            }
        }
        best
    }

    #[test]
    fn each_monotone_cover_matches_exhaustive_partitioning() {
        const N: usize = 5;
        for enabled in 0..(1 << (N * (N - 1) / 2)) {
            let mut edges = vec![vec![]; N];
            let mut bit = 1;
            for (i, row) in edges.iter_mut().enumerate() {
                for j in (i + 1)..N {
                    if enabled & bit != 0 {
                        row.push(j);
                    }
                    bit <<= 1;
                }
            }
            let next = matching(&edges, || Ok(())).unwrap();
            let mut seen = [false; N];
            for (i, &j) in next.iter().enumerate() {
                if let Some(j) = j {
                    assert!(edges[i].contains(&j) && !seen[j]);
                    seen[j] = true;
                }
            }
            assert_eq!(
                next.iter().filter(|n| n.is_none()).count(),
                fewest_paths(&edges, 0, &mut vec![]),
                "{edges:?}"
            );
        }
    }

    #[test]
    fn a_closer_start_is_reassigned_to_the_only_stroke_that_needs_it() {
        let graph = vec![vec![2, 3], vec![2], vec![], vec![]];
        assert_eq!(
            matching(&graph, || Ok(())).unwrap(),
            [Some(3), Some(2), None, None]
        );
    }
}
