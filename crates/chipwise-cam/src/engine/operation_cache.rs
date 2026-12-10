//! Cache canonical operation results separately from stock replays. Path
//! entries use the resolved input key, including incoming stock. Replays use
//! the successor stock key, so edits that generate identical paths and tool
//! assemblies reuse the same sweep.

use crate::spec::OpKind;
use std::{
    collections::{HashMap, VecDeque, hash_map::Entry},
    sync::Arc,
    time::Instant,
};

use chipwise_stockview::StockSnapshot;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    JobInputs, NextPlanError, NextPlanner, OperationPathStore, PlannedOperation, prepare_sweep,
    run,
    spec::{
        params::{LEAD_IN_LINE, LEAD_IN_PERPENDICULAR, LEAD_IN_RADIUS},
        targets,
    },
    stock::{Committed, JobStock, PathDigests, StockKey, Sweep, SweepFailure},
    stock_reads::{ReadLog, Reads},
};
use crate::{Job, Operation, OperationPlanning, Part};

mod stock_cache_limit;

pub(crate) type Key = [u8; 32];

// Keep paths from the original plan and intervening revisions of the same part.
const MAX_PATH_ENTRIES: usize = 48;
const MAX_COMMIT_ENTRIES: usize = 96;
// Keep both complete setups of the default manifold's paths resident.
// Accounting charges paths at twice their encoded size.
const MAX_PATH_BYTES: usize = 192 * 1024 * 1024;

pub(super) fn digest(value: impl Serialize) -> Option<Key> {
    Some(Sha256::digest(serde_json::to_vec(&value).ok()?).into())
}

pub(super) fn combine(previous: Key, next: Key) -> Key {
    let mut hash = Sha256::new();
    hash.update(previous);
    hash.update(next);
    hash.finalize().into()
}

pub(crate) fn scope(
    part: &Part,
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
    // A post writes the planned toolpaths. It reaches the plan only through
    // the coolant it can command, which is keyed as the coolant the cut
    // calculations are given.
    for field in [
        "operations",
        "setups",
        "fixtures",
        "postprocessor",
        "post_options",
    ] {
        settings.remove(field);
    }
    if let Some(prefs) = settings.get_mut("prefs").and_then(Value::as_object_mut) {
        prefs.remove("keepOperationOrder");
    }
    // A swarf job can use a different machine model for the entire setup.
    digest((
        &part.sha256,
        settings,
        inputs,
        machine,
        crate::catalogs::external_machine_fingerprint().ok()?,
        registry_revision,
        super::uses_swarf(job),
        // A plan made on one stock model is never reused on another.
        stock_builder,
        coolant,
    ))
}

struct Lru<K, V> {
    entries: VecDeque<(K, V, usize)>,
    bytes: usize,
    max_entries: usize,
    max_bytes: usize,
}

impl<K: PartialEq, V> Lru<K, V> {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            bytes: 0,
            max_entries,
            max_bytes,
        }
    }

    fn take(&mut self, key: K) -> Option<(V, usize)> {
        let index = self
            .entries
            .iter()
            .position(|(candidate, _, _)| *candidate == key)?;
        let (_, entry, bytes) = self.entries.remove(index)?;
        self.bytes -= bytes;
        Some((entry, bytes))
    }

    fn insert(&mut self, key: K, entry: V, bytes: usize) {
        if bytes > self.max_bytes {
            return;
        }
        while self.entries.len() >= self.max_entries || self.bytes + bytes > self.max_bytes {
            let (_, _, oldest) = self.entries.pop_front().expect("cache budget exceeded");
            self.bytes -= oldest;
        }
        self.bytes += bytes;
        self.entries.push_back((key, entry, bytes));
    }
}

type CachedResult = Result<CachedOperation, NextPlanError>;

pub(crate) struct OperationCache {
    paths: Lru<Key, CachedResult>,
    /// Results keyed without incoming stock, with the stock questions their
    /// planner asked. A result is reused when the incoming stock answers
    /// them all as before.
    reads: Lru<Key, (ReadLog, CachedResult)>,
    path_store: Option<Arc<dyn OperationPathStore>>,
    pub(crate) commits: CommitCache,
}

impl Default for OperationCache {
    fn default() -> Self {
        Self {
            paths: Lru::new(MAX_PATH_ENTRIES, MAX_PATH_BYTES),
            reads: Lru::new(MAX_PATH_ENTRIES, MAX_PATH_BYTES),
            path_store: None,
            commits: CommitCache::default(),
        }
    }
}

type CommitEntry = (StockKey, Result<Committed, SweepFailure>);

pub(crate) struct CommitCache {
    entries: VecDeque<CommitEntry>,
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
    /// Hold at most `bytes` of snapshots from now on.
    pub(crate) fn set_max_bytes(&mut self, bytes: u64) {
        self.max_bytes = bytes;
    }
}

impl Default for CommitCache {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            allocations: HashMap::new(),
            bytes: 0,
            max_bytes: stock_cache_limit::max_bytes(),
            #[cfg(test)]
            hits: 0,
            #[cfg(test)]
            misses: Vec::new(),
        }
    }
}

impl CommitCache {
    pub(super) fn get_or_commit(
        &mut self,
        key: StockKey,
        operation: &str,
        commit: impl FnOnce() -> Result<Committed, SweepFailure>,
    ) -> Result<Committed, SweepFailure> {
        if let Some(index) = self
            .entries
            .iter()
            .position(|(candidate, _)| candidate.same_material(&key))
        {
            #[cfg(test)]
            {
                self.hits += 1;
            }
            let entry = self.entries.remove(index).expect("located cache entry");
            let result = entry.1.clone();
            self.entries.push_back(entry);
            // The stock goes on under this job's paths.
            return result.map(|mut committed| {
                committed.key = Some(key);
                committed
            });
        }
        #[cfg(test)]
        self.misses.push(operation.to_owned());
        let result = commit();
        let cached = result.clone();
        self.retain(&cached);
        self.entries.push_back((key, cached));
        let before_eviction = self.bytes;
        while self.entries.len() > MAX_COMMIT_ENTRIES || self.bytes as u64 > self.max_bytes {
            let (_, oldest) = self.entries.pop_front().expect("cache budget exceeded");
            self.release(&oldest);
        }
        if crate::timing::enabled() {
            eprintln!(
                "chipwise-cam timing: {operation} commit cache miss ({} entries, {} bytes, {before_eviction} before eviction)",
                self.entries.len(),
                self.bytes,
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
        self.entries.len()
    }

    #[cfg(test)]
    pub(crate) fn report_storage(&self, sample: &str) {
        let old_charge = self
            .entries
            .iter()
            .map(|(_, result)| {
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
            self.entries.len(),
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
    /// The path's digests, made once, for the stock it leaves.
    digests: Option<PathDigests>,
}

impl OperationCache {
    pub(crate) fn set_path_store(&mut self, store: Arc<dyn OperationPathStore>) {
        self.path_store = Some(store);
    }

    pub(crate) fn plan(
        &mut self,
        planner: &dyn NextPlanner,
        operation: &Operation,
        target: &Value,
        inputs: JobInputs<'_>,
        stock: &mut JobStock,
    ) -> (Result<PlannedOperation, NextPlanError>, OperationPlanning) {
        let mut setup = inputs.setup.clone();
        // The published job stores the same offset with an explicit source
        // on the next edit. The mount and offset value determine the path.
        if let Some(fields) = setup.as_object_mut() {
            fields.remove("work_offset_source");
        }
        if let Some(fixtures) = setup["fixtures"].as_array_mut() {
            fixtures.retain(|fixture| crate::fixtures::applies_to(fixture, &operation.id));
        }
        let key = operation_key(&inputs, &setup, operation, target, stock);
        if let Some(key) = key
            && let Some((result, bytes)) = self.paths.take(key)
            && result.as_ref().map_or(true, |cached| cached.valid())
        {
            self.paths.insert(key, result.clone(), bytes);
            return (publish(result, stock), OperationPlanning::REUSED);
        }
        // Cuts elsewhere changed the stock. Reuse the result if the stock
        // still answers every question its planner asked.
        let local = local_key(&inputs, &setup, operation, target);
        if let Some(local) = local
            && let Some(((log, result), bytes)) = self.reads.take(local)
        {
            let label = crate::timing::enabled().then(|| format!("{} reuse check", operation.id));
            let timing = label.as_deref().map(crate::timing::stage);
            let holds = result.as_ref().map_or(true, |cached| cached.valid())
                && stock
                    .query_view()
                    .is_some_and(|view| log.holds(view.as_ref()));
            drop(timing);
            if holds {
                verify_reuse(planner, operation, target, inputs, &setup, stock, &result);
                self.reads.insert(local, (log, result.clone()), bytes);
                if let Some(key) = key {
                    self.paths.insert(key, result.clone(), bytes);
                }
                return (publish(result, stock), OperationPlanning::REUSED);
            }
        }
        let inputs = JobInputs {
            setup: &setup,
            ..inputs
        };
        let store = self
            .path_store
            .as_deref()
            // Chamfer skip notes are kept only in the in-memory result.
            .filter(|_| inputs.production && operation.kind != OpKind::EdgeChamfer)
            .zip(key);
        let persisted = store.and_then(|(store, key)| {
            let planned = store.load(key)?;
            let cached = CachedOperation::new(planned, &inputs, operation).ok()?;
            let path = cached.planned.path.as_ref()?;
            (cached.planned.allowance.is_finite() && cached.sweep.as_ref()?.validates(path))
                .then_some(cached)
        });
        let reads = Reads::new();
        let (result, activity) = if let Some(cached) = persisted {
            // A persisted path carries no record of its stock reads.
            reads.opaque();
            (Ok(cached), OperationPlanning::REUSED)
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
            let mut result = run(planner, operation, target, inputs, stock, &reads);
            // A canceled plan can surface as any refusal. None of it is kept.
            if inputs.cancellation.is_cancelled() {
                let result = result.and_then(|_| {
                    Err(NextPlanError::Input {
                        operation: operation.id.clone(),
                        message: crate::PLAN_CANCELED.into(),
                    })
                });
                return (result, OperationPlanning::planned(start.elapsed()));
            }
            if let Err(NextPlanError::Pipeline {
                source,
                linear_lead_proven,
                ..
            }) = &mut result
                && source
                    .message
                    .starts_with("Wear compensation needs a checked linear lead-in")
                && operation
                    .overrides
                    .get(LEAD_IN_LINE.key())
                    .and_then(Value::as_f64)
                    .is_none_or(|length| length == 0.0)
            {
                // The retry and its trial commit read stock outside the record.
                reads.opaque();
                let mut candidate = operation.clone();
                for (key, value) in [
                    (LEAD_IN_RADIUS.key(), json!(0.0)),
                    (LEAD_IN_LINE.key(), json!(2.0)),
                    (LEAD_IN_PERPENDICULAR.key(), json!(true)),
                ] {
                    candidate.overrides.insert(key.into(), value);
                }
                *linear_lead_proven =
                    run(planner, &candidate, target, inputs, stock, &Reads::new()).is_ok_and(
                        |planned| {
                            planned.path.as_ref().is_some_and(|path| {
                                prepare_sweep(&inputs, &candidate, path)
                                    .is_ok_and(|sweep| stock.commit(path, &sweep).is_ok())
                            })
                        },
                    );
            }
            if inputs.cancellation.is_cancelled()
                && let Err(error) = result
            {
                return (Err(error), OperationPlanning::planned(start.elapsed()));
            }
            let result =
                result.and_then(|planned| CachedOperation::new(planned, &inputs, operation));
            drop(timing);
            let activity = OperationPlanning::planned(start.elapsed());
            if let (Some((store, key)), Ok(cached)) = (store, &result)
                && cached.sweep.is_some()
                // The in-memory refusal carries the witness used to retry with a longer stickout.
                && cached.planned.collision_refusal.is_none()
            {
                store.store(key, &cached.planned);
            }
            (result, activity)
        };
        if let Some(key) = key {
            let payload_bytes = match &result {
                Ok(cached) => serde_json::to_vec(&cached.planned).ok().map(|bytes| {
                    bytes.len() * 2
                        + cached
                            .planned
                            .chamfer_notes
                            .iter()
                            .map(|note| size_of_val(note) + note.edge.capacity())
                            .sum::<usize>()
                }),
                Err(error) => Some(error.to_string().len()),
            };
            if let Some(payload_bytes) = payload_bytes {
                let bytes = size_of::<(Key, CachedResult, usize)>() + payload_bytes;
                self.paths.insert(key, result.clone(), bytes);
                if let (Some(local), Some(log)) = (local, reads.finish()) {
                    self.reads.insert(local, (log, result.clone()), bytes);
                }
            }
        }
        (publish(result, stock), activity)
    }
}

fn publish(
    result: Result<CachedOperation, NextPlanError>,
    stock: &mut JobStock,
) -> Result<PlannedOperation, NextPlanError> {
    let CachedOperation {
        planned,
        sweep,
        digests,
        ..
    } = result?;
    // Only a path without known contacts can supply stock for a later operation.
    if planned.collisions.is_empty()
        && !planned.collisions_kept
        && let (Some(path), Some(sweep)) = (&planned.path, sweep)
    {
        stock.stage(path.clone(), sweep, digests);
    }
    Ok(planned)
}

impl CachedOperation {
    fn new(
        planned: PlannedOperation,
        inputs: &JobInputs<'_>,
        operation: &Operation,
    ) -> Result<Self, NextPlanError> {
        let sweep = planned
            .path
            .as_ref()
            .filter(|path| !path.spans.is_empty())
            .map(|path| prepare_sweep(inputs, operation, path).map(Arc::new))
            .transpose()?;
        let fingerprint = digest(&planned);
        let digests = planned.path.as_ref().and_then(PathDigests::of);
        Ok(Self {
            planned,
            fingerprint,
            sweep,
            digests,
        })
    }

    fn valid(&self) -> bool {
        self.fingerprint.is_some() && digest(&self.planned) == self.fingerprint
    }
}

/// Replan every result reused for a changed stock and require the same
/// bytes, so a stock read missing from the record fails a test.
pub(super) static VERIFY_READ_REUSE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn verify_reuse(
    planner: &dyn NextPlanner,
    operation: &Operation,
    target: &Value,
    inputs: JobInputs<'_>,
    setup: &Value,
    stock: &JobStock,
    reused: &CachedResult,
) {
    if !VERIFY_READ_REUSE.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let inputs = JobInputs { setup, ..inputs };
    let fresh = run(planner, operation, target, inputs, stock, &Reads::new());
    let reused = reused.as_ref().map(|cached| digest(&cached.planned));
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
fn local_key(
    inputs: &JobInputs<'_>,
    setup: &Value,
    operation: &Operation,
    target: &Value,
) -> Option<Key> {
    // Custom planners can inspect the full replay history.
    inputs
        .production
        .then(|| operation_inputs_key(inputs, setup, operation, target, None))
        .flatten()
}

fn operation_key(
    inputs: &JobInputs<'_>,
    setup: &Value,
    operation: &Operation,
    target: &Value,
    stock: &JobStock,
) -> Option<Key> {
    let finish_stock = targets::checks_finish_stock(operation.kind);
    let stock_key = if !inputs.production {
        // Custom planners can inspect the full replay history.
        digest(stock.key()?)?
    } else if finish_stock {
        stock.finishing_key()?
    } else {
        stock.material_key()?
    };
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
        inputs.cache_scope?,
        stock_key,
        &operation.id,
        &operation.kind,
        authored_setup,
        setup,
        (
            operation_setup,
            inputs.index.map(|index| index.joints),
            &operation.orientation,
        ),
        target,
        &operation.overrides,
        &operation.calculated,
        &operation.params,
        &operation.readouts,
        &operation.regions,
        &operation.targets,
        &operation.geometry,
        &operation.geometry_frame,
    ))
}
