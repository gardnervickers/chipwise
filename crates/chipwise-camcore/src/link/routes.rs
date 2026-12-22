//! Compare checked routes for a fixed set of directed cutting strokes.
//! Preferences only break ties between routes with equal coverage. A change
//! of start on a free loop can split a curve, which owes its own audit.

mod coverage;
mod search;
/// Seed the search with the supplied order and any strategy-specific
/// covers. Keep the measured cost of a positioned or reversed seed.
/// A preview is audited only after linking and cannot compete here.
pub(super) fn choose(
    schedule: &Schedule<'_>,
    regions: &mut order::Regions,
    sweeps: &[order::rows::Cover],
    positioned: Option<&[PieceOrder]>,
    options: &LinkOptions,
    preview: bool,
    check: impl Fn() -> Result<(), PlanError>,
    mut link: impl FnMut(&Route<'_>) -> Result<LinkOutcome, PlanError>,
) -> Result<LinkOutcome, PlanError> {
    let seed = seed(schedule, sweeps, positioned, options, &check, &mut link);
    let (cost, ordinary) = match seed {
        Ok((result, cost)) => (cost, Ok(result)),
        Err(e) => (None, Err(e)),
    };
    if preview {
        return ordinary;
    }
    search::select(schedule, regions, options, ordinary, cost, check, link)
}

use super::{
    Checks, LinkKind, LinkOptions, LinkOutcome,
    order::{self, PieceOrder, Schedule},
    recovery, seam,
};
use crate::pipeline::{PlanError, ResolvedPass, resolved_curve};
use chipwise_toolpath::{MoveKind, Span};

pub(super) struct Route<'a> {
    pub steps: &'a [PieceOrder],
    pub(super) withdraw: Option<usize>,
    pub(super) changed: Vec<usize>,
    // An eligible open stroke in a recovery proposal has two directions.
    // Choose at the actual incoming prefix, before accepting that stroke.
    pub(super) directions: &'a [bool],
    // None locks an already optimal seam.
    seams: Vec<(usize, Option<ResolvedPass>)>,
}

impl<'a> Route<'a> {
    fn new(steps: &'a [PieceOrder]) -> Self {
        Self {
            steps,
            withdraw: None,
            changed: vec![],
            directions: &[],
            seams: vec![],
        }
    }

    pub(super) fn can_turn(&self, index: usize) -> bool {
        self.directions.get(index).copied().unwrap_or(false)
    }

    fn position(&mut self, passes: &[ResolvedPass], options: &LinkOptions) {
        let last = self.steps.len().saturating_sub(1);
        for i in [0, last].into_iter().take(if last == 0 { 1 } else { 2 }) {
            let Some(item) = self.steps.get(i) else {
                continue;
            };
            if !item.movable_start() || item.reversed {
                continue;
            }
            let start = options.schedule.preferred_start.filter(|_| i == 0);
            let end = options.schedule.preferred_end.filter(|_| i == last);
            if start.or(end).is_some() {
                let rotated = seam::preferred(&passes[item.index], start, end);
                self.seams.push((item.index, rotated));
            }
        }
    }

    fn pass<'p>(&'p self, passes: &'p [ResolvedPass], index: usize) -> &'p ResolvedPass {
        self.seams
            .iter()
            .find(|(i, _)| *i == index)
            .and_then(|(_, p)| p.as_ref())
            .unwrap_or(&passes[index])
    }

    pub fn resolve<'p>(
        &'p self,
        checks: &Checks<'_, '_, '_>,
        passes: &'p [ResolvedPass],
        mut item: PieceOrder,
    ) -> Result<(&'p ResolvedPass, PieceOrder), PlanError> {
        if let Some((_, rotated)) = self.seams.iter().find(|(i, _)| *i == item.index) {
            item.start = if rotated.is_some() {
                order::Start::Relocated
            } else {
                order::Start::Fixed
            };
            if let Some(pass) = rotated {
                if pass.samples.len() > passes[item.index].samples.len() {
                    seam::audit(checks, pass)?;
                }
                return Ok((pass, item));
            }
        }
        Ok((&passes[item.index], item))
    }
}

/// Compare the actual transfers without introducing a feed dependency on
/// reuse. Count only complete, directed strokes with all their original tags.
#[derive(Default)]
struct Cost {
    gaps: coverage::Gaps,
    lead_fallbacks: usize,
    gap: f64,
    breaks: usize,
    plunges: usize,
    entry: f64,
    travel: f64,
}

impl super::PieceLinkReport {
    pub(super) fn starts_run(&self) -> bool {
        self.entry.is_some()
            || matches!(self.incoming, LinkKind::MinimumLift | LinkKind::FullRetract)
    }
}

impl Cost {
    fn measure(
        passes: &[ResolvedPass],
        route: &Route<'_>,
        options: &LinkOptions,
        (spans, report, findings): &LinkOutcome,
    ) -> Option<Self> {
        if !findings.is_empty() || report.pieces.is_empty() {
            return None;
        }
        let mut cost = Self::default();
        let clipped = cost.gaps.register(passes, route, report)?;
        if !cost.gaps.complete() && !options.leads.at_run_ends
            || cost.gaps.complete() != report.omitted.is_empty()
        {
            return None;
        }
        let source = |row: usize| {
            let piece = &report.pieces[row];
            if let Some(pass) = clipped.get(&row) {
                (pass, false)
            } else {
                (route.pass(passes, piece.piece_index), piece.reversed)
            }
        };
        for (pick, row, incoming) in [
            (options.schedule.preferred_start, 0, true),
            (
                options.schedule.preferred_end,
                report.pieces.len() - 1,
                false,
            ),
        ] {
            if let Some(point) = pick {
                let (pass, reversed) = source(row);
                cost.gap += point.distance(order::endpoint(pass, incoming != reversed));
            }
        }
        cost.lead_fallbacks = report
            .pieces
            .iter()
            .map(|p| {
                usize::from(p.lead_in_blocked.is_some()) + usize::from(p.lead_out_blocked.is_some())
            })
            .sum();
        let mut requested = (0..report.pieces.len()).flat_map(|row| {
            let (pass, reversed) = source(row);
            let count = pass.samples.len() - 1;
            (0..count).map(move |k| {
                let i = if reversed { count - 1 - k } else { k };
                let pair = &pass.samples[i..=i + 1];
                let curve = resolved_curve(pass, i, pair);
                let directed = if reversed { curve.reversed() } else { curve };
                let (a, b) = if reversed {
                    (pair[1].axis, pair[0].axis)
                } else {
                    (pair[0].axis, pair[1].axis)
                };
                (a, b, directed, pair[1].feed, &pair[1].tag)
            })
        });
        for item in report.pieces.iter().skip(1) {
            if item.starts_run() {
                cost.breaks += 1;
            }
        }
        for span in spans {
            match span {
                Span::ConstantAxis { axis, moves } => {
                    for movement in moves {
                        if movement.kind == MoveKind::Cut {
                            if requested.next()
                                != Some((
                                    *axis,
                                    *axis,
                                    movement.curve,
                                    movement.feed,
                                    &movement.tag,
                                ))
                            {
                                return None;
                            }
                            continue;
                        }
                        let d = movement.curve.length();
                        cost.travel += d;
                        match movement.kind {
                            MoveKind::Ramp => cost.entry += d,
                            MoveKind::Plunge => cost.plunges += 1,
                            _ => {}
                        }
                    }
                }
                Span::Cycle { .. }
                | Span::Spline {
                    kind: MoveKind::Cut,
                    ..
                } => return None,
                Span::Spline { curve, .. } => cost.travel += curve.length(),
                Span::Simultaneous { samples, .. } => {
                    for pair in samples.windows(2) {
                        let length = pair[0].tip.distance(pair[1].tip);
                        if pair[1].kind == MoveKind::Cut {
                            let (prior, axis, curve, feed, tag) = requested.next()?;
                            if prior != pair[0].axis
                                || axis != pair[1].axis
                                || pair[1].feed != feed
                                || tag != &pair[1].tag
                                || curve
                                    != (chipwise_geom::Curve3::Line {
                                        from: pair[0].tip,
                                        to: pair[1].tip,
                                    })
                            {
                                return None;
                            }
                        } else {
                            cost.travel += length;
                        }
                    }
                }
                Span::Reposition { from, to, .. } => {
                    cost.travel += from.tip.distance(to.tip);
                }
                _ => {}
            }
        }
        requested.next().is_none().then_some(cost)
    }

    fn better(&self, other: &Self) -> bool {
        if self.gaps != other.gaps {
            // Strict containment wins. Incomparable coverage cannot
            // displace the incumbent regardless of travel or lead cost.
            return self.gaps.preserves(&other.gaps);
        }
        self.gap
            .total_cmp(&other.gap)
            .then(self.lead_fallbacks.cmp(&other.lead_fallbacks))
            .then(self.breaks.cmp(&other.breaks))
            .then(self.plunges.cmp(&other.plunges))
            .then(self.entry.total_cmp(&other.entry))
            .then(self.travel.total_cmp(&other.travel))
            .is_lt()
    }
}

/// Two raster covers, a placement proposal, and the ordinary precedence
/// schedule. Every proposal starts with the same stock and cut history.
fn seed(
    schedule: &Schedule<'_>,
    sweeps: &[order::rows::Cover],
    positioned: Option<&[PieceOrder]>,
    options: &LinkOptions,
    check: impl Fn() -> Result<(), PlanError>,
    mut link: impl FnMut(&Route<'_>) -> Result<LinkOutcome, PlanError>,
) -> Result<(LinkOutcome, Option<Cost>), PlanError> {
    let ordinary = schedule.steps.as_slice();
    let passes = schedule.passes;
    let picks = options.runtime.entry_probe.is_none()
        && options
            .schedule
            .preferred_start
            .or(options.schedule.preferred_end)
            .is_some();
    let mut proposals = vec![];
    if picks {
        let mut picked = Route::new(positioned.unwrap_or(ordinary));
        picked.position(passes, options);
        if !picked.seams.is_empty() || positioned.is_some() {
            proposals.push(picked);
        }
    }
    let mut reached = [None, None];
    let retry_rows =
        !sweeps.is_empty() && options.leads.at_run_ends && options.schedule.allow_reverse;
    let blend = options.leads.at_run_ends && sweeps.len() == 2;
    for cover in sweeps {
        let steps = &cover.steps;
        if steps != ordinary && !proposals.iter().any(|r| r.steps == steps) {
            proposals.push(Route::new(steps));
        }
    }
    let mut best: Option<(Cost, LinkOutcome)> = None;
    let remember =
        |steps: &[PieceOrder], plan: &LinkOutcome, reached: &mut [Option<Vec<bool>>; 2]| {
            if (blend || retry_rows)
                && let Some(i) = sweeps.iter().position(|cover| cover.steps == steps)
            {
                let mut did_cut = vec![false; steps.len()];
                for piece in &plan.1.pieces {
                    did_cut[piece.piece_index] = true;
                }
                reached[i] = Some(did_cut);
            }
        };
    for route in proposals {
        let candidate = match link(&route) {
            Ok(plan) => plan,
            Err(error) if recovery::obstruction(&error) => continue,
            Err(error) => return Err(error),
        };
        let Some(cost) = Cost::measure(passes, &route, options, &candidate) else {
            continue;
        };
        if !cost.gaps.complete() {
            remember(route.steps, &candidate, &mut reached);
        }
        if cost.gaps.complete()
            && cost.gap == 0.
            && cost.breaks == 0
            && cost.plunges == 0
            && cost.entry == 0.
        {
            return Ok((candidate, Some(cost)));
        }
        if best.as_ref().is_none_or(|(other, _)| cost.better(other)) {
            best = Some((cost, candidate));
        }
    }
    let baseline = Route::new(ordinary);
    match link(&baseline) {
        Ok(plan) => {
            if best.is_none() && !retry_rows {
                return Ok((plan, None));
            }
            match Cost::measure(passes, &baseline, options, &plan) {
                Some(base) => {
                    if !base.gaps.complete() {
                        remember(ordinary, &plan, &mut reached);
                    }
                    if best.as_ref().is_none_or(|(other, _)| !other.better(&base)) {
                        best = Some((base, plan));
                    }
                }
                None if best.as_ref().is_none_or(|(cost, _)| !cost.gaps.complete()) => {
                    return Ok((plan, None));
                }
                None => {}
            }
        }
        Err(error) if best.is_none() || !recovery::obstruction(&error) => return Err(error),
        _ => {}
    }
    let (mut cost, mut candidate) = best.expect("a measured route or the baseline was returned");
    // Only the order is reused. Build the new links from the original
    // stock, and compare checked coverage again before accepting them.
    let mut consider = |steps: &[PieceOrder],
                        cost: &mut Cost,
                        candidate: &mut LinkOutcome|
     -> Result<(), PlanError> {
        // The row policies may reverse whole eligible linear runs or
        // reposition already accepted directed rows. Either proposal
        // still owes every occurrence and has to respect any required order.
        let allows = |step: PieceOrder| {
            !step.movable_start()
                && (!step.reversed || retry_rows && order::rows::is_linear(&passes[step.index]))
        };
        if !schedule.accepts_rows(steps, allows, &check)? {
            return Ok(());
        }
        let trial = Route::new(steps);
        match link(&trial) {
            Ok(plan) => {
                if let Some(new) = Cost::measure(passes, &trial, options, &plan)
                    && new.better(cost)
                {
                    *cost = new;
                    *candidate = plan;
                }
            }
            Err(error) if !recovery::obstruction(&error) => return Err(error),
            _ => {}
        }
        Ok(())
    };
    if !cost.gaps.complete()
        && let Some(steps) = order::rows::combine(passes, sweeps, &reached, &check)?
    {
        consider(&steps, &mut cost, &mut candidate)?;
    }
    if retry_rows && !cost.gaps.complete() {
        for (cover, used) in sweeps.iter().zip(&reached) {
            if let Some(used) = used
                && let Some(steps) = cover.retry_from_tail(passes, used)
            {
                consider(&steps, &mut cost, &mut candidate)?;
                if cost.gaps.complete() && cost.gap == 0. {
                    break;
                }
            }
        }
    }
    // Row covers certify the strokes are independent and directed, at a
    // common depth and axis. Never reorder material-dependent operations.
    if picks
        && !sweeps.is_empty()
        && options.leads.at_run_ends
        && cost.gaps.complete()
        && cost.gap > 0.
    {
        for (gap, steps) in order::positioned_rows(passes, &candidate.1.pieces, options, &check)? {
            if gap >= cost.gap {
                break;
            }
            if positioned != Some(&steps[..]) {
                consider(&steps, &mut cost, &mut candidate)?;
            }
        }
    }
    Ok((candidate, Some(cost)))
}
