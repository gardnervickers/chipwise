use std::{cell::Cell, collections::VecDeque};

mod runs;
mod transfer;
pub(super) mod turn;

use chipwise_contact::ToolPose;
use chipwise_geom::{Curve3, Unit3};
use chipwise_toolpath::{
    Clearance, CompensationChange, CompensationSide, CubicSpline, InterpRule, MachineEvent,
    MoveKind, MoveTag, PoseSample, RepositionReason, Span,
};

use crate::pattern::PassSection;
use crate::pipeline::{
    EntryBlock, LinkRefusal, PathCollision, PlanError, PlanErrorKind, ResolvedPass, SplitReason,
    resolved_curve, stats,
};

use super::{
    EntrySelection, EntryStyle, LeadBlock, LeadObstacle, LiftProfile, LinkKind, PieceLinkReport,
    canonical,
    check::{ANGULAR_EPS, CURVE_EPS, Checks, Motion, at, raised},
    clearance::{Turn, chord_outside, exit, raise, transfer},
    cut_spans,
    entry::{self, Access},
    lead::{self, Lead},
    motion_move, motion_span,
    order::PieceOrder,
    runway, tag,
    timing::{Estimate, Way},
};

const RECENT_CHORDS: usize = 128;

// Only the explicit spindle withdrawal producer may request this law.
// An arbitrary supplied line keeps its original geometry.
fn withdrawal_span(m: Motion, job: &crate::pipeline::OpInput<'_>, tag: &MoveTag) -> Span {
    if m.kind == MoveKind::Retract
        && m.axis
            .get()
            .to_array()
            .into_iter()
            .filter(|&v| v != 0.)
            .count()
            > 1
        && let Curve3::Line { from, to } = m.curve
        && let Some(rise) = chipwise_toolpath::AxialRise::new(from, to, m.axis)
    {
        let mut tag = tag.clone();
        tag.axial_rise = Some(Box::new(rise));
        motion_span(m, job, &tag)
    } else {
        motion_span(m, job, tag)
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) spans: Vec<Span>,
    pub(super) reports: Vec<PieceLinkReport>,
    /// Pieces partial coverage passed over, with the refusal for each.
    pub(super) entry_refusals: Vec<PlanError>,
    /// Pieces left out by `skip_unlinkable`, with the refusal for each.
    pub(super) left_out: Vec<PlanError>,
    /// For a preview, where a linked cut could not be certified clear of the
    /// stock, on the spans emitted so far. `None` refuses such a piece.
    pub(super) findings: Option<Vec<PathCollision>>,
    end: Option<Endpoint>,
    /// The departure belongs to the connection that leaves this run.
    pending: Option<lead::LeadEnd>,
    recent_cuts: VecDeque<(ToolPose, ToolPose)>,
    section: Option<PassSection>,
    /// Set while linking a piece when an entry that passed its own checks
    /// was turned down only because the tool could not be withdrawn from
    /// the end of the previous piece.
    withdrawal_blocked: Cell<bool>,
    /// A rejected descent or air station, distinct from the cut start
    /// since a lead can start elsewhere. Reset at every new route.
    rejected_entry: Cell<Option<RejectedEntry>>,
}

#[derive(Clone, Copy)]
enum RejectedEntry {
    Station(ToolPose),
    Descent(ToolPose, ToolPose),
}

/// Linker state before a piece, so `skip_unlinkable` can take it back.
pub(super) struct Checkpoint {
    spans: usize,
    reports: usize,
    entry_refusals: usize,
    left_out: usize,
    end: Option<Endpoint>,
    recent_cuts: VecDeque<(ToolPose, ToolPose)>,
    cut_track: u64,
    pending: Option<(lead::LeadEnd, PieceLinkReport)>,
    section: Option<PassSection>,
    withdrawal_blocked: bool,
    rejected_entry: Option<RejectedEntry>,
}

impl State {
    pub(super) fn checkpoint(&self, cut_track: &super::check::CutTrack) -> Checkpoint {
        Checkpoint {
            cut_track: cut_track.mark(),
            pending: self
                .pending
                .map(|end| (end, *self.reports.last().expect("cut awaiting departure"))),
            spans: self.spans.len(),
            reports: self.reports.len(),
            entry_refusals: self.entry_refusals.len(),
            left_out: self.left_out.len(),
            end: self.end,
            recent_cuts: self.recent_cuts.clone(),
            section: self.section,
            withdrawal_blocked: self.withdrawal_blocked.get(),
            rejected_entry: self.rejected_entry.get(),
        }
    }

    /// Drop everything linked since the checkpoint.
    pub(super) fn restore(&mut self, checkpoint: Checkpoint, cut_track: &super::check::CutTrack) {
        cut_track.rewind(checkpoint.cut_track);
        self.spans.truncate(checkpoint.spans);
        if let Some(findings) = &mut self.findings {
            findings.retain(|hit| hit.span < checkpoint.spans);
        }
        self.reports.truncate(checkpoint.reports);
        self.pending = checkpoint.pending.map(|(end, before)| {
            *self.reports.last_mut().expect("departure checkpoint") = before;
            end
        });
        self.entry_refusals.truncate(checkpoint.entry_refusals);
        self.left_out.truncate(checkpoint.left_out);
        self.end = checkpoint.end;
        self.recent_cuts = checkpoint.recent_cuts;
        self.section = checkpoint.section;
        self.withdrawal_blocked.set(checkpoint.withdrawal_blocked);
        self.rejected_entry.set(checkpoint.rejected_entry);
    }

    fn record_findings(&mut self, found: impl IntoIterator<Item = PathCollision>) {
        self.findings
            .as_mut()
            .expect("only a preview keeps an uncertified cut")
            .extend(found);
    }

    /// Whether a preview located an uncertified cut on a span from `from` on.
    pub(super) fn has_findings_from(&self, from: usize) -> bool {
        self.findings.iter().flatten().any(|hit| hit.span >= from)
    }
}

#[derive(Clone, Copy)]
struct Endpoint {
    lead: Lead,
    tangent: Option<Unit3>,
    cut_here: bool,
    lift_back_angle: Option<f64>,
    pass: u32,
    reversed: bool,
    split: Option<SplitReason>,
    guide_end: Option<f64>,
    prepared_next: Option<usize>,
}

impl Endpoint {
    fn pose(self) -> ToolPose {
        self.lead.outer
    }
}

/// Any rising feed still belongs to the finished pass. The subsequent
/// axial withdrawal keeps the usual transfer provenance.
struct Withdrawal {
    top: ToolPose,
    rise: Vec<Motion>,
    axial: Vec<Motion>,
}

struct Connection {
    spans: Vec<Span>,
    kind: LinkKind,
    entry: Option<EntrySelection>,
}

impl Connection {
    fn new(kind: LinkKind) -> Self {
        Self {
            spans: Vec::new(),
            kind,
            entry: None,
        }
    }

    /// Only promote the chosen connection. A retrace may have been accepted
    /// on scene clearance alone, and a layer return as a cutting move. Require
    /// the same full sweep as travel even for these. The stock proof cache
    /// can reuse the original check for an ordinary straight connection.
    fn travel_feeds(&mut self, checks: &Checks<'_, '_, '_>) -> Result<(), PlanError> {
        let Some(feed) = checks.options.transfers.air_feed_mm_min else {
            return Ok(());
        };
        if checks.virtual_stock || checks.entry_screen.is_some() {
            return Ok(());
        }
        if feed <= checks.job.feeds.link {
            // If this edit starts qualifying for air promotion, the stock
            // check skipped here must run before choosing a new feed.
            if let Some(log) = &checks.options.runtime.timing_log
                && self.spans.iter().any(|span| matches!(span, Span::ConstantAxis { moves, .. } if moves.iter().any(|m| m.kind == MoveKind::Link)))
            {
                log.keep(move |now| feed <= now.link);
            }
            return Ok(());
        }
        let margin = checks.travel_margin(checks.options.stock.margin);
        for span in &mut self.spans {
            let Span::ConstantAxis { axis, moves } = span else {
                continue;
            };
            for movement in moves.iter_mut().filter(|m| m.kind == MoveKind::Link) {
                let motion = Motion {
                    axis: *axis,
                    curve: movement.curve,
                    kind: movement.kind,
                };
                // This is an optional, stronger check on motion already
                // accepted at the ordinary link feed. An inconclusive stock
                // proof leaves that feed alone. Cancellation still aborts.
                match checks.stock_clear(motion, false, margin) {
                    Ok(true) => movement.feed = chipwise_toolpath::Feed::PerMinute(feed),
                    Ok(false) => {}
                    Err(error)
                        if matches!(
                            error.kind,
                            PlanErrorKind::Contact(_) | PlanErrorKind::CollisionUnresolved
                        ) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }

    fn add(
        &mut self,
        motions: impl IntoIterator<Item = Motion>,
        checks: &Checks<'_, '_, '_>,
        tag: &MoveTag,
    ) {
        self.spans
            .extend(motions.into_iter().map(|m| motion_span(m, checks.job, tag)));
    }

    /// A near-stock retract may feed out of the preceding cut. Its stock
    /// limit belongs to that cut even when the next approach uses a different limit.
    fn add_withdrawal(
        &mut self,
        motions: impl IntoIterator<Item = Motion>,
        checks: &Checks<'_, '_, '_>,
        previous: Endpoint,
        tag: &MoveTag,
    ) {
        let departure_tag = super::tag(previous.pass);
        let tag = checks
            .finish_stock
            .zip(tag.pass)
            .filter(|(stock, next)| !stock.same_pass_limits(previous.pass, *next))
            .map_or(tag, |_| &departure_tag);
        self.spans.extend(
            motions
                .into_iter()
                .map(|m| withdrawal_span(m, checks.job, tag)),
        );
    }
}

pub(super) enum Outcome<T = ()> {
    Cut(T),
    /// An entry refusal the caller permits as partial coverage.
    NoEntry(PlanError),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Approach {
    Normal,
    CuttingLead,
    /// At an alternative start only consider direct connections or an
    /// approach in air. Never add a cutting extension to relocate a seam.
    Open,
}

/// A checked route, before publishing any span, cut history or report.
struct Route {
    lead: Lead,
    connection: Connection,
    lead_in_blocked: Option<Rejection>,
    out: Lead,
    cutting_exit: bool,
    lead_out_blocked: Option<Rejection>,
    locate_cut_stock: bool,
}

impl Route {
    fn check_alternative(
        &self,
        checks: &Checks<'_, '_, '_>,
        divided: Option<&ResolvedPass>,
        tag: &MoveTag,
    ) -> Result<(), PlanError> {
        if let Some(pass) = divided {
            super::seam::audit(checks, pass)?;
        }
        if let Some(finish) = checks.finish_stock {
            finish.entries(&self.connection.spans)?;
            let leads: Vec<_> = self
                .lead
                .motions(true)
                .chain(self.out.motions(false))
                .map(|motion| motion_span(motion, checks.job, tag))
                .collect();
            finish.entries(&leads)?;
        }
        Ok(())
    }

    /// Prefer a pair that keeps both first choices at full size and can
    /// approach without a plunge through material. An explicitly disabled
    /// lead is a first choice too.
    fn preferred(&self, checks: &Checks<'_, '_, '_>) -> bool {
        let open = match self.connection.entry {
            None | Some(EntrySelection::Air) => true,
            Some(EntrySelection::Style { index }) => matches!(
                checks.options.entry.styles.get(index),
                Some(EntryStyle::FromOutsideStock { .. })
            ),
            _ => false,
        };
        open && self.lead.requested(&checks.options.leads.inbound)
            && (checks.options.leads.at_run_ends
                || self.out.requested(&checks.options.leads.outbound))
    }
}

impl State {
    fn emit_piece(
        &mut self,
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
        pass: &ResolvedPass,
        item: PieceOrder,
        retry_after_prefix: bool,
        joined: Option<Connection>,
    ) -> Result<Outcome, PlanError> {
        checks
            .env
            .cancellation
            .check(&checks.job.op, crate::pipeline::Stage::Linking)?;
        let tag = tag(pass.info.id);
        let wear = match pass.info.wear {
            Some(CompensationSide::Left) => Some(CompensationChange::Left),
            Some(CompensationSide::Right) => Some(CompensationChange::Right),
            _ => None,
        };
        if wear.is_some()
            && pass
                .samples
                .iter()
                .any(|sample| sample.axis != pass.samples[0].axis)
        {
            return Err(checks.error(
                pass.samples[0].tip,
                PlanErrorKind::InvalidInput,
                "Wear compensation requires a fixed axis throughout the profile.",
            ));
        }
        let continuous = joined.is_some();
        // A checked run turn consumes both ends and has no entry to
        // extend. Only exposed starts can choose an entry here.
        let original =
            if !continuous && (item.start == super::order::Start::Relocated || item.reversed) {
                // Route::resolve already checked any primitive divided by
                // the scheduler. The connector still owes an open approach.
                self.open_route(checks, surface, pass, false, retry_after_prefix, &tag)
                    .map(Outcome::Cut)
            } else {
                self.route(checks, surface, pass, false, retry_after_prefix, joined)
            };
        let search = !continuous
            && item.movable_start()
            && pass.split_before.is_none()
            && pass.split_after.is_none()
            && match &original {
                Ok(Outcome::Cut(path)) => !path.locate_cut_stock && !path.preferred(checks),
                Ok(Outcome::NoEntry(_)) => true,
                Err(error) => {
                    super::recovery::obstruction(error)
                        && !retry_after_prefix
                        && error.link_refusal != Some(LinkRefusal::CutStockClearance)
                }
            };
        let better = if search {
            let result = self.alternative(checks, surface, pass, retry_after_prefix, &tag);
            checks.reset_avoid();
            checks.machine.seed(None);
            result?
        } else {
            None
        };
        let (chosen, plan) = match better {
            Some((pass, plan)) => (std::borrow::Cow::Owned(pass), plan),
            None => match original? {
                Outcome::Cut(plan) => (std::borrow::Cow::Borrowed(pass), plan),
                Outcome::NoEntry(error) => return Ok(Outcome::NoEntry(error)),
            },
        };
        let pass = chosen.as_ref();
        let last = pass.samples.last().unwrap();
        let Route {
            lead,
            mut connection,
            lead_in_blocked,
            out,
            cutting_exit,
            lead_out_blocked,
            locate_cut_stock,
        } = plan;
        let upper = raise(surface, checks.options.clearance.retract_distance);
        if let Some(section) = pass.info.section
            && self.section != Some(section)
        {
            self.spans
                .push(Span::Event(MachineEvent::Comment(section.name().into())));
        }
        self.section = pass.info.section;
        connection.travel_feeds(checks)?;
        self.spans.extend(connection.spans);
        if let Some(wear) = wear {
            let lead_moves = |lead: Lead, incoming: bool, transition: CompensationChange| {
                let index = usize::from(!incoming && lead.extension.is_some());
                lead.motions(incoming).enumerate().map({
                    let tag = &tag;
                    move |(i, motion)| {
                        let tag = MoveTag {
                            wear: (i == index).then_some(transition),
                            ..tag.clone()
                        };
                        motion_move(motion, checks.job, tag)
                    }
                })
            };
            let axis = pass.samples[0].axis;
            let cuts: Vec<_> = pass
                .samples
                .windows(2)
                .enumerate()
                .map(|(index, pair)| chipwise_toolpath::Move {
                    curve: resolved_curve(pass, index, pair),
                    kind: pair[1].kind,
                    feed: pair[1].feed,
                    tag: pair[1].tag.clone(),
                })
                .collect();
            let span = self.spans.len();
            let lead_in = lead.motions(true).count();
            if locate_cut_stock {
                let cut = Span::ConstantAxis {
                    axis,
                    moves: cuts.clone(),
                };
                let found = checks.cut_stock_findings(std::slice::from_ref(&cut), span)?;
                self.record_findings(found.into_iter().map(|hit| PathCollision {
                    item: hit.item + lead_in,
                    ..hit
                }));
            }
            self.spans.push(Span::ConstantAxis {
                axis,
                moves: lead_moves(lead, true, wear)
                    .chain(cuts)
                    .chain(lead_moves(out, false, CompensationChange::Off))
                    .collect(),
            });
        } else {
            self.spans
                .extend(lead.motions(true).map(|m| motion_span(m, checks.job, &tag)));
            let cuts = self.spans.len();
            if let Some(span) = super::in_piece::air_transfers(checks, pass, upper)? {
                self.spans.push(span);
            } else {
                cut_spans(pass, checks.job, checks.env, &mut self.spans);
            }
            if locate_cut_stock {
                let found = checks.cut_stock_findings(&self.spans[cuts..], cuts)?;
                self.record_findings(found);
            }
            self.spans
                .extend(out.motions(false).map(|m| motion_span(m, checks.job, &tag)));
        }
        self.record_tail(
            checks,
            pass,
            out,
            cutting_exit,
            checks.options.transfers.spline_stay_down,
            item,
        );
        self.pending =
            Self::run_eligible(checks, pass).then(|| lead::LeadEnd::new(pass, false, checks));
        self.reports.push(PieceLinkReport {
            piece_index: item.index,
            pass_id: pass.info.id,
            reversed: item.reversed,
            incoming: connection.kind,
            lead_in: lead.selection,
            lead_out: out.selection,
            entry: connection.entry,
            lead_in_blocked: lead_in_blocked.map(|(block, _)| block),
            lead_out_blocked: lead_out_blocked.map(|(block, _)| block),
            lead_in_obstacle: lead_in_blocked.and_then(|(_, obstacle)| obstacle),
            lead_out_obstacle: lead_out_blocked.and_then(|(_, obstacle)| obstacle),
            lead_in_at: lead_in_blocked.map(|_| pass.samples[0].tip),
            lead_out_at: lead_out_blocked.map(|_| last.tip),
        });
        Ok(Outcome::Cut(()))
    }

    /// Local seam exploration, pre-positioned routes and reversed
    /// occurrences owe exactly the same approach and departure proof.
    fn open_route(
        &self,
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
        pass: &ResolvedPass,
        divided: bool,
        retry: bool,
        tag: &MoveTag,
    ) -> Result<Route, PlanError> {
        let plan = match self.route(checks, surface, pass, true, retry, None)? {
            Outcome::Cut(plan) if !plan.locate_cut_stock && plan.preferred(checks) => plan,
            _ => return Err(checks.no_entry(at(&pass.samples[0]))),
        };
        // Prove a way out even when the next connection might stay down.
        if plan.out.motion.is_none()
            && self
                .withdraw(
                    checks,
                    raise(surface, checks.options.clearance.retract_distance),
                    plan.out.outer,
                    true,
                )?
                .is_none()
        {
            return Err(checks.no_entry(at(pass.samples.last().unwrap())));
        }
        plan.check_alternative(checks, divided.then_some(pass), tag)?;
        Ok(plan)
    }

    /// Try only fully requested leads. The first good pair at an open
    /// start wins. Failure to find one leaves the original decision intact.
    fn alternative(
        &self,
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
        pass: &ResolvedPass,
        retry_after_prefix: bool,
        tag: &MoveTag,
    ) -> Result<Option<(ResolvedPass, Route)>, PlanError> {
        for candidate in super::seam::alternatives(pass) {
            checks
                .env
                .cancellation
                .check(&checks.job.op, crate::pipeline::Stage::Linking)?;
            let divided = candidate.samples.len() > pass.samples.len();
            let plan = match self.open_route(
                checks,
                surface,
                &candidate,
                divided,
                retry_after_prefix,
                tag,
            ) {
                Ok(plan) => plan,
                Err(error)
                    if super::recovery::obstruction(&error)
                        || error.kind.is_finish_stock_refusal() =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            };
            return Ok(Some((candidate, plan)));
        }
        Ok(None)
    }

    fn route(
        &self,
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
        pass: &ResolvedPass,
        alternative: bool,
        retry_after_prefix: bool,
        joined: Option<Connection>,
    ) -> Result<Outcome<Route>, PlanError> {
        let wear = pass.info.wear.is_some();
        let approaches: &[Approach] = if alternative {
            &[Approach::Open]
        } else if wear {
            &[Approach::Normal, Approach::CuttingLead]
        } else {
            &[Approach::Normal]
        };
        checks.reset_avoid();
        checks
            .boundary_held
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.withdrawal_blocked.set(false);
        self.rejected_entry.set(None);
        let tag = tag(pass.info.id);
        let mut leads = if joined.is_some() {
            vec![]
        } else {
            lead::choices(checks, pass, true)
        };
        if alternative {
            leads.retain(|lead| lead.requested(&checks.options.leads.inbound));
        }
        let bare = leads.last().copied().filter(|lead| {
            checks.options.transfers.prefer_local_link
                && !wear
                && self.end.is_some()
                && lead.selection == super::LeadSelection::None
        });
        let rounds = approaches.len();
        // Every way into the piece leaves from the end of the previous one,
        // so the machine judges it on the branch continued from there.
        checks.machine.seed(self.end.map(Endpoint::pose));
        // Why the first lead candidate passed over was, and what was in its
        // way, for the report. Only that first candidate is explained.
        let (selected, lead_in_blocked) = if let Some(join) = joined {
            (Some((Lead::bare(at(&pass.samples[0])), join)), None)
        } else {
            self.select_entry(checks, surface, pass, &leads, bare, approaches, &tag)?
        };
        // Whether some entry reaches the piece with the machine ignored.
        let without_machine = || {
            let withdrawal_blocked = self.withdrawal_blocked.get();
            let found = self
                .select_entry(checks, surface, pass, &leads, bare, approaches, &tag)
                .map(|(selected, _)| selected.is_some());
            self.withdrawal_blocked.set(withdrawal_blocked);
            found
        };
        // The first lead had no open air to start in, judged against stock
        // that does not yet show what this batch has cut. Those cuts may be
        // what opens the space, as an earlier level of a profile does, so
        // ask for them to be replayed and this piece tried again.
        if retry_after_prefix && lead_in_blocked.map(|(block, _)| block) == Some(LeadBlock::Start) {
            return Err(checks.no_entry(at(&pass.samples[0])));
        }
        let Some((lead, connection)) = selected else {
            if alternative {
                return Err(checks.no_entry(at(&pass.samples[0])));
            }
            if checks.options.schedule.allow_partial_coverage && !wear {
                return self
                    .refusal(checks, pass, without_machine)
                    .map(Outcome::NoEntry);
            }
            if let Some(error) = checks.entry_avoid_error(pass.info.id) {
                return Err(error);
            }
            return Err(if wear {
                let mut error = checks.error(
                    pass.samples[0].tip,
                    PlanErrorKind::NoAdmissibleEntry,
                    "Wear compensation needs a checked linear lead-in, at least as long as the maximum wear radius. Choose a line or an arc with a line.",
                );
                error.link_refusal = Some(LinkRefusal::WearLeadIn);
                error
            } else {
                self.refusal(checks, pass, without_machine)?
            });
        };

        checks.reset_avoid();
        checks.machine.seed(None);
        if !checks.explicit_links_clear(pass)? {
            if let Some(error) = checks.avoid_error(pass.info.id) {
                return Err(error);
            }
            return Err(checks
                .machine_refusal(|| checks.explicit_links_clear(pass))?
                .unwrap_or_else(|| checks.error(pass.samples[0].tip, PlanErrorKind::CollisionUnresolved,
                "A supplied non-cutting move cannot be certified clear. Supply cutting pieces and let the linker connect them.")));
        }
        // A preview keeps a cut it cannot certify clear of the stock and
        // locates where on the emitted moves. Its entry and exit are still
        // checked like any other.
        let locate_cut_stock = !checks.cut_stock_clear(pass)?;
        if locate_cut_stock && (retry_after_prefix || self.findings.is_none()) {
            // A higher row in this batch may have removed the material
            // now blocking the shank. Request the same prefix replay as a
            // blocked lead. The first piece after replay cannot retry.
            if retry_after_prefix {
                return Err(checks.no_entry(at(&pass.samples[0])));
            }
            let mut error = checks.error(
                pass.samples[0].tip,
                PlanErrorKind::CollisionUnresolved,
                "Could not verify shank and holder clearance from stock on this cutting piece. Check tool reach and remaining stock.",
            );
            error.link_refusal = Some(LinkRefusal::CutStockClearance);
            return Err(error);
        }

        let last = &pass.samples[pass.samples.len() - 1];
        let defer = Self::run_eligible(checks, pass);
        let mut exit_choices = if defer {
            vec![Lead::bare(at(last))]
        } else {
            lead::choices(checks, pass, false)
        };
        if alternative && !defer {
            exit_choices.retain(|lead| lead.requested(&checks.options.leads.outbound));
        }
        if checks.options.transfers.prefer_local_link
            && exit_choices
                .last()
                .is_some_and(|lead| lead.selection == super::LeadSelection::None)
        {
            exit_choices.rotate_right(1);
        }
        let upper = raise(surface, checks.options.clearance.retract_distance);
        let (exit_lead, lead_out_blocked) =
            self.select_exit(checks, &exit_choices, upper, rounds)?;
        let Some((out, cutting_exit)) = exit_lead else {
            if alternative {
                return Err(checks.no_entry(at(last)));
            }
            if let Some(error) = checks.avoid_error(pass.info.id) {
                return Err(error);
            }
            let machine = checks.machine_refusal(|| {
                self.select_exit(checks, &exit_choices, upper, rounds)
                    .map(|(exit, _)| exit.is_some())
            })?;
            return Err(machine.unwrap_or_else(|| {
                let mut error = checks.error(
                    last.tip,
                    PlanErrorKind::CollisionUnresolved,
                    if wear {
                        "Wear compensation needs a checked linear lead-out longer than twice the maximum wear radius. Choose a line or an arc with a line."
                    } else {
                        "No admissible lead-out leaves this piece."
                    },
                );
                if wear { error.link_refusal = Some(LinkRefusal::WearLeadOut); }
                error
            }));
        };

        Ok(Outcome::Cut(Route {
            lead,
            connection,
            lead_in_blocked,
            out,
            cutting_exit,
            lead_out_blocked,
            locate_cut_stock,
        }))
    }

    /// The first lead and connection that reach a piece, with why the
    /// first lead passed over was refused.
    #[allow(clippy::too_many_arguments)]
    fn select_entry(
        &self,
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
        pass: &ResolvedPass,
        leads: &[Lead],
        bare: Option<Lead>,
        approaches: &[Approach],
        tag: &MoveTag,
    ) -> Result<(Option<(Lead, Connection)>, Option<Rejection>), PlanError> {
        // Consider every requested lead before returning an otherwise
        // reachable entry's stock refusal. A different approach can fit.
        let mut limited = None;
        let mut connect =
            |lead, approach| match self.connect(checks, surface, pass, lead, tag, approach) {
                Err(error) if error.kind.is_finish_stock_refusal() => {
                    limited.get_or_insert(error);
                    Ok(None)
                }
                result => result,
            };
        let mut selected = if let Some(lead) = bare
            && valid_lead(checks, lead, true, false)?
        {
            connect(lead, approaches[0])?.map(|connection| (lead, connection))
        } else {
            None
        };
        let styles = &checks.options.leads.inbound;
        let mut lead_in_blocked: Option<Rejection> = None;
        for &approach in approaches {
            let cutting = approach == Approach::CuttingLead;
            if selected.is_some() {
                break;
            }
            // Minimize exposure within a roll without competing with
            // a different style further down the user's priority list.
            let mut best = f64::INFINITY;
            let mut chosen_roll = None;
            for &lead in leads {
                let roll = lead.roll_index(styles);
                if chosen_roll.is_some() && roll != chosen_roll {
                    break;
                }
                if bare.is_some() && lead.motion.is_none() {
                    continue;
                }
                if let Some(block) =
                    lead_block(checks, lead, true, cutting, lead_in_blocked.is_none())?
                {
                    lead_in_blocked.get_or_insert(block);
                    continue;
                }
                let cost = if roll.is_some() {
                    let Some(cost) =
                        runs::approach_cost(checks, lead.motion.expect("automatic roll"))?
                    else {
                        lead_in_blocked.get_or_insert((LeadBlock::Path, Some(LeadObstacle::Stock)));
                        continue;
                    };
                    cost
                } else {
                    0.
                };
                if cost >= best {
                    continue;
                }
                if let Some(connection) = connect(lead, approach)? {
                    selected = Some((lead, connection));
                    best = cost;
                    chosen_roll = roll;
                    if cost == 0. {
                        break;
                    }
                } else {
                    lead_in_blocked.get_or_insert((LeadBlock::Approach, None));
                }
            }
        }
        if selected.is_none()
            && let Some(error) = limited
        {
            return Err(error);
        }
        if selected
            .as_ref()
            .is_some_and(|(lead, _)| lead.roll_index(styles) == Some(0))
        {
            // The bank and sweep of a roll are internal alternatives.
            lead_in_blocked = None;
        }
        Ok((selected, lead_in_blocked))
    }

    /// The first lead-out that leaves a piece and whether it cuts, with
    /// why the first lead-out passed over was refused.
    fn select_exit(
        &self,
        checks: &Checks<'_, '_, '_>,
        exit_choices: &[Lead],
        upper: Clearance,
        rounds: usize,
    ) -> Result<(Option<(Lead, bool)>, Option<Rejection>), PlanError> {
        let mut lead_out_blocked: Option<Rejection> = None;
        for cutting in [false, true].into_iter().take(rounds) {
            for &out in exit_choices {
                if let Some(block) =
                    lead_block(checks, out, false, cutting, lead_out_blocked.is_none())?
                {
                    lead_out_blocked.get_or_insert(block);
                } else if out.motion.is_none()
                    || self.withdraw(checks, upper, out.outer, cutting)?.is_some()
                {
                    if out.roll_index(&checks.options.leads.outbound) == Some(0) {
                        lead_out_blocked = None;
                    }
                    return Ok((Some((out, cutting)), lead_out_blocked));
                } else {
                    lead_out_blocked.get_or_insert((LeadBlock::Approach, None));
                }
            }
        }
        Ok((None, lead_out_blocked))
    }

    /// The refusal for a piece no entry reaches. It names what blocks the
    /// piece where the linker can tell: the shank or holder meeting stock
    /// at the piece's start, which no entry can avoid, stock above the
    /// flutes at the end of the previous piece, where every entry that
    /// passed its own checks failed to withdraw the tool, or the machine,
    /// when an entry reaches the piece with the machine ignored. All are
    /// read only now, when the piece is refused.
    fn refusal(
        &self,
        checks: &Checks<'_, '_, '_>,
        pass: &ResolvedPass,
        without_machine: impl FnOnce() -> Result<bool, PlanError>,
    ) -> Result<PlanError, PlanError> {
        let start = at(&pass.samples[0]);
        if checks.holder_meets_stock(start)? {
            return Ok(checks.blocked_entry(start, Some(EntryBlock::Holder)));
        }
        if self.withdrawal_blocked.get()
            && let Some(previous) = self.end
            && checks.stock_above_flutes(previous.pose())
        {
            return Ok(checks.blocked_entry(
                previous.pose(),
                Some(EntryBlock::Withdrawal {
                    clearance_mm: checks.options.stock.margin,
                }),
            ));
        }
        // The diagnostic machine-free retry must not supply the candidate.
        let rejected = self.rejected_entry.get();
        let boundary = checks
            .boundary_held
            .load(std::sync::atomic::Ordering::Relaxed);
        if let Some(error) = checks.machine_refusal(without_machine)? {
            return Ok(error);
        }
        let mut error = checks.blocked_entry(start, boundary.then_some(EntryBlock::Boundary));
        match rejected {
            Some(RejectedEntry::Station(pose)) => {
                if let Some(attempt) = error.entry_attempt.as_mut() {
                    attempt.pose = pose;
                    attempt.obstacle = Some(LeadObstacle::Stock);
                }
            }
            Some(RejectedEntry::Descent(from, to)) => {
                checks.describe_descent(&mut error, from, to)?;
            }
            None => {}
        }
        Ok(error)
    }

    fn record_descent(&self, from: ToolPose, to: ToolPose) {
        if !matches!(self.rejected_entry.get(), Some(RejectedEntry::Descent(..))) {
            self.rejected_entry
                .set(Some(RejectedEntry::Descent(from, to)));
        }
    }

    // Endpoints and recent cut chords in this restricted prefix depend on the
    // resolved cuts alone. Thus a failed entry with all ambiguous stock and
    // fixed-scene checks relaxed also fails after any accepted prior links.
    pub(super) fn screen_entries(
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
        passes: &[ResolvedPass],
        schedule: &[PieceOrder],
    ) -> Result<Option<PlanError>, PlanError> {
        let mut state = Self::default();
        for item in schedule {
            checks
                .env
                .cancellation
                .check(&checks.job.op, crate::pipeline::Stage::Linking)?;
            let pass = &passes[item.index];
            let leads = lead::choices(checks, pass, true);
            let Some(&lead) = leads.first() else {
                return Ok(Some(checks.no_entry(at(&pass.samples[0]))));
            };
            if state
                .connect(
                    checks,
                    surface,
                    pass,
                    lead,
                    &tag(pass.info.id),
                    Approach::Normal,
                )?
                .is_none()
            {
                return Ok(Some(checks.no_entry(lead.outer)));
            }
            if !checks.cut_enclosed(pass) {
                break;
            }
            let exits = lead::choices(checks, pass, false);
            let Some(&exit) = exits.first() else {
                break;
            };
            state.record_tail(checks, pass, exit, false, false, *item);
        }
        Ok(None)
    }

    fn record_tail(
        &mut self,
        checks: &Checks<'_, '_, '_>,
        pass: &ResolvedPass,
        out: Lead,
        cutting_exit: bool,
        spline_stay_down: bool,
        item: PieceOrder,
    ) {
        let last = &pass.samples[pass.samples.len() - 1];
        for (index, pair) in pass.samples.windows(2).enumerate() {
            if !pair[1].kind.is_cutting() {
                continue;
            }
            let curve = resolved_curve(pass, index, pair);
            if pair[0].axis == pair[1].axis {
                checks.cut_track.record(curve, pair[0].axis);
            }
            // Matching poses certify a straight replay only if the original
            // cut swept the same straight chord.
            if !matches!(curve, Curve3::Line { .. }) {
                continue;
            }
            if self.recent_cuts.len() == RECENT_CHORDS {
                self.recent_cuts.pop_front();
            }
            self.recent_cuts.push_back((at(&pair[0]), at(&pair[1])));
        }
        self.end = Some(Endpoint {
            lead: out,
            tangent: if spline_stay_down || checks.options.transfers.row_turn_extension.is_some() {
                endpoint_tangent(pass, out.outermost(), false)
            } else {
                None
            },
            cut_here: cutting_exit || (out.motion.is_none() && last.kind.is_cutting()),
            lift_back_angle: checks.options.transfers.lift_back_angle.filter(|_| {
                out.motion.is_none()
                    && !pass.info.prepared_entry
                    && pass.info.wear.is_none()
                    && checks
                        .options
                        .leads
                        .outbound
                        .first()
                        .is_none_or(|s| *s == super::LeadStyle::None)
                    && pass.samples[0].tip.distance(last.tip) > CURVE_EPS
            }),
            pass: pass.info.id,
            reversed: item.reversed,
            split: pass.split_after,
            prepared_next: if checks.options.transfers.join_contact_transitions {
                checks.prepared_contacts.next(pass, item)
            } else {
                None
            },
            guide_end: pass
                .guide_parameters
                .as_ref()
                .and_then(|s| s.last().copied()),
        });
    }

    fn connect(
        &self,
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
        pass: &ResolvedPass,
        lead: Lead,
        tag: &MoveTag,
        approach: Approach,
    ) -> Result<Option<Connection>, PlanError> {
        let cutting_lead = approach == Approach::CuttingLead;
        // Staying down goes first where it is estimated quickest, or where
        // the tool turns between the pieces. Otherwise it is tried only
        // when no lift or retract is clear.
        let stay_down_first = self.end.is_none_or(|previous| {
            previous.pose().axis != lead.outer.axis
                || Estimate::new(checks, surface, previous.pose(), lead.outer)
                    .order(checks.options.transfers.between)[0]
                    == Way::StayDown
        });
        if stay_down_first && let Some(link) = self.stay_down(checks, pass, lead, tag)? {
            return Ok(Some(link));
        }
        let target = lead.outer;
        stats::link_candidate();
        let layer_column = self.end.filter(|previous| {
            let from = previous.pose();
            let delta = target.tip - from.tip;
            let height = delta.dot(target.axis.get());
            pass.info.prepared_entry
                && checks.options.stock.linking == super::StockLinking::Rolling
                && checks.finish_stock.is_some()
                && previous.cut_here
                && from.axis == target.axis
                && height >= 0.0
                && (delta - target.axis.get() * height).length() <= CURVE_EPS
                && matches!(
                    checks.env.assembly.cutter().shape(),
                    chipwise_cutter::CutterShape::Flat { .. }
                )
        });
        if layer_column.is_some() || entry::air(checks, target)? {
            let access = Access {
                start: target,
                moves: Vec::new(),
                selection: EntrySelection::Air,
            };
            if let Some(connection) = self.access(checks, surface, &access, tag, layer_column)? {
                return Ok(Some(connection));
            }
        } else if self.rejected_entry.get().is_none() {
            self.rejected_entry
                .set(Some(RejectedEntry::Station(target)));
        }
        if approach == Approach::Open {
            return if stay_down_first {
                Ok(None)
            } else {
                self.stay_down(checks, pass, lead, tag)
            };
        }
        // The first entry that is clear only with the cut's tolerance in the
        // part. It is used when no entry stays out of the part.
        let mut within_tolerance = None;
        let mut limited = None;
        // A start that stands beside stock, with the cutter's rim on it, has
        // no column a plunge is proved down. That holds as much for a pass
        // that brings its own ramp as for one the linker enters.
        if !cutting_lead
            && lead.motion.is_none()
            && let Some(access) = entry::drop_beside_stock(checks, target)?
        {
            if let Some(connection) = super::rim::approach(checks, pass, &access, |candidate| {
                self.access(checks, surface, candidate, tag, None)
            })? {
                return Ok(Some(connection));
            }
            stats::link_candidate();
            if checks.station_air(access.start, checks.options.stock.margin)?
                && let Some(out_of_part) = checks.entry_fit(at(&pass.samples[0]), &access.moves)?
            {
                if !out_of_part {
                    within_tolerance.get_or_insert(access);
                } else if let Some(connection) = self.access(checks, surface, &access, tag, None)? {
                    return Ok(Some(connection));
                }
            }
        }
        if cutting_lead || (lead.motion.is_none() && !pass.info.prepared_entry) {
            for (index, style) in checks.options.entry.styles.iter().enumerate() {
                // Orientation splits change the pose, so validate a fresh
                // approach at the new axis. At geometric splits such as a
                // containment edge, outside extrapolation must not cut: it
                // may only cross air up to the cutter's reach of the cut.
                let air_only = matches!(style, EntryStyle::FromOutsideStock { .. })
                    && (checks.options.leads.at_run_ends
                        || pass.split_before.is_some_and(|reason| {
                            !matches!(
                                reason,
                                SplitReason::AxisCorner | SplitReason::PolicyDiscontinuity
                            )
                        }));
                let margin = if checks.finish_stock.is_some()
                    && matches!(
                        style,
                        EntryStyle::RampAlongPass { .. }
                            | EntryStyle::RampBeforePass { .. }
                            | EntryStyle::RampFollowingPass { .. }
                            | EntryStyle::RampThroughSkin { .. }
                            | EntryStyle::RampZigzag { .. }
                    ) {
                    // A swept feed descent can approach right up to the
                    // stock boundary. Transfers keep the configured margin.
                    0.0
                } else {
                    checks.options.stock.margin
                };
                for access in entry::candidates(checks, pass, index, cutting_lead.then_some(lead))?
                {
                    stats::link_candidate();
                    if air_only && !extension_in_air(checks, &access.moves)? {
                        continue;
                    }
                    if checks.station_air(access.start, margin)?
                        && let Some(out_of_part) =
                            checks.entry_fit(at(&pass.samples[0]), &access.moves)?
                    {
                        if matches!(style, EntryStyle::RampThroughSkin { .. })
                            && let Err(error) =
                                runway::check_limits(checks, &access.moves, pass.info.id)
                        {
                            if !error.kind.is_finish_stock_refusal() {
                                return Err(error);
                            }
                            // A blocked transfer is not evidence of excess
                            // engagement. Prove access before naming it as
                            // the only obstacle to an otherwise valid ramp.
                            if limited.is_none()
                                && self.access(checks, surface, &access, tag, None)?.is_some()
                            {
                                limited = Some(error);
                            }
                            continue;
                        }
                        if !out_of_part {
                            within_tolerance.get_or_insert(access);
                        } else if let Some(connection) =
                            self.access(checks, surface, &access, tag, None)?
                        {
                            return Ok(Some(connection));
                        }
                    }
                }
            }
        }
        if checks.fixture_relink
            && !checks.options.entry.disable_fixture_ramps
            && lead.motion.is_none()
        {
            for access in entry::fixture_ramps(checks, pass) {
                stats::link_candidate();
                if checks.station_air(access.start, checks.options.stock.margin)?
                    && let Some(out_of_part) =
                        checks.entry_fit(at(&pass.samples[0]), &access.moves)?
                {
                    if !out_of_part {
                        within_tolerance.get_or_insert(access);
                    } else if let Some(connection) =
                        self.access(checks, surface, &access, tag, None)?
                    {
                        return Ok(Some(connection));
                    }
                }
            }
        }
        // Where no other entry is clear, a start under this operation's own
        // cut can still be reached down that cut column.
        if !cutting_lead
            && lead.motion.is_none()
            && let Some(access) = entry::drop_down_own_column(checks, target)
        {
            stats::link_candidate();
            if checks.station_air(access.start, 0.0)?
                && let Some(out_of_part) = checks.entry_fit(at(&pass.samples[0]), &access.moves)?
            {
                if !out_of_part {
                    within_tolerance.get_or_insert(access);
                } else if let Some(connection) = self.access(checks, surface, &access, tag, None)? {
                    return Ok(Some(connection));
                }
            }
        }
        if !stay_down_first && let Some(link) = self.stay_down(checks, pass, lead, tag)? {
            return Ok(Some(link));
        }
        if let Some(access) = within_tolerance
            && let Some(link) = self.access(checks, surface, &access, tag, None)?
        {
            return Ok(Some(link));
        }
        if !cutting_lead
            && lead.motion.is_none()
            && !pass.info.prepared_entry
            && let Some(access) = entry::drop_through_skin(checks, target, pass.info.id)?
            && checks
                .entry_fit(at(&pass.samples[0]), &access.moves)?
                .is_some()
            && let Some(link) = self.access(checks, surface, &access, tag, None)?
        {
            return Ok(Some(link));
        }
        limited.map_or(Ok(None), Err)
    }

    /// From the end of the previous piece to `lead` at or near the cutting
    /// height.
    fn stay_down(
        &self,
        checks: &Checks<'_, '_, '_>,
        pass: &ResolvedPass,
        lead: Lead,
        tag: &MoveTag,
    ) -> Result<Option<Connection>, PlanError> {
        let Some(previous) = self.end else {
            return Ok(None);
        };
        if checks.options.transfers.full_retract_between_pieces {
            return Ok(None);
        }
        checks.joining(&[previous.pose(), at(&pass.samples[0])], || {
            self.local(checks, previous, pass, lead, tag)
        })
    }

    fn local(
        &self,
        checks: &Checks<'_, '_, '_>,
        previous: Endpoint,
        pass: &ResolvedPass,
        lead: Lead,
        tag: &MoveTag,
    ) -> Result<Option<Connection>, PlanError> {
        let from = previous.pose();
        let to = lead.outer;
        let d = from.tip.distance(to.tip);
        let chord_fits = transfer::within_stay_down(checks.options, || d);
        let corner = previous.pass == pass.info.id
            && previous.split == Some(SplitReason::AxisCorner)
            && pass.split_before == Some(SplitReason::AxisCorner)
            && previous.lead.motion.is_none()
            && lead.motion.is_none()
            && (previous
                .guide_end
                .zip(
                    pass.guide_parameters
                        .as_ref()
                        .and_then(|s| s.first().copied()),
                )
                .is_none_or(|(a, b)| (a - b).abs() <= CURVE_EPS));
        // This is a cutting move across a contact change. Only the live
        // resolver can identify the adjacent piece on the same guide.
        if checks.options.transfers.join_contact_transitions
            && previous.cut_here
            && checks
                .prepared_contacts
                .is_next(previous.prepared_next, pass)
            && previous.lead.outermost().is_none()
            && lead.outermost().is_none()
            && chord_fits
        {
            stats::link_candidate();
            if d <= CURVE_EPS && from.axis == to.axis {
                return Ok(Some(Connection::new(LinkKind::Direct)));
            }
            if checks.join_clear(from, to)? {
                let mut connection = Connection::new(LinkKind::Direct);
                let mut join = link_samples(checks, from, to, tag);
                if let Span::Simultaneous { samples, .. } = &mut join {
                    for sample in samples.iter_mut().skip(1) {
                        sample.kind = MoveKind::Cut;
                        sample.feed = checks.job.feeds.for_kind(MoveKind::Cut);
                    }
                    samples[0].kind = MoveKind::Cut;
                    samples[0].feed = checks.job.feeds.for_kind(MoveKind::Cut);
                }
                connection.spans.push(join);
                return Ok(Some(connection));
            }
        }
        if corner && d <= CURVE_EPS && chord_fits && from.axis.angle_to(&to.axis) > ANGULAR_EPS {
            stats::link_candidate();
            if checks.pivot(from, to)? {
                let mut connection = Connection::new(LinkKind::Pivot);
                connection.spans.push(link_samples(checks, from, to, tag));
                return Ok(Some(connection));
            }
        }
        let angle = from.axis.angle_to(&to.axis);
        if from.axis != to.axis {
            if chord_fits
                && d <= checks.options.transfers.direct_link_max_length
                && angle <= checks.options.clearance.reposition_axis_change
                && angle > ANGULAR_EPS
            {
                stats::link_candidate();
                if checks.pivot(from, to)? {
                    let mut connection = Connection::new(LinkKind::Direct);
                    connection.spans.push(link_samples(checks, from, to, tag));
                    return Ok(Some(connection));
                }
            }
            return Ok(None);
        }
        let margin = checks.options.stock.margin;
        // Travel between the pieces keeps clear of stock the model may not
        // see. The drop onto the next piece's start keeps the margin an
        // approach to a cut has.
        let travel = checks.travel_margin(margin);
        // A pattern that starts a loop where its last pass ended can be off
        // by roundoff. That is the same station, not a move to link.
        if d <= CURVE_EPS {
            stats::link_candidate();
            if previous.cut_here || checks.station_air(to, margin)? {
                return Ok(Some(Connection::new(LinkKind::Direct)));
            }
        }
        // Every translated low connector is at least as long as its chord.
        // A stock-clearing minimum lift remains available through access().
        if !chord_fits {
            return Ok(None);
        }
        // A facing row can run out past the stock and the next row start
        // on the same side. Try the straight step in air before lifting.
        if checks.options.transfers.exterior_row_links {
            let automatic = checks.options.transfers.between == super::Between::Quickest;
            if (to.tip - from.tip).dot(from.axis.get()).abs() <= CURVE_EPS
                && let Some(motion) = Motion::line(from.tip, to.tip, from.axis, MoveKind::Link)
            {
                stats::link_candidate();
                let clear = if automatic {
                    checks.try_exterior_row(motion)?
                } else {
                    checks.exterior_transfer(&[motion])?
                };
                if clear {
                    let mut connection = Connection::new(LinkKind::Direct);
                    connection.add([motion], checks, tag);
                    return Ok(Some(connection));
                }
            }
            if automatic {
                return Ok(None);
            }
        }
        // An offered step belongs to this pair of endpoints only. In
        // particular the chord of an arc can pass straight through an island.
        let proposed = pass.info.finish_link.filter(|link| {
            link.from == previous.pass
                && !previous.reversed
                && previous.split.is_none()
                && pass.split_before.is_none()
                && link.start.distance(from.tip) <= CURVE_EPS
                && link.end.distance(to.tip) <= CURVE_EPS
                && (to.tip - from.tip).dot(from.axis.get()).abs() <= CURVE_EPS
        });
        let curved = pass.info.finish_link.is_some_and(|link| link.via.is_some());
        let same_limits = checks
            .finish_stock
            .is_none_or(|stock| stock.same_pass_limits(previous.pass, pass.info.id));
        // Both straight and curved cutting steps use the same authored
        // distance limits. A chord may still qualify as shorter air travel.
        let can_cut_step = previous.cut_here
            && same_limits
            && previous.lead.motion.is_none()
            && lead.motion.is_none()
            && d > CURVE_EPS;
        if can_cut_step
            && let Some(via) = proposed.and_then(|link| link.via)
            && let Some(stock) = checks.finish_stock
            && let Ok(curve @ Curve3::Arc { normal, .. }) =
                Curve3::arc_through(from.tip, via, to.tip, CURVE_EPS)
            && normal.get().cross(from.axis.get()).length() <= ANGULAR_EPS
            && let motion = (Motion {
                axis: from.axis,
                curve,
                kind: MoveKind::Lead,
            })
            && transfer::cutting_step(checks.options, from, to, &[motion], None)
        {
            stats::link_candidate();
            if stock.link_clear(curve, from.axis, pass.info.id)?
                && checks.checked(motion, true, 0.0)?
            {
                let mut connection = Connection::new(LinkKind::StayDown);
                connection.add([motion], checks, tag);
                return Ok(Some(connection));
            }
        }
        // Rows that cut both ways step from the end of one to the start of
        // the next. The step is a cut like the rows themselves: the flutes
        // may meet stock, and the rest of the tool and the part are checked
        // as on any move.
        let ordinary_step = can_cut_step && !curved;
        // A drive face can end at an open rim. An explicit boundary or
        // obstacle does not authorize an overrun beyond the endpoints.
        if ordinary_step
            && proposed.is_none()
            && checks.finish_stock.is_none()
            && checks.options.transfers.row_turn_extension.is_some()
            && d <= checks.options.turn_reach()
            && turn::permitted(checks.job, previous.split, pass.split_before)
            && let Some(start) = previous.tangent
            && let Some(end) = endpoint_tangent(pass, lead.outermost(), true)
            && let Some(turn) = turn::connect(
                from,
                start,
                to,
                end,
                checks.options,
                crate::pipeline::validation_options(checks.env).continuity,
            )
        {
            stats::link_candidate();
            if checks.path(&turn, checks.material)? {
                let mut connection = Connection::new(LinkKind::StayDown);
                connection.add(turn, checks, tag);
                return Ok(Some(connection));
            }
        }
        if ordinary_step
            && let Some(motion) = Motion::line(from.tip, to.tip, from.axis, MoveKind::Lead)
            && transfer::cutting_step(checks.options, from, to, &[motion], None)
        {
            stats::link_candidate();
            // A pattern with engagement limits holds the step to them, as
            // it does its passes.
            let within_limits = match checks.finish_stock {
                Some(stock) => {
                    (to.tip - from.tip).dot(from.axis.get()).abs() <= CURVE_EPS
                        && stock.link_clear(motion.curve, motion.axis, pass.info.id)?
                }
                None => true,
            };
            if within_limits && checks.checked(motion, true, 0.0)? {
                let mut connection = Connection::new(LinkKind::StayDown);
                connection.add([motion], checks, tag);
                return Ok(Some(connection));
            }
        }
        if checks.options.transfers.spline_stay_down
            && d > CURVE_EPS
            && let Some(start) = previous.tangent
            && let Some(end) = endpoint_tangent(pass, lead.outermost(), true)
        {
            let chord = (to.tip - from.tip) / d;
            // Collinear connectors already have an exact line representation.
            if start.get().dot(chord) < 1.0 - ANGULAR_EPS
                || end.get().dot(chord) < 1.0 - ANGULAR_EPS
            {
                let handle = d / 3.0;
                let control = [
                    from.tip,
                    from.tip + start.get() * handle,
                    to.tip - end.get() * handle,
                    to.tip,
                ];
                if let Ok(curve) = CubicSpline::new(control)
                    && transfer::within_stay_down(checks.options, || curve.length_bounds()[1])
                {
                    stats::link_candidate();
                    if checks.spline_clear(curve, from.axis)? {
                        let mut connection = Connection::new(LinkKind::StayDown);
                        connection.spans.push(Span::Spline {
                            axis: from.axis,
                            curve,
                            kind: MoveKind::Link,
                            feed: checks.job.feeds.for_kind(MoveKind::Link),
                            tag: tag.clone(),
                        });
                        return Ok(Some(connection));
                    }
                }
            }
        }
        if d > 0.0
            && d <= checks.options.transfers.direct_link_max_length
            && let Some(motion) = Motion::line(from.tip, to.tip, from.axis, MoveKind::Link)
        {
            stats::link_candidate();
            // An exact replay of a previously cut chord has no new cutting
            // volume. Source/target order is immaterial for the swept set.
            let retrace = self
                .recent_cuts
                .iter()
                .rev()
                .any(|(a, b)| (*a == from && *b == to) || (*a == to && *b == from));
            if if retrace {
                checks.line_clear(motion)?
            } else {
                checks.checked(motion, false, travel)?
            } {
                let mut connection = Connection::new(LinkKind::Direct);
                connection.add([motion], checks, tag);
                return Ok(Some(connection));
            }
        }
        if d <= CURVE_EPS {
            return Ok(None);
        }
        let h = checks.options.transfers.min_lift_height;
        let mut connection = Connection::new(LinkKind::StayDown);
        match checks.options.transfers.lift_profile {
            LiftProfile::Arc => {
                let chord = to.tip - from.tip;
                let lateral =
                    from.axis.get() - chord * from.axis.get().dot(chord) / chord.length_squared();
                if let Some(up) = chipwise_geom::Unit3::new(lateral)
                    && let Ok(curve) = Curve3::arc_through(
                        from.tip,
                        from.tip.midpoint(to.tip) + up.get() * h.min(d / 2.0),
                        to.tip,
                        CURVE_EPS,
                    )
                {
                    let motion = Motion {
                        axis: from.axis,
                        curve,
                        kind: MoveKind::Link,
                    };
                    if !transfer::within_stay_down(checks.options, || curve.length()) {
                        return Ok(None);
                    }
                    stats::link_candidate();
                    if checks.checked(motion, false, travel)? {
                        connection.add([motion], checks, tag);
                        return Ok(Some(connection));
                    }
                }
            }
            LiftProfile::LiftLineDrop => {
                let a = raised(from, h);
                let b = raised(to, h);
                let Some(shift) = Motion::line(a.tip, b.tip, a.axis, MoveKind::Link) else {
                    return Ok(None);
                };
                let Some(down) = Motion::line(b.tip, to.tip, b.axis, MoveKind::Link) else {
                    return Ok(None);
                };
                if !transfer::within_stay_down(checks.options, || {
                    from.tip.distance(a.tip) + shift.curve.length() + down.curve.length()
                }) {
                    return Ok(None);
                }
                stats::link_candidate();
                if checks.checked(shift, false, travel)?
                    && checks.checked(down, false, margin)?
                    && let Some(lift) =
                        checks.release(from, a, previous.cut_here, MoveKind::Link)?
                {
                    connection.add_withdrawal(lift, checks, previous, tag);
                    connection.add([shift, down], checks, tag);
                    return Ok(Some(connection));
                }
            }
        }
        Ok(None)
    }

    fn access(
        &self,
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
        access: &Access,
        tag: &MoveTag,
        layer_column: Option<Endpoint>,
    ) -> Result<Option<Connection>, PlanError> {
        let target = access.start;
        // The next ramp can start right beside the end of this row.
        // The ordinary minimum-lift estimate prices a separate descent,
        // but at the ramp station there is no descent left to make.
        if matches!(access.selection, EntrySelection::Style { index }
                if matches!(checks.options.entry.styles[index], EntryStyle::RampThroughSkin { .. }))
            && !checks.options.transfers.full_retract_between_pieces
            && checks
                .options
                .clearance
                .minimum_transfer_plane_point
                .is_none()
            && let Some(previous) = self.end
            && previous.pose().axis == target.axis
            && let Some(connection) = self.local_entry(checks, previous, access, tag)?
        {
            return Ok(Some(connection));
        }
        // A retract goes first where it is estimated quicker than staying
        // low; the low ways are then tried only if no retract is clear.
        let retract_first = self.end.is_some_and(|previous| {
            Estimate::new(checks, surface, previous.pose(), target).before(
                checks.options.transfers.between,
                Way::Retract,
                Way::MinimumLift,
            )
        });
        if !retract_first && let Some(connection) = self.low_access(checks, access, tag)? {
            return Ok(Some(connection));
        }
        let pre = self.end.map(Endpoint::pose);
        let changes_axis = pre.is_some_and(|pose| pose.axis != target.axis);
        let distance = checks.options.clearance.retract_distance;
        let clearance_step = 2.0 * checks.radius + checks.options.clearance.safe_distance.max(1.0);
        // Whether some height failed only to withdraw the tool from the
        // previous piece, and whether any failed later than that.
        let mut withdrawal_failed = false;
        let mut failed_after_withdrawal = false;
        let ladder = [0.0, 1.0, 2.0, 4.0].map(|step| (distance + step * clearance_step, true));
        // When the machine met the routes tried so far, one more goes over
        // whatever of it is in the way: up to the machine's own safe height,
        // where it knows one. That may be above the highest rung, or between
        // two rungs when the upper ones leave travel. It is asked for only
        // once every rung has failed. Its failure is not one the refusal
        // explains, so it leaves the withdrawal record alone.
        let machine_rung = std::iter::once_with(|| {
            checks
                .machine_safe_raise(surface, pre.into_iter().chain([target]))
                .filter(|&height| {
                    height > distance
                        && ladder
                            .iter()
                            .all(|&(rung, _)| (rung - height).abs() > CURVE_EPS)
                })
                .map(|height| (height, false))
        })
        .flatten();
        // Raising the transfer can clear a crossing, but a longer axial
        // approach still contains the entire descent we failed to prove.
        // Don't climb just to change how a sweep subdivides that column.
        // The machine may still offer a lower height between two rungs.
        let mut blocked_approach = f64::INFINITY;
        for (height, on_ladder) in ladder.into_iter().chain(machine_rung) {
            if height >= blocked_approach {
                continue;
            }
            stats::link_candidate();
            let via = raise(surface, height);
            let Some(top) = exit(via, target) else {
                continue;
            };
            let approach = if let Some(previous) = layer_column
                && let Some(feed) = Motion::line(top.tip, target.tip, top.axis, MoveKind::Link)
                && checks.withdrawal_above_flutes_is_clear(
                    previous.pose(),
                    checks.stock_top(previous.pose()),
                    0.0,
                )
                && checks.stock_clear(feed, true, 0.0)?
                && checks.line_clear(feed)?
            {
                // A fed return follows the verified cutter column above the
                // last cut while the inter-piece withdrawal still reaches
                // the retract surface.
                Some(vec![feed])
            } else {
                entry::axial_approach(checks, top, target, pre.is_some())?
            };
            let Some(approach) = approach else {
                self.record_descent(top, target);
                blocked_approach = height;
                continue;
            };
            let mut connection = Connection::new(if pre.is_some() {
                LinkKind::FullRetract
            } else {
                LinkKind::Start
            });
            if let Some(previous) = self.end {
                let Some(Withdrawal {
                    top: from_top,
                    rise,
                    axial,
                }) = self.withdraw_previous(checks, via, previous)?
                else {
                    withdrawal_failed |= on_ladder;
                    continue;
                };
                // On a rotary the tool points away from the axis at both
                // ends, and the table turns it round at the clearance
                // radius (#340) to over the start of the cut. An entry
                // that starts beside that is reached along the clearance.
                // Any other change of axis turns the tool at its station,
                // inside a ball of twice its reach.
                let turn = changes_axis
                    .then(|| {
                        let cut = access.moves.last().map_or(target, |motion| motion.end());
                        exit(via, cut)
                            .and_then(|over| Turn::radial(via, from_top, over, checks.radius))
                    })
                    .flatten();
                let turned = match &turn {
                    Some(turn) if !checks.turn(turn)? => {
                        failed_after_withdrawal |= on_ladder;
                        continue;
                    }
                    Some(turn) => ToolPose {
                        tip: turn.end().tip,
                        axis: target.axis,
                    },
                    None if changes_axis && !checks.park(from_top)? => {
                        failed_after_withdrawal |= on_ladder;
                        continue;
                    }
                    None => ToolPose {
                        tip: from_top.tip,
                        axis: target.axis,
                    },
                };
                let Some(route) = transfer(via, turned.tip, top.tip) else {
                    failed_after_withdrawal |= on_ladder;
                    continue;
                };
                let motions = std::iter::once(turned.tip).chain(route).collect::<Vec<_>>();
                let cross = entry::lines(&motions, target.axis, MoveKind::Rapid);
                if !checks.exterior_transfer(&cross)? {
                    failed_after_withdrawal |= on_ladder;
                    continue;
                }
                let departure_tag = super::tag(previous.pass);
                connection.add(rise, checks, &departure_tag);
                connection.add_withdrawal(axial, checks, previous, tag);
                if changes_axis {
                    connection.spans.push(Span::Reposition {
                        from: canonical(from_top),
                        to: canonical(turned),
                        via,
                        reason: RepositionReason::OrientationChange,
                    });
                }
                for chord in cross {
                    let allowed_rapid = !checks.rapid_meets_stock(&chord.curve);
                    let mut tag = tag.clone();
                    let allowed_rapid = if allowed_rapid && checks.options.transfers.rapid_air_links
                    {
                        tag.rapid_clearance_certified = checks.air_rapid(chord)?;
                        tag.rapid_clearance_certified
                    } else {
                        allowed_rapid
                    };
                    connection.add(
                        [Motion {
                            kind: if allowed_rapid {
                                MoveKind::Rapid
                            } else {
                                MoveKind::Link
                            },
                            ..chord
                        }],
                        checks,
                        &tag,
                    );
                }
            }
            connection.add(access.descent(checks, approach)?, checks, tag);
            connection.entry = Some(access.selection);
            return Ok(Some(connection));
        }
        if retract_first && let Some(connection) = self.low_access(checks, access, tag)? {
            return Ok(Some(connection));
        }
        if withdrawal_failed && !failed_after_withdrawal {
            self.withdrawal_blocked.set(true);
        }
        Ok(None)
    }

    /// Into `access` from the end of the previous piece without going up to
    /// the clearance surface: at the entry's height, or just over the stock.
    fn low_access(
        &self,
        checks: &Checks<'_, '_, '_>,
        access: &Access,
        tag: &MoveTag,
    ) -> Result<Option<Connection>, PlanError> {
        let Some(previous) = self.end else {
            return Ok(None);
        };
        if checks.options.transfers.full_retract_between_pieces
            || previous.pose().axis != access.start.axis
        {
            return Ok(None);
        }
        if checks.options.transfers.prefer_local_link
            && let Some(connection) = self.local_entry(checks, previous, access, tag)?
        {
            return Ok(Some(connection));
        }
        stats::link_candidate();
        self.minimum_lift(checks, previous, access, tag)
    }

    fn local_entry(
        &self,
        checks: &Checks<'_, '_, '_>,
        previous: Endpoint,
        access: &Access,
        tag: &MoveTag,
    ) -> Result<Option<Connection>, PlanError> {
        let from = previous.pose();
        let to = access.start;
        let delta = to.tip - from.tip;
        let rise = delta.dot(from.axis.get());
        if rise <= CURVE_EPS {
            return Ok(None);
        }
        // The approach has already certified the entry station and ramp.
        // Lift to its height and verify the actual shift and withdrawal
        // against the current stock before accepting the short route.
        let lifted = raised(from, rise);
        let shift = Motion::line(lifted.tip, to.tip, from.axis, MoveKind::Link);
        if !transfer::within_stay_down(checks.options, || {
            from.tip.distance(lifted.tip) + shift.map_or(0.0, |motion| motion.curve.length())
        }) {
            return Ok(None);
        }
        stats::link_candidate();
        if let Some(shift) = shift
            && !checks.checked(
                shift,
                false,
                checks.travel_margin(checks.options.stock.margin),
            )?
        {
            return Ok(None);
        }
        let Some(withdrawal) = checks.release(from, lifted, previous.cut_here, MoveKind::Link)?
        else {
            return Ok(None);
        };
        let mut connection = Connection::new(LinkKind::StayDown);
        connection.add_withdrawal(withdrawal, checks, previous, tag);
        connection.add(shift, checks, tag);
        connection.add(
            entry::through_air(checks, access.moves.iter().copied())?,
            checks,
            tag,
        );
        connection.entry = Some(access.selection);
        Ok(Some(connection))
    }

    fn minimum_lift(
        &self,
        checks: &Checks<'_, '_, '_>,
        previous: Endpoint,
        access: &Access,
        tag: &MoveTag,
    ) -> Result<Option<Connection>, PlanError> {
        let from = previous.pose();
        let to = access.start;
        let margin = checks.travel_margin(checks.options.stock.margin)
            + checks.options.transfers.min_lift_stock_gap
            + 4.0 * CURVE_EPS;
        // A transfer that may be a rapid is lifted far enough for the rapid
        // margin, so it is not held at feed for want of a fraction of a mm.
        let margin = if checks.options.transfers.rapid_air_links {
            margin.max(checks.rapid_margin() + 4.0 * CURVE_EPS)
        } else {
            margin
        };
        let height = checks.options.transfers.min_lift_height;
        let axis = from.axis.get();
        // A common local height covers both endpoints and the linear
        // transfer. The scene sweep handles part or fixtures above it.
        let rise = checks
            .stock_top(from)
            .max(checks.stock_top(to) + (to.tip - from.tip).dot(axis));
        let a = raised(
            from,
            (rise + margin)
                .max(height)
                .max((to.tip - from.tip).dot(axis) + height),
        );
        let b = raised(to, (a.tip - to.tip).dot(axis).max(height));
        // The two calculations of the common height can differ by roundoff.
        // Reuse the exact withdrawal station and check the resulting approach
        // from it when a transfer would be below canonical move resolution.
        let b = if a.tip.distance(b.tip)
            <= crate::pipeline::validation_options(checks.env).continuity
        {
            a
        } else {
            b
        };
        let shift = Motion::line(a.tip, b.tip, from.axis, MoveKind::Link);
        if shift.is_some()
            && checks
                .options
                .clearance
                .minimum_transfer_plane_point
                .is_some()
        {
            // When a local entry needs a lateral lift, use the operation's
            // full transfer plane. Direct and stay-down paths were tried first.
            return Ok(None);
        }
        if let Some(motion) = shift
            && !checks.exterior_transfer(&[motion])?
        {
            return Ok(None);
        }
        let Some(withdrawal) = checks.release(from, a, previous.cut_here, MoveKind::Retract)?
        else {
            return Ok(None);
        };
        let Some(approach) = entry::axial_approach(checks, b, to, true)? else {
            self.record_descent(b, to);
            return Ok(None);
        };
        let mut connection = Connection::new(LinkKind::MinimumLift);
        connection.add_withdrawal(withdrawal, checks, previous, tag);
        let mut shift_tag = tag.clone();
        let shift = match shift {
            Some(motion)
                if checks.options.transfers.rapid_air_links
                    && checks.lateral_air_rapid(motion)? =>
            {
                shift_tag.rapid_clearance_certified = true;
                Some(Motion {
                    kind: MoveKind::Rapid,
                    ..motion
                })
            }
            motion => motion,
        };
        connection.add(shift, checks, &shift_tag);
        connection.add(access.descent(checks, approach)?, checks, tag);
        connection.entry = Some(access.selection);
        Ok(Some(connection))
    }

    fn withdraw(
        &self,
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
        from: ToolPose,
        cut_here: bool,
    ) -> Result<Option<(ToolPose, Vec<Motion>)>, PlanError> {
        let Some(top) = exit(surface, from) else {
            return Ok(None);
        };
        if !chord_outside(surface, top.tip, top.tip) {
            return Ok(None);
        }
        Ok(checks
            .release(from, top, cut_here, MoveKind::Retract)?
            .map(|motions| (top, motions)))
    }

    /// Only recover a blocked withdrawal. A normal continuation, a
    /// requested lead or an axial exit keeps its original geometry.
    fn withdraw_previous(
        &self,
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
        previous: Endpoint,
    ) -> Result<Option<Withdrawal>, PlanError> {
        let from = previous.pose();
        if let Some((top, axial)) = self.withdraw(checks, surface, from, previous.cut_here)? {
            return Ok(Some(Withdrawal {
                top,
                rise: Vec::new(),
                axial,
            }));
        }
        let (Some(angle), Some(Span::ConstantAxis { axis, moves })) =
            (previous.lift_back_angle, self.spans.last())
        else {
            return Ok(None);
        };
        if *axis != from.axis || moves.last().is_none_or(|last| last.curve.end() != from.tip) {
            return Ok(None);
        }
        let radius = checks.env.assembly.cutter().profile().max_radius();
        for rise in runway::rising_exits(
            moves,
            from,
            radius,
            checks.options.transfers.min_lift_height,
            angle,
        ) {
            stats::link_candidate();
            let lifted = rise.last().expect("a rising exit").end();
            if checks.path(&rise, checks.material)?
                && runway::within_limits(checks, &rise, previous.pass)?
                && let Some((top, axial)) = self.withdraw(checks, surface, lifted, true)?
            {
                return Ok(Some(Withdrawal { top, rise, axial }));
            }
        }
        Ok(None)
    }

    pub(super) fn finish(
        &mut self,
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
    ) -> Result<(), PlanError> {
        if let Some(previous) = self.end {
            let tag = tag(previous.pass);
            if self.pending.is_some() {
                self.leave_run(checks, surface)?;
            }
            let withdrawal = self.departure(checks, surface)?;
            self.spans.extend(
                withdrawal
                    .into_iter()
                    .map(|m| withdrawal_span(m, checks.job, &tag)),
            );
        }
        Ok(())
    }

    /// Check the same final exit an exposed run would use. Take it back
    /// after the check so a subsequent piece can still stay down.
    pub(super) fn prove_finish(
        &mut self,
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
    ) -> Result<(), PlanError> {
        let mark = self.checkpoint(checks.cut_track);
        let diagnostics = checks.link_diagnostics();
        let result = self.finish(checks, surface);
        self.restore(mark, checks.cut_track);
        checks.restore_link_diagnostics(diagnostics);
        result
    }

    fn departure(
        &self,
        checks: &Checks<'_, '_, '_>,
        surface: Clearance,
    ) -> Result<Vec<Motion>, PlanError> {
        let previous = self.end.expect("accepted cut");
        checks.reset_avoid();
        let from = previous.pose();
        let via = raise(surface, checks.options.clearance.retract_distance);
        stats::link_candidate();
        if let Some(mut withdrawal) = self.withdraw_previous(checks, via, previous)? {
            if withdrawal.rise.is_empty() {
                return Ok(withdrawal.axial);
            }
            withdrawal.rise.extend(withdrawal.axial);
            return Ok(withdrawal.rise);
        }
        if let Some(error) = checks.avoid_error(previous.pass) {
            return Err(error);
        }
        let machine = checks
            .machine_refusal(|| Ok(self.withdraw_previous(checks, via, previous)?.is_some()))?;
        Err(machine.unwrap_or_else(|| {
            let mut error = checks.error(from.tip, PlanErrorKind::CollisionUnresolved,
                "No admissible final retract clears this piece. Check the exit lead, tool reach and workholding.");
            error.link_refusal = Some(LinkRefusal::FinalRetract);
            error
        }))
    }
}

pub(super) fn endpoint_tangent(
    pass: &ResolvedPass,
    lead: Option<Motion>,
    incoming: bool,
) -> Option<Unit3> {
    if pass.info.wear.is_some() {
        return None;
    }
    let index = if incoming { 0 } else { pass.samples.len() - 2 };
    let pair = &pass.samples[index..=index + 1];
    let curve = lead.map_or_else(|| resolved_curve(pass, index, pair), |motion| motion.curve);
    let length = curve.length();
    (length > CURVE_EPS).then(|| curve.tangent_at(if incoming { 0.0 } else { length }))
}

fn link_samples(checks: &Checks<'_, '_, '_>, from: ToolPose, to: ToolPose, tag: &MoveTag) -> Span {
    let samples = [from, to]
        .into_iter()
        .map(|pose| PoseSample {
            tip: pose.tip,
            axis: pose.axis,
            kind: MoveKind::Link,
            feed: checks.job.feeds.for_kind(MoveKind::Link),
            contact: None,
            tag: tag.clone(),
        })
        .collect();
    Span::Simultaneous {
        samples,
        rule: InterpRule::TipLinearAxisSlerp,
    }
}

fn valid_lead(
    checks: &Checks<'_, '_, '_>,
    lead: Lead,
    incoming: bool,
    cutting: bool,
) -> Result<bool, PlanError> {
    Ok(lead_block(checks, lead, incoming, cutting, false)?.is_none())
}

/// Why a lead candidate was passed over, and what was in its way when that
/// was asked for and the start or the motion was blocked.
type Rejection = (LeadBlock, Option<LeadObstacle>);

/// The first check a lead candidate fails, or `None` for a lead that passes.
/// A lead is held out of the part as an entry is: it may sit as deep as
/// the cut pose it joins. With `explain`, a blocked candidate also says
/// what was in its way; that is worked out only once a check has failed.
fn lead_block(
    checks: &Checks<'_, '_, '_>,
    lead: Lead,
    incoming: bool,
    cutting: bool,
    explain: bool,
) -> Result<Option<Rejection>, PlanError> {
    let joined = if incoming {
        lead.motions(true).last().map(Motion::end)
    } else {
        lead.motions(false).next().map(Motion::start)
    };
    match joined {
        Some(cut) => checks.joining(&[cut], || {
            lead_block_checked(checks, lead, incoming, cutting, explain)
        }),
        None => lead_block_checked(checks, lead, incoming, cutting, explain),
    }
}

fn lead_block_checked(
    checks: &Checks<'_, '_, '_>,
    lead: Lead,
    incoming: bool,
    cutting: bool,
    explain: bool,
) -> Result<Option<Rejection>, PlanError> {
    stats::link_candidate();
    // A motion that failed is checked again, in the same order and within
    // the same hold on the part, to find which check stopped it.
    let path = |motion: Motion, cutting: bool, margin: f64| -> Result<Rejection, PlanError> {
        let obstacle = explain
            .then(|| checks.obstacle(motion, cutting, margin))
            .transpose()?;
        Ok((LeadBlock::Path, obstacle))
    };
    if checks.options.leads.cutting {
        if lead.motion.is_some() && !entry::air(checks, lead.outer)? {
            // Open air is judged against stock alone.
            return Ok(Some((
                LeadBlock::Start,
                explain.then_some(LeadObstacle::Stock),
            )));
        }
        for motion in lead.motions(incoming) {
            if !checks.checked(motion, true, 0.0)? {
                return path(motion, true, 0.0).map(Some);
            }
        }
        return Ok(None);
    }
    let margin = checks.options.stock.margin;
    for motion in lead.motions(incoming) {
        if !checks.checked(motion, cutting, margin)? {
            return path(motion, cutting, margin).map(Some);
        }
    }
    Ok(None)
}

/// Whether an outside extension, a single line ending at the cut, sweeps no
/// stock until the cutter comes within its own radius and the stock margin
/// of the cut's start.
fn extension_in_air(checks: &Checks<'_, '_, '_>, moves: &[Motion]) -> Result<bool, PlanError> {
    let [motion] = moves else {
        return Ok(false);
    };
    let (from, to) = (motion.curve.start(), motion.curve.end());
    let length = from.distance(to);
    let reach = checks.env.assembly.cutter().profile().max_radius() + checks.options.stock.margin;
    if length <= reach {
        return Ok(false);
    }
    let Some(approach) = Motion::line(
        from,
        from + (to - from) * ((length - reach) / length),
        motion.axis,
        motion.kind,
    ) else {
        return Ok(false);
    };
    checks.stock_clear(approach, false, 0.0)
}
