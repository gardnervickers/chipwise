//! Shared part-frame linking, entry and ordering for CAM strategies.

mod check;
pub(crate) use check::SplinePoseCurve;
mod clearance;
mod cleared_plane;
mod cycles;
mod entry;
mod finish_stock;
mod in_piece;
mod lead;
mod links;
mod live;
mod options;
mod order;
mod prepared;
mod stock;
mod timing;

pub use clearance::{ContactPoseClearance, lowering_clearance};
pub use cleared_plane::ClearedPlane;
pub use options::{
    Between, ClearanceChoice, ClearanceOptions, EntryOptions, EntryProbe, EntryStyle,
    FinishStockLimits, LeadLog, LeadOptions, LeadShape, LeadSide, LeadStyle, LiftProfile,
    LinkOptions, LinkRuntime, OrderingMode, ScheduleOptions, StockLinking, StockOptions,
    TransferOptions, WindingBalance,
};
pub use prepared::{
    DecodedPreparedLeg, PreparedAudit, PreparedIntent, PreparedLeg, PreparedSource, PreparedStream,
    PreparedTurn,
};
pub use stock::travel_clearance;
pub use timing::TimingLog;

use std::{
    borrow::Cow,
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use chipwise_contact::{ClearanceChecker, ContactError, DistanceSource, SweepOptions, ToolPose};
use chipwise_geom::{Aabb3, Point3, tolerance::ToleranceUse};
use chipwise_stockview::{
    AnalyticStock, CommitOptions, LocalClearanceStats, LocalStockClearance, StockBlank, StockError,
    StockView, ToolTable,
};
use chipwise_toolpath::{Clearance, MachineEvent, Move, MoveTag, Span, Toolpath};
use serde::{Deserialize, Serialize};

use crate::pipeline::{
    CutAudit, Linker, OpInput, Owed, PathCollision, PlanEnv, PlanError, PlanErrorKind,
    ResolvedPass, ResolvedPasses, SplitReason, Stage, audit_cuts, resolved_spans, stats,
    validate_resolved_curves, validation_options,
};
use crate::select::obstacles::AvoidMeshes;

use self::{
    check::{
        Checks, EntryScreen, LineCertificates, LinkAvoids, Motion, StockCertificates, SupportCache,
    },
    clearance::{assembly_radius, clearance_surface},
    live::LiveStock,
    order::{order, reverse_piece},
    stock::{LocalStock, corners},
};

/// Start of the one path note of an operation that keeps partial coverage,
/// followed by ` M of N at X Y Z: ` and a reason: M of the N scheduled
/// pieces were passed over or left out, and the reason is the commonest
/// refusal among them, placed at its first piece in part-frame mm.
pub const PARTIAL_COVERAGE_NOTE: &str = "Partial surface coverage";
/// Start of the comment for each piece `skip_unlinkable` leaves out,
/// followed by ` at X Y Z: ` with its part-frame start in mm and the reason.
pub const LEFT_OUT_NOTE: &str = "Cut left out";

const BATCH_PIECES: usize = 16;
const LOCAL_BATCH_PIECES: usize = 64;
/// How far a piece trimmed at an obstacle is stopped short of it, tried
/// in order until a lead fits, in mm along the piece.
const TRIM_BACK_MM: [f64; 4] = [1.0, 2.0, 4.0, 8.0];

#[cfg(test)]
#[path = "../../tests/link/mutations.rs"]
mod mutations;

#[cfg(test)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum TestFault {
    #[default]
    None,
    IgnoreStock,
    SkipStockCommits,
    IgnoreStockMargin,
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
    /// A fed drop down a column the operation has already cut, then a
    /// plunge through the rest.
    DropDownOwnColumn,
}

/// Accepted choices in execution order, attributed to the original piece.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PieceLinkReport {
    /// Index of the piece in the supplied resolved pass list.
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
    /// Base clearance geometry before retract allowance and any local raise.
    pub clearance: Clearance,
    /// Decisions in execution order.
    pub pieces: Vec<PieceLinkReport>,
    /// Number of sweep and bounded-displacement clearance queries, including retries.
    pub swept_queries: usize,
    /// Number of rolling stock snapshots accepted.
    pub stock_commits: usize,
}

/// Default production linker for chart-based and simultaneous strategies.
pub struct StandardLinker<'a> {
    options: LinkOptions,
    stock: Option<&'a dyn StockView>,
    local_stock: bool,
    #[cfg(test)]
    test_fault: TestFault,
}

/// What the linker still checks on the cutting moves it emits, beyond stock.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CutClearance {
    /// Sweep every cutting move in the fixed scene and the job's avoid zones.
    Unchecked,
    /// The pipeline checked each cutting move as supplied. Sweep what it
    /// still needs here, and any arc or helix emitted reversed. With
    /// `shortcuts`, entries may be screened and retraced cuts not swept
    /// again in the fixed scene.
    Resolved { owed: Owed, shortcuts: bool },
    /// Leave fixed-scene sweeps to the preview's final audit of the emitted
    /// path. Avoid zones are still swept.
    OnPreviewPath,
}

impl CutClearance {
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
            local_stock: false,
            #[cfg(test)]
            test_fault: TestFault::None,
        }
    }

    /// Use local stock certificates before materializing a boundary mesh.
    /// Intended for fixed-axis operations with short clearance queries.
    /// Replay batches only when a subsequent batch needs their stock.
    pub fn with_local_stock(&self) -> Self {
        Self {
            options: self.options.clone(),
            stock: self.stock,
            local_stock: true,
            #[cfg(test)]
            test_fault: self.test_fault,
        }
    }

    #[cfg(test)]
    fn with_test_fault(mut self, fault: TestFault) -> Self {
        self.test_fault = fault;
        self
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
        cuts: CutClearance,
    ) -> Result<(Vec<Span>, LinkReport, Vec<PathCollision>), PlanError> {
        job_check(passes, job, env, &self.options)?;
        let schedule = order(passes, job, env, &self.options)?;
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
        let result = self.link_once(passes, &schedule, job, env, cuts);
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
            let mut fallback = Self::new(self.options.clone(), self.stock);
            fallback.options.transfers.prefer_local_link = false;
            fallback.local_stock = self.local_stock;
            #[cfg(test)]
            {
                fallback.test_fault = self.test_fault;
            }
            return fallback.link_once(passes, &schedule, job, env, cuts);
        }
        result
    }

    /// Link `passes` in the order of `schedule`, whose cutting moves have
    /// all been checked as `cuts` says.
    fn link_once(
        &self,
        passes: &[ResolvedPass],
        schedule: &[order::PieceOrder],
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        cuts: CutClearance,
    ) -> Result<(Vec<Span>, LinkReport, Vec<PathCollision>), PlanError> {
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
        let incoming_finish_check = self
            .options
            .stock
            .finish
            .filter(|_| !rolling)
            .map(|limits| {
                finish_stock::Check::new(
                    job,
                    env,
                    self.stock,
                    local_incoming.as_ref(),
                    limits,
                    self.options.stock.finish_wall,
                    witness,
                )
            })
            .transpose()?;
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
            &self.options,
        )?;
        let bands = env.assembly.bounding_cylinders();
        let count = AtomicUsize::new(0);
        let support_cache = SupportCache::default();
        let line_certificates = LineCertificates::default();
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
        let mut snapshot: Option<Arc<dyn StockView>> = None;
        let mut stock_commits = 0;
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
        // Under fixed workholding and removal-only machining, remaining
        // material is a subset of the incoming snapshot. Certifying the
        // same motions against incoming stock therefore cannot hide a stock
        // collision. Part and fixture checks and cutting-role rules still
        // apply. Inter-operation and workbench replay are independent.
        let mut simulate = self.stock.is_some() && rolling;
        #[cfg(test)]
        if self.test_fault == TestFault::SkipStockCommits {
            simulate = false;
        }
        let mut tools = ToolTable::new();
        if simulate {
            tools.insert(job.tool.clone(), env.assembly.clone());
        }

        let rolling_limits = self.options.stock.finish.filter(|_| rolling);
        let batch_size = if rolling_limits.is_some() {
            // Check each pass against the stock left by its accepted predecessors.
            1
        } else if rolling && local_scope.is_some() && self.options.transfers.prefer_local_link {
            // A scoped stock checker can retry as soon as the available
            // snapshot blocks an entry. Amortize commits while it stays useful.
            LOCAL_BATCH_PIECES
        } else if rolling {
            BATCH_PIECES
        } else {
            schedule.len()
        };
        let mut stock_certificates = StockCertificates::default();
        let mut cursor = 0;
        // Where each linked piece began, latest last, for taking back
        // trailing pieces whose final retract is refused.
        let mut linked_pieces = Vec::new();
        while cursor < schedule.len() {
            let chunk = &schedule[cursor..cursor + batch_size.min(schedule.len() - cursor)];
            let from = state.spans.len();
            {
                // The clearance source follows the latest accepted snapshot.
                // Until a batch commits, its uncut predecessor is conservative.
                let successor = snapshot.as_deref();
                let local_successor = successor
                    .zip(local_scope)
                    .and_then(|(stock, scope)| LocalStockClearance::new(stock, scope));
                let scoped = if successor.is_some() {
                    local_successor.as_ref()
                } else {
                    local_incoming.as_ref()
                };
                let rolling_finish_check = rolling_limits
                    .map(|limits| {
                        finish_stock::Check::new(
                            job,
                            env,
                            successor.or(self.stock),
                            scoped,
                            limits,
                            self.options.stock.finish_wall,
                            witness,
                        )
                    })
                    .transpose()?;
                let finish_stock = rolling_finish_check
                    .as_ref()
                    .or(incoming_finish_check.as_ref());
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
                let mut checks = Checks {
                    job,
                    env,
                    options: &self.options,
                    fixture_relink,
                    bands: &bands,
                    stock_support: &stock_support,
                    support_cache: &support_cache,
                    line_certificates: &line_certificates,
                    cut_track: &cut_track,
                    scene_checked: resolved,
                    stock_certificates: &stock_certificates,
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
                    incoming_stock: self.stock.filter(|_| !rolling),
                    live: live.as_ref(),
                    finish_stock,
                    count: &count,
                    entry_gouge: AtomicU64::new(f64::NAN.to_bits()),
                    entry_held: std::sync::atomic::AtomicBool::new(false),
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
                for item in chunk {
                    let pass = &passes[item.index];
                    let pass = if item.reversed {
                        Cow::Owned(reverse_piece(pass))
                    } else {
                        Cow::Borrowed(pass)
                    };
                    if let Some(check) = finish_stock {
                        let start = link_profile.as_ref().map(|_| Instant::now());
                        check.pass(pass.as_ref())?;
                        if let Some((profile, start)) = link_profile.as_mut().zip(start) {
                            profile.finish_time += start.elapsed();
                        }
                    }
                    let before = link_profile.as_ref().map(|_| count.load(Ordering::Relaxed));
                    let mark = self
                        .options
                        .schedule
                        .skip_unlinkable
                        .then(|| state.checkpoint(&cut_track));
                    let retry_after_prefix = simulate && linked > 0;
                    let mut result =
                        state.piece(&checks, surface, pass.as_ref(), *item, retry_after_prefix);
                    // A piece trimmed at an obstacle ends against it, where
                    // no lead may fit. Stop it short by growing steps until
                    // the tool can come in and leave.
                    if let Err(error) = &result
                        && error.stage == Stage::Linking
                        && matches!(
                            error.kind,
                            PlanErrorKind::NoAdmissibleEntry | PlanErrorKind::CollisionUnresolved
                        )
                        && !(retry_after_prefix && error.kind == PlanErrorKind::NoAdmissibleEntry)
                        && error.pose_hit.is_none()
                    {
                        let mut previous = None;
                        for back in TRIM_BACK_MM {
                            let Some(shorter) = pass.stopped_short(back) else {
                                break;
                            };
                            // On an arc several distances can end at the
                            // same sample. Retry each distinct piece once.
                            if previous.as_ref() == Some(&shorter) {
                                continue;
                            }
                            let mark = state.checkpoint(&cut_track);
                            match state.piece(&checks, surface, &shorter, *item, retry_after_prefix)
                            {
                                Ok(cut) => {
                                    result = Ok(cut);
                                    break;
                                }
                                Err(_) => {
                                    state.restore(mark, &cut_track);
                                    previous = Some(shorter);
                                }
                            }
                        }
                    }
                    // A piece partial coverage skipped emitted nothing.
                    if let (Ok(true), Some(mark)) = (&result, mark) {
                        linked_pieces.push(mark);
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
                        Err(error)
                            if simulate
                                && linked > 0
                                && (error.kind == PlanErrorKind::NoAdmissibleEntry
                                    || error.pose_hit.is_some()) =>
                        {
                            if let Some((profile, queries)) = profile {
                                profile.retry_queries += queries;
                            }
                            break;
                        }
                        // Any retry with the accepted prefix committed has
                        // already run, so this piece cannot be linked here.
                        // A trimmed piece no lead reaches stays uncut too.
                        Err(error)
                            if (self.options.schedule.skip_unlinkable || at_obstacle(&pass))
                                && probe.is_none()
                                && error.stage == Stage::Linking
                                && matches!(
                                    error.kind,
                                    PlanErrorKind::NoAdmissibleEntry
                                        | PlanErrorKind::CollisionUnresolved
                                ) =>
                        {
                            state.left_out.push(error);
                            linked += 1;
                        }
                        Err(error) => {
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
                if cursor == schedule.len() {
                    // Each last piece with no clear final retract is taken
                    // back and left out, so the one before it finishes the
                    // path.
                    loop {
                        match state.finish(&checks, surface) {
                            Ok(()) => break,
                            Err(error)
                                if error.stage == Stage::Linking
                                    && let Some(mark) = linked_pieces.pop() =>
                            {
                                state.restore(mark, &cut_track);
                                state.left_out.push(error);
                            }
                            Err(error) => return Err(error),
                        }
                    }
                }
                if let Some(check) = finish_stock {
                    // Check every emitted cutting approach and departure before
                    // it can contribute to the next stock snapshot.
                    let start = link_profile.as_ref().map(|_| Instant::now());
                    check.entries(&state.spans[from.min(state.spans.len())..])?;
                    if let Some((profile, start)) = link_profile.as_mut().zip(start) {
                        profile.finish_time += start.elapsed();
                    }
                }
                if let (Some(total), Some(stock)) = (&mut local_profile, &local_successor) {
                    add_local_stats(total, stock);
                }
            }
            // Native holes can omit the final private snapshot. Scoped rolling
            // paths still replay every accepted batch. A batch whose pieces
            // were all left out adds no motion and leaves the snapshot as is.
            if simulate
                && state.spans.len() > from
                && (local_scope.is_some() || !self.local_stock || cursor < schedule.len())
            {
                env.cancellation.check(&job.op, Stage::Linking)?;
                let source = snapshot.as_deref().or(self.stock);
                if let Some(source) = source {
                    let path = Toolpath {
                        op: job.op.clone(),
                        tool: job.tool.clone(),
                        spans: state.spans[from.min(state.spans.len())..].to_vec(),
                        tolerance: ToleranceUse::default(),
                    };
                    let start = link_profile.as_ref().map(|_| Instant::now());
                    let result = source.commit(
                        &path,
                        &tools,
                        CommitOptions {
                            budget: env.tolerance,
                            ..CommitOptions::default()
                        },
                    );
                    if let Some((profile, start)) = link_profile.as_mut().zip(start) {
                        profile.commit_time += start.elapsed();
                    }
                    match result {
                        // A preview's uncertified cut may meet the stock in
                        // the replay, and what a shank or holder removes
                        // there must open no route. Later pieces are linked
                        // against the stock from before this batch, which
                        // holds all the material it leaves.
                        Ok(next)
                            if state.has_findings_from(from)
                                && next
                                    .last_commit()
                                    .is_some_and(|record| !record.collisions.is_empty()) => {}
                        Ok(next) => {
                            if let Some(collision) = next
                                .last_commit()
                                .and_then(|record| record.collisions.first())
                            {
                                return Err(PlanError::new(
                                    &job.op,
                                    Stage::Linking,
                                    Some(Point3::from_array(collision.location)),
                                    PlanErrorKind::CollisionUnresolved,
                                    format!(
                                        "Stock replay found a collision in a linked batch. Check entry, cutter reach and clearance. {collision:?}"
                                    ),
                                ));
                            }
                            snapshot = Some(next);
                            stock_commits += 1;
                            // A later retract is checked against stock these
                            // pieces cut, so they can no longer be taken back.
                            linked_pieces.clear();
                            if let Some(profile) = &mut link_profile {
                                profile.stock_certificate_hits += stock_certificates.hits();
                            }
                            stock_certificates = StockCertificates::default();
                        }
                        Err(StockError::AnalyticCommit) if rolling_limits.is_none() => {
                            simulate = false;
                        }
                        Err(err) => return Err(error(err)),
                    }
                }
            }
        }

        if !state.left_out.is_empty() {
            if state.reports.is_empty() {
                // Refuse with the first, carrying every piece left out so
                // the caller can name each one.
                let left_out = std::mem::take(&mut state.left_out);
                let mut first = left_out[0].clone();
                first.left_out = left_out.into_boxed_slice();
                return Err(first);
            }
            let notes: Vec<_> = state
                .left_out
                .iter()
                .map(|error| {
                    let [x, y, z] = error.location.unwrap_or_default().to_array();
                    Span::Event(MachineEvent::Comment(format!(
                        "{LEFT_OUT_NOTE} at {x} {y} {z}: {}",
                        error.message
                    )))
                })
                .collect();
            state.shift_findings(notes.len());
            state.spans.splice(0..0, notes);
        }
        if !state.entry_refusals.is_empty() && state.reports.is_empty() {
            return Err(state.entry_refusals.swap_remove(0));
        }
        let refusals: Vec<_> = state.entry_refusals.iter().chain(&state.left_out).collect();
        if self.options.schedule.allow_partial_coverage && !refusals.is_empty() {
            // Stock heights differ from piece to piece without changing
            // the reason.
            fn same_reason(a: &PlanError, b: &PlanError) -> bool {
                use crate::pipeline::LinkRefusal::Entry;
                match (a.link_refusal, b.link_refusal) {
                    (
                        Some(Entry {
                            block: x,
                            stock_above_tip_mm: h,
                        }),
                        Some(Entry {
                            block: y,
                            stock_above_tip_mm: k,
                        }),
                    ) => x == y && h.is_some() == k.is_some(),
                    (None, None) => a.kind == b.kind && a.message == b.message,
                    (x, y) => x == y,
                }
            }
            let common = refusals
                .iter()
                .enumerate()
                .max_by_key(|&(index, error)| {
                    let count = refusals
                        .iter()
                        .filter(|other| same_reason(other, error))
                        .count();
                    (count, std::cmp::Reverse(index))
                })
                .map(|(_, error)| *error)
                .expect("a refusal");
            let [x, y, z] = common.location.unwrap_or_default().to_array();
            let note = format!(
                "{PARTIAL_COVERAGE_NOTE} {} of {} at {x} {y} {z}: {}",
                refusals.len(),
                schedule.len(),
                common.message
            );
            state.shift_findings(1);
            state
                .spans
                .insert(0, Span::Event(MachineEvent::Comment(note)));
        }
        if let Some(mut work) = local_profile {
            if let Some(stock) = &local_incoming {
                add_local_stats(&mut work, stock);
            }
            eprintln!("chipwise-camcore: {} local stock boxes {work:?}", job.op.0);
        }
        if let Some(mut profile) = link_profile {
            profile.stock_certificate_hits += stock_certificates.hits();
            profile.log(&job.op.0, stock_commits, count.load(Ordering::Relaxed));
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
        if let Some(log) = &self.options.runtime.lead_log {
            log.record(&state.reports);
        }
        Ok((
            path.spans,
            LinkReport {
                clearance: surface,
                pieces: state.reports,
                swept_queries: count.load(Ordering::Relaxed),
                stock_commits,
            },
            findings,
        ))
    }
}

impl Linker for StandardLinker<'_> {
    fn fingerprint(
        &self,
        h: &mut crate::pipeline::FingerprintHasher,
        stock: Option<crate::pipeline::StockFingerprint>,
    ) {
        h.write_str("chipwise/standard-linker");
        if self.local_stock {
            h.write_str("local-stock");
        }
        if self.stock.is_some() != stock.is_some() {
            h.mark_uncacheable();
        }
        h.write_value(&self.options);
        h.write_value(&stock);
    }

    fn link(
        &self,
        passes: &[ResolvedPass],
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<Vec<Span>, PlanError> {
        self.link_with_report(passes, job, env)
            .map(|(spans, _)| spans)
    }

    fn link_resolved(
        &self,
        passes: ResolvedPasses<'_, '_>,
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<Vec<Span>, PlanError> {
        let cuts = CutClearance::Resolved {
            owed: passes.owed(job, env),
            shortcuts: passes.shortcuts(job, env),
        };
        self.link_pieces(passes.as_slice(), job, env, cuts)
            .map(|(spans, ..)| spans)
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
        || schedule.iter().any(|item| {
            let pass = &passes[item.index];
            item.reversed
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
        kind: motion.kind,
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
