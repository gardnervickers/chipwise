//! Cache canonical operation results separately from stock replays. Path
//! entries use the resolved input key, including incoming stock. Replays use
//! the successor stock key, so edits that generate identical paths and tool
//! assemblies reuse the same sweep.

use std::{collections::VecDeque, sync::Arc, time::Instant};

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{
    JobInputs, NextPlanError, NextPlanner, OperationPathStore, PlannedOperation, prepare_sweep,
    run,
    stock::{Committed, JobStock, StockKey, Sweep},
};
use crate::{Job, Operation, OperationPlanning, Part};

pub(crate) type Key = [u8; 32];

// Keep paths from the original plan and intervening revisions of the same part.
const MAX_PATH_ENTRIES: usize = 48;
const MAX_COMMIT_ENTRIES: usize = 24;
// Keep the roughing path and its neighboring paths resident through local edits.
const MAX_PATH_BYTES: usize = 96 * 1024 * 1024;
const MAX_COMMIT_BYTES: usize = 352 * 1024 * 1024;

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
) -> Option<Key> {
    // Local inputs are keyed separately so editing one operation does not
    // invalidate the prefix or an unchanged suffix.
    let mut settings = serde_json::to_value(job).ok()?;
    let settings = settings.as_object_mut()?;
    for field in ["operations", "setups", "fixtures"] {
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

pub(crate) struct OperationCache {
    paths: Lru<Key, Result<CachedOperation, NextPlanError>>,
    path_store: Option<Arc<dyn OperationPathStore>>,
    pub(crate) commits: CommitCache,
}

impl Default for OperationCache {
    fn default() -> Self {
        Self {
            paths: Lru::new(MAX_PATH_ENTRIES, MAX_PATH_BYTES),
            path_store: None,
            commits: CommitCache(Lru::new(MAX_COMMIT_ENTRIES, MAX_COMMIT_BYTES)),
        }
    }
}

pub(crate) struct CommitCache(Lru<StockKey, Result<Committed, String>>);

impl CommitCache {
    pub(super) fn get_or_commit(
        &mut self,
        key: StockKey,
        commit: impl FnOnce() -> Result<Committed, String>,
    ) -> Result<Committed, String> {
        if let Some((result, bytes)) = self.0.take(key) {
            self.0.insert(key, result.clone(), bytes);
            return result;
        }
        let result = commit();
        let bytes = size_of::<(StockKey, Result<Committed, String>, usize)>()
            + result
                .as_ref()
                .map_or_else(String::len, |stock| stock.dexels.estimated_bytes());
        self.0.insert(key, result.clone(), bytes);
        result
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.0.entries.len()
    }
}

#[derive(Clone)]
struct CachedOperation {
    planned: PlannedOperation,
    fingerprint: Option<Key>,
    sweep: Option<Arc<Sweep>>,
}

impl OperationCache {
    pub(crate) fn with_path_store(store: Arc<dyn OperationPathStore>) -> Self {
        Self {
            path_store: Some(store),
            ..Self::default()
        }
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
        let inputs = JobInputs {
            setup: &setup,
            ..inputs
        };
        let store = self
            .path_store
            .as_deref()
            // Chamfer skip notes are kept only in the in-memory result.
            .filter(|_| inputs.production && operation.kind != "edge_chamfer")
            .zip(key);
        let persisted = store.and_then(|(store, key)| {
            let planned = store.load(key)?;
            let cached = CachedOperation::new(planned, &inputs, operation).ok()?;
            let path = cached.planned.path.as_ref()?;
            (cached.planned.allowance.is_finite() && cached.sweep.as_ref()?.validates(path))
                .then_some(cached)
        });
        let (result, activity) = if let Some(cached) = persisted {
            (Ok(cached), OperationPlanning::REUSED)
        } else {
            let start = Instant::now();
            let label = crate::timing::enabled().then(|| format!("{} plan", operation.id));
            let timing = label.as_deref().map(crate::timing::stage);
            let mut result = run(planner, operation, target, inputs, stock);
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
                    .get("lead_in_type")
                    .is_some_and(|kind| kind == "arc")
            {
                let mut candidate = operation.clone();
                candidate
                    .overrides
                    .insert("lead_in_type".into(), "line".into());
                candidate.overrides.insert("lead_in_mm".into(), 2.0.into());
                *linear_lead_proven =
                    run(planner, &candidate, target, inputs, stock).is_ok_and(|planned| {
                        planned.path.as_ref().is_some_and(|path| {
                            prepare_sweep(&inputs, &candidate, path)
                                .is_ok_and(|sweep| stock.commit(path, &sweep).is_ok())
                        })
                    });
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
                self.paths.insert(
                    key,
                    result.clone(),
                    size_of::<(Key, Result<CachedOperation, NextPlanError>, usize)>()
                        + payload_bytes,
                );
            }
        }
        (publish(result, stock), activity)
    }
}

fn publish(
    result: Result<CachedOperation, NextPlanError>,
    stock: &mut JobStock,
) -> Result<PlannedOperation, NextPlanError> {
    let CachedOperation { planned, sweep, .. } = result?;
    if let (Some(path), Some(sweep)) = (&planned.path, sweep) {
        stock.stage(path.clone(), sweep);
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
        Ok(Self {
            planned,
            fingerprint,
            sweep,
        })
    }

    fn valid(&self) -> bool {
        self.fingerprint.is_some() && digest(&self.planned) == self.fingerprint
    }
}

#[cfg(test)]
mod tests;

// TODO(WP-14d): Use the stable camcore OpInput fingerprint when it is available.
fn operation_key(
    inputs: &JobInputs<'_>,
    setup: &Value,
    operation: &Operation,
    target: &Value,
    stock: &JobStock,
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
    let finish_stock = matches!(operation.kind.as_str(), "flat_finish" | "wall_finish");
    let stock_key = if !inputs.production {
        // Custom planners can inspect the full replay history.
        digest(stock.key()?)?
    } else if finish_stock {
        stock.finishing_key()?
    } else {
        stock.material_key()?
    };
    digest((
        inputs.cache_scope?,
        stock_key,
        &operation.id,
        &operation.kind,
        authored_setup,
        setup,
        (
            inputs.operation_setup,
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
