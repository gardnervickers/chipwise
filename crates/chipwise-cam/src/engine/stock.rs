//! In-process stock is one part-frame state for the job, in setup order and
//! then operation order. Refixturing leaves that frame unchanged. The first
//! operation sees the analytic blank. Each successor sees the blank swept by
//! every previously accepted canonical path with its own tool assembly.
//! Disabled, unavailable and refused operations leave the state untouched.
//! A failed sweep or a reported collision refuses its producer and retains the
//! last good stock. The server's independent simulation remains the oracle.

use std::cell::OnceCell;

use chipwise_cutter::Assembly;
use chipwise_geom::tolerance::ToleranceBudget;
use chipwise_stockview::{
    AnalyticStock, CommitOptions, DexelSettings, DexelStock, StockView, ToolTable,
};
use chipwise_toolpath::Toolpath;

use crate::Bounds;

#[derive(Default)]
pub(crate) struct JobStock {
    initial: OnceCell<Result<DexelStock, String>>,
    pub(crate) committed: Option<DexelStock>,
}

impl JobStock {
    pub(super) fn incoming<'a>(&'a self, blank: &'a AnalyticStock) -> &'a dyn StockView {
        self.committed
            .as_ref()
            .map_or(blank as &dyn StockView, |stock| stock)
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
            Some(stock) => stock,
            None => self
                .initial
                .get_or_init(|| discretize(blank, bounds, budget.total()))
                .as_ref()
                .map_err(Clone::clone)?,
        };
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
        self.committed = Some(next);
        self.initial.take();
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
