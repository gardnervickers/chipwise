//! Schedule independent one-way pass families as directed jobs.

use std::{collections::BTreeSet, ops::RangeInclusive};

use crate::{
    clearance::ClearedColumns,
    eval::posted_block_seconds,
    section::{MoveKind, PassFamily, PassTag, PathPoint, Point},
};

use super::{EXACT_REGIONS, exact_order, geometric_job_order, greedy_two_opt};
use crate::plan::{
    EPS,
    geometry::{distance, dot, proper_crossing, segment_distance, sub, unit},
};

/// A regular return joins consecutive long, similarly directed passes whose
/// start and end banks advance together. Neither pass may be reversed.
pub(in crate::plan) fn return_lanes(path: &[PathPoint], radius: f64) -> Vec<bool> {
    let mut lanes = vec![false; path.len()];
    let mut previous = None;
    let mut first = 1;
    while first < path.len() {
        if !path[first].kind.is_cut_pass() {
            first += 1;
            continue;
        }
        let mut last = first;
        while path.get(last + 1).is_some_and(|p| p.kind.is_cut_pass()) {
            last += 1;
        }
        let start = path[first - 1].xy();
        let end = path[last].xy();
        let directed = distance(start, end) >= 3.0 * radius;
        if let Some((prior_start, prior_end, prior_last)) = previous
            && directed
            && distance(prior_start, start) <= 2.0 * radius
            && distance(prior_end, end) <= 2.0 * radius
            && dot(unit(sub(prior_end, prior_start)), unit(sub(end, start))) > 0.9
            && !path[prior_last + 1..first]
                .iter()
                .any(|p| p.kind == MoveKind::Ramp)
        {
            lanes[first - 1] = true;
        }
        previous = directed.then_some((start, end, last));
        first = last + 1;
    }
    lanes
}

#[derive(Default, serde::Serialize)]
pub(in crate::plan) struct FamilyOrder {
    pub(in crate::plan) reordered_batches: usize,
    pub(in crate::plan) scheduled_passes: usize,
}

struct Pass<'a> {
    chords: RangeInclusive<usize>,
    path: &'a [PathPoint],
    start: PathPoint,
    end: PathPoint,
    bounds: [Point; 2],
    radius: f64,
    phase: Phase,
    family_job: bool,
}

const MAX_REGION_PASSES: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    Front,
    Cleanup,
    Wall,
}

impl<'a> Pass<'a> {
    fn new(path: &'a [PathPoint], tag: &PassTag, radius: f64) -> Option<Self> {
        let moves = path.get(tag.first_chord..=tag.last_chord)?;
        let phase = match tag.family {
            _ if moves.iter().any(|p| p.kind == MoveKind::WallContour) => Phase::Wall,
            PassFamily::OffsetRing | PassFamily::OneWayOffset | PassFamily::WallOffset => {
                Phase::Front
            }
            PassFamily::CornerPeel | PassFamily::LeftoverArc => Phase::Cleanup,
            _ => return None,
        };
        let range = tag.first_chord.checked_sub(1)?..=tag.last_chord;
        let pass_path = path.get(range)?;
        let first = *pass_path.first()?;
        let last = *pass_path.last()?;
        if !moves
            .iter()
            .all(|p| p.kind.is_cut_pass() && (p.z_chart_depth - first.z_chart_depth).abs() < EPS)
        {
            return None;
        }
        let mut lo = first.xy();
        let mut hi = lo;
        for p in pass_path {
            for axis in 0..2 {
                lo[axis] = lo[axis].min(p.xy()[axis]);
                hi[axis] = hi[axis].max(p.xy()[axis]);
            }
        }
        Some(Self {
            chords: tag.first_chord..=tag.last_chord,
            path: pass_path,
            start: first,
            end: last,
            bounds: [
                lo.map(|v| v - radius - 0.0001),
                hi.map(|v| v + radius + 0.0001),
            ],
            radius: radius + 0.0001,
            phase,
            family_job: (phase != Phase::Cleanup || tag.family == PassFamily::CornerPeel)
                && distance(first.xy(), last.xy()) >= 0.25 * radius,
        })
    }

    fn continues(&self, previous: &Self, radius: f64) -> bool {
        self.phase == previous.phase
            && distance(previous.start.xy(), self.start.xy()) <= 2.0 * radius
            && distance(previous.end.xy(), self.end.xy()) <= 2.0 * radius
            && dot(
                unit(sub(previous.end.xy(), previous.start.xy())),
                unit(sub(self.end.xy(), self.start.xy())),
            ) > 0.8
    }

    fn shares_stock(&self, other: &Self) -> bool {
        // Axis-aligned bounds only prune pairs. The stock dependency comes
        // from the intersection of the actual swept cutter capsules.
        let overlaps = |[lo, hi]: [Point; 2], [a, b]: [Point; 2], margin: f64| {
            (0..2).all(|i| a[i] <= hi[i] + margin && lo[i] <= b[i] + margin)
        };
        if !overlaps(self.bounds, other.bounds, 0.0) {
            return false;
        }
        let bounds = |a: Point, b: Point| {
            [
                std::array::from_fn(|i| a[i].min(b[i])),
                std::array::from_fn(|i| a[i].max(b[i])),
            ]
        };
        let reach = self.radius + other.radius;
        self.path.windows(2).any(|pair| {
            let (a, b) = (pair[0].xy(), pair[1].xy());
            let chord = bounds(a, b);
            overlaps(chord, other.bounds, self.radius)
                && other.path.windows(2).any(|other| {
                    let (c, d) = (other[0].xy(), other[1].xy());
                    overlaps(chord, bounds(c, d), reach)
                        && (segment_distance(a, c, d) <= reach
                            || segment_distance(b, c, d) <= reach
                            || segment_distance(c, a, b) <= reach
                            || segment_distance(d, a, b) <= reach
                            || proper_crossing(a, b, c, d))
                })
        })
    }
}

fn pose_bits(point: PathPoint) -> [u64; 3] {
    [point.x, point.y, point.z_chart_depth].map(f64::to_bits)
}

fn transfer_only(
    path: &[PathPoint],
    previous: &Pass,
    next: &Pass,
    native_plunges: &BTreeSet<[u64; 3]>,
) -> bool {
    let first = previous.chords.end() + 1;
    let last = *next.chords.start();
    first <= last
        && path[first..last].iter().enumerate().all(|(offset, point)| {
            matches!(
                point.kind,
                MoveKind::Lead | MoveKind::Link | MoveKind::Rapid | MoveKind::Retract
            ) || (point.kind == MoveKind::Plunge
                && !native_plunges.contains(&pose_bits(*point))
                && offset >= 2
                && path[first + offset - 1].kind == MoveKind::Rapid
                && path[first + offset - 2].kind == MoveKind::Retract
                && path[first + offset - 2].z_chart_depth == path[first + offset - 1].z_chart_depth
                && path[first + offset - 1].xy() == point.xy())
        })
}

pub(in crate::plan) struct Schedule {
    pub(in crate::plan) path: Vec<PathPoint>,
    pub(in crate::plan) source: Vec<Option<usize>>,
    pub(in crate::plan) stats: FamilyOrder,
}

pub(in crate::plan) fn arrange(
    path: &[PathPoint],
    tags: &[PassTag],
    kernel_path: &[PathPoint],
    stock: &ClearedColumns,
    radius: f64,
) -> Option<Schedule> {
    let mut schedule = Schedule {
        path: Vec::new(),
        source: Vec::new(),
        stats: FamilyOrder::default(),
    };
    let mut span = Vec::new();
    let mut cursor = 0;
    let native_plunges = kernel_path
        .iter()
        .filter(|p| p.kind == MoveKind::Plunge)
        .map(|&p| pose_bits(p))
        .collect();
    for tag in tags {
        let candidate = Pass::new(path, tag, radius);
        if candidate.as_ref().is_none_or(|pass| {
            span.last()
                .is_some_and(|prior| !transfer_only(path, prior, pass, &native_plunges))
        }) {
            schedule.write_span(path, &span, &mut cursor, stock, radius);
            span.clear();
        }
        if let Some(pass) = candidate {
            span.push(pass);
        }
    }
    schedule.write_span(path, &span, &mut cursor, stock, radius);
    if schedule.stats.reordered_batches == 0 {
        return None;
    }
    schedule.copy(path, cursor..path.len());
    Some(schedule)
}

impl Schedule {
    fn copy(&mut self, path: &[PathPoint], range: std::ops::Range<usize>) {
        self.path.extend_from_slice(&path[range.clone()]);
        self.source.extend(range.map(Some));
    }

    fn write_span(
        &mut self,
        path: &[PathPoint],
        passes: &[Pass<'_>],
        cursor: &mut usize,
        stock: &ClearedColumns,
        radius: f64,
    ) {
        if self.write_regions(path, passes, cursor, stock) {
            return;
        }
        // The family solver handles separated, directed open passes. Keep
        // contiguous, closed, and very short source cuts as its boundaries.
        let mut start = 0;
        for (i, pass) in passes.iter().enumerate() {
            if !pass.family_job
                || (i > start && passes[i - 1].chords.end() + 1 == *pass.chords.start())
            {
                self.write_families(path, &passes[start..i], cursor, stock, radius);
                start = i + usize::from(!pass.family_job);
            }
        }
        self.write_families(path, &passes[start..], cursor, stock, radius);
    }

    fn write_families(
        &mut self,
        path: &[PathPoint],
        passes: &[Pass<'_>],
        cursor: &mut usize,
        stock: &ClearedColumns,
        radius: f64,
    ) {
        // Keep the first and last poses of a connected span for its adjoining
        // native transfers. In between, each family is one solver job with
        // fixed internal front order. Split the batch before any conflicting
        // cut so the earlier swept-disc dependencies remain in source order.
        if passes.len() < 5 {
            return;
        }
        let mut batch_start = 1;
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for index in 1..=passes.len() - 1 {
            let pass = &passes[index];
            let family = groups
                .iter()
                .enumerate()
                .filter_map(|(i, group)| {
                    let prior = &passes[*group.last()?];
                    pass.continues(prior, radius).then(|| {
                        let start = distance(pass.start.xy(), prior.start.xy());
                        let end = distance(pass.end.xy(), prior.end.xy());
                        (i, start + end, start)
                    })
                })
                .min_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)))
                .map(|(i, _, _)| i);
            let conflict = groups.iter().enumerate().any(|(i, group)| {
                Some(i) != family
                    && group
                        .iter()
                        .any(|&j| passes[index].shares_stock(&passes[j]))
            });
            if conflict || index + 1 == passes.len() {
                self.write_batch(path, passes, &groups, batch_start, index, cursor, stock);
                groups.clear();
                batch_start = index + 1;
                continue;
            }
            if let Some(family) = family {
                groups[family].push(index);
            } else {
                groups.push(vec![index]);
            }
        }
    }

    /// The first cut retains its certified-entry prefix. A wall pass can
    /// touch multiple rough regions, so keep the wall and any later cuts in
    /// source order. Within the rough prefix, overlapping swept bounds
    /// stay in the same region and keep their chronological cut order.
    fn write_regions(
        &mut self,
        path: &[PathPoint],
        passes: &[Pass<'_>],
        cursor: &mut usize,
        stock: &ClearedColumns,
    ) -> bool {
        let end = passes
            .iter()
            .position(|p| p.phase == Phase::Wall)
            .unwrap_or_else(|| passes.len().saturating_sub(1));
        if !(3..=MAX_REGION_PASSES).contains(&end) {
            return false;
        }
        let regions = overlapping_regions(&passes[..end]);
        if regions
            .iter()
            .all(|group| group.last().unwrap() - group[0] + 1 == group.len())
        {
            return false;
        }

        let goal = passes[end].start;
        let clearance = stock.model.blank_max[2] + crate::plan::LINK_MARGIN;
        let via = |a, b| lifted_price(a, b, clearance, stock);
        let region_pose = |region: usize| {
            let group = &regions[region];
            (passes[group[0]].start, passes[*group.last().unwrap()].end)
        };
        let first_exit = region_pose(0).1;
        let n = regions.len() - 1;
        let poses: Vec<_> = (1..regions.len())
            .map(|i| {
                let (entry, exit) = region_pose(i);
                (entry.xy(), exit.xy())
            })
            .collect();
        let ids = geometric_job_order(
            &poses,
            Some(first_exit.xy()),
            Some(goal.xy()),
            passes[0].radius,
        );
        let edge = |from: Option<usize>, to: usize| {
            let prior = from.map_or(first_exit, |i| region_pose(ids[i] + 1).1);
            let (start, finish) = region_pose(ids[to] + 1);
            via(prior, start) + via(finish, goal) - via(prior, goal)
        };
        let tour = if n <= EXACT_REGIONS {
            exact_order(n, edge)
        } else {
            greedy_two_opt(n, edge)
        };
        let ordered: Vec<_> = std::iter::once(0)
            .chain(tour.into_iter().map(|i| ids[i] + 1))
            .flat_map(|i| regions[i].iter().copied())
            .collect();
        if ordered.iter().copied().eq(0..end) {
            return true;
        }

        self.copy(path, *cursor..passes[0].chords.end() + 1);
        for pair in ordered.windows(2) {
            self.write_transition(path, passes, pair[0], pair[1], clearance);
            self.copy(
                path,
                *passes[pair[1]].chords.start()..passes[pair[1]].chords.end() + 1,
            );
        }
        self.write_transition(path, passes, *ordered.last().unwrap(), end, clearance);
        *cursor = *passes[end].chords.start();
        self.stats.reordered_batches += 1;
        self.stats.scheduled_passes += end;
        true
    }

    fn write_transition(
        &mut self,
        path: &[PathPoint],
        passes: &[Pass<'_>],
        from: usize,
        to: usize,
        clearance: f64,
    ) {
        if from + 1 == to {
            self.copy(
                path,
                passes[from].chords.end() + 1..*passes[to].chords.start(),
            );
        } else {
            self.transfer(passes[to].start, clearance);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn write_batch(
        &mut self,
        path: &[PathPoint],
        passes: &[Pass<'_>],
        groups: &[Vec<usize>],
        start: usize,
        end: usize,
        cursor: &mut usize,
        stock: &ClearedColumns,
    ) {
        let phase = |group: usize| passes[groups[group][0]].phase;
        if groups.len() < 2
            || groups.iter().all(|g| g.len() == 1)
                && (1..groups.len()).all(|i| phase(0) == phase(i))
        {
            return;
        }
        let clearance = stock.model.blank_max[2] + crate::plan::LINK_MARGIN;
        let via = |from, to| lifted_price(from, to, clearance, stock);
        let goal = passes[end].start;
        let entry = passes[start - 1].end;
        let group_pose = |i: usize| {
            let group = &groups[i];
            (passes[group[0]].start, passes[*group.last().unwrap()].end)
        };
        let mut ordered = Vec::with_capacity(end - start);
        let mut previous = entry;
        // Cleanup and wall jobs only become eligible after the preceding
        // phase has been scheduled. No solver move splits a family.
        for current_phase in [Phase::Front, Phase::Cleanup, Phase::Wall] {
            let base_jobs: Vec<_> = (0..groups.len())
                .filter(|&i| phase(i) == current_phase)
                .collect();
            if base_jobs.is_empty() {
                continue;
            }
            let next_phase = (0..groups.len())
                .map(phase)
                .filter(|&p| p > current_phase)
                .min();
            let exit = (0..groups.len())
                .filter(|&i| Some(phase(i)) == next_phase)
                .map(|i| group_pose(i).0)
                .min_by(|&a, &b| {
                    distance(previous.xy(), a.xy())
                        .total_cmp(&distance(previous.xy(), b.xy()))
                        .then_with(|| {
                            distance(goal.xy(), a.xy()).total_cmp(&distance(goal.xy(), b.xy()))
                        })
                })
                .unwrap_or(goal);
            let poses: Vec<_> = base_jobs
                .iter()
                .map(|&i| {
                    let (entry, exit) = group_pose(i);
                    (entry.xy(), exit.xy())
                })
                .collect();
            let jobs: Vec<_> = geometric_job_order(
                &poses,
                Some(previous.xy()),
                Some(exit.xy()),
                passes[0].radius,
            )
            .into_iter()
            .map(|i| base_jobs[i])
            .collect();
            // The exit potential telescopes across the directed tour.
            let edge = |from: Option<usize>, to: usize| {
                let prior = from.map_or(previous, |i| group_pose(jobs[i]).1);
                let (start, finish) = group_pose(jobs[to]);
                via(prior, start) + via(finish, exit) - via(prior, exit)
            };
            let order = if jobs.len() <= EXACT_REGIONS {
                exact_order(jobs.len(), edge)
            } else {
                greedy_two_opt(jobs.len(), edge)
            };
            previous = group_pose(jobs[*order.last().unwrap()]).1;
            ordered.extend(
                order
                    .into_iter()
                    .flat_map(|i| groups[jobs[i]].iter().copied()),
            );
        }
        let price = |sequence: &mut dyn Iterator<Item = usize>| {
            let mut prior = entry;
            let total: f64 = sequence
                .map(|i| {
                    let cost = via(prior, passes[i].start);
                    prior = passes[i].end;
                    cost
                })
                .sum();
            total + via(prior, goal)
        };
        let phase_ordered = passes[start..end]
            .windows(2)
            .all(|pair| pair[0].phase <= pair[1].phase);
        if phase_ordered && price(&mut ordered.iter().copied()) >= price(&mut (start..end)) {
            return;
        }

        self.copy(path, *cursor..passes[start - 1].chords.end() + 1);
        for index in ordered {
            let pass = &passes[index];
            self.transfer(pass.start, clearance);
            self.copy(path, *pass.chords.start()..pass.chords.end() + 1);
        }
        self.transfer(goal, clearance);
        *cursor = *passes[end].chords.start();
        self.stats.reordered_batches += 1;
        self.stats.scheduled_passes += end - start;
    }

    fn transfer(&mut self, to: PathPoint, clearance: f64) {
        let from = *self.path.last().unwrap();
        self.path.extend([
            PathPoint {
                z_chart_depth: clearance,
                kind: MoveKind::Retract,
                ..from
            },
            PathPoint {
                z_chart_depth: clearance,
                kind: MoveKind::Rapid,
                ..to
            },
            PathPoint {
                kind: MoveKind::Plunge,
                ..to
            },
        ]);
        self.source.extend([None; 3]);
    }
}

fn overlapping_regions(passes: &[Pass<'_>]) -> Vec<Vec<usize>> {
    let mut region: Vec<_> = (0..passes.len()).collect();
    for (i, pass) in passes.iter().enumerate() {
        for j in 0..i {
            if region[i] != region[j] && pass.shares_stock(&passes[j]) {
                let merged = region[i].max(region[j]);
                let root = region[i].min(region[j]);
                for id in &mut region[..=i] {
                    if *id == merged {
                        *id = root;
                    }
                }
            }
        }
    }
    let mut groups = vec![Vec::new(); region.len()];
    for (i, id) in region.into_iter().enumerate() {
        groups[id].push(i);
    }
    groups.retain(|g| !g.is_empty());
    groups
}

fn lifted_price(from: PathPoint, to: PathPoint, clearance: f64, stock: &ClearedColumns) -> f64 {
    let above_from = PathPoint {
        z_chart_depth: clearance,
        kind: MoveKind::Retract,
        ..from
    };
    let above_to = PathPoint {
        z_chart_depth: clearance,
        kind: MoveKind::Rapid,
        ..to
    };
    let down = PathPoint {
        kind: MoveKind::Rapid,
        ..to
    };
    posted_block_seconds(from, above_from, stock.model)
        + posted_block_seconds(above_from, above_to, stock.model)
        + posted_block_seconds(above_to, down, stock.model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_pass_boxes_do_not_imply_shared_stock() {
        let tag = PassTag {
            first_chord: 1,
            last_chord: 1,
            family: PassFamily::OneWayOffset,
        };
        let block = |[x, y]: Point| PathPoint {
            x,
            y,
            z_chart_depth: 0.0,
            kind: MoveKind::Cut,
        };
        let a = [[0.0, 0.0], [6.0, 6.0]];
        let b = [[0.0, 3.0], [6.0, 9.0]];
        let c = [[0.0, 2.0], [6.0, 8.0]];
        let identity = |p| p;
        let rotate = |[x, y]: Point| {
            [
                (x + y) * std::f64::consts::FRAC_1_SQRT_2,
                (y - x) * std::f64::consts::FRAC_1_SQRT_2,
            ]
        };
        for transform in [identity as fn(Point) -> Point, rotate] {
            let motions = |points: [Point; 2]| points.map(|p| block(transform(p)));
            let [a_path, b_path, c_path] = [a, b, c].map(motions);
            let a_pass = Pass::new(&a_path, &tag, 1.0).unwrap();
            let b_pass = Pass::new(&b_path, &tag, 1.0).unwrap();
            let c_pass = Pass::new(&c_path, &tag, 1.0).unwrap();
            assert!(!a_pass.shares_stock(&b_pass));
            assert!(a_pass.shares_stock(&c_pass));
        }
    }
}
