//! Independent continuous check of the tool assembly against incoming stock.
//!
//! The source of motion is the actual, tool-bound [JointMove] stream. The
//! model is nominal commanded motion in the setup frame, including all
//! intermediate joints and the gauge length. Controller-managed tool change
//! routes, blending and physical setup errors are outside this model. The
//! part, fixtures and machine still require their own checks.
//!
//! Neither the sampled stock nor the planner's approval is an input. Push
//! each span only after testing it, including the first pose. In particular,
//! a plunge cannot excuse its own shank by cutting a hole in the future.

use super::{Body, Class, Component, Context, Finding, Severity, at, code, line, span, tool_part};
use chipwise_dexel::{
    stock::inspect::Window,
    stock::proof::{Budget, Clearance, Policy, Prefix, Profile, Reason, Stats, Stop, Stroke},
    tool::Tool,
};
use chipwise_kinematics::Kinematics;
use chipwise_sim::motion::{Feed, JointMove, MoveKind, MoveSemantic};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};

#[cfg(test)]
mod tests;

/// What a continuous check established on the indicated interval.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StockOutcome {
    /// A strict material witness in the assembly, in setup mm.
    Contact([f64; 3]),
    /// The check could prove neither separation nor contact.
    Unknown(Reason),
}

/// One move requiring attention. The index identifies the actual piece
/// even when several pieces share a physical line or canonical source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StockIssue {
    /// Zero-based index into the supplied tool-bound move stream.
    pub index: usize,
    /// Closed interval of [JointMove::pose] parameters containing the issue.
    pub span: [f64; 2],
    /// Witness progress within that interval, when located. This is a
    /// decoded movement parameter, never a canonical source fraction.
    pub progress: Option<f64>,
    /// Absent if the source or the whole assembly could not be bound.
    pub component: Option<Component>,
    /// A proved contact or the reason for uncertainty.
    pub outcome: StockOutcome,
}

/// Continuous stock evidence, independent of pitch and of sampled contacts.
/// Counts classify moves, with contact taking priority over uncertainty on
/// the same move. No gap or stock amount is implied by an absence of issues.
#[derive(Clone, Debug, Default)]
pub struct StockAudit {
    /// Number of moves processed before any source or resource failure.
    pub checked: usize,
    /// Moves cleared using an exact return or withdrawal certificate.
    pub retraces: usize,
    /// Axial feed links landing on a proved floor without fresh penetration.
    pub landings: usize,
    /// Level feed links entirely covered by earlier matching floor cuts.
    pub level_feeds: usize,
    /// Explicit oblique fed retracts proved against the original solid and an earlier cut.
    pub withdrawals: usize,
    /// Moves with at least one strict interior contact.
    pub contacts: usize,
    /// Moves left unsettled, including any unprocessed suffix.
    pub unresolved: usize,
    /// First representative per affected move up to the diagnostic cap.
    /// Reserve space for the first contact and first unresolved move.
    pub issues: Vec<StockIssue>,
    /// Source unavailable, interrupted history or terminal resource limit.
    pub stopped: Option<Reason>,
    /// Work and prefix storage charged when producing this evidence.
    /// Reusing the result does not repeat that work.
    pub stats: Stats,
}

const MAX_ISSUES: usize = 256;
const AUDIT_WORK: usize = 64 << 20;
const AUDIT_BYTES: usize = 64 << 20;
// Share this allowance across all queries on the same move, including
// both halves of every recursively refined interval. Cut history and
// profile construction have their own charges in the full audit budget.
const MOVE_WORK: usize = AUDIT_WORK / 64;

struct UnknownGroup {
    first: usize,
    last: usize,
    count: usize,
    runs: usize,
    reason: Reason,
    mixed: bool,
}

impl UnknownGroup {
    fn detail(&self, component: Option<Component>, omitted: usize) -> String {
        let why = match self.reason {
            Reason::History => "missing stock or motion history",
            Reason::Unsupported => "unsupported motion or geometry",
            Reason::Boundary => "possible boundary contact",
            Reason::Contact => "possible noncutting contact",
            Reason::Numeric => "numerical limits",
            Reason::Precision => "insufficient input precision",
            Reason::Work => "work limit",
            Reason::Memory => "memory limit",
        };
        let first = self.first + 1;
        if self.count == 1 && omitted == 0 {
            return format!("Continuous stock clearance unresolved on move {first} ({why})");
        }
        let part = match component {
            Some(Component::Cutter) => "cutter ",
            Some(Component::Shank) => "shank ",
            Some(Component::Holder) => "holder ",
            None => "",
        };
        let (count, runs) = (self.count, self.runs);
        let moves = if count == 1 { "move" } else { "moves" };
        let mut detail = format!("{count} {moves} with recorded unresolved {part}clearance");
        if runs > 1 {
            detail.push_str(&format!(" across {runs} separate runs"));
        }
        detail.push_str(&format!(". First is move {first} ({why})"));
        if self.mixed {
            detail.push_str(". Other moves have different causes");
        }
        if omitted > 0 {
            detail.push_str(&format!(
                ". {omitted} other unresolved moves in this setup have no individual detail"
            ));
        }
        detail
    }
}

impl StockAudit {
    /// True only when every move checked, including any retraces, cleared
    /// nominal continuous stock. This is not release evidence on its own.
    pub fn is_clear(&self) -> bool {
        self.checked > 0 && self.stopped.is_none() && self.contacts == 0 && self.unresolved == 0
    }

    /// An unavailable history cannot certify the first move or any later one.
    pub fn unavailable(count: usize, reason: Reason) -> Self {
        let mut result = Self::default();
        result.stop(count, reason);
        result
    }

    fn stop(&mut self, count: usize, reason: Reason) {
        self.stopped = Some(reason);
        if self.checked < count {
            self.record(StockIssue {
                index: self.checked,
                span: [0., 1.],
                component: None,
                progress: None,
                outcome: StockOutcome::Unknown(reason),
            });
            self.unresolved += count - self.checked - 1;
        }
    }

    fn record(&mut self, issue: StockIssue) {
        let first = match issue.outcome {
            StockOutcome::Contact(_) => {
                self.contacts += 1;
                self.contacts == 1
            }
            StockOutcome::Unknown(_) => {
                self.unresolved += 1;
                self.unresolved == 1
            }
        };
        if first || self.issues.len() < MAX_ISSUES - 1 {
            self.issues.push(issue);
        }
    }

    /// Add continuous findings without displacing a finer located sampled
    /// report of the same contact. Group recorded uncertainty by operation
    /// and component, with its first interval as the review target.
    pub fn extend_findings(
        &self,
        moves: &[JointMove],
        context: &Context<'_>,
        findings: &mut Vec<Finding>,
    ) {
        let mut groups = BTreeMap::new();
        let mut unrepresented = self.unresolved;
        for issue in &self.issues {
            let (Some(m), StockOutcome::Unknown(reason)) = (moves.get(issue.index), issue.outcome)
            else {
                continue;
            };
            unrepresented = unrepresented.saturating_sub(1);
            let group = groups
                .entry((m.op, issue.component))
                .or_insert(UnknownGroup {
                    first: issue.index,
                    last: issue.index,
                    count: 0,
                    runs: 1,
                    reason,
                    mixed: false,
                });
            group.runs += usize::from(issue.index > group.last.saturating_add(1));
            group.last = issue.index;
            group.count += 1;
            group.mixed |= reason != group.reason;
        }
        for issue in &self.issues {
            let Some(m) = moves.get(issue.index) else {
                continue;
            };
            let part = issue.component.map(tool_part);
            let op = context.op(m.op);
            let (mut finding, location) = match issue.outcome {
                StockOutcome::Contact(point) => {
                    if findings.iter().any(|f| {
                        f.class == Class::Collision
                            && f.body == Some(Body::Stock)
                            && f.op == op
                            && f.line == line(m.line)
                            && f.source == span(m.source)
                            && f.tool_part == part
                            && f.t.is_some_and(|t| m.t0 <= t && t <= m.t1)
                    }) {
                        continue;
                    }
                    let code = match issue.component {
                        Some(Component::Cutter) if m.kind != MoveKind::Rapid => {
                            code::NONCUTTING_FEED_INTO_STOCK
                        }
                        Some(Component::Cutter) if m.has_rotary_motion() => {
                            code::ROTARY_RAPID_INTO_STOCK
                        }
                        Some(Component::Cutter) => code::RAPID_INTO_STOCK,
                        _ => code::TOOL_CONTACT,
                    };
                    (
                        context.finding(code, Class::Collision, Severity::Error),
                        at(point),
                    )
                }
                StockOutcome::Unknown(_) => {
                    let group = &groups[&(m.op, issue.component)];
                    if group.first != issue.index {
                        continue;
                    }
                    let mut finding =
                        context.finding(code::STOCK_UNCERTAIN, Class::Inconclusive, Severity::Note);
                    finding.detail =
                        Some(group.detail(issue.component, std::mem::take(&mut unrepresented)));
                    (finding, None)
                }
            };
            finding.op = op;
            finding.at = location;
            finding.line = line(m.line);
            finding.source = span(m.source);
            // Locate a strict witness through its own clock. An unresolved
            // interval is located at the start of the region to inspect.
            let time = m.time_at(issue.progress.unwrap_or(issue.span[0]));
            finding.t = time.is_finite().then_some(time);
            finding.tool_part = part;
            finding.body = Some(Body::Stock);
            findings.push(finding);
        }
    }
}

/// Check a tool-bound stream against the supplied starting stock. A missing
/// component or incomplete history is not a clear sweep. Errors yield no
/// evidence. The incoming prefix is never modified in place by the caller.
pub fn verify_stock_motion(
    incoming: Prefix,
    machine: &dyn Kinematics,
    moves: &[JointMove],
    tools: &[Tool],
    canceled: &AtomicBool,
) -> Result<StockAudit, Stop> {
    verify_and_advance(incoming, machine, moves, tools, canceled).map(|(audit, _)| audit)
}

/// Like [verify_stock_motion], retaining the complete resulting prefix for
/// a subsequent setup. There is no successor after a truncated check.
pub fn verify_and_advance(
    incoming: Prefix,
    machine: &dyn Kinematics,
    moves: &[JointMove],
    tools: &[Tool],
    canceled: &AtomicBool,
) -> Result<(StockAudit, Option<Prefix>), Stop> {
    let cancel = || canceled.load(Ordering::Relaxed);
    let mut budget = Budget::new(AUDIT_WORK, AUDIT_BYTES, &cancel);
    let mut audit = StockAudit::default();
    let mut walker = Walker {
        machine,
        prefix: incoming,
        budget: &mut budget,
        checking: Some(&cancel),
        target: 0.02,
    };
    let result = walker.run(moves, tools, 1., &mut audit);
    if cancel() {
        return Err(Stop::Canceled);
    }
    audit.stats = walker.budget.stats();
    match result {
        Ok(()) => Ok((audit, Some(walker.prefix))),
        Err(Stop::Unknown(reason)) => {
            audit.stop(moves.len(), reason);
            Ok((audit, None))
        }
        Err(stop) => Err(stop),
    }
}

/// Append the supplied motion for inspection. The final move contributes
/// its closed interval from zero through `last_fraction`; zero contributes
/// its starting pose. Omit that move entirely for a before-move cursor.
/// `chord_target_mm` controls subdivision only. The actual displacement
/// bound is always carried, even at the subdivision limit.
pub fn append_motion(
    incoming: Prefix,
    machine: &dyn Kinematics,
    moves: &[JointMove],
    tools: &[Tool],
    last_fraction: f64,
    chord_target_mm: f64,
    budget: &mut Budget<'_>,
) -> Result<Prefix, Stop> {
    append(
        incoming,
        machine,
        moves,
        tools,
        last_fraction,
        chord_target_mm,
        budget,
    )
}

/// Like [append_motion], but retain only evidence for a fixed measurement.
/// The restricted index has no path to clearance checks or a full prefix.
pub fn append_window<'a>(
    incoming: Window<'a>,
    machine: &dyn Kinematics,
    moves: &[JointMove],
    tools: &[Tool],
    last_fraction: f64,
    chord_target_mm: f64,
    budget: &mut Budget<'_>,
) -> Result<Window<'a>, Stop> {
    append(
        incoming,
        machine,
        moves,
        tools,
        last_fraction,
        chord_target_mm,
        budget,
    )
}

trait Destination {
    fn push(&mut self, stroke: Stroke, budget: &mut Budget<'_>) -> Result<(), Stop>;
    fn for_audit(&self) -> Result<&Prefix, Stop>;
}

impl Destination for Prefix {
    fn push(&mut self, stroke: Stroke, budget: &mut Budget<'_>) -> Result<(), Stop> {
        Prefix::push(self, stroke, budget)
    }

    fn for_audit(&self) -> Result<&Prefix, Stop> {
        Ok(self)
    }
}

impl Destination for Window<'_> {
    fn push(&mut self, stroke: Stroke, budget: &mut Budget<'_>) -> Result<(), Stop> {
        Window::push(self, stroke, budget)
    }

    fn for_audit(&self) -> Result<&Prefix, Stop> {
        Err(Stop::Invalid)
    }
}

fn append<S: Destination>(
    incoming: S,
    machine: &dyn Kinematics,
    moves: &[JointMove],
    tools: &[Tool],
    last_fraction: f64,
    chord_target_mm: f64,
    budget: &mut Budget<'_>,
) -> Result<S, Stop> {
    if !(0.0..=1.0).contains(&last_fraction)
        || !chord_target_mm.is_finite()
        || chord_target_mm <= 0.
    {
        return Err(Stop::Invalid);
    }
    let mut walker = Walker {
        machine,
        prefix: incoming,
        budget,
        checking: None,
        target: chord_target_mm,
    };
    walker.run(moves, tools, last_fraction, &mut StockAudit::default())?;
    Ok(walker.prefix)
}

struct Walker<'a, 'b, S> {
    machine: &'a dyn Kinematics,
    prefix: S,
    budget: &'a mut Budget<'b>,
    checking: Option<&'a dyn Fn() -> bool>,
    target: f64,
}

#[derive(Default)]
struct Outcome {
    machine_rise: Option<f64>,
    drill_return: bool,
    issue: Option<StockIssue>,
    relation: Option<Relation>,
    work: usize,
}

impl Outcome {
    fn query<T>(
        &mut self,
        audit: &mut Budget<'_>,
        canceled: &dyn Fn() -> bool,
        limit: usize,
        check: impl FnOnce(&mut Budget<'_>) -> Result<T, Stop>,
    ) -> Result<T, Stop> {
        let stats = audit.stats();
        let work = limit
            .min(MOVE_WORK - self.work)
            .min(AUDIT_WORK - stats.work);
        let mut local = Budget::new(work, (1 << 20).min(AUDIT_BYTES - stats.bytes), canceled);
        let result = check(&mut local);
        let spent = local.stats();
        self.work += spent.work;
        audit.charge(spent.work)?;
        audit.reserve(spent.peak_bytes)?;
        audit.release(spent.peak_bytes);
        result
    }
}

enum Relation {
    Withdrawal,
    Retrace,
    Landing,
    LevelFeed,
}

impl<S: Destination> Walker<'_, '_, S> {
    fn run(
        &mut self,
        moves: &[JointMove],
        tools: &[Tool],
        last: f64,
        audit: &mut StockAudit,
    ) -> Result<(), Stop> {
        self.budget.charge(1)?;
        let mut current = None;
        let mut drilling = false;
        for (index, m) in moves.iter().enumerate() {
            self.budget.charge(1)?;
            if !m.supports_continuous_inspection(self.machine) {
                return Err(Stop::Unknown(Reason::Unsupported));
            }
            let id = m.tool.ok_or(Stop::Unknown(Reason::History))?;
            let binding = (id, m.gauge_length.to_bits(), m.controller_compensated);
            if !matches!(&current, Some((key, _)) if *key == binding) {
                let tool = tools.get(id).ok_or(Stop::Invalid)?;
                let mut profile = Profile::new_in(tool, self.budget)?.with_gauge(m.gauge_length)?;
                if m.controller_compensated {
                    use sha2::{Digest, Sha256};
                    profile = profile
                        .with_domain(Sha256::digest(b"replay/controller-compensated/v1").into());
                }
                current = Some((binding, profile));
            }
            let profile = &current.as_ref().expect("bound tool").1;
            let end = if index + 1 == moves.len() { last } else { 1. };
            let mut outcome = Outcome::default();
            // A decoded cutting endpoint and the next lift must share
            // the actual lower station. Never infer that match from
            // rounded part-frame coordinates. The prefix still checks
            // the exact cutting pose and the rest of the assembly.
            if self.checking.is_some() && !m.controller_compensated {
                let fixed = m.is_constant_axis_linear();
                if let Some(prior) = index.checked_sub(1).map(|i| &moves[i])
                    && !prior.controller_compensated
                    && prior.interp == m.interp
                    && prior.to == m.from
                    && prior.gauge_length.to_bits() == m.gauge_length.to_bits()
                    && prior.tool == m.tool
                {
                    if m.semantic == Some(MoveSemantic::Retract) && !prior.is_non_cutting() {
                        outcome.machine_rise = m.axial_machine_rise(self.machine);
                    }
                    // Chip clearance is also used by other strategies.
                    // Only enable the drill policy on uninterrupted
                    // returns and re-entries after this operation's plunge.
                    outcome.drill_return = drilling
                        && fixed
                        && m.chip_clearance
                        && prior.op == m.op
                        && matches!(
                            m.semantic,
                            Some(MoveSemantic::Rapid | MoveSemantic::Retract)
                        );
                }
                drilling = outcome.drill_return
                    || (fixed
                        && m.kind == MoveKind::Linear
                        && m.semantic == Some(MoveSemantic::Plunge));
            } else {
                drilling = false;
            }
            let result = self
                .interval(m, profile, [0., end], 0, &mut outcome)
                .and_then(|()| {
                    // The closed endpoint is exact even when a chord enclosing
                    // the interior was not. Retain that pose separately so an
                    // axial withdrawal can start there, never on a nearby chord.
                    if !m.is_non_cutting() && !m.is_constant_axis_linear() && end > 0. {
                        let from = m.pose(self.machine, end);
                        self.prefix.push(
                            Stroke {
                                from,
                                end: from.tip,
                                error: 0.,
                                cutting: true,
                                profile: profile.clone(),
                            },
                            self.budget,
                        )?;
                    }
                    Ok(())
                });
            // A later exhausted interval cannot erase a strict witness
            // already obtained on this move. The successor is still lost.
            if let Err(stop) = result {
                if let Some(issue) = outcome.issue
                    && matches!(issue.outcome, StockOutcome::Contact(_))
                {
                    audit.record(StockIssue { index, ..issue });
                    audit.checked += 1;
                }
                return Err(stop);
            }
            if let Some(issue) = outcome.issue {
                audit.record(StockIssue { index, ..issue });
            } else if let Some(relation) = outcome.relation {
                match relation {
                    Relation::Retrace => audit.retraces += 1,
                    Relation::Withdrawal => audit.withdrawals += 1,
                    Relation::Landing => audit.landings += 1,
                    Relation::LevelFeed => audit.level_feeds += 1,
                }
            }
            audit.checked += 1;
        }
        Ok(())
    }

    fn interval(
        &mut self,
        m: &JointMove,
        profile: &Profile,
        span: [f64; 2],
        depth: u8,
        outcome: &mut Outcome,
    ) -> Result<(), Stop> {
        self.budget.charge(1)?;
        let [a, b] = span;
        let error = m
            .inspection_chord_error(self.machine, 0., span)
            .ok_or(Stop::Unknown(Reason::Unsupported))?;
        let angle = m
            .inspection_rotation(self.machine, span)
            .ok_or(Stop::Unknown(Reason::Unsupported))?;
        // For a product of rotations with constant angular velocities,
        // differentiating twice bounds the axis curvature by the square
        // of the sum of their absolute angular rates. The interpolation
        // remainder is thus at most z times angle squared over eight.
        let ball = profile
            .ball()
            .map(|(z, _)| (z.abs() * ((angle * angle).next_up() / 8.).min(2.)).next_up());
        let refinement = error + ball.unwrap_or_else(|| angle * profile.cutting_reach());
        let mid = a.midpoint(b);
        let split = depth < 16 && a < mid && mid < b;
        let halves = |this: &mut Self, outcome: &mut Outcome| {
            this.interval(m, profile, [a, mid], depth + 1, outcome)?;
            this.interval(m, profile, [mid, b], depth + 1, outcome)
        };
        // Cutting spans supply future definite removal. Non-cutting sweeps
        // only need refinement where their coarse enclosure fails to clear.
        let cutting = !m.is_non_cutting();
        if split && (cutting || self.checking.is_none()) && refinement > self.target {
            return halves(self, outcome);
        }
        let end = m.pose(self.machine, b);
        let mut moving = profile.clone().with_angle(angle)?;
        if let Some(offset_error) = ball
            && angle > 0.
        {
            moving = moving.with_ball_chord(end.axis, offset_error)?;
        }
        let stroke = Stroke {
            from: m.pose(self.machine, a),
            end: end.tip,
            profile: moving,
            error,
            cutting,
        };
        if let Some(canceled) = self.checking {
            let prefix = self.prefix.for_audit()?;
            let linear_feed = m.kind == MoveKind::Linear
                && matches!(m.feed, Some(Feed::PerMin(feed) | Feed::PerRev(feed) | Feed::InverseTime(feed)) if feed.is_finite() && feed > 0.)
                && !m.has_rotary_motion()
                && !m.controller_compensated;
            let feed_link = linear_feed && m.semantic == Some(MoveSemantic::Link);
            let retract = linear_feed && m.semantic == Some(MoveSemantic::Retract);
            // A tilted TCP cycle can reverse the exact rounded plunge
            // without either chord being parallel to the spindle. The
            // tag only selects the policy. The stock proof still needs
            // exact coverage of every pose and separate body clearance.
            let drill_return = outcome.drill_return && {
                use chipwise_geom::array::{dot, sub};
                let rise = dot(sub(stroke.end, stroke.from.tip), stroke.from.axis);
                match m.semantic {
                    Some(MoveSemantic::Retract) => {
                        rise > 0. && (retract || m.kind == MoveKind::Rapid)
                    }
                    Some(MoveSemantic::Rapid) => rise < 0. && m.kind == MoveKind::Rapid,
                    _ => false,
                }
            };
            let policy = Policy {
                cutter_gap: 0.,
                body_gap: 0.,
                allow_retrace: !cutting
                    && !m.controller_compensated
                    && (feed_link
                        || drill_return
                        || stroke.axial_withdrawal(false)
                        || (m.chip_clearance
                            && m.kind == MoveKind::Rapid
                            && stroke.axial_withdrawal(true))),
            };
            // Only an explicitly fed link or retract can establish
            // these zero-gap relations. Reserve at least half the move
            // for ordinary separation if this optional proof fails.
            if feed_link || retract {
                let rise = outcome.machine_rise;
                let covered = outcome.query(self.budget, canceled, MOVE_WORK / 2, |local| {
                    if retract {
                        if let Some(mm) = rise
                            && !stroke.axial_withdrawal(false)
                            && prefix.commanded_lift(&stroke, mm, policy, local)?
                        {
                            return Ok(Some(Relation::Retrace));
                        }
                        return prefix
                            .withdrawal(&stroke, policy, local)
                            .map(|ok| ok.then_some(Relation::Withdrawal));
                    }
                    prefix.landing(&stroke, policy, local).and_then(|landing| {
                        if landing {
                            Ok(Some(Relation::Landing))
                        } else {
                            prefix
                                .level_feed(&stroke, policy, local)
                                .map(|level| level.then_some(Relation::LevelFeed))
                        }
                    })
                });
                match covered {
                    Ok(Some(relation)) => {
                        outcome.relation = Some(relation);
                        return self.prefix.push(stroke, self.budget);
                    }
                    Ok(None) | Err(Stop::Unknown(_)) => {}
                    Err(stop) => return Err(stop),
                }
            }
            // One exact travel chord has no later interval to refine.
            // Its final check can use this move's remaining work. Curves
            // and cuts may subdivide, so keep their per-attempt share.
            let limit = if !cutting && m.is_constant_axis_linear() {
                MOVE_WORK
            } else {
                MOVE_WORK / 32
            };
            let result = outcome.query(self.budget, canceled, limit, |local| {
                prefix.check(&stroke, policy, local)
            });
            let (component, result) = match result {
                Ok(Clearance::Clear) => (None, None),
                Ok(Clearance::Retrace) => {
                    outcome.relation = Some(Relation::Retrace);
                    (None, None)
                }
                Ok(Clearance::Contact { component, point }) => {
                    (Some(component), Some(StockOutcome::Contact(point)))
                }
                Ok(Clearance::Unknown { component, reason }) => {
                    (Some(component), Some(StockOutcome::Unknown(reason)))
                }
                Err(Stop::Unknown(reason)) => (None, Some(StockOutcome::Unknown(reason))),
                Err(stop) => return Err(stop),
            };
            if let Some(result) = result {
                if matches!(result, StockOutcome::Unknown(_))
                    && split
                    && outcome.work < MOVE_WORK
                    && (error + profile.reach() * angle > 0.002 || (cutting && depth < 4))
                {
                    return halves(self, outcome);
                }
                if outcome.issue.is_none()
                    || (matches!(result, StockOutcome::Contact(_))
                        && outcome
                            .issue
                            .is_some_and(|issue| matches!(issue.outcome, StockOutcome::Unknown(_))))
                {
                    let progress = match (component, result) {
                        (Some(role), StockOutcome::Contact(point)) => stroke
                            .witness_parameter(role, point)
                            .map(|t| (a + (b - a) * t).clamp(a, b)),
                        _ => None,
                    };
                    outcome.issue = Some(StockIssue {
                        index: 0,
                        span,
                        progress,
                        component,
                        outcome: result,
                    });
                }
            }
        }
        self.prefix.push(stroke, self.budget)
    }
}
