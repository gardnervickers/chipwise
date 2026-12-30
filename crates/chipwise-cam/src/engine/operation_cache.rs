//! Cache canonical operation results separately from stock replays. Path
//! entries use the resolved input key, including the incoming stock's
//! content, and keep the cutting history or commit record their planner
//! read beyond it. Replays use the successor stock key, so edits that
//! generate identical path geometry and tool assemblies reuse the same
//! sweep.

use crate::{
    spec::OpKind,
    traces::{Trace, TraceStore},
};
use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    sync::Arc,
    time::Instant,
};

use chipwise_camcore::pipeline::{PlanError, PlanErrorKind::Validation, Stage};
use chipwise_chain::ValidatedToolpath;
use chipwise_stockview::{CutTiles, StockHandoff, StockSnapshot};
use chipwise_toolpath::OpId;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    JobInputs, NextPlanError, NextPlanner, OperationPathStore, PlanOperation, PlannedOperation,
    prepare_sweep, run,
    setting_reads::{SettingReads, Shape, Shapes, Stamped},
    spec::params::{LEAD_IN_LINE, LEAD_IN_PERPENDICULAR, LEAD_IN_RADIUS},
    spindle::Unavailable,
    stock::{self, Committed, JobStock, StockKey, Sweep, SweepFailure},
    stock_reads::{HeldBy, Observed, ReadLog, Reads},
};
use crate::{Job, Operation, OperationPlanning};

mod stock_cache_limit;

pub(crate) type Key = [u8; 32];

const MAX_COMMIT_ENTRIES: usize = 96;
// Paths are kept by size, not by count, so the revisions of a large job
// stay resident: this holds several revisions of both setups of the
// default manifold. Accounting charges paths at twice their encoded size.
const MAX_PATH_BYTES: usize = 192 * 1024 * 1024;

pub(super) fn digest(value: impl Serialize) -> Option<Key> {
    crate::traces::input_key(&value)
}

pub(crate) fn combine(previous: Key, next: Key) -> Key {
    let mut hash = Sha256::new();
    hash.update(previous);
    hash.update(next);
    hash.finalize().into()
}

pub(crate) fn scope(
    part_key: Key,
    job: &Job,
    inputs: &Value,
    machine: &chipwise_feeds::MachineProfile,
    registry_revision: u64,
    stock_builder: [u8; 32],
    coolant: impl Serialize,
) -> Option<Key> {
    // Local inputs are keyed separately so editing one operation does not
    // invalidate the prefix or an unchanged suffix.
    let mut settings = serde_json::to_value(job).ok()?;
    let settings = settings.as_object_mut()?;
    // The post affects planning through available coolant and whether
    // transfer corners are exact. Key those two decisions separately.
    // Stock accuracy is the simulation's alone.
    for field in [
        "operations",
        "setups",
        "fixtures",
        "postprocessor",
        "post_options",
        "stock_accuracy",
    ] {
        settings.remove(field);
    }
    if let Some(prefs) = settings.get_mut("prefs").and_then(Value::as_object_mut) {
        prefs.remove("keepOperationOrder");
    }
    // A swarf job can use a different machine model for the entire setup.
    digest((
        part_key,
        settings,
        inputs,
        machine,
        job.machine_fingerprint().ok()?,
        registry_revision,
        super::uses_swarf(job),
        // A plan made on one stock model is never reused on another.
        stock_builder,
        job.exact_link_corners(),
        coolant,
    ))
}

type CachedResult = Result<CachedOperation, NextPlanError>;

/// What a plan read of its incoming stock beyond the content key: the
/// cutting history and the commit record, each named when it was read.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Beyond {
    cutting: Option<Key>,
    history: Option<Key>,
}

impl Beyond {
    /// `None` when the stock cannot name something the plan read.
    fn of(observed: Observed, stock: &JobStock) -> Option<Self> {
        let named = |read: bool, key: &dyn Fn() -> Option<Key>| {
            if read { key().map(Some) } else { Some(None) }
        };
        Some(Self {
            cutting: named(observed.cutting, &|| stock.cutting_key())?,
            history: named(observed.history, &|| stock.history_key())?,
        })
    }

    fn holds(&self, stock: &JobStock) -> bool {
        self.cutting
            .is_none_or(|key| stock.cutting_key() == Some(key))
            && self
                .history
                .is_none_or(|key| stock.history_key() == Some(key))
    }
}

pub(crate) struct OperationCache {
    paths: TraceStore<Key, Beyond, CachedResult>,
    /// Results keyed without incoming stock, with the stock questions their
    /// planner asked. A result is reused when the incoming stock answers
    /// them all as before.
    reads: TraceStore<Key, (ReadLog, Observed), CachedResult>,
    path_store: Option<Arc<dyn OperationPathStore>>,
    pub(crate) commits: CommitCache,
    /// Which settings earlier plans of each operation read.
    shapes: Shapes,
    /// The inputs, settings and incoming stock content each operation was
    /// last planned with, to say in the timing log why a plan ran again.
    last_planned: HashMap<String, [Option<Key>; 3]>,
    /// Operations, by their key without stock, whose recorded reads took
    /// longer to check than the plan took to make. They are planned again
    /// instead of checked: an availability rule, outputs are the same.
    costly_checks: HashSet<Key>,
}

impl Default for OperationCache {
    fn default() -> Self {
        Self::new(stock_cache_limit::max_bytes())
    }
}

impl OperationCache {
    pub(crate) fn new(max_bytes: u64) -> Self {
        Self::with_limits(max_bytes, max_bytes)
    }

    pub(crate) fn with_limits(max_bytes: u64, tile_bytes: u64) -> Self {
        Self {
            paths: TraceStore::new(usize::MAX, MAX_PATH_BYTES),
            reads: TraceStore::new(usize::MAX, MAX_PATH_BYTES),
            path_store: None,
            commits: CommitCache::new(max_bytes, tile_bytes),
            shapes: Shapes::default(),
            last_planned: HashMap::new(),
            costly_checks: HashSet::new(),
        }
    }
}

type CommitEntry = Trace<StockKey, (), Result<Committed, SweepFailure>>;

pub(crate) struct CommitCache {
    verify: bool,
    // Several plans may own the same cut. Dropping a newer plan must
    // not hide a still-live owner of the same key under the entry cap.
    live: TraceStore<StockKey, (), stock::LiveCommit>,
    entries: TraceStore<StockKey, (), Result<Committed, SweepFailure>>,
    /// What each commit did to each ray tile, so a commit on stock that
    /// differs elsewhere sweeps only the tiles that differ.
    tiles: Option<Arc<CutTiles>>,
    // References from retained states and history blocks. A shared parent
    // contributes its own child references only once.
    allocations: HashMap<usize, usize>,
    bytes: usize,
    max_bytes: u64,
    #[cfg(test)]
    hits: usize,
    #[cfg(test)]
    misses: Vec<String>,
}

impl CommitCache {
    fn new(max_bytes: u64, tile_bytes: u64) -> Self {
        // Snapshot charges depend on which other entries still share the
        // same allocations. Evict below using that shared accounting.
        let entries = TraceStore::new(usize::MAX, usize::MAX);
        Self {
            verify: false,
            live: TraceStore::new(MAX_COMMIT_ENTRIES, max_bytes as usize),
            tiles: (tile_bytes != 0 && entries.is_enabled())
                // The rays it keeps are mostly those of the snapshots above.
                .then(|| Arc::new(CutTiles::new(tile_bytes as usize))),
            entries,
            allocations: HashMap::new(),
            bytes: 0,
            max_bytes,
            #[cfg(test)]
            hits: 0,
            #[cfg(test)]
            misses: Vec::new(),
        }
    }
}

impl CommitCache {
    // Derived query views can grow long after insertion. Re-read their
    // published sizes in most-recent-commit order. They yield to all
    // snapshot and live entries and never affect reuse evidence.
    pub(crate) fn trim_views(&mut self) {
        let mut spare = (self.max_bytes as usize)
            .saturating_sub(self.bytes)
            .saturating_sub(self.live.bytes);
        for entry in self.entries.entries.iter_mut().rev() {
            if let Ok(stock) = &mut entry.value {
                stock.trim_view(&mut spare);
            }
        }
    }

    pub(crate) fn disable_live(&mut self) {
        self.live = TraceStore::disabled();
    }

    pub(super) fn remember(&mut self, key: StockKey, entry: stock::LiveCommit) {
        if !self.live.is_enabled() || !self.entries.is_enabled() {
            return;
        }
        let bytes = size_of::<Trace<StockKey, (), stock::LiveCommit>>() + entry.allocation();
        if bytes <= (self.max_bytes as usize).saturating_sub(self.bytes) {
            // insert_variant enforces both limits before appending.
            self.prune_expired();
            self.live.insert_variant(key, (), entry, bytes);
            self.trim_live();
        }
    }

    fn prune_expired(&mut self) {
        let live = &mut self.live;
        live.entries.retain(|entry| {
            if entry.value.live() {
                true
            } else {
                live.bytes -= entry.bytes;
                false
            }
        });
    }

    // Strong snapshots always have priority, even over a recently used
    // weak entry. No second budget and no strong reference to the owner.
    fn trim_live(&mut self) {
        let spare = (self.max_bytes as usize).saturating_sub(self.bytes);
        if self.live.bytes <= spare {
            return;
        }
        self.prune_expired();
        while self.live.bytes > spare {
            self.live.pop_oldest().expect("charged live entry");
        }
    }

    pub(crate) fn set_verify(&mut self, enabled: bool) {
        self.verify = enabled;
        if let Some(tiles) = &self.tiles {
            tiles.set_verify(enabled);
        }
    }

    pub(super) fn tiles(&self) -> Option<Arc<CutTiles>> {
        self.tiles.clone()
    }

    pub(super) fn get_or_commit(
        &mut self,
        key: StockKey,
        operation: &str,
        commit: impl FnOnce() -> Result<Committed, SweepFailure>,
    ) -> Result<Committed, SweepFailure> {
        if self.max_bytes == 0 || !self.entries.is_enabled() {
            return commit();
        }
        if let Some(result) = self.entries.get(&key, |_, _| true).cloned().or_else(|| {
            self.live
                .matching(&key, stock::LiveCommit::live, |_, _| true)?
                .restore(key)
                .map(Ok)
        }) {
            #[cfg(test)]
            {
                self.hits += 1;
            }
            if self.verify {
                let identity = |result: &Result<Committed, SweepFailure>| {
                    result.as_ref().ok().map(|state| {
                        (
                            state.stock.material_fingerprint(),
                            state.stock.cutting_fingerprint(),
                            state.stock.clock_s().map(f64::to_bits),
                        )
                    })
                };
                assert!(
                    identity(&result) == identity(&commit()),
                    "{operation}: a reused stock commit differs from a fresh one"
                );
            }
            self.trim_views();
            return result;
        }
        #[cfg(test)]
        self.misses.push(operation.to_owned());
        let tiles_before = self.tiles.as_ref().map(|tiles| tiles.stats());
        let result = commit();
        let cached = result.clone();
        self.retain(&cached);
        self.entries.insert(key, (), cached, 0);
        let before_eviction = self.bytes;
        while self.entries.entries.len() > MAX_COMMIT_ENTRIES || self.bytes as u64 > self.max_bytes
        {
            let oldest = self.entries.pop_oldest().expect("cache budget exceeded");
            self.release(&oldest);
        }
        self.trim_live();
        self.trim_views();
        if crate::timing::enabled() {
            let tiles = self
                .tiles
                .as_ref()
                .zip(tiles_before)
                .map(|(tiles, before)| {
                    let now = tiles.stats();
                    format!(
                        ", {} of {} ray tiles reused, {} tile bytes",
                        now.hits - before.hits,
                        now.hits + now.misses - before.hits - before.misses,
                        tiles.bytes()
                    )
                });
            eprintln!(
                "chipwise-cam timing: {operation} commit cache miss ({} entries, {} bytes, {before_eviction} before eviction{})",
                self.entries.entries.len(),
                self.bytes,
                tiles.unwrap_or_default(),
            );
        }
        result
    }

    fn retain(&mut self, entry: &Result<Committed, SweepFailure>) {
        self.bytes += size_of::<CommitEntry>();
        match entry {
            Ok(stock) => self.retain_stock(stock.stock.as_ref()),
            Err(error) => self.bytes += error.heap_bytes(),
        }
    }

    fn release(&mut self, entry: &Result<Committed, SweepFailure>) {
        self.bytes -= size_of::<CommitEntry>();
        match entry {
            Ok(stock) => self.release_stock(stock.stock.as_ref()),
            Err(error) => self.bytes -= error.heap_bytes(),
        }
    }

    /// Charge a snapshot's allocations once however many entries share
    /// them. A model that visits none is charged its whole size.
    fn retain_stock(&mut self, stock: &dyn StockSnapshot) {
        let mut shares = false;
        stock.visit_allocations(&mut |address, bytes| {
            shares = true;
            let count = self.allocations.entry(address).or_default();
            *count += 1;
            if *count == 1 {
                self.bytes += bytes;
                true
            } else {
                false
            }
        });
        if !shares {
            self.bytes += stock.estimated_bytes();
        }
    }

    fn release_stock(&mut self, stock: &dyn StockSnapshot) {
        let mut shares = false;
        stock.visit_allocations(&mut |address, bytes| {
            shares = true;
            let Entry::Occupied(mut count) = self.allocations.entry(address) else {
                unreachable!("retained replay allocation");
            };
            if *count.get() == 1 {
                count.remove();
                self.bytes -= bytes;
                true
            } else {
                *count.get_mut() -= 1;
                false
            }
        });
        if !shares {
            self.bytes -= stock.estimated_bytes();
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.entries.len()
    }

    #[cfg(test)]
    pub(crate) fn report_storage(&self, sample: &str) {
        let old_charge = self
            .entries
            .entries
            .iter()
            .map(|entry| {
                let result = &entry.value;
                size_of::<CommitEntry>()
                    + size_of::<usize>()
                    + result
                        .as_ref()
                        .map_or_else(SweepFailure::heap_bytes, |stock| {
                            stock.stock.estimated_bytes()
                        })
            })
            .sum::<usize>();
        // A hash table slot stores a key, count and a control byte. The
        // maximum occupied fraction is 7/8 for the maps used here.
        let index_bytes =
            self.allocations.capacity().div_ceil(7) * 8 * (size_of::<(usize, usize)>() + 1);
        eprintln!(
            "{sample} commit cache: {} entries, {} misses, {} replay bytes, ~{index_bytes} index bytes, {old_charge} bytes charging each ray and snapshot separately",
            self.entries.entries.len(),
            self.misses.len(),
            self.bytes,
        );
    }
}

#[derive(Clone)]
struct CachedOperation {
    planned: PlannedOperation,
    fingerprint: Option<Key>,
    sweep: Option<Arc<Sweep>>,
    /// Digest of the canonical motion's geometry, which alone names the
    /// stock it leaves.
    path_digest: Option<Key>,
    /// The values written in place of settings and the questions asked
    /// instead, checked on reuse and written in when published.
    stamped: Stamped,
}

impl OperationCache {
    pub(crate) fn is_enabled(&self) -> bool {
        self.paths.is_enabled()
    }

    /// Keep nothing between runs.
    pub(crate) fn disable(&mut self) {
        self.paths = TraceStore::disabled();
        self.reads = TraceStore::disabled();
        self.commits.entries = TraceStore::disabled();
        self.commits.disable_live();
    }

    pub(crate) fn set_path_store(&mut self, store: Arc<dyn OperationPathStore>) {
        self.path_store = Some(store);
    }

    /// A planner that panics fails its own operation, not the job's whole
    /// plan, so the operations after it still plan. The coolant the machine
    /// and the post can give is read only as the plan is published.
    pub(crate) fn plan(
        &mut self,
        registration: &super::RegisteredPlanner,
        operation: &Operation,
        target: &Value,
        inputs: JobInputs<'_>,
        stock: &mut JobStock,
        coolant: Unavailable<'_>,
        observers: Option<super::Observers<'_>>,
    ) -> (Published, OperationPlanning) {
        let started = Instant::now();
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.plan_guarded(
                registration,
                operation,
                target,
                inputs,
                stock,
                coolant,
                observers,
            )
        }))
        .unwrap_or_else(|payload| {
            if payload.is::<crate::ObserverPanic>() {
                std::panic::resume_unwind(payload.downcast::<crate::ObserverPanic>().unwrap().0);
            }
            let message = payload
                .downcast_ref::<&str>()
                .map(|text| text.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown cause".into());
            (
                (
                    Err(NextPlanError::Strategy {
                        operation: operation.id.clone(),
                        stage: "planner".into(),
                        location: None,
                        message: format!("the planner failed internally ({message})"),
                    }),
                    None,
                ),
                OperationPlanning::planned(started.elapsed()),
            )
        })
    }

    fn plan_guarded(
        &mut self,
        registration: &super::RegisteredPlanner,
        operation: &Operation,
        target: &Value,
        inputs: JobInputs<'_>,
        stock: &mut JobStock,
        coolant: Unavailable<'_>,
        observers: Option<super::Observers<'_>>,
    ) -> (Published, OperationPlanning) {
        let mut setup = inputs.setup.clone();
        // The published job stores the same offset with an explicit source
        // on the next edit. The mount and offset value determine the path.
        if let Some(fields) = setup.as_object_mut() {
            fields.remove("work_offset_source");
        }
        if let Some(fixtures) = setup["fixtures"].as_array_mut() {
            fixtures.retain(|fixture| crate::fixtures::applies_to(fixture, &operation.id));
        }
        let planner = registration.planner.as_ref();
        let scope = inputs
            .cache_scope
            .filter(|_| self.is_enabled())
            .and_then(|scope| match registration.reuse {
                super::ProviderReuse::Untracked => None,
                super::ProviderReuse::Builtin => Some(scope),
                super::ProviderReuse::Operation(provider)
                | super::ProviderReuse::Recorded(provider) => Some(combine(scope, provider)),
                super::ProviderReuse::FullJob(provider) => digest((
                    scope,
                    provider,
                    inputs.job,
                    operation,
                    inputs.stock_bounds,
                    inputs.setup,
                    inputs.operation_setup,
                )),
            });
        let inputs = JobInputs {
            cache_scope: scope,
            ..inputs
        };
        // A plan is keyed by the inputs below, without the operation's
        // settings, and then by the settings its planner read. The settings
        // plans of this operation read before are tried in turn.
        let key = operation_key(&inputs, &setup, operation, target, stock);
        let unstocked =
            key.and_then(|_| operation_inputs_key(&inputs, &setup, operation, target, None));
        let records = registration.reuse.records_settings();
        // A plan whose stores are on may stamp settings it
        // only writes out; with the stores off, it plans with the values.
        let settings = if records {
            SettingReads::default()
        } else {
            SettingReads::everything()
        };
        let shapes = match unstocked {
            Some(index) if records => self.shapes.candidates(index),
            _ => vec![Arc::new(Shape::Everything)],
        };
        let keyed = |key: Option<Key>, shape: &Shape| Some(combine(key?, shape.key(operation)?));
        let intact = |result: &CachedResult| result.as_ref().map_or(true, CachedOperation::valid);
        let applies = |result: &CachedResult| {
            result
                .as_ref()
                .map_or(true, |cached| cached.stamped.holds(operation))
        };
        for shape in &shapes {
            if let Some(key) = keyed(key, shape)
                && let Some(result) = self
                    .paths
                    .matching(&key, intact, |beyond, result| {
                        applies(result) && beyond.holds(stock)
                    })
                    .cloned()
            {
                if self.commits.verify {
                    verify_reuse(planner, operation, target, inputs, &setup, stock, &result);
                }
                let prepared = prepare(result, operation, coolant, None);
                return (
                    publish(prepared, stock, None, inputs.cancellation),
                    OperationPlanning::REUSED,
                );
            }
        }
        if crate::timing::enabled() && key.is_some() {
            let now = [
                unstocked,
                Shape::Everything.key(operation),
                stock.content_key(),
            ];
            let why = match self.last_planned.insert(operation.id.clone(), now) {
                None => "first plan",
                Some([inputs, ..]) if inputs != now[0] => "its targets, geometry or setup changed",
                Some([_, settings, _]) if settings != now[1] => "its settings changed",
                Some([.., content]) if content != now[2] => "its incoming material changed",
                Some(_) => {
                    "the cutting history or commit record it read changed, or it was evicted"
                }
            };
            eprintln!("chipwise-cam timing: {} rerun: {why}", operation.id);
        }
        // Cuts elsewhere changed the stock. Reuse the result if the stock
        // still answers every question its planner asked.
        let local = key.and_then(|_| local_key(&inputs, unstocked));
        let mut costly = false;
        for shape in &shapes {
            if local.is_some_and(|local| self.costly_checks.contains(&local)) {
                break;
            }
            let Some(trace) = keyed(local, shape).and_then(|local| {
                self.reads.verified(&local, |(log, _), result| {
                    let label =
                        crate::timing::enabled().then(|| format!("{} reuse check", operation.id));
                    let timing = label.as_deref().map(crate::timing::stage);
                    let start = Instant::now();
                    let held = (intact(result) && applies(result))
                        .then(|| stock.query_view())
                        .flatten()
                        .and_then(|view| {
                            log.held_by_until(view.as_ref(), keyed(key, shape), inputs.cancellation)
                        });
                    if inputs.cancellation.is_cancelled() {
                        return None;
                    }
                    costly |= log.costs_more_than_its_plan(start.elapsed().as_secs_f64() * 1000.0);
                    if timing.is_some() {
                        drop(timing);
                        eprintln!(
                            "chipwise-cam timing: {} reuse check {} ({} tile footprint)",
                            operation.id,
                            match held {
                                Some(HeldBy::Material) =>
                                    "held by the stock key and history answers",
                                Some(HeldBy::Tiles) => "held by the material of the tiles read",
                                Some(HeldBy::Answers) => "held by the recorded answers",
                                None => "failed",
                            },
                            if log.has_tiles() {
                                "with a"
                            } else {
                                "without a"
                            },
                        );
                    }
                    Some(held.is_some())
                })
            }) else {
                if inputs.cancellation.is_cancelled() {
                    break;
                }
                continue;
            };
            if costly && let Some(local) = local {
                self.costly_checks.insert(local);
            }
            let result = trace.value.clone();
            if self.commits.verify {
                verify_reuse(planner, operation, target, inputs, &setup, stock, &result);
            }
            if let Some(key) = keyed(key, shape)
                && let Some(beyond) = Beyond::of(trace.reads.1, stock)
            {
                self.paths.insert_variant(
                    key,
                    beyond,
                    result.clone(),
                    trace.bytes - trace.reads.0.retained_bytes(),
                );
            }
            let prepared = prepare(result, operation, coolant, None);
            return (
                publish(prepared, stock, None, inputs.cancellation),
                OperationPlanning::REUSED,
            );
        }
        if inputs.cancellation.is_cancelled() {
            let error = NextPlanError::Input {
                operation: operation.id.clone(),
                message: crate::PLAN_CANCELED.into(),
            };
            return (
                (Err(error), None),
                OperationPlanning::planned(Default::default()),
            );
        }
        if costly && let Some(local) = local {
            self.costly_checks.insert(local);
        }
        let plan_operation = PlanOperation::new(operation, &settings);
        let inputs = JobInputs {
            setup: &setup,
            ..inputs
        };
        // A persisted path keeps no record of what its plan read, so it is
        // keyed by every setting and everything a plan can read of the stock.
        let store = self
            .path_store
            .as_deref()
            // Chamfer skip notes are kept only in the in-memory result.
            .filter(|_| inputs.production && operation.kind != OpKind::EdgeChamfer)
            .and_then(|store| {
                let key = keyed(key, &Shape::Everything)?;
                // Older hosts could persist a display-only pin with this
                // spelling. A crest plan needs the new spacing objective.
                let key = if super::next_surface::CrestPlanning::authored(plan_operation).is_some()
                {
                    combine(key, digest("surface-scallop-height")?)
                } else {
                    key
                };
                Some((
                    store,
                    digest((
                        chipwise_camcore::pipeline::CAMCORE_FINGERPRINT_VERSION,
                        key,
                        stock.cutting_key()?,
                        stock.history_key()?,
                    ))?,
                ))
            });
        // A stored entry skipped the checks a fresh plan passes in `run`: it
        // is used only if it would publish, else planned and stored again.
        // The cache keeps it unstarted; its publication is kept, not redone.
        let persisted = store.and_then(|(store, key)| {
            let planned = store.load(key)?;
            // Built-in paths and their objectives are one cache entry. A
            // missing or misbound objective is a miss, never an empty target.
            if matches!(registration.reuse, super::ProviderReuse::Builtin) {
                let intent = planned.intent()?;
                let path = planned.path.as_ref()?;
                if intent.operation != operation.id
                    || intent.setup != operation.setup
                    || intent.kind != operation.kind
                    || intent.tool != path.tool.0
                    || !intent.target.accepts(operation.kind)
                {
                    return None;
                }
            }
            let cached = CachedOperation::new(planned, &inputs, plan_operation).ok()?;
            if !restorable(&cached.planned) {
                return None;
            }
            let prepared = prepare(Ok(cached.clone()), operation, coolant, None).ok()?;
            let (path, sweep) = prepared.path.as_ref()?;
            sweep.approve(stock, path, inputs.cancellation).ok()?;
            Some((cached, prepared))
        });
        let reads = match (local, registration.reuse) {
            (None, _) => Reads::default(),
            (_, super::ProviderReuse::Builtin) => Reads::new(),
            _ => Reads::exact(),
        };
        let mut audited = None;
        let (result, restored, activity) = if let Some((cached, prepared)) = persisted {
            // A persisted path carries no record of its stock or setting reads.
            reads.unrecorded();
            settings.read_everything();
            (Ok(cached), Some(prepared), OperationPlanning::REUSED)
        } else {
            let start = Instant::now();
            if crate::timing::enabled() {
                eprintln!(
                    "chipwise-cam timing: {} operation path cache miss",
                    operation.id
                );
            }
            let label = crate::timing::enabled().then(|| format!("{} plan", operation.id));
            let timing = label.as_deref().map(crate::timing::stage);
            // A replacement provider can search several alternatives even
            // for a kind whose built-in planner submits just one operation.
            // Verification reruns and lead probes use unobserved run().
            let mut observers = observers.unwrap_or_default();
            observers.draft = observers.draft.filter(|_| {
                matches!(registration.reuse, super::ProviderReuse::Builtin)
                    && super::spec::spec(operation.kind.as_str())
                        .is_some_and(|spec| spec.direct_submission)
            });
            let covered = SettingReads::default();
            let mut result = super::run_observed(
                planner,
                if records && self.is_enabled() {
                    plan_operation.with_stamps(&covered)
                } else {
                    plan_operation
                },
                target,
                inputs,
                stock,
                &reads,
                observers,
            );
            // Refusals and paths with an unaccounted rate still describe
            // the requested values. Keep their exact setting dependencies
            // instead of rerunning the strategy to rediscover those reads.
            let stamped = settings.stamped();
            if !inputs.cancellation.is_cancelled()
                && !stamped.is_empty()
                && result
                    .as_ref()
                    .map_or(true, |planned| !stamped.clean(planned))
            {
                if crate::timing::enabled() {
                    eprintln!(
                        "chipwise-cam timing: {} retained exact settings",
                        operation.id
                    );
                }
                settings.pin(covered);
            }
            // A canceled plan can surface as any refusal. None of it is kept.
            if inputs.cancellation.is_cancelled() {
                let result = result.and_then(|_| {
                    Err(NextPlanError::Input {
                        operation: operation.id.clone(),
                        message: crate::PLAN_CANCELED.into(),
                    })
                });
                return ((result, None), OperationPlanning::planned(start.elapsed()));
            }
            if let Err(NextPlanError::Pipeline {
                source,
                linear_lead_proven,
                ..
            }) = &mut result
                && source.link_refusal == Some(chipwise_camcore::pipeline::LinkRefusal::WearLeadIn)
                // Whether it retries depends on the lead it read, so the read
                // is recorded.
                && plan_operation
                    .overrides()
                    .get(LEAD_IN_LINE.key())
                    .and_then(Value::as_f64)
                    .is_none_or(|length| length == 0.0)
            {
                // The retry and its trial commit read stock and settings outside
                // the record.
                reads.unrecorded();
                settings.read_everything();
                let mut candidate = operation.clone();
                for (key, value) in [
                    (LEAD_IN_RADIUS.key(), json!(0.0)),
                    (LEAD_IN_LINE.key(), json!(2.0)),
                    (LEAD_IN_PERPENDICULAR.key(), json!(true)),
                ] {
                    candidate.overrides.insert(key.into(), value);
                }
                let unrecorded = SettingReads::everything();
                let candidate = PlanOperation::new(&candidate, &unrecorded);
                *linear_lead_proven = run(planner, candidate, target, inputs, stock, &Reads::new())
                    .is_ok_and(|planned| {
                        planned.path.as_ref().is_some_and(|path| {
                            prepare_sweep(&inputs, candidate, path).is_ok_and(|sweep| {
                                sweep.approve(stock, path, inputs.cancellation).is_ok()
                                    && stock.commit(path, &sweep).is_ok()
                            })
                        })
                    });
            }
            if inputs.cancellation.is_cancelled()
                && let Err(error) = result
            {
                return (
                    (Err(error), None),
                    OperationPlanning::planned(start.elapsed()),
                );
            }
            // Only this plan's own commit, on the stock it was planned on,
            // reads the stock its audit cut. No cache keeps it.
            audited = result
                .as_mut()
                .ok()
                .and_then(|planned| planned.audited.take());
            let stamped = settings.stamped();
            let result = result.and_then(|planned| {
                CachedOperation::new(planned, &inputs, plan_operation)
                    .map(|cached| CachedOperation { stamped, ..cached })
            });
            drop(timing);
            let activity = OperationPlanning::planned(start.elapsed());
            (result, None, activity)
        };
        let shape = settings.shape();
        if let Some(key) = keyed(key, &shape) {
            let payload_bytes = match &result {
                Ok(cached) => serde_json::to_vec(&cached.planned).ok().map(|bytes| {
                    bytes.len() * 2
                        + cached.sweep.as_ref().map_or(0, |_| size_of::<Sweep>())
                        + cached
                            .planned
                            .chamfer_notes
                            .iter()
                            .map(|note| size_of_val(note) + note.edge.capacity())
                            .sum::<usize>()
                }),
                Err(error) => Some(error.to_string().len()),
            };
            let observed = reads.observed();
            if let Some(payload_bytes) = payload_bytes {
                let bytes = size_of::<(Key, Beyond, CachedResult, usize)>() + payload_bytes;
                if let Some(beyond) = Beyond::of(observed, stock) {
                    self.paths
                        .insert_variant(key, beyond, result.clone(), bytes);
                }
                if let (Some(local), Some(log)) = (keyed(local, &shape), reads.finish()) {
                    if crate::timing::enabled() {
                        eprintln!(
                            "chipwise-cam timing: {} stock read evidence {} bytes",
                            operation.id,
                            log.retained_bytes()
                        );
                    }
                    let log = log.planned_in(activity.time_ms, key);
                    let charge = bytes.saturating_add(log.retained_bytes());
                    self.reads
                        .insert(local, (log, observed), result.clone(), charge);
                }
            }
            if let Some(index) = unstocked.filter(|_| records) {
                self.shapes.remember(index, Arc::new(shape));
            }
        }
        // Preparing reads no stock, so it runs once here and stages last.
        // The caches keep their result unstarted, refused or not: a later
        // edit of a stamped value may make it publish.
        let prepared = restored.map_or_else(|| prepare(result, operation, coolant, store), Ok);
        // Staged only now, after every read of the incoming stock above.
        (
            publish(prepared, stock, audited, inputs.cancellation),
            activity,
        )
    }
}

/// A plan as it publishes: stamped values written in and its path
/// finalized. The path stays a `ValidatedToolpath` through publishing.
struct Prepared {
    /// The plan with its path taken out.
    planned: PlannedOperation,
    /// `None` for a plan without a path.
    path: Option<(ValidatedToolpath, Arc<Sweep>)>,
    path_digest: Option<Key>,
}

/// Whether a stored copy of a draft is used when loaded, provided it
/// prepares: it has a path to publish and leaves a finite allowance.
/// Stamps and finalizing change neither.
fn restorable(draft: &PlannedOperation) -> bool {
    draft.path.is_some() && draft.allowance.is_finite()
}

/// Write a result's stamped values in and finalize it by the chain with
/// the start the operation's current settings ask for: coolant, and what
/// of it the machine and the post can give, is read here, after reuse, so
/// a coolant edit or another post replans nothing. The result is consumed;
/// the cache keeps its own copy, unstamped and unstarted.
///
/// A result that does not validate, cuts without a spindle speed or names
/// a span its path lacks, is refused as validation of the operation, as
/// camcore refuses its own paths, and stages no stock. A cached entry is no
/// exception; a stored one that would be refused is a miss instead.
///
/// A fresh plan passes the `store` its draft is written to, stamped values
/// in, once it prepares. Reuse passes `None`.
fn prepare(
    result: CachedResult,
    operation: &Operation,
    coolant: Unavailable<'_>,
    store: Option<(&dyn OperationPathStore, Key)>,
) -> Result<Prepared, NextPlanError> {
    let CachedOperation {
        mut planned,
        sweep,
        path_digest,
        stamped,
        ..
    } = result?;
    stamped.apply(operation, &mut planned);
    // The in-memory refusal carries the witness used to retry with a longer stickout.
    let draft = store
        .filter(|_| restorable(&planned) && planned.collision_refusal.is_none())
        .map(|(store, key)| (store, key, planned.clone()));
    let path = finalize(&mut planned, sweep, operation, coolant)?;
    if let Some((store, key, draft)) = draft {
        store.store(key, &draft);
    }
    Ok(Prepared {
        planned,
        path,
        path_digest,
    })
}

/// A published plan, with its path taken out, beside that path as it was
/// validated. A plan without a path, or one refused, publishes none.
pub(crate) type Published = (
    Result<PlannedOperation, NextPlanError>,
    Option<ValidatedToolpath>,
);

/// Hand a prepared plan on, staging its path as the incoming stock of the
/// next operation with the stock its audit cut, if any. Called once the
/// plan has read all it will of the stock.
fn publish(
    prepared: Result<Prepared, NextPlanError>,
    stock: &mut JobStock,
    audited: Option<StockHandoff>,
    cancellation: &crate::CancellationToken,
) -> Published {
    let Prepared {
        mut planned,
        path,
        path_digest,
    } = match prepared {
        Ok(prepared) => prepared,
        Err(error) => return (Err(error), None),
    };
    // A plan without a path is skipped: it has no motion to start.
    let Some((path, sweep)) = path else {
        return (Ok(planned), None);
    };
    // Only a path without known contacts can supply stock for a later operation.
    if planned.collisions.is_empty() && !planned.collisions_kept {
        if let Err(error) = sweep.approve(stock, &path, cancellation) {
            use chipwise_camcore::pipeline::{LinkRefusal, PathCollision, StockMotionFailure};
            // A proven collision remains inspectable, with the exact source
            // span that was checked. It must hold the post even when this
            // path is last and the caller never requests the final stock.
            if let NextPlanError::Pipeline { source, .. } = &error
                && let Some(LinkRefusal::StockMotion {
                    leg: Some(_),
                    failure: StockMotionFailure::Contact { component, .. },
                }) = source.link_refusal
            {
                let mut contact = source.finding();
                contact.code = PathCollision::stock_contact(component).code;
                planned.publication_contact = Some(Box::new(contact));
                planned.collision_refusal = Some(source.clone());
                planned.collisions_kept = true;
                return (Ok(planned), Some(path));
            }
            return (Err(error), None);
        }
        stock.stage(path.clone(), sweep, path_digest, audited);
    }
    (Ok(planned), Some(path))
}

/// Take the plan's path and finalize it with the start the operation asks
/// for, each coolant the machine or the post cannot give posted off,
/// renumbering its collisions to the published spans, or give the refusal
/// publishing it would. `None` for a plan without a path.
fn finalize(
    planned: &mut PlannedOperation,
    sweep: Option<Arc<Sweep>>,
    operation: &Operation,
    coolant: Unavailable<'_>,
) -> Result<Option<(ValidatedToolpath, Arc<Sweep>)>, NextPlanError> {
    let op = OpId(operation.id.clone());
    let refusal = |location, message: String| {
        PlanError::new(&op, Stage::Validation, location, Validation, message)
    };
    // A draft may be restored from disk or supplied by a custom planner.
    // A bare hold flag cannot bypass stock approval or silently suppress
    // a commit. A retained path must also carry the actual blocking issue.
    if planned.collisions_kept
        && planned.collisions.is_empty()
        && !planned
            .avoidance
            .iter()
            .any(|entry| entry.action == chipwise_camcore::pipeline::AvoidanceAction::Trimmed)
    {
        return Err(refusal(
            None,
            "A held path names no collision or trimmed stretch.".into(),
        )
        .into());
    }
    let mut start = super::spindle::start(operation, planned);
    if super::spindle::unstarted(planned) {
        return Err(refusal(None, super::spindle::NO_SPEED.into()).into());
    }
    let Some(mut path) = planned.path.take() else {
        return Ok(None);
    };
    let posted_off = super::spindle::post_available(&mut start, &mut path, coolant);
    let Some(sweep) = sweep else {
        let message = "The toolpath has no sweep to validate it against.";
        return Err(refusal(None, message.into()).into());
    };
    let spans = path.spans.len();
    // The first problem gives both the place and the message; its span
    // numbers count the start, as in the published path.
    let path = chipwise_chain::finalize_operation(path, start, &sweep.validate_options()).map_err(
        |errors| {
            let first = errors.first();
            refusal(
                first.and_then(|error| error.location),
                first.map_or_else(
                    || "Canonical toolpath validation failed.".into(),
                    ToString::to_string,
                ),
            )
        },
    )?;
    // Contacts name spans of the planned path; they move past the start.
    for collision in &mut planned.collisions {
        let span = collision.span;
        collision.span = path.published_span(span).ok_or_else(|| {
            refusal(
                Some(collision.at),
                format!(
                    "A collision names span {} of a toolpath with {spans} spans.",
                    span.saturating_add(1)
                ),
            )
        })?;
    }
    planned.coolant_off = posted_off.reason(&path);
    Ok(Some((path, sweep)))
}

impl CachedOperation {
    fn new(
        planned: PlannedOperation,
        inputs: &JobInputs<'_>,
        operation: PlanOperation<'_>,
    ) -> Result<Self, NextPlanError> {
        // Every path has a sweep: publishing validates it to the sweep's
        // limits, an empty one included.
        let sweep = planned
            .path
            .as_ref()
            .map(|path| prepare_sweep(inputs, operation, path).map(Arc::new))
            .transpose()?;
        let fingerprint = digest(&planned);
        let path_digest = planned
            .path
            .as_ref()
            .and_then(|path| digest(stock::untimed(path)));
        Ok(Self {
            planned,
            fingerprint,
            sweep,
            path_digest,
            stamped: Stamped::default(),
        })
    }

    fn valid(&self) -> bool {
        self.fingerprint.is_some() && digest(&self.planned) == self.fingerprint
    }
}

fn verify_reuse(
    planner: &dyn NextPlanner,
    operation: &Operation,
    target: &Value,
    inputs: JobInputs<'_>,
    setup: &Value,
    stock: &JobStock,
    reused: &CachedResult,
) {
    let inputs = JobInputs { setup, ..inputs };
    let settings = SettingReads::default();
    let fresh = run(
        planner,
        PlanOperation::new(operation, &settings),
        target,
        inputs,
        stock,
        &Reads::new(),
    );
    // The fresh plan is made with the values, so this also checks that
    // writing the stamped values gives the same plan.
    let reused = reused.as_ref().map(|cached| {
        let mut planned = cached.planned.clone();
        cached.stamped.apply(operation, &mut planned);
        digest(&planned)
    });
    let fresh = fresh.as_ref().map(digest);
    match (reused, fresh) {
        (Ok(reused), Ok(fresh)) => assert!(
            reused == fresh,
            "{}: a reused plan differs from a fresh one",
            operation.id
        ),
        (Err(reused), Err(fresh)) => assert_eq!(
            reused.to_string(),
            fresh.to_string(),
            "{}: a reused refusal differs from a fresh one",
            operation.id
        ),
        (reused, fresh) => panic!(
            "{}: reused {} but a fresh plan {}",
            operation.id,
            if reused.is_ok() {
                "a plan"
            } else {
                "a refusal"
            },
            if fresh.is_ok() { "plans" } else { "refuses" },
        ),
    }
}

#[cfg(test)]
mod tests;

// TODO(WP-14d): Use the stable camcore OpInput fingerprint when it is available.
/// The operation's key without its incoming stock.
fn local_key(inputs: &JobInputs<'_>, unstocked: Option<Key>) -> Option<Key> {
    // Custom planners can inspect the full replay history.
    unstocked.filter(|_| inputs.production)
}

fn operation_key(
    inputs: &JobInputs<'_>,
    setup: &Value,
    operation: &Operation,
    target: &Value,
    stock: &JobStock,
) -> Option<Key> {
    inputs.cache_scope?;
    // The stock's history and cutting evidence are checked on the entry,
    // and only when its plan read them.
    let stock_key = stock.content_key()?;
    operation_inputs_key(inputs, setup, operation, target, Some(stock_key))
}

fn operation_inputs_key(
    inputs: &JobInputs<'_>,
    setup: &Value,
    operation: &Operation,
    target: &Value,
    stock_key: Option<Key>,
) -> Option<Key> {
    // Native planners use the resolved mounting below. Workbench drafts can
    // persist equivalent defaults explicitly after a first plan (e.g. X/Y
    // minimum), so hashing the authored form makes that prefix miss on edit.
    let authored_setup = if inputs.production {
        None
    } else {
        Some(
            inputs
                .job
                .setups
                .iter()
                .find(|setup| setup.id == operation.setup)?,
        )
    };
    // As for the setup: the published job names the offset's source on the
    // next edit, and only the mount and offset decide the path.
    let operation_setup = inputs.operation_setup.map(|operation_setup| {
        let mut operation_setup = operation_setup.clone();
        if let Some(fields) = operation_setup.as_object_mut() {
            fields.remove("work_offset_source");
        }
        operation_setup
    });
    digest((
        (
            inputs.cache_scope?,
            match inputs.contact_backend {
                chipwise_contact::ContactBackend::Scalar => "scalar",
                chipwise_contact::ContactBackend::Simd => "simd",
            },
        ),
        stock_key,
        &operation.id,
        // Hole cycle selection affects dispatch independently of setting reads.
        (
            &operation.kind,
            match operation.kind {
                crate::spec::OpKind::Holes | crate::spec::OpKind::Drilling => {
                    operation.method.as_deref()
                }
                _ => None,
            },
        ),
        authored_setup,
        setup,
        (
            operation_setup,
            inputs.index.map(|index| index.joints),
            &operation.orientation,
        ),
        target,
        // The settings are keyed by what the planner read of them.
        &operation.regions,
        &operation.targets,
        &operation.geometry,
        &operation.geometry_frame,
        &operation.group_overrides,
    ))
}
