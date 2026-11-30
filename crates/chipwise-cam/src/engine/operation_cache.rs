//! In-memory LRU of operation results. A hit publishes the same canonical
//! bytes and immutable successor as a fresh plan and sweep. Registry revisions
//! isolate different strategy implementations. Ordering is determined by the
//! job, independently of the cache or the number of worker threads.

use std::collections::VecDeque;

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{
    JobInputs, NextPlanError, NextPlanner, PlannedOperation, run,
    stock::{Committed, JobStock},
};
use crate::{Job, Operation, Part};

pub(crate) type Key = [u8; 32];

const MAX_ENTRIES: usize = 24;
const MAX_BYTES: usize = 384 * 1024 * 1024;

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
    digest((&part.sha256, settings, inputs, machine, registry_revision))
}

#[derive(Default)]
pub(crate) struct OperationCache {
    entries: VecDeque<(Key, Entry)>,
    bytes: usize,
}

struct Entry {
    result: Result<CachedOperation, NextPlanError>,
    bytes: usize,
}

struct CachedOperation {
    planned: PlannedOperation,
    fingerprint: Key,
    stock: Committed,
}

impl OperationCache {
    pub(crate) fn plan(
        &mut self,
        planner: &dyn NextPlanner,
        operation: &Operation,
        target: &Value,
        inputs: JobInputs<'_>,
        stock: &mut JobStock,
    ) -> Result<PlannedOperation, NextPlanError> {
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
            && let Some(result) = self.hit(key, stock)
        {
            return result;
        }
        let result = run(
            planner,
            operation,
            target,
            JobInputs {
                setup: &setup,
                ..inputs
            },
            stock,
        );
        if let Some(key) = key
            && let Some(entry) = Entry::new(&result, stock)
        {
            self.insert(key, entry);
        }
        result
    }

    fn hit(
        &mut self,
        key: Key,
        stock: &mut JobStock,
    ) -> Option<Result<PlannedOperation, NextPlanError>> {
        let position = self
            .entries
            .iter()
            .position(|(candidate, _)| *candidate == key)?;
        let (_, entry) = self.entries.remove(position)?;
        let result = match &entry.result {
            Ok(cached) => {
                if !cached.valid(stock) {
                    self.bytes -= entry.bytes;
                    return None;
                }
                stock.restore(cached.stock.clone());
                Ok(cached.planned.clone())
            }
            Err(error) => Err(error.clone()),
        };
        self.entries.push_back((key, entry));
        Some(result)
    }

    fn insert(&mut self, key: Key, entry: Entry) {
        if entry.bytes > MAX_BYTES {
            return;
        }
        while self.entries.len() >= MAX_ENTRIES || self.bytes + entry.bytes > MAX_BYTES {
            if let Some((_, oldest)) = self.entries.pop_front() {
                self.bytes -= oldest.bytes;
            }
        }
        self.bytes += entry.bytes;
        self.entries.push_back((key, entry));
    }
}

impl Entry {
    fn new(result: &Result<PlannedOperation, NextPlanError>, stock: &JobStock) -> Option<Self> {
        let (result, payload_bytes) = match result {
            Ok(planned) => {
                let stock = stock.committed.clone()?;
                let bytes =
                    serde_json::to_vec(&(&planned.path, planned.allowance, stock.key?)).ok()?;
                let estimate = stock.dexels.estimated_bytes() + bytes.len() * 2;
                (
                    Ok(CachedOperation {
                        planned: planned.clone(),
                        fingerprint: Sha256::digest(bytes).into(),
                        stock,
                    }),
                    estimate,
                )
            }
            Err(error) => (Err(error.clone()), error.to_string().len()),
        };
        Some(Self {
            result,
            bytes: size_of::<(Key, Self)>() + payload_bytes,
        })
    }
}

impl CachedOperation {
    fn valid(&self, incoming: &JobStock) -> bool {
        let path = &self.planned.path;
        let (Some(before), Some(after), Some(path_key)) =
            (incoming.key(), self.stock.key, digest(path))
        else {
            return false;
        };
        digest((path, self.planned.allowance, after)) == Some(self.fingerprint)
            && combine(before.paths, path_key) == after.paths
            && self
                .stock
                .dexels
                .last_commit()
                .is_some_and(|record| record.op == path.op && record.collisions.is_empty())
    }
}

#[cfg(test)]
mod tests;

fn operation_key(
    inputs: &JobInputs<'_>,
    setup: &Value,
    operation: &Operation,
    target: &Value,
    stock: &JobStock,
) -> Option<Key> {
    let authored_setup = inputs
        .job
        .setups
        .iter()
        .find(|setup| setup.id == operation.setup)?;
    digest((
        inputs.cache_scope?,
        stock.key()?,
        authored_setup,
        setup,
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
