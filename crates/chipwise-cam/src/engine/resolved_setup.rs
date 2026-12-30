//! Resolve the stock and workholding for the mount an operation will use.

use super::{
    operation_cache::Key,
    stock::{EntrySource, JobStock},
};
use crate::{Bounds, Fixtures, SetupFixture, Workholding, fixtures, traces::TraceStore};
use serde_json::{Value, json};

#[derive(Clone)]
struct ResolvedEntry {
    setup: Value,
    /// Present when a previous operation cut the incoming stock.
    enclosure: Option<Bounds>,
}

pub(crate) struct SetupTraces {
    mounts: TraceStore<Key, (), ResolvedEntry>,
    pub(crate) geometry: TraceStore<Key, (), std::sync::Arc<Value>>,
}

impl Default for SetupTraces {
    fn default() -> Self {
        Self {
            mounts: TraceStore::new(32, 4 * 1024 * 1024),
            geometry: TraceStore::new(1, usize::MAX),
        }
    }
}

impl SetupTraces {
    #[cfg(test)]
    pub(crate) fn disabled() -> Self {
        Self {
            mounts: TraceStore::disabled(),
            geometry: TraceStore::disabled(),
        }
    }

    /// The setup frame, previously projected part bounds and fixture choices
    /// are explicit inputs. Stock extents and jaw contact are whole-snapshot
    /// queries and use the exact incoming commit chain. Targets are adjusted
    /// after reuse so editing a target does not invalidate the mount.
    pub(crate) fn resolve(
        &mut self,
        setup: &mut Value,
        held: &Fixtures,
        stock: &JobStock,
    ) -> Result<bool, String> {
        let targets = setup.get_mut("operations").map(Value::take);
        let key = stock
            .history_key()
            .filter(|_| self.mounts.is_enabled())
            .and_then(|stock| crate::traces::input_key(&(&*setup, held, stock)));
        let cached = key
            .and_then(|key| self.mounts.get(&key, |_, _| true))
            .cloned();
        let entry = match cached {
            Some(entry) => entry,
            None => {
                let entry = resolve_entry(std::mem::take(setup), held, stock)?;
                if let Some(key) = key
                    && let Ok(encoded) = serde_json::to_vec(&entry.setup)
                {
                    self.mounts.insert(
                        key,
                        (),
                        entry.clone(),
                        size_of::<ResolvedEntry>() + 2 * encoded.len(),
                    );
                }
                entry
            }
        };
        *setup = entry.setup;
        if let Some(targets) = targets {
            setup["operations"] = targets;
        }
        if let Some(enclosure) = entry.enclosure {
            crate::clear_from_entry(setup, enclosure);
        }
        Ok(entry.enclosure.is_some())
    }
}

fn resolve_entry(
    mut setup: Value,
    held: &Fixtures,
    stock: &JobStock,
) -> Result<ResolvedEntry, String> {
    let mut enclosure = None;
    if let Some(entry) = stock.entry(&setup) {
        setup["incoming_stock"] = json!(entry.faces);
        setup["incoming_stock_source"] = json!(entry.source);
        if entry.source == EntrySource::Carried {
            let workholding: Workholding =
                serde_json::from_value(setup["workholding"]["value"].clone())
                    .map_err(|error| format!("setup workholding: {error}"))?;
            let fixture: Option<SetupFixture> = Some(workholding.into());
            let height = entry.faces.max[2] - entry.faces.min[2];
            let gripped = held
                .effective_grip(fixture, height)
                .and_then(|depth| stock.gripped(&setup, entry.faces, depth))
                .unwrap_or(entry.faces);
            setup["gripped_stock"] = json!(gripped);
            fixtures::resolve_carried(&mut setup, held, fixture)?;
            enclosure = Some(entry.enclosure);
        }
    }
    Ok(ResolvedEntry { setup, enclosure })
}
