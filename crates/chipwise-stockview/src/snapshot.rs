//! What an application asks of the stock it keeps for a job, beyond what
//! planners ask through [StockView]: an identity to key caches on, a size to
//! bound them by, the stock's extents for setting up the next setup, and a
//! commit that reports contacts.
//!
//! The optional answers degrade a feature, never a result. An operation
//! that read a snapshot without a fingerprint is planned again where it
//! would have been reused from a cache; a model without extents leaves a
//! later setup held on the blank.
//!
//! [StockBuilder] is where an application chooses its model: it makes a
//! job's first snapshot from the blank. See
//! `docs/research/2026-12-09-app-holds-a-stock-view.md`.

use std::{any::Any, sync::Arc};

use chipwise_finding::Finding;
use chipwise_geom::{Aabb3, Point3};
use chipwise_toolpath::Toolpath;

use crate::{
    CommitOptions, CutTiles, DexelSettings, DexelStock, EngagementDensity, EngagementSample,
    Result, StockBlank, StockContact, StockError, StockHandoff, StockView, ToolTable,
};

/// Start a standalone box replay at a requested pitch. Read the actual
/// per-axis grid spacing with [StockSnapshot::spacing_mm].
pub fn box_snapshot(bounds: Aabb3, pitch_mm: f64) -> Result<Arc<dyn StockSnapshot>> {
    let settings = DexelSettings {
        spacing: Some(pitch_mm),
        ..Default::default()
    };
    Ok(Arc::new(DexelStock::new(
        StockBlank::Box(bounds),
        settings,
    )?))
}

/// One immutable snapshot of a job's stock, as the application keeps it.
pub trait StockSnapshot: StockView {
    /// Identity of the material, for cache keys. Two snapshots of one model
    /// with equal fingerprints answer every planner question the same.
    /// `None` when the model cannot promise that; what was planned on such
    /// a snapshot is never reused from a cache.
    fn material_fingerprint(&self) -> Option<[u8; 32]> {
        None
    }

    /// Identity of the cutting history behind the material, for the checks
    /// that read it. `None` as for [Self::material_fingerprint].
    fn cutting_fingerprint(&self) -> Option<[u8; 32]> {
        None
    }

    /// Where the stock's clock stands: the time a commit made now starts
    /// at, in seconds. `None` for a model without a clock.
    fn clock_s(&self) -> Option<f64> {
        None
    }

    /// Actual grid pitches along the part axes when this stock has a grid.
    fn spacing_mm(&self) -> Option<[f64; 3]> {
        None
    }

    /// Spindle speed inherited by the next commit, if known and running.
    fn spindle_rpm(&self) -> Option<f64> {
        None
    }

    /// Total commanded tip travel of the last commit, including links and rapids.
    fn last_tip_distance_mm(&self) -> Option<f64> {
        None
    }

    /// Commit once and measure signed contact against the stock immediately
    /// before each cutting sample. Adaptive sampling refines contact changes
    /// down to the given travel spacing. A model without historical queries
    /// must refuse rather than report empty contact.
    fn commit_with_engagement(
        &self,
        _path: &Toolpath,
        _tools: &ToolTable,
        _options: CommitOptions,
        _density: EngagementDensity,
        _adaptive_step_mm: Option<f64>,
    ) -> Result<(Arc<dyn StockSnapshot>, Vec<EngagementSample>)> {
        Err(StockError::UnsupportedEngagement)
    }

    /// The same material and history with the clock moved forward to
    /// `start_s` and `spindle_rpm` in force, so what is committed next does
    /// not depend on how long earlier commits ran. `None` for a model
    /// without a clock, or when `start_s` is before [Self::clock_s].
    fn restarted(
        &self,
        _start_s: f64,
        _spindle_rpm: Option<f64>,
    ) -> Option<Arc<dyn StockSnapshot>> {
        None
    }

    /// Approximate heap bytes this snapshot would hold if it shared nothing.
    fn estimated_bytes(&self) -> usize;

    /// Visit the allocations behind this snapshot by address and size, so a
    /// cache holding several snapshots charges a shared allocation once.
    /// When `visit` returns false, whatever that allocation owns is already
    /// accounted for and is not visited.
    ///
    /// The default visits nothing: a cache then charges
    /// [Self::estimated_bytes] for each snapshot.
    fn visit_allocations(&self, _visit: &mut dyn FnMut(usize, usize) -> bool) {}

    /// A box around the material, or around the material inside `clip`.
    /// Its faces are within [StockView::sampling_error] of the material's.
    /// `None` when there is no material there, or the model cannot say.
    fn extents(&self, _clip: Option<Aabb3>) -> Option<Aabb3> {
        None
    }

    /// The centre of the material's volume, when the model can measure it.
    fn center_of_volume(&self) -> Option<Point3> {
        None
    }

    /// Commit a toolpath: the snapshot after it, and every contact between
    /// the stock and a part of the tool that may not cut.
    fn commit_with_contacts(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<(Arc<dyn StockSnapshot>, Vec<StockContact>)>;

    /// [Self::commit_with_contacts], reusing what `tiles` records of
    /// earlier commits where the model can. An accelerator: the result is
    /// the same, and the default ignores `tiles`.
    fn commit_reusing(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
        _tiles: &CutTiles,
    ) -> Result<(Arc<dyn StockSnapshot>, Vec<StockContact>)> {
        self.commit_with_contacts(path, tools, options)
    }

    /// [Self::commit_reusing], or [Self::commit_with_contacts] without
    /// `tiles`, given `audited`: a stock an audit of `path` cut from this
    /// one, as its model handed it on ([StockView::handoff]). A model may
    /// take the material from it where it proves that stock is this one
    /// cut by exactly what this commit cuts. An accelerator: the result is
    /// the same, and the default ignores `audited`.
    fn commit_audited(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
        tiles: Option<&CutTiles>,
        _audited: &StockHandoff,
    ) -> Result<(Arc<dyn StockSnapshot>, Vec<StockContact>)> {
        match tiles {
            Some(tiles) => self.commit_reusing(path, tools, options, tiles),
            None => self.commit_with_contacts(path, tools, options),
        }
    }

    /// The same material with empty query caches, for a reader that should
    /// not keep another reader's caches alive. An accelerator; a model
    /// without caches returns itself.
    fn fresh_view(&self) -> Arc<dyn StockSnapshot>;

    /// This material with the clearance caches of `previous`, when both are
    /// views of one snapshot. An accelerator; `None` means start cold.
    fn with_caches_from(&self, _previous: &dyn StockSnapshot) -> Option<Arc<dyn StockSnapshot>> {
        None
    }

    /// The concrete model, for the few callers that hand one model's
    /// snapshot to that model's own machinery.
    fn as_any(&self) -> &dyn Any;
}

/// A job's first snapshot, and what its builder has to say about it.
pub struct Built {
    pub stock: Arc<dyn StockSnapshot>,
    /// Reported with the plan when the model settled on a resolution
    /// coarser than the tolerance asks for.
    pub coarse: Option<Finding>,
}

/// Makes a job's first snapshot from its blank. This is where an
/// application's stock model is chosen.
///
/// An application caches plans on what a builder returns, and its caches
/// can outlive a job. Two things follow, and both are required for a cached
/// plan to be correct:
///
/// - the same blank and tolerance build the same snapshot, and
/// - [Self::identity] differs between builders that would not.
pub trait StockBuilder: Send + Sync {
    /// Names this builder and every setting that changes what it builds.
    /// The application folds it into its cache keys, so nothing planned
    /// under one identity is reused under another.
    fn identity(&self) -> [u8; 32];

    /// The uncut stock for `blank`, resolving features of about `tolerance`
    /// millimetres. A refusal is the reason the job's operations cannot be
    /// planned: the application decides on its code
    /// ([chipwise_finding::code::STOCK_TOO_LARGE] for a blank too large at
    /// this tolerance, a code in the `stock` scope otherwise) and shows its
    /// text.
    fn build(&self, blank: StockBlank, tolerance: f64) -> std::result::Result<Built, Finding>;

    /// Build from an actual closed mesh. A host unable to represent it
    /// must refuse the job rather than fill the body's entire envelope.
    fn build_mesh(
        &self,
        _mesh: &chipwise_dexel::part::PartMesh,
        _tolerance: f64,
    ) -> std::result::Result<Built, Finding> {
        Err(stock_refusal(
            "unsupported_blank",
            "This stock model does not support a STEP body blank",
        ))
    }
}

/// A stock model's refusal of a blank it cannot represent, named in the
/// `stock` scope, with its own words.
pub fn stock_refusal(name: &str, detail: impl Into<String>) -> Finding {
    use chipwise_finding::{Class, Code, Severity, code};
    Finding {
        detail: Some(detail.into()),
        ..Finding::new(
            Code::scoped(code::STOCK, name),
            Class::Unsupported,
            Severity::Error,
        )
    }
}

impl StockSnapshot for DexelStock {
    fn spacing_mm(&self) -> Option<[f64; 3]> {
        Some(self.spacing())
    }

    fn spindle_rpm(&self) -> Option<f64> {
        self.inherited_rpm()
    }

    fn last_tip_distance_mm(&self) -> Option<f64> {
        self.committed_distance_mm()
    }

    fn commit_with_engagement(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
        density: EngagementDensity,
        adaptive_step_mm: Option<f64>,
    ) -> Result<(Arc<dyn StockSnapshot>, Vec<EngagementSample>)> {
        let (next, samples) = match adaptive_step_mm {
            Some(step) => self.commit_with_adaptive_engagement(path, tools, options, density, step),
            None => DexelStock::commit_with_engagement(self, path, tools, options, density),
        }?;
        Ok((Arc::new(next), samples))
    }

    fn material_fingerprint(&self) -> Option<[u8; 32]> {
        Some(DexelStock::material_fingerprint(self))
    }

    fn cutting_fingerprint(&self) -> Option<[u8; 32]> {
        Some(DexelStock::cutting_fingerprint(self))
    }

    fn clock_s(&self) -> Option<f64> {
        Some(self.time_s())
    }

    fn restarted(&self, start_s: f64, spindle_rpm: Option<f64>) -> Option<Arc<dyn StockSnapshot>> {
        self.restarted_at(start_s, spindle_rpm)
            .map(|stock| Arc::new(stock) as Arc<dyn StockSnapshot>)
    }

    fn estimated_bytes(&self) -> usize {
        DexelStock::estimated_bytes(self)
    }

    fn visit_allocations(&self, visit: &mut dyn FnMut(usize, usize) -> bool) {
        self.visit_replay_allocations(visit);
    }

    fn extents(&self, clip: Option<Aabb3>) -> Option<Aabb3> {
        let (min, max) = match clip {
            Some(clip) => self.material_extents_in(clip.min.to_array(), clip.max.to_array()),
            None => self.material_extents(),
        }?;
        Some(Aabb3 {
            min: Point3::from_array(min),
            max: Point3::from_array(max),
        })
    }

    fn center_of_volume(&self) -> Option<Point3> {
        DexelStock::center_of_volume(self).map(Point3::from_array)
    }

    fn commit_with_contacts(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<(Arc<dyn StockSnapshot>, Vec<StockContact>)> {
        let (next, contacts) = DexelStock::commit_with_contacts(self, path, tools, options)?;
        Ok((Arc::new(next), contacts))
    }

    fn commit_reusing(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
        tiles: &CutTiles,
    ) -> Result<(Arc<dyn StockSnapshot>, Vec<StockContact>)> {
        let (next, contacts) = self.commit_with_contacts_reusing(path, tools, options, tiles)?;
        Ok((Arc::new(next), contacts))
    }

    fn commit_audited(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
        tiles: Option<&CutTiles>,
        audited: &StockHandoff,
    ) -> Result<(Arc<dyn StockSnapshot>, Vec<StockContact>)> {
        let (next, contacts, _) =
            self.commit_with_contacts_from(path, tools, options, tiles, audited)?;
        Ok((Arc::new(next), contacts))
    }

    fn fresh_view(&self) -> Arc<dyn StockSnapshot> {
        Arc::new(self.fresh_query_view())
    }

    fn with_caches_from(&self, previous: &dyn StockSnapshot) -> Option<Arc<dyn StockSnapshot>> {
        let previous = previous.as_any().downcast_ref::<DexelStock>()?;
        let view = self.with_clearance_cache_from(previous)?;
        Some(Arc::new(view))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl DexelStock {
    /// The built-in model behind a snapshot, when that is what it is. For
    /// the few callers that need what only this model keeps, such as its
    /// cutting history.
    pub fn behind(snapshot: &dyn StockSnapshot) -> Option<&DexelStock> {
        snapshot.as_any().downcast_ref()
    }
}
