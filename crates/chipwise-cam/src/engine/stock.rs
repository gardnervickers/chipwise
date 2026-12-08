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
//! The cache chains the canonical path bytes, with a parallel assembly
//! fingerprint because the same tool ID and path can sweep a changed cutter.

use std::{cell::OnceCell, sync::Arc};

use chipwise_cutter::Assembly;
use chipwise_geom::tolerance::ToleranceBudget;
use chipwise_stockview::{
    CommitOptions, DexelSettings, DexelStock, StockBlank, StockContact, ToolTable,
};
use chipwise_toolpath::{Toolpath, ValidateOptions};
use serde::Serialize;

use super::{
    operation_cache::{CommitCache, Key, combine, digest},
    stock_error,
};
use crate::Bounds;

pub(crate) struct JobStock {
    initial: OnceCell<Result<DexelStock, String>>,
    clearance: OnceCell<DexelStock>,
    bounds: Bounds,
    pending: Option<(Toolpath, Arc<Sweep>)>,
    blank_key: Option<StockKey>,
    committed: Option<Committed>,
}

#[derive(Clone)]
pub(super) struct Committed {
    pub(super) key: Option<StockKey>,
    pub(super) dexels: DexelStock,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
pub(super) struct StockKey {
    pub(super) paths: Key,
    assemblies: Key,
}

#[derive(Clone)]
pub(crate) enum SweepFailure {
    Invalid(String),
    Contacts(Vec<StockContact>),
}

impl SweepFailure {
    pub(super) fn heap_bytes(&self) -> usize {
        match self {
            Self::Invalid(message) => message.capacity(),
            Self::Contacts(hits) => hits.capacity() * size_of::<StockContact>(),
        }
    }
}

pub(super) struct Sweep {
    blank: StockBlank,
    assembly: Assembly,
    assembly_key: Option<Key>,
    budget: ToleranceBudget,
}

impl Sweep {
    pub(super) fn new(blank: StockBlank, assembly: Assembly, budget: ToleranceBudget) -> Self {
        Self {
            blank,
            assembly_key: digest(assembly.components()),
            assembly,
            budget,
        }
    }

    pub(super) fn validates(&self, path: &Toolpath) -> bool {
        path.validate(&ValidateOptions {
            budget: self.budget,
            axis_lever: self.assembly.reach(),
            ..ValidateOptions::default()
        })
        .is_ok()
    }
}

impl JobStock {
    #[cfg(test)]
    pub(crate) fn new(bounds: Bounds, tolerance: f64) -> Self {
        Self::shaped(bounds, tolerance, ())
    }

    /// A blank keyed by its shape as well as its bounds: a box and a bar
    /// with equal bounds must not share committed stock (#121).
    pub(crate) fn shaped(bounds: Bounds, tolerance: f64, shape: impl serde::Serialize) -> Self {
        Self {
            initial: OnceCell::new(),
            clearance: OnceCell::new(),
            bounds,
            pending: None,
            blank_key: digest((bounds, tolerance, shape)).map(|paths| StockKey {
                paths,
                assemblies: [0; 32],
            }),
            committed: None,
        }
    }

    pub(super) fn key(&self) -> Option<StockKey> {
        match &self.committed {
            Some(stock) => stock.key,
            None => self.blank_key,
        }
    }

    /// Native planners query the present material and whether stock has been
    /// committed. Replays still use the full path and assembly history key.
    pub(super) fn material_key(&self) -> Option<Key> {
        match &self.committed {
            Some(stock) => digest((true, stock.dexels.material_fingerprint())),
            None => digest((false, self.blank_key?.paths)),
        }
    }

    pub(super) fn finishing_key(&self) -> Option<Key> {
        let cutting = self
            .committed
            .as_ref()
            .map(|stock| stock.dexels.cutting_fingerprint());
        digest((self.material_key()?, cutting))
    }

    pub(super) fn stage(&mut self, path: Toolpath, sweep: Arc<Sweep>) {
        debug_assert!(self.pending.is_none());
        self.pending = Some((path, sweep));
    }

    pub(crate) fn settle(&mut self, cache: &mut CommitCache) -> Result<(), (String, SweepFailure)> {
        let Some((path, sweep)) = self.pending.take() else {
            return Ok(());
        };
        let key = self.key().and_then(|before| {
            Some(StockKey {
                paths: combine(before.paths, digest(&path)?),
                assemblies: combine(before.assemblies, sweep.assembly_key?),
            })
        });
        let run = || {
            self.commit(&path, &sweep)
                .map(|dexels| Committed { key, dexels })
        };
        let next = match key {
            Some(key) => cache.get_or_commit(key, &path.op.0, run),
            None => run(),
        };
        let next = next.map_err(|error| {
            let id = path.op.0;
            let error = match error {
                SweepFailure::Invalid(detail) => {
                    SweepFailure::Invalid(stock_error(&id, detail).to_string())
                }
                contacts => contacts,
            };
            (id, error)
        })?;
        if let Some(previous) = self.clearance.take()
            && let Some(view) = next.dexels.with_clearance_cache_from(&previous)
        {
            self.clearance.get_or_init(|| view);
        }
        self.committed = Some(next);
        self.initial.take();
        Ok(())
    }

    pub(crate) fn finish(self) -> Option<DexelStock> {
        self.committed.map(|stock| stock.dexels)
    }

    // The active plan shares the mesh and scenes until it replaces the
    // snapshot. Raster views are operation-local and the replay cache retains
    // neither the mesh nor the rasters.
    pub(crate) fn query_view(&self) -> Option<DexelStock> {
        self.committed
            .as_ref()
            .map(|stock| self.query_snapshot(&stock.dexels))
    }

    #[cfg(test)]
    pub(super) fn with_test_stock(bounds: Bounds, tolerance: f64, dexels: DexelStock) -> Self {
        let mut stock = Self::new(bounds, tolerance);
        stock.committed = Some(Committed { key: None, dexels });
        stock
    }

    pub(super) fn initial_query_view(
        &self,
        blank: StockBlank,
        tolerance: f64,
    ) -> Result<DexelStock, String> {
        self.initial_snapshot(blank, tolerance)
            .map(|stock| self.query_snapshot(stock))
    }

    fn query_snapshot(&self, snapshot: &DexelStock) -> DexelStock {
        let current = self.clearance.get_or_init(|| snapshot.fresh_query_view());
        snapshot
            .with_clearance_cache_from(current)
            .expect("the clearance cache matches the active stock snapshot")
    }

    fn initial_snapshot(&self, blank: StockBlank, tolerance: f64) -> Result<&DexelStock, String> {
        self.initial
            .get_or_init(|| discretize(blank, self.bounds, tolerance))
            .as_ref()
            .map_err(Clone::clone)
    }

    pub(super) fn commit(
        &self,
        path: &Toolpath,
        sweep: &Sweep,
    ) -> Result<DexelStock, SweepFailure> {
        let label = crate::timing::enabled().then(|| format!("{} stock commit", path.op.0));
        let _timing = label.as_deref().map(crate::timing::stage);
        let incoming = match &self.committed {
            Some(stock) => &stock.dexels,
            None => self
                .initial_snapshot(sweep.blank, sweep.budget.total())
                .map_err(SweepFailure::Invalid)?,
        };
        let mut tools = ToolTable::new();
        tools.insert(path.tool.clone(), sweep.assembly.clone());
        let (next, contacts) = incoming
            .commit_with_contacts(
                path,
                &tools,
                CommitOptions {
                    budget: sweep.budget,
                    ..CommitOptions::default()
                },
            )
            .map_err(|error| SweepFailure::Invalid(error.to_string()))?;
        if !contacts.is_empty() {
            return Err(SweepFailure::Contacts(contacts));
        }
        Ok(next)
    }
}

fn discretize(blank: StockBlank, bounds: Bounds, tolerance: f64) -> Result<DexelStock, String> {
    // The farthest transverse projection onto a native ray is pitch / sqrt(2).
    // Keep that sampling distance within tolerance and use at least 128 cells
    // along the longest side when the blank is small relative to tolerance.
    // The simulator checks the axis and ray-count limits before allocating.
    let size = (0..3)
        .map(|axis| bounds.max[axis] - bounds.min[axis])
        .fold(0.0, f64::max);
    let pitch = (tolerance * 2.0_f64.sqrt()).min(size / 128.0);
    DexelStock::new(
        blank,
        DexelSettings {
            spacing: Some(pitch),
            finish_tolerance: tolerance,
        },
    )
    .map_err(|error| {
        format!("Cannot represent in-process stock at the {tolerance} mm job tolerance: {error}")
    })
}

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
        let boxed = JobStock::shaped(bounds, 0.01, None::<([f64; 3], [f64; 3], f64)>);
        let bar = JobStock::shaped(
            bounds,
            0.01,
            Some(([0.0, 0.0, -1.0], [0.0, 0.0, 21.0], 30.0)),
        );
        let paths = |stock: &JobStock| stock.key().map(|key| key.paths);
        assert_ne!(paths(&boxed), paths(&bar));
        assert_ne!(boxed.material_key(), bar.material_key());
        assert_eq!(paths(&boxed), paths(&JobStock::new(bounds, 0.01)));
    }
}
