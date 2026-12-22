//! Search legal visit choices against the links they actually obtain.
//!
//! A node is a prefix of *decisions*. Material and certificates are never
//! copied between siblings. Close each promising prefix with a stable
//! topological suffix and execute the entire proposal on the original stock.
//! Replaying from the root costs more than retaining snapshots, but also
//! works when the stock provider can't fork and when an exit is deferred.
//! The fixed cut audit, line certificates and stock enclosure are shared.
use super::*;
use crate::link::{EntrySelection, OrderingMode};
use chipwise_toolpath::{CompensationSide, MoveKind};

/// The exploratory allowance scales down to a single complete replay,
/// wherever the troublesome visit lies. The window limits the size of an
/// edit, never the size of a job or the length of its protected prefix.
const TRIALS: usize = 8;
const VISITS: usize = 256;
const CHORDS: usize = 32768;
const PROBES: usize = 512;
const WINDOW: usize = 32;

struct Ranked {
    cost: Cost,
    result: LinkOutcome,
}

/// A run may have requested an alternate for physical machine qualification.
/// Keep only as many distinct witnesses as the caller can consume.
struct Winners {
    rank: usize,
    paths: Vec<Ranked>,
}

impl Winners {
    fn keep(&mut self, cost: Cost, result: LinkOutcome) {
        if self.paths.iter().any(|p| p.result.0 == result.0) {
            return;
        }
        let pos = self.paths.partition_point(|p| !cost.better(&p.cost));
        if pos < self.rank {
            self.paths.insert(pos, Ranked { cost, result });
            self.paths.truncate(self.rank);
        }
    }
}

fn free(pass: &ResolvedPass) -> bool {
    let info = pass.info;
    !info.prepared_entry
        && info.wear.is_none()
        && info.closed_cavity_depth_mm.is_none()
        && info.kind == MoveKind::Cut
        && info.finish_link.is_none()
        && info.loop_seam.is_none()
        && pass.samples.iter().all(|s| {
            s.kind == MoveKind::Cut
                && s.tag.compensation == CompensationSide::Off
                && s.tag.wear.is_none()
                && !s.tag.chip_clearance
        })
}

fn tip(passes: &[ResolvedPass], item: PieceOrder, start: bool) -> chipwise_geom::Point3 {
    let samples = &passes[item.index].samples;
    samples[if start != item.reversed {
        0
    } else {
        samples.len() - 1
    }]
    .tip
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ends {
    Given,
    /// Project both neighbours onto free loops, keeping mandatory seams.
    Neighbours(usize),
    /// A different authorized attachment can clear a blocked departure.
    Station(usize, usize),
}

#[derive(Clone, PartialEq, Eq)]
struct Proposal {
    steps: Vec<PieceOrder>,
    ends: Ends,
    /// Resolve the exposed ends independently, through the clearance
    /// surface. The linker must still prove the complete connector.
    withdraw: Option<usize>,
}

impl Proposal {
    fn route(
        &self,
        passes: &[ResolvedPass],
        options: &LinkOptions,
        recovering: bool,
        limit: usize,
    ) -> Route<'_> {
        let mut trial = Route::new(&self.steps);
        trial.withdraw = self.withdraw;
        trial.position(passes, options);
        for (i, item) in self.steps.iter().enumerate() {
            if !item.movable_start() || item.reversed {
                continue;
            }
            let pass = &passes[item.index];
            let rotated = match self.ends {
                Ends::Neighbours(focus) if i.abs_diff(focus) <= 1 => seam::preferred(
                    pass,
                    i.checked_sub(1).map(|k| tip(passes, self.steps[k], false)),
                    self.steps.get(i + 1).map(|&next| tip(passes, next, true)),
                ),
                Ends::Station(id, n) if id == item.index && recovering => {
                    seam::recovery_stations(pass, limit).nth(n)
                }
                Ends::Station(id, n) if id == item.index => seam::alternatives(pass).nth(n),
                _ => None,
            };
            if rotated.is_some() {
                // A preferred point ranks reachable alternatives. Only the
                // strategy's fixed-start contract can prohibit relocation.
                trial.seams.retain(|(id, _)| *id != item.index);
                trial.seams.push((item.index, rotated));
            }
        }
        trial
    }
}

/// Only a declared choice can move. Descending levels, the current
/// connected region, separate sections and the order of interrupted
/// pieces are independent of distance. Prepared attachments bind both
/// endpoints even when one visit later fails.
struct Domain<'a> {
    schedule: &'a Schedule<'a>,
    exchange: bool,
    rings: bool,
    mutable: Vec<bool>,
    groups: Vec<usize>,
    reverse: Vec<bool>,
    directed: Vec<bool>,
}

impl<'a> Domain<'a> {
    fn new(
        schedule: &'a Schedule<'a>,
        options: &LinkOptions,
        regions: &mut order::Regions,
    ) -> Self {
        let settings = &options.schedule;
        let exchange = matches!(
            settings.ordering,
            OrderingMode::ShortestLink | OrderingMode::ByRegion
        ) && settings.winding_balance.is_none();
        let pinned: std::collections::BTreeSet<_> = schedule
            .passes
            .iter()
            .filter_map(|p| p.info.finish_link.map(|l| l.from))
            .collect();
        let mutable: Vec<_> = schedule
            .passes
            .iter()
            .map(|p| !pinned.contains(&p.info.id) && free(p))
            .collect();
        let groups = (0..mutable.len())
            .map(|i| {
                if settings.ordering == OrderingMode::ByRegion {
                    regions.root(i)
                } else {
                    0
                }
            })
            .collect();
        let reverse = (0..mutable.len())
            .map(|i| mutable[i] && schedule.reversible[i])
            .collect();
        let mut directed = vec![false; mutable.len()];
        for p in &schedule.steps {
            directed[p.index] = p.reversed;
        }
        Self {
            directed,
            schedule,
            exchange,
            rings: settings.winding_balance.is_some(),
            mutable,
            groups,
            reverse,
        }
    }
    fn adjacent(&self, a: usize, b: usize) -> bool {
        let x = &self.schedule.passes[a].info;
        let y = &self.schedule.passes[b].info;
        self.exchange
            && self.mutable[a]
            && self.mutable[b]
            && self.groups[a] == self.groups[b]
            && x.depth == y.depth
            && x.section == y.section
    }
    fn eligible(
        &self,
        p: &Proposal,
        check: impl Fn() -> Result<(), PlanError>,
    ) -> Result<bool, PlanError> {
        self.schedule.obligations.accepts(
            &p.steps,
            |step| self.reverse[step.index] || self.directed[step.index] == step.reversed,
            |_, _| true,
            check,
        )
    }
}

/// Explore deviations at actual broken connections first. The guide distance
/// is only an ordering hint within a frontier. No estimated edge can win.
fn successors(
    domain: &Domain<'_>,
    base: &Proposal,
    priority: &[usize],
    machine: bool,
    probes: &mut usize,
    check: &impl Fn() -> Result<(), PlanError>,
) -> Result<Vec<Proposal>, PlanError> {
    let mut next = Vec::new();
    let passes = domain.schedule.passes;
    let mut offer = |p: Proposal| -> Result<(), PlanError> {
        if *probes > 0 && next.len() < TRIALS * 2 {
            *probes -= 1;
            if p != *base && !next.contains(&p) && domain.eligible(&p, check)? {
                next.push(p);
            }
        }
        Ok(())
    };
    let steps = &base.steps;
    // A stack of balanced reversible rings has two senses. Flipping just
    // one may concatenate two turns in the same direction. Only lowering
    // can say which sequence has a continuation on this machine.
    if machine && domain.rings && steps.iter().all(|s| domain.reverse[s.index]) {
        let mut inverse = base.clone();
        for item in &mut inverse.steps {
            item.reversed = !item.reversed;
        }
        offer(inverse)?;
    }
    let movable = steps.iter().any(|s| s.movable_start() && !s.reversed);
    if movable {
        offer(Proposal {
            ends: Ends::Neighbours(priority[0]),
            ..base.clone()
        })?;
    }
    for &i in priority {
        check()?;
        if i >= steps.len() {
            continue;
        }
        let item = steps[i];
        if !domain.rings && domain.reverse[item.index] {
            let mut child = base.clone();
            child.steps[i].reversed = !item.reversed;
            offer(child)?;
        }
        if item.movable_start() && !item.reversed {
            offer(Proposal {
                ends: Ends::Station(item.index, 0),
                ..base.clone()
            })?;
        }
        if machine && i > 0 && domain.mutable[item.index] && domain.mutable[steps[i - 1].index] {
            offer(Proposal {
                withdraw: Some(item.index),
                ..base.clone()
            })?;
        }
        let mut choices = Vec::new();
        for j in i + 1..steps.len().min(i + WINDOW) {
            let other = steps[j];
            if !domain.adjacent(item.index, other.index) {
                break;
            }
            let gap = |step| {
                if i == 0 {
                    0.
                } else {
                    tip(passes, steps[i - 1], false).distance(tip(passes, step, true))
                }
            };
            choices.push((gap(other), j, other));
            if domain.reverse[other.index] {
                let flipped = PieceOrder {
                    reversed: !other.reversed,
                    ..other
                };
                choices.push((gap(flipped), j, flipped));
            }
        }
        // Try deferring a blocked occurrence until the remaining peers
        // have changed the stock. Only the graph can authorize the move.
        if let Some((_, j, _)) = choices.last()
            && *j > i + 1
        {
            let mut child = base.clone();
            child.steps[i..=*j].rotate_left(1);
            offer(child)?;
        }
        choices.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Leave room for proposals at both boundaries on a machine retry.
        let width = if machine { 2 } else { TRIALS };
        for (_, j, other) in choices.into_iter().take(width) {
            let mut child = base.clone();
            child.steps[i..=j].rotate_right(1);
            child.steps[i] = other;
            if movable
                && child.ends == Ends::Given
                && (other.movable_start() || item.movable_start())
            {
                offer(Proposal {
                    ends: Ends::Neighbours(i),
                    ..child.clone()
                })?;
            }
            offer(child)?;
        }
    }
    if movable {
        for n in 1..TRIALS {
            for item in steps
                .iter()
                .filter(|s| s.movable_start() && !s.reversed)
                .take(TRIALS)
            {
                offer(Proposal {
                    ends: Ends::Station(item.index, n),
                    ..base.clone()
                })?;
            }
        }
    }
    Ok(next)
}

fn retryable(error: &PlanError) -> bool {
    recovery::obstruction(error) || error.kind.is_finish_stock_refusal()
}

/// Return the ordinary candidate on a tie or when the search cannot improve
/// it. Each candidate must close, retain every delivered source interval
/// and owe no clearance finding. Additional work wins before preferences.
pub(super) fn select(
    schedule: &Schedule<'_>,
    regions: &mut order::Regions,
    options: &LinkOptions,
    ordinary: Result<LinkOutcome, PlanError>,
    measured: Option<Cost>,
    check: impl Fn() -> Result<(), PlanError>,
    mut link: impl FnMut(&Route<'_>) -> Result<LinkOutcome, PlanError>,
) -> Result<LinkOutcome, PlanError> {
    let n = schedule.steps.len();
    if n == 0
        || options.runtime.entry_probe.is_some()
        || ordinary.as_ref().is_err_and(|e| !retryable(e))
    {
        return ordinary;
    }
    let machine = options.runtime.route_rank > 0;
    let can_move = schedule.steps.iter().any(|s| s.movable_start());
    let can_order = matches!(
        options.schedule.ordering,
        OrderingMode::ShortestLink | OrderingMode::ByRegion
    );
    let chords = schedule
        .passes
        .iter()
        .map(|p| p.samples.len() - 1)
        .sum::<usize>();
    let limit = TRIALS
        .min(VISITS / n)
        .min(CHORDS / chords.max(1))
        .max(if machine {
            options.runtime.route_rank.min(TRIALS)
        } else {
            1
        });
    if let Some(receipt) = &options.runtime.route_receipt {
        let can_retry = can_move
            || schedule.reversible.iter().any(|&r| r)
            || (n > 1
                && (can_order || !options.transfers.full_retract_between_pieces)
                && schedule
                    .steps
                    .windows(2)
                    .any(|pair| pair.iter().all(|s| free(&schedule.passes[s.index]))));
        if can_retry {
            receipt.offer();
        }
    }
    if !machine && !can_move && !can_order {
        return ordinary;
    }
    // Never replace an uncertified preview or a partially trimmed visit
    // with another path on the strength of a cost comparison.
    if ordinary.as_ref().is_ok_and(|p| !p.2.is_empty()) {
        return ordinary;
    }
    let mut priority = vec![];
    let mut seen = vec![false; n];
    if let Ok((_, r, _)) = &ordinary {
        for p in &r.pieces {
            if p.piece_index >= n {
                return ordinary;
            }
            seen[p.piece_index] = true;
        }
        for (pos, s) in schedule.steps.iter().enumerate() {
            if !seen[s.index] {
                priority.push(pos);
            }
        }
        // Prioritize actual failures, even after thousands of ordinary
        // visits. A requested retract is not itself a broken connection.
        let mut positions = vec![0; n];
        for (pos, step) in schedule.steps.iter().enumerate() {
            positions[step.index] = pos;
        }
        for gap in r.omitted.iter().filter_map(|o| o.interval) {
            if let Some(&pos) = positions.get(gap.piece_index) {
                priority.push(pos);
            }
        }
        for (i, p) in r.pieces.iter().enumerate() {
            if (i > 0 && p.starts_run() && !options.transfers.full_retract_between_pieces)
                || (i == 0 && can_move && p.entry.is_some_and(|e| e != EntrySelection::Air))
                || p.lead_in_blocked.is_some()
                || p.lead_out_blocked.is_some()
            {
                priority.push(positions[p.piece_index]);
            }
        }
        if priority.is_empty()
            && !machine
            && (n < 2 || (!can_move && !schedule.reversible.iter().any(|x| *x)))
        {
            return ordinary;
        }
    } else if let Err(error) = &ordinary
        && let Some(at) = error.location
    {
        // On a hard refusal there is no published report. The witness
        // names a search neighbourhood only, never permission to move.
        if let Some((pos, _)) = schedule.steps.iter().enumerate().min_by(|(_, a), (_, b)| {
            let d = |s: &PieceOrder| tip(schedule.passes, *s, true).distance_squared(at);
            d(a).total_cmp(&d(b))
        }) {
            priority.push(pos);
        }
    }
    let domain = Domain::new(schedule, options, regions);
    let seed = Proposal {
        steps: schedule.steps.clone(),
        ends: Ends::Given,
        withdraw: None,
    };
    let mut pending = std::collections::VecDeque::new();
    let mut explored = Vec::new();
    let mut probes = PROBES.min(16 * limit);
    let mut winners = Winners {
        rank: options.runtime.route_rank.min(TRIALS),
        paths: Vec::new(),
    };
    if machine {
        // The linker can check internal connections. The setup approach
        // and departure become known only when the entire program lowers.
        // Include the first and last visits and their adjacent transfer
        // before filling the frontier with internal changes.
        for i in [n.saturating_sub(2), n - 1, 0] {
            priority.retain(|&p| p != i);
            priority.insert(0, i);
        }
    }
    priority.truncate(TRIALS * 2);
    for i in 0..n.min(TRIALS * 2) {
        if !priority.contains(&i) {
            priority.push(i);
        }
    }
    let mut original = ordinary;
    let full = original
        .as_ref()
        .is_ok_and(|p| p.1.pieces.len() == n && p.1.omitted.is_empty());
    let mut best = if let Ok(outcome) = &original {
        let givens = Route::new(&schedule.steps);
        let measure =
            measured.or_else(|| Cost::measure(schedule.passes, &givens, options, outcome));
        if full && measure.is_none() {
            return original;
        }
        measure
    } else {
        None
    };
    // A sequence of independent arrival refusals has no complete
    // one-change neighbour to rank. Resolve these choices together in
    // one chronological replay. A successful ordinary route pays nothing.
    let directions: Vec<bool> = if !full && !domain.rings {
        schedule
            .passes
            .iter()
            .enumerate()
            .map(|(i, p)| domain.reverse[i] && p.samples[0].tip != p.samples.last().unwrap().tip)
            .collect()
    } else {
        Vec::new()
    };
    let repair = directions.iter().any(|&allowed| allowed);
    // Source order within each interchangeable group is a cheap,
    // reproducible control when greedy links strand part of a pass.
    if domain.exchange && best.as_ref().is_some_and(|c| !c.gaps.complete()) {
        let mut source = seed.clone();
        for group in source
            .steps
            .chunk_by_mut(|a, b| domain.adjacent(a.index, b.index))
        {
            check()?;
            group.sort_unstable_by_key(|s| s.index);
        }
        if source != seed && domain.eligible(&source, &check)? {
            pending.push_back(source);
        }
    }
    if repair {
        pending.push_back(seed.clone());
    } else {
        explored.push(seed.clone());
    }
    pending.extend(successors(
        &domain,
        &seed,
        &priority,
        machine,
        &mut probes,
        &check,
    )?);
    let mut trials = 0;
    while trials < limit {
        let Some(p) = pending.pop_front() else { break };
        if explored.contains(&p) {
            continue;
        }
        check()?;
        let mut route = p.route(schedule.passes, options, !full, limit);
        route.directions = &directions;
        route.changed.extend(
            p.steps
                .iter()
                .filter(|s| domain.reverse[s.index] && domain.directed[s.index] != s.reversed)
                .map(|s| s.index),
        );
        // A station that the source cannot represent creates no new choice.
        if p.ends != Ends::Given && !route.seams.iter().any(|(_, seam)| seam.is_some()) {
            continue;
        }
        trials += 1;
        explored.push(p.clone());
        let trial = match link(&route) {
            Ok(plan) => plan,
            Err(e) if retryable(&e) => continue,
            Err(e) => return Err(e),
        };
        // Register the actual choices, then audit those directed strokes
        // and use them as the parent for later proposals.
        let mut repaired;
        let realized = if repair {
            let mut actual = vec![None; n];
            for r in &trial.1.pieces {
                if route.can_turn(r.piece_index) {
                    actual[r.piece_index] = Some(r.reversed);
                }
            }
            repaired = p.clone();
            for s in &mut repaired.steps {
                if let Some(chosen) = actual[s.index] {
                    s.reversed = chosen;
                }
            }
            if !domain.eligible(&repaired, &check)? {
                continue;
            }
            route.steps = &repaired.steps;
            &repaired
        } else {
            &p
        };
        let Some(cost) = Cost::measure(schedule.passes, &route, options, &trial) else {
            continue;
        };
        // A partial may recover additional checked source intervals,
        // never replace an unregistered preview or feed machine retries.
        if !cost.gaps.complete() && (machine || best.is_none()) {
            continue;
        }
        if original
            .as_ref()
            .is_ok_and(|original| original.0 == trial.0)
        {
            continue;
        }
        let improved = best.as_ref().is_none_or(|b| cost.better(b));
        if improved {
            // Mandatory withdrawals leave no low links to recover.
            // Once an incomplete route has all requested work, picks
            // and leads, stop before replaying it just to trim air.
            let satisfied = repair
                && !machine
                && options.transfers.full_retract_between_pieces
                && cost.gaps.complete()
                && cost.gap == 0.
                && cost.lead_fallbacks == 0;
            let prior = std::mem::replace(&mut original, Ok(trial));
            if let (Some(old_cost), Ok(old)) = (best.replace(cost), prior)
                && machine
            {
                winners.keep(old_cost, old);
            }
            if satisfied {
                break;
            }
            if trials < limit && probes > 0 {
                let children =
                    successors(&domain, realized, &priority, machine, &mut probes, &check)?;
                for child in children.into_iter().rev() {
                    pending.push_front(child);
                }
            }
        } else if machine {
            winners.keep(cost, trial);
        }
    }
    check()?;
    if let Ok((_, report, _)) = &mut original {
        report.trials = trials;
    }
    if machine && winners.paths.len() >= winners.rank {
        let mut plan = winners.paths.remove(winners.rank - 1).result;
        plan.1.trials = trials;
        return Ok(plan);
    }
    original
}
