//! Deterministic precedence and routing in chart space.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    f64::consts::{FRAC_PI_2, PI, TAU},
};

use chipwise_geom::{Aabb2, Aabb3, Curve3, Point2, Point3, Vec2};
use chipwise_toolpath::{CompensationSide, MoveKind, PoseSample};

use crate::{
    chart::{Chart, OffsetModel},
    pattern::DirectionHint,
    pipeline::{OpInput, PlanEnv, PlanError, PlanErrorKind, ResolvedPass, Stage},
};

use super::{LinkOptions, OrderingMode, WindingBalance, stock::corners};

mod positions;
pub(super) mod rows;

pub(super) use positions::{positioned, positioned_rows};

/// Contact in the part frame at the boundary of the first or last cut.
/// Each segment takes its intent from the arriving pose.
pub(super) fn endpoint(pass: &ResolvedPass, incoming: bool) -> Point3 {
    let mut cuts = pass
        .samples
        .windows(2)
        .filter(|pair| pair[1].kind == MoveKind::Cut);
    let sample = if incoming {
        cuts.next().map_or(&pass.samples[0], |p| &p[0])
    } else {
        cuts.next_back()
            .map_or_else(|| pass.samples.last().unwrap(), |p| &p[1])
    };
    sample.contact.map_or(sample.tip, |c| c.point)
}

/// Relocating entry is weaker than permission to add cutting approach
/// geometry. Preserve the distinction until the actual connector is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Start {
    Fixed,
    Free,
    Relocated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PieceOrder {
    pub(super) index: usize,
    pub(super) reversed: bool,
    pub(super) start: Start,
}

impl PieceOrder {
    pub(super) fn movable_start(self) -> bool {
        self.start == Start::Free
    }
}

pub(super) struct Schedule<'a> {
    pub(super) passes: &'a [ResolvedPass],
    pub(super) steps: Vec<PieceOrder>,
    pub(super) obligations: Obligations,
    pub(super) reversible: Vec<bool>,
}

impl Schedule<'_> {
    /// ContinuousRows admits only independent, constant-level strokes on
    /// incoming stock. Within that policy two marked ends establish a gap
    /// between consecutive pieces of the same guide. Either strip can run
    /// first, even if the gap has different trim reasons at its endpoints.
    /// This says nothing about whether any particular turn is clear.
    pub(super) fn accepts_rows(
        &self,
        steps: &[PieceOrder],
        allows: impl Fn(PieceOrder) -> bool,
        check: impl Fn() -> Result<(), PlanError>,
    ) -> Result<bool, PlanError> {
        self.obligations.accepts(
            steps,
            allows,
            |before, after| {
                let first = &self.passes[before];
                let second = &self.passes[after];
                first.info.id != second.info.id
                    || first.split_after.is_none()
                    || second.split_before.is_none()
            },
            check,
        )
    }
}

#[derive(Clone, Copy)]
struct Piece {
    pass: u32,
    depth: f64,
    ends: [Point3; 2],
    reversible: bool,
}

// Appending pieces at lower depths and later IDs cannot displace an initial
// input-order run in the first region. Any suffix that merges with that
// region sorts after this run, and contributes no higher-depth predecessor.
pub(super) fn stable_prefix_len(
    passes: &[ResolvedPass],
    schedule: &[PieceOrder],
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    mode: OrderingMode,
) -> Result<usize, PlanError> {
    // A later chunk can still contribute an earlier stock front at the
    // same depth. A partial schedule cannot certify the final prefix.
    if passes.iter().any(|p| p.info.stock_front.is_some()) {
        return Ok(0);
    }
    let axis = passes[0].samples[0].axis;
    if !passes
        .windows(2)
        .all(|pair| pair[0].info.depth >= pair[1].info.depth && pair[0].info.id <= pair[1].info.id)
        || !passes
            .iter()
            .flat_map(|pass| &pass.samples)
            .all(|s| s.axis == axis)
    {
        return Ok(0);
    }
    let given = schedule
        .iter()
        .enumerate()
        .take_while(|(index, item)| item.index == *index && !item.reversed)
        .count();
    match mode {
        OrderingMode::AsGiven => Ok(given),
        OrderingMode::ByRegion => {
            let radius = env.assembly.cutter().profile().max_radius();
            let period = job.chart.period().unwrap_or(Vec2::ZERO);
            let footprints = passes
                .iter()
                .map(|pass| footprint(pass, job.chart, radius, period))
                .collect::<Vec<_>>();
            let mut regions = Regions::new(passes.len());
            visit_overlaps(&footprints, period, |a, b| {
                env.cancellation.check(&job.op, Stage::Linking)?;
                regions.join(a, b);
                Ok(())
            })?;
            let root = regions.root(0);
            Ok((0..given).take_while(|&i| regions.root(i) == root).count())
        }
        _ => Ok(0),
    }
}

#[cfg(test)]
fn order(
    passes: &[ResolvedPass],
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    options: &LinkOptions,
) -> Result<Vec<PieceOrder>, PlanError> {
    scheduled(passes, job, env, options).map(|(schedule, _)| schedule.steps)
}

pub(super) fn scheduled<'a>(
    passes: &'a [ResolvedPass],
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    options: &LinkOptions,
) -> Result<(Schedule<'a>, Regions), PlanError> {
    let mut graph = Obligations::new(passes.len());
    let mut last_of_pass = BTreeMap::<_, usize>::new();
    let mut pieces: Vec<Piece> = Vec::with_capacity(passes.len());
    for (index, pass) in passes.iter().enumerate() {
        env.cancellation.check(&job.op, Stage::Linking)?;
        let ends = pass.samples.first().zip(pass.samples.last());
        let Some((first, last)) = ends.filter(|(first, last)| {
            pass.samples.len() >= 2 && first.tip.is_finite() && last.tip.is_finite()
        }) else {
            return Err(input_error(
                job,
                pass.samples.first().map(|sample| sample.tip),
                "Supply two or more finite poses for each resolved piece.",
            ));
        };
        if !pass.info.depth.is_finite() {
            return Err(input_error(
                job,
                Some(first.tip),
                "Supply a finite chart depth for each piece.",
            ));
        }
        let unsplit = pass.split_before.is_none() && pass.split_after.is_none();
        let mut reversible = options.schedule.allow_reverse
            && !pass.info.prepared_entry
            && pass.info.wear.is_none()
            && pass.info.closed_cavity_depth_mm.is_none()
            && (matches!(
                options.schedule.ordering,
                OrderingMode::ShortestLink | OrderingMode::ByRegion
            ) || options.schedule.winding_balance.is_some())
            && unsplit
            && pass.samples.iter().all(|sample| {
                sample.kind == MoveKind::Cut
                    && sample.tag.compensation == CompensationSide::Off
                    && sample.tag.wear.is_none()
                    && !sample.tag.chip_clearance
            });
        if let Some(previous) = last_of_pass.insert(pass.info.id, index) {
            if pieces[previous].depth != pass.info.depth {
                return Err(input_error(
                    job,
                    Some(first.tip),
                    "Use a distinct pass ID for each depth level. Resolved pieces of one pass must share its depth.",
                ));
            }
            graph.edge(previous, index);
            pieces[previous].reversible = false;
            reversible = false;
        }
        pieces.push(Piece {
            pass: pass.info.id,
            depth: pass.info.depth,
            ends: [first.tip, last.tip],
            reversible,
        });
    }

    let given = || {
        (0..pieces.len())
            .map(|index| PieceOrder {
                index,
                reversed: false,
                start: Start::Fixed,
            })
            .collect()
    };
    let balance = |mut schedule: Vec<PieceOrder>| -> Result<_, PlanError> {
        if let Some(balance) = options
            .schedule
            .winding_balance
            .filter(|_| options.schedule.allow_reverse)
        {
            let mut turns = 0.0;
            for item in &mut schedule {
                env.cancellation.check(&job.op, Stage::Linking)?;
                let pass = &passes[item.index];
                if let Some(reversed) = balance.ring_direction(
                    &pass.samples,
                    env.tolerance.total(),
                    pieces[item.index].reversible && !pass.info.prepared_entry,
                    &mut turns,
                ) {
                    item.reversed = reversed;
                }
            }
        }
        Ok(schedule)
    };
    let finish = |graph: Obligations, steps: Vec<PieceOrder>, regions| {
        let check = || env.cancellation.check(&job.op, Stage::Linking);
        if !graph.accepts(
            &steps,
            |step| !step.movable_start() && (!step.reversed || pieces[step.index].reversible),
            |_, _| true,
            check,
        )? {
            return Err(input_error(
                job,
                pieces.first().map(|piece| piece.ends[0]),
                "The order must include each resolved piece once with its allowed direction and precedence.",
            ));
        }
        Ok((
            Schedule {
                passes,
                steps,
                obligations: graph,
                reversible: pieces
                    .iter()
                    .zip(passes)
                    .map(|(p, pass)| {
                        p.reversible
                            && options.schedule.winding_balance.is_none_or(|balance| {
                                balance
                                    .ring_direction(
                                        &pass.samples,
                                        env.tolerance.total(),
                                        true,
                                        &mut 0.,
                                    )
                                    .is_some()
                            })
                    })
                    .collect(),
            },
            regions,
        ))
    };
    // A pattern may revisit shallower levels in a separate named section.
    // AsGiven preserves such a section after the preceding cuts.
    let depth_ordered = passes.windows(2).all(|pair| {
        pair[0].info.section != pair[1].info.section || pair[0].info.depth >= pair[1].info.depth
    });
    let fronts = passes.iter().any(|p| p.info.stock_front.is_some());
    let prepared = options.schedule.ordering == OrderingMode::AsPrepared
        && passes.iter().any(|pass| pass.info.prepared_entry);
    let mode = if options.schedule.ordering == OrderingMode::AsPrepared {
        if prepared && !fronts {
            return finish(graph, given(), Regions::new(0));
        }
        OrderingMode::AsGiven
    } else {
        options.schedule.ordering
    };
    if mode == OrderingMode::AsGiven && depth_ordered && !fronts {
        return finish(graph, balance(given())?, Regions::new(0));
    }
    let by_region = matches!(
        mode,
        OrderingMode::ByRegion | OrderingMode::InsideOut | OrderingMode::OutsideIn
    );
    let overlaps_matter = fronts
        || by_region
        || (mode != OrderingMode::ByDepth
            && pieces.windows(2).any(|pair| pair[0].depth != pair[1].depth));
    let mut regions = Regions::new(pieces.len());
    let mut footprints = Vec::new();
    let period = job.chart.period().unwrap_or(Vec2::ZERO);
    if overlaps_matter {
        if !period.is_finite() || period.min_element() < 0.0 {
            return Err(input_error(
                job,
                pieces.first().map(|piece| piece.ends[0]),
                "Supply finite nonnegative chart periods for pass ordering.",
            ));
        }
        let radius = env.assembly.cutter().profile().max_radius();
        for pass in passes {
            env.cancellation.check(&job.op, Stage::Linking)?;
            footprints.push(footprint(pass, job.chart, radius, period));
        }
        // An area is the pieces whose cutters overlap one another, and only
        // overlapping cutters order a deeper piece after a shallower one. A
        // box around an outer contour also covers every feature inside it,
        // so by area the pieces' paths must come within two cutter radii.
        let reach = 2.0 * radius + env.tolerance.total();
        let traces = ((by_region || fronts) && period == Vec2::ZERO && job.chart.uniform_metric())
            .then(|| {
                passes
                    .iter()
                    .map(|pass| Trace::new(pass, job.chart, reach))
                    .collect::<Vec<_>>()
            });
        visit_overlaps(&footprints, period, |a, b| {
            env.cancellation.check(&job.op, Stage::Linking)?;
            if (by_region || pieces[a].depth == pieces[b].depth)
                && traces
                    .as_ref()
                    .is_some_and(|traces| !traces[a].near(&traces[b], reach))
            {
                return Ok(());
            }
            if by_region {
                regions.join(a, b);
            }
            // Equal height does not imply equal stock. A later offset can
            // assume an earlier sweep has already opened its cutting side.
            // Record this in the graph used for the seed and every retry.
            if pieces[a].depth == pieces[b].depth
                && let (Some(x), Some(y)) = (passes[a].info.stock_front, passes[b].info.stock_front)
            {
                match x.cmp(&y) {
                    std::cmp::Ordering::Less => graph.edge(a, b),
                    std::cmp::Ordering::Greater => graph.edge(b, a),
                    std::cmp::Ordering::Equal => {}
                }
            } else if !prepared && pieces[a].depth > pieces[b].depth {
                graph.edge(a, b);
            } else if !prepared && pieces[b].depth > pieces[a].depth {
                graph.edge(b, a);
            }
            Ok(())
        })?;
    }
    if prepared {
        return finish(graph, given(), regions);
    }
    if mode == OrderingMode::AsGiven && graph.respects_input() {
        return finish(graph, balance(given())?, regions);
    }
    graph.deduplicate();

    let priority = priority(
        &pieces,
        options.schedule.ordering,
        &mut regions,
        &footprints,
        period,
    );
    let nearest = matches!(
        mode,
        OrderingMode::ShortestLink | OrderingMode::ContinuousRows
    );
    let mut result = graph.schedule(&pieces, &priority, nearest, job, env)?;
    if nearest {
        improve(&graph, &pieces, &mut result, job, env)?;
        let input_priority: Vec<_> = (0..pieces.len()).collect();
        let baseline = graph.schedule(&pieces, &input_priority, false, job, env)?;
        if link_length(&pieces, &baseline) < link_length(&pieces, &result) {
            return finish(graph, balance(baseline)?, regions);
        }
    }
    finish(graph, balance(result)?, regions)
}

impl WindingBalance {
    /// Choose a direction for an azimuth ring and update the signed turn count.
    ///
    /// Start `net_turns` at zero for each operation. Pass `allow_reverse` only
    /// when either milling direction is allowed. The original direction wins
    /// ties. An open pass, a projection that hits the pole, or a pass with no
    /// full turn returns `None` and leaves the count untouched. A sequence of
    /// reversible one-turn rings stays within one net turn at ring boundaries.
    /// Lowering still enforces joint travel across both rings and connections.
    pub fn ring_direction(
        self,
        samples: &[PoseSample],
        closure_mm: f64,
        allow_reverse: bool,
        net_turns: &mut f64,
    ) -> Option<bool> {
        const ANGLE_EPSILON: f64 = 1e-6;
        let (first, last) = samples.first().zip(samples.last())?;
        let end_gap = first.tip.distance(last.tip);
        if !closure_mm.is_finite()
            || !end_gap.is_finite()
            || end_gap > closure_mm
            || first.axis.angle_to(&last.axis) > ANGLE_EPSILON
            || !net_turns.is_finite()
        {
            return None;
        }
        let (u, v) = self.axis.any_orthonormal_pair();
        let project = |sample: &PoseSample| {
            let axis = sample.axis.get();
            let projected = Vec2::new(axis.dot(u.get()), axis.dot(v.get()));
            (projected.length_squared() > ANGLE_EPSILON.powi(2)).then_some(projected)
        };
        let mut prev = project(first)?;
        let mut angle = 0.0;
        for sample in &samples[1..] {
            let next = project(sample)?;
            let step = prev.perp_dot(next).atan2(prev.dot(next));
            if step.abs() >= PI - ANGLE_EPSILON {
                return None;
            }
            angle += step;
            prev = next;
        }
        let turns = (angle / TAU).round();
        if turns == 0.0 {
            return None;
        }
        let reversed = allow_reverse && (*net_turns - turns).abs() < (*net_turns + turns).abs();
        *net_turns += if reversed { -turns } else { turns };
        Some(reversed)
    }
}

fn input_error(job: &OpInput<'_>, tip: Option<Point3>, message: &str) -> PlanError {
    PlanError::new(
        &job.op,
        Stage::Linking,
        tip,
        PlanErrorKind::InvalidInput,
        message,
    )
}

pub(super) fn reverse_piece(piece: &ResolvedPass) -> ResolvedPass {
    let mut result = piece.clone();
    result.info.finish_link = None;
    result.info.entry_runway = None;
    result.info.direction = match piece.info.direction {
        DirectionHint::Forward => DirectionHint::Reverse,
        DirectionHint::Reverse => DirectionHint::Forward,
    };
    result.samples.reverse();
    for (index, sample) in result.samples.iter_mut().enumerate() {
        // Intent belongs to the arriving segment, contact to the pose itself.
        let source = &piece.samples[piece.samples.len() - 1 - index.saturating_sub(1)];
        sample.kind = source.kind;
        sample.feed = source.feed;
        sample.tag = source.tag.clone();
    }
    if let Some(parameters) = &mut result.guide_parameters {
        // These arc lengths are measured along the original guide.
        parameters.reverse();
    }
    result.axis_decisions.reverse();
    result.off_contact.reverse();
    result.curves = piece.curves.iter().rev().map(Curve3::reversed).collect();
    std::mem::swap(&mut result.split_before, &mut result.split_after);
    result
}

/// Each index identifies one occurrence in the resolved input. Pieces with
/// the same pass ID or coincident geometry still owe distinct visits.
pub(super) struct Obligations {
    successors: Vec<Vec<usize>>,
}

impl Obligations {
    /// A proposed route must be complete and use only the permitted
    /// directed occurrences. Geometry, ranking and trial state stay with
    /// the caller. Check in O(pieces + edges) time without generating routes.
    pub(super) fn accepts(
        &self,
        steps: &[PieceOrder],
        allows: impl Fn(PieceOrder) -> bool,
        requires_order: impl Fn(usize, usize) -> bool,
        check: impl Fn() -> Result<(), PlanError>,
    ) -> Result<bool, PlanError> {
        check()?;
        let count = self.successors.len();
        if steps.len() != count {
            return Ok(false);
        }
        let mut positions = vec![count; count];
        for (position, &step) in steps.iter().enumerate() {
            check()?;
            let Some(prior) = positions.get_mut(step.index) else {
                return Ok(false);
            };
            if *prior != count || !allows(step) {
                return Ok(false);
            }
            *prior = position;
        }
        for (before, successors) in self.successors.iter().enumerate() {
            for &after in successors {
                check()?;
                if positions[before] >= positions[after] && requires_order(before, after) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn new(size: usize) -> Self {
        Self {
            successors: vec![Vec::new(); size],
        }
    }

    fn edge(&mut self, before: usize, after: usize) {
        self.successors[before].push(after);
    }

    fn respects_input(&self) -> bool {
        self.successors
            .iter()
            .enumerate()
            .all(|(before, after)| after.iter().all(|&a| before < a))
    }

    fn deduplicate(&mut self) {
        for list in &mut self.successors {
            list.sort_unstable();
            list.dedup();
        }
    }

    fn schedule(
        &self,
        pieces: &[Piece],
        priority: &[usize],
        nearest: bool,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
    ) -> Result<Vec<PieceOrder>, PlanError> {
        let mut incoming = vec![0; pieces.len()];
        for edges in &self.successors {
            for &after in edges {
                incoming[after] += 1;
            }
        }
        let mut ready: BTreeSet<_> = incoming
            .iter()
            .enumerate()
            .filter(|&(_, degree)| *degree == 0)
            .map(|(index, _)| (priority[index], index))
            .collect();
        let mut nearest = nearest.then(|| ReadyEndpoints::new(pieces, priority));
        if let Some(tree) = &mut nearest {
            for &(_, index) in &ready {
                tree.mark(index, true);
            }
        }
        let mut result: Vec<PieceOrder> = Vec::with_capacity(pieces.len());
        while let Some(&first) = ready.first() {
            env.cancellation.check(&job.op, Stage::Linking)?;
            let (key, reversed) = result
                .last()
                .zip(nearest.as_ref())
                .and_then(|(&last, tree)| tree.nearest(piece_tip(pieces, last, false)))
                .unwrap_or((first, false));
            let index = key.1;
            ready.remove(&key);
            if let Some(tree) = &mut nearest {
                tree.mark(index, false);
            }
            result.push(PieceOrder {
                index,
                reversed,
                start: Start::Fixed,
            });
            for &after in &self.successors[index] {
                incoming[after] -= 1;
                if incoming[after] == 0 {
                    ready.insert((priority[after], after));
                    if let Some(tree) = &mut nearest {
                        tree.mark(after, true);
                    }
                }
            }
        }
        if result.len() != pieces.len() {
            return Err(input_error(
                job,
                incoming
                    .iter()
                    .position(|&count| count > 0)
                    .map(|i| pieces[i].ends[0]),
                "Pass ordering constraints conflict. Split the conflicting work into distinct passes.",
            ));
        }
        Ok(result)
    }
}

type EndpointKey = ((usize, usize), bool);

#[derive(Clone, Copy)]
struct Endpoint {
    point: Point3,
    key: EndpointKey,
}

struct ReadyNode {
    endpoint: Endpoint,
    parent: Option<usize>,
    children: [Option<usize>; 2],
    axis: usize,
    ready: bool,
    // Bounds and least tie-break key of the currently ready endpoints only.
    bounds: Aabb3,
    first: Option<EndpointKey>,
}

struct ReadyEndpoints {
    nodes: Vec<ReadyNode>,
    slots: Vec<[Option<usize>; 2]>,
    root: Option<usize>,
}

impl ReadyEndpoints {
    fn new(pieces: &[Piece], priority: &[usize]) -> Self {
        let mut endpoints = Vec::new();
        for (i, piece) in pieces.iter().enumerate() {
            let key = (priority[i], i);
            endpoints.push(Endpoint {
                point: piece.ends[0],
                key: (key, false),
            });
            if piece.reversible {
                endpoints.push(Endpoint {
                    point: piece.ends[1],
                    key: (key, true),
                });
            }
        }
        let mut tree = Self {
            nodes: Vec::with_capacity(endpoints.len()),
            slots: vec![[None, None]; pieces.len()],
            root: None,
        };
        tree.root = tree.build(&mut endpoints, None);
        tree
    }

    fn build(&mut self, endpoints: &mut [Endpoint], parent: Option<usize>) -> Option<usize> {
        if endpoints.is_empty() {
            return None;
        }
        let extent = Aabb3::from_points(endpoints.iter().map(|p| p.point)).extent();
        let axis = (0..3)
            .max_by(|&a, &b| extent[a].total_cmp(&extent[b]))
            .unwrap_or(0);
        let middle = endpoints.len() / 2;
        let (left, &mut endpoint, right) = endpoints.select_nth_unstable_by(middle, |a, b| {
            a.point[axis]
                .total_cmp(&b.point[axis])
                .then_with(|| a.key.cmp(&b.key))
        });
        let id = self.nodes.len();
        let ((_, piece), reversed) = endpoint.key;
        self.slots[piece][usize::from(reversed)] = Some(id);
        self.nodes.push(ReadyNode {
            endpoint,
            parent,
            children: [None, None],
            axis,
            ready: false,
            bounds: Aabb3::empty(),
            first: None,
        });
        self.nodes[id].children = [self.build(left, Some(id)), self.build(right, Some(id))];
        Some(id)
    }

    fn mark(&mut self, piece: usize, ready: bool) {
        for id in self.slots[piece].into_iter().flatten() {
            self.nodes[id].ready = ready;
            let mut current = Some(id);
            while let Some(i) = current {
                let node = &self.nodes[i];
                let mut bounds = Aabb3::empty();
                let mut first = node.ready.then_some(node.endpoint.key);
                if node.ready {
                    bounds.include_point(node.endpoint.point);
                }
                for child in node.children.into_iter().flatten().map(|j| &self.nodes[j]) {
                    bounds = bounds.union(&child.bounds);
                    first = first.into_iter().chain(child.first).min();
                }
                if bounds == node.bounds && first == node.first {
                    break;
                }
                current = node.parent;
                self.nodes[i].bounds = bounds;
                self.nodes[i].first = first;
            }
        }
    }

    fn nearest(&self, point: Point3) -> Option<EndpointKey> {
        let mut best = None;
        self.search(self.root?, point, &mut best);
        best.map(|(_, key)| key)
    }

    fn search(&self, id: usize, point: Point3, best: &mut Option<(f64, EndpointKey)>) {
        let node = &self.nodes[id];
        let Some(key) = node.first else { return };
        let delta = (node.bounds.min - point)
            .max(point - node.bounds.max)
            .max(Point3::ZERO);
        if let Some((distance, first)) = *best
            && delta
                .length()
                .total_cmp(&distance)
                .then_with(|| key.cmp(&first))
                .is_ge()
        {
            return;
        }
        if node.ready {
            let candidate = (point.distance(node.endpoint.point), node.endpoint.key);
            if best.is_none_or(|(distance, first)| {
                candidate
                    .0
                    .total_cmp(&distance)
                    .then_with(|| candidate.1.cmp(&first))
                    .is_lt()
            }) {
                *best = Some(candidate);
            }
        }
        let axis = node.axis;
        let near = usize::from(point[axis] > node.endpoint.point[axis]);
        for child in [node.children[near], node.children[1 - near]]
            .into_iter()
            .flatten()
        {
            self.search(child, point, best);
        }
    }
}

fn priority(
    pieces: &[Piece],
    mode: OrderingMode,
    regions: &mut Regions,
    footprints: &[Footprint],
    period: Vec2,
) -> Vec<usize> {
    let mut indices: Vec<_> = (0..pieces.len()).collect();
    let key = |i: usize| (pieces[i].pass, i);
    let depth = |a: usize, b: usize| {
        if pieces[a].depth == pieces[b].depth {
            Ordering::Equal
        } else {
            pieces[b].depth.total_cmp(&pieces[a].depth)
        }
    };
    match mode {
        OrderingMode::AsGiven | OrderingMode::AsPrepared => {}
        OrderingMode::ByDepth => {
            indices.sort_by(|&a, &b| depth(a, b).then_with(|| key(a).cmp(&key(b))))
        }
        OrderingMode::ShortestLink | OrderingMode::ContinuousRows => {
            indices.sort_by_key(|&index| key(index))
        }
        OrderingMode::ByRegion | OrderingMode::InsideOut | OrderingMode::OutsideIn => {
            let roots: Vec<_> = indices.iter().map(|&i| regions.root(i)).collect();
            let mut minima = vec![None; pieces.len()];
            let mut centers = vec![Centroid::default(); pieces.len()];
            for (i, &root) in roots.iter().enumerate() {
                let current = key(i);
                minima[root] = Some(minima[root].map_or(current, |prior| current.min(prior)));
                if let Some(center) = footprints[i].center {
                    centers[root].insert(center, period);
                }
            }
            let radial: Vec<_> = roots
                .iter()
                .enumerate()
                .map(|(i, &root)| {
                    footprints[i].center.map_or(0.0, |point| {
                        let center = centers[root].center(period);
                        let delta: [f64; 2] =
                            std::array::from_fn(|d| separation(point[d] - center[d], period[d]));
                        delta[0].hypot(delta[1])
                    })
                })
                .collect();
            indices.sort_by(|&a, &b| {
                minima[roots[a]]
                    .cmp(&minima[roots[b]])
                    .then_with(|| match mode {
                        OrderingMode::InsideOut => radial[a].total_cmp(&radial[b]),
                        OrderingMode::OutsideIn => radial[b].total_cmp(&radial[a]),
                        _ => depth(a, b),
                    })
                    .then_with(|| key(a).cmp(&key(b)))
            });
        }
    }
    let mut rank = vec![0; indices.len()];
    for (priority, index) in indices.into_iter().enumerate() {
        rank[index] = priority;
    }
    rank
}

fn piece_tip(pieces: &[Piece], step: PieceOrder, start: bool) -> Point3 {
    pieces[step.index].ends[usize::from(start == step.reversed)]
}

fn distance(pieces: &[Piece], a: PieceOrder, b: PieceOrder) -> f64 {
    piece_tip(pieces, a, false).distance(piece_tip(pieces, b, true))
}

fn link_length(pieces: &[Piece], steps: &[PieceOrder]) -> f64 {
    steps
        .windows(2)
        .map(|pair| distance(pieces, pair[0], pair[1]))
        .sum()
}

fn improve(
    graph: &Obligations,
    pieces: &[Piece],
    steps: &mut [PieceOrder],
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
) -> Result<(), PlanError> {
    // Adjacent Or-opt moves change only three edges. Adjacent pieces in a
    // topological order cannot have a transitive dependency via a third piece.
    for _ in 0..4 {
        let mut changed = false;
        for i in 1..steps.len() {
            env.cancellation.check(&job.op, Stage::Linking)?;
            let (a, b) = (steps[i - 1], steps[i]);
            if graph.successors[a.index].binary_search(&b.index).is_ok() {
                continue;
            }
            let previous = i.checked_sub(2).map(|j| steps[j]);
            let next = steps.get(i + 1).copied();
            let cost = |a, b| {
                previous.map_or(0.0, |previous| distance(pieces, previous, a))
                    + distance(pieces, a, b)
                    + next.map_or(0.0, |next| distance(pieces, b, next))
            };
            if cost(b, a) < cost(a, b) {
                steps.swap(i - 1, i);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Footprint {
    bounds: Option<Aabb2>,
    center: Option<Point2>,
}

fn footprint(pass: &ResolvedPass, chart: &dyn Chart, radius: f64, period: Vec2) -> Footprint {
    let mut bounds = Aabb2::empty();
    let mut previous: Option<(Point2, Vec2)> = None;
    let mut pad = Vec2::ZERO;
    let unknown = |bounds: Aabb2| Footprint {
        bounds: None,
        center: (!bounds.is_empty()).then(|| bounds.center()),
    };
    if !chart.uniform_metric() {
        return Footprint {
            bounds: None,
            center: pass
                .samples
                .first()
                .and_then(|sample| chart.to_chart(sample.tip).ok())
                .filter(|q| q.is_finite()),
        };
    }
    for sample in &pass.samples {
        let Ok(q) = chart.to_chart(sample.tip) else {
            return unknown(bounds);
        };
        let Ok(lifted) = chart.lift(q, pass.info.depth) else {
            return unknown(bounds);
        };
        let metric = lifted.metric;
        let determinant = metric.uu * metric.vv - metric.uv * metric.uv;
        if !q.is_finite() || !determinant.is_finite() || determinant <= 0.0 {
            return unknown(bounds);
        }
        let q = previous.map_or(q, |(last, _)| chart.unwrap_near(q, last));
        let mut dilation = Vec2::new(
            radius * (metric.vv / determinant).sqrt(),
            radius * (metric.uu / determinant).sqrt(),
        );
        let normal_offset = (sample.tip - lifted.point).dot(lifted.normal.get());
        let mut actual_radius = Vec2::ZERO;
        for dim in 0..2 {
            if period[dim] > 0.0 {
                // A circular chart's local metric gives its nominal radius.
                // The lift-to-tip normal offset corrects that radius to the
                // physical TCP. The chord's extent can come closer to the axis.
                let reference = period[dim] / TAU;
                let stretch = [metric.uu, metric.vv][dim].sqrt();
                actual_radius[dim] = reference * stretch + normal_offset;
                let closest = previous.map_or(actual_radius[dim], |(last, old_radius)| {
                    let half_angle = (q[dim] - last[dim]).abs() / (2.0 * reference);
                    old_radius[dim].min(actual_radius[dim]) * half_angle.min(FRAC_PI_2).cos()
                });
                dilation[dim] = if closest <= radius || !closest.is_finite() {
                    period[dim] / 2.0
                } else {
                    dilation[dim].max(reference * (radius / closest).asin())
                };
            }
        }
        pad = pad.max(dilation);
        bounds.include_point(q);
        previous = Some((q, actual_radius));
    }
    for curve in pass
        .curves
        .iter()
        .filter(|curve| !matches!(curve, Curve3::Line { .. }))
    {
        // A plane chart's inverse is affine, so the projected corners
        // enclose the projection of the entire part-frame curve bound.
        if !matches!(chart.offset_model(), Some(OffsetModel::Plane)) {
            return unknown(bounds);
        }
        for corner in corners(curve.bounds()) {
            let Ok(q) = chart.to_chart(corner) else {
                return unknown(bounds);
            };
            if !q.is_finite() {
                return unknown(bounds);
            }
            bounds.include_point(q);
        }
    }
    pad += (bounds.min.abs().max(bounds.max.abs()) + pad + Vec2::ONE) * (64.0 * f64::EPSILON);
    let covered = Aabb2 {
        min: bounds.min - pad,
        max: bounds.max + pad,
    };
    Footprint {
        bounds: (!covered.is_empty()).then_some(covered),
        center: (!bounds.is_empty()).then(|| bounds.center()),
    }
}

/// A piece's path in chart space, bucketed into cells.
/// `None` when part of the path does not map to the chart; such a piece is
/// near every other.
struct Trace(Option<BTreeMap<(i64, i64), Vec<Point2>>>);

impl Trace {
    /// Points on a path lie within a tenth of `reach` of it, so two paths
    /// within `reach` of each other have points within `SLACK * reach`.
    const SLACK: f64 = 1.3;

    fn new(pass: &ResolvedPass, chart: &dyn Chart, reach: f64) -> Self {
        let mut cells = BTreeMap::<_, Vec<Point2>>::new();
        let mut add = |polyline: &mut dyn Iterator<Item = Point3>| {
            let mut previous: Option<Point2> = None;
            for point in polyline {
                let q = chart.to_chart(point).ok().filter(|q| q.is_finite())?;
                let from = previous.unwrap_or(q);
                let steps = (from.distance(q) / (0.2 * reach)).ceil().max(1.0) as usize;
                for step in 1..=steps {
                    let point = from.lerp(q, step as f64 / steps as f64);
                    cells
                        .entry(Self::cell(point, reach))
                        .or_default()
                        .push(point);
                }
                previous = Some(q);
            }
            Some(())
        };
        if add(&mut pass.samples.iter().map(|sample| sample.tip)).is_none() {
            return Self(None);
        }
        // An arc between samples can bow away from its chord.
        for curve in pass
            .curves
            .iter()
            .filter(|curve| !matches!(curve, Curve3::Line { .. }))
        {
            if add(&mut curve.flatten(0.1 * reach).into_iter()).is_none() {
                return Self(None);
            }
        }
        Self(Some(cells))
    }

    /// Cells are as wide as the distance `near` accepts.
    fn cell(point: Point2, reach: f64) -> (i64, i64) {
        let width = Self::SLACK * reach;
        (
            (point.x / width).floor() as i64,
            (point.y / width).floor() as i64,
        )
    }

    /// Whether the paths may come within `reach` of each other.
    fn near(&self, other: &Self, reach: f64) -> bool {
        let (Some(a), Some(b)) = (&self.0, &other.0) else {
            return true;
        };
        let (a, b) = if a.len() <= b.len() { (a, b) } else { (b, a) };
        a.iter().any(|(&(x, y), points)| {
            (x - 1..=x + 1)
                .flat_map(|i| (y - 1..=y + 1).map(move |j| (i, j)))
                .filter_map(|cell| b.get(&cell))
                .flatten()
                .any(|q| points.iter().any(|p| p.distance(*q) <= Self::SLACK * reach))
        })
    }
}

fn separation(delta: f64, period: f64) -> f64 {
    if period > 0.0 && period.is_finite() {
        let wrapped = delta.rem_euclid(period);
        wrapped.min(period - wrapped)
    } else {
        delta.abs()
    }
}

fn overlaps(a: Footprint, b: Footprint, period: Vec2) -> bool {
    let Some((a, b)) = a.bounds.zip(b.bounds) else {
        return true;
    };
    let half_width = a.extent() / 2.0 + b.extent() / 2.0;
    let offset = a.center() - b.center();
    (0..2).all(|dim| {
        if period[dim] > 0.0 {
            let gap = separation(offset[dim], period[dim]);
            !gap.is_finite() || gap <= half_width[dim]
        } else {
            a.min[dim] <= b.max[dim] && b.min[dim] <= a.max[dim]
        }
    })
}

fn visit_overlaps(
    footprints: &[Footprint],
    period: Vec2,
    mut visit: impl FnMut(usize, usize) -> Result<(), PlanError>,
) -> Result<(), PlanError> {
    // Sweep a nonperiodic axis to avoid all-pairs comparisons between
    // well-separated windows. The active list keeps stable sorted order.
    let (mut bounded, unbounded): (Vec<_>, Vec<_>) = footprints
        .iter()
        .enumerate()
        .partition(|(_, footprint)| footprint.bounds.is_some());
    let dimension = if period.x == 0.0 && period.y == 0.0 {
        let (union, size) = bounded
            .iter()
            .filter_map(|(_, footprint)| footprint.bounds)
            .fold((Aabb2::empty(), Vec2::ZERO), |(union, size), bounds| {
                (union.union(&bounds), size + bounds.extent())
            });
        // Choose the axis with less expected overlap. This makes a wide,
        // closely stepped raster scale with its row neighbours.
        let fill = size / union.extent();
        usize::from(fill.y < fill.x)
    } else {
        usize::from(period.x != 0.0)
    };
    for (i, _) in unbounded {
        for (j, other) in footprints.iter().enumerate() {
            if i != j && (other.bounds.is_some() || i < j) {
                visit(i, j)?;
            }
        }
    }
    let low = |footprint: &Footprint| {
        footprint
            .bounds
            .map_or(f64::NEG_INFINITY, |b| b.min[dimension])
    };
    let high = |footprint: &Footprint| footprint.bounds.map_or(f64::INFINITY, |b| b.max[dimension]);
    bounded.sort_by(|a, b| low(a.1).total_cmp(&low(b.1)).then_with(|| a.0.cmp(&b.0)));
    let mut active: Vec<(usize, &Footprint)> = Vec::new();
    for (i, footprint) in bounded {
        if period[dimension] == 0.0 {
            active.retain(|&(_, previous)| high(previous) >= low(footprint));
        }
        for &(j, previous) in &active {
            if overlaps(*footprint, *previous, period) {
                visit(j, i)?;
            }
        }
        active.push((i, footprint));
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/link/order_tests.rs"]
mod tests;

pub(super) struct Regions {
    parent: Vec<usize>,
    size: Vec<usize>,
}

impl Regions {
    fn new(count: usize) -> Self {
        Self {
            parent: (0..count).collect(),
            size: vec![1; count],
        }
    }

    pub(super) fn root(&mut self, mut i: usize) -> usize {
        while self.parent[i] != i {
            self.parent[i] = self.parent[self.parent[i]];
            i = self.parent[i];
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (mut a, mut b) = (self.root(a), self.root(b));
        if a != b {
            if self.size[a] < self.size[b] {
                std::mem::swap(&mut a, &mut b);
            }
            self.parent[b] = a;
            self.size[a] += self.size[b];
        }
    }
}

#[derive(Clone, Default)]
struct Centroid {
    count: usize,
    first: Point2,
    mean: Vec2,
    sine: Vec2,
    cosine: Vec2,
}

impl Centroid {
    fn insert(&mut self, point: Point2, period: Vec2) {
        if self.count == 0 {
            self.first = point;
        }
        self.count += 1;
        for dim in 0..2 {
            if period[dim] > 0.0 {
                let (sin, cos) = (TAU * (point[dim] / period[dim])).sin_cos();
                self.sine[dim] += sin;
                self.cosine[dim] += cos;
            } else {
                self.mean[dim] = self.mean[dim] * (1.0 - 1.0 / self.count as f64)
                    + point[dim] / self.count as f64;
            }
        }
    }

    fn center(&self, period: Vec2) -> Point2 {
        Point2::from_array(std::array::from_fn(|dim| {
            if period[dim] <= 0.0 {
                self.mean[dim]
            } else if self.sine[dim].hypot(self.cosine[dim]) > self.count as f64 * 1e-12 {
                self.sine[dim].atan2(self.cosine[dim]) / TAU * period[dim]
            } else {
                self.first[dim]
            }
        }))
    }
}
