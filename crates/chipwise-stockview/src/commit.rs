//! Lower canonical part-frame motion and append it to an immutable stock state.
use crate::{
    AnalyticStock, EngagementDensity, EngagementSample, EngagementSeries, Occupancy, Presence,
    ProbeResult, Region, Result, SharedStock, StockBlank, StockCache, StockError, StockModel,
    checked_occupancy, native_point_batches, nonnegative, positive,
};
use chipwise_cutter::Assembly;
use chipwise_dexel::{
    stock::{
        Collision, PoseMove, Settings, StockShape,
        planning::{self, CutTiles, OrientedBox, PlanningStock, ProfileSlab},
    },
    tool::{Component, RevolvedTool},
};
use chipwise_geom::{
    Aabb3, Point3, Unit3,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_toolpath::{
    CycleKind, Feed, MachineEvent, MoveKind, OpId, Pose, Span, ToolId, Toolpath, ValidateOptions,
};
use serde::Serialize;
use std::ops::ControlFlow;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    sync::{Arc, OnceLock, Weak},
    time::{Duration, Instant},
};

pub(crate) mod read_tiles;
pub use read_tiles::StockReadTiles;

/// Toolpath IDs are strings and have no controller-number semantics.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct ToolTable(BTreeMap<String, Assembly>);

impl ToolTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, id: ToolId, assembly: Assembly) -> Option<Assembly> {
        self.0.insert(id.0, assembly)
    }

    pub fn get(&self, id: &ToolId) -> Option<&Assembly> {
        self.0.get(&id.0)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CommitOptions {
    pub budget: ToleranceBudget,
    pub rapid_mm_min: f64,
    pub rotation_deg_min: f64,
    pub spindle_rpm: Option<f64>,
}

impl Default for CommitOptions {
    fn default() -> Self {
        Self {
            budget: ToleranceBudget::roughing(),
            rapid_mm_min: 3000.0,
            rotation_deg_min: 1800.0,
            spindle_rpm: None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct CommitRecord {
    pub op: OpId,
    /// Number of lowered simulator moves.
    pub move_count: usize,
    pub removed_mm3: f64,
    pub time_s: [f64; 2],
    /// The simulator's collision findings for this commit.
    pub collisions: Vec<Collision>,
    /// Maximum allowed errors spent by lowering, in millimetres.
    pub chord_bound_mm: f64,
    pub profile_bound_mm: f64,
}

impl CommitRecord {
    /// First simulator finding on the shank or holder.
    pub fn non_cutting_collision(&self) -> Option<&Collision> {
        self.collisions
            .iter()
            .find(|hit| hit.component != Component::Cutter)
    }
}

/// A remaining-stock contact tied to the canonical move the simulator replayed.
#[derive(Clone, Debug)]
pub struct StockContact {
    /// Motion within a compound item, for example a hole plunge or retract.
    pub kind: MoveKind,
    pub span: usize,
    pub item: usize,
    /// Zero-based visit to this point in this phase (`kind`) of the hole.
    /// A replay that collapses repeated pecks must leave it unknown.
    pub cycle_visit: Option<u32>,
    /// Fraction of the source item's replay duration at first contact.
    pub fraction: f64,
    /// Programmed tip at the contact time, in the part frame.
    pub tip: Point3,
    pub component: Component,
}

#[derive(Clone)]
pub struct DexelStock {
    state: Arc<State>,
    cache: Arc<StockCache>,
    history: Option<Arc<History>>,
    time: f64,
    spindle: Option<f64>,
}

struct State {
    mesh_blank: bool,
    blank: StockBlank,
    bounds: Aabb3,
    settings: Settings,
    sim: PlanningStock,
    material_fingerprint: OnceLock<[u8; 32]>,
    boundary_bounds: OnceLock<Aabb3>,
}

/// A program keeps the native state alive. Keep the exact enclosure for
/// repeated lowering even after eviction of its derived geometry.
#[derive(Clone)]
pub(crate) struct ProgramBoundary {
    pub(crate) mesh: Weak<crate::BoundaryMesh>,
    state: Weak<State>,
}

impl ProgramBoundary {
    pub(crate) fn bounds(&self) -> Option<Aabb3> {
        self.state.upgrade()?.boundary_bounds.get().copied()
    }

    pub(crate) fn remember(&self, bounds: Aabb3) {
        if let Some(state) = self.state.upgrade() {
            let _ = state.boundary_bounds.set(bounds);
        }
    }
}

impl State {
    fn material_key(&self) -> [u8; 32] {
        *self
            .material_fingerprint
            .get_or_init(|| self.sim.material_fingerprint())
    }
}

// A derived view cannot extend the owner's lifetime. Bind the key to
// this actual state, including for prepared and speculative commits.
#[derive(Clone)]
pub(crate) struct NativeSections {
    owner: Weak<crate::SectionStore>,
    state: Weak<State>,
}

impl NativeSections {
    pub(crate) fn boundary(
        &self,
        build: impl FnOnce() -> ControlFlow<(), Result<Option<chipwise_geom::TriMesh>>>,
    ) -> ControlFlow<(), Result<Option<Arc<chipwise_geom::TriMesh>>>> {
        let build = || build().map_continue(|result| result.map(|mesh| mesh.map(Arc::new)));
        let Some((store, state)) = self.owner.upgrade().zip(self.state.upgrade()) else {
            return build();
        };
        // A solid box starts with one live interval per ray. Cuts can
        // split it but cannot create touching live intervals. Thus the
        // runs in the material key determine even the faced-box test,
        // the slices retained for compression and the coarse votes.
        // A mesh seed can supply a different interval partition.
        if state.mesh_blank || !matches!(state.blank, StockBlank::Box(_)) {
            return build();
        }
        let key = state.material_key();
        if let Some(mesh) = store.boundary(key) {
            return ControlFlow::Continue(Ok(Some(mesh)));
        }
        let mesh = build()?;
        if let Ok(Some(mesh)) = &mesh {
            store.insert_boundary(key, mesh);
        }
        ControlFlow::Continue(mesh)
    }
}

impl StockCache {
    pub(crate) fn section_source(
        &self,
        candidate_count: usize,
    ) -> Option<(Arc<crate::SectionStore>, [u8; 32])> {
        let source = self.sections.as_ref()?;
        let owner = source.owner.upgrade()?;
        if !owner.fits(candidate_count) {
            return None;
        }
        Some((owner, source.state.upgrade()?.material_key()))
    }
}

struct History {
    previous: Option<Arc<Self>>,
    record: CommitRecord,
    tip_distance_mm: f64,
    index: usize,
}

impl Drop for History {
    fn drop(&mut self) {
        let mut previous = self.previous.take();
        while let Some(mut entry) = previous.and_then(Arc::into_inner) {
            previous = entry.previous.take();
        }
    }
}

/// Aggregated stock-view phase timings for a series of synchronous queries.
#[derive(Default)]
pub struct StockTimingSummary(BTreeMap<&'static str, (usize, Duration)>);

thread_local! {
    static TIMING_SUMMARY: RefCell<Option<StockTimingSummary>> = const { RefCell::new(None) };
}

impl StockTimingSummary {
    /// Collect timing samples from this call on the current thread.
    pub fn measure<T>(&mut self, work: impl FnOnce() -> T) -> T {
        struct Restore(Option<StockTimingSummary>);
        impl Drop for Restore {
            fn drop(&mut self) {
                TIMING_SUMMARY.replace(self.0.take());
            }
        }

        let _restore = Restore(TIMING_SUMMARY.replace(Some(std::mem::take(self))));
        let result = work();
        *self = TIMING_SUMMARY.take().unwrap_or_default();
        result
    }

    /// Each observed phase, with its invocation count and elapsed total.
    pub fn phases(&self) -> impl Iterator<Item = (&str, usize, Duration)> + '_ {
        self.0
            .iter()
            .map(|(&phase, &(count, elapsed))| (phase, count, elapsed))
    }
}

fn timing() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some())
}

fn timed<T>(stage: &'static str, work: impl FnOnce() -> T) -> T {
    let start = timing().then(Instant::now);
    let result = work();
    if let Some(start) = start {
        let elapsed = start.elapsed();
        let summarized = TIMING_SUMMARY.with_borrow_mut(|slot| {
            if let Some(summary) = slot {
                let (count, total) = summary.0.entry(stage).or_default();
                *count += 1;
                *total += elapsed;
                true
            } else {
                false
            }
        });
        if !summarized {
            eprintln!(
                "chipwise-stockview timing: {stage} {:.3} ms",
                elapsed.as_secs_f64() * 1000.0
            );
        }
    }
    result
}

impl StockCache {
    fn dexel() -> Self {
        Self {
            plane_tiles: Some(Default::default()),
            ..Self::default()
        }
    }
}

impl DexelStock {
    pub fn new(blank: StockBlank, settings: Settings) -> Result<Self> {
        let analytic = AnalyticStock::new(blank, 0.01)?;
        Self::from_analytic(&analytic, settings)
    }

    /// The finest ray spacing, no finer than `requested`, at which this
    /// blank fits the dexel kernel's size limits.
    pub fn fitted_spacing(blank: StockBlank, requested: f64) -> Result<f64> {
        planning::fitted_spacing(shape(blank), requested).map_err(StockError::Simulation)
    }

    pub fn from_analytic(blank: &AnalyticStock, settings: Settings) -> Result<Self> {
        if let Some(h) = settings.spacing {
            positive(h, "Stock spacing must be positive and finite")?;
        }
        nonnegative(
            settings.finish_tolerance,
            "Finish tolerance must be finite and nonnegative",
        )?;
        let sim = timed("blank", || {
            planning::sweep(&[], shape(blank.blank()), &BTreeMap::new(), settings, None)
        })
        .map_err(StockError::Simulation)?
        .stock;
        Self::from_grid(blank.blank(), settings, sim, false)
    }

    /// Seed the stock from the mesh. Its enclosing box supplies the grid
    /// for subsequent commits and is never advertised as analytic stock.
    pub fn from_blank(
        blank: StockBlank,
        mesh: Option<&chipwise_dexel::part::PartMesh>,
        settings: Settings,
    ) -> Result<Self> {
        let Some(mesh) = mesh else {
            return Self::new(blank, settings);
        };
        let sim = planning::mesh_blank(mesh, settings).map_err(StockError::Simulation)?;
        let (min, max) = mesh.bounds();
        let bounds = Aabb3 {
            min: min.into(),
            max: max.into(),
        };
        Self::from_grid(StockBlank::Box(bounds), settings, sim, true)
    }

    fn from_grid(
        blank: StockBlank,
        settings: Settings,
        sim: PlanningStock,
        mesh_blank: bool,
    ) -> Result<Self> {
        let grid = sim.sampling_grid();
        Ok(Self {
            state: Arc::new(State {
                mesh_blank,
                blank,
                bounds: Aabb3 {
                    min: Point3::from_array(grid.min),
                    max: Point3::from_array(grid.max),
                },
                settings,
                sim,
                material_fingerprint: OnceLock::new(),
                boundary_bounds: OnceLock::new(),
            }),
            cache: Arc::new(StockCache {
                uncut_box: !mesh_blank && matches!(blank, StockBlank::Box(_)),
                ..StockCache::dexel()
            }),
            history: None,
            time: 0.0,
            spindle: None,
        })
    }

    pub fn blank(&self) -> StockBlank {
        self.state.blank
    }
    pub fn settings(&self) -> Settings {
        self.state.settings
    }
    pub fn spacing(&self) -> [f64; 3] {
        self.state.sim.sampling_grid().pitch
    }
    /// Review against the snapshot's configured finishing tolerance.
    pub fn finishing_rest_regions(
        &self,
        part: &chipwise_geom::TriMesh,
    ) -> Result<Vec<crate::RestRegion>> {
        crate::rest::regions(self, part, self.settings().finish_tolerance)
    }

    pub(crate) fn inherited_rpm(&self) -> Option<f64> {
        self.spindle
    }

    pub(crate) fn committed_distance_mm(&self) -> Option<f64> {
        self.history.as_ref().map(|h| h.tip_distance_mm)
    }

    pub fn time_s(&self) -> f64 {
        self.time
    }

    /// This stock with its clock moved forward to `start_s` and
    /// `spindle_rpm` in force. Material, cutting history and commit records
    /// are shared. `None` when `start_s` is before the clock or not finite.
    pub fn restarted_at(&self, start_s: f64, spindle_rpm: Option<f64>) -> Option<Self> {
        (start_s.is_finite() && start_s >= self.time).then(|| Self {
            time: start_s,
            spindle: spindle_rpm,
            ..self.clone()
        })
    }
    pub fn remaining_mm3(&self) -> f64 {
        self.state.sim.remaining_mm3()
    }

    pub fn center_of_volume(&self) -> Option<[f64; 3]> {
        self.state.sim.center_of_volume()
    }

    /// Extents of the remaining material along the snapshot's model axes.
    pub fn material_extents(&self) -> Option<([f64; 3], [f64; 3])> {
        self.state.sim.material_extents()
    }

    /// [Self::material_extents] of the material inside a box in the same
    /// axes. `None` when the model's rays find no material there.
    pub fn material_extents_in(
        &self,
        min: [f64; 3],
        max: [f64; 3],
    ) -> Option<([f64; 3], [f64; 3])> {
        self.state.sim.material_extents_in(min, max)
    }

    /// Farthest extent of material along the line through `origin`, measured
    /// relative to `origin` along `direction`. A line missing stock has no extent.
    pub fn height_at(&self, origin: Point3, direction: Unit3) -> Result<Option<f64>> {
        self.height(origin, direction)
    }

    /// Identity of the current native stock for planning queries.
    pub fn material_fingerprint(&self) -> [u8; 32] {
        self.state.material_key()
    }

    /// Identity of the lateral cuts available to continuous stock checks.
    pub fn cutting_fingerprint(&self) -> [u8; 32] {
        self.state.sim.cutting_fingerprint()
    }

    /// Use the current material as the initial stock of an independent replay.
    pub fn simulation_transfer(
        &self,
        new_to_previous: chipwise_geom::array::Transform,
    ) -> Option<chipwise_dexel::stock::StockTransfer<'_>> {
        self.state.sim.simulation_transfer(new_to_previous)
    }

    /// Sum the ray and flat replay capacities of this snapshot, counting
    /// each ray's archive even if that allocation is shared.
    pub fn estimated_bytes(&self) -> usize {
        self.state.sim.estimated_bytes()
    }

    /// Visit retained replay allocations by address and estimated size,
    /// excluding derived query views. Return false to stop at an allocation
    /// whose children are already accounted for through another owner.
    pub fn visit_replay_allocations(&self, mut visit: impl FnMut(usize, usize) -> bool) {
        let arc_header = 2 * size_of::<usize>();
        let state_bytes = size_of::<State>() + arc_header + self.state.sim.grid_storage_bytes();
        if visit(Arc::as_ptr(&self.state) as usize, state_bytes) {
            self.state.sim.visit_shared_allocations(&mut visit);
        }
        let mut history = self.history.as_ref();
        while let Some(entry) = history {
            let bytes = size_of::<History>()
                + arc_header
                + entry.record.op.0.capacity()
                + entry.record.collisions.capacity() * size_of::<Collision>();
            if !visit(Arc::as_ptr(entry) as usize, bytes) {
                break;
            }
            history = entry.previous.as_ref();
        }
    }

    /// Attach an engine's material cache to a new native query view.
    /// Dropping the owner disables sharing, even for surviving snapshots.
    pub fn with_section_store(mut self, owner: &Arc<crate::SectionStore>) -> Self {
        self.cache = Arc::new(StockCache {
            sections: Some(NativeSections {
                owner: Arc::downgrade(owner),
                state: Arc::downgrade(&self.state),
            }),
            ..self.fresh_cache()
        });
        self
    }

    fn fresh_cache(&self) -> StockCache {
        StockCache {
            uncut_box: self.cache.uncut_box,
            sections: self.cache.sections.clone(),
            ..StockCache::dexel()
        }
    }

    /// Current boundary mesh and index buffer capacity for this view.
    /// Shared geometry is charged in full. Does not prepare any queries.
    pub fn boundary_buffer_bytes(&self) -> usize {
        match self.cache.clearance.mesh.get() {
            Some(Ok(Some(mesh))) => mesh.buffer_bytes(),
            _ => 0,
        }
    }

    /// Keep this material and history for later clearance queries, without
    /// pinning the source view's boundary. A distance source borrows the
    /// published mesh while it is available, or builds its own on demand.
    pub fn borrowed_boundary_view(&self) -> Self {
        Self {
            cache: Arc::new(StockCache {
                borrowed_mesh: Some(self.cache.borrowed_mesh.clone().unwrap_or_else(|| {
                    ProgramBoundary {
                        mesh: Arc::downgrade(&self.cache.clearance.mesh),
                        state: Arc::downgrade(&self.state),
                    }
                })),
                ..self.fresh_cache()
            }),
            ..self.clone()
        }
    }

    /// Share the stock and history with a fresh cache for derived queries.
    pub fn fresh_query_view(&self) -> Self {
        Self {
            cache: Arc::new(self.fresh_cache()),
            ..self.clone()
        }
    }

    /// Start a fresh query view sharing another view's boundary mesh and scenes.
    /// Returns `None` if the views belong to different immutable snapshots.
    pub fn with_clearance_cache_from(&self, other: &Self) -> Option<Self> {
        Arc::ptr_eq(&self.state, &other.state).then(|| Self {
            cache: Arc::new(StockCache {
                clearance: other.cache.clearance.clone(),
                ..self.fresh_cache()
            }),
            ..self.clone()
        })
    }

    /// Historical occupancy including initial material and all accepted commits.
    pub fn occupied_at(&self, point: Point3, time_s: f64) -> Result<bool> {
        if !point.is_finite() || !time_s.is_finite() || time_s < 0.0 {
            return Err(StockError::InvalidInput("Invalid stock history query"));
        }
        Ok(self.state.sim.contains(point.to_array(), time_s))
    }

    /// Ordered historical occupancy for points at one time.
    pub fn occupied_at_batch(&self, points: &[Point3], time_s: f64) -> Vec<Result<bool>> {
        let invalid = || StockError::InvalidInput("Invalid stock history query");
        if !time_s.is_finite() || time_s < 0.0 {
            return vec![Err(invalid()); points.len()];
        }
        let mut flags = vec![false; points.len()];
        native_point_batches(points, &mut flags, |points, flags| {
            self.state.sim.contains_batch(points, time_s, flags);
        });
        points
            .iter()
            .zip(flags)
            .map(|(point, inside)| {
                if point.is_finite() {
                    Ok(inside)
                } else {
                    Err(invalid())
                }
            })
            .collect()
    }

    pub fn last_commit(&self) -> Option<&CommitRecord> {
        self.history.as_ref().map(|history| &history.record)
    }

    /// Commit history in execution order.
    pub fn history(&self) -> Vec<&CommitRecord> {
        let mut history = Vec::new();
        let mut next = self.history.as_deref();
        while let Some(entry) = next {
            history.push(&entry.record);
            next = entry.previous.as_deref();
        }
        history.reverse();
        history
    }

    /// Replay canonical motion and return a concrete successor with its history.
    pub fn commit(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<Self> {
        self.apply(path, tools, options).map(|(next, _)| next)
    }

    /// Replay the path and locate any stock contacts on its canonical source items.
    pub fn commit_with_contacts(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<(Self, Vec<StockContact>)> {
        self.contacts_after(path, tools, options, None)
    }

    /// [Self::commit_with_contacts], taking from `tiles` each ray tile an
    /// earlier commit cut from the same live material with the same sweeps.
    /// The result is the same bits.
    pub fn commit_with_contacts_reusing(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
        tiles: &CutTiles,
    ) -> Result<(Self, Vec<StockContact>)> {
        self.contacts_after(path, tools, options, Some(tiles))
    }

    /// [Self::commit_with_contacts_reusing], or [Self::commit_with_contacts]
    /// without `tiles`, taking the material from `audited` where that is
    /// this stock cut by exactly the sweeps this commit makes, in order and
    /// in commits that solve each of them as this one would (see
    /// [planning::sweep_prepared_from]), or by its first moves' sweeps,
    /// and then sweeping only the rest. The result is the same: material,
    /// ray histories, record, contacts, clock and fingerprints are this
    /// commit's own. The count is of the sweeps taken instead of swept.
    pub fn commit_with_contacts_from(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
        tiles: Option<&CutTiles>,
        audited: &crate::StockHandoff,
    ) -> Result<(Self, Vec<StockContact>, usize)> {
        let mut adopted = 0;
        let audited = audited
            .get::<Arc<State>>()
            .map(|state| (&state.sim, &mut adopted));
        let (next, contacts) = self.contacts_with(path, tools, options, tiles, audited)?;
        if timing() {
            eprintln!(
                "chipwise-stockview timing: {} audited stock gave {adopted} sweeps",
                path.op.0
            );
        }
        Ok((next, contacts, adopted))
    }

    fn contacts_after(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
        tiles: Option<&CutTiles>,
    ) -> Result<(Self, Vec<StockContact>)> {
        self.contacts_with(path, tools, options, tiles, None)
    }

    fn contacts_with(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
        tiles: Option<&CutTiles>,
        audited: Option<(&PlanningStock, &mut usize)>,
    ) -> Result<(Self, Vec<StockContact>)> {
        let (next, replay) = self.apply_with_replay(path, tools, options, true, tiles, audited)?;
        let mut contacts = Vec::new();
        for hit in &next
            .last_commit()
            .expect("this replay has a record")
            .collisions
        {
            // The simulator returns the 1-based line assigned by Lowering::push.
            // An arc, spline or hole may contribute many lines for one source item.
            let motion = &replay.moves[hit.line - 1];
            let key = (motion.span, motion.item);
            let first = replay.moves.partition_point(|m| (m.span, m.item) < key);
            let end = replay.moves.partition_point(|m| (m.span, m.item) <= key);
            let start = replay.moves[first].pose.t0;
            let duration = replay.moves[end - 1].pose.t1 - start;
            let pose = &motion.pose;
            let along = ((hit.t - pose.t0) / (pose.t1 - pose.t0)).clamp(0.0, 1.0);
            contacts.push(StockContact {
                kind: motion.kind,
                span: motion.span,
                item: motion.item,
                cycle_visit: None,
                fraction: ((hit.t - start) / duration).clamp(0.0, 1.0),
                tip: Point3::from_array(pose.from.tip).lerp(Point3::from_array(pose.to.tip), along),
                component: hit.component,
            });
        }
        Ok((next, contacts))
    }

    /// Replay a candidate once, returning a new snapshot and chronological
    /// engagement queries for the candidate's cutting poses.
    pub fn commit_with_engagement(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
        density: EngagementDensity,
    ) -> Result<(Self, Vec<EngagementSample>)> {
        self.replay_engagement(path, tools, options, density, crate::engagement::along)
    }

    /// Preserve the uniform probes and refine changes in signed contact
    /// down to the target spacing. Matching probes do not prove clearance
    /// between samples. The stock sweep is identical to fixed sampling.
    pub fn commit_with_adaptive_engagement(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
        density: EngagementDensity,
        step_mm: f64,
    ) -> Result<(Self, Vec<EngagementSample>)> {
        let Some(step_mm) = density.adaptive_step(step_mm)? else {
            return self.commit_with_engagement(path, tools, options, density);
        };
        self.replay_engagement(
            path,
            tools,
            options,
            density,
            |sim, blank, moves, profile, density, resolution| {
                crate::engagement::along_adaptive(
                    sim, blank, moves, profile, density, resolution, step_mm,
                )
            },
        )
    }

    /// Query compact engagement samples on the incoming stock's timeline.
    /// Material at a sample is the original blank minus the interior swept
    /// strictly before its time by prior commits and the candidate's prefix.
    /// The local heading accounts for tip motion and axis swing.
    ///
    /// Samples use each lowered cutting move's midpoint, or evenly spaced
    /// subdivision midpoints. `path_step_mm` bounds tip travel plus axis
    /// swing in radians times the sum of the profile's maximum absolute axial
    /// coordinate and maximum radius. Non-cutting moves have no entries,
    /// though their removal still affects later samples.
    /// See [`crate::EngagementSummary`] for units and sampling limits.
    ///
    /// Uses the same temporary replay and validation as
    /// [`Self::commit_with_engagement`]. An empty toolpath is an error. A valid
    /// path without cutting motion returns an empty series.
    pub fn engagement_along(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
        density: EngagementDensity,
    ) -> Result<EngagementSeries> {
        self.replay_engagement(
            path,
            tools,
            options,
            density,
            crate::engagement::along_summary,
        )
        .map(|(_, series)| series)
    }

    fn replay_engagement<T>(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
        density: EngagementDensity,
        measure: impl FnOnce(
            &PlanningStock,
            Option<StockBlank>,
            &[Motion],
            &crate::Profile,
            EngagementDensity,
            f64,
        ) -> Result<T>,
    ) -> Result<(Self, T)> {
        density.validate()?;
        let (next, replay) = self.apply(path, tools, options)?;
        let assembly = tools
            .get(&path.tool)
            .ok_or_else(|| StockError::UnknownTool(path.tool.clone()))?;
        let samples = measure(
            &next.state.sim,
            self.dexel_blank(),
            &replay.moves,
            assembly.profile(),
            density,
            self.pitch() / 2.0_f64.sqrt(),
        )?;
        Ok((next, samples))
    }

    fn box_gap(&self, point: Point3) -> f64 {
        let b = self.state.bounds;
        (b.min - point)
            .max(point - b.max)
            .max(Point3::ZERO)
            .length()
    }

    fn apply(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<(Self, Replay)> {
        // Sweep only the rays the path reaches. The full pass gives the same
        // stock and totals, and costs a pass over every ray of the stock.
        self.apply_with_replay(path, tools, options, true, None, None)
    }

    /// A shoulder whose role differs from its adjacent side must stay
    /// clear. Only replay a prefix if the incoming snapshot cannot prove
    /// this. Each motion must pass before it can contribute any removal.
    fn check_shoulders(
        &self,
        path: &Toolpath,
        assembly: &Assembly,
        poses: &[PoseMove],
        tools: &BTreeMap<u32, Vec<ProfileSlab>>,
        cutting_inset: Option<f64>,
    ) -> Result<()> {
        let shoulders = ambiguous_shoulders(assembly);
        if shoulders.is_empty() {
            return Ok(());
        }
        let blocked = || StockError::UnsupportedProfile {
            tool: path.tool.clone(),
            detail: concat!(
                "A tool shoulder may touch stock and the simulator cannot ",
                "distinguish its cutting role from the adjacent side"
            )
            .into(),
        };
        let mut previous = None;
        let mut first = 0;
        for (index, pose) in poses.iter().enumerate() {
            let clear = |stock: &PlanningStock| {
                shoulders.iter().all(|&(height, radius)| {
                    let bounds = shoulder_bounds(pose, height, radius);
                    stock.excludes_box(bounds.min.to_array(), bounds.max.to_array())
                        || shoulder_plate(pose, height, radius)
                            .is_some_and(|plate| stock.excludes_oriented_box(plate))
                })
            };
            let stock = previous.as_ref().unwrap_or(&self.state.sim);
            if clear(stock) {
                continue;
            }
            if index == first {
                return Err(blocked());
            }
            // Keep this proof private. The authoritative sweep below still
            // replays every move once and reports contacts on original items.
            let prefix = planning::sweep_prepared_with_cutting_inset(
                &poses[first..index],
                shape(self.state.blank),
                tools,
                self.state.settings,
                stock,
                cutting_inset,
            )
            .map_err(StockError::Simulation)?;
            if !prefix.collisions.is_empty() || !clear(&prefix.stock) {
                return Err(blocked());
            }
            previous = Some(prefix.stock);
            first = index;
        }
        Ok(())
    }

    fn apply_with_replay(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
        prepared: bool,
        tiles: Option<&CutTiles>,
        // A stock to take the material from, and how many sweeps it gave.
        audited: Option<(&PlanningStock, &mut usize)>,
    ) -> Result<(Self, Replay)> {
        let op = self.history.as_ref().map_or(0, |h| h.index + 1);
        let assembly = tools
            .get(&path.tool)
            .ok_or_else(|| StockError::UnknownTool(path.tool.clone()))?;
        // The same lever the planner certifies axis interpolation with:
        // only the cutter below the holder removes stock.
        let lever = assembly.reach();
        let replay = timed("lowering", || {
            lower(path, options, self.time, self.spindle, op, lever)
        })?;
        let mut removed_mm3 = 0.0;
        let mut collisions = Vec::new();
        let mut profile_bound_mm = 0.0;
        let mut child_tiles = None;
        let state = if replay.moves.is_empty() {
            self.state.clone()
        } else {
            let (slabs, bound) = timed("profile preparation", || {
                slabs(
                    assembly,
                    // The replay profile has a fixed chord bound. It must
                    // fit the remaining tessellation allowance.
                    (options.budget.share(ToleranceStage::Tessellation)
                        - path.tolerance.used(ToleranceStage::Tessellation))
                    .max(0.0),
                )
            })
            .map_err(|detail| StockError::UnsupportedProfile {
                tool: path.tool.clone(),
                detail,
            })?;
            profile_bound_mm = bound;
            let cutting_inset = (!path.uses_wear_compensation())
                .then(|| replay.chord_bound + bound + options.budget.share(ToleranceStage::Post));
            if self
                .cache
                .plane_tiles
                .as_ref()
                .is_some_and(|charts| charts.has_entries())
            {
                self.state.sim.track_plane_tiles();
            }
            let poses = replay.moves.iter().map(|m| m.pose).collect::<Vec<_>>();
            let slabs = BTreeMap::from([(1, slabs)]);
            self.check_shoulders(path, assembly, &poses, &slabs, cutting_inset)?;
            let result = timed("sweep", || {
                let shape = shape(self.state.blank);
                if let Some((audited, adopted)) = audited {
                    let result = planning::sweep_prepared_from(
                        &poses,
                        shape,
                        &slabs,
                        self.state.settings,
                        &self.state.sim,
                        cutting_inset,
                        tiles,
                        audited,
                    );
                    *adopted = result.as_ref().map_or(0, |result| result.adopted);
                    result
                } else if let Some(tiles) = tiles {
                    planning::sweep_prepared_reusing(
                        &poses,
                        shape,
                        &slabs,
                        self.state.settings,
                        &self.state.sim,
                        cutting_inset,
                        tiles,
                    )
                } else if prepared {
                    planning::sweep_prepared_with_cutting_inset(
                        &poses,
                        shape,
                        &slabs,
                        self.state.settings,
                        &self.state.sim,
                        cutting_inset,
                    )
                } else {
                    planning::sweep_with_cutting_inset(
                        &poses,
                        shape,
                        &slabs,
                        self.state.settings,
                        Some(&self.state.sim),
                        cutting_inset,
                    )
                }
            })
            .map_err(StockError::Simulation)?;
            if let Some((charts, changes)) = self
                .cache
                .plane_tiles
                .as_ref()
                .zip(result.changed_tiles.as_ref())
            {
                child_tiles = Some(charts.successor(changes));
            }
            removed_mm3 = result.removed_mm3;
            collisions = result.collisions;
            Arc::new(State {
                mesh_blank: self.state.mesh_blank,
                blank: self.state.blank,
                bounds: self.state.bounds,
                settings: self.state.settings,
                sim: result.stock,
                material_fingerprint: OnceLock::new(),
                boundary_bounds: OnceLock::new(),
            })
        };
        let history = Some(Arc::new(History {
            previous: self.history.clone(),
            index: op,
            tip_distance_mm: replay.moves.last().map_or(0.0, |m| m.distance_mm[1]),
            record: CommitRecord {
                op: path.op.clone(),
                move_count: replay.moves.len(),
                removed_mm3,
                time_s: [self.time, replay.time],
                collisions,
                chord_bound_mm: replay.chord_bound,
                profile_bound_mm,
            },
        }));
        let next = Self {
            cache: if Arc::ptr_eq(&state, &self.state) {
                self.cache.clone()
            } else {
                Arc::new(StockCache {
                    sections: self.cache.sections.as_ref().map(|source| NativeSections {
                        state: Arc::downgrade(&state),
                        owner: source.owner.clone(),
                    }),
                    plane_tiles: Some(child_tiles.unwrap_or_default()),
                    ..StockCache::default()
                })
            },
            state,
            history,
            time: replay.time,
            spindle: replay.spindle,
        };
        Ok((next, replay))
    }
}

impl DexelStock {
    fn occupancy_with(&self, point: Point3, probe: impl FnOnce() -> bool) -> Occupancy {
        if self.state.bounds.contains_point(point) {
            return Occupancy {
                inside: probe(),
                distance_lower_bound_mm: None,
            };
        }
        let gap = self.box_gap(point);
        Occupancy {
            inside: false,
            distance_lower_bound_mm: gap.is_finite().then_some(gap),
        }
    }
}

fn boundary_mesh(
    result: std::result::Result<chipwise_dexel::stock::StockMesh, chipwise_geom::BoundaryBudget>,
) -> Result<Option<chipwise_geom::TriMesh>> {
    let (vertices, triangles, _) = result.map_err(StockError::BoundaryBudget)?;
    if triangles.is_empty() {
        return Ok(None);
    }
    crate::clearance::mesh(
        vertices
            .into_iter()
            .map(|v| Point3::from_array(v.map(f64::from)))
            .collect(),
        triangles,
    )
    .map(Some)
}

impl StockModel for DexelStock {
    fn bounds(&self) -> Aabb3 {
        self.state.bounds
    }

    fn mesh_within_bounds(&self) -> bool {
        self.state.sim.boundary_within_grid()
    }

    fn extent_along(&self, direction: Unit3) -> Option<[f64; 2]> {
        self.state.sim.material_extent(direction.get().to_array())
    }
    fn pitch(&self) -> f64 {
        self.spacing().into_iter().fold(0.0, f64::max)
    }

    fn native_dimensions(&self) -> Option<[usize; 3]> {
        Some(self.state.sim.sampling_grid().dims)
    }

    fn dexel_blank(&self) -> Option<StockBlank> {
        (!self.state.mesh_blank).then(|| self.blank())
    }

    fn contains(&self, point: Point3) -> bool {
        self.state.sim.contains(point.to_array(), f64::INFINITY)
    }

    fn contains_batch(&self, points: &[Point3], inside: &mut [bool]) {
        native_point_batches(points, inside, |points, inside| {
            self.state.sim.contains_batch(points, f64::INFINITY, inside);
        });
    }

    fn occupancy(&self, point: Point3) -> Occupancy {
        self.occupancy_with(point, || self.contains(point))
    }

    fn occupancy_batch(&self, points: &[Point3]) -> Vec<Result<Occupancy>> {
        let mut output = Vec::with_capacity(points.len());
        let mut inside = [false; 64];
        for packet in points.chunks(64) {
            let inside = &mut inside[..packet.len()];
            self.contains_batch(packet, inside);
            output.extend(packet.iter().zip(inside).map(|(&point, &mut inside)| {
                checked_occupancy(point, || self.occupancy_with(point, || inside))
            }));
        }
        output
    }

    fn height(&self, point: Point3, axis: Unit3) -> Result<Option<f64>> {
        self.state
            .sim
            .height(point.to_array(), axis.get().to_array())
            .map_err(StockError::Simulation)
    }

    fn has_material_above(&self, point: Point3, axis: Unit3) -> Result<bool> {
        self.state
            .sim
            .has_material_above(point.to_array(), axis.get().to_array())
            .map_err(StockError::Simulation)
    }

    fn floor_cleared(&self, point: Point3, up: Unit3, height: f64) -> bool {
        self.cache
            .cutting_history
            .get_or_init(|| self.state.sim.cutting_replay())
            .covers_column(point.to_array(), up.get().to_array(), height)
    }

    fn hull_cleared(&self, corners: &[Point3; 8]) -> bool {
        self.cache
            .cutting_history
            .get_or_init(|| self.state.sim.cutting_replay())
            .covers_hull(&corners.map(|corner| corner.to_array()))
    }

    fn empty_section_above(
        &self,
        frame: &crate::PlaneFrame,
        domain: chipwise_geom::Aabb2,
        samples: usize,
    ) -> bool {
        read_tiles::plane_bounds(frame, domain).is_some_and(|(bounds, axis, sign)| {
            self.state.sim.empty_columns_above(
                axis,
                sign,
                bounds.min.to_array(),
                bounds.max.to_array(),
                samples,
            )
        })
    }

    fn is_empty(&self) -> bool {
        self.state.sim.is_empty()
    }

    fn probe_native(&self, region: &Region, tolerance: f64) -> ProbeResult {
        use planning::CutterColumnVerdict;
        let sim = &self.state.sim;
        match *region {
            Region::Box(bounds) => ProbeResult::certificate(
                sim.excludes_box(bounds.min.to_array(), bounds.max.to_array()),
            ),
            Region::CutHistoryBox(bounds) => ProbeResult::certificate(
                self.cache
                    .cutting_history
                    .get_or_init(|| sim.cutting_replay())
                    .covers_box(bounds.min.to_array(), bounds.max.to_array()),
            ),
            Region::Cylinder { start, end, radius } => ProbeResult::certificate(
                sim.excludes_axial_cylinder(start.to_array(), end.to_array(), radius),
            ),
            Region::FlatCutterSweep {
                from,
                to,
                axis,
                radius,
                flute,
            } => {
                let audit = sim.audit_flat_cutter(planning::FlatCutterSweep {
                    from: from.to_array(),
                    to: to.to_array(),
                    axis: axis.get().to_array(),
                    radius_mm: radius,
                    flute_mm: flute,
                    tolerance_mm: tolerance,
                });
                let presence = match audit.verdict {
                    CutterColumnVerdict::Clear => Presence::Clear,
                    CutterColumnVerdict::Unresolved => Presence::Unknown,
                    CutterColumnVerdict::Contact {
                        point,
                        depth_mm,
                        fraction,
                    } => Presence::Material {
                        witness: Point3::from_array(point),
                        depth_mm,
                        fraction: Some(fraction),
                    },
                };
                ProbeResult {
                    presence,
                    columns_tested: audit.columns_tested,
                }
            }
        }
    }

    fn cache(&self) -> Option<&StockCache> {
        debug_assert!(
            self.cache
                .sections
                .as_ref()
                .is_none_or(|source| source.state.as_ptr() == Arc::as_ptr(&self.state))
        );
        Some(&self.cache)
    }

    fn shared(&self) -> Option<SharedStock> {
        // Clearance only queries the final material. Keep the state but no
        // back-reference to the cache that owns a prepared scene.
        Some(SharedStock::new(Self {
            state: self.state.clone(),
            cache: Arc::new(self.fresh_cache()),
            history: None,
            time: self.time,
            spindle: self.spindle,
        }))
    }

    fn mesh(&self) -> Result<Option<chipwise_geom::TriMesh>> {
        timed("boundary mesh", || boundary_mesh(self.state.sim.mesh()))
    }

    fn mesh_until(
        &self,
        canceled: &std::sync::atomic::AtomicBool,
    ) -> ControlFlow<(), Result<Option<chipwise_geom::TriMesh>>> {
        timed("boundary mesh", || {
            let Some(result) = self.state.sim.mesh_until(canceled) else {
                return ControlFlow::Break(());
            };
            let answer = boundary_mesh(result);
            if canceled.load(std::sync::atomic::Ordering::Relaxed) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(answer)
            }
        })
    }

    fn commit(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<Arc<dyn crate::StockView>> {
        DexelStock::commit(self, path, tools, options)
            .map(|next| Arc::new(next) as Arc<dyn crate::StockView>)
    }

    fn commit_prepared(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<Arc<dyn crate::StockView>> {
        self.apply_with_replay(path, tools, options, true, None, None)
            .map(|(next, _)| Arc::new(next) as Arc<dyn crate::StockView>)
    }

    fn last_commit(&self) -> Option<&CommitRecord> {
        DexelStock::last_commit(self)
    }

    fn handoff(&self) -> Option<crate::StockHandoff> {
        // The material and its history; a commit reads nothing else of it.
        Some(crate::StockHandoff::new(self.state.clone()))
    }
}

fn shape(blank: StockBlank) -> StockShape {
    match blank {
        StockBlank::Box(bounds) => StockShape::Box {
            min: bounds.min.to_array(),
            max: bounds.max.to_array(),
        },
        StockBlank::Cylinder { start, end, radius } => StockShape::Cylinder {
            start: start.to_array(),
            end: end.to_array(),
            radius,
        },
    }
}

pub(crate) struct Motion {
    pub distance_mm: [f64; 2],
    pub pose: PoseMove,
    pub ends: [Pose; 2],
    pub kind: MoveKind,
    pub span: usize,
    pub item: usize,
}

/// One timed straight move of a lowered toolpath. The tip moves on a line
/// and the axis follows the shortest arc between its ends.
#[derive(Clone, Copy, Debug)]
pub struct LoweredMove {
    pub from: Pose,
    pub to: Pose,
    pub kind: MoveKind,
    /// The source span of the toolpath, and the item within it.
    pub span: usize,
    pub item: usize,
    /// False for a withdrawal that retraces a move already swept.
    pub sweeps: bool,
    /// Start and end on the stock's clock, in seconds.
    pub time_s: [f64; 2],
}

/// A toolpath as the stock replays it.
#[derive(Clone, Debug)]
pub struct Lowered {
    pub moves: Vec<LoweredMove>,
    /// The clock after the last move and any dwell.
    pub end_s: f64,
    /// The spindle speed in force at the end.
    pub spindle_rpm: Option<f64>,
    /// The largest chord error spent on arcs and splines, in millimetres.
    pub chord_bound_mm: f64,
}

impl Lowered {
    /// Place collisions on the toolpath's own items, as
    /// [crate::StockSnapshot::commit_with_contacts] reports them. A
    /// collision's `line` is the one-based index of the move it happened on
    /// and its `t` a time within that move, on the stock's clock.
    ///
    /// Panics when a collision names a line that is not one of these moves.
    pub fn contacts(&self, collisions: &[Collision]) -> Vec<StockContact> {
        collisions
            .iter()
            .map(|hit| {
                let motion = &self.moves[hit.line - 1];
                // An arc, spline or hole may contribute many moves for one item.
                let key = (motion.span, motion.item);
                let first = self.moves.partition_point(|m| (m.span, m.item) < key);
                let end = self.moves.partition_point(|m| (m.span, m.item) <= key);
                let start = self.moves[first].time_s[0];
                let duration = self.moves[end - 1].time_s[1] - start;
                let [t0, t1] = motion.time_s;
                let along = ((hit.t - t0) / (t1 - t0)).clamp(0.0, 1.0);
                StockContact {
                    kind: motion.kind,
                    span: motion.span,
                    item: motion.item,
                    cycle_visit: None,
                    fraction: ((hit.t - start) / duration).clamp(0.0, 1.0),
                    tip: motion.from.tip.lerp(motion.to.tip, along),
                    component: hit.component,
                }
            })
            .collect()
    }
}

/// Validate a toolpath and lower it to timed straight moves, as
/// [crate::DexelStock] does before it sweeps them. A model's
/// [crate::StockModel::commit] starts here.
///
/// `start_s` and `spindle_rpm` carry the clock and spindle state from the
/// snapshot being cut. `axis_lever` is the tool's reach, used to bound the
/// motion of a changing axis.
pub fn lowered(
    path: &Toolpath,
    options: CommitOptions,
    start_s: f64,
    spindle_rpm: Option<f64>,
    axis_lever: f64,
) -> Result<Lowered> {
    let replay = lower(path, options, start_s, spindle_rpm, 0, axis_lever)?;
    Ok(Lowered {
        moves: replay
            .moves
            .iter()
            .map(|motion| LoweredMove {
                from: motion.ends[0],
                to: motion.ends[1],
                kind: motion.kind,
                span: motion.span,
                item: motion.item,
                sweeps: motion.pose.tool.is_some(),
                time_s: [motion.pose.t0, motion.pose.t1],
            })
            .collect(),
        end_s: replay.time,
        spindle_rpm: replay.spindle,
        chord_bound_mm: replay.chord_bound,
    })
}

struct Replay {
    time: f64,
    spindle: Option<f64>,
    moves: Vec<Motion>,
    chord_bound: f64,
}

const MAX_MOVES: usize = 2_000_000;

fn replay_share(path: &Toolpath, options: CommitOptions, stage: ToleranceStage) -> f64 {
    let share = options.budget.share(stage);
    (share * 0.25).min((share - path.tolerance.used(stage)).max(0.0))
}

fn lower(
    path: &Toolpath,
    options: CommitOptions,
    start: f64,
    spindle: Option<f64>,
    op: usize,
    axis_lever: f64,
) -> Result<Replay> {
    positive(
        options.rapid_mm_min,
        "Rapid rate must be positive and finite",
    )?;
    positive(
        options.rotation_deg_min,
        "Rotation rate must be positive and finite",
    )?;
    if let Some(rpm) = options.spindle_rpm {
        positive(rpm, "Spindle RPM must be positive and finite")?;
    }
    path.validate(&ValidateOptions {
        budget: options.budget,
        axis_lever,
        ..ValidateOptions::default()
    })
    .map_err(StockError::Toolpath)?;
    let mut replay = Replay {
        time: start,
        spindle: options.spindle_rpm.or(spindle),
        moves: Vec::new(),
        chord_bound: 0.0,
    };
    let chord = replay_share(path, options, ToleranceStage::Fitting);
    for (span_index, span) in path.spans.iter().enumerate() {
        let items = |index| Lowering {
            options,
            op,
            span: span_index,
            item: index,
            sweep_tool: Some(1),
        };
        match span {
            Span::ConstantAxis { axis, moves } => {
                for (index, m) in moves.iter().enumerate() {
                    let count = m.curve.segments_for_chord_error(chord);
                    if count == 0 || count > MAX_MOVES - replay.moves.len() {
                        return Err(StockError::LimitExceeded(
                            "Arc or helix exceeds the stock motion budget",
                        ));
                    }
                    if m.curve.radius().is_some() {
                        replay.chord_bound = chord;
                    }
                    let length = m.curve.length() / count as f64;
                    let mut from = m.curve.start();
                    for i in 1..=count {
                        let to = if i == count {
                            m.curve.end()
                        } else {
                            m.curve.point_at(length * i as f64)
                        };
                        items(index).push(
                            &mut replay,
                            [fixed(from, *axis), fixed(to, *axis)],
                            m.kind,
                            m.feed,
                            length,
                        )?;
                        from = to;
                    }
                }
            }
            Span::Simultaneous { samples, .. } => {
                for (index, pair) in samples.windows(2).enumerate() {
                    let [from, to] = [
                        fixed(pair[0].tip, pair[0].axis),
                        fixed(pair[1].tip, pair[1].axis),
                    ];
                    items(index + 1).push(
                        &mut replay,
                        [from, to],
                        pair[1].kind,
                        pair[1].feed,
                        from.tip.distance(to.tip),
                    )?;
                }
            }
            Span::Spline {
                axis,
                curve,
                kind,
                feed,
                ..
            } => {
                let polyline = curve
                    .linearize(chord)
                    .map_err(|error| StockError::Geometry(error.to_string()))?;
                replay.chord_bound = replay.chord_bound.max(polyline.deviation_mm);
                for pair in polyline.points.windows(2) {
                    let [from, to] = [pair[0], pair[1]];
                    items(0).push(
                        &mut replay,
                        [fixed(from, *axis), fixed(to, *axis)],
                        *kind,
                        *feed,
                        from.distance(to),
                    )?;
                }
            }
            Span::Cycle { axis, cycle, holes } => {
                let mut previous: Option<Point3> = None;
                for (index, hole) in holes.iter().enumerate() {
                    let command = items(index);
                    let bottom = hole.top - axis.get() * hole.depth;
                    let returned = hole.top + axis.get() * hole.retract;
                    if let Some(from) = previous.filter(|p| *p != returned) {
                        command.push(
                            &mut replay,
                            [fixed(from, *axis), fixed(returned, *axis)],
                            MoveKind::Rapid,
                            Feed::Rapid,
                            from.distance(returned),
                        )?;
                    }
                    if hole.retract > 0.0 {
                        command.push(
                            &mut replay,
                            [fixed(returned, *axis), fixed(hole.top, *axis)],
                            MoveKind::Rapid,
                            Feed::Rapid,
                            hole.retract,
                        )?;
                    }
                    command.push(
                        &mut replay,
                        [fixed(hole.top, *axis), fixed(bottom, *axis)],
                        MoveKind::Plunge,
                        cycle.feed,
                        hole.depth,
                    )?;
                    replay.time += cycle.dwell_s.unwrap_or_default();
                    // A straight cycle withdrawal retraces the plunge and
                    // the rapid approach at exactly the same tool axis.
                    // Their swept material and collisions are already
                    // recorded. Keep the timed leg without re-intersecting
                    // tangent rays in the reverse direction.
                    let withdrawal = Lowering {
                        sweep_tool: (cycle.kind == CycleKind::FineBore).then_some(1),
                        ..command
                    };
                    withdrawal.push(
                        &mut replay,
                        [fixed(bottom, *axis), fixed(returned, *axis)],
                        MoveKind::Retract,
                        Feed::Rapid,
                        hole.depth + hole.retract,
                    )?;
                    previous = Some(returned);
                }
            }
            Span::Reposition { from, to, via, .. } => {
                // This requests clearance, not a straight cut across two
                // endpoints. Use the same part-frame route as fixture replay.
                // Its straight legs are constructed in air, not fitted cuts.
                let sampling = options.budget.share(ToleranceStage::Fitting) * 0.25;
                let legs = via
                    .replay_legs(*from, *to, sampling, MAX_MOVES - replay.moves.len())
                    .map_err(|e| match e {
                        chipwise_toolpath::clearance::RouteError::Geometry(reason) => {
                            StockError::InvalidInput(reason)
                        }
                        chipwise_toolpath::clearance::RouteError::Budget => {
                            StockError::LimitExceeded(e.message())
                        }
                    })?;
                for leg in legs {
                    items(leg.item).push(
                        &mut replay,
                        [leg.from, leg.to],
                        leg.kind,
                        Feed::Rapid,
                        leg.from.tip.distance(leg.to.tip),
                    )?;
                }
            }
            Span::Event(event) => match event {
                MachineEvent::Spindle { rpm, .. } => replay.spindle = Some(*rpm),
                MachineEvent::SpindleStop => replay.spindle = None,
                MachineEvent::Dwell { seconds } => replay.time += seconds,
                _ => {}
            },
        }
        if !replay.time.is_finite() {
            return Err(StockError::InvalidInput("Stock timeline overflow"));
        }
    }
    Ok(replay)
}

fn fixed(tip: Point3, axis: Unit3) -> Pose {
    Pose { tip, axis }
}

#[derive(Clone, Copy)]
struct Lowering {
    options: CommitOptions,
    op: usize,
    span: usize,
    item: usize,
    sweep_tool: Option<u32>,
}

impl Lowering {
    fn push(
        self,
        replay: &mut Replay,
        [from, to]: [Pose; 2],
        kind: MoveKind,
        feed: Feed,
        length: f64,
    ) -> Result<()> {
        if replay.moves.len() >= MAX_MOVES {
            return Err(StockError::LimitExceeded("Stock motion budget exceeded"));
        }
        let speed = match feed {
            Feed::Rapid => self.options.rapid_mm_min,
            Feed::PerMinute(rate) => rate,
            Feed::PerRevolution(rate) => {
                rate * replay.spindle.ok_or(StockError::MissingSpindleSpeed)?
            }
        };
        positive(speed, "Stock motion feed is not representable")?;
        let angular = if length == 0.0 {
            from.axis.angle_to(&to.axis).to_degrees() / self.options.rotation_deg_min
        } else {
            0.0
        };
        let duration = 60.0 * (length / speed).max(angular);
        let mut end = replay.time + duration;
        if duration > 0.0 && end == replay.time {
            // A positive interval shorter than half an ulp of the elapsed time
            // still has to order this move after the one before it.
            end = replay.time.next_up();
        }
        if !end.is_finite() || end <= replay.time || !from.tip.is_finite() || !to.tip.is_finite() {
            return Err(StockError::InvalidInput(
                "Stock move or duration is not representable",
            ));
        }
        let as_sim = |pose: Pose| chipwise_geom::array::Pose {
            tip: pose.tip.to_array(),
            axis: pose.axis.get().to_array(),
        };
        let start_mm = replay.moves.last().map_or(0.0, |m| m.distance_mm[1]);
        replay.moves.push(Motion {
            distance_mm: [start_mm, start_mm + length],
            ends: [from, to],
            kind,
            span: self.span,
            item: self.item,
            pose: PoseMove {
                from: as_sim(from),
                to: as_sim(to),
                rapid: !kind.is_cutting(),
                tool: self.sweep_tool,
                op: Some(self.op),
                line: replay.moves.len() + 1,
                t0: replay.time,
                t1: end,
            },
        });
        replay.time = end;
        Ok(())
    }
}

fn ambiguous_shoulders(assembly: &Assembly) -> Vec<(f64, f64)> {
    let mut shoulders = Vec::new();
    let segments = assembly.profile().segments();
    for (i, disc) in segments.iter().enumerate() {
        let start = disc.start();
        let end = disc.end();
        if start.z != end.z {
            continue;
        }
        let side = if start.r < end.r {
            segments[i + 1..].iter().find(|s| s.start().z < s.end().z)
        } else {
            segments[..i].iter().rev().find(|s| s.start().z < s.end().z)
        };
        if side.is_none_or(|s| s.role() != disc.role()) {
            shoulders.push((start.z, start.r.max(end.r)));
        }
    }
    shoulders
}

fn slabs(
    assembly: &Assembly,
    tolerance: f64,
) -> std::result::Result<(Vec<ProfileSlab>, f64), String> {
    let (slabs, bound) = RevolvedTool::from(assembly)
        .slabs_with_bound()
        .map_err(|error| error.to_string())?;
    if bound > tolerance {
        return Err("Meridian arc exceeds the simulator profile budget".into());
    }
    Ok((slabs, bound))
}

/// The swept shoulder disc of a move with a fixed tool axis, as a thin box
/// square to the tool: the disc's travel across the axis by its diameter,
/// and its travel along the axis thick. `None` for a changing axis.
fn shoulder_plate(movement: &PoseMove, height: f64, radius: f64) -> Option<OrientedBox> {
    if movement.from.axis != movement.to.axis {
        return None;
    }
    let axis = Point3::from_array(movement.from.axis);
    let from = Point3::from_array(movement.from.tip);
    let travel = Point3::from_array(movement.to.tip) - from;
    let along = travel.dot(axis);
    let across = travel - axis * along;
    let side = if across.length() > 1e-9 {
        across.normalize()
    } else {
        axis.any_orthonormal_vector()
    };
    // Square the side to the axis again: the axis is a unit vector only to
    // rounding, and the box must be orthonormal.
    let other = axis.cross(side).normalize();
    let side = other.cross(axis).normalize();
    Some(OrientedBox {
        center: (from + travel / 2.0 + axis * height).to_array(),
        axes: [side.to_array(), other.to_array(), axis.to_array()],
        half: [
            across.length() / 2.0 + radius,
            radius,
            along.abs() / 2.0 + 1e-9,
        ],
    })
}

// A radial face with a different role from its supporting slab can be
// omitted only when it cannot touch stock at the start of each replay move.
fn shoulder_bounds(movement: &PoseMove, height: f64, radius: f64) -> Aabb3 {
    let from = Point3::from_array(movement.from.tip);
    let to = Point3::from_array(movement.to.tip);
    let (offset, extent) = if movement.from.axis == movement.to.axis {
        let axis = Point3::from_array(movement.from.axis);
        (
            axis * height,
            (Point3::ONE - axis * axis).max(Point3::ZERO).sqrt() * radius,
        )
    } else {
        (Point3::ZERO, Point3::splat(height.hypot(radius)))
    };
    let pad = Point3::splat(1e-9);
    Aabb3 {
        min: from.min(to) + offset - extent - pad,
        max: from.max(to) + offset + extent + pad,
    }
}

#[cfg(test)]
mod tests {
    use super::{CommitOptions, DexelStock, EngagementDensity, StockBlank, StockModel};
    use crate::fixtures::*;
    use chipwise_geom::{Point3, Unit3};
    use rayon::ThreadPoolBuilder;
    use std::{hint::black_box, process::Command, time::Instant};

    #[test]
    fn uncut_box_sections_match_dense_sampling_at_edges_and_through_clips() {
        use crate::{PlaneFrame, StockCache, StockError, StockView};
        use chipwise_geom::glam::DQuat;
        use std::sync::Arc;
        let blank = DexelStock::new(
            StockBlank::Box(bounds(p(-3.4, -2.8, -1.), p(3.2, 4.7, 2.))),
            settings(0.31),
        )
        .unwrap()
        .fresh_query_view();
        let dense = DexelStock {
            cache: Arc::new(StockCache::default()),
            ..blank.clone()
        };
        for rotation in [
            DQuat::IDENTITY,
            DQuat::from_xyzw(1., 0., 0., 0.),
            DQuat::from_xyzw(0., 1., 0., 0.),
            DQuat::from_xyzw(0., 0., 1., 0.),
        ] {
            for z in [
                -1.0_f64,
                (-1.0_f64).next_up(),
                -0.9,
                0.,
                1.9,
                2.0_f64.next_down(),
                2.,
            ] {
                let frame =
                    PlaneFrame::from_rotation_translation(rotation, p(0.2, -0.45, z)).unwrap();
                for window in [
                    None,
                    Some(rect(q(-4., -1.23), q(2.15, 3.21))),
                    Some(rect(q(0.1, -0.1), q(0.11, 0.02))),
                    Some(rect(q(-0.7, -1.), q(-0.68, 1.))),
                ] {
                    let read = |stock: &DexelStock| {
                        let slice = stock.section(&frame, window, 0.22).unwrap();
                        let above = stock.section_above(&frame, window, 0.22).unwrap();
                        let near = stock.section_near(&frame, window, 0.22, 0.15).unwrap();
                        serde_json::to_vec(&(slice.as_ref(), above.as_ref(), near.as_ref()))
                            .unwrap()
                    };
                    assert_eq!(read(&blank), read(&dense), "{frame:?} {window:?}");
                }
            }
        }
        assert!(!blank.cache.plane_tiles.as_ref().unwrap().has_entries());
        assert!(matches!(
            blank.section(&xy(0.), None, 0.0001),
            Err(StockError::LimitExceeded(_))
        ));
        let tilt = plane(p(0., 0., 1.93), Unit3::X, axis(p(0., 1., 0.2)));
        assert_eq!(
            blank.section(&tilt, None, 0.2).unwrap(),
            dense.section(&tilt, None, 0.2).unwrap()
        );
        let slot = path(
            "slot",
            "flat",
            vec![lines(Unit3::Z, &[p(-3., 0., 0.5), p(3., 0., 0.5)])],
        );
        let cut = commit(&blank, &slot, &table(&[("flat", flat(0.65, 4.))])).fresh_query_view();
        assert!(!cut.cache.uncut_box);
        let read = |stock: &DexelStock| stock.section(&xy(1.), None, 0.22).unwrap();
        assert_ne!(read(&blank), read(&cut));
        assert_eq!(
            read(&cut),
            read(&DexelStock {
                cache: Arc::new(StockCache::default()),
                ..cut.clone()
            })
        );
    }

    #[test]
    fn inherited_plane_samples_match_fresh_queries_across_local_cuts() {
        use crate::{StockCache, StockView, measure};
        use std::sync::Arc;

        let blank = DexelStock::new(
            StockBlank::Box(bounds(Point3::ZERO, p(18., 18., 5.))),
            settings(0.2),
        )
        .unwrap();
        let tools = table(&[("flat", flat(0.65, 4.))]);
        let domain = rect(q(-0.125, 0.125), q(18.125, 17.875));
        let frame = xy(3.25);
        let read = |stock: &DexelStock| {
            let bitmap = measure::section_raster(stock, &frame, domain, 0.14).unwrap();
            let plane = stock.section(&frame, Some(domain), 0.14).unwrap();
            let above = stock.section_above(&frame, Some(domain), 0.14).unwrap();
            serde_json::to_vec(&(bitmap.as_ref(), plane.as_ref(), above.as_ref())).unwrap()
        };
        let initial = read(&blank);
        let mut states = vec![blank.clone()];
        let mut rolled = 0u32;
        let mut inherited = 0;
        for i in 0usize..8 {
            let parent = &states[if i % 3 == 1 { 0 } else { states.len() - 1 }];
            rolled = rolled.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let x = 1.0 + f64::from((rolled >> 8) % 12);
            let y = 1.0 + f64::from((rolled >> 16) % 16);
            let path = path(
                "slot",
                "flat",
                vec![lines(Unit3::Z, &[p(x, y, 2.625), p(x + 3.125, y, 2.625)])],
            );
            let next = commit(parent, &path, &tools);
            inherited += usize::from(next.cache.plane_tiles.as_ref().unwrap().has_entries());
            let reference = DexelStock {
                cache: Arc::new(StockCache::default()),
                ..next.clone()
            };
            let answer = read(&next);
            assert_eq!(answer, read(&reference), "commit {i}");
            assert_ne!(
                answer, initial,
                "each branch contains at least one visible slot"
            );
            states.push(next);
        }
        assert!(
            inherited >= 4,
            "{inherited} successors shared plane samples"
        );
        assert_eq!(read(&states[0]), initial);
    }

    #[test]
    #[ignore = "release timing of fine-chord engagement without dexel replay"]
    fn fine_chord_sampling_only() {
        ThreadPoolBuilder::new().num_threads(4).build().unwrap().install(|| {
            let stock = DexelStock::new(
                StockBlank::Box(bounds(p(-14.0,-14.0,-3.0),p(14.0,14.0,1.0))),
                settings(0.2),
            ).unwrap();
            let nodes: Vec<_> = (0..=600).map(|i| {
                let (sin,cos) = (4.0 * f64::from(i)/600.0).sin_cos();
                Point3::new(6.0*cos,6.0*sin,0.0)
            }).collect();
            let tool = flat(2.0,6.0);
            let tools = table(&[("t",tool.clone())]);
            let job = path("fine slot", "t", vec![lines(Unit3::Z,&nodes)]);
            let (cut,replay) = stock.apply(&job,&tools,CommitOptions::default()).unwrap();
            let load = || {
                if let Ok(output) = Command::new("uptime").output() {
                    println!("{}",String::from_utf8_lossy(&output.stdout).trim());
                }
            };
            load();
            let mut micros = [0.0;7];
            for value in &mut micros {
                let start = Instant::now();
                let samples = crate::engagement::along(
                    &cut.state.sim, cut.dexel_blank(), &replay.moves, tool.profile(),
                    EngagementDensity {angular_samples:144,axial_step_mm:1.0,path_step_mm:None},
                    cut.pitch() / 2.0_f64.sqrt(),
                ).unwrap();
                *value = start.elapsed().as_secs_f64()*1e6/samples.len() as f64;
                black_box(samples);
            }
            micros.sort_unstable_by(f64::total_cmp);
            println!("fine chords h=.20 indexed sampling only: {:.3} µs/pose median, {:.3}–{:.3} range", micros[3], micros[0], micros[6]);
            load();
        });
    }
}
