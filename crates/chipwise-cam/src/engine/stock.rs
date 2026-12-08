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
use chipwise_finding::{Class, Code, Finding, Severity};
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

/// The planning stock's ray pitch when it is coarser than the job tolerance
/// asks for, because the blank does not fit the stock model at that pitch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CoarseStock {
    pub(crate) pitch_mm: f64,
    pub(crate) requested_mm: f64,
}

impl CoarseStock {
    /// A warning for the plan. It does not block posting: the stock is
    /// sound at its own resolution, which is what this states.
    pub(crate) fn finding(self) -> Finding {
        Finding {
            resolution: Some(self.pitch_mm),
            limit: Some(self.requested_mm),
            detail: Some(format!(
                "Stock is modelled at {:.2} mm, coarser than the {:.2} mm the tolerance asks for. Stock checks resolve {:.2} mm.",
                self.pitch_mm,
                self.requested_mm,
                self.pitch_mm / 2.0_f64.sqrt()
            )),
            ..Finding::new(
                Code::scoped("stock", "coarse_resolution"),
                Class::Inconclusive,
                Severity::Warning,
            )
        }
    }
}

/// How much coarser than the tolerance asks the planning stock may be.
/// Past this a blank is refused, with the tolerance at which it would fit.
const MAX_COARSENING: f64 = 2.0;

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

    /// Whether the stock this job planned on is coarser than its tolerance
    /// asks. `None` until an operation has needed the stock.
    pub(crate) fn coarse(&self) -> Option<CoarseStock> {
        let stock = match &self.committed {
            Some(stock) => &stock.dexels,
            None => self.initial.get()?.as_ref().ok()?,
        };
        let requested = requested_pitch(self.bounds, stock.settings().finish_tolerance);
        let pitch = stock.spacing().into_iter().fold(0.0, f64::max);
        (pitch > requested * (1.0 + 1e-9)).then_some(CoarseStock {
            pitch_mm: pitch,
            requested_mm: requested,
        })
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

/// The pitch the job tolerance asks for. The farthest transverse projection
/// onto a native ray is pitch / sqrt(2): keep that sampling distance within
/// tolerance, and use at least 128 cells along the longest side when the
/// blank is small relative to tolerance.
fn requested_pitch(bounds: Bounds, tolerance: f64) -> f64 {
    let size = (0..3)
        .map(|axis| bounds.max[axis] - bounds.min[axis])
        .fold(0.0, f64::max);
    (tolerance * 2.0_f64.sqrt()).min(size / 128.0)
}

fn discretize(blank: StockBlank, bounds: Bounds, tolerance: f64) -> Result<DexelStock, String> {
    let requested = requested_pitch(bounds, tolerance);
    let refused = |error: String| {
        format!("Cannot represent in-process stock at the {tolerance} mm job tolerance: {error}")
    };
    // A blank too large for the stock model at that pitch gets the finest
    // pitch that fits, up to a limit, and the job is told.
    let pitch = DexelStock::fitted_spacing(blank, requested).map_err(|e| refused(e.to_string()))?;
    if pitch > requested * MAX_COARSENING {
        return Err(refused(format!(
            "{STOCK_TOO_LARGE} It fits at a tolerance of {:.2} mm or coarser.",
            fitting_tolerance(pitch)
        )));
    }
    DexelStock::new(
        blank,
        DexelSettings {
            spacing: Some(pitch),
            finish_tolerance: tolerance,
        },
    )
    .map_err(|error| refused(error.to_string()))
}

/// Marks a refusal for size in the reason an operation carries.
pub(super) const STOCK_TOO_LARGE: &str = "The stock is too large to model at this tolerance.";

/// The smallest tolerance, rounded up to 0.01 mm, at which a stock that
/// needs this pitch is accepted.
fn fitting_tolerance(pitch: f64) -> f64 {
    (pitch / (MAX_COARSENING * 2.0_f64.sqrt()) * 100.0).ceil() / 100.0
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
        assert!(view.spacing()[0] <= 0.1 * 2.0_f64.sqrt());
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
        let coarse = stock.coarse().expect("a coarser stock is reported");
        assert_eq!(coarse.pitch_mm, view.spacing()[0]);
        assert!(
            coarse.pitch_mm > 0.19 && coarse.pitch_mm < 0.2,
            "{coarse:?}"
        );
        assert!((coarse.requested_mm - 0.1 * 2.0_f64.sqrt()).abs() < 1e-12);
        let finding = coarse.finding();
        assert_eq!(finding.code.as_str(), "stock.coarse_resolution");
        assert!(!finding.blocks_post());
        assert_eq!(finding.resolution, Some(coarse.pitch_mm));
        assert_eq!(
            finding.text(),
            "Stock is modelled at 0.20 mm, coarser than the 0.14 mm the tolerance asks for. \
             Stock checks resolve 0.14 mm."
        );
    }

    /// Past twice the pitch asked for, the blank is refused with the
    /// tolerance at which it would fit.
    #[test]
    fn a_blank_far_too_large_is_refused_with_the_tolerance_that_fits() {
        let (bounds, blank) = long_blank(1000.0);
        let stock = JobStock::new(bounds, 0.1);
        let Err(reason) = stock.initial_query_view(blank, 0.1) else {
            panic!("a 1000 mm blank at 0.1 mm should be refused");
        };
        assert!(
            reason.ends_with(
                "The stock is too large to model at this tolerance. \
                 It fits at a tolerance of 0.18 mm or coarser."
            ),
            "{reason}"
        );
        let diagnostic = super::super::refusal::stock_diagnostic(&reason);
        assert_eq!(diagnostic["code"], "stock_too_large");
        assert!(
            diagnostic["detail"]
                .as_str()
                .unwrap()
                .contains("0.18 mm or coarser")
        );
        // The tolerance it names is accepted.
        let fitting = JobStock::new(bounds, 0.18);
        assert!(fitting.initial_query_view(blank, 0.18).is_ok());
        assert!(fitting.coarse().is_some());
    }
}
