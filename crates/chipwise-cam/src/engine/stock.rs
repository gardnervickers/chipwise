//! In-process stock is one part-frame state for the job, in setup order and
//! then operation order. Refixturing leaves that frame unchanged. The first
//! operation sees the blank. Rolling roughing materializes its replay grid
//! before linking. Each successor sees the blank swept by
//! every previously accepted canonical path with its own tool assembly.
//! Replay is deferred until another operation needs its incoming stock or a
//! caller requests final stock. Disabled, unavailable and refused operations
//! leave the state untouched.
//! A failed replay or collision retains the last good stock. A confirmed
//! contact keeps the producer visible with a located posting blocker.
//! The cache chains the canonical path geometry, with a parallel assembly
//! fingerprint because the same tool ID and path can sweep a changed cutter.
//! Commits run at fixed feeds (see [untimed]), so feeds are not part of it.

use std::{cell::OnceCell, sync::Arc};

use chipwise_chain::ValidatedToolpath;
use chipwise_cutter::{Assembly, CutterShape};
use chipwise_finding::{Class, Code, Finding, Severity};
use chipwise_geom::{Aabb3, Curve3, Point3, tolerance::ToleranceBudget};
use chipwise_stockview::{
    AnalyticStock, Built, CommitOptions, Component, CutTiles, DexelSettings, DexelStock, Region,
    StockBlank, StockBuilder, StockContact, StockHandoff, StockModel, StockSnapshot, ToolTable,
};
use chipwise_toolpath::{Feed, MachineEvent, Span, Toolpath, ValidateOptions};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::operation_cache::{CommitCache, Key, combine, digest};
use crate::Bounds;

/// The planning stock's ray pitch is coarser than the job tolerance asks
/// for, because the blank does not fit the stock model at that pitch. A
/// note for diagnosis, not shown to the operator: the stock is sound at its
/// own resolution, which is what this states, and there is nothing in the
/// job to change about it.
fn coarse_resolution(pitch_mm: f64, requested_mm: f64) -> Finding {
    Finding {
        resolution: Some(pitch_mm),
        limit: Some(requested_mm),
        detail: Some(format!(
            "Stock is modelled at {:.2} mm, coarser than the {:.2} mm the tolerance asks for. Stock checks resolve {:.2} mm.",
            pitch_mm,
            requested_mm,
            pitch_mm / 2.0_f64.sqrt()
        )),
        ..Finding::new(
            Code::scoped("stock", "coarse_resolution"),
            Class::Inconclusive,
            Severity::Note,
        )
    }
}

/// The stock present when a setup's first toolpath runs, as two boxes in
/// the setup's own frame. They answer different questions and are not
/// interchangeable. See `docs/research/2026-12-08-setup-entry-stock.md`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct EntryStock {
    /// Where the stock's outer faces are, for workholding that touches
    /// them. Exact for a flat face square to an axis; otherwise within the
    /// stock's sampling error, to either side.
    pub(crate) faces: Bounds,
    /// A box no stock lies outside of, for clearance. Never smaller than
    /// the stock, and never larger than the blank.
    pub(crate) enclosure: Bounds,
    pub(crate) source: EntrySource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EntrySource {
    /// Nothing is cut yet, or the carried stock is not known.
    Blank,
    /// The job stock after the toolpaths before this setup.
    Carried,
}

/// How much coarser than the tolerance asks the planning stock may be.
/// Past this a blank is refused, with the tolerance at which it would fit.
const MAX_COARSENING: f64 = 2.0;
/// Measured extents of carried stock are rounded to this grid, in
/// millimetres. Cut faces usually lie on round dimensions, and an edit
/// elsewhere moves the ray ends on them by a micrometre or two. Rounding
/// leaves the next setup's fixtures, and every plan made from them, as they
/// were. A fixture needs no finer placement.
const EXTENT_GRID: f64 = 0.01;

/// The feed, spindle speed and dwell every planning commit runs at. The
/// planning stock is cut by a path's geometry alone, so its clock is a
/// function of that geometry and a feed edit leaves every later stock, and
/// every plan made on it, as it was.
const UNTIMED_MM_MIN: f64 = 1000.0;
const UNTIMED_RPM: f64 = 1000.0;
const UNTIMED_DWELL_S: f64 = 1.0;
/// Each planning commit starts on the next whole multiple of this many
/// seconds, with [UNTIMED_RPM] in force, so the clock a stock hands on
/// depends on how many commits made it, not on how long they ran.
const CLOCK_EPOCH_S: f64 = (1 << 20) as f64;

/// `path` with its feeds, spindle speeds and dwells replaced by fixed
/// values. Every span and item stays where it was, so a contact reported on
/// it is a contact on `path`.
pub(super) fn untimed(path: &Toolpath) -> Toolpath {
    let feed = |feed: Feed| match feed {
        Feed::Rapid => Feed::Rapid,
        Feed::PerMinute(_) | Feed::PerRevolution(_) => Feed::PerMinute(UNTIMED_MM_MIN),
    };
    let mut path = path.clone();
    for span in &mut path.spans {
        match span {
            Span::ConstantAxis { moves, .. } => {
                for motion in moves {
                    motion.feed = feed(motion.feed);
                }
            }
            Span::Spline { feed: spline, .. } => *spline = feed(*spline),
            Span::Simultaneous { samples, .. } => {
                for sample in samples {
                    sample.feed = feed(sample.feed);
                }
            }
            Span::Cycle { cycle, .. } => {
                cycle.feed = feed(cycle.feed);
                cycle.dwell_s = cycle.dwell_s.map(|_| UNTIMED_DWELL_S);
            }
            Span::Event(MachineEvent::Spindle { rpm, .. }) => *rpm = UNTIMED_RPM,
            Span::Event(MachineEvent::Dwell { seconds }) => *seconds = UNTIMED_DWELL_S,
            Span::Reposition { .. } | Span::Event(_) => {}
        }
    }
    path
}

/// `extents` rounded to [EXTENT_GRID].
fn rounded(extents: Aabb3) -> ([f64; 3], [f64; 3]) {
    let round = |value: f64| (value / EXTENT_GRID).round() * EXTENT_GRID;
    (
        extents.min.to_array().map(round),
        extents.max.to_array().map(round),
    )
}

/// A snapshot, and the report its builder made of the blank it was cut
/// from when the model settled on a coarser resolution than the tolerance
/// asks for.
type Reported = (Arc<dyn StockSnapshot>, Option<Arc<Finding>>);

pub(crate) struct JobStock {
    builder: Arc<dyn StockBuilder>,
    initial: OnceCell<Result<Reported, Finding>>,
    /// The blank, built for a record of the stock before any operation
    /// needed it. Kept apart from `initial` so that recording changes
    /// nothing the plan reports.
    recorded_blank: OnceCell<Result<Reported, Finding>>,
    clearance: OnceCell<Arc<dyn StockSnapshot>>,
    bounds: Bounds,
    pending: Option<Pending>,
    blank_key: Option<StockKey>,
    committed: Option<Committed>,
}

/// A path staged to commit: its sweep, its digest when known, and the stock
/// its audit cut from the stock it was planned on.
type Pending = (
    ValidatedToolpath,
    Arc<Sweep>,
    Option<Key>,
    Option<StockHandoff>,
);

#[derive(Clone)]
pub(super) struct Committed {
    pub(super) key: Option<StockKey>,
    pub(super) stock: Arc<dyn StockSnapshot>,
    /// How many commits made this stock.
    commits: usize,
    /// [JobStock::content_key], computed once per stock.
    content: Arc<std::sync::OnceLock<Option<Key>>>,
    /// Carried from the blank this stock was cut from.
    coarse: Option<Arc<Finding>>,
    /// The view whose clearance caches every plan that reaches this stock
    /// shares, so a later plan does not build its boundary again.
    view: Arc<std::sync::OnceLock<Arc<dyn StockSnapshot>>>,
}

/// This host owns the boundary retention and proof identity of its
/// built-in snapshots only. A custom stock may still answer fresh checks.
fn native_snapshot(stock: &dyn StockSnapshot) -> Option<&DexelStock> {
    DexelStock::behind(stock)
}

impl Committed {
    /// When the boundary has grown beyond spare replay space, detach only
    /// the cache's handle. Current readers still own their immutable views.
    pub(super) fn trim_view(&mut self, spare: &mut usize) {
        let Some(view) = self.view.get().and_then(|v| native_snapshot(v.as_ref())) else {
            return;
        };
        let bytes = view.boundary_buffer_bytes();
        if let Some(left) = spare.checked_sub(bytes) {
            *spare = left;
        } else {
            self.view = Arc::default();
        }
    }

    // Only called when returning this cut's final snapshot or its own
    // independent recording. An uncut blank has no completed commit.
    fn remember(&self, cache: &mut CommitCache, held: &Arc<dyn StockSnapshot>) {
        let Some(key) = self.key else { return };
        if self.commits == 0 {
            return;
        }
        let coarse = match self.coarse.as_ref() {
            Some(report) => match (report.resolution, report.limit) {
                (Some(pitch), Some(requested)) => Some((pitch, requested)),
                _ => return,
            },
            None => None,
        };
        cache.remember(
            key,
            LiveCommit {
                stock: Arc::downgrade(held),
                commits: self.commits,
                coarse,
                // Weak keeps the Arc header and inline allocation after expiry.
                allocation: size_of_val(held.as_ref()) + 2 * size_of::<usize>(),
            },
        );
    }
}

/// A native stock held by a plan, with the non-stock inputs needed to
/// reconstruct its committed state. Never keep the plan or its query caches.
pub(super) struct LiveCommit {
    stock: std::sync::Weak<dyn StockSnapshot>,
    commits: usize,
    coarse: Option<(f64, f64)>,
    allocation: usize,
}

impl LiveCommit {
    pub(super) fn live(&self) -> bool {
        self.stock.strong_count() > 0
    }

    pub(super) fn allocation(&self) -> usize {
        self.allocation
    }

    pub(super) fn restore(&self, key: StockKey) -> Option<Committed> {
        // Upgrade may race the last reader. Take a private query view
        // of the same immutable native state, history, clock and spindle.
        Some(Committed {
            key: Some(key),
            stock: self.stock.upgrade()?.fresh_view(),
            commits: self.commits,
            content: Arc::default(),
            coarse: self
                .coarse
                .map(|(pitch, requested)| Arc::new(coarse_resolution(pitch, requested))),
            view: Arc::default(),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
pub(super) struct StockKey {
    pub(super) paths: Key,
    assemblies: Key,
}

#[derive(Clone)]
pub(crate) enum SweepFailure {
    /// The stock model could not build or cut the stock.
    Invalid(Finding),
    Contacts(Vec<StockContact>),
}

impl SweepFailure {
    pub(super) fn heap_bytes(&self) -> usize {
        match self {
            Self::Invalid(finding) => finding.detail.as_ref().map_or(0, String::capacity),
            Self::Contacts(hits) => hits.capacity() * size_of::<StockContact>(),
        }
    }
}

pub(super) struct Sweep {
    blank: StockBlank,
    assembly: Assembly,
    sweep_key: Option<Key>,
    budget: ToleranceBudget,
    /// At most one successful canonical proof, scoped to the cached
    /// operation. Neither the input stock nor an index is retained.
    approved: std::sync::OnceLock<(Key, Key)>,
}

impl Sweep {
    pub(super) fn new(blank: StockBlank, assembly: Assembly, budget: ToleranceBudget) -> Self {
        Self {
            blank,
            sweep_key: digest((blank, &assembly, budget)),
            approved: Default::default(),
            assembly,
            budget,
        }
    }

    /// This key covers exactly the fixed zero-gap publication policy.
    /// Assembly and tolerance bind the profile, reach and chord bound.
    /// The ordered stock digest includes the seed, removal history and its
    /// uncertainty. The finalized path retains all coordinates, movement
    /// roles, rapid vs feed, compensation transitions and cycle parameters.
    /// A changed numeric rate must still yield a valid command clock.
    /// Keep this separate from the fixed feeds used for stock commits.
    /// No deserialized result, sampled material ID or custom snapshot can
    /// supply an approval.
    fn approval_key(
        &self,
        stock: &JobStock,
        view: &dyn chipwise_stockview::StockView,
        path: &Toolpath,
    ) -> Option<(Key, Key)> {
        if let Some(state) = &stock.committed {
            native_snapshot(state.stock.as_ref())?;
        }
        let commands = chipwise_camcore::link::stock_command_key(path)?;
        let geometry = digest((
            self.sweep_key?,
            stock.history_key()?,
            view.continuous_stock()?.fingerprint()?,
            commands.geometry,
        ))?;
        Some((geometry, commands.rates))
    }

    /// Check publication, including restored and registered planner paths.
    /// A mesh blank already has a committed snapshot before its first cut.
    /// For an untouched analytic blank avoid discretizing the job just for
    /// this check. A missing proof on committed stock stays unresolved.
    pub(super) fn approve(
        &self,
        stock: &JobStock,
        path: &Toolpath,
        cancellation: &crate::CancellationToken,
    ) -> Result<(), super::NextPlanError> {
        let blank;
        let view: &dyn chipwise_stockview::StockView = match &stock.committed {
            Some(state) => state.stock.as_ref(),
            None => {
                blank = AnalyticStock::new(self.blank, self.budget.total()).map_err(|error| {
                    super::NextPlanError::Input {
                        operation: path.op.0.clone(),
                        message: error.to_string(),
                    }
                })?;
                &blank
            }
        };
        let stage = chipwise_camcore::pipeline::Stage::Linking;
        cancellation.check(&path.op, stage)?;
        let key = self.approval_key(stock, view, path);
        if let Some((geometry, rates)) = key
            && let Some(&(known, previous_rates)) = self.approved.get()
            && known == geometry
            && (rates == previous_rates
                || chipwise_camcore::link::stock_clock_valid(path, &self.assembly, self.budget))
        {
            cancellation.check(&path.op, stage)?;
            return Ok(());
        }
        chipwise_camcore::link::certify_stock_path(
            view,
            &self.assembly,
            path,
            self.budget,
            cancellation,
        )?;
        cancellation.check(&path.op, stage)?;
        if let Some(key) = key {
            let _ = self.approved.set(key);
        }
        Ok(())
    }

    /// The limits a path swept by this assembly is validated to: the job
    /// budget, with the assembly's reach as the axis lever.
    pub(super) fn validate_options(&self) -> ValidateOptions {
        chipwise_camcore::pipeline::operation_limits(self.budget, &self.assembly)
    }
}

impl JobStock {
    #[cfg(test)]
    pub(crate) fn new(bounds: Bounds, tolerance: f64) -> Self {
        Self::shaped(bounds, tolerance, None, Arc::new(Dexels::default()))
    }

    /// A blank keyed by its shape as well as its bounds: a box and a bar
    /// with equal bounds must not share committed stock (#121). It is keyed
    /// by its builder too: the commit cache outlives a job, and stock cut
    /// from one builder's blank is never another's.
    pub(crate) fn shaped(
        bounds: Bounds,
        tolerance: f64,
        bar: Option<([f64; 3], [f64; 3], f64)>,
        builder: Arc<dyn StockBuilder>,
    ) -> Self {
        Self {
            initial: OnceCell::new(),
            recorded_blank: OnceCell::new(),
            clearance: OnceCell::new(),
            bounds,
            pending: None,
            blank_key: digest((bounds, tolerance, bar, builder.identity())).map(|paths| StockKey {
                paths,
                assemblies: [0; 32],
            }),
            committed: None,
            builder,
        }
    }

    /// A body is already non-analytic before the first cut. Give the
    /// first operation a real snapshot, with the body in its cache key.
    pub(crate) fn seed_body(
        &mut self,
        mesh: &chipwise_stockview::BlankMesh,
        tolerance: f64,
    ) -> Result<(), String> {
        let Built { stock, coarse } = self
            .builder
            .build_mesh(mesh, tolerance)
            .map_err(|refusal| refusal.text())?;
        if let Some(key) = &mut self.blank_key {
            key.paths = combine(key.paths, mesh.surface_fingerprint());
        }
        self.committed = Some(Committed {
            key: self.blank_key,
            stock,
            commits: 0,
            content: Arc::default(),
            coarse: coarse.map(Arc::new),
            view: Arc::default(),
        });
        Ok(())
    }

    pub(super) fn key(&self) -> Option<StockKey> {
        match &self.committed {
            Some(stock) => stock.key,
            None => self.blank_key,
        }
    }

    /// The stock by what a planner can read of it: the blank, the material,
    /// the clock and the number of commits. Two stocks with one content key
    /// answer every question a planner asks through its view the same,
    /// except the two below. `None` when the model cannot name its
    /// material, and nothing planned on it is reused.
    pub(super) fn content_key(&self) -> Option<Key> {
        let blank = self.blank_key?;
        let Some(state) = &self.committed else {
            return digest(blank);
        };
        *state.content.get_or_init(|| {
            digest((
                blank,
                state.stock.material_fingerprint()?,
                state.stock.clock_s().map(f64::to_bits),
                state.commits,
            ))
        })
    }

    /// The cutting history behind the material, for a plan that read it.
    pub(super) fn cutting_key(&self) -> Option<Key> {
        match &self.committed {
            Some(state) => state.stock.cutting_fingerprint(),
            None => self.blank_key.and_then(digest),
        }
    }

    /// The ordered commit chain and its actual continuous input. A
    /// material fingerprint alone cannot distinguish sub-pitch changes.
    /// A model without a comparable history can still be queried afresh.
    pub(super) fn history_key(&self) -> Option<Key> {
        let key = self.key()?;
        match &self.committed {
            Some(state) => digest((key, state.stock.continuous_stock()?.fingerprint()?)),
            None => digest(key),
        }
    }

    /// Stage a finalized path to commit before the next operation reads the
    /// stock, with the canonical path digest when already available and the
    /// stock its audit cut from this one, which the commit may take its
    /// material from (see [StockSnapshot::commit_audited]).
    pub(super) fn stage(
        &mut self,
        path: ValidatedToolpath,
        sweep: Arc<Sweep>,
        path_digest: Option<Key>,
        audited: Option<StockHandoff>,
    ) {
        debug_assert!(self.pending.is_none());
        self.pending = Some((path, sweep, path_digest, audited));
    }

    pub(crate) fn settle(&mut self, cache: &mut CommitCache) -> Result<(), (String, SweepFailure)> {
        let Some((path, sweep, path_digest, audited)) = self.pending.take() else {
            return Ok(());
        };
        let key = self.key().and_then(|before| {
            let path_digest = path_digest.or_else(|| digest(untimed(&path)))?;
            Some(StockKey {
                paths: combine(before.paths, path_digest),
                assemblies: combine(before.assemblies, sweep.sweep_key?),
            })
        });
        let commits = self.committed.as_ref().map_or(0, |state| state.commits) + 1;
        let tiles = cache.tiles();
        let run = || {
            self.commit_with(&path, &sweep, tiles.as_deref(), audited.as_ref())
                .map(|(stock, coarse)| Committed {
                    key,
                    stock,
                    commits,
                    content: Arc::default(),
                    coarse,
                    view: Arc::default(),
                })
        };
        let next = match key {
            Some(key) => cache.get_or_commit(key, &path.op.0, run),
            None => run(),
        };
        let next = next.map_err(|error| (path.op.0.clone(), error))?;
        if let Some(previous) = self.clearance.take()
            && let Some(view) = next.stock.with_caches_from(previous.as_ref())
        {
            next.view.get_or_init(|| view);
        }
        self.committed = Some(next);
        self.initial.take();
        self.recorded_blank.take();
        Ok(())
    }

    pub(crate) fn finish(self, cache: &mut CommitCache) -> Option<Arc<dyn StockSnapshot>> {
        let cut = self.committed?;
        cut.remember(cache, &cut.stock);
        Some(cut.stock)
    }

    /// A published program needs the material for later machine checks,
    /// but must not keep evicted mesh and index buffers alive.
    pub(crate) fn program_view(&self) -> Option<Arc<dyn StockSnapshot>> {
        let snapshot = self.query_view()?;
        Some(match native_snapshot(snapshot.as_ref()) {
            Some(native) => Arc::new(native.borrowed_boundary_view()),
            None => snapshot,
        })
    }

    // Every plan that reaches this snapshot shares its mesh and scenes, which
    // the commit cache keeps with it, so an edit downstream of this stock
    // does not mesh it again. Raster views are operation-local and are not
    // kept.
    pub(crate) fn query_view(&self) -> Option<Arc<dyn StockSnapshot>> {
        self.committed.as_ref().map(|committed| {
            let view = committed.view.get_or_init(|| committed.stock.fresh_view());
            committed
                .stock
                .with_caches_from(view.as_ref())
                .unwrap_or_else(|| committed.stock.clone())
        })
    }

    #[cfg(test)]
    pub(super) fn with_test_stock(bounds: Bounds, tolerance: f64, dexels: DexelStock) -> Self {
        let mut stock = Self::new(bounds, tolerance);
        stock.committed = Some(Committed {
            key: None,
            stock: Arc::new(dexels),
            commits: 1,
            content: Arc::default(),
            coarse: None,
            view: Arc::default(),
        });
        stock
    }

    pub(super) fn initial_query_view(
        &self,
        blank: StockBlank,
        tolerance: f64,
    ) -> Result<Arc<dyn StockSnapshot>, Finding> {
        self.initial_snapshot(blank, tolerance)
            .map(|(stock, _)| self.query_snapshot(stock))
    }

    /// A view of the snapshot that shares the plan's clearance caches. A
    /// model with no caches to share is its own view.
    fn query_snapshot(&self, snapshot: &Arc<dyn StockSnapshot>) -> Arc<dyn StockSnapshot> {
        let current = self.clearance.get_or_init(|| snapshot.fresh_view());
        snapshot
            .with_caches_from(current.as_ref())
            .unwrap_or_else(|| snapshot.clone())
    }

    fn initial_snapshot(&self, blank: StockBlank, tolerance: f64) -> Result<&Reported, Finding> {
        self.initial
            .get_or_init(|| match self.recorded_blank.get() {
                Some(built) => built.clone(),
                None => self.build(blank, tolerance),
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    fn build(&self, blank: StockBlank, tolerance: f64) -> Result<Reported, Finding> {
        let Built { stock, coarse } = self.builder.build(blank, tolerance)?;
        Ok((stock, coarse.map(Arc::new)))
    }

    /// The stock as it stands, for a record kept outside the plan: the cut
    /// stock, or the blank while nothing is cut. Call it after
    /// [Self::settle]. `blank` gives the blank and tolerance the plan builds
    /// its stock from, and is asked only when the blank is not built yet.
    ///
    /// The view shares none of the plan's caches, and taking it changes
    /// nothing the plan computes or reports.
    pub(crate) fn record(
        &self,
        cache: &mut CommitCache,
        blank: impl FnOnce() -> Option<(StockBlank, f64)>,
    ) -> Option<Arc<dyn StockSnapshot>> {
        if let Some(cut) = &self.committed {
            let snapshot = cut.stock.fresh_view();
            cut.remember(cache, &snapshot);
            return Some(snapshot);
        }
        let built = match self.initial.get() {
            Some(built) => built,
            None => {
                let (blank, tolerance) = blank()?;
                self.recorded_blank
                    .get_or_init(|| self.build(blank, tolerance))
            }
        };
        let (stock, _) = built.as_ref().ok()?;
        Some(stock.fresh_view())
    }

    /// The stock a setup starts from, in the frame of its document. Call it
    /// at the setup boundary, after [Self::settle]: a sweep still pending
    /// leaves both boxes larger than the stock really is.
    ///
    /// Without committed stock both boxes are the blank. `None` when the
    /// document has no frame.
    pub(crate) fn entry(&self, setup: &Value) -> Option<EntryStock> {
        let blank = self.bounds;
        // A model that cannot measure its extents leaves the setup on the
        // blank, as a job with nothing cut does.
        let carried = self.committed.as_ref().and_then(|stock| {
            let (min, max) = rounded(stock.stock.extents(None)?);
            // Keep the sampled faces for placement. Between rays material
            // can stand arbitrarily far above a faced area. For motion the
            // rounded box merely proposes a tighter enclosure.
            let grown = |grow: f64| Bounds {
                min: std::array::from_fn(|axis| (min[axis] - grow).max(blank.min[axis])),
                max: std::array::from_fn(|axis| (max[axis] + grow).min(blank.max[axis])),
            };
            let proposal = grown(stock.stock.sampling_error() + EXTENT_GRID / 2.0);
            let enclosure = chipwise_stockview::motion::tighten_enclosure(
                stock.stock.as_ref(),
                Aabb3 {
                    min: Point3::from_array(proposal.min),
                    max: Point3::from_array(proposal.max),
                },
            )
            .map(|bounds| Bounds {
                min: bounds.min.to_array(),
                max: bounds.max.to_array(),
            })
            .unwrap_or(blank);
            Some((grown(0.0), enclosure))
        });
        let source = if carried.is_some()
            && self
                .committed
                .as_ref()
                .is_some_and(|state| state.commits > 0)
        {
            EntrySource::Carried
        } else {
            EntrySource::Blank
        };
        let (faces, enclosure) = carried.unwrap_or((blank, blank));
        let in_setup = |bounds| crate::plan::stock_bounds(bounds, setup, false);
        Some(EntryStock {
            faces: in_setup(faces)?,
            enclosure: in_setup(enclosure)?,
            source,
        })
    }

    /// The stock as a vise's jaws meet it, in the setup's frame: `faces`
    /// with the width and length of what stands within `depth` of the
    /// surface the setup rests on. `None` without committed stock, or when
    /// none of its rays passes through that band.
    pub(crate) fn gripped(&self, setup: &Value, faces: Bounds, depth: f64) -> Option<Bounds> {
        let stock = &self.committed.as_ref()?.stock;
        let mut band = faces;
        band.max[2] = faces.min[2] + depth;
        let band = crate::plan::stock_bounds(band, setup, true)?;
        let found = stock.extents(Some(Aabb3 {
            min: Point3::from_array(band.min),
            max: Point3::from_array(band.max),
        }))?;
        let (min, max) = rounded(found);
        let found = Bounds { min, max };
        let found = crate::plan::stock_bounds(found, setup, false)?;
        // Material is never outside the faces, and the height is theirs.
        Some(Bounds {
            min: [
                found.min[0].max(faces.min[0]),
                found.min[1].max(faces.min[1]),
                faces.min[2],
            ],
            max: [
                found.max[0].min(faces.max[0]),
                found.max[1].min(faces.max[1]),
                faces.max[2],
            ],
        })
    }

    /// Whether the stock this job planned on is coarser than its tolerance
    /// asks. `None` until an operation has needed the stock.
    pub(crate) fn coarse(&self) -> Option<Arc<Finding>> {
        match &self.committed {
            Some(stock) => stock.coarse.clone(),
            None => self.initial.get()?.as_ref().ok()?.1.clone(),
        }
    }

    pub(super) fn commit(&self, path: &Toolpath, sweep: &Sweep) -> Result<Reported, SweepFailure> {
        self.commit_with(path, sweep, None, None)
    }

    /// [Self::commit], taking from `tiles` the ray tiles an earlier commit
    /// already cut the same way, and from `audited` what the stock model
    /// proves an audit of this path already cut from this stock.
    fn commit_with(
        &self,
        path: &Toolpath,
        sweep: &Sweep,
        tiles: Option<&CutTiles>,
        audited: Option<&StockHandoff>,
    ) -> Result<Reported, SweepFailure> {
        let label = crate::timing::enabled().then(|| format!("{} stock commit", path.op.0));
        let _timing = label.as_deref().map(crate::timing::stage);
        let (incoming, coarse) = match &self.committed {
            Some(stock) => (&stock.stock, stock.coarse.clone()),
            None => {
                let (stock, coarse) = self
                    .initial_snapshot(sweep.blank, sweep.budget.total())
                    .map_err(SweepFailure::Invalid)?;
                (stock, coarse.clone())
            }
        };
        let mut tools = ToolTable::new();
        tools.insert(path.tool.clone(), sweep.assembly.clone());
        let fixed = untimed(path);
        let options = CommitOptions {
            budget: sweep.budget,
            ..CommitOptions::default()
        };
        let (next, contacts) = match (audited, tiles) {
            (Some(audited), tiles) => {
                incoming.commit_audited(&fixed, &tools, options, tiles, audited)
            }
            (None, Some(tiles)) => incoming.commit_reusing(&fixed, &tools, options, tiles),
            (None, None) => incoming.commit_with_contacts(&fixed, &tools, options),
        }
        .map_err(|error| SweepFailure::Invalid(error.finding()))?;
        let tolerance = sweep.budget.total();
        let contacts: Vec<_> = contacts
            .into_iter()
            .filter(|contact| {
                !within_allowance(incoming.as_ref(), path, &sweep.assembly, contact, tolerance)
            })
            .collect();
        if !contacts.is_empty() {
            return Err(SweepFailure::Contacts(contacts));
        }
        let next = next
            .clock_s()
            .and_then(|now| {
                let start = ((now / CLOCK_EPOCH_S).floor() + 1.0) * CLOCK_EPOCH_S;
                next.restarted(start, Some(UNTIMED_RPM))
            })
            .unwrap_or(next);
        Ok((next, coarse))
    }
}

/// Whether the replay's cutter contact on a non-cutting move is within the
/// penetration the planner allows such a move (#271). The planner clears a
/// fixed-axis move's flat cutter against stock with the column audit, which
/// lets it sit `tolerance` into material, as a link along a floor skims the
/// skin a level left; the replay counts any touch. The contact is within
/// that allowance when the same audit clears the move against the stock
/// before the toolpath, which holds at least the material the move met.
fn within_allowance(
    incoming: &dyn StockSnapshot,
    path: &Toolpath,
    assembly: &Assembly,
    contact: &StockContact,
    tolerance: f64,
) -> bool {
    if contact.kind.is_cutting() || contact.component != Component::Cutter {
        return false;
    }
    let Some(Span::ConstantAxis { axis, moves }) = path.spans.get(contact.span) else {
        return false;
    };
    let Some(Curve3::Line { from, to }) = moves.get(contact.item).map(|motion| motion.curve) else {
        return false;
    };
    let cutter = assembly.cutter();
    let CutterShape::Flat { diameter } = cutter.shape() else {
        return false;
    };
    incoming.proves_clear(
        &Region::FlatCutterSweep {
            from,
            to,
            axis: *axis,
            radius: diameter / 2.0,
            flute: cutter.flute_length(),
        },
        tolerance,
    )
}

/// The replayed tip is this near a move it stands on, in millimetres.
const ON_MOVE_MM: f64 = 1e-6;

/// A replay contact as a finding on `path`, the published path replayed: its
/// witness in the part frame, the move the replay was running, where on
/// that move the tool stood, and which part of the tool met the stock.
pub(crate) fn contact_finding(path: &Toolpath, contact: &StockContact) -> Finding {
    use chipwise_finding::{At, Frame, MoveFraction};
    let span = path.spans.get(contact.span);
    let station = span.and_then(|span| station(span, contact));
    let cycle_stroke = match span {
        Some(Span::Cycle { holes, .. }) if contact.item < holes.len() => {
            crate::verification::cycle_phase(contact.kind).map(|phase| {
                chipwise_finding::CycleStroke {
                    phase,
                    visit: contact.cycle_visit,
                }
            })
        }
        _ => None,
    };
    let source = u32::try_from(contact.span)
        .ok()
        .zip(u32::try_from(contact.item).ok())
        .map(|(span, index)| chipwise_finding::Span { span, index });
    Finding {
        at: Some(At {
            frame: Frame::Part,
            xyz: station.map_or(contact.tip, |(_, at)| at).to_array(),
        }),
        source,
        cycle_stroke,
        move_fraction: station.and_then(|(fraction, _)| MoveFraction::new(fraction)),
        detail: Some(format!(
            "{:?} collided with remaining stock.",
            contact.component
        )),
        ..chipwise_camcore::pipeline::PathCollision::stock_contact(contact.component)
    }
}

/// Where on its own move the replay had the tool at a contact: the fraction
/// of the move's curve and the point of the move there. The replay runs a
/// move as chords and a hole as several strokes, so the fraction of its
/// time is not a place on the move. The replayed tip is, where it stands on
/// the move; the time only tells the turns of a helix apart. `None` for a
/// tip off the move, as on a hole's approach above its stroke, and for a
/// spline, whose parameter the replay does not keep.
fn station(span: &Span, contact: &StockContact) -> Option<(f64, Point3)> {
    let tip = contact.tip;
    let on_line = |from: Point3, to: Point3| {
        let along = to - from;
        let fraction = ((tip - from).dot(along) / along.length_squared()).clamp(0.0, 1.0);
        let at = from.lerp(to, fraction);
        (fraction.is_finite() && at.distance(tip) <= ON_MOVE_MM).then_some((fraction, at))
    };
    match span {
        Span::ConstantAxis { moves, .. } => match moves.get(contact.item)?.curve {
            Curve3::Line { from, to } => on_line(from, to),
            curve => {
                let fraction = chipwise_camcore::pipeline::PathCollision::replay_fraction(
                    &curve,
                    tip,
                    contact.fraction,
                );
                fraction
                    .is_finite()
                    .then(|| (fraction, curve.point_at(curve.length() * fraction)))
            }
        },
        Span::Simultaneous { samples, .. } => {
            let from = samples.get(contact.item.checked_sub(1)?)?;
            on_line(from.tip, samples.get(contact.item)?.tip)
        }
        Span::Cycle { axis, holes, cycle } => {
            use chipwise_toolpath::{CycleKind, MoveKind};
            let hole = holes.get(contact.item)?;
            let bottom = hole.top - axis.get() * hole.depth;
            // The stock model may collapse pecks and feed/rapid withdrawals.
            // Only identify a fraction where one canonical stroke is known.
            match (contact.kind, cycle.kind) {
                (MoveKind::Plunge, _) if cycle.peck.is_none() => on_line(hole.top, bottom),
                (MoveKind::Retract, CycleKind::Drill | CycleKind::Dwell) => {
                    on_line(bottom, hole.top + axis.get() * hole.retract)
                }
                _ => None,
            }
        }
        // A clearance request may contain several legs. Even if a leg
        // overlaps the endpoint chord, its fraction on that chord is not
        // a station on the replayed route. Keep the phase and exact witness.
        Span::Reposition { .. } => None,
        Span::Spline { .. } | Span::Event(_) => None,
    }
}

/// The pitch the job tolerance asks for. The farthest transverse projection
/// onto a native ray is pitch / sqrt(2): keep that sampling distance within
/// tolerance, and use at least 128 cells along the longest side when the
/// blank is small relative to tolerance.
fn requested_pitch(bounds: Aabb3, tolerance: f64) -> f64 {
    let size = bounds.extent().max_element();
    (tolerance * 2.0_f64.sqrt()).min(size / 128.0)
}

/// The built-in stock model: dexels at the pitch the tolerance asks for, or
/// the finest that fits when the blank is too large for that. A job plans
/// on it unless its planner was given another builder.
#[derive(Default)]
pub(crate) struct Dexels {
    pub(crate) sections: Option<Arc<chipwise_stockview::SectionStore>>,
}

impl StockBuilder for Dexels {
    fn identity(&self) -> [u8; 32] {
        // It has no settings: the blank and the tolerance decide the pitch.
        Sha256::digest(b"chipwise-cam dexel stock, coarsened at most twofold").into()
    }

    fn build(&self, blank: StockBlank, tolerance: f64) -> Result<Built, Finding> {
        discretize_source(blank, tolerance, None, self.sections.as_ref())
    }
    fn build_mesh(
        &self,
        mesh: &chipwise_stockview::BlankMesh,
        tolerance: f64,
    ) -> Result<Built, Finding> {
        let (min, max) = mesh.bounds();
        discretize_source(
            StockBlank::Box(Aabb3 {
                min: min.into(),
                max: max.into(),
            }),
            tolerance,
            Some(mesh),
            self.sections.as_ref(),
        )
    }
}

fn discretize_source(
    blank: StockBlank,
    tolerance: f64,
    mesh: Option<&chipwise_stockview::BlankMesh>,
    sections: Option<&Arc<chipwise_stockview::SectionStore>>,
) -> Result<Built, Finding> {
    let refused = |error: chipwise_stockview::StockError| {
        let mut finding = error.finding();
        finding.detail = Some(format!(
            "Cannot represent in-process stock at the {tolerance} mm job tolerance: {error}"
        ));
        finding
    };
    let exact = AnalyticStock::new(blank, tolerance).map_err(refused)?;
    let requested = requested_pitch(StockModel::bounds(&exact), tolerance);
    // A blank too large for the stock model at that pitch gets the finest
    // pitch that fits, up to a limit, and the job is told.
    let pitch = DexelStock::fitted_spacing(blank, requested).map_err(refused)?;
    let accepted = requested * MAX_COARSENING;
    if pitch > accepted {
        return Err(too_large(pitch, accepted, tolerance));
    }
    let settings = DexelSettings {
        spacing: Some(pitch),
        finish_tolerance: tolerance,
    };
    let mut stock = DexelStock::from_blank(blank, mesh, settings).map_err(refused)?;
    if let Some(store) = sections {
        stock = stock.with_section_store(store);
    }
    let pitch = stock.spacing().into_iter().fold(0.0, f64::max);
    let coarse = (pitch > requested * (1.0 + 1e-9)).then(|| coarse_resolution(pitch, requested));
    Ok(Built {
        stock: Arc::new(stock),
        coarse,
    })
}

/// The blank needs a ray pitch of `pitch_mm` to fit the stock model, coarser
/// than the `accepted_mm` the job tolerance allows.
fn too_large(pitch_mm: f64, accepted_mm: f64, tolerance: f64) -> Finding {
    Finding {
        observed: Some(pitch_mm),
        limit: Some(accepted_mm),
        detail: Some(format!(
            "The stock is too large to model at the {tolerance} mm job tolerance. It fits at a tolerance of {:.2} mm or coarser.",
            fitting_tolerance(pitch_mm)
        )),
        ..Finding::new(
            chipwise_finding::code::STOCK_TOO_LARGE,
            Class::Inconclusive,
            Severity::Error,
        )
    }
}

/// The smallest tolerance, rounded up to 0.01 mm, at which a stock that
/// needs this pitch is accepted.
fn fitting_tolerance(pitch: f64) -> f64 {
    (pitch / (MAX_COARSENING * 2.0_f64.sqrt()) * 100.0).ceil() / 100.0
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use tests::dexel;

#[cfg(test)]
mod blank_key_tests {
    use super::*;

    /// A box and a bar with equal bounds start from different stock, so
    /// their commits must not share cache entries (#121).
    #[test]
    fn equal_bounds_of_another_shape_key_differently() {
        let bounds = Bounds {
            min: [-30.0, -30.0, -1.0],
            max: [30.0, 30.0, 21.0],
        };
        let boxed = JobStock::shaped(
            bounds,
            0.01,
            None::<([f64; 3], [f64; 3], f64)>,
            Arc::new(Dexels::default()),
        );
        let bar = JobStock::shaped(
            bounds,
            0.01,
            Some(([0.0, 0.0, -1.0], [0.0, 0.0, 21.0], 30.0)),
            Arc::new(Dexels::default()),
        );
        let paths = |stock: &JobStock| stock.key().map(|key| key.paths);
        assert_ne!(paths(&boxed), paths(&bar));
        assert_eq!(paths(&boxed), paths(&JobStock::new(bounds, 0.01)));
    }

    /// The commit cache outlives a job, so the same blank under another
    /// builder must not share its entries.
    #[test]
    fn the_same_blank_under_another_builder_keys_differently() {
        struct Other;
        impl StockBuilder for Other {
            fn identity(&self) -> [u8; 32] {
                [7; 32]
            }
            fn build(&self, blank: StockBlank, tolerance: f64) -> Result<Built, Finding> {
                Dexels::default().build(blank, tolerance)
            }
        }
        let bounds = Bounds {
            min: [0.0; 3],
            max: [20.0, 20.0, 10.0],
        };
        let built_in = JobStock::new(bounds, 0.01);
        let other = JobStock::shaped(bounds, 0.01, None, Arc::new(Other));
        let paths = |stock: &JobStock| stock.key().map(|key| key.paths);
        assert!(paths(&built_in).is_some() && paths(&other).is_some());
        assert_ne!(paths(&built_in), paths(&other));
    }
}

#[cfg(test)]
mod size_tests {
    use super::*;
    use chipwise_geom::{Aabb3, Point3};

    fn long_blank(length: f64) -> (Bounds, StockBlank) {
        let bounds = Bounds {
            min: [0.0; 3],
            max: [length, 20.0, 10.0],
        };
        let blank = StockBlank::Box(Aabb3 {
            min: Point3::from_array(bounds.min),
            max: Point3::from_array(bounds.max),
        });
        (bounds, blank)
    }

    /// At the default tolerance the pitch asked for fits a 250 mm blank,
    /// and nothing is reported.
    #[test]
    fn a_blank_that_fits_is_modelled_as_the_tolerance_asks() {
        let (bounds, blank) = long_blank(250.0);
        let stock = JobStock::new(bounds, 0.1);
        let view = stock.initial_query_view(blank, 0.1).unwrap();
        assert!(dexel(&view).spacing()[0] <= 0.1 * 2.0_f64.sqrt());
        assert_eq!(stock.coarse(), None);
    }

    /// A 400 mm blank needs more cells along its length than the stock
    /// model has. It is modelled at the finest pitch that fits, and the job
    /// is told (#131).
    #[test]
    fn a_longer_blank_is_modelled_coarser_and_reported() {
        let (bounds, blank) = long_blank(400.0);
        let stock = JobStock::new(bounds, 0.1);
        assert_eq!(stock.coarse(), None, "not known before the stock is built");
        let view = stock.initial_query_view(blank, 0.1).unwrap();
        let finding = stock.coarse().expect("a coarser stock is reported");
        let pitch = dexel(&view).spacing()[0];
        assert!(pitch > 0.19 && pitch < 0.2, "{pitch}");
        assert_eq!(finding.resolution, Some(pitch));
        let requested = finding.limit.expect("the pitch the tolerance asks for");
        assert!((requested - 0.1 * 2.0_f64.sqrt()).abs() < 1e-12);
        assert_eq!(finding.code.as_str(), "stock.coarse_resolution");
        assert_eq!(finding.severity, Severity::Note);
        assert!(!finding.blocks_post());
        assert_eq!(
            finding.text(),
            "Stock is modelled at 0.20 mm, coarser than the 0.14 mm the tolerance asks for. \
             Stock checks resolve 0.14 mm."
        );
    }

    #[test]
    fn live_records_restore_the_original_coarse_finding() {
        if !crate::traces::reuse_enabled() {
            return;
        }
        let (bounds, blank) = long_blank(400.0);
        let stock = JobStock::new(bounds, 0.1);
        let held = stock.initial_query_view(blank, 0.1).unwrap();
        let original = stock.coarse().unwrap();
        let key = StockKey {
            paths: [1; 32],
            assemblies: [2; 32],
        };
        // Isolate the record round trip from the sweep. The report is
        // inherited unchanged from the blank by every completed cut.
        let mut cache = super::super::operation_cache::OperationCache::new(128 * 1024).commits;
        Committed {
            key: Some(key),
            stock: held.clone(),
            commits: 2,
            content: Arc::default(),
            coarse: Some(original.clone()),
            view: Arc::default(),
        }
        .remember(&mut cache, &held);
        let Ok(restored) = cache.get_or_commit(key, "cut", || panic!("expected live record"))
        else {
            panic!("restoration failed");
        };
        assert_eq!(restored.commits, 2);
        assert_eq!(restored.coarse.as_ref(), Some(&original));
        assert!(!Arc::ptr_eq(&restored.stock, &held));
    }

    /// A record of the stock taken before any operation needed it builds
    /// the blank, and the plan reports nothing for that. When an operation
    /// then needs the blank it is the one already built, and the report is
    /// made as it would have been.
    #[test]
    fn a_record_of_the_blank_changes_nothing_the_plan_reports() {
        struct Counted(std::sync::atomic::AtomicUsize);
        impl StockBuilder for Counted {
            fn identity(&self) -> [u8; 32] {
                Dexels::default().identity()
            }
            fn build(&self, blank: StockBlank, tolerance: f64) -> Result<Built, Finding> {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Dexels::default().build(blank, tolerance)
            }
        }
        let (bounds, blank) = long_blank(400.0);
        let builder = Arc::new(Counted(Default::default()));
        let stock = JobStock::shaped(bounds, 0.1, None, builder.clone());
        let mut commits = super::super::operation_cache::OperationCache::new(0).commits;
        assert!(
            stock.record(&mut commits, || None).is_none(),
            "no blank to build from"
        );
        let record = stock.record(&mut commits, || Some((blank, 0.1))).unwrap();
        assert_eq!(stock.coarse(), None);
        let view = stock.initial_query_view(blank, 0.1).unwrap();
        assert!(stock.coarse().is_some());
        assert_eq!(dexel(&record).spacing(), dexel(&view).spacing());
        assert_eq!(builder.0.load(std::sync::atomic::Ordering::Relaxed), 1);
        // Once built, a record needs nothing more.
        assert!(stock.record(&mut commits, || unreachable!()).is_some());
    }

    /// Past twice the pitch asked for, the blank is refused with the
    /// tolerance at which it would fit.
    #[test]
    fn a_blank_far_too_large_is_refused_with_the_tolerance_that_fits() {
        let (bounds, blank) = long_blank(1000.0);
        let stock = JobStock::new(bounds, 0.1);
        let Err(refusal) = stock.initial_query_view(blank, 0.1) else {
            panic!("a 1000 mm blank at 0.1 mm should be refused");
        };
        assert_eq!(refusal.code, chipwise_finding::code::STOCK_TOO_LARGE);
        assert!(refusal.blocks_post());
        // The pitch the blank needs and the coarsest the tolerance accepts.
        let accepted = refusal.limit.unwrap();
        assert!((accepted - 2.0 * 0.1 * 2.0_f64.sqrt()).abs() < 1e-12);
        assert!(refusal.observed.unwrap() > accepted);
        assert_eq!(
            refusal.text(),
            "The stock is too large to model at the 0.1 mm job tolerance. \
             It fits at a tolerance of 0.18 mm or coarser."
        );
        // The tolerance it names is accepted.
        let fitting = JobStock::new(bounds, 0.18);
        assert!(fitting.initial_query_view(blank, 0.18).is_ok());
        assert!(fitting.coarse().is_some());
    }
}

#[cfg(test)]
mod entry_tests {
    use super::*;
    use chipwise_cutter::{AssemblyGeometry, Cutter, CutterShape};
    use chipwise_geom::{Aabb3, Curve3, Point3, Unit3};
    use chipwise_stockview::StockView;
    use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId};
    use serde_json::json;

    const BLANK: Bounds = Bounds {
        min: [0.0, 0.0, 0.0],
        max: [40.0, 30.0, 20.0],
    };

    fn block() -> DexelStock {
        DexelStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::from_array(BLANK.min),
                max: Point3::from_array(BLANK.max),
            }),
            DexelSettings {
                spacing: Some(0.5),
                finish_tolerance: 0.01,
            },
        )
        .unwrap()
    }

    /// The block faced to `top` and its +X side milled back to `side` over
    /// the top half. The usual cut faces 2 mm off and mills 4 mm back (18, 36).
    fn first_side_cut_to(top: f64, side: f64) -> DexelStock {
        let tool = ToolId("flat".into());
        let mut tools = ToolTable::new();
        tools.insert(
            tool.clone(),
            Assembly::new(
                Cutter::new(CutterShape::Flat { diameter: 20.0 }, 25.0).unwrap(),
                AssemblyGeometry {
                    stickout: 30.0,
                    shank_diameter: 20.0,
                    neck: None,
                    gauge_length: None,
                    spindle_nose: None,
                },
                None,
            )
            .unwrap(),
        );
        let cut = |from: [f64; 3], to: [f64; 3]| Move {
            curve: Curve3::line(Point3::from_array(from), Point3::from_array(to)).unwrap(),
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(600.0),
            tag: Default::default(),
        };
        let path = Toolpath {
            op: OpId("first side".into()),
            tool,
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![
                    // Face: three passes of a 20 mm cutter at the top.
                    cut([-12.0, 5.0, top], [52.0, 5.0, top]),
                    cut([52.0, 5.0, top], [52.0, 15.0, top]),
                    cut([52.0, 15.0, top], [-12.0, 15.0, top]),
                    cut([-12.0, 15.0, top], [-12.0, 25.0, top]),
                    cut([-12.0, 25.0, top], [52.0, 25.0, top]),
                    // Side: the cutter's edge at `side`, down to Z10.
                    cut([52.0, 25.0, top], [side + 10.0, 42.0, 10.0]),
                    cut([side + 10.0, 42.0, 10.0], [side + 10.0, -12.0, 10.0]),
                ],
            }],
            tolerance: Default::default(),
        };
        block()
            .commit(&path, &tools, CommitOptions::default())
            .unwrap()
    }

    #[test]
    fn cached_publication_checks_the_full_motion_and_continuous_input() {
        let budget = ToleranceBudget::finishing();
        let make = |diameter| {
            Sweep::new(
                StockBlank::Box(Aabb3 {
                    min: Point3::ZERO,
                    max: Point3::from_array(BLANK.max),
                }),
                Assembly::new(
                    Cutter::new(CutterShape::Flat { diameter }, 3.).unwrap(),
                    AssemblyGeometry {
                        stickout: 4.,
                        shank_diameter: diameter,
                        neck: None,
                        gauge_length: None,
                        spindle_nose: None,
                    },
                    None,
                )
                .unwrap(),
                budget,
            )
        };
        let sibling = |dexels| {
            let mut stock = JobStock::with_test_stock(BLANK, 0.01, dexels);
            // Model siblings with identical external history identifiers.
            stock.committed.as_mut().unwrap().key = stock.blank_key;
            stock
        };
        let faced = sibling(first_side_cut_to(18., 36.));
        let raw = sibling(block());
        let path = |z, feed| Toolpath {
            op: OpId("cross".into()),
            tool: ToolId("mill".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![Move {
                    curve: Curve3::line(Point3::new(10., 15., 19.), Point3::new(30., 15., z))
                        .unwrap(),
                    kind: MoveKind::Link,
                    feed,
                    tag: Default::default(),
                }],
            }],
            tolerance: Default::default(),
        };
        let link = path(19., Feed::PerMinute(200.));
        let sweep = make(1.);
        let key = |sweep: &Sweep, stock: &JobStock, path: &Toolpath| {
            sweep.approval_key(
                stock,
                stock.committed.as_ref().unwrap().stock.as_ref(),
                path,
            )
        };
        assert!(sweep.approved.get().is_none());
        let token = crate::CancellationToken::default();
        sweep.approve(&faced, &link, &token).unwrap();
        let certified = Some(*sweep.approved.get().unwrap());
        // A finite positive input can still overflow the synthetic stock
        // clock. A hit may reuse geometry only after that clock is valid.
        let overflow = path(19., Feed::PerMinute(f64::MIN_POSITIVE));
        let fresh = make(1.).approve(&faced, &overflow, &token).unwrap_err();
        assert!(fresh.to_string().contains("duration is not representable"));
        let cached = sweep.approve(&faced, &overflow, &token).unwrap_err();
        assert_eq!(cached.to_string(), fresh.to_string());
        assert_eq!(certified, sweep.approved.get().copied());
        let faster = path(19., Feed::PerMinute(210.));
        let (geometry, rates) = certified.unwrap();
        let (unchanged, edited) = key(&sweep, &faced, &faster).unwrap();
        assert_eq!(geometry, unchanged);
        assert_ne!(rates, edited);
        sweep.approve(&faced, &faster, &token).unwrap();
        let per_rev = path(19., Feed::PerRevolution(200.));
        assert_ne!(geometry, key(&sweep, &faced, &per_rev).unwrap().0);
        let dwell = |seconds| {
            let mut event = link.clone();
            event
                .spans
                .push(Span::Event(MachineEvent::Dwell { seconds }));
            key(&sweep, &faced, &event).unwrap().0
        };
        assert_ne!(dwell(0.5), dwell(1.));
        assert_ne!(
            certified,
            key(
                &sweep,
                &faced,
                &path(19_f64.next_up(), Feed::PerMinute(200.))
            )
        );
        assert_ne!(certified, key(&sweep, &faced, &path(19., Feed::Rapid)));
        assert_ne!(certified, key(&make(1_f64.next_up()), &faced, &link));
        assert_ne!(certified, key(&sweep, &raw, &link));
        let error = sweep.approve(&raw, &link, &token).unwrap_err();
        let finding = error.finding();
        assert_eq!(finding.code.as_str(), "plan.stock_clearance");
        assert_eq!(finding.class, chipwise_finding::Class::Collision);
        assert_eq!(finding.source.map(|s| (s.span, s.index)), Some((0, 0)));
        assert!(finding.observed.is_none());
        let evidence = error.diagnostic(&top());
        assert_eq!(evidence["code"], "stock_clearance");
        assert_eq!(evidence["stockOutcome"], "contact");
        assert_eq!(evidence["stockComponent"], "cutter");
        assert_eq!(evidence["stockSpan"], 0);
        let point = finding.at.unwrap().xyz;
        assert!(point[2] > 19. && point[2] < 20.);
        assert_eq!(evidence["at"]["xyz"], json!(point));

        // Same tool passes tangent to the top. No strictly interior point
        // and no measurable penetration may be fabricated at this limit.
        let mut tangent = path(20., Feed::PerMinute(200.));
        if let Span::ConstantAxis { moves, .. } = &mut tangent.spans[0] {
            moves[0].curve =
                Curve3::line(Point3::new(10., 15., 20.), Point3::new(30., 15., 20.)).unwrap();
        }
        let error = sweep.approve(&raw, &tangent, &token).unwrap_err();
        let finding = error.finding();
        assert_eq!(finding.class, chipwise_finding::Class::Inconclusive);
        assert!(finding.observed.is_none());
        let evidence = error.diagnostic(&top());
        assert_eq!(evidence["stockOutcome"], "unresolved");
        assert_eq!(evidence["stockReason"], "boundary");
        assert_eq!(evidence["stockComponent"], "cutter");
        sweep.approve(&faced, &link, &token).unwrap();
        let cold = make(1.);
        assert!(cold.approved.get().is_none());
        assert!(cold.approve(&raw, &link, &token).is_err());
        assert!(cold.approved.get().is_none());
        token.cancel();
        assert!(sweep.approve(&faced, &link, &token).is_err());
    }

    /// The top setup at the blank's origin, and the same block turned over
    /// about X with its zero on the old underside.
    fn top() -> Value {
        json!({
            "origin_model": [0.0, 0.0, 0.0],
            "rotation": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        })
    }

    fn turned_over() -> Value {
        json!({
            "origin_model": [0.0, 30.0, 0.0],
            "rotation": [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]],
        })
    }

    #[test]
    fn before_anything_is_cut_a_setup_starts_from_the_blank() {
        let stock = JobStock::new(BLANK, 0.01);
        let entry = stock.entry(&top()).unwrap();
        assert_eq!(entry.source, EntrySource::Blank);
        assert_eq!(entry.faces, BLANK);
        assert_eq!(entry.enclosure, BLANK);
        let flipped = stock.entry(&turned_over()).unwrap();
        assert_eq!(flipped.source, EntrySource::Blank);
        assert_eq!(flipped.faces, flipped.enclosure);
        assert_eq!(flipped.faces.min, [0.0, 0.0, -20.0]);
        assert_eq!(flipped.faces.max, [40.0, 30.0, 0.0]);
        assert_eq!(stock.entry(&json!({})), None);
    }

    #[test]
    fn a_later_setup_starts_from_what_the_first_side_left() {
        let cut = first_side_cut_to(18.0, 36.0);
        let error = StockView::sampling_error(&cut);
        let stock = JobStock::with_test_stock(BLANK, 0.01, cut.clone());
        let entry = stock.entry(&top()).unwrap();
        assert_eq!(entry.source, EntrySource::Carried);
        // The faced top is flat and square to Z, so its face is read exactly.
        // The enclosure allows for what the rays could miss.
        assert!((entry.faces.max[2] - 18.0).abs() < 1e-6, "{entry:?}");
        assert!(
            entry.enclosure.max[2] >= 18.0
                && entry.enclosure.max[2] <= 18.0 + error + EXTENT_GRID / 2.0 + 1e-6,
            "{entry:?}"
        );
        // The side cut does not reach the bottom half, so X is still full.
        for bounds in [entry.faces, entry.enclosure] {
            assert_eq!(bounds.max[0], 40.0);
            assert_eq!(bounds.min, BLANK.min);
        }

        // Turned over, the faced top is the surface the part rests on,
        // 18 mm below zero.
        let flipped = stock.entry(&turned_over()).unwrap();
        assert_eq!(flipped.source, EntrySource::Carried);
        assert_eq!(flipped.faces.max[2], 0.0);
        assert!((flipped.faces.min[2] + 18.0).abs() < 1e-6, "{flipped:?}");
        assert!(
            flipped.enclosure.min[2] <= -18.0
                && flipped.enclosure.min[2] >= -18.0 - error - EXTENT_GRID / 2.0 - 1e-6,
            "{flipped:?}"
        );
    }

    #[test]
    fn the_jaws_meet_the_stock_that_stands_in_their_grip() {
        // The first side milled +X back to 36 over its top half. Held the
        // same way up, the jaws close on the full-width bottom half.
        let stock = JobStock::with_test_stock(BLANK, 0.01, first_side_cut_to(18.0, 36.0));
        let faces = stock.entry(&top()).unwrap().faces;
        assert_eq!(stock.gripped(&top(), faces, 6.0), Some(faces));

        // Turned over, the milled half is at the bottom, between the jaws,
        // and the full width overhangs them.
        let faces = stock.entry(&turned_over()).unwrap().faces;
        assert_eq!(faces.max[0], 40.0);
        let gripped = stock.gripped(&turned_over(), faces, 6.0).unwrap();
        assert!((gripped.max[0] - 36.0).abs() < 1e-6, "{gripped:?}");
        assert_eq!(
            Bounds {
                max: [faces.max[0], gripped.max[1], gripped.max[2]],
                ..gripped
            },
            faces
        );
        // A grip that reaches past the milled half meets the full width.
        assert_eq!(stock.gripped(&turned_over(), faces, 9.0), Some(faces));

        // Nothing is known of a blank that has not been cut.
        let uncut = JobStock::new(BLANK, 0.01);
        assert_eq!(uncut.gripped(&top(), BLANK, 6.0), None);
    }

    #[test]
    fn a_micrometre_on_the_first_side_leaves_the_next_setup_as_it_was() {
        let exact = JobStock::with_test_stock(BLANK, 0.01, first_side_cut_to(18.0, 36.0));
        let near = JobStock::with_test_stock(BLANK, 0.01, first_side_cut_to(18.002, 36.0015));
        let setup = turned_over();
        let entry = exact.entry(&setup).unwrap();
        assert_eq!(near.entry(&setup).unwrap(), entry);
        assert_eq!(
            near.gripped(&setup, entry.faces, 6.0),
            exact.gripped(&setup, entry.faces, 6.0)
        );
        // A real change still moves it.
        let deeper = JobStock::with_test_stock(BLANK, 0.01, first_side_cut_to(17.5, 36.0));
        assert_ne!(deeper.entry(&setup).unwrap().faces, entry.faces);
    }

    #[test]
    fn the_entry_enclosure_holds_every_point_of_the_carried_stock() {
        let cut = first_side_cut_to(18.0, 36.0);
        let stock = JobStock::with_test_stock(BLANK, 0.01, cut.clone());
        let entry = stock.entry(&top()).unwrap().enclosure;
        let mut inside = 0;
        for i in 0..=80 {
            for j in 0..=60 {
                for k in 0..=80 {
                    let point = [i as f64 * 0.5, j as f64 * 0.5, k as f64 * 0.25];
                    if cut.occupied(Point3::from_array(point)).unwrap().inside {
                        inside += 1;
                        assert!(
                            (0..3).all(|a| point[a] >= entry.min[a] && point[a] <= entry.max[a]),
                            "stock at {point:?} is outside {entry:?}"
                        );
                    }
                }
            }
        }
        // Most of the block is still there, and the faced layer is not.
        assert!(inside > 300_000, "{inside}");
        assert!(!cut.occupied(Point3::new(20.0, 15.0, 19.0)).unwrap().inside);
    }
}

#[cfg(test)]
mod contact_tests {
    use super::*;
    use chipwise_finding::{Body, Frame, ToolPart};
    use chipwise_geom::Unit3;
    use chipwise_toolpath::{CycleKind, HoleCycle, HoleTarget, Move, MoveKind, OpId, ToolId};

    fn path(spans: Vec<Span>) -> Toolpath {
        Toolpath {
            op: OpId("cut".into()),
            tool: ToolId("mill".into()),
            spans,
            tolerance: Default::default(),
        }
    }

    fn fixed(curves: impl IntoIterator<Item = Curve3>) -> Span {
        let moves = curves.into_iter().map(|curve| Move {
            curve,
            kind: MoveKind::Link,
            feed: Feed::PerMinute(100.0),
            tag: Default::default(),
        });
        Span::ConstantAxis {
            axis: Unit3::Z,
            moves: moves.collect(),
        }
    }

    /// The holder meeting stock on move `item` of `span`, `time` of the way
    /// through the replay of that move, with the replayed tip at `tip`.
    fn contact(span: usize, item: usize, time: f64, tip: Point3) -> StockContact {
        StockContact {
            cycle_visit: None,
            kind: MoveKind::Link,
            span,
            item,
            fraction: time,
            tip,
            component: Component::Holder,
        }
    }

    fn station(finding: &Finding) -> Option<f64> {
        finding.move_fraction.map(|fraction| fraction.get())
    }

    fn witness(finding: &Finding) -> Point3 {
        let at = finding.at.unwrap();
        assert_eq!(at.frame, Frame::Part);
        Point3::from_array(at.xyz)
    }

    #[test]
    fn clearance_contact_preserves_the_phase_without_inventing_a_chord_station() {
        use chipwise_toolpath::{Clearance, Pose, RepositionReason};
        let pose = |z| Pose {
            tip: Point3::new(4., 2., z),
            axis: Unit3::Z,
        };
        let lift = path(vec![Span::Reposition {
            from: pose(1.),
            to: pose(5.),
            via: Clearance::Plane {
                point: pose(10.).tip,
                normal: Unit3::Z,
            },
            reason: RepositionReason::BetweenPasses,
        }]);
        for (phase, height) in [(0, 2.), (2, 8.)] {
            let point = pose(height).tip;
            let finding = contact_finding(&lift, &contact(0, phase, 0.5, point));
            assert_eq!(finding.source.unwrap().index, phase as u32);
            assert_eq!(station(&finding), None);
            assert_eq!(witness(&finding), point);
        }
    }

    /// A line out and the same line back pass every point twice. A contact
    /// at one point on each is two contacts, each at its own station, and
    /// the same contact however it is worded.
    #[test]
    fn contacts_at_one_point_on_two_moves_keep_their_own_stations() {
        let (near, far) = (Point3::new(0.0, 0.0, 5.0), Point3::new(10.0, 0.0, 5.0));
        let out_and_back = path(vec![fixed([
            Curve3::Line {
                from: near,
                to: far,
            },
            Curve3::Line {
                from: far,
                to: near,
            },
        ])]);
        let tip = Point3::new(4.0, 0.0, 5.0);
        let out = contact_finding(&out_and_back, &contact(0, 0, 0.4, tip));
        let back = contact_finding(&out_and_back, &contact(0, 1, 0.6, tip));
        for (finding, item, fraction) in [(&out, 0, 0.4), (&back, 1, 0.6)] {
            assert_eq!(finding.code.as_str(), "plan.stock_contact");
            assert_eq!(finding.class, Class::Collision);
            assert_eq!(finding.tool_part, Some(ToolPart::Holder));
            assert_eq!(finding.body, Some(Body::Stock));
            assert_eq!(finding.source.map(|s| (s.span, s.index)), Some((0, item)));
            assert!((station(finding).unwrap() - fraction).abs() < 1e-12);
            assert!(witness(finding).distance(tip) < 1e-12);
            assert!(finding.blocks_post());
        }
        assert_ne!(out.id(), back.id());
        let reworded = Finding {
            detail: Some("The holder met the stock.".into()),
            ..out.clone()
        };
        assert_eq!(reworded.id(), out.id());
        // A move the path does not have gives no station, only the witness.
        let lost = contact_finding(&out_and_back, &contact(3, 0, 0.4, tip));
        assert_eq!(station(&lost), None);
        assert_eq!(witness(&lost), tip);
    }

    /// The replay reports how far through its own run of a move it was. On
    /// a hole that run has an approach, a plunge and a retract, and on an
    /// arc it follows chords, so the station is read from where the tip
    /// stood, and is left out where the tip was not on the move.
    #[test]
    fn a_station_is_where_the_tip_stood_and_never_the_time_of_the_replay() {
        // A quarter turn of radius 10 replayed as one chord: half way along
        // the chord is half way round the arc, whatever the clock said.
        let arc = Curve3::Arc {
            from: Point3::new(10.0, 0.0, 0.0),
            to: Point3::new(0.0, 10.0, 0.0),
            center: Point3::ZERO,
            normal: Unit3::Z,
        };
        let turned = path(vec![fixed([arc])]);
        let on_chord = Point3::new(5.0, 5.0, 0.0);
        for time in [0.3, 0.5, 0.7] {
            let finding = contact_finding(&turned, &contact(0, 0, time, on_chord));
            assert!((station(&finding).unwrap() - 0.5).abs() < 1e-9, "{time}");
            // The witness is the arc's own point there, not the chord's.
            let at = witness(&finding);
            assert!((at.length() - 10.0).abs() < 1e-9, "{at}");
            assert!((at.x - at.y).abs() < 1e-9, "{at}");
        }

        // A hole 10 mm deep from Z0, returning to Z5. Most of the way
        // through its replay the tool is half way down the stroke.
        let hole = HoleTarget {
            top: Point3::ZERO,
            depth: 10.0,
            retract: 5.0,
        };
        let cycle = HoleCycle {
            kind: CycleKind::Drill,
            feed: Feed::PerMinute(100.0),
            dwell_s: None,
            peck: None,
            reentry: None,
            lift: None,
            shift: None,
            shift_angle: None,
            pitch: None,
        };
        let drilled = path(vec![Span::Cycle {
            axis: Unit3::Z,
            cycle,
            holes: vec![hole],
        }]);
        let half_way = Point3::new(0.0, 0.0, -5.0);
        let mut hit = contact(0, 0, 0.9, half_way);
        hit.kind = MoveKind::Plunge;
        let plunge = contact_finding(&drilled, &hit);
        hit.kind = MoveKind::Retract;
        let retract = contact_finding(&drilled, &hit);
        assert_ne!(
            plunge.id(),
            retract.id(),
            "opposite visits to the same point"
        );
        assert!((station(&plunge).unwrap() - 0.5).abs() < 1e-12);
        assert_eq!(witness(&plunge), half_way);
        assert!((station(&retract).unwrap() - 1.0 / 3.0).abs() < 1e-12);
        hit.fraction = 0.1;
        assert_eq!(retract.id(), contact_finding(&drilled, &hit).id());

        // The native stock sweep collapses pecks. Its one long plunge
        // cannot identify which shorter stroke crossed this point.
        let pecked = |feed| {
            path(vec![Span::Cycle {
                axis: Unit3::Z,
                cycle: HoleCycle {
                    kind: CycleKind::Peck,
                    peck: Some(6.0),
                    reentry: Some(2.0),
                    feed: Feed::PerMinute(feed),
                    ..cycle
                },
                holes: vec![hole],
            }])
        };
        let peck = contact_finding(&pecked(100.), &hit);
        assert_eq!(station(&peck), None);
        assert_eq!(peck.cycle_stroke.unwrap().visit, None);
        hit.cycle_visit = Some(0);
        let first = contact_finding(&pecked(100.), &hit);
        hit.cycle_visit = Some(1);
        let second = contact_finding(&pecked(100.), &hit);
        assert_ne!(first.id(), second.id());
        assert_eq!(second.id(), contact_finding(&pecked(400.), &hit).id());
        let wire = serde_json::to_string(&second).unwrap();
        assert_eq!(serde_json::from_str::<Finding>(&wire).unwrap(), second);
        // On the approach the tool is above the stroke: the hole is named
        // and the witness kept, with no place on the stroke made up.
        let above = Point3::new(0.0, 0.0, 2.0);
        let approach = contact_finding(&drilled, &contact(0, 0, 0.1, above));
        assert_eq!(station(&approach), None);
        assert_eq!(witness(&approach), above);
        assert_eq!(approach.source.map(|s| (s.span, s.index)), Some((0, 0)));
        assert_ne!(approach.id(), plunge.id());
    }
}

#[cfg(test)]
#[path = "stock_allowance_tests.rs"]
mod allowance_tests;

#[cfg(test)]
#[path = "stock_audited_tests.rs"]
mod audited_tests;
