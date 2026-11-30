//! In-process stock is one part-frame state for the job, in setup order and
//! then operation order. Refixturing leaves that frame unchanged. The first
//! operation sees the analytic blank. Each successor sees the blank swept by
//! every previously accepted canonical path with its own tool assembly.
//! Disabled, unavailable and refused operations leave the state untouched.
//! A failed sweep or a reported collision refuses its producer and retains the
//! last good stock. The server's independent simulation remains the oracle.
//! The cache chains the canonical path bytes, with a parallel assembly
//! fingerprint because the same tool ID and path can sweep a changed cutter.

use std::cell::OnceCell;

use chipwise_cutter::Assembly;
use chipwise_geom::tolerance::ToleranceBudget;
use chipwise_stockview::{AnalyticStock, CommitOptions, DexelSettings, DexelStock, ToolTable};
use chipwise_toolpath::Toolpath;
use serde::Serialize;

use super::operation_cache::{Key, combine, digest};
use crate::Bounds;

pub(crate) struct JobStock {
    initial: OnceCell<Result<DexelStock, String>>,
    blank_key: Option<StockKey>,
    pub(super) committed: Option<Committed>,
}

#[derive(Clone)]
pub(super) struct Committed {
    pub(super) key: Option<StockKey>,
    pub(super) dexels: DexelStock,
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct StockKey {
    pub(super) paths: Key,
    assemblies: Key,
}

impl JobStock {
    pub(crate) fn new(bounds: Bounds, tolerance: f64) -> Self {
        Self {
            initial: OnceCell::new(),
            blank_key: digest((bounds, tolerance)).map(|paths| StockKey {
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

    pub(super) fn restore(&mut self, committed: Committed) {
        self.committed = Some(committed);
        self.initial.take();
    }

    pub(crate) fn finish(self) -> Option<DexelStock> {
        self.committed.map(|stock| stock.dexels)
    }

    // Keep derived raster and mesh views out of the cached stock's byte
    // budget. The strategy and linker share them for this one operation.
    pub(super) fn query_view(&self) -> Option<DexelStock> {
        self.committed
            .as_ref()
            .map(|stock| stock.dexels.fresh_query_view())
    }

    pub(super) fn commit(
        &mut self,
        blank: &AnalyticStock,
        bounds: Bounds,
        path: &Toolpath,
        assembly: Assembly,
        budget: ToleranceBudget,
    ) -> Result<(), String> {
        let incoming = match &self.committed {
            Some(stock) => &stock.dexels,
            None => self
                .initial
                .get_or_init(|| discretize(blank, bounds, budget.total()))
                .as_ref()
                .map_err(Clone::clone)?,
        };
        let key = self.key().and_then(|before| {
            Some(StockKey {
                paths: combine(before.paths, digest(path)?),
                assemblies: combine(before.assemblies, digest(assembly.components())?),
            })
        });
        let mut tools = ToolTable::new();
        tools.insert(path.tool.clone(), assembly);
        let next = incoming
            .commit(
                path,
                &tools,
                CommitOptions {
                    budget,
                    ..CommitOptions::default()
                },
            )
            .map_err(|error| error.to_string())?;
        if let Some(collision) = next
            .last_commit()
            .and_then(|commit| commit.collisions.first())
        {
            let [x, y, z] = collision.location;
            return Err(format!(
                "{:?} collided with remaining stock at [{x:.3}, {y:.3}, {z:.3}] mm in the part frame",
                collision.component
            ));
        }
        self.restore(Committed { key, dexels: next });
        Ok(())
    }
}

fn discretize(blank: &AnalyticStock, bounds: Bounds, tolerance: f64) -> Result<DexelStock, String> {
    // The farthest transverse projection onto a native ray is pitch / sqrt(2).
    // Keep that sampling distance within tolerance and use at least 128 cells
    // along the longest side when the blank is small relative to tolerance.
    // The simulator checks the axis and ray-count limits before allocating.
    let size = (0..3)
        .map(|axis| bounds.max[axis] - bounds.min[axis])
        .fold(0.0, f64::max);
    let pitch = (tolerance * 2.0_f64.sqrt()).min(size / 128.0);
    DexelStock::from_analytic(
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
