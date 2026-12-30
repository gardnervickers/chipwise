//! Shared part-frame linking, entry and ordering for CAM strategies.

mod approval;
mod attachment;
mod check;
pub(crate) use check::SplinePoseCurve;
mod clearance;
mod cleared_plane;
mod commands;
mod conformance;
mod cycles;
mod delivery;
mod entry;
mod finish_stock;
mod in_piece;
mod lead;
mod limits;
mod links;
mod live;
mod options;
mod order;
mod prepared;
mod progress;
mod recovery;
mod rim;
mod routes;
mod runway;
mod seam;
mod stock;
mod timing;
mod trim;

pub(crate) use approval::certify_offer;
pub use approval::{certify_stock_before_expansion, certify_stock_path, stock_clock_valid};
pub use clearance::{ContactPoseClearance, lowering_clearance};
pub use cleared_plane::ClearedPlane;
pub use commands::{StockCommandKey, stock_command_key};
pub use options::{
    Between, ClearanceChoice, ClearanceOptions, EntryOptions, EntryProbe, EntryStyle,
    FinishStockLimits, LeadLog, LeadOptions, LeadShape, LeadSide, LeadStyle, LiftProfile,
    LinkOptions, LinkRuntime, OrderingMode, RouteReceipt, ScheduleOptions, StockLinking,
    StockOptions, TransferOptions, WindingBalance,
};
pub use prepared::{
    DecodedPreparedLeg, PreparedAudit, PreparedIntent, PreparedLeg, PreparedSource, PreparedStream,
    PreparedTurn,
};
pub use stock::travel_clearance;
pub use timing::{TimingLog, TransferTiming};

use std::{
    borrow::Cow,
    sync::atomic::{AtomicU64, AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use chipwise_contact::{ClearanceChecker, ContactError, DistanceSource, SweepOptions, ToolPose};
use chipwise_geom::{Aabb3, Point3, TriMesh, tolerance::ToleranceUse};
use chipwise_stockview::{
    AnalyticStock, LocalClearanceStats, LocalStockClearance, StockBlank, StockError, StockView,
};
use chipwise_toolpath::{Clearance, Move, MoveTag, Span, Toolpath};
use serde::{Deserialize, Serialize};

use crate::pipeline::{
    CutAudit, Linked, Linker, OmittedCut, OpInput, Owed, PathCollision, PlanEnv, PlanError,
    PlanErrorKind, ResolvedPass, ResolvedPasses, SplitReason, Stage, audit_cuts, resolved_spans,
    stats, validate_resolved_curves, validation_options,
};
use crate::select::obstacles::AvoidMeshes;

use self::{
    check::{Checks, EntryScreen, LineCertificates, LinkAvoids, Motion, SupportCache},
    clearance::{assembly_radius, clearance_surface},
    live::LiveStock,
    order::reverse_piece,
    stock::{LocalStock, corners},
};

#[cfg(test)]
#[path = "../../tests/link/mutations.rs"]
mod mutations;

#[cfg(test)]
#[derive(Clone, Copy, Default, PartialEq)]
enum TestFault {
    #[default]
    None,
    IgnoreStock,
    SkipStockCommits,
    IgnoreStockMargin,
    IgnoreLinkStock(TestLink),
    IgnoreLinkStockMargin(TestLink),
}

#[cfg(test)]
#[derive(Clone, Copy, PartialEq)]
struct TestLink {
    from: Point3,
    to: Point3,
}

#[cfg(test)]
impl TestLink {
    fn has_endpoints(self, from: Point3, to: Point3) -> bool {
        (self.from == from && self.to == to) || (self.from == to && self.to == from)
    }
}

/// Accepted connection into a resolved piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    /// First approach into the operation.
    Start,
    /// Short fed chord through cleared space.
    Direct,
    /// Small-lift link in air or a fed connection within the finishing region.
    StayDown,
    /// Local retraction and approach over stock support.
    MinimumLift,
    /// Link via the operation clearance surface.
    FullRetract,
    /// Axis-only pivot through cleared space.
    Pivot,
}

#[derive(Default)]
struct LinkProfile {
    // Accepted links, certificate calls, and maximum certificate calls for one piece.
    by_kind: [(usize, usize, usize); 6],
    retry_queries: usize,
    stock_certificate_hits: usize,
    commit_time: Duration,
    finish_time: Duration,
}

impl LinkProfile {
    fn accept(&mut self, kind: LinkKind, queries: usize) {
        let (links, total, max) = &mut self.by_kind[kind as usize];
        *links += 1;
        *total += queries;
        *max = (*max).max(queries);
    }

    fn log(self, op: &str, commits: usize, queries: usize) {
        let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
        eprintln!(
            "chipwise-camcore: {op} links [start, direct, stay-down, minimum-lift, full-retract, pivot] {:?} (links, certs, max certs/link), {queries} sweep/bound certs, {} on retries, {} cached stock certs, {commits} stock commits in {:.3?}, finish-stock passes and entries in {:.3?}, load {}",
            self.by_kind,
            self.retry_queries,
            self.stock_certificate_hits,
            self.commit_time,
            self.finish_time,
            load.trim()
        );
    }
}

/// Accepted lead fallback.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeadSelection {
    /// Selection explicitly allows the unmodified cut endpoint.
    None,
    /// All requested lateral candidates failed. The endpoint is used with an axial approach or withdrawal.
    Axial,
    /// A configured style was accepted.
    Style {
        /// Zero-based position in the style list.
        index: usize,
        /// Scale applied to the configured size.
        scale: f64,
    },
}

/// Why a lead candidate was passed over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeadBlock {
    /// The outer end of the lead is not in air.
    Start,
    /// The lead's own motion is not clear: stock, the part, the workholding
    /// or a machine body is in its way, or it cannot be built at that size.
    Path,
    /// The lead is clear, but no approach to its start or withdrawal from
    /// its end is.
    Approach,
}

/// What was in the way of a lead candidate passed over: the first check its
/// motion fails, in the order the linker checks them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeadObstacle {
    /// The cutter would meet stock: in-process material it may not cut
    /// on that motion, or the outer end of the lead stands in stock.
    Stock,
    /// The cutter would cut into the part, or into a zone of it kept clear.
    Part,
    /// A fixture, clamp or vise.
    Workholding,
    /// The tool's neck, shank or holder, or the spindle nose, would meet
    /// stock or the part.
    Holder,
    /// A fixed machine body.
    Machine,
    /// A zone set to be kept clear.
    AvoidZone,
    /// The motion could not be built, or the check that stopped it could
    /// not be told apart again.
    Unknown,
}

/// Accepted approach into a lead or piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntrySelection {
    /// Axial feed approach through air.
    Air,
    /// A configured solid-stock entry was accepted.
    Style {
        /// Zero-based position in the entry list.
        index: usize,
    },
    /// A checked ramp within the surviving part of a fixture-clipped pass.
    FixtureRamp,
    /// A fed drop beside stock that only the cutter's rim touches.
    DropBesideStock,
    /// A clear descent inside a straight stroke, then a ramp to the
    /// finishing skin at its start and the original axial plunge.
    RampToDrop,
    /// A fed approach from air through the finishing skin alone.
    DropThroughSkin,
    /// A fed drop down a column the operation has already cut, then a
    /// plunge through the rest.
    DropDownOwnColumn,
}

/// Accepted choices in execution order, attributed to the original piece.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PieceLinkReport {
    /// Index in the supplied resolved pass list. Surviving stretches of
    /// the same input piece share this index after stock clipping.
    pub piece_index: usize,
    /// Stable operation-local pass ID.
    pub pass_id: u32,
    /// Whether the piece was executed in reverse.
    pub reversed: bool,
    /// Connector into the piece.
    pub incoming: LinkKind,
    /// Lead-in choice.
    pub lead_in: LeadSelection,
    /// Lead-out choice.
    pub lead_out: LeadSelection,
    /// Entry when the connector included an approach.
    pub entry: Option<EntrySelection>,
    /// Why the first lead-in candidate passed over was, when one was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_in_blocked: Option<LeadBlock>,
    /// Why the first lead-out candidate passed over was, when one was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_out_blocked: Option<LeadBlock>,
    /// What was in the way of the first lead-in candidate passed over,
    /// for a candidate whose start or motion was blocked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_in_obstacle: Option<LeadObstacle>,
    /// What was in the way of the first lead-out candidate passed over,
    /// for a candidate whose start or motion was blocked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_out_obstacle: Option<LeadObstacle>,
    /// Where the lead-in joins the cut, in the part frame, when a lead-in
    /// candidate was passed over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_in_at: Option<Point3>,
    /// Where the lead-out leaves the cut, in the part frame, when a
    /// lead-out candidate was passed over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_out_at: Option<Point3>,
}

/// Diagnostic report for the accepted plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkReport {
    /// Number of additional complete-itinerary trials, including rejected
    /// alternatives. No optimality or machine feasibility is implied.
    #[serde(default)]
    pub trials: usize,
    /// Base clearance geometry before retract allowance and any local raise.
    pub clearance: Clearance,
    /// Decisions in execution order.
    pub pieces: Vec<PieceLinkReport>,
    /// Number of sweep and bounded-displacement clearance queries, including retries.
    pub swept_queries: usize,
    /// Number of rolling stock snapshots accepted.
    pub stock_commits: usize,
    /// Cuts left out of the path: a band's partial coverage first, then
    /// each piece left out, in schedule order.
    pub omitted: Vec<OmittedCut>,
}

/// Borrow the ordered pieces of one link attempt for display only.
/// They have no connectors and may still be omitted or refused.
pub type DraftObserver<'a> = dyn Fn(&[ResolvedPass]) + Sync + 'a;

type LinkOutcome = (Vec<Span>, LinkReport, Vec<PathCollision>);

/// One search over a fixed scene and an immutable incoming stock view.
/// Never shared with another operation or link request.
#[derive(Default)]
struct SearchProofs {
    scene: LineCertificates,
    incoming: finish_stock::Lines,
}

/// Default production linker for chart-based and simultaneous strategies.
#[derive(Clone)]
pub struct StandardLinker<'a> {
    options: LinkOptions,
    stock: Option<&'a dyn StockView>,
    retract_support: Vec<&'a [Point3]>,
    local_stock: bool,
    draft: Option<&'a DraftObserver<'a>>,
    #[cfg(test)]
    test_fault: TestFault,
}

/// What the linker still checks on the cutting moves it emits, beyond stock.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CutClearance<'a> {
    /// Sweep every cutting move in the fixed scene and the job's avoid zones.
    Unchecked,
    /// The pipeline checked each cutting move as supplied. Sweep what it
    /// still needs here, and any arc or helix emitted reversed. With
    /// `shortcuts`, entries may be screened and retraced cuts not swept
    /// again in the fixed scene.
    Resolved {
        owed: Owed,
        shortcuts: bool,
        prepared_contacts: &'a [(usize, usize)],
    },
    /// Leave fixed-scene sweeps to the preview's final audit of the emitted
    /// path. Avoid zones are still swept.
    OnPreviewPath,
}

/// Sparse, source-ordered pairs of original directed occurrences.
#[derive(Default)]
struct PreparedContacts<'a> {
    passes: &'a [ResolvedPass],
    successors: &'a [(usize, usize)],
}

impl PreparedContacts<'_> {
    fn next(&self, pass: &ResolvedPass, item: order::PieceOrder) -> Option<usize> {
        if item.reversed {
            return None;
        }
        let pair = self
            .successors
            .binary_search_by_key(&item.index, |&(from, _)| from)
            .ok()?;
        std::ptr::eq(&self.passes[item.index], pass).then_some(self.successors[pair].1)
    }

    fn is_next(&self, next: Option<usize>, pass: &ResolvedPass) -> bool {
        next.is_some_and(|index| std::ptr::eq(&self.passes[index], pass))
    }
}

impl CutClearance<'_> {
    fn audit(self) -> CutAudit {
        match self {
            Self::Unchecked => CutAudit::ALL,
            Self::Resolved { owed, .. } => CutAudit::proven(owed),
            Self::OnPreviewPath => {
                let avoid = Owed {
                    scene: false,
                    avoid: true,
                };
                CutAudit {
                    supplied: avoid,
                    changed: avoid,
                }
            }
        }
    }
}

impl<'a> StandardLinker<'a> {
    /// The policy this linker certifies moves against.
    pub fn options(&self) -> &LinkOptions {
        &self.options
    }

    /// Select the linking policy and the initial fixed stock snapshot.
    pub fn new(options: LinkOptions, stock: Option<&'a dyn StockView>) -> Self {
        Self {
            options,
            stock,
            retract_support: Vec::new(),
            local_stock: false,
            draft: None,
            #[cfg(test)]
            test_fault: TestFault::None,
        }
    }

    /// Require full automatic withdrawals to clear these part-frame meshes.
    /// The actual surface is resolved from the scheduled cuts. Callers
    /// register the obstacles separately for collision and lower-link checks.
    pub fn with_retract_support(mut self, meshes: impl IntoIterator<Item = &'a TriMesh>) -> Self {
        self.retract_support = meshes.into_iter().map(TriMesh::vertices).collect();
        self
    }

    /// Observe this linker's resolved schedule only. Derived linkers,
    /// entry probes and calls supplying unchecked cuts do not report.
    pub fn with_draft_geometry<'b>(&'b self, draft: &'b DraftObserver<'b>) -> StandardLinker<'b> {
        StandardLinker {
            draft: Some(draft),
            ..self.clone()
        }
    }

    /// Use local stock certificates before materializing a boundary mesh.
    /// Intended for fixed-axis operations with short clearance queries.
    /// Replay batches only when a subsequent batch needs their stock.
    pub fn with_local_stock(&self) -> Self {
        Self {
            local_stock: true,
            draft: None,
            ..self.clone()
        }
    }

    #[cfg(test)]
    fn with_test_fault(mut self, fault: TestFault) -> Self {
        self.test_fault = fault;
        self
    }

    /// Planning and linking must use the same incoming material. An
    /// independently wrapped snapshot may stand in for the environment
    /// only when both providers can name the same continuous history.
    fn check_stock(&self, job: &OpInput<'_>, env: &PlanEnv<'_>) -> Result<(), PlanError> {
        let reason = match (env.stock, self.stock) {
            (Some(input), Some(own)) if !std::ptr::eq(input, own) => {
                let key = |view: &dyn StockView| view.continuous_stock()?.fingerprint();
                if key(input).is_some_and(|id| key(own) == Some(id)) {
                    return Ok(());
                }
                "The linker's incoming stock differs from the planning environment."
            }
            (None, None)
                if env
                    .scene
                    .obstacles()
                    .any(|body| body.kind == chipwise_contact::ObstacleKind::Stock) =>
            {
                "A stock obstacle needs its incoming stock view."
            }
            _ => return Ok(()),
        };
        Err(PlanError::new(
            &job.op,
            Stage::Linking,
            None,
            PlanErrorKind::CollisionUnresolved,
            reason,
        ))
    }

    /// Link checked pieces and report the ordering and accepted fallback choices.
    pub fn link_with_report(
        &self,
        passes: &[ResolvedPass],
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
    ) -> Result<(Vec<Span>, LinkReport), PlanError> {
        self.link_pieces(passes, job, env, CutClearance::Unchecked)
            .map(|(spans, report, _)| (spans, report))
    }

    /// Leave fixed-scene cutting move checks to the preview's final sweep.
    /// A cut whose shank and holder cannot be certified clear of the stock
    /// is kept, with a finding where on its emitted moves. Avoid zones,
    /// emitted connectors, entries and exits still use the normal checks.
    pub(crate) fn link_for_preview(
        &self,
        passes: &[ResolvedPass],
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
    ) -> Result<(Vec<Span>, LinkReport, Vec<PathCollision>), PlanError> {
        self.link_pieces(passes, job, env, CutClearance::OnPreviewPath)
    }

    fn link_pieces(
        &self,
        passes: &[ResolvedPass],
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        cuts: CutClearance<'_>,
    ) -> Result<(Vec<Span>, LinkReport, Vec<PathCollision>), PlanError> {
        self.check_stock(job, env)?;
        // Without a mutable linker stock, retain the conservative solid
        // search enclosure. The exact incoming state still comes from the
        // environment for every candidate and final approval.
        job_check(passes, job, env, &self.options)?;
        let (mut schedule, mut regions) = order::scheduled(passes, job, env, &self.options)?;
        if self.options.schedule.allow_reseam && !self.options.transfers.prefer_local_link {
            seam::mark_loops(passes, &mut schedule.steps);
        }
        let positioned = order::positioned(&schedule, job, env, &self.options, &mut regions)?;

        // Each cutting move is swept once, as emitted, before any piece is
        // linked. Links, retries and the fallback below rely on it. Only an
        // arc or helix emitted reversed can owe more than a move emitted as
        // supplied, so a piece is looked at, and copied reversed, only when
        // it owes something.
        let audit = cuts.audit();
        let avoid = !job.selection().avoid.is_empty();
        let supplied = audit.supplied.any(avoid);
        let changed = audit.changed.any(avoid);
        let pieces: Vec<_> = schedule
            .steps
            .iter()
            .filter_map(|item| {
                let pass = &passes[item.index];
                let reversed = item.reversed
                    && (supplied || changed)
                    && pass
                        .curves
                        .iter()
                        .any(|curve| !matches!(curve, chipwise_geom::Curve3::Line { .. }));
                if reversed {
                    Some((Cow::Owned(reverse_piece(pass)), true))
                } else {
                    supplied.then_some((Cow::Borrowed(pass), false))
                }
            })
            .collect();
        let pieces: Vec<_> = pieces
            .iter()
            .map(|(pass, reversed)| (pass.as_ref(), *reversed))
            .collect();
        audit_cuts(&pieces, job, env, audit)?;
        let sweeps = order::rows::candidates(&schedule, &self.options, job, env)?;
        if let Some(report) = self.draft
            && matches!(cuts, CutClearance::Resolved { .. })
            && self.options.runtime.entry_probe.is_none()
            && !schedule.steps.is_empty()
        {
            env.cancellation.check(&job.op, Stage::Linking)?;
            let ordered: Vec<_> = sweeps
                .first()
                .map_or(&schedule.steps, |s| &s.steps)
                .iter()
                .map(|item| {
                    let piece = &passes[item.index];
                    if item.reversed {
                        reverse_piece(piece)
                    } else {
                        piece.clone()
                    }
                })
                .collect();
            report(&ordered);
            env.cancellation.check(&job.op, Stage::Linking)?;
        }
        let check = || env.cancellation.check(&job.op, Stage::Linking);
        let proofs = SearchProofs::default();
        let link = |route: &routes::Route<'_>| {
            let result = self.link_once(passes, route, job, env, cuts, &proofs);
            if self.options.transfers.prefer_local_link
                && result.as_ref().is_err_and(|error| {
                    matches!(
                        error.kind,
                        PlanErrorKind::CollisionUnresolved | PlanErrorKind::NoAdmissibleEntry
                    )
                })
            {
                // A bare exit may make a later connection unavailable. Reuse the
                // resolved cuts and try the configured leads from the same incoming
                // snapshot. The speculative rolling commits were private.
                let mut fallback = Self {
                    draft: None,
                    ..self.clone()
                };
                fallback.options.transfers.prefer_local_link = false;
                return fallback.link_once(passes, route, job, env, cuts, &proofs);
            }
            result
        };
        let chosen = routes::choose(
            &schedule,
            &mut regions,
            &sweeps,
            positioned.as_deref(),
            &self.options,
            cuts == CutClearance::OnPreviewPath,
            check,
            link,
        )?;
        if let Some(log) = &self.options.runtime.lead_log {
            log.record(&chosen.1.pieces);
        }
        Ok(chosen)
    }

    /// Link `passes` in the order of `schedule`, whose cutting moves have
    /// all been checked as `cuts` says.
    fn link_once(
        &self,
        passes: &[ResolvedPass],
        route: &routes::Route<'_>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        cuts: CutClearance<'_>,
        proofs: &SearchProofs,
    ) -> Result<(Vec<Span>, LinkReport, Vec<PathCollision>), PlanError> {
        let schedule = route.steps;
        // The pipeline checked each piece in this fixed scene before linking,
        // in a way entries and retraces may lean on.
        let resolved = matches!(
            cuts,
            CutClearance::Resolved {
                shortcuts: true,
                ..
            }
        );
        let avoid_meshes =
            AvoidMeshes::for_job(job, env.part, Stage::Linking, env.tolerance.total())?;
        let avoids = avoid_meshes
            .as_ref()
            .map(|meshes| meshes.scenes(job, Stage::Linking, env.scene.backend()))
            .transpose()?;
        let witness = passes
            .first()
            .and_then(|pass| pass.samples.first())
            .map(|s| s.tip);
        let probe = self.options.runtime.entry_probe.as_ref();
        let inconclusive = || {
            PlanError::new(
                &job.op,
                Stage::Linking,
                witness,
                PlanErrorKind::InvalidInput,
                "The finishing entry probe was inconclusive.",
            )
        };
        let rolling = self.options.stock.linking == StockLinking::Rolling;
        // A discovery probe cannot rely on a speculative removal.
        let mode = if probe.is_some() {
            StockLinking::Incoming
        } else {
            self.options.stock.linking
        };
        let on_demand = mode == StockLinking::OnDemand;
        let schedule = if probe.is_some() {
            if rolling || self.options.transfers.prefer_local_link {
                return Err(inconclusive());
            }
            let prefix = order::stable_prefix_len(
                passes,
                schedule,
                job,
                env,
                self.options.schedule.ordering,
            )?;
            // A later peer may take the place of an entry the fixed
            // prefix could not reach. Only invariant prefixes can refuse.
            let prefix = schedule[..prefix]
                .iter()
                .enumerate()
                .take_while(|(i, s)| {
                    !s.movable_start()
                        && !self.options.schedule.allow_reverse
                        && (self.options.schedule.ordering != OrderingMode::ByRegion
                            || schedule.get(*i + 1).is_some_and(|next| {
                                passes[next.index].info.depth < passes[s.index].info.depth
                            }))
                })
                .count();
            if prefix == 0 {
                return Err(inconclusive());
            }
            &schedule[..prefix]
        } else {
            schedule
        };
        let error = |error: StockError| {
            PlanError::new(
                &job.op,
                Stage::Linking,
                witness,
                PlanErrorKind::CollisionUnresolved,
                format!(
                    "Cannot certify in-process stock. Check the stock model and tool assembly. {error}"
                ),
            )
        };
        let radius = assembly_radius(env.assembly);
        let local_scope = self.options.stock.local_clearance.then(|| {
            let tips = Aabb3::from_points(
                passes
                    .iter()
                    .flat_map(|pass| pass.samples.iter().map(|sample| sample.tip)),
            );
            passes
                .iter()
                .flat_map(|pass| &pass.curves)
                .fold(tips, |bounds, curve| bounds.union(&curve.bounds()))
                .expanded(radius + self.options.stock.margin)
        });
        let local_incoming = self
            .stock
            .zip(local_scope)
            .and_then(|(stock, scope)| LocalStockClearance::new(stock, scope));
        let probe_stock = self.stock.filter(|_| {
            probe.is_some()
                && !self.local_stock
                && local_incoming.is_none()
                && avoids.is_none()
                && resolved
                && passes
                    .iter()
                    .flat_map(|pass| &pass.samples)
                    .all(|s| s.axis == chipwise_geom::Unit3::Z)
        });
        // The probe stands in for the distance source only where the two
        // have the same box.
        let probe_bounds = probe_stock
            .filter(|stock| stock.boundary_within_bounds())
            .and_then(StockView::material_bounds);
        let probe_stock = probe_stock.filter(|_| probe_bounds.is_some());
        let backend = env.scene.backend();
        let initial = self
            .stock
            .filter(|_| local_incoming.is_none() && !self.local_stock && probe_stock.is_none())
            .map(|stock| stock.clearance_scenes(backend))
            .transpose()
            .map_err(error)?;
        let stock_support: Vec<_> = match (&local_incoming, &initial) {
            (Some(stock), _) => corners(stock.bounds()).into_iter().collect(),
            (None, Some(stock)) => stock
                .source
                .bounds()
                .into_iter()
                .flat_map(corners)
                .collect(),
            (None, None) if let Some(stock) = self.stock.filter(|_| self.local_stock) => stock
                .material_bounds()
                .into_iter()
                .flat_map(corners)
                .collect(),
            (None, None) if let Some(bounds) = probe_bounds => corners(bounds).into(),
            (None, None) => env.bound_vertices(env.stock_bounds()).collect(),
        };
        let stock_bounds = (!stock_support.is_empty()).then(|| Aabb3::from_points(&stock_support));
        let stock_blank = self.stock.and_then(StockView::enclosing_blank);
        // In the absence of an occupancy source, use a solid enclosing box
        // as a conservative narrow-phase model. The support projections of
        // the supplied enclosure vertices can still certify exterior paths.
        let virtual_stock = if self.stock.is_none() {
            stock_bounds
                .filter(|bounds| bounds.extent().min_element() > 0.0)
                .map(|bounds| AnalyticStock::new(StockBlank::Box(bounds), env.tolerance.total()))
                .transpose()
                .map_err(error)?
        } else {
            None
        };
        let virtual_scenes = virtual_stock
            .as_ref()
            .map(|stock| stock.clearance_scenes(backend))
            .transpose()
            .map_err(error)?;
        let fixture_relink = passes.iter().any(ResolvedPass::has_fixture_split);
        // Every snapshot this linker checks against shares the incoming
        // stock's sampling; the virtual box stands in for no stock and is exact.
        let travel_clearance = travel_clearance(self.stock, env.tolerance.total());
        let fixture_support = fixture_relink.then(|| env.fixture_bounds().flat_map(corners));
        let part_vertices = env.part.vertices();
        let support: Vec<_> = part_vertices
            .iter()
            .copied()
            .chain(stock_support.iter().copied())
            .chain(avoid_meshes.iter().flat_map(AvoidMeshes::support))
            .chain(fixture_support.into_iter().flatten())
            .collect();
        let stock_range = part_vertices.len()..part_vertices.len() + stock_support.len();
        // A round proof follows the stock through a change of part frame.
        // Without a proof the corners stand.
        let round = || match &initial {
            Some(stock) => stock.source.round_enclosure(),
            None => self.stock?.distance_source().ok()?.round_enclosure(),
        };
        let surface = clearance_surface(
            passes,
            job,
            env,
            &support,
            stock_range,
            round,
            stock_blank,
            self,
        )?;
        let bands = env.assembly.bounding_cylinders();
        let count = AtomicUsize::new(0);
        let support_cache = SupportCache::default();
        let levels = limits::Levels::new(job, env, passes)?;
        let cut_track = check::CutTrack::default();
        let fixed = ClearanceChecker::new(
            env.scene,
            env.assembly,
            SweepOptions {
                tolerance: env.tolerance.total(),
                ..SweepOptions::default()
            },
        )
        .map_err(|err| contact_error(job, witness, err))?;
        let mut state = links::State::default();
        state.findings = (cuts == CutClearance::OnPreviewPath).then(Vec::new);
        let mut progress = progress::Progress::new(self, job, env, mode);
        let profile = std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some();
        let mut local_profile =
            (profile && local_scope.is_some()).then(LocalClearanceStats::default);
        let mut link_profile = profile.then(LinkProfile::default);
        let add_local_stats = |total: &mut LocalClearanceStats, stock: &LocalStockClearance<'_>| {
            let batch = stock.stats();
            total.cache_hits += batch.cache_hits;
            total.cache_misses += batch.cache_misses;
            total.outside_scope += batch.outside_scope;
        };
        let pass_limits = finish_stock::PassLimits::new(passes, self.options.stock.finish, job)?;
        let retract_options = route.withdraw.map(|_| {
            let mut policy = self.options.clone();
            policy.transfers.full_retract_between_pieces = true;
            policy
        });
        let mut cursor = 0;
        let mut recovery = recovery::Recovery::default();
        while cursor < schedule.len() {
            let chunk =
                &schedule[cursor..cursor + progress.batch_size.min(schedule.len() - cursor)];
            let batch = progress.begin();
            let from = batch.end();
            debug_assert_eq!(from, state.spans.len());
            let restart = 'batch: {
                // The clearance source follows the latest accepted snapshot.
                // Until a batch commits, its uncut predecessor is conservative.
                let successor = progress.successor();
                let local_successor = successor
                    .zip(local_scope)
                    .and_then(|(stock, scope)| LocalStockClearance::new(stock, scope));
                let scoped = if successor.is_some() {
                    local_successor.as_ref()
                } else {
                    local_incoming.as_ref()
                };
                // Other routes can move a loop seam but still cut most of
                // the same lines. Only share their finish checks before any
                // speculative removal. A successor owns its own batch.
                let batch_lines = finish_stock::Lines::default();
                let lines = if successor.is_some() {
                    &batch_lines
                } else {
                    &proofs.incoming
                };
                let finish_check = self
                    .options
                    .stock
                    .finish
                    .map(|limits| {
                        finish_stock::Check::new(
                            job,
                            env,
                            successor.or(self.stock),
                            scoped,
                            limits,
                            &pass_limits,
                            lines,
                            self.options.stock.finish_wall,
                            witness,
                        )
                    })
                    .transpose()?;
                let finish_stock = finish_check.as_ref();
                let local_view = successor
                    .or(self.stock)
                    .filter(|_| self.local_stock || scoped.is_some());
                let updated = successor
                    .filter(|_| local_view.is_none())
                    .map(|stock| stock.clearance_scenes(backend))
                    .transpose()
                    .map_err(error)?;
                let stock = if local_view.is_none() {
                    updated
                        .as_deref()
                        .or(initial.as_deref())
                        .or(virtual_scenes.as_deref())
                } else {
                    None
                };
                // Entries and axial moves read their heights from the stock
                // this batch is checked against.
                let live = successor
                    .or(self.stock)
                    .zip(stock_bounds)
                    .map(|(stock, bounds)| {
                        LiveStock::new(
                            stock,
                            bounds,
                            env.assembly.cutter().profile().max_radius(),
                            env.admissible
                                .machine()
                                .map(|machine| &machine.setup.work_from_part),
                        )
                    });
                let probe_scenes;
                let local = local_view.map(|stock| {
                    LocalStock::new(stock, self.local_stock, env.scene.backend()).with_scope(scoped)
                });
                let proof = successor
                    .or(self.stock)
                    .or(env.stock)
                    .map(|stock| {
                        chipwise_stockview::motion::StockMotion::for_path(stock, env.assembly)
                            .map_err(|why| approval::stopped(&job.op, None, witness, why))
                    })
                    .transpose()?;
                let mut checks = Checks {
                    proof,
                    job,
                    env,
                    options: &self.options,
                    fixture_relink,
                    bands: &bands,
                    stock_support: &stock_support,
                    support_cache: &support_cache,
                    line_certificates: &proofs.scene,
                    material: Default::default(),
                    cut_track: &cut_track,
                    scene_checked: resolved,
                    prepared_contacts: match cuts {
                        CutClearance::Resolved {
                            prepared_contacts, ..
                        } => PreparedContacts {
                            passes,
                            successors: prepared_contacts,
                        },
                        _ => PreparedContacts::default(),
                    },
                    stock_certificates: &progress.certificates,
                    virtual_stock: self.stock.is_none(),
                    #[cfg(test)]
                    test_fault: self.test_fault,
                    fixed: &fixed,
                    avoid: avoids.as_ref().map(LinkAvoids::new),
                    machine: Default::default(),
                    stock_bounds,
                    stock_blank,
                    stock,
                    local_stock: local,
                    entry_screen: None,
                    incoming_stock: successor.or(self.stock).filter(|_| !rolling),
                    live: live.as_ref(),
                    finish_stock,
                    count: &count,
                    entry_gouge: AtomicU64::new(f64::NAN.to_bits()),
                    entry_held: std::sync::atomic::AtomicBool::new(false),
                    boundary_held: std::sync::atomic::AtomicBool::new(false),
                    radius,
                    travel_clearance,
                };
                if let Some(view) = probe_stock {
                    if let Some(probe) = probe
                        && let Some(refusal) =
                            screen_entry_prefix(&mut checks, surface, passes, chunk, view)?
                    {
                        probe.refuse();
                        return Err(refusal);
                    }
                    // The screen could not prove a refusal. Use the normal
                    // stock scene and the ordinary ordered linker.
                    probe_scenes = view.clearance_scenes(backend).map_err(error)?;
                    checks.stock = Some(&probe_scenes);
                }
                let mut linked = 0;
                let mut linked_pieces = Vec::new();
                let mut entries_from = from;
                let mut turn = false;
                loop {
                    checks.material = levels.between(
                        state.reports.last().map(|r| &passes[r.piece_index]),
                        chunk.get(linked).map(|item| &passes[item.index]),
                    );
                    let Some(item) = chunk.get(linked) else {
                        if probe.is_some() || cursor + linked != schedule.len() {
                            break;
                        }
                        let Err(error) = state.finish(&checks, surface) else {
                            break;
                        };
                        env.cancellation.check(&job.op, Stage::Linking)?;
                        recovery.blocked_exit(&state, &checks, passes, error)?;
                        if let Some((position, mark)) = linked_pieces.pop() {
                            // Reconsider every later piece, including any
                            // partial-coverage refusals, in schedule order.
                            state.restore(mark, &cut_track);
                            entries_from = entries_from.min(state.spans.len());
                            linked = position;
                            continue;
                        }
                        break 'batch true;
                    };
                    checks.options = retract_options
                        .as_ref()
                        .filter(|_| route.withdraw == Some(item.index))
                        .unwrap_or(&self.options);
                    let (pass, mut piece) = route.resolve(&checks, passes, *item)?;
                    let turned = std::mem::take(&mut turn);
                    if turned {
                        piece.reversed = !piece.reversed;
                        piece.start = order::Start::Relocated;
                    }
                    let pass = if piece.reversed {
                        Cow::Owned(reverse_piece(pass))
                    } else {
                        Cow::Borrowed(pass)
                    };
                    // An alternate winding or travel direction can emit
                    // reversed circular interpolation. Recheck the actual
                    // changed curve before using the fixed-scene shortcut.
                    if turned || route.changed.contains(&piece.index) {
                        audit_cuts(&[(pass.as_ref(), piece.reversed)], job, env, CutAudit::ALL)?;
                    }
                    let before = link_profile.as_ref().map(|_| count.load(Ordering::Relaxed));
                    let retry = progress.can_retry(&state, from);
                    let may_omit = self.options.schedule.skip_unlinkable || at_obstacle(&pass);
                    // A retry or an omission keeps none of the trial's motion,
                    // material history or coverage. Its approach cannot clear
                    // its own way. Never replay a fraction of a refused pass.
                    let other_end =
                        (!turned && route.can_turn(piece.index)).then(|| checks.link_diagnostics());
                    let mark = (may_omit || retry || other_end.is_some())
                        .then(|| state.checkpoint(&cut_track));
                    let result = (|| {
                        if let Some(check) = finish_stock {
                            let start = link_profile.as_ref().map(|_| Instant::now());
                            let result = check.pass(pass.as_ref());
                            if let Some((profile, start)) = link_profile.as_mut().zip(start) {
                                profile.finish_time += start.elapsed();
                            }
                            result.map_err(|error| {
                                if error.kind.is_finish_stock_refusal() && !retry && probe.is_none()
                                {
                                    error.with_cut(&pass)
                                } else {
                                    error
                                }
                            })?;
                        }
                        let cut =
                            recovery.link(&mut state, &checks, surface, &pass, piece, retry)?;
                        if on_demand
                            && cut
                            && let Some(check) = finish_stock
                        {
                            check.entries(&state.spans[entries_from..])?;
                            entries_from = state.spans.len();
                        }
                        Ok::<_, PlanError>(cut)
                    })();
                    // A speculative arrival cannot modify the prefix.
                    // When committed stock might resolve the first choice,
                    // prefer the ordinary prefix retry. Otherwise allow
                    // one attempt at the opposite end at this same cursor.
                    let commit_first = retry
                        && result.as_ref().is_err_and(|e| {
                            e.kind == PlanErrorKind::NoAdmissibleEntry
                                || e.kind.is_finish_stock_refusal()
                                || e.pose_hit.is_some()
                        });
                    if let Some(before) = other_end
                        && !commit_first
                        && (matches!(result, Ok(false))
                            || result.as_ref().is_err_and(|e| {
                                recovery::obstruction(e) || e.kind.is_finish_stock_refusal()
                            }))
                    {
                        state.restore(mark.expect("direction checkpoint"), &cut_track);
                        checks.restore_link_diagnostics(before);
                        turn = true;
                        continue;
                    }
                    if let Some(mark) = mark {
                        match &result {
                            Err(_) => state.restore(mark, &cut_track),
                            Ok(true) if self.options.schedule.skip_unlinkable => {
                                linked_pieces.push((linked, mark));
                            }
                            _ => {}
                        }
                    }
                    let profile = link_profile
                        .as_mut()
                        .zip(before)
                        .map(|(profile, before)| (profile, count.load(Ordering::Relaxed) - before));
                    match result {
                        Ok(cut_piece) => {
                            linked += 1;
                            if cut_piece && let Some((profile, queries)) = profile {
                                profile.accept(
                                    state.reports.last().expect("accepted link").incoming,
                                    queries,
                                );
                            }
                        }
                        // An accepted prefix may already have opened this entry,
                        // or another way round the machine. Commit just that
                        // prefix and retry the unchanged piece.
                        Err(_) if commit_first => {
                            if let Some((profile, queries)) = profile {
                                profile.retry_queries += queries;
                            }
                            break;
                        }
                        // Any retry with the accepted prefix committed has
                        // already run, so this piece cannot be linked here.
                        // A trimmed piece no lead reaches stays uncut too.
                        Err(error)
                            if may_omit && probe.is_none() && recovery::obstruction(&error) =>
                        {
                            state.omit(error, Some(&pass), false);
                            linked += 1;
                        }
                        Err(error) => {
                            if probe.is_none()
                                && (error.kind == PlanErrorKind::NoAdmissibleEntry
                                    || error.link_refusal
                                        == Some(crate::pipeline::LinkRefusal::CutStockClearance))
                            {
                                return Err(error.with_cut(&pass));
                            }
                            if let Some(probe) = probe
                                && error.kind == PlanErrorKind::NoAdmissibleEntry
                            {
                                probe.refuse();
                            }
                            return Err(error);
                        }
                    }
                }
                cursor += linked;
                if probe.is_some() {
                    return Err(inconclusive());
                }
                if let Some(check) = finish_stock {
                    // Check every emitted cutting approach and departure before
                    // it can contribute to the next stock snapshot.
                    let start = link_profile.as_ref().map(|_| Instant::now());
                    check.entries(&state.spans[entries_from.min(state.spans.len())..])?;
                    if let Some((profile, start)) = link_profile.as_mut().zip(start) {
                        profile.finish_time += start.elapsed();
                    }
                }
                if let (Some(total), Some(stock)) = (&mut local_profile, &local_successor) {
                    add_local_stats(total, stock);
                }
                false
            };
            if restart {
                // The trapped cut belongs to an earlier batch. Discard
                // its private stock and proofs before linking without it.
                state = links::State::default();
                state.findings = (cuts == CutClearance::OnPreviewPath).then(Vec::new);
                cut_track.rewind(0);
                progress.rewind();
                cursor = 0;
                continue;
            }
            progress.advance(
                &state,
                batch,
                cursor == schedule.len(),
                &mut link_profile,
                error,
            )?;
        }

        let mut omitted: Vec<_> = state.left_out.iter().map(OmittedCut::piece).collect();
        if self.options.schedule.allow_partial_coverage {
            let refusals: Vec<_> = state
                .entry_refusals
                .iter()
                .map(OmittedCut::piece)
                .chain(omitted.iter().cloned())
                .collect();
            // A stock obstruction can divide one scheduled pass into
            // several separately covered or refused pieces.
            let total = state.reports.len() + refusals.len();
            if let Some(band) = OmittedCut::band(refusals, total) {
                for piece in &mut omitted {
                    piece.counted_in_band = true;
                    piece.traces = Vec::new();
                }
                omitted.insert(0, band);
            }
        }
        if state.reports.is_empty() {
            if !state.left_out.is_empty() {
                // Keep the original skip policy and name every missing piece.
                let mut first = state.left_out[0].clone();
                state.left_out.append(&mut state.entry_refusals);
                first.left_out = std::mem::take(&mut state.left_out).into_boxed_slice();
                return Err(first);
            }
            if !state.entry_refusals.is_empty() {
                // With no linked path this remains a refusal. Retain band
                // evidence without setting the skippable left_out field.
                let mut first = state.entry_refusals.swap_remove(0);
                first.omitted = omitted.into_iter().next().map(Box::new);
                return Err(first);
            }
        }
        if let Some(mut work) = local_profile {
            if let Some(stock) = &local_incoming {
                add_local_stats(&mut work, stock);
            }
            eprintln!("chipwise-camcore: {} local stock boxes {work:?}", job.op.0);
        }
        if let Some(mut profile) = link_profile {
            profile.stock_certificate_hits += progress.certificates.hits();
            profile.log(&job.op.0, progress.commits, count.load(Ordering::Relaxed));
        }

        let findings = state.findings.unwrap_or_default();
        let path = Toolpath {
            op: job.op.clone(),
            tool: job.tool.clone(),
            spans: state.spans,
            tolerance: ToleranceUse::default(),
        };
        path.validate(&validation_options(env)).map_err(|errors| {
            let first = errors.first();
            PlanError::new(
                &job.op,
                Stage::Linking,
                first.and_then(|err| err.location),
                PlanErrorKind::Validation,
                first.map_or_else(|| "Invalid linked motion.".into(), ToString::to_string),
            )
        })?;
        // Every strategy-specific shortcut ends here. Search certificates
        // rank proposals. This proof follows the final path in order on a
        // private branch of the original stock, even after a local retry.
        if let Some(stock) = env.stock.or(self.stock)
            && findings.is_empty()
        {
            let proof = approval::Approval::new(stock, env.assembly, &job.op, &env.cancellation)?;
            #[cfg(test)]
            let proof = proof.with_test_fault(self.test_fault);
            proof.path(&path, env.assembly, env.tolerance, 0., 0.)?;
        }
        Ok((
            path.spans,
            LinkReport {
                trials: 0,
                clearance: surface,
                pieces: state.reports,
                swept_queries: count.load(Ordering::Relaxed),
                stock_commits: progress.commits,
                omitted,
            },
            findings,
        ))
    }
}

impl Linker for StandardLinker<'_> {
    fn scheduling_constraints(&self) -> Option<crate::pattern::SchedulingConstraints> {
        crate::pattern::SchedulingConstraints::cutting_steps(self.options.cutting_step_reach())
    }

    fn fingerprint(
        &self,
        h: &mut crate::pipeline::FingerprintHasher,
        stock: Option<crate::pipeline::StockFingerprint>,
    ) {
        h.write_str("chipwise/standard-linker");
        if self.local_stock {
            h.write_str("local-stock");
        }
        if !self.retract_support.is_empty() {
            h.write_str("retract-support");
            h.write_value(&self.retract_support);
        }
        if self.stock.is_some() != stock.is_some() {
            h.mark_uncacheable();
        }
        if self.options.runtime.route_rank != 0 {
            h.mark_uncacheable();
        }
        h.write_value(&self.options);
        h.write_value(&stock);
        if let Some(view) = self.stock {
            if let Some(key) = view
                .continuous_stock()
                .and_then(|state| state.fingerprint())
            {
                h.write_bytes(&key);
            } else {
                h.mark_uncacheable();
            }
        }
    }

    fn link(
        &self,
        passes: &[ResolvedPass],
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<Linked<Vec<Span>>, PlanError> {
        self.link_with_report(passes, job, env)
            .map(|(path, report)| Linked {
                path,
                omitted: report.omitted,
            })
    }

    fn link_resolved(
        &self,
        passes: ResolvedPasses<'_, '_>,
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<Linked<Vec<Span>>, PlanError> {
        let cuts = CutClearance::Resolved {
            owed: passes.owed(job, env),
            shortcuts: passes.shortcuts(job, env),
            prepared_contacts: passes.prepared_contacts(job, env),
        };
        self.link_pieces(passes.as_slice(), job, env, cuts)
            .map(|(path, report, _)| Linked {
                path,
                omitted: report.omitted,
            })
    }
}

fn at_obstacle(pass: &ResolvedPass) -> bool {
    [pass.split_before, pass.split_after]
        .into_iter()
        .flatten()
        .any(SplitReason::at_obstacle)
}

fn screen_entry_prefix<'a>(
    checks: &mut Checks<'a, '_, '_>,
    surface: Clearance,
    passes: &[ResolvedPass],
    schedule: &[order::PieceOrder],
    stock: &'a dyn StockView,
) -> Result<Option<PlanError>, PlanError> {
    // Prior connections cannot change the next endpoint or stock snapshot.
    // The pipeline already checked these cutting poses and curves.
    let plain_leads = [
        &checks.options.leads.inbound,
        &checks.options.leads.outbound,
    ]
    .into_iter()
    .all(|styles| styles.first().is_none_or(|style| *style == LeadStyle::None));
    if !plain_leads
        || checks.fixture_relink
        || checks.options.transfers.spline_stay_down
        // A screen has no emitted spans to try a rising withdrawal over.
        || checks.options.transfers.lift_back_angle.is_some()
        || schedule.iter().any(|item| {
            let pass = &passes[item.index];
            item.reversed
                || item.movable_start()
                || pass.info.wear.is_some()
                || pass.samples.iter().any(|sample| !sample.kind.is_cutting())
        })
    {
        return Ok(None);
    }
    let start = stats::enabled().then(std::time::Instant::now);
    for sweep_cutting_entries in [false, true] {
        checks.entry_screen = Some(EntryScreen {
            stock,
            sweep_cutting_entries,
        });
        let result = links::State::screen_entries(checks, surface, passes, schedule);
        checks.entry_screen = None;
        match result {
            Ok(Some(refusal)) => {
                if let Some(start) = start {
                    eprintln!(
                        "chipwise-cam timing: {} entry refusal screen {:.3} ms",
                        checks.job.op.0,
                        start.elapsed().as_secs_f64() * 1000.0
                    );
                }
                return Ok(Some(refusal));
            }
            Err(error) if error.kind == PlanErrorKind::Cancelled => return Err(error),
            _ => {}
        }
    }
    Ok(None)
}

fn job_check(
    passes: &[ResolvedPass],
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    options: &LinkOptions,
) -> Result<(), PlanError> {
    env.cancellation.check(&job.op, Stage::Linking)?;
    let location = passes
        .first()
        .and_then(|p| p.samples.first())
        .map(|s| s.tip);
    let fail = |msg| {
        PlanError::new(
            &job.op,
            Stage::Linking,
            location,
            PlanErrorKind::InvalidInput,
            msg,
        )
    };
    if !options.valid()
        || !job.clearance_margin.is_finite()
        || job.clearance_margin < 0.0
        || !job.allowance.is_finite()
        || job.allowance < 0.0
    {
        return Err(fail(
            "Supply finite linking distances and positive lead and entry sizes, with valid ramp and reposition angles.",
        ));
    }
    if passes.is_empty()
        || passes
            .iter()
            .any(|p| p.samples.len() < 2 || p.samples.iter().any(|s| !s.tip.is_finite()))
    {
        return Err(fail(
            "Supply resolved cutting pieces with at least two finite poses each.",
        ));
    }
    for pass in passes {
        validate_resolved_curves(pass, job, env)?;
    }
    Ok(())
}

fn contact_error(job: &OpInput<'_>, at: Option<Point3>, error: ContactError) -> PlanError {
    let message = error.to_string();
    PlanError::new(
        &job.op,
        Stage::Linking,
        at,
        PlanErrorKind::Contact(Box::new(error)),
        message,
    )
}

fn motion_span(motion: Motion, job: &OpInput<'_>, tag: &MoveTag) -> Span {
    Span::ConstantAxis {
        axis: motion.axis,
        moves: vec![motion_move(motion, job, tag.clone())],
    }
}

fn motion_move(motion: Motion, job: &OpInput<'_>, tag: MoveTag) -> Move {
    Move {
        curve: motion.curve,
        kind: motion.movement_kind(),
        feed: job.feeds.for_kind(motion.kind),
        tag,
    }
}

fn cut_spans(pass: &ResolvedPass, job: &OpInput<'_>, env: &PlanEnv<'_>, spans: &mut Vec<Span>) {
    let axis = pass.samples[0].axis;
    let fixed = pass.samples.iter().all(|sample| sample.axis == axis);
    resolved_spans(pass, fixed.then_some(axis), job, env, spans);
}

fn tag(pass: u32) -> MoveTag {
    MoveTag {
        pass: Some(pass),
        ..MoveTag::default()
    }
}

fn canonical(pose: ToolPose) -> chipwise_toolpath::Pose {
    chipwise_toolpath::Pose {
        tip: pose.tip,
        axis: pose.axis,
    }
}
