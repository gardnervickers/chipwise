//! Per-job revisions, immutable published plans, and background work.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, UNIX_EPOCH},
};

use axum::http::StatusCode;
use chipwise::replay::StockInspector;
use chipwise_cam::{
    CancellationToken, Part, PlanBuilt, PlanProgress, Planned, Planner, engine::NextRegistry,
};
use chipwise_camcheck::gate::Gate;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, broadcast, oneshot, watch};
use tokio::task::JoinError;
use uuid::Uuid;

use crate::{
    ApiError, MAX_STEP_BYTES, check_filename,
    draft::Draft,
    event_log::EventLog,
    output, part_cache,
    plan_cache::{OperationPaths, OrderedInputs, PlanCache, PlanKeys, PreparedInput},
    plan_queue::{PlanQueue, Turn},
    presentation,
    simulation::Simulations,
    write_atomic,
};

mod in_flight;

const RETAINED_PARTS: usize = 8;

fn part_key(sha: &str, product: Option<usize>, mesh_limit: Option<f64>) -> String {
    let stem = product.map_or_else(|| sha.to_owned(), |product| format!("{sha}.{product}"));
    match mesh_limit {
        Some(limit) => format!("{stem}.mesh-{:016x}", limit.to_bits()),
        None => stem,
    }
}
/// Idle jobs kept in memory when they can be reopened from the workspace.
const RETAINED_JOBS: usize = 8;
const RETAINED_HISTORY: usize = 48;
const RETAINED_EVENTS: usize = 32;
/// How long a plan that replaced a running one waits for another edit.
const EDIT_SETTLE: Duration = Duration::from_millis(150);
const RETAINED_POSTS: usize = 8;
const RETAINED_SIMULATION_JOBS: usize = 2;
/// Operation previews kept in memory: a tab that was closed leaves its
/// preview behind, and nothing can reopen a preview once it is dropped.
const RETAINED_PREVIEWS: usize = 4;
/// How long a preview nothing has read or edited is kept.
const PREVIEW_IDLE: Duration = Duration::from_secs(30 * 60);

pub(crate) fn log_timing(rev: u64, stage: impl std::fmt::Display, started: Instant) {
    if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
        eprintln!(
            "chipwise-cam server timing: revision {rev} {stage} {:.3} ms",
            started.elapsed().as_secs_f64() * 1000.
        );
    }
}

pub(crate) struct App {
    registry: Option<NextRegistry>,
    reuse_plans: bool,
    workspace: Option<PathBuf>,
    plan_cache: Option<PlanCache>,
    operation_paths: Option<Arc<OperationPaths>>,
    jobs: Mutex<HashMap<String, Arc<Session>>>,
    parts: Mutex<VecDeque<(String, Analyzed)>>,
    analyzers: Arc<Semaphore>,
    planners: Arc<PlanQueue>,
    verifiers: Arc<Semaphore>,
    /// What replays have worked out, kept for the life of the process and
    /// shared by every job: each answer is keyed by what was asked.
    pub(crate) replay_memo: Arc<chipwise::replay::ReplayMemo>,
    /// Playback work has its own lane, so the view never queues behind a
    /// verification that holds the verifier.
    players: Arc<Semaphore>,
    inspections: Arc<Semaphore>,
    retained_inspection: Arc<Mutex<RetainedInspection>>,
    simulations: Arc<Mutex<SimulationCache>>,
    pub(crate) event_log: Option<Arc<EventLog>>,
}

type SimulationKey = (String, u64);
pub(crate) type OperationPreviewGates = OnceLock<Result<Vec<Gate>, String>>;

#[derive(Default)]
struct SimulationCache {
    // A request keeps its work reachable even if another job evicts the
    // corresponding entry from the completed-results cache.
    active: HashMap<SimulationKey, Weak<Simulations>>,
    retained: VecDeque<(SimulationKey, Weak<Planned>, Arc<Simulations>)>,
    /// Job revisions an open preview goes back to when it is discarded,
    /// with how many previews do. Their replays are kept beyond the bound.
    pinned: HashMap<SimulationKey, usize>,
}

impl SimulationCache {
    /// Every pinned entry, and the newest others within the bound.
    fn trim(&mut self) {
        let mut kept = 0;
        let pinned = &self.pinned;
        self.retained.retain(|(key, _, _)| {
            if pinned.contains_key(key) {
                return true;
            }
            kept += 1;
            kept <= RETAINED_SIMULATION_JOBS
        });
        self.active.retain(|_, entry| entry.strong_count() != 0);
    }

    /// Make `key`'s replays the newest, if they are kept.
    fn touch(&mut self, key: &SimulationKey) {
        if let Some(index) = self
            .retained
            .iter()
            .position(|(cached, _, _)| cached == key)
        {
            let entry = self.retained.remove(index).expect("retained entry");
            self.retained.push_front(entry);
        }
    }
}

/// Keeps a job revision's replays while a preview of it is open, so
/// discarding the preview shows the job again without replaying it.
struct ReplayPin {
    cache: Arc<Mutex<SimulationCache>>,
    key: SimulationKey,
}

impl Drop for ReplayPin {
    fn drop(&mut self) {
        let Ok(mut cache) = self.cache.lock() else {
            return;
        };
        if let Some(count) = cache.pinned.get_mut(&self.key) {
            *count -= 1;
            if *count == 0 {
                cache.pinned.remove(&self.key);
            }
        }
        cache.trim();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VerificationStatus {
    Pending,
    Finished,
    Superseded,
}

#[derive(Clone)]
pub(crate) struct VerificationRun {
    id: Uuid,
    canceled: Arc<AtomicBool>,
    status: watch::Sender<VerificationStatus>,
}

impl Default for VerificationRun {
    fn default() -> Self {
        Self {
            canceled: Arc::default(),
            id: Uuid::new_v4(),
            status: watch::channel(VerificationStatus::Pending).0,
        }
    }
}

impl VerificationRun {
    pub(crate) fn id(&self) -> Uuid {
        self.id
    }

    pub(crate) fn is_current(&self) -> bool {
        !self.canceled.load(Ordering::Relaxed)
    }

    fn supersede(&self) {
        self.canceled.store(true, Ordering::Relaxed);
        self.status.send_replace(VerificationStatus::Superseded);
    }

    async fn superseded(&self) {
        let mut status = self.status.subscribe();
        let _ = status
            .wait_for(|status| *status == VerificationStatus::Superseded)
            .await;
    }

    #[cfg(test)]
    pub(crate) async fn wait_for_report(&self) {
        let mut status = self.status.subscribe();
        let _ = status
            .wait_for(|status| *status != VerificationStatus::Pending)
            .await;
    }
}

#[derive(Default)]
pub(crate) struct RetainedInspection {
    scope: Option<(String, u64, Uuid, [u8; 32])>,
    inspector: StockInspector,
}

impl RetainedInspection {
    pub(crate) fn for_cursor(
        &mut self,
        job: String,
        rev: u64,
        run: Uuid,
        cursor: [u8; 32],
    ) -> &mut StockInspector {
        let scope = (job, rev, run, cursor);
        if self.scope.as_ref() != Some(&scope) {
            self.inspector = StockInspector::default();
            self.scope = Some(scope);
        }
        &mut self.inspector
    }
}

#[derive(Default)]
struct InspectionCancel(Arc<AtomicBool>);

impl Drop for InspectionCancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl App {
    /// Where jobs and the shop are saved between runs, when the server has one.
    pub(crate) fn workspace(&self) -> Option<&std::path::Path> {
        self.workspace.as_deref()
    }

    pub(crate) fn registry(&self) -> &NextRegistry {
        match &self.registry {
            Some(registry) => registry,
            None => application_registry(),
        }
    }
    async fn simulation_permit(
        &self,
        lane: &Arc<Semaphore>,
        run: &VerificationRun,
    ) -> Option<OwnedSemaphorePermit> {
        tokio::select! {
            biased;
            _ = run.superseded() => None,
            permit = lane.clone().acquire_owned() => Some(permit.expect("lane open")),
        }
    }

    /// Run verification work: one at a time for the whole process.
    pub(crate) async fn run_simulation_work<T: Send + 'static>(
        &self,
        run: &VerificationRun,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Option<T>, JoinError> {
        self.run_lane_work(&self.verifiers, run, work).await
    }

    /// Run playback work, beside any verification rather than after it.
    pub(crate) async fn run_playback_work<T: Send + 'static>(
        &self,
        run: &VerificationRun,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Option<T>, JoinError> {
        self.run_lane_work(&self.players, run, work).await
    }

    /// Explicit measurements use their own lane. A disconnected request or
    /// superseded job stops its worker, which holds the permit until it exits.
    pub(crate) async fn run_inspection_work<T: Send + 'static>(
        &self,
        run: &VerificationRun,
        work: impl FnOnce(&mut RetainedInspection, &AtomicBool) -> T + Send + 'static,
    ) -> Result<Option<T>, JoinError> {
        let Some(permit) = self.simulation_permit(&self.inspections, run).await else {
            return Ok(None);
        };
        let cancel = InspectionCancel::default();
        let canceled = cancel.0.clone();
        let retained = self.retained_inspection.clone();
        let active_run = run.clone();
        let worker = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            if canceled.load(Ordering::Relaxed) || !active_run.is_current() {
                return None;
            }
            // The inspection permit owns the slot. Take it out so neither
            // a plan edit nor request cancellation needs a cache lock.
            let mut slot = std::mem::take(&mut *retained.lock().expect("inspection slot"));
            let result = work(&mut slot, &canceled);
            if canceled.load(Ordering::Relaxed) || !active_run.is_current() {
                return None;
            }
            *retained.lock().expect("inspection slot") = slot;
            Some(result)
        });
        let result = tokio::select! {
            biased;
            _ = run.superseded() => Ok(None),
            result = worker => result,
        };
        drop(cancel);
        result
    }

    /// Keep the permit through an HTTP disconnect and release it immediately
    /// when a newer revision supersedes the blocking work.
    async fn run_lane_work<T: Send + 'static>(
        &self,
        lane: &Arc<Semaphore>,
        run: &VerificationRun,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Option<T>, JoinError> {
        let Some(permit) = self.simulation_permit(lane, run).await else {
            return Ok(None);
        };
        let run = run.clone();
        tokio::spawn(async move {
            let _permit = permit;
            if !run.is_current() {
                return Ok(None);
            }
            tokio::select! {
                biased;
                _ = run.superseded() => Ok(None),
                result = tokio::task::spawn_blocking(work) => result.map(Some),
            }
        })
        .await?
    }

    pub(crate) fn simulation_cache(
        &self,
        id: &str,
        rev: u64,
        run: &VerificationRun,
        plan: &Arc<Planned>,
    ) -> Arc<Simulations> {
        let mut cache = self.simulations.lock().expect("simulation cache");
        let key = (id.to_owned(), rev);
        let plan_key = Arc::downgrade(plan);
        let result = cache
            .active
            .get(&key)
            .and_then(Weak::upgrade)
            .filter(|simulations| simulations.belongs_to(&run.canceled))
            .unwrap_or_else(|| {
                let mut simulations =
                    Simulations::new(run.canceled.clone(), self.replay_memo.clone());
                // The same immutable plan replays the same in any job: an
                // applied preview's replays are the job's.
                if self.reuse_plans
                    && let Some((_, _, previous)) = cache
                        .retained
                        .iter()
                        .find(|(_, prior, _)| prior.ptr_eq(&plan_key))
                {
                    simulations.reuse_completed(previous, plan);
                }
                Arc::new(simulations)
            });
        cache.active.insert(key.clone(), Arc::downgrade(&result));
        // Keep the preceding revision's sweeps alive until this one can
        // reuse them by content. The same global two-entry bound applies,
        // beside the revisions open previews go back to.
        cache.retained.retain(|(cached, _, _)| *cached != key);
        cache.retained.push_front((key, plan_key, result.clone()));
        cache.trim();
        result
    }

    /// Keep the replays of job `id` at `rev` until the pin is dropped,
    /// including those made after this.
    fn pin_replays(&self, id: &str, rev: u64) -> ReplayPin {
        let key = (id.to_owned(), rev);
        *self
            .simulations
            .lock()
            .expect("simulation cache")
            .pinned
            .entry(key.clone())
            .or_default() += 1;
        ReplayPin {
            cache: self.simulations.clone(),
            key,
        }
    }

    /// Finished replays of this job revision, if any are still held.
    pub(crate) fn replayed(&self, id: &str, rev: u64) -> Option<Arc<Simulations>> {
        let cache = self.simulations.lock().ok()?;
        let key = (id.to_owned(), rev);
        cache.active.get(&key).and_then(Weak::upgrade).or_else(|| {
            cache
                .retained
                .iter()
                .find(|(cached, _, _)| *cached == key)
                .map(|(_, _, simulations)| Arc::clone(simulations))
        })
    }

    #[cfg(test)]
    pub(crate) fn open_with_registry(
        workspace: Option<PathBuf>,
        registry: Option<NextRegistry>,
    ) -> io::Result<Arc<Self>> {
        Self::open(workspace, registry, Some("off".into()))
    }

    pub(crate) fn open(
        workspace: Option<PathBuf>,
        registry: Option<NextRegistry>,
        event_log_dir: Option<PathBuf>,
    ) -> io::Result<Arc<Self>> {
        chipwise_cam::cutting::external_machine_fingerprint().map_err(io::Error::other)?;
        let workspace = workspace
            .map(|path| {
                fs::create_dir_all(&path)?;
                path.canonicalize()
            })
            .transpose()?;
        let event_log = EventLog::open(workspace.as_deref(), event_log_dir)?.map(Arc::new);
        // A custom registry can observe inputs outside the serialized job.
        // Its providers opt into their own stage reuse individually.
        let reuse_plans = registry.is_none() && chipwise_cam::traces::reuse_enabled();
        Ok(Arc::new(Self {
            reuse_plans,
            plan_cache: if reuse_plans {
                workspace.as_deref().map(PlanCache::new)
            } else {
                None
            },
            operation_paths: if reuse_plans {
                workspace
                    .as_deref()
                    .map(|dir| Arc::new(OperationPaths::new(dir)))
            } else {
                None
            },
            registry,
            workspace,
            jobs: Mutex::default(),
            parts: Mutex::default(),
            analyzers: Arc::new(Semaphore::new(1)),
            planners: Arc::default(),
            verifiers: Arc::new(Semaphore::new(1)),
            replay_memo: Arc::default(),
            players: Arc::new(Semaphore::new(1)),
            inspections: Arc::new(Semaphore::new(1)),
            retained_inspection: Arc::default(),
            simulations: Arc::default(),
            event_log,
        }))
    }

    pub fn create(
        self: &Arc<Self>,
        filename: &str,
        bytes: Vec<u8>,
    ) -> Result<Arc<Session>, ApiError> {
        self.create_with(filename, bytes, |draft| {
            draft.settings["machine"]["profileId"] = Value::Null;
            Ok(())
        })
    }

    /// Import a STEP file with job settings adjusted before the first plan.
    pub fn create_with(
        self: &Arc<Self>,
        filename: &str,
        bytes: Vec<u8>,
        configure: impl FnOnce(&mut Draft) -> Result<(), String>,
    ) -> Result<Arc<Session>, ApiError> {
        let sha = format!("{:x}", Sha256::digest(&bytes));
        self.store_step(&sha, &bytes)?;
        let mut draft = Draft::new(filename, &sha);
        configure(&mut draft).map_err(ApiError::invalid)?;
        self.create_session(draft, bytes, "import")
    }

    pub fn reopen(
        self: &Arc<Self>,
        mut draft: Draft,
        upload: Option<Vec<u8>>,
    ) -> Result<Arc<Session>, ApiError> {
        let step = &mut draft.engine.step;
        check_filename(&step.filename).map_err(ApiError::invalid)?;
        if !valid_sha(&step.sha256) {
            return Err(ApiError::invalid("Expected the saved STEP SHA-256"));
        }
        step.sha256.make_ascii_lowercase();
        let bytes = if let Some(bytes) = upload {
            if format!("{:x}", Sha256::digest(&bytes)) != step.sha256 {
                return Err(step_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "The selected STEP does not match the saved job",
                    &step.filename,
                    &step.sha256,
                ));
            }
            self.store_step(&step.sha256, &bytes)?;
            bytes
        } else {
            self.workspace_step(&step.filename, &step.sha256)?
        };
        self.create_session(draft, bytes, "reopen")
    }

    /// Match a changed STEP, or another product of the job's STEP picked as
    /// the part, to the job's part and report what stays attached. With
    /// `apply`, open the job on the new model as a new job, its picks
    /// renumbered; the old job is left as it was. Analyses the new model, so
    /// it blocks.
    pub fn reimport(
        self: &Arc<Self>,
        id: &str,
        step: Option<(String, Vec<u8>)>,
        product: Option<usize>,
        mesh_limit: Option<Option<f64>>,
        apply: bool,
    ) -> Result<Value, ApiError> {
        let job = self.find(id)?;
        let (draft, old, read) = {
            let state = job.lock()?;
            state.read_part()?;
            let analyzed = state
                .analyzed
                .as_ref()
                .ok_or_else(|| ApiError::invalid("The job's STEP is still being read"))?;
            (
                state.draft.clone(),
                analyzed.part.clone(),
                analyzed.bytes.clone(),
            )
        };
        let (filename, bytes) = match step {
            Some(step) => step,
            None if product.is_some() || mesh_limit.is_some() => {
                (draft.engine.step.filename.clone(), read.to_vec())
            }
            None => {
                return Err(ApiError::invalid(
                    "Send a STEP file, pick a part or set a mesh limit",
                ));
            }
        };
        let sha = format!("{:x}", Sha256::digest(&bytes));
        let product = product.or(draft.engine.step.product);
        let limit = mesh_limit.unwrap_or(draft.engine.step.mesh_limit_mm);
        let new = self
            .part(0, &sha, product, limit, &bytes)
            .map_err(ApiError::invalid)?
            .part;
        let (candidate, mut report) = draft.reimport(&old, &new);
        // The new model stays in the part cache, so its mesh can be shown
        // over the old part before the change is applied.
        let key = part_key(&sha, product, limit);
        report["meshLimitMm"] = json!(limit);
        report["meshDeflectionMm"] = new.mesh["deflection_mm"].clone();
        report["canApply"] = json!(candidate.is_some());
        let mut result = json!({"report": report, "preview": {"model": key}});
        if apply {
            let mut draft = candidate.ok_or_else(|| {
                ApiError::invalid(
                    "Remove or replace the detached geometry picks before applying this model.",
                )
            })?;
            draft.engine.step.product = product;
            draft.engine.step.mesh_limit_mm = limit;
            draft.engine.step.filename = check_filename(&filename).map_err(ApiError::invalid)?;
            draft.engine.step.sha256 = sha.clone();
            self.store_step(&sha, &bytes)?;
            let job = self.create_session(draft, bytes, "reimport")?;
            result["jobId"] = json!(job.id);
            result["progress"] = json!(format!("/api/jobs/{}/events", job.id));
        }
        Ok(result)
    }

    fn create_session(
        self: &Arc<Self>,
        draft: Draft,
        bytes: Vec<u8>,
        cause: &'static str,
    ) -> Result<Arc<Session>, ApiError> {
        let id = Uuid::new_v4().to_string();
        let sha = draft.engine.step.sha256.clone();
        let mut draft = draft;
        draft.shop_tools = crate::api::workbench::shop::tools(self);
        self.persist(&id, 1, &draft)?;
        let job = Arc::new(Session::new(id.clone(), 1, draft, self.event_log.clone()));
        {
            let mut jobs = self.jobs.lock().map_err(ApiError::internal)?;
            jobs.insert(id, job.clone());
            self.evict_idle(&mut jobs);
        }
        self.start_plan(&job, 1, Some((sha, bytes)), cause);
        Ok(job)
    }

    fn store_step(&self, sha: &str, bytes: &[u8]) -> Result<(), ApiError> {
        if let Some(workspace) = &self.workspace {
            let step = workspace.join(format!("{sha}.step"));
            if !read_step(&step).is_ok_and(|prior| prior.as_deref() == Some(bytes)) {
                write_atomic(&step, bytes).map_err(ApiError::internal)?;
            }
        }
        Ok(())
    }

    fn workspace_step(&self, filename: &str, sha: &str) -> Result<Vec<u8>, ApiError> {
        let missing = || {
            step_error(
                StatusCode::NOT_FOUND,
                "The workspace needs the STEP for this saved job",
                filename,
                sha,
            )
        };
        let workspace = self.workspace.as_ref().ok_or_else(missing)?;
        let indexed = workspace.join(format!("{sha}.step"));
        let read_matching = |path: &Path| {
            read_step(path)
                .map(|bytes| bytes.filter(|bytes| format!("{:x}", Sha256::digest(bytes)) == sha))
                .map_err(ApiError::internal)
        };
        if let Some(bytes) = read_matching(&indexed)? {
            return Ok(bytes);
        }
        if check_filename(filename).is_ok()
            && let Some(bytes) = read_matching(&workspace.join(filename))?
        {
            write_atomic(&indexed, &bytes).map_err(ApiError::internal)?;
            return Ok(bytes);
        }
        Err(missing())
    }

    pub fn find(self: &Arc<Self>, id: &str) -> Result<Arc<Session>, ApiError> {
        let missing = || ApiError::new(StatusCode::NOT_FOUND, "Unknown CAM job");
        if Uuid::parse_str(id).is_err() {
            return Err(missing());
        }
        if let Some(job) = self.known_job(id) {
            return Ok(job);
        }
        // The saved job and its STEP are read without holding every job's
        // lock; a request that reopened it meanwhile wins.
        let workspace = self.workspace.as_ref().ok_or_else(missing)?;
        let persisted = fs::read(workspace.join(format!("{id}.job.json"))).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                missing()
            } else {
                ApiError::internal(error)
            }
        })?;
        let persisted = Saved::read(&persisted)?;
        let step = &persisted.draft.engine.step;
        if !valid_sha(&step.sha256) {
            return Err(ApiError::internal("Invalid saved STEP fingerprint"));
        }
        let sha = step.sha256.clone();
        let bytes = self.workspace_step(&step.filename, &sha)?;
        let mut draft = persisted.draft;
        draft.shop_tools = crate::api::workbench::shop::tools(self);
        let job = Arc::new(Session::new(
            id.into(),
            persisted.rev,
            draft,
            self.event_log.clone(),
        ));
        {
            let mut jobs = self.jobs.lock().map_err(ApiError::internal)?;
            if let Some(open) = jobs.get(id) {
                open.touch();
                return Ok(open.clone());
            }
            jobs.insert(id.into(), job.clone());
            self.evict_idle(&mut jobs);
        }
        self.start_plan(&job, persisted.rev, Some((sha, bytes)), "resume");
        Ok(job)
    }

    /// [App::find] off the async workers when the job has to be read from
    /// the workspace.
    pub(crate) async fn find_job(self: &Arc<Self>, id: &str) -> Result<Arc<Session>, ApiError> {
        if let Some(job) = self.known_job(id) {
            return Ok(job);
        }
        let (app, id) = (self.clone(), id.to_owned());
        tokio::task::spawn_blocking(move || app.find(&id))
            .await
            .map_err(ApiError::internal)?
    }

    pub(crate) fn known_job(&self, id: &str) -> Option<Arc<Session>> {
        let job = self.jobs.lock().ok()?.get(id).cloned()?;
        job.touch();
        Some(job)
    }

    /// Drop the least recently used jobs past [RETAINED_JOBS] that nothing
    /// is using: no request, plan or verification holds them. Only a job
    /// the workspace saved goes, since [App::find] reopens it from there.
    /// Previews, which are never saved, are counted and dropped apart:
    /// past [RETAINED_PREVIEWS], or once idle for [PREVIEW_IDLE]. A page
    /// following a preview's events holds it; a closed tab's stream ends.
    fn evict_idle(&self, jobs: &mut HashMap<String, Arc<Session>>) {
        // The jobs of one kind, and those nothing holds, used longest ago first.
        fn idle(
            jobs: &HashMap<String, Arc<Session>>,
            preview: bool,
        ) -> (usize, Vec<(Instant, String)>) {
            let kind = jobs
                .iter()
                .filter(|(_, job)| job.preview.is_some() == preview);
            let mut idle: Vec<_> = kind
                .clone()
                .filter(|(_, job)| {
                    Arc::strong_count(job) == 1 && !(preview && job.channel.receiver_count() > 0)
                })
                .map(|(id, job)| (job.last_used(), id.clone()))
                .collect();
            idle.sort();
            (kind.count(), idle)
        }
        let (previews, idle_previews) = idle(jobs, true);
        let mut excess = previews.saturating_sub(RETAINED_PREVIEWS);
        for (used, id) in idle_previews {
            if excess > 0 || used.elapsed() > PREVIEW_IDLE {
                excess = excess.saturating_sub(1);
                jobs.remove(&id);
            }
        }
        let (saved, idle_saved) = idle(jobs, false);
        if self.workspace.is_none() || saved <= RETAINED_JOBS {
            return;
        }
        for (_, id) in idle_saved.into_iter().take(saved - RETAINED_JOBS) {
            jobs.remove(&id);
        }
    }

    /// Open an operation preview of `base` at revision `rev`: a job of its
    /// own, seeded with the base's draft, part, plan and verification, that
    /// is read and edited through the usual job routes. It is never saved,
    /// listed, offered as earlier edits or posted. Applying it brings its
    /// draft back to the base as one revision.
    pub(crate) fn open_preview(
        self: &Arc<Self>,
        base: &Arc<Session>,
        rev: u64,
    ) -> Result<Arc<Session>, ApiError> {
        if base.preview.is_some() {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "A preview cannot be previewed",
            ));
        }
        let id = Uuid::new_v4().to_string();
        let state = {
            let state = base.lock()?;
            crate::api::check_rev(&state, Some(rev))?;
            state.read_part()?;
            state.preview(&id)
        };
        let (working, verify) = (
            state.working,
            state.current_plan().is_some()
                && state.verification.is_none()
                && state.verification_error.is_none(),
        );
        let preview = Arc::new(Session::with_state(
            id.clone(),
            state,
            self.event_log.clone(),
            Some(PreviewOf {
                base: base.id.clone(),
                rev,
                _job: base.clone(),
                _replays: self.pin_replays(&base.id, rev),
            }),
        ));
        {
            let mut jobs = self.jobs.lock().map_err(ApiError::internal)?;
            jobs.insert(id, preview.clone());
            self.evict_idle(&mut jobs);
        }
        base.record(rev, "preview_opened", || json!({"preview":preview.id}));
        // A base still planning hands over its draft, not a plan for it.
        if working {
            self.start_plan(&preview, rev, None, "preview");
        } else if verify {
            self.start_verification(&preview, rev);
        }
        Ok(preview)
    }

    /// Close a preview and drop it. Its plan and checks stop.
    pub(crate) fn discard_preview(&self, id: &str) -> Result<(), ApiError> {
        let preview = {
            let mut jobs = self.jobs.lock().map_err(ApiError::internal)?;
            match jobs.get(id) {
                Some(job) if job.preview.is_some() => jobs.remove(id).expect("listed preview"),
                Some(_) => {
                    return Err(ApiError::new(
                        StatusCode::CONFLICT,
                        "Only a preview can be discarded",
                    ));
                }
                None => return Err(ApiError::new(StatusCode::NOT_FOUND, "Unknown preview")),
            }
        };
        preview.close(&mut *preview.lock()?);
        self.show_again(&preview);
        Ok(())
    }

    /// A preview that goes leaving its job as it was shows the job again:
    /// the job's replays are the newest now, and stay once the preview's
    /// pin goes.
    pub(crate) fn show_again(&self, preview: &Session) {
        if let Some(of) = &preview.preview
            && let Ok(mut cache) = self.simulations.lock()
        {
            cache.touch(&(of.base.clone(), of.rev));
        }
    }

    /// Drop a preview that was applied, and so closed.
    pub(crate) fn forget_preview(&self, id: &str) {
        if let Ok(mut jobs) = self.jobs.lock()
            && jobs.get(id).is_some_and(|job| job.preview.is_some())
        {
            jobs.remove(id);
        }
    }

    /// The job for this STEP that was edited last. A new import starts from
    /// defaults, so the workbench offers it instead of silently losing the edits.
    pub fn earlier_edits(&self, sha: &str, than: &str) -> Option<Value> {
        if let Some(workspace) = &self.workspace {
            let (edited, id, rev) = fs::read_dir(workspace)
                .ok()?
                .filter_map(|entry| {
                    let entry = entry.ok()?;
                    let name = entry.file_name();
                    let id = name.to_str()?.strip_suffix(".job.json")?;
                    if id == than || Uuid::parse_str(id).is_err() {
                        return None;
                    }
                    let saved = Saved::read(&fs::read(entry.path()).ok()?).ok()?;
                    let matches = saved.rev > 1 && saved.draft.engine.step.sha256 == sha;
                    matches.then_some((
                        entry.metadata().ok()?.modified().ok()?,
                        id.to_owned(),
                        saved.rev,
                    ))
                })
                .max()?;
            let edited = edited.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
            return Some(json!({"jobId":id, "rev":rev, "edited":edited}));
        }
        let jobs: Vec<_> = self.jobs.lock().ok()?.values().cloned().collect();
        jobs.iter()
            .filter(|job| job.id != than && job.preview.is_none())
            .filter_map(|job| {
                let state = job.lock().ok()?;
                (state.rev > 1 && state.draft.engine.step.sha256 == sha)
                    .then(|| (state.rev, &job.id))
            })
            .max()
            .map(|(rev, id)| json!({"jobId":id, "rev":rev, "edited":null}))
    }

    /// The workspace's edited jobs, the latest first: what each is on, how
    /// many toolpaths it has, and when it was last saved.
    pub fn recent_jobs(&self, limit: usize) -> Vec<Value> {
        let Some(workspace) = &self.workspace else {
            return Vec::new();
        };
        let Ok(entries) = fs::read_dir(workspace) else {
            return Vec::new();
        };
        let mut saved: Vec<_> = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let name = entry.file_name();
                let id = name.to_str()?.strip_suffix(".job.json")?.to_owned();
                Uuid::parse_str(&id).ok()?;
                Some((entry.metadata().ok()?.modified().ok()?, id, entry.path()))
            })
            .collect();
        saved.sort_by(|a, b| b.0.cmp(&a.0));
        saved
            .into_iter()
            .filter_map(|(modified, id, path)| {
                let file: SavedFile = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
                let engine = &file.draft["engine"];
                let edited = modified.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
                (file.rev > 1).then(|| {
                    json!({"jobId":id, "file":engine["step"]["filename"], "edited":edited,
                        "toolpaths":engine["operations"].as_array().map_or(0, Vec::len)})
                })
            })
            .take(limit)
            .collect()
    }

    /// Save a job's draft to the workspace. A preview is never saved.
    pub(crate) fn save(&self, job: &Session, rev: u64, draft: &Draft) -> Result<(), ApiError> {
        if job.preview.is_some() {
            return Ok(());
        }
        self.persist(&job.id, rev, draft)
    }

    pub fn persist(&self, id: &str, rev: u64, draft: &Draft) -> Result<(), ApiError> {
        if let Some(workspace) = &self.workspace {
            let bytes = serde_json::to_vec(&SavedRef { rev, draft }).map_err(ApiError::internal)?;
            write_atomic(&workspace.join(format!("{id}.job.json")), &bytes)
                .map_err(ApiError::internal)?;
        }
        Ok(())
    }

    /// An exact variant of a model read earlier, while it is still in memory.
    pub fn cached_part(&self, key: &str) -> Option<Arc<Part>> {
        let parts = self.parts.lock().ok()?;
        parts
            .iter()
            .find(|entry| entry.0 == key)
            .map(|entry| entry.1.part.clone())
    }

    fn part(
        &self,
        rev: u64,
        sha: &str,
        product: Option<usize>,
        mesh_limit: Option<f64>,
        bytes: &[u8],
    ) -> Result<Analyzed, String> {
        chipwise_cam::StepReference::validate_mesh_limit(mesh_limit)?;
        let started = Instant::now();
        let key = part_key(sha, product, mesh_limit);
        let mut parts = self.parts.lock().map_err(|err| err.to_string())?;
        if let Some(index) = parts.iter().position(|entry| entry.0 == key) {
            let entry = parts.remove(index).expect("cache index under lock");
            let part = entry.1.clone();
            parts.push_front(entry);
            log_timing(rev, "STEP memory hit", started);
            return Ok(part);
        }
        // All misses run under the analysis permit, so two imports never analyze the same STEP.
        let workspace = self.workspace.as_deref();
        let part = if let Some(part) =
            workspace.and_then(|dir| part_cache::load(dir, &key, sha, product, mesh_limit, bytes))
        {
            log_timing(rev, "STEP disk hit", started);
            part
        } else {
            let part = match mesh_limit {
                Some(limit) => {
                    chipwise_cam::analyse_step_product_with_mesh_limit(bytes, product, limit)?
                }
                None => chipwise_cam::analyse_step_product(bytes, product)?,
            };
            log_timing(rev, "STEP analysis and mesh", started);
            if let Some(dir) = workspace {
                let started = Instant::now();
                if let Err(error) = part_cache::save(dir, &key, &part) {
                    eprintln!("chipwise-cam: could not cache STEP analysis: {error}");
                }
                log_timing(rev, "STEP disk store", started);
            }
            part
        };
        let engine = self
            .operation_paths
            .as_ref()
            .map_or_else(Planner::default, |paths| {
                Planner::with_operation_paths(paths.clone())
            });
        let analyzed = Analyzed {
            product,
            mesh_limit,
            bytes: Arc::new(bytes.to_vec()),
            part: Arc::new(part),
            engine: Arc::new(Mutex::new(engine)),
            import_plan: Arc::default(),
        };
        parts.push_front((key, analyzed.clone()));
        parts.truncate(RETAINED_PARTS);
        Ok(analyzed)
    }

    pub fn start_plan(
        self: &Arc<Self>,
        job: &Arc<Session>,
        rev: u64,
        upload: Option<(String, Vec<u8>)>,
        cause: &'static str,
    ) -> oneshot::Receiver<Option<Value>> {
        job.record(rev, "plan_requested", || json!({"cause":cause}));
        job.record(rev, "plan_revision", || json!({}));
        job.record(rev, "plan_queued", || json!({"cause":cause}));
        let (done, result) = oneshot::channel();
        let app = self.clone();
        let job = job.clone();
        let queued_at = Instant::now();
        // A saved job resumed by a request (often a tab left open across a
        // restart) plans in the background: after, and never ahead of, a job
        // someone is opening or editing, until a visible page shows it.
        let mut foreground = (cause != "resume").then(|| self.planners.foreground());
        tokio::spawn(async move {
            let editing = upload.is_none();
            let mut viewed = job.viewed.subscribe();
            if foreground.is_none() {
                // Its analysis waits too, so it does not hold up the job
                // being opened.
                tokio::select! {
                    () = app.planners.idle() => {}
                    _ = viewed.wait_for(|viewed| *viewed) => {}
                }
            }
            // Analysis does not wait for other jobs' toolpaths, so a new part
            // is shown while its first plan is queued.
            let mut result = Ok(Ok(()));
            if let Some((sha, bytes)) = upload {
                let permit = app
                    .analyzers
                    .clone()
                    .acquire_owned()
                    .await
                    .expect("analyzer open");
                log_timing(rev, "analysis queue", queued_at);
                let worker = job.clone();
                let work_app = app.clone();
                result = tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    work_app.analyze(&worker, rev, &sha, &bytes)
                })
                .await;
            }
            if job.lock().is_ok_and(|state| state.settling) {
                tokio::time::sleep(EDIT_SETTLE).await;
            }
            if !job.lock().is_ok_and(|state| state.accepts_revision(rev)) {
                let _ = done.send(None);
                return;
            }
            if foreground.is_none() && *viewed.borrow() {
                foreground = Some(app.planners.foreground());
            }
            let result = match result {
                Ok(Ok(())) if foreground.is_some() => {
                    let permit = app.planners.permit().await;
                    log_timing(rev, "planner queue", queued_at);
                    let worker = job.clone();
                    let work_app = app.clone();
                    tokio::task::spawn_blocking(move || {
                        let _permit = permit;
                        work_app.plan(&worker, rev, editing)
                    })
                    .await
                }
                Ok(Ok(())) => loop {
                    let Ok(token) = job.lock().map(|state| state.cancellation.clone()) else {
                        break Ok(Err("job state unavailable".into()));
                    };
                    let turn = tokio::select! {
                        turn = app.planners.background((*token).clone()) => Some(turn),
                        _ = viewed.wait_for(|viewed| *viewed) => None,
                    };
                    let Some(turn) = turn else {
                        // Someone opened it while it waited: plan it next.
                        foreground = Some(app.planners.foreground());
                        let permit = app.planners.permit().await;
                        log_timing(rev, "planner queue", queued_at);
                        let worker = job.clone();
                        let work_app = app.clone();
                        break tokio::task::spawn_blocking(move || {
                            let _permit = permit;
                            work_app.plan(&worker, rev, editing)
                        })
                        .await;
                    };
                    log_timing(rev, "planner queue", queued_at);
                    let worker = job.clone();
                    let work_app = app.clone();
                    let (result, turn) = match tokio::task::spawn_blocking(move || {
                        let result = work_app.plan(&worker, rev, editing);
                        (result, turn)
                    })
                    .await
                    {
                        Ok((result, turn)) => (Ok(result), Some(turn)),
                        Err(error) => (Err(error), None),
                    };
                    // Stopped for a foreground plan: plan this revision again
                    // later, with a fresh token, unless an edit replaced it.
                    if turn.as_ref().is_some_and(Turn::preempted) {
                        drop(turn);
                        let retry = job.lock().is_ok_and(|mut state| {
                            let current =
                                state.accepts_revision(rev) && state.cancellation.is_cancelled();
                            if current {
                                state.cancellation = Arc::default();
                                state.in_flight = None;
                                // The retried plan starts counting passes at zero.
                                state.built.pass = None;
                                state.stop_partial();
                                state.built.ops.clear();
                            }
                            current
                        });
                        if retry {
                            job.record(rev, "plan_deferred", || json!({"cause":cause}));
                            continue;
                        }
                    }
                    break result;
                },
                Ok(Err(error)) => Ok(Err(error)),
                Err(error) => Err(error),
            };
            let published = match result {
                Ok(Ok(snapshot)) => snapshot,
                Ok(Err(error)) => job.fail_plan(rev, &error, "planner_error", editing),
                Err(error) => job.fail_plan(rev, &error.to_string(), "worker_join_error", editing),
            };
            drop(foreground);
            let _ = done.send(published);
            // Verification shares the workers with playback, so it waits
            // for the setup on screen.
            if cause == "resume" || !app.start_playbacks(&job, rev) {
                app.start_verification(&job, rev);
            }
        });
        result
    }

    /// Play each setup of a published plan before it is asked for, and
    /// announce each as it is ready: the setup the edit was made in first,
    /// as that is the one on screen, then the others in machining order.
    /// A setup's playback plays the setups before it as it needs them, but
    /// they are announced after it. Each setup takes the playback lane on
    /// its own, so a request for another setup waits for one setup at
    /// most, and a newer revision stops the rest. Its volume is not made
    /// here: the lane would be held for it while the view waits to ask for
    /// the manifest. Verification starts once the first setup has played.
    /// False when there is nothing to play.
    pub fn start_playbacks(self: &Arc<Self>, job: &Arc<Session>, rev: u64) -> bool {
        let Ok(state) = job.lock() else {
            return false;
        };
        if !state.accepts_revision(rev) || state.working || state.error.is_some() {
            return false;
        }
        let (Some(plan), Some(part)) = (state.plan.clone(), state.part.clone()) else {
            return false;
        };
        let order = playback_order(&plan, state.focus.as_deref());
        if order.is_empty() {
            return false;
        }
        let run = state.verification_run();
        let simulations = self.simulation_cache(&job.id, rev, &run, &plan);
        drop(state);
        let app = self.clone();
        let job = job.clone();
        tokio::spawn(async move {
            for (index, setup) in order.into_iter().enumerate() {
                let (simulations, part, plan) = (simulations.clone(), part.clone(), plan.clone());
                let id = setup.clone();
                let played = app
                    .run_playback_work(&run, move || {
                        simulations.playback(rev, &id, &part, &plan).ok()
                    })
                    .await;
                // A verification already asked for and failed meanwhile is
                // not started again from here.
                if index == 0
                    && job
                        .lock()
                        .is_ok_and(|state| state.verification_error.is_none())
                {
                    app.start_verification(&job, rev);
                }
                if !run.is_current() {
                    return;
                }
                if !matches!(played, Ok(Some(Some(_)))) {
                    continue;
                }
                let Ok(mut state) = job.lock() else {
                    return;
                };
                if !state.accepts_revision(rev) {
                    return;
                }
                job.record(rev, "playback_published", || json!({"setup":setup}));
                job.event(
                    &mut state,
                    json!({"type":"playback", "rev":rev, "setup":setup}),
                );
            }
        });
        true
    }

    /// Read the STEP file and publish the part, its setups and the operations
    /// that will be planned.
    fn analyze(&self, job: &Session, rev: u64, sha: &str, bytes: &[u8]) -> Result<(), String> {
        let mut state = job.lock().map_err(|error| error.message)?;
        if !state.accepts_revision(rev) {
            return Ok(());
        }
        let mut draft = state.draft.clone();
        job.phase(&mut state, "reading", 100);
        job.phase(&mut state, "features", 0);
        drop(state);

        let analyzed = match self.part(
            rev,
            sha,
            draft.engine.step.product,
            draft.engine.step.mesh_limit_mm,
            bytes,
        ) {
            Ok(analyzed) => analyzed,
            Err(detail) => {
                let message = unreadable_step(&detail);
                let mut state = job.lock().map_err(|error| error.message)?;
                state.read_error = Some(message.clone());
                return Err(message);
            }
        };
        if let Err(message) = draft.engine.check_step_frame(&analyzed.part) {
            let mut state = job.lock().map_err(|error| error.message)?;
            if state.accepts_revision(rev) {
                state.read_error = Some(message.clone());
            }
            return Err(message);
        }
        draft.engine.step.frame = analyzed.part.step_frame();
        let started = Instant::now();
        // The plan reports any error here with its operation context.
        let outline = draft.prepare_for_plan(&analyzed.part).and_then(|input| {
            let part = &analyzed.part;
            let registry = self.registry();
            match analyzed.engine.try_lock() {
                Ok(mut engine) => engine.outline(part, input, registry),
                // Another job is planning this part.
                Err(_) => Planner::default().outline(part, input, registry),
            }
        });
        log_timing(rev, "outline", started);
        let mut state = job.lock().map_err(|error| error.message)?;
        if !state.accepts_revision(rev) {
            return Ok(());
        }
        state.draft.engine.step.frame = draft.engine.step.frame;
        state.part = Some(analyzed.part.clone());
        state.analyzed = Some(analyzed);
        if let Ok(planned) = outline {
            let mut draft = draft;
            draft.reconcile(&planned);
            state.outline = Some(Outline {
                draft,
                planned: Arc::new(planned),
            });
        }
        job.phase(&mut state, "features", 100);
        Ok(())
    }

    fn plan(&self, job: &Arc<Session>, rev: u64, editing: bool) -> Result<Option<Value>, String> {
        let plan_started = Instant::now();
        let mut state = job.lock().map_err(|error| error.message)?;
        if !state.accepts_revision(rev) {
            return Ok(None);
        }
        job.record(rev, "plan_started", || json!({}));
        let draft = state.draft.clone();
        let mut analyzed = state.analyzed.clone().ok_or("STEP import did not finish")?;
        // Another product of the STEP picked as the part is read now.
        if analyzed.product != draft.engine.step.product
            || analyzed.mesh_limit != draft.engine.step.mesh_limit_mm
        {
            let sha = draft.engine.step.sha256.clone();
            let bytes = analyzed.bytes.clone();
            drop(state);
            analyzed = self.part(
                rev,
                &sha,
                draft.engine.step.product,
                draft.engine.step.mesh_limit_mm,
                &bytes,
            )?;
            state = job.lock().map_err(|error| error.message)?;
            if !state.accepts_revision(rev) {
                return Ok(None);
            }
            state.analyzed = Some(analyzed.clone());
        }
        // The bodies the job machines; the stock and fixture bodies are not
        // part of what it cuts or checks.
        let machined =
            chipwise_cam::bodies::machined(&analyzed.part, &draft.engine.bodies)?.map(Arc::new);
        let prior = state.plan.clone();
        let prior_input = state.input.as_ref().and_then(|input| input.ordered);
        let cancellation = state.cancellation.clone();
        job.phase(&mut state, "planning", 0);
        drop(state);
        let part = machined.as_ref().unwrap_or(&analyzed.part);

        let started = Instant::now();
        let input = draft.prepare_for_plan(part)?;
        let prepared =
            PreparedInput::new(&input, self.reuse_plans).map_err(|error| error.to_string())?;
        let ordered = prepared.ordered;
        log_timing(rev, "prepare", started);
        let started = Instant::now();
        let prior = prior.filter(|_| ordered.is_some() && prior_input == ordered);
        let reused = prior.is_some();
        // Every new job owns its own draft and reports. An identical import can
        // share its immutable native plan without recomputing plan metadata.
        let import_plan = if editing || !self.reuse_plans {
            None
        } else {
            analyzed
                .import_plan
                .lock()
                .map_err(|error| error.to_string())?
                .as_ref()
                .filter(|(input, _)| Some(*input) == ordered)
                .map(|(_, plan)| Arc::clone(plan))
        };
        let reused_import = import_plan.is_some();
        let cache_key = self
            .plan_cache
            .as_ref()
            .map(|_| PlanCache::key(&part.sha256, &prepared.value));
        let disk_hit = if reused || reused_import {
            None
        } else {
            self.plan_cache
                .as_ref()
                .zip(cache_key.as_deref())
                .and_then(|(cache, key)| cache.load(key, ordered?))
                .filter(|plan| plan.job.step.sha256 == part.sha256)
                .map(Arc::new)
        };
        let reused_disk = disk_hit.is_some();
        let plan = if let Some(plan) = prior.or(import_plan).or(disk_hit) {
            plan
        } else {
            // A global planner permit can be granted while this part is
            // still finishing an operation for an earlier revision.
            let waiting = Instant::now();
            let mut engine = analyzed.engine.lock().map_err(|error| error.to_string())?;
            log_timing(rev, format_args!("{} part planner wait", job.id), waiting);
            // Another revision can supersede a request while it waits for this
            // part's planner. Only an operation that actually started may finish.
            if cancellation.is_cancelled()
                || !job.lock().is_ok_and(|state| state.accepts_revision(rev))
            {
                return Ok(None);
            }
            let observer = Arc::downgrade(job);
            let stop = cancellation.clone();
            let reuse = self.reuse_plans;
            engine.set_progress(Some(Box::new(move |progress| {
                if !observer
                    .upgrade()
                    .is_some_and(|job| job.plan_progress(rev, progress, reuse))
                {
                    // The engine checks this token immediately after progress,
                    // before the next operation or assembly retry starts.
                    stop.cancel();
                }
            })));
            let observer = Arc::downgrade(job);
            engine.set_intent_observer(Some(Arc::new(move |intent| {
                if let Some(job) = observer.upgrade() {
                    job.plan_target(rev, intent);
                }
            })));
            let observer = Arc::downgrade(job);
            engine.set_built(Some(Box::new(move |built| {
                if let Some(job) = observer.upgrade() {
                    job.plan_built(rev, built, plan_started);
                }
            })));
            engine.set_cancellation((*cancellation).clone());
            let plan = chipwise::plan::plan_with_machine(
                &mut engine,
                part,
                || input.clone(),
                self.registry(),
                &cancellation,
                &self.replay_memo,
                false,
            )
            .map_err(|err| err.to_string());
            engine.set_progress(None);
            engine.set_intent_observer(None);
            engine.set_built(None);
            engine.set_cancellation(CancellationToken::default());
            drop(engine);
            if cancellation.is_cancelled() {
                log_timing(
                    rev,
                    format_args!("{} plan to canceled return", job.id),
                    plan_started,
                );
            }
            if !job.lock().is_ok_and(|state| state.accepts_revision(rev)) {
                return Ok(None);
            }
            match plan {
                Err(_) if cancellation.is_cancelled() => return Ok(None),
                plan => Arc::new(plan?),
            }
        };
        log_timing(
            rev,
            if reused {
                "reuse plan"
            } else if reused_import {
                "reuse import plan"
            } else if reused_disk {
                "plan disk hit"
            } else {
                "native plan"
            },
            started,
        );
        if let Some(ordered) = ordered
            && !editing
            && !reused_import
        {
            *analyzed
                .import_plan
                .lock()
                .map_err(|error| error.to_string())? = Some((ordered, plan.clone()));
        }

        let started = Instant::now();
        let motion_summary = (!reused).then(|| {
            let profile = presentation::libraries()["machines"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|item| item["id"] == plan.job.machine)
                .unwrap_or(&Value::Null);
            presentation::operation_motion_summary(part, &plan, profile, Some(&self.replay_memo))
        });
        log_timing(rev, "motion summary", started);

        let started = Instant::now();
        let mut state = job.lock().map_err(|error| error.message)?;
        if !state.accepts_revision(rev) {
            return Ok(None);
        }
        state.part = Some(part.clone());
        state.draft.reconcile(&plan);
        if let Some(summary) = motion_summary {
            state.motion_summary = Arc::new(summary);
            // Compare against the same prepared engine fields next time, excluding calculated
            // values and taking the reconciled setup inputs as current.
            state.input = state
                .draft
                .prepare(part)
                .ok()
                .and_then(|input| PreparedInput::new(&input, self.reuse_plans).ok())
                .or(Some(prepared));
            state.plan_revision = Some(rev);
        }
        if !reused {
            state.operation_previews.clear();
            state.plan_cache_keys = cache_key.filter(|_| !reused_disk).and_then(|input| {
                let job = state.input.as_ref()?;
                let reconciled = PlanCache::key(&part.sha256, &job.value);
                Some((
                    PlanKeys {
                        input,
                        reconciled,
                        overwrite: !reused_import,
                    },
                    OrderedInputs {
                        input: ordered?,
                        reconciled: job.ordered?,
                    },
                ))
            });
        }
        state.reused_plan = reused || reused_import || reused_disk;
        job.record_outcomes(&state, &plan);
        // An adopted plan published as it was keeps the verification made of
        // it for this same draft; a plan made again is verified again.
        let checked = state
            .checked
            .take()
            .filter(|(checked, _)| Arc::ptr_eq(checked, &plan))
            .map(|(_, report)| report);
        state.plan = Some(plan);
        state.built = BuiltPaths::default();
        state.stop_partial();
        state.outline = None;
        state.working = false;
        job.record(
            rev,
            "plan_completed",
            || json!({"plan_revision":state.plan_revision, "reused":state.reused_plan}),
        );
        job.phase(&mut state, "planning", 100);
        job.phase(&mut state, "feeds", 100);
        job.event(
            &mut state,
            json!({"type":"rev", "rev":rev, "state":"ready"}),
        );
        if let Some(mut report) = checked {
            report["rev"] = json!(rev);
            if report["deviationMesh"].is_string() {
                report["deviationMesh"] = json!(job.deviation_url(rev));
            }
            state.verification = Some(report);
            state.verification_pct = 100;
            job.record(rev, "verification_completed", || json!({"adopted":true}));
            job.event(&mut state, json!({"type":"verify", "rev":rev, "pct":100}));
        }
        log_timing(rev, "publish plan", started);
        // The edit snapshot and ready event describe the same published plan.
        // Capture it while holding the lock, before any verifier can start.
        let started = Instant::now();
        let snapshot = editing.then(|| job.client_snapshot(&mut state, "edit"));
        log_timing(rev, "edit snapshot", started);
        Ok(snapshot)
    }

    pub fn start_verification(self: &Arc<Self>, job: &Arc<Session>, rev: u64) -> bool {
        let Ok(mut state) = job.lock() else {
            return false;
        };
        if !state.accepts_revision(rev) || state.working || state.error.is_some() {
            return false;
        }
        let (Some(plan), Some(part)) = (state.plan.clone(), state.part.clone()) else {
            return false;
        };
        if state.verifying || state.verification.is_some() {
            return true;
        }
        state.verifying = true;
        state.verification_error = None;
        state
            .verification_run
            .status
            .send_replace(VerificationStatus::Pending);
        state.verification_pct = 0;
        job.record(rev, "verification_started", || json!({}));
        job.event(&mut state, json!({"type":"verify", "rev":rev, "pct":0}));
        let draft = state.draft.clone();
        let run = state.verification_run();
        let simulations = self.simulation_cache(&job.id, rev, &run, &plan);
        let cache = self.plan_cache.clone();
        drop(state);

        let app = self.clone();
        let job = job.clone();
        let queued_at = Instant::now();
        tokio::spawn(async move {
            let progress_job = job.clone();
            let worker_app = app.clone();
            let worker_run = run.clone();
            let result = app
                .run_simulation_work(&run, move || {
                    log_timing(rev, "verification queue", queued_at);
                    let cache_write = {
                        let mut state = progress_job.lock().ok()?;
                        if !state.accepts_revision(rev)
                            || !state.verifying
                            || !worker_run.is_current()
                        {
                            return None;
                        }
                        cache.zip(state.plan_cache_keys.take())
                    };
                    let started = Instant::now();
                    let progress = |pct| progress_job.verify_progress(rev, pct);
                    progress(5);
                    // The same replay and findings the CLI release uses.
                    let result = crate::release::verify(
                        &part,
                        &plan,
                        &draft,
                        &simulations,
                        rev,
                        &progress_job.deviation_url(rev),
                        progress,
                    )?;
                    if !worker_run.is_current() {
                        return None;
                    }
                    log_timing(rev, "verification", started);
                    if let Some((cache, (keys, ordered))) = cache_write
                        && worker_run.is_current()
                    {
                        let started = Instant::now();
                        match cache.store_plan(keys, ordered, &plan) {
                            Ok(true) => log_timing(rev, "plan disk store", started),
                            Ok(false) => {}
                            Err(error) => {
                                eprintln!("chipwise-cam: could not cache checked plan: {error}")
                            }
                        }
                    }
                    worker_app.publish_checked(&progress_job, rev, &plan, &worker_run, result);
                    Some(())
                })
                .await;
            if let Err(error) = result {
                app.publish_verification(
                    &job,
                    rev,
                    Err(format!("Verification did not finish: {error}")),
                );
            }
        });
        true
    }

    /// Publish a finished report only while its run and the plan it replayed
    /// are still the job's own, so a late worker cannot replace newer findings.
    fn publish_checked(
        &self,
        job: &Session,
        rev: u64,
        plan: &Arc<Planned>,
        run: &VerificationRun,
        report: Value,
    ) {
        self.publish(job, rev, Some((plan, run)), Ok(report));
    }

    fn publish_verification(&self, job: &Session, rev: u64, result: Result<Value, String>) {
        self.publish(job, rev, None, result);
    }

    fn publish(
        &self,
        job: &Session,
        rev: u64,
        source: Option<(&Arc<Planned>, &VerificationRun)>,
        result: Result<Value, String>,
    ) {
        let Ok(mut state) = job.lock() else {
            return;
        };
        if !state.accepts_revision(rev) || !state.verifying {
            return;
        }
        if let Some((plan, run)) = source
            && (!run.is_current()
                || !Arc::ptr_eq(&state.verification_run.canceled, &run.canceled)
                || !state
                    .plan
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, plan)))
        {
            return;
        }
        state.verifying = false;
        state.latest_post = None;
        let result = result.and_then(|mut verification| {
            if let Some(reviews) = state.retain_stock_reviews(&verification) {
                let previous = std::mem::replace(&mut state.draft.stock_reviews, reviews);
                if let Err(error) = self.save(job, rev, &state.draft) {
                    state.draft.stock_reviews = previous;
                    return Err(format!("Could not save stock reviews: {}", error.message));
                }
            }
            state.apply_acceptances(&mut verification);
            Ok(verification)
        });
        match result {
            Ok(verification) => {
                state.verification = Some(verification);
                state.verification_pct = 100;
                job.record(rev, "verification_completed", || json!({}));
                job.event(&mut state, json!({"type":"verify", "rev":rev, "pct":100}));
            }
            Err(message) => {
                state.verification_error = Some(message.clone());
                job.record(
                    rev,
                    "verification_failed",
                    || json!({"reason":"verification_error"}),
                );
                job.event(
                    &mut state,
                    json!({"type":"rev", "rev":rev, "state":"error", "phase":"verifying", "message":message}),
                );
            }
        }
        state
            .verification_run
            .status
            .send_replace(VerificationStatus::Finished);
    }
}

/// The setups of `plan` that have toolpaths, in the order they are played
/// ahead of a request: the one `focus` names, or whose operation it names,
/// first, then the rest in machining order.
fn playback_order(plan: &Planned, focus: Option<&str>) -> Vec<String> {
    let mut order: Vec<_> = plan
        .programs
        .iter()
        .filter(|program| !program.toolpaths.is_empty())
        .map(|program| program.setup.clone())
        .collect();
    let focus = focus.and_then(|focus| {
        plan.programs.iter().find(|program| {
            program.setup == focus || program.toolpaths.iter().any(|path| path.op.0 == focus)
        })
    });
    if let Some(index) = focus.and_then(|focus| order.iter().position(|id| *id == focus.setup)) {
        let setup = order.remove(index);
        order.insert(0, setup);
    }
    order
}

#[derive(Clone)]
struct Analyzed {
    /// The STEP product analysed, as the job named it.
    product: Option<usize>,
    mesh_limit: Option<f64>,
    bytes: Arc<Vec<u8>>,
    part: Arc<Part>,
    engine: Arc<Mutex<Planner>>,
    import_plan: Arc<Mutex<Option<([u8; 32], Arc<Planned>)>>>,
}

/// What the first plan of a job will contain, shown until it is ready.
struct Outline {
    draft: Draft,
    planned: Arc<Planned>,
}

fn valid_sha(sha: &str) -> bool {
    sha.len() == 64 && sha.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn read_step(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let read = || {
        let meta = fs::metadata(path)?;
        if !meta.is_file() || meta.len() > MAX_STEP_BYTES as u64 {
            return Ok(None);
        }
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        fs::File::open(path)?
            .take(MAX_STEP_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        Ok((bytes.len() <= MAX_STEP_BYTES).then_some(bytes))
    };
    read().or_else(|error: io::Error| {
        if error.kind() == io::ErrorKind::NotFound {
            Ok(None)
        } else {
            Err(error)
        }
    })
}

/// What the workbench says when a STEP file cannot be read: in plain words,
/// what to do, and the reader's own reason.
fn unreadable_step(detail: &str) -> String {
    // The reader names the file "uploaded STEP", which says nothing here.
    let detail = detail
        .rsplit_once("uploaded STEP: ")
        .map_or(detail, |(_, reason)| reason);
    format!(
        "This STEP file could not be read. Export the part again from your CAD program \
        as STEP AP214 or AP242 and open that. ({detail})"
    )
}

fn step_error(status: StatusCode, message: &str, name: &str, sha: &str) -> ApiError {
    let mut error = ApiError::new(status, message);
    error.details = Some(json!({"file": {"name":name, "sha256":sha}}));
    error
}

#[derive(Deserialize)]
struct SavedFile {
    rev: u64,
    draft: Value,
}

struct Saved {
    rev: u64,
    draft: Draft,
}

impl Saved {
    /// Read a workspace save; its draft goes through the versioned job reader.
    fn read(bytes: &[u8]) -> Result<Self, ApiError> {
        let file: SavedFile = serde_json::from_slice(bytes).map_err(ApiError::internal)?;
        Ok(Self {
            rev: file.rev,
            draft: crate::draft::read_draft(file.draft).map_err(ApiError::job_file)?,
        })
    }
}

#[derive(Serialize)]
struct SavedRef<'a> {
    rev: u64,
    draft: &'a Draft,
}

pub(crate) struct Session {
    pub id: String,
    inner: Mutex<JobState>,
    channel: broadcast::Sender<Value>,
    event_log: Option<Arc<EventLog>>,
    /// Someone has the job on screen, so its plan goes ahead of jobs only
    /// resumed in the background.
    viewed: watch::Sender<bool>,
    /// When a request last found this job, to evict the idlest first.
    used: Mutex<Instant>,
    /// The job this one previews an operation edit of.
    pub(crate) preview: Option<PreviewOf>,
}

/// The job a preview was opened on, and its revision then. The preview
/// applies only while the job is still at that revision.
pub(crate) struct PreviewOf {
    pub base: String,
    pub rev: u64,
    /// Keeps the job in memory while it has a preview, so applying never
    /// waits for the job to be read and planned again.
    _job: Arc<Session>,
    /// Keeps the job's replays at `rev`, so discarding never waits for
    /// the job to be played and replayed again.
    _replays: ReplayPin,
}

/// A settled preview's plan of the draft being applied. The job takes it as
/// its prior plan, so the same input is published again, not planned again.
pub(crate) struct SettledPlan {
    plan: Arc<Planned>,
    input: Option<PreparedInput>,
    motion_summary: Arc<presentation::MotionSummary>,
    operation_previews: HashMap<String, Arc<OperationPreviewGates>>,
    /// The finished verification of this plan and draft, if any.
    verification: Option<Value>,
}

#[derive(PartialEq, Eq)]
struct ObservedPlan {
    revision: u64,
    plan_revision: Option<u64>,
    planning: bool,
    plan_failed: bool,
    verification: &'static str,
}

pub(crate) struct JobState {
    pub rev: u64,
    pub draft: Draft,
    pub part: Option<Arc<Part>>,
    /// Why the job's STEP could not be read: it has no part, and never will.
    pub read_error: Option<String>,
    analyzed: Option<Analyzed>,
    pub plan: Option<Arc<Planned>>,
    outline: Option<Outline>,
    // Kept when planning reuses the same immutable plan.
    operation_previews: HashMap<String, Arc<OperationPreviewGates>>,
    plan_revision: Option<u64>,
    reused_plan: bool,
    row_store: presentation::RowStore,
    motion_summary: Arc<presentation::MotionSummary>,
    input: Option<PreparedInput>,
    plan_cache_keys: Option<(PlanKeys, OrderedInputs)>,
    pub working: bool,
    /// This revision replaced one that was still planning.
    settling: bool,
    /// What the edit that made this revision named: an operation or a
    /// setup. Its setup is the one on screen, and plays first.
    pub(crate) focus: Option<String>,
    /// Stops this revision's plan.
    cancellation: Arc<CancellationToken>,
    /// A native operation still running for this draft or an earlier draft.
    in_flight: Option<in_flight::Operation>,
    pub error: Option<String>,
    /// The operation being planned when the plan failed, if it had started one.
    pub error_operation: Option<String>,
    pub verification: Option<Value>,
    pub verification_error: Option<String>,
    pub verification_pct: u8,
    verifying: bool,
    verification_run: VerificationRun,
    pub undo: VecDeque<(String, Draft)>,
    pub redo: VecDeque<(String, Draft)>,
    pub posts: VecDeque<(String, Arc<output::Posted>)>,
    pub latest_post: Option<String>,
    events: VecDeque<Value>,
    last_poll: Option<ObservedPlan>,
    /// Toolpaths of the revision being planned, as each operation finishes.
    pub(crate) built: BuiltPaths,
    partial: Option<PartialSimulation>,
    /// A preview that was applied or discarded: it takes no more edits.
    pub(crate) closed: bool,
    /// The verification of an adopted plan, published with it if planning
    /// this revision publishes that same plan.
    checked: Option<(Arc<Planned>, Value)>,
}

/// Each operation's toolpath as soon as the planner has it, so a client can
/// show them before the whole plan is published. Replaced by the plan.
#[derive(Default)]
pub(crate) struct BuiltPaths {
    pub rev: u64,
    pub ops: Vec<BuiltPath>,
    pass: Option<usize>,
    /// First version in this attempt. A retry replans the entire job.
    start: u64,
    /// Counts every change, so a preview simulation knows which paths it has.
    pub version: u64,
    /// Each operation's setup.
    pub setups: HashMap<String, String>,
}

/// An operation id, its setup's work frame, its toolpath as validated (none
/// when it was refused) and what the published operation will say of it:
/// `refused`, `refusal` and `errors`.
pub(crate) type BuiltPath = (
    String,
    crate::geometry::Frame,
    Option<Arc<chipwise_cam::ValidatedToolpath>>,
    Value,
);

/// The simulation of the toolpaths finished so far while a revision is
/// being planned, so each one can be played, stock and all, as soon as it
/// is made.
pub(crate) struct PartialSimulation {
    pub rev: u64,
    pub version: u64,
    pub planned: Arc<Planned>,
    pub simulations: Arc<Simulations>,
}

impl JobState {
    /// Progress may be skipped for a refusal, so both callbacks enter the
    /// pass. Never replay the previous attempt's tail after a new prefix.
    fn enter_pass(&mut self, pass: usize) -> u64 {
        if self.built.rev != self.rev || self.built.pass != Some(pass) {
            self.stop_partial();
            let version = if self.built.rev == self.rev {
                // Even a preempted attempt that only announced progress
                // owns its first number. Its late events must stay old.
                self.built.version.max(self.built.start)
            } else {
                0
            };
            self.built = BuiltPaths {
                rev: self.rev,
                pass: Some(pass),
                start: version + 1,
                version,
                ..BuiltPaths::default()
            };
        }
        self.built.start
    }

    // Closing a preview leaves its revision unchanged. Both must agree
    // before a queued worker starts or reports anything to that session.
    fn accepts_revision(&self, rev: u64) -> bool {
        !self.closed && self.rev == rev
    }

    /// The simulation of the toolpaths made so far for the revision being
    /// planned: the outline of the first plan (or the last plan) with those
    /// toolpaths in its programs. Made again when another toolpath is done.
    pub(crate) fn partial_simulation(&mut self, app: &App) -> Result<&PartialSimulation, ApiError> {
        let too_early = || ApiError::new(StatusCode::TOO_EARLY, "No toolpath is made yet");
        if !self.working || self.built.rev != self.rev || self.built.ops.is_empty() {
            return Err(too_early());
        }
        let current = self.partial.as_ref().is_some_and(|partial| {
            partial.rev == self.rev && partial.version == self.built.version
        });
        if !current {
            let base = self
                .outline
                .as_ref()
                .map(|outline| outline.planned.clone())
                .or_else(|| self.plan.clone())
                .ok_or_else(too_early)?;
            // Each path keeps the limits it was validated under.
            let mut toolpaths: BTreeMap<String, chipwise_cam::ValidatedPaths> = BTreeMap::new();
            for (op, _, path, _) in &self.built.ops {
                if let Some(path) = path
                    && let Some(setup) = self.built.setups.get(op)
                {
                    toolpaths
                        .entry(setup.clone())
                        .or_default()
                        .push((**path).clone());
                }
            }
            self.stop_partial();
            self.partial = Some(PartialSimulation {
                rev: self.rev,
                version: self.built.version,
                planned: Arc::new(base.with_toolpaths(toolpaths)),
                simulations: Arc::new(Simulations::new(Arc::default(), app.replay_memo.clone())),
            });
        }
        Ok(self.partial.as_ref().expect("partial simulation"))
    }

    /// The plan toolpaths made so far are lowered on: the outline of the
    /// first plan, or the last plan.
    pub(crate) fn built_base(&self) -> Option<Arc<Planned>> {
        self.outline
            .as_ref()
            .map(|outline| outline.planned.clone())
            .or_else(|| self.plan.clone())
    }

    /// Drop the preview simulation, stopping any of its work still running.
    fn stop_partial(&mut self) {
        if let Some(partial) = self.partial.take() {
            partial
                .simulations
                .canceled()
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    pub(crate) fn operation_preview_gates(
        &mut self,
        operation: &str,
    ) -> Arc<OperationPreviewGates> {
        Arc::clone(self.operation_previews.entry(operation.into()).or_default())
    }

    /// The state a preview `id` of this job starts from: the same draft,
    /// part and published plan, with its verification when it is current.
    /// The preview's history, posts and planning work are its own.
    fn preview(&self, id: &str) -> JobState {
        let rev = self.rev;
        let mut verification = self.verification.clone();
        // The report's deviation mesh is read from the preview's own replay.
        if let Some(mesh) = verification
            .as_mut()
            .map(|report| &mut report["deviationMesh"])
            .filter(|mesh| mesh.is_string())
        {
            *mesh = json!(format!("/api/jobs/{id}/verify/stock?rev={rev}"));
        }
        let mut events = VecDeque::from([match (&self.error, self.working) {
            (_, true) => json!({"type":"rev", "rev":rev, "state":"planning"}),
            (Some(message), false) => {
                json!({"type":"rev", "rev":rev, "state":"error", "message":message})
            }
            (None, false) => json!({"type":"rev", "rev":rev, "state":"ready"}),
        }]);
        if verification.is_some() {
            events.push_back(json!({"type":"verify", "rev":rev, "pct":100}));
        }
        JobState {
            rev,
            draft: self.draft.clone(),
            part: self.part.clone(),
            read_error: None,
            analyzed: self.analyzed.clone(),
            plan: self.plan.clone(),
            outline: self.outline.as_ref().map(|outline| Outline {
                draft: outline.draft.clone(),
                planned: outline.planned.clone(),
            }),
            operation_previews: self.operation_previews.clone(),
            plan_revision: self.plan_revision,
            reused_plan: self.reused_plan,
            row_store: Default::default(),
            motion_summary: self.motion_summary.clone(),
            input: self.input.clone(),
            plan_cache_keys: None,
            working: self.working,
            settling: false,
            focus: self.focus.clone(),
            cancellation: Arc::default(),
            in_flight: None,
            error: self.error.clone(),
            error_operation: self.error_operation.clone(),
            verification_pct: if verification.is_some() { 100 } else { 0 },
            verification,
            verification_error: self.verification_error.clone(),
            verifying: false,
            verification_run: VerificationRun::default(),
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            posts: VecDeque::new(),
            latest_post: None,
            events,
            last_poll: None,
            built: BuiltPaths::default(),
            partial: None,
            closed: false,
            checked: None,
        }
    }

    /// This revision's published plan, if planning it finished without error.
    pub(crate) fn settled_plan(&self) -> Option<SettledPlan> {
        if self.working || self.error.is_some() {
            return None;
        }
        Some(SettledPlan {
            plan: self.plan.clone()?,
            input: self.input.clone(),
            motion_summary: self.motion_summary.clone(),
            operation_previews: self.operation_previews.clone(),
            verification: self.verification.clone(),
        })
    }

    /// Take a plan another job made of this revision's draft as the prior
    /// plan. Planning publishes it again when the inputs match, and plans
    /// as usual when they do not. Its verification is kept only with it.
    pub(crate) fn adopt(&mut self, settled: SettledPlan) {
        self.checked = settled
            .verification
            .map(|report| (settled.plan.clone(), report));
        self.plan = Some(settled.plan);
        self.input = settled.input;
        self.motion_summary = settled.motion_summary;
        self.operation_previews = settled.operation_previews;
        self.plan_revision = Some(self.rev);
    }

    /// The job's part, or why there is none: its STEP is still being read,
    /// or could not be read.
    pub(crate) fn read_part(&self) -> Result<Arc<Part>, ApiError> {
        if let Some(part) = &self.part {
            return Ok(part.clone());
        }
        Err(match &self.read_error {
            Some(message) => ApiError::invalid(message.clone()),
            None => ApiError::new(StatusCode::TOO_EARLY, "The job's STEP is still being read"),
        })
    }

    /// The part as the STEP was read, before body picks leave out the
    /// stock and fixture bodies.
    pub(crate) fn whole_part(&self) -> Result<Arc<Part>, ApiError> {
        match &self.analyzed {
            Some(analyzed) => Ok(analyzed.part.clone()),
            None => self.read_part(),
        }
    }

    pub(crate) fn verification_run(&self) -> VerificationRun {
        self.verification_run.clone()
    }

    pub fn snapshot(&self, id: &str) -> Value {
        let outline = self.outline.as_ref().filter(|_| self.working);
        // Keep the last plan's times and geometry on screen while it is replaced.
        let last = self.plan.as_deref().filter(|_| self.working);
        let mut snapshot = presentation::snapshot(
            id,
            self.rev,
            outline.map_or(&self.draft, |outline| &outline.draft),
            self.part.as_deref(),
            self.current_plan()
                .or(outline.map(|outline| &*outline.planned))
                .or(last),
            outline.is_none() && last.is_some(),
            self.reused_plan,
            &self.motion_summary,
            self.verification.as_ref(),
            self.working,
            self.error.as_deref().or(self.verification_error.as_deref()),
            Some(&self.row_store),
        );
        snapshot["verification"] =
            json!({"pct":self.verification_pct, "current":self.verification.is_some()});
        if let Some(error) = &self.verification_error {
            snapshot["verification"]["error"] =
                json!(presentation::motion_message(error).unwrap_or(error));
        }
        snapshot["planRevision"] = json!(self.current_plan().and(self.plan_revision));
        snapshot["stockState"] = json!(
            self.current_plan()
                .map(|_| self.verification_run.id().to_string())
        );
        snapshot["planning"] = json!(self.working);
        // A plan that failed: its error, and the operation and setup it was
        // planning, so the page says what went wrong where.
        if let Some(message) = self.error.as_deref().filter(|_| !self.working) {
            let operation = self.error_operation.as_deref();
            let setup = operation.and_then(|op| {
                snapshot["setups"].as_array()?.iter().find_map(|setup| {
                    setup["ops"]
                        .as_array()?
                        .iter()
                        .any(|row| row["id"] == op)
                        .then(|| setup["id"].clone())
                })
            });
            let message = presentation::motion_message(message).unwrap_or(message);
            snapshot["planError"] = json!({"message":message, "op":operation, "setup":setup});
        }
        snapshot["readError"] = json!(self.read_error);
        snapshot["outline"] = json!(outline.is_some());
        snapshot["history"] = json!({
            "undo":self.undo.back().map(|(label, _)| label),
            "redo":self.redo.back().map(|(label, _)| label),
        });
        snapshot
    }

    /// The portable authoring file can be downloaded before planning settles.
    pub(crate) fn download_draft(&self) -> Draft {
        let mut draft = self.draft.clone();
        if self.current_plan().is_none() {
            draft.omit_operation_results();
        }
        draft
    }

    /// The draft an edit changes. Before the first plan its operations are in the outline.
    pub fn editable_draft(&self) -> &Draft {
        match &self.outline {
            Some(outline) if self.working => &outline.draft,
            _ => &self.draft,
        }
    }

    /// The plan a geometry pick is checked against: the current one, or while
    /// a later one is being made, the last one published, as long as no edit
    /// since has changed anything but the toolpaths. Their setups, stock and
    /// settings, and so the features a pick names, are still that plan's.
    pub fn pick_plan(&self, part: &Part) -> Option<&Planned> {
        if !self.working {
            return self.current_plan();
        }
        let plan = self.plan.as_deref()?;
        let published = &self.input.as_ref()?.value;
        let now = serde_json::to_value(self.editable_draft().prepare(part).ok()?).ok()?;
        let without_operations = |job: &Value| {
            let mut job = job.clone();
            job.as_object_mut()?.remove("operations");
            Some(job)
        };
        (without_operations(published)? == without_operations(&now)?).then_some(plan)
    }

    pub fn current_plan(&self) -> Option<&Planned> {
        if self.working || self.error.is_some() {
            None
        } else {
            self.plan.as_deref()
        }
    }

    pub fn require_plan(&self) -> Result<Arc<Planned>, ApiError> {
        self.current_plan()
            .and_then(|_| self.plan.clone())
            .ok_or_else(|| match &self.error {
                Some(error) => ApiError::invalid(error),
                None => ApiError::new(StatusCode::TOO_EARLY, "Planning is in progress"),
            })
    }

    /// The geometry to draw: the current plan, or the outline of the first one.
    pub fn display_plan(&self) -> Result<Arc<Planned>, ApiError> {
        match &self.outline {
            Some(outline) => Ok(outline.planned.clone()),
            None => self.require_plan(),
        }
    }

    pub fn push_history(stack: &mut VecDeque<(String, Draft)>, item: (String, Draft)) {
        stack.push_back(item);
        if stack.len() > RETAINED_HISTORY {
            stack.pop_front();
        }
    }

    pub fn saved_post(&self, key: &str) -> Option<&Arc<output::Posted>> {
        self.posts
            .iter()
            .find_map(|(id, result)| (id == key).then_some(result))
    }

    pub fn latest_post(&self) -> Option<&Arc<output::Posted>> {
        self.latest_post
            .as_deref()
            .and_then(|key| self.saved_post(key))
    }

    pub fn save_post(&mut self, key: String, posted: output::Posted) {
        self.posts.push_back((key.clone(), Arc::new(posted)));
        self.latest_post = Some(key);
        if self.posts.len() > RETAINED_POSTS {
            self.posts.pop_front();
        }
    }

    pub fn apply_acceptances(&self, verification: &mut Value) {
        apply_acceptances(&self.draft, verification);
    }

    fn retain_stock_reviews(
        &self,
        verification: &Value,
    ) -> Option<BTreeMap<String, BTreeSet<String>>> {
        let mut current: HashMap<_, HashSet<_>> = verification["comparedStockSetups"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|setup| self.draft.stock_reviews.contains_key(*setup))
            .map(|setup| (setup, HashSet::new()))
            .collect();
        if current.is_empty() {
            return None;
        }
        for finding in verification["problems"].as_array().into_iter().flatten() {
            if let (Some(setup), Some(fingerprint)) = (
                finding["setup"].as_str(),
                finding["regionFingerprint"].as_str(),
            ) && let Some(fingerprints) = current.get_mut(setup)
            {
                fingerprints.insert(fingerprint);
            }
        }
        let mut retained = self.draft.stock_reviews.clone();
        retained.retain(|setup, reviews| {
            if let Some(fingerprints) = current.get(setup.as_str()) {
                reviews.retain(|key| {
                    key.strip_prefix("region:")
                        .is_none_or(|fingerprint| fingerprints.contains(fingerprint))
                });
            }
            !reviews.is_empty()
        });
        (retained != self.draft.stock_reviews).then_some(retained)
    }
}

/// Mark findings the operator has already reviewed in this draft as accepted.
pub(crate) fn apply_acceptances(draft: &Draft, verification: &mut Value) {
    for problem in verification["problems"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        if !output::can_accept(problem) {
            continue;
        }
        let reviews = problem["setup"]
            .as_str()
            .and_then(|setup| draft.stock_reviews.get(setup));
        if output::region_review_key(problem)
            .is_some_and(|key| reviews.is_some_and(|known| known.contains(&key)))
        {
            problem["accepted"] = json!(true);
        } else if let Some(review) = output::stock_review(problem) {
            if reviews.is_some_and(|known| known.contains(review))
                || draft.accepted.contains(&format!("stock:{review}"))
            {
                problem["accepted"] = json!(true);
            } else if reviews
                .is_some_and(|known| known.iter().any(|key| !key.starts_with("region:")))
            {
                problem["stockReviewChanged"] = json!(true);
            }
        } else if draft.accepted.contains(&problem_key(problem))
            || (problem["finding"].as_str().is_none()
                && draft.accepted.contains(&legacy_note_key(problem)))
        {
            problem["accepted"] = json!(true);
        }
    }
}

/// What an accepted problem is recorded under.
pub(crate) fn problem_key(problem: &Value) -> String {
    // A typed finding is known by its code and place (`Finding::id`), which
    // is also what the library's post request takes. Rewording it, or an
    // edit that moves its program line or time, keeps the acceptance.
    if let Some(finding) = problem["finding"].as_str() {
        return finding.to_owned();
    }
    // The native region identity is independent of presentation labels.
    problem["noteReview"].as_str().map_or_else(
        || legacy_note_key(problem),
        |review| format!("note:{review}"),
    )
}

fn legacy_note_key(problem: &Value) -> String {
    let mut value = problem.clone();
    if let Some(fields) = value.as_object_mut() {
        // Keep locators and clearer contact labels out of the persisted identity.
        // Remove these first so the original note encoding remains compatible.
        for field in [
            "noteReview",
            "nearestFeature",
            "nearestOp",
            "contactBody",
            "contactStatus",
            "regionFingerprint",
            "regionDescription",
        ] {
            fields.shift_remove(field);
        }
        fields.remove("id");
        fields.remove("accepted");
        fields.remove("line");
    }
    format!("{:x}", Sha256::digest(value.to_string()))
}

impl Session {
    fn touch(&self) {
        if let Ok(mut used) = self.used.lock() {
            *used = Instant::now();
        }
    }

    fn last_used(&self) -> Instant {
        self.used
            .lock()
            .map_or_else(|_| Instant::now(), |used| *used)
    }

    /// A visible page shows this job: a background plan for it moves ahead.
    pub(crate) fn view(&self) {
        self.viewed
            .send_if_modified(|viewed| !std::mem::replace(viewed, true));
    }

    fn new(id: String, rev: u64, draft: Draft, event_log: Option<Arc<EventLog>>) -> Self {
        let events = VecDeque::from([
            json!({"type":"rev", "rev":rev, "state":"planning"}),
            json!({"type":"phase", "rev":rev, "phase":"reading", "pct":0}),
        ]);
        let state = JobState {
            rev,
            draft,
            events,
            last_poll: None,
            built: BuiltPaths::default(),
            partial: None,
            working: true,
            settling: false,
            focus: None,
            cancellation: Arc::default(),
            in_flight: None,
            verifying: false,
            verification_run: VerificationRun::default(),
            part: None,
            analyzed: None,
            plan: None,
            outline: None,
            operation_previews: HashMap::new(),
            plan_revision: None,
            reused_plan: false,
            row_store: Default::default(),
            motion_summary: Arc::default(),
            input: None,
            plan_cache_keys: None,
            error: None,
            read_error: None,
            error_operation: None,
            verification: None,
            verification_error: None,
            verification_pct: 0,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            posts: VecDeque::new(),
            latest_post: None,
            closed: false,
            checked: None,
        };
        Self::with_state(id, state, event_log, None)
    }

    fn with_state(
        id: String,
        state: JobState,
        event_log: Option<Arc<EventLog>>,
        preview: Option<PreviewOf>,
    ) -> Self {
        Self {
            id,
            channel: broadcast::channel(RETAINED_EVENTS).0,
            event_log,
            viewed: watch::Sender::new(false),
            used: Mutex::new(Instant::now()),
            inner: Mutex::new(state),
            preview,
        }
    }

    /// Close a preview: it takes no more edits, and its plan and checks stop.
    pub(crate) fn close(&self, state: &mut JobState) {
        if !state.closed {
            self.record(state.rev, "preview_closed", || json!({}));
        }
        state.closed = true;
        state.stop_work();
        state.verification_run.supersede();
        state.verifying = false;
        state.stop_partial();
    }

    pub fn lock(&self) -> Result<MutexGuard<'_, JobState>, ApiError> {
        self.inner.lock().map_err(ApiError::internal)
    }

    pub(crate) fn record(&self, rev: u64, event: &str, fields: impl FnOnce() -> Value) {
        if let Some(log) = &self.event_log {
            log.server(Some(&self.id), Some(rev), event, fields());
        }
    }

    pub(crate) fn client_snapshot(&self, state: &mut JobState, via: &str) -> Value {
        let mut snapshot = state.snapshot(&self.id);
        snapshot["eventLogEnabled"] = json!(self.event_log.is_some());
        if let Some(of) = &self.preview {
            snapshot["preview"] = json!({"baseId":of.base, "baseRev":of.rev});
        }
        if self.event_log.is_none() {
            return snapshot;
        }
        let observed = ObservedPlan {
            revision: state.rev,
            plan_revision: snapshot["planRevision"].as_u64(),
            planning: state.working,
            plan_failed: state.error.is_some(),
            verification: if state.verification.is_some() {
                "current"
            } else if state.verification_error.is_some() {
                "failed"
            } else if state.verifying {
                "running"
            } else {
                "pending"
            },
        };
        if via != "poll" || state.last_poll.as_ref() != Some(&observed) {
            self.record(state.rev, "job_state", || {
                json!({
                    "via":via, "planning":observed.planning, "plan_failed":observed.plan_failed,
                    "plan_revision":observed.plan_revision, "verification":observed.verification,
                    "verification_pct":state.verification_pct,
                    "readiness":snapshot["readiness"]["state"], "program_empty":snapshot["programEmpty"],
                })
            });
            if via == "poll" {
                state.last_poll = Some(observed);
            }
        }
        snapshot
    }

    fn record_outcomes(&self, state: &JobState, plan: &Planned) {
        let Some(log) = &self.event_log else {
            return;
        };
        let positions: HashMap<_, _> = state
            .draft
            .engine
            .setups
            .iter()
            .flat_map(|setup| state.draft.ordered_operations(&setup.id))
            .enumerate()
            .map(|(index, op)| (op.id.as_str(), index + 1))
            .collect();
        let events = plan.operation_outcomes.iter().filter_map(|outcome| {
            let op_index = positions.get(outcome["id"].as_str()?);
            let (event, stage, reason) = match outcome["status"].as_str()? {
                "planned" => ("op_generated", "Planning", None),
                "unavailable" => ("op_refused", "Strategy", Some("no_strategy")),
                "requested" => ("op_refused", "Setup", Some("no_setup")),
                "refused" => {
                    let diagnostic = &outcome["diagnostic"];
                    let stage = match diagnostic["stage"].as_str() {
                        Some(
                            stage @ ("Selection"
                            | "Orientation"
                            | "Setup"
                            | "Stock"
                            | "Chart"
                            | "Pattern"
                            | "AxisPolicy"
                            | "Admissibility"
                            | "Contact"
                            | "Clearance"
                            | "Smoothing"
                            | "Fitting"
                            | "Linking"
                            | "Validation"
                            | "Contour setup"
                            | "Chamfer setup"
                            | "Chamfer tessellation"),
                        ) => stage,
                        _ => "Planning",
                    };
                    let reason = match diagnostic["code"].as_str() {
                        Some(
                            code @ ("no_tool"
                            | "invalid_selection"
                            | "entry_blocked"
                            | "wear_lead"
                            | "stock_too_large"
                            | "stock_section_limit"
                            | "tool_clearance"
                            | "fixture_clearance"
                            | "stock_clearance"
                            | "machine_clearance"
                            | "machine_collision"
                            | "machine_travel"
                            | "empty_region"
                            | "cutter_too_large"
                            | "motion_removed"
                            | "unreachable"),
                        ) => code,
                        _ => "unspecified",
                    };
                    ("op_refused", stage, Some(reason))
                }
                _ => return None,
            };
            Some(json!({"event":event, "stage":stage, "reason":reason, "op_index":op_index}))
        });
        log.server_batch(Some(&self.id), Some(state.rev), events);
    }

    /// Invalidate the previous revision immediately. Its current native
    /// operation can finish for the cache if only later steps changed.
    pub fn begin_revision(&self, state: &mut JobState, draft: Draft, rev: u64) {
        self.record(state.rev, "plan_superseded", || json!({"by_revision":rev}));
        if state.working {
            self.record(
                state.rev,
                "plan_canceled",
                || json!({"reason":"superseded", "by_revision":rev}),
            );
        }
        if state.verifying {
            self.record(
                state.rev,
                "verification_canceled",
                || json!({"reason":"superseded", "by_revision":rev}),
            );
        }
        state.replace_work(&draft);
        state.settling = state.working;
        state.focus = None;
        state.verification_run.supersede();
        state.verification_run = VerificationRun::default();
        state.stop_partial();
        state.checked = None;
        state.rev = rev;
        // Until the first plan is published its outline stays on screen.
        match &mut state.outline {
            Some(outline) if state.working => {
                outline.draft = draft.clone();
                if draft.engine.setups.is_empty() {
                    outline.draft.reconcile(&outline.planned);
                }
            }
            outline => *outline = None,
        }
        state.draft = draft;
        state.working = true;
        state.verifying = false;
        state.error = None;
        state.error_operation = None;
        state.verification_error = None;
        state.verification = None;
        state.verification_pct = 0;
        state.latest_post = None;
        state.events.clear();
        self.event(state, json!({"type":"rev", "rev":rev, "state":"planning"}));
    }

    fn fail_plan(&self, rev: u64, reason: &str, code: &str, editing: bool) -> Option<Value> {
        if let Ok(mut state) = self.lock()
            && state.accepts_revision(rev)
        {
            state.working = false;
            let reason =
                presentation::DiagnosticLabels::new(Some(&state.draft), state.current_plan())
                    .text(reason);
            self.record(rev, "plan_failed", || {
                let phase = state
                    .events
                    .iter()
                    .rev()
                    .find_map(|event| event["phase"].as_str());
                json!({"stage":phase, "reason":code})
            });
            // The planner announces each operation as it starts it, so the
            // last one announced is the one it failed on.
            state.error_operation = state
                .events
                .iter()
                .rev()
                .find(|event| event["phase"] == "planning" && event["rev"] == rev)
                .and_then(|event| event["op"].as_str())
                .map(str::to_owned);
            state.error = Some(reason.clone());
            self.event(
                &mut state,
                json!({"type":"rev","rev":rev,"state":"error","message":reason}),
            );
            return editing.then(|| self.client_snapshot(&mut state, "edit"));
        }
        None
    }

    pub fn event(&self, state: &mut JobState, event: Value) {
        if event["type"] == "rev" {
            // A reconnect must read the retained objective from the new
            // snapshot, including when this attempt ended without a path.
            state.events.retain(|prior| prior["type"] != "target");
        }
        if self.event_log.is_some() && event["type"] == "rev" {
            self.record(
                state.rev,
                "job_state_published",
                || json!({"state":event["state"], "phase":event["phase"]}),
            );
        }
        state.events.push_back(event.clone());
        if state.events.len() > RETAINED_EVENTS {
            state.events.pop_front();
        }
        let _ = self.channel.send(event);
    }

    pub fn phase(&self, state: &mut JobState, phase: &str, pct: u8) {
        self.event(
            state,
            json!({"type":"phase", "rev":state.rev, "phase":phase, "pct":pct}),
        );
    }

    fn plan_progress(&self, rev: u64, progress: PlanProgress, reusable: bool) -> bool {
        let Ok(mut state) = self.lock() else {
            return false;
        };
        if !state.accepts_revision(rev) || !state.working {
            return false;
        }
        if reusable {
            state.track_operation(progress.operation);
        }
        let start = state.enter_pass(progress.pass);
        // 100 announces the published plan.
        let pct = (100 * progress.done / progress.total.max(1)).min(99);
        state.events.retain(|event| event["op"].is_null());
        self.event(
            &mut state,
            json!({"type":"phase", "rev":rev, "phase":"planning", "pct":pct, "op":progress.operation,
                "done":progress.done, "total":progress.total, "pass":progress.pass, "builtStart":start}),
        );
        true
    }

    fn plan_target(&self, rev: u64, intent: &chipwise_cam::intent::MachiningIntent) {
        let Some(target) = presentation::machining_target(intent) else {
            return;
        };
        let Ok(mut state) = self.lock() else { return };
        if !state.accepts_revision(rev) || !state.working {
            return;
        }
        // Only the current operation's phase survives plan_progress. Keep
        // its most recent proposal alongside it for late subscribers.
        let Some(pass) = state
            .events
            .iter()
            .rev()
            .find(|event| event["phase"] == "planning" && event["op"].is_string())
            .filter(|event| event["rev"] == rev && event["op"] == intent.operation)
            .and_then(|event| event["pass"].as_u64())
        else {
            return;
        };
        state.events.retain(|event| event["type"] != "target");
        self.event(
            &mut state,
            json!({"type":"target", "rev":rev, "pass":pass, "op":intent.operation, "target":target}),
        );
    }

    fn plan_built(&self, rev: u64, built: PlanBuilt, plan_started: Instant) {
        let Ok(frame) = crate::geometry::Frame::from_setup(built.setup) else {
            return;
        };
        let path = built.path.map(|path| Arc::new(path.clone()));
        let Ok(mut state) = self.lock() else { return };
        if !state.accepts_revision(rev) || !state.working {
            return;
        }
        let mut result = presentation::built_result(
            &state.draft,
            built.kind,
            built.outcome,
            built.contacts,
            built.path.map(|path| &**path),
            frame,
        );
        let start = state.enter_pass(built.pass);
        if let Some(setup) = built.setup["id"].as_str() {
            state
                .built
                .setups
                .insert(built.operation.to_owned(), setup.to_owned());
        }
        state.built.version += 1;
        result["built"] = json!(state.built.version);
        result["builtStart"] = json!(start);
        let ops = &mut state.built.ops;
        match ops.iter_mut().find(|(id, ..)| id == built.operation) {
            Some(entry) => *entry = (built.operation.to_owned(), frame, path, result),
            None => ops.push((built.operation.to_owned(), frame, path, result)),
        }
        // Live only: a client that joins later asks /built for all of them,
        // so these never push earlier events out of the replay buffer.
        let version = state.built.version;
        drop(state);
        let _ = self.channel.send(
            json!({"type":"built", "rev":rev, "op":built.operation, "pass":built.pass,
                "builtStart":start}),
        );
        let result = if built.path.is_some() {
            "path"
        } else {
            "refusal"
        };
        log_timing(
            rev,
            format_args!(
                "{} plan to built {result} {version} pass {}",
                self.id, built.pass
            ),
            plan_started,
        );
    }

    pub fn deviation_url(&self, rev: u64) -> String {
        format!("/api/jobs/{}/verify/stock?rev={rev}", self.id)
    }

    fn verify_progress(&self, rev: u64, pct: u8) {
        if let Ok(mut state) = self.lock()
            && state.accepts_revision(rev)
            && state.verifying
            && pct > state.verification_pct
        {
            state.verification_pct = pct;
            self.event(&mut state, json!({"type":"verify", "rev":rev, "pct":pct}));
        }
    }

    pub fn subscribe(&self) -> Result<(VecDeque<Value>, broadcast::Receiver<Value>), ApiError> {
        let state = self.lock()?;
        Ok((state.events.clone(), self.channel.subscribe()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Past the limit, the jobs used longest ago go first, and only those
    /// nothing holds; without a workspace to reopen them from, none go.
    #[test]
    fn idle_jobs_past_the_limit_are_evicted_least_recently_used_first() {
        let session = |n: usize| {
            let id = format!("job-{n}");
            let job = Arc::new(Session::new(
                id.clone(),
                1,
                Draft::new("part.step", &"0".repeat(64)),
                None,
            ));
            std::thread::sleep(Duration::from_millis(2));
            (id, job)
        };
        let jobs =
            || -> HashMap<String, Arc<Session>> { (0..RETAINED_JOBS + 3).map(session).collect() };
        let workspace = tempfile::tempdir().unwrap();
        let app = App::open(Some(workspace.path().into()), None, Some("off".into())).unwrap();
        let mut open = jobs();
        // The oldest is in use and the second oldest was just found again.
        let held = open["job-0"].clone();
        open["job-1"].touch();
        app.evict_idle(&mut open);
        assert_eq!(open.len(), RETAINED_JOBS);
        for gone in ["job-2", "job-3", "job-4"] {
            assert!(!open.contains_key(gone), "{gone}");
        }
        assert!(open.contains_key("job-0") && open.contains_key("job-1"));
        drop(held);

        let memory = App::open(None, None, Some("off".into())).unwrap();
        let mut open = jobs();
        memory.evict_idle(&mut open);
        assert_eq!(open.len(), RETAINED_JOBS + 3);
    }

    /// Previews are never saved, so they go apart from saved jobs: those of
    /// closed tabs past the limit, oldest first, and any idle too long. A
    /// page following a preview's events keeps it however old. A preview
    /// keeps its job in memory, and the job goes once its previews have.
    #[test]
    fn closed_tabs_previews_go_and_a_preview_keeps_its_job() {
        let session = |id: &str| {
            std::thread::sleep(Duration::from_millis(2));
            Session::new(id.into(), 1, Draft::new("part.step", &"0".repeat(64)), None)
        };
        let workspace = tempfile::tempdir().unwrap();
        let app = App::open(Some(workspace.path().into()), None, Some("off".into())).unwrap();
        let base = Arc::new(session("base"));
        let mut open: HashMap<String, Arc<Session>> =
            HashMap::from([("base".into(), base.clone())]);
        for n in 0..RETAINED_JOBS {
            let id = format!("job-{n}");
            open.insert(id.clone(), Arc::new(session(&id)));
        }
        for n in 0..RETAINED_PREVIEWS + 2 {
            let mut preview = session(&format!("preview-{n}"));
            preview.preview = Some(PreviewOf {
                base: base.id.clone(),
                rev: 1,
                _job: base.clone(),
                _replays: app.pin_replays(&base.id, 1),
            });
            open.insert(preview.id.clone(), Arc::new(preview));
        }
        drop(base);
        let stale = || {
            Instant::now()
                .checked_sub(PREVIEW_IDLE + Duration::from_secs(1))
                .expect("a clock older than the idle limit")
        };

        // The oldest preview's page is open; two closed tabs' previews go.
        let (_, page) = open["preview-0"].subscribe().unwrap();
        app.evict_idle(&mut open);
        for (id, kept) in [
            ("preview-0", true),
            ("preview-1", false),
            ("preview-2", false),
            ("preview-3", true),
            ("preview-5", true),
            // The oldest saved job has previews: the next oldest goes.
            ("base", true),
            ("job-0", false),
            ("job-1", true),
        ] {
            assert_eq!(open.contains_key(id), kept, "{id}");
        }

        // Under the limit only previews idle too long go, unless followed.
        *open["preview-0"].used.lock().unwrap() = stale();
        *open["preview-3"].used.lock().unwrap() = stale();
        app.evict_idle(&mut open);
        assert!(open.contains_key("preview-0"));
        assert!(!open.contains_key("preview-3"));
        drop(page);
        app.evict_idle(&mut open);
        assert!(!open.contains_key("preview-0"));

        // Once its previews are gone the job is an idle saved job again.
        open.retain(|_, job| job.preview.is_none());
        open.insert("job-new".into(), Arc::new(session("job-new")));
        app.evict_idle(&mut open);
        assert!(!open.contains_key("base"));
        assert_eq!(open.len(), RETAINED_JOBS);
    }

    #[test]
    fn recent_jobs_lists_edited_jobs_latest_first() {
        let workspace = tempfile::tempdir().unwrap();
        let save = |id: Uuid, rev: u64, file: &str, ops: usize| {
            let draft =
                json!({"engine":{"step":{"filename":file}, "operations":vec![json!({}); ops]}});
            fs::write(
                workspace.path().join(format!("{id}.job.json")),
                serde_json::to_vec(&json!({"rev":rev, "draft":draft})).unwrap(),
            )
            .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let (older, untouched, newer) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        save(older, 4, "bracket.step", 3);
        save(untouched, 1, "fresh.step", 0);
        save(newer, 2, "mold.step", 1);
        let app = App::open(Some(workspace.path().into()), None, None).unwrap();
        let recent = app.recent_jobs(8);
        let listed: Vec<_> = recent
            .iter()
            .map(|job| (job["file"].clone(), job["toolpaths"].clone()))
            .collect();
        assert_eq!(
            listed,
            [
                (json!("mold.step"), json!(1)),
                (json!("bracket.step"), json!(3))
            ]
        );
        assert_eq!(recent[0]["jobId"], json!(newer.to_string()));
    }

    #[tokio::test]
    async fn downloaded_draft_only_reports_settled_operation_results() {
        use axum::{
            body::{Body, to_bytes},
            http::Request,
        };
        use tower::ServiceExt;

        let app = App::open(None, None, None).unwrap();
        let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let part = chipwise_cam::analyse_step(cube).unwrap();
        let mut draft = crate::authored::draft("cube.step", &part, false);
        let facing = draft.engine.operations[0].id.clone();
        let other = draft.engine.operations[1].id.clone();
        draft
            .edit(
                "edit",
                Some(&facing),
                &json!({"enabled":false}),
                None,
                &part,
            )
            .unwrap();

        let job = Arc::new(Session::new("download".into(), 1, draft, None));
        app.jobs.lock().unwrap().insert(job.id.clone(), job.clone());
        let router = crate::api::router_for(app.clone());
        let download = || {
            let router = router.clone();
            async move {
                let response = router
                    .oneshot(
                        Request::builder()
                            .uri("/api/jobs/download/file")
                            .header("host", "127.0.0.1:8737")
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::OK);
                let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
                    .await
                    .unwrap();
                crate::draft::read_draft(serde_json::from_slice(&bytes).unwrap()).unwrap()
            }
        };
        let row = |draft: &Draft, id: &str| {
            draft
                .engine
                .operations
                .iter()
                .find(|op| op.id == id)
                .unwrap()
                .clone()
        };
        app.analyze(&job, 1, "cube", cube).unwrap();
        app.plan(&job, 1, false).unwrap();

        let ready = download().await;
        assert_eq!(row(&ready, &facing).status.as_deref(), Some("disabled"));
        assert_eq!(row(&ready, &other).status.as_deref(), Some("planned"));

        {
            let mut state = job.lock().unwrap();
            let mut draft = state.draft.clone();
            for (id, enabled) in [(&facing, true), (&other, false)] {
                draft
                    .edit("edit", Some(id), &json!({"enabled":enabled}), None, &part)
                    .unwrap();
            }
            job.begin_revision(&mut state, draft, 2);
            assert_eq!(
                row(&state.draft, &facing).status.as_deref(),
                Some("disabled")
            );
            assert_eq!(row(&state.draft, &other).status.as_deref(), Some("planned"));
        }
        let pending = download().await;
        assert!(row(&pending, &facing).enabled);
        assert!(!row(&pending, &other).enabled);
        assert!(pending.ops[&facing].enabled_edited);
        assert!(pending.ops[&other].enabled_edited);
        for op in &pending.engine.operations {
            assert_eq!(op.status, None, "{}", op.name);
            assert_eq!(op.reason, None, "{}", op.name);
            assert!(op.calculated.is_none() && op.params.is_null() && op.readouts.is_null());
            assert!(op.regions.is_empty() && op.tool_ids.is_empty());
            assert!(op.planned_order.is_none());
        }

        let independent = Arc::new(Session::new("reopened".into(), 1, pending, None));
        app.analyze(&independent, 1, "cube", cube).unwrap();
        app.plan(&independent, 1, false).unwrap();
        let reopened = &independent.lock().unwrap().draft;
        assert_eq!(row(reopened, &facing).status.as_deref(), Some("planned"));
        assert_eq!(row(reopened, &other).status.as_deref(), Some("disabled"));

        {
            let mut state = job.lock().unwrap();
            // Reinstating the old inputs, as Undo does, does not publish the old plan.
            job.begin_revision(&mut state, ready, 3);
        }
        assert_eq!(row(&download().await, &other).status, None);
        app.plan(&job, 3, true).unwrap();
        assert_eq!(
            row(&download().await, &other).status.as_deref(),
            Some("planned")
        );

        {
            let mut state = job.lock().unwrap();
            let mut draft = state.draft.clone();
            draft.settings["stock"] = json!({"mode":"explicit","min":[1.,1.,1.],"max":[0.,0.,0.]});
            job.begin_revision(&mut state, draft, 4);
        }
        let error = app.plan(&job, 4, true).unwrap_err();
        job.fail_plan(4, &error, "test", true).unwrap();
        assert!(job.lock().unwrap().snapshot(&job.id)["planError"].is_object());
        let failed = download().await;
        assert_eq!(failed.settings["stock"]["mode"], "explicit");
        assert_eq!(row(&failed, &other).status, None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_part_is_shown_while_its_first_plan_waits() {
        use axum::{
            body::{Body, to_bytes},
            http::Request,
        };
        use tower::ServiceExt;

        let app = App::open(None, None, None).unwrap();
        let permit = app.planners.hold_all().await;
        let _verification_permit = app.verifiers.acquire().await.unwrap();
        let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let job = open_program(&app, "cube.step", cube, false);
        let router = crate::api::router_for(app.clone());
        let request = |method, tail, expected| {
            let router = router.clone();
            let request = Request::builder()
                .method(method)
                .uri(format!("/api/jobs/{}{tail}", job.id))
                .header("host", "127.0.0.1:8737")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap();
            async move {
                let response = router.oneshot(request).await.unwrap();
                let status = response.status();
                let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
                    .await
                    .unwrap();
                assert_eq!(status, expected, "{}", String::from_utf8_lossy(&bytes));
                serde_json::from_slice::<Value>(&bytes).unwrap()
            }
        };
        let (mut events, mut live) = {
            let (past, live) = job.subscribe().unwrap();
            (Vec::from(past), live)
        };
        let analyzed = |event: &Value| event["phase"] == "features" && event["pct"] == 100;
        while !events.iter().any(analyzed) {
            events.push(live.recv().await.unwrap());
        }
        let planned_kinds = {
            let state = job.lock().unwrap();
            let shown = state.snapshot(&job.id);
            assert_eq!(shown["planning"], true);
            assert_eq!(shown["outline"], true);
            assert_eq!(shown["planRevision"], Value::Null);
            assert_eq!(shown["programEmpty"], false);
            assert_eq!(shown["readiness"]["state"], "checking");
            assert_eq!(shown["verification"]["current"], false);
            assert_eq!(shown["readiness"]["unfinished"], json!([]));
            assert_eq!(shown["readiness"]["notes"], json!([]));
            let setup = shown["setups"][0]["id"].as_str().unwrap();
            let sheet = crate::output::setup_sheet(
                shown.clone(),
                None,
                None,
                "",
                presentation::libraries(),
            )
            .unwrap();
            assert_eq!(sheet.status.label, "DRAFT — NOT POSTED");
            assert_eq!(sheet.status.sentences, ["Planning is still pending."]);
            let part = state.part.clone().unwrap();
            let outline = state.display_plan().unwrap();
            for layer in ["part", "stock", "fixtures"] {
                crate::geometry::mesh(
                    &part,
                    &outline,
                    &state.draft.engine.bodies,
                    layer,
                    Some(setup),
                )
                .unwrap();
            }
            assert!(state.require_plan().is_err(), "an outline has no toolpaths");
            let saved: Vec<_> = state
                .draft
                .engine
                .operations
                .iter()
                .map(|op| &op.id)
                .collect();
            let displayed: Vec<_> = outline.job.operations.iter().map(|op| &op.id).collect();
            assert_eq!(
                saved, displayed,
                "the outline preserves every authored operation"
            );
            kinds(&shown)
        };
        assert!(!planned_kinds.is_empty());
        request("POST", "/post", StatusCode::TOO_EARLY).await;

        drop(permit);
        let ready = |event: &Value| event["type"] == "rev" && event["state"] == "ready";
        while !events.iter().any(ready) {
            events.push(live.recv().await.unwrap());
        }
        let progress: Vec<_> = events
            .iter()
            .filter(|event| event["phase"] == "planning" && event["op"].is_string())
            .collect();
        assert!(progress.len() > 1, "each planned operation is reported");
        let first = events
            .iter()
            .position(|event| event["type"] == "target")
            .expect("resolved target");
        let proposal = &events[first];
        let started = events[..first]
            .iter()
            .rev()
            .find(|event| event["phase"] == "planning" && event["op"].is_string())
            .expect("progress before resolution");
        for key in ["rev", "op", "pass"] {
            assert_eq!(proposal[key], started[key], "{key}");
        }
        assert_eq!(proposal["target"]["operation"], proposal["op"]);
        assert!(
            events[first + 1..]
                .iter()
                .any(|event| event["type"] == "built" && event["op"] == proposal["op"])
        );
        assert!(
            events
                .iter()
                .any(|event| event["type"] == "built" && event["op"].is_string()),
            "each toolpath is handed over as soon as it is made"
        );
        assert!(progress.iter().all(|event| {
            event["pct"].as_u64().unwrap() < 100
                && event["done"].as_u64().unwrap() < event["total"].as_u64().unwrap()
        }));
        assert!(
            progress
                .windows(2)
                .all(|pair| pair[0]["pass"] != pair[1]["pass"]
                    || pair[0]["done"].as_u64() < pair[1]["done"].as_u64())
        );
        {
            let state = job.lock().unwrap();
            let shown = state.snapshot(&job.id);
            assert_eq!(shown["outline"], false);
            assert_eq!(kinds(&shown), planned_kinds);
            assert_eq!(shown["planning"], false);
            assert_eq!(shown["verification"]["current"], false);
            assert_eq!(shown["readiness"]["state"], "checking");
            let row = shown["setups"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|setup| setup["ops"].as_array().unwrap())
                .find(|row| row["id"] == proposal["op"])
                .unwrap();
            let latest = events
                .iter()
                .rev()
                .find(|event| event["type"] == "target" && event["op"] == row["id"])
                .unwrap();
            assert_eq!(row["readouts"]["machiningTarget"], latest["target"]);
            assert!(state.events.iter().all(|event| event["type"] != "target"));
            assert!(
                state
                    .events
                    .iter()
                    .filter(|event| event["op"].is_string())
                    .count()
                    <= 1,
                "progress must not push earlier events out of the replay buffer"
            );
        }
        assert!(app.start_verification(&job, 1));
        let preview = request("POST", "/post", StatusCode::OK).await;
        assert_eq!(preview["export"]["state"], "checking");
        assert_eq!(preview["export"]["eligible"], false);
        assert_eq!(
            preview["export"]["blockedReasons"],
            json!(["Run verification for the current job revision"])
        );
        let sheet = request("GET", "/setup-sheet.json", StatusCode::OK).await;
        assert_eq!(sheet["status"]["label"], "DRAFT — NOT POSTED");
        assert_eq!(
            sheet["status"]["sentences"],
            json!(["Verification is still pending."])
        );

        app.publish_verification(&job, 1, Err("Check failed".into()));
        assert!(job.lock().unwrap().latest_post().is_none());
        let blocked = request("POST", "/post", StatusCode::OK).await;
        assert_eq!(blocked["export"]["state"], "blocked");
        assert_eq!(blocked["export"]["eligible"], false);
        assert_ne!(blocked["postKey"], preview["postKey"]);
        let sheet = request("GET", "/setup-sheet.json", StatusCode::OK).await;
        assert_eq!(sheet["status"]["label"], "NOT READY — DO NOT RUN");
        assert_eq!(sheet["status"]["sentences"][0], "Check failed.");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_edit_stops_the_running_plan_and_only_the_latest_is_published() {
        // The live channel keeps only the newest events, and a loaded host
        // emits more progress than it holds, so the outcome is read from the
        // lossless event log instead.
        let root = tempfile::tempdir().unwrap();
        let (registry, started, finish) = held_facing();
        let app = App::open(None, Some(registry), Some(root.path().to_owned())).unwrap();
        let bytes = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let job = open_program(&app, "cube.step", bytes, false);
        running(started).await;
        let revise = |rev| {
            let mut state = job.lock().unwrap();
            assert!(state.working);
            let running = state.cancellation.clone();
            let draft = state.editable_draft().clone();
            assert!(!draft.engine.operations.is_empty());
            job.begin_revision(&mut state, draft, rev);
            assert!(running.is_cancelled() && !state.cancellation.is_cancelled());
            assert_eq!(state.snapshot(&job.id)["outline"], true);
            drop(state);
            app.start_plan(&job, rev, None, "edit")
        };
        let second = revise(2);
        let third = revise(3);
        finish.send(()).unwrap();
        assert!(second.await.unwrap().is_none());
        let snapshot = third.await.unwrap().unwrap();
        assert_eq!(snapshot["planRevision"], 3);
        assert_eq!(snapshot["outline"], false);
        let rows = fs::read_to_string(root.path().join(&job.id).join("events.jsonl")).unwrap();
        let rows: Vec<Value> = rows
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let published = |state: &str| {
            rows.iter()
                .filter(|row| row["event"] == "job_state_published" && row["state"] == state)
                .map(|row| row["revision"].as_u64().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(published("ready"), [3]);
        assert_eq!(published("error"), Vec::<u64>::new());
        // Nothing was planned for the revision that was replaced while it settled.
        let started = rows
            .iter()
            .filter(|row| row["event"] == "plan_started")
            .map(|row| row["revision"].as_u64().unwrap())
            .collect::<Vec<_>>();
        assert!(!started.contains(&2), "{started:?}");
        assert!(started.contains(&3), "{started:?}");
    }

    fn kinds(snapshot: &Value) -> Vec<String> {
        snapshot["setups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|setup| setup["ops"].as_array().unwrap())
            .map(|op| format!("{} {}", op["id"], op["kind"]))
            .collect()
    }

    /// After a restart, a saved job resumed by some other request (a tab
    /// left open) waits for the job being opened now, which plans first.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_resumed_saved_job_plans_after_the_job_being_opened() {
        let workspace = tempfile::tempdir().unwrap();
        let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let saved = {
            let app = App::open(Some(workspace.path().to_owned()), None, None).unwrap();
            open_program(&app, "saved.step", cube, false).id.clone()
        };
        let app = App::open(Some(workspace.path().to_owned()), None, None).unwrap();
        let held = app.planners.hold_all().await;
        let resumed = app.find(&saved).unwrap();
        let opened = open_program(&app, "cube.step", cube, false);
        drop(held);
        let planned = |job: &Arc<Session>| job.lock().unwrap().plan_revision.is_some();
        let deadline = Instant::now() + Duration::from_secs(120);
        while !planned(&opened) {
            assert!(
                !planned(&resumed),
                "the resumed job planned before the opened one"
            );
            assert!(Instant::now() < deadline, "the opened job never planned");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        while !planned(&resumed) {
            assert!(
                Instant::now() < deadline,
                "the resumed job never planned after it"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// A strategy that stands still the first time it is planned, until the
    /// test lets it go. A plan is then known to be running without a slow
    /// part.
    struct Held {
        started: Mutex<Option<std::sync::mpsc::Sender<()>>>,
        release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    }

    impl chipwise_cam::engine::NextPlanner for Held {
        fn plan(
            &self,
            _: chipwise_cam::engine::NextPlanInput<'_>,
            _: &chipwise_cam::engine::PlanChain<'_>,
        ) -> Result<chipwise_cam::engine::PlannedOperation, chipwise_cam::engine::NextPlanError>
        {
            let held = self.started.lock().unwrap().take();
            if let Some(started) = held {
                started.send(()).unwrap();
                let release = self.release.lock().unwrap().take().unwrap();
                release.recv_timeout(Duration::from_secs(60)).unwrap();
            }
            Ok(Default::default())
        }
    }

    /// Make `kind` a [`Held`] strategy in the registry. Returns when its
    /// first plan started and the handle that lets it finish.
    fn hold(
        registry: &mut NextRegistry,
        kind: &str,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (started, running) = std::sync::mpsc::channel();
        let (finish, release) = std::sync::mpsc::channel();
        registry.register(
            kind,
            Held {
                started: Mutex::new(Some(started)),
                release: Mutex::new(Some(release)),
            },
        );
        (running, finish)
    }

    /// A registry whose only strategy is a held facing.
    fn held_facing() -> (
        NextRegistry,
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let mut registry = NextRegistry::default();
        let (running, finish) = hold(&mut registry, chipwise_cam::spec::targets::FACING.as_str());
        (registry, running, finish)
    }

    /// Save one cube job per name in the workspace, as a server that has
    /// since stopped would have left them.
    fn saved_cubes<const N: usize>(workspace: &Path, names: [&str; N]) -> [String; N] {
        let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let app = App::open(
            Some(workspace.to_owned()),
            Some(NextRegistry::default()),
            None,
        )
        .unwrap();
        names.map(|name| open_program(&app, name, cube, false).id.clone())
    }

    async fn running(started: std::sync::mpsc::Receiver<()>) {
        tokio::task::spawn_blocking(move || started.recv_timeout(Duration::from_secs(60)))
            .await
            .unwrap()
            .expect("the held plan started");
    }

    /// A job being opened stops a resumed job's plan that is already
    /// running; the resumed job plans again once the opened one is done.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_opened_job_takes_the_planner_from_a_running_resumed_plan() {
        let workspace = tempfile::tempdir().unwrap();
        let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let [saved] = saved_cubes(workspace.path(), ["saved.step"]);
        let (registry, started, finish) = held_facing();
        let app = App::open(Some(workspace.path().to_owned()), Some(registry), None).unwrap();
        let resumed = app.find(&saved).unwrap();
        running(started).await;
        let stopped = resumed.lock().unwrap().cancellation.clone();
        let opened = open_program(&app, "cube.step", cube, false);
        assert!(stopped.is_cancelled(), "the running plan was not stopped");
        finish.send(()).unwrap();
        let planned = |job: &Arc<Session>| job.lock().unwrap().plan_revision.is_some();
        let deadline = Instant::now() + Duration::from_secs(60);
        while !planned(&opened) {
            assert!(!planned(&resumed), "the resumed plan kept the planner");
            assert!(Instant::now() < deadline, "the opened job never planned");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        while !planned(&resumed) {
            assert!(
                Instant::now() < deadline,
                "the resumed job never planned again"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(resumed.lock().unwrap().error.is_none());
    }

    /// A toolpath can be simulated, stock and all, as soon as it is made,
    /// while the rest of the job is still being planned.
    #[tokio::test(flavor = "multi_thread")]
    async fn toolpaths_made_so_far_simulate_before_the_plan_is_done() {
        // Facing is planned for real. The floor finish after it is held, so
        // the plan is known to be unfinished with one toolpath made.
        let mut registry = NextRegistry::with_builtin_strategies();
        let (started, finish) = hold(
            &mut registry,
            chipwise_cam::spec::targets::FLAT_FINISH.as_str(),
        );
        let app = App::open(None, Some(registry), None).unwrap();
        let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let job = open_program(&app, "cube.step", cube, false);
        running(started).await;
        let (rev, planned, simulations, part, built) = {
            let mut state = job.lock().unwrap();
            assert!(state.working, "the plan is still being made");
            let built: Vec<_> = state.built.ops.iter().map(|(op, ..)| op.clone()).collect();
            let rev = state.rev;
            let part = state.part.clone().unwrap();
            let partial = state.partial_simulation(&app).unwrap();
            (
                rev,
                partial.planned.clone(),
                partial.simulations.clone(),
                part,
                built,
            )
        };
        let setup = planned
            .programs
            .iter()
            .find(|p| !p.toolpaths.is_empty())
            .unwrap()
            .setup
            .clone();
        let simulation = tokio::task::spawn_blocking(move || {
            simulations
                .playback(rev, &setup, &part, &planned)
                .map_err(|e| e.to_string())
        })
        .await
        .unwrap()
        .unwrap();
        let labels = presentation::DiagnosticLabels::new(None, None);
        let manifest = simulation.manifest(rev, "s", String::new(), 64, None, &labels);
        let simulated: Vec<_> = manifest["ops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|op| op["id"].as_str().unwrap().to_owned())
            .collect();
        assert!(!simulated.is_empty());
        assert!(
            simulated.iter().all(|op| built.contains(op)),
            "{simulated:?} {built:?}"
        );
        assert!(manifest["total"].as_f64().unwrap() > 0.);
        {
            // A whole-job retry of this revision cannot inherit any
            // earlier path or lend its stock to a new prefix.
            let mut state = job.lock().unwrap();
            let first = state.built.version;
            assert_eq!(state.built.ops.last().unwrap().3["built"], first);
            assert_eq!(state.enter_pass(0), 1);
            let old = state.partial.as_ref().unwrap().simulations.clone();
            assert!(old.is_current());
            assert_eq!(state.enter_pass(1), first + 1);
            assert!(!old.is_current());
            assert!(state.built.ops.is_empty());
            assert!(state.partial_simulation(&app).is_err());
            state.cancellation.cancel();
        }
        finish.send(()).unwrap();
    }

    /// From #209: the simulation plays as soon as the toolpaths are made. It
    /// does not wait for the plan to be verified, and what verification
    /// finds is added to the same playback afterwards.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_simulation_plays_before_the_plan_is_verified() {
        use axum::{
            body::{Body, to_bytes},
            http::Request,
        };
        use tower::ServiceExt;

        let app = App::open(None, None, None).unwrap();
        // Nothing is verified while this is held.
        let verifier = app.verifiers.clone().acquire_owned().await.unwrap();
        let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let job = open_program(&app, "cube.step", cube, false);
        let (past, mut live) = job.subscribe().unwrap();
        let mut ready = past
            .iter()
            .any(|event| event["type"] == "rev" && event["state"] == "ready");
        while !ready {
            let event = live.recv().await.unwrap();
            ready = event["type"] == "rev" && event["state"] == "ready";
        }
        let router = crate::api::router_for(app.clone());
        let get = |uri: String| {
            let router = router.clone();
            async move {
                let request = Request::builder()
                    .uri(uri)
                    .header("host", "127.0.0.1:8737")
                    .body(Body::empty())
                    .unwrap();
                let response = router.oneshot(request).await.unwrap();
                let status = response.status();
                let bytes = to_bytes(response.into_body(), 64 * 1024 * 1024)
                    .await
                    .unwrap();
                assert_eq!(
                    status,
                    StatusCode::OK,
                    "{}",
                    String::from_utf8_lossy(&bytes)
                );
                bytes
            }
        };
        let manifest = || async {
            let uri = format!("/api/jobs/{}/sim?resolution=32", job.id);
            serde_json::from_slice::<Value>(&get(uri).await).unwrap()
        };

        let playing = manifest().await;
        {
            let state = job.lock().unwrap();
            assert!(state.verifying, "the check waits its turn");
            assert!(state.verification.is_none());
        }
        assert_eq!(playing["verified"], false);
        assert_eq!(playing["source"], "planned");
        assert!(playing["total"].as_f64().unwrap() > 0.);
        assert!(playing["segments"]["count"].as_u64().unwrap() > 0);
        assert!(playing["ops"].as_array().unwrap().len() > 1);
        assert!(playing["summary"]["remainingMm3"].as_f64().unwrap() > 0.);
        // What went wrong is the check's to say, and it has not said yet.
        assert_eq!(playing["problems"], json!([]));
        assert!(playing["summary"]["collisions"].is_null());
        assert!(playing["summary"]["gougeMaxMm"].is_null());
        assert!(playing["summary"]["leftoverMaxMm"].is_null());
        assert!(playing["machineTotal"].is_null());
        let volume = get(playing["volume"]["url"].as_str().unwrap().to_owned()).await;
        assert!(!volume.is_empty(), "the stock plays too");

        drop(verifier);
        let run = job.lock().unwrap().verification_run();
        run.wait_for_report().await;
        let checked = manifest().await;
        assert_eq!(checked["verified"], true);
        assert_eq!(checked["summary"]["collisions"], 0);
        assert_eq!(checked["summary"]["gougeMaxMm"], 0.0);
        // The check adds to the playback; it does not replace what plays.
        assert_eq!(checked["segments"], playing["segments"]);
        assert_eq!(checked["total"], playing["total"]);
        assert_eq!(checked["volume"], playing["volume"]);
        for (after, before) in checked["ops"]
            .as_array()
            .unwrap()
            .iter()
            .zip(playing["ops"].as_array().unwrap())
        {
            assert_eq!(after["id"], before["id"]);
            assert_eq!(after["t0"], before["t0"]);
            assert_eq!(after["t1"], before["t1"]);
        }
        // Each finding the check timed sits on the playback's clock.
        let total = checked["total"].as_f64().unwrap();
        for problem in checked["problems"].as_array().unwrap() {
            if let Some(t) = problem["t"].as_f64() {
                assert!((0. ..=total).contains(&t), "{problem}");
            }
        }
    }

    /// After an edit the setup it was made in, the one on screen, plays
    /// first. The setup before it plays too, as its stock is needed, but is
    /// published after it.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_edited_setup_plays_before_the_other_setup() {
        use axum::{
            body::{Body, to_bytes},
            http::{Request, header},
        };
        use tower::ServiceExt;

        let root = tempfile::tempdir().unwrap();
        let app = App::open(None, None, Some(root.path().to_owned())).unwrap();
        let flip = include_bytes!("../../../cam/fixtures/coupons/flip.step");
        let job = open_program(&app, "flip.step", flip, true);
        let (past, mut live) = job.subscribe().unwrap();
        let mut ready = past
            .iter()
            .any(|event| event["type"] == "rev" && event["state"] == "ready");
        while !ready {
            let event = live.recv().await.unwrap();
            ready = event["type"] == "rev" && event["state"] == "ready";
        }
        let (rev, snapshot) = {
            let state = job.lock().unwrap();
            (state.rev, state.snapshot(&job.id))
        };
        let machined: Vec<_> = snapshot["setups"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|setup| setup["ops"].as_array().is_some_and(|ops| !ops.is_empty()))
            .collect();
        assert_eq!(
            machined.len(),
            2,
            "the flip coupon is machined from both sides"
        );
        let edited = machined[1];
        let op = edited["ops"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["params"]["feed"]["value"].as_f64().is_some())
            .expect("the second side has a fed toolpath");
        let feed = op["params"]["feed"]["value"].as_f64().unwrap() * 0.9;
        let request = Request::builder()
            .method("PATCH")
            .uri(format!(
                "/api/jobs/{}/ops/{}",
                job.id,
                op["id"].as_str().unwrap()
            ))
            .header(header::HOST, "127.0.0.1:8737")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::IF_MATCH, format!("\"{rev}\""))
            .header("prefer", "respond-async")
            .body(Body::from(json!({"params":{"feed":feed}}).to_string()))
            .unwrap();
        let response = crate::api::router_for(app.clone())
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 16 * 1024 * 1024)
            .await
            .unwrap();
        assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));

        // The lossless event log, as the live channel keeps only the newest.
        let log = root.path().join(&job.id).join("events.jsonl");
        let deadline = Instant::now() + Duration::from_secs(300);
        let published = loop {
            let rows = fs::read_to_string(&log).unwrap_or_default();
            let published: Vec<String> = rows
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .filter(|row| row["event"] == "playback_published" && row["revision"] == rev + 1)
                .map(|row| row["setup"].as_str().unwrap().to_owned())
                .collect();
            if published.len() == 2 {
                break published;
            }
            assert!(
                Instant::now() < deadline,
                "playbacks were not published: {published:?}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(
            published,
            [
                edited["id"].as_str().unwrap(),
                machined[0]["id"].as_str().unwrap()
            ]
        );
    }

    /// A feed edit preserves the programmed chords swept against the part.
    /// The controller's rounding across their corners may change with speed.
    #[tokio::test(flavor = "multi_thread")]
    async fn verification_after_an_edit_sweeps_only_new_motion_against_the_part() {
        use axum::{
            body::{Body, to_bytes},
            http::{Request, header},
        };
        use tower::ServiceExt;

        let app = App::open(None, None, None).unwrap();
        let cube = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let job = open_program(&app, "cube.step", cube, false);
        let (past, mut live) = job.subscribe().unwrap();
        let mut ready = past
            .iter()
            .any(|event| event["type"] == "rev" && event["state"] == "ready");
        while !ready {
            let event = live.recv().await.unwrap();
            ready = event["type"] == "rev" && event["state"] == "ready";
        }
        let verified = || async {
            let run = job.lock().unwrap().verification_run();
            run.wait_for_report().await;
            let state = job.lock().unwrap();
            let report = state.verification.clone().expect("a report");
            (state.rev, report)
        };
        let part_rows = |report: &Value| -> Vec<Value> {
            report["problems"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|problem| problem["kind"] == "gouge")
                .map(|problem| json!([problem["code"], problem["op"], problem["xyz"]]))
                .collect()
        };
        let (rev, first) = verified().await;
        let (reused, swept) = app.replay_memo.gouges.counts();
        assert_eq!(reused, 0, "nothing to reuse the first time");
        assert!(swept > 0, "every cutting chord was swept");
        let (reused, certified) = app.replay_memo.blends.counts();
        assert_eq!(reused, 0);
        assert!(certified > 0, "blending was certified for some operation");
        let playback = || {
            let state = job.lock().unwrap();
            let plan = state.require_plan().unwrap();
            let setup = &plan.programs[0].setup;
            let simulations = app.replayed(&job.id, state.rev).unwrap();
            let played = simulations
                .playback(state.rev, setup, state.part.as_ref().unwrap(), &plan)
                .unwrap();
            let labels = presentation::DiagnosticLabels::new(None, Some(&plan));
            played.manifest(state.rev, setup, String::new(), 64, None, &labels)
        };
        let initial = playback();

        let snapshot = job.lock().unwrap().snapshot(&job.id);
        let facing = snapshot["setups"][0]["ops"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["kind"] == chipwise_cam::spec::targets::FACING)
            .expect("the cube is faced");
        let feed = facing["params"]["feed"]["value"].as_f64().unwrap() * 0.9;
        let request = Request::builder()
            .method("PATCH")
            .uri(format!(
                "/api/jobs/{}/ops/{}",
                job.id,
                facing["id"].as_str().unwrap()
            ))
            .header(header::HOST, "127.0.0.1:8737")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::IF_MATCH, format!("\"{rev}\""))
            .body(Body::from(json!({"params":{"feed":feed}}).to_string()))
            .unwrap();
        let response = crate::api::router_for(app.clone())
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 16 * 1024 * 1024)
            .await
            .unwrap();
        assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));

        let (edited, second) = verified().await;
        assert_eq!(edited, rev + 1);
        // The toolpaths whose posted stretch did not change keep their
        // findings whole; the chords of the rest are answered from the first
        // verification.
        let (now_reused, now_swept) = app.replay_memo.gouges.counts();
        assert_eq!(now_swept, swept, "no chord was swept again");
        assert!(
            (1..=swept).contains(&now_reused),
            "the edited toolpath's chords were answered from the first verification: {now_reused}"
        );
        // Only facing can have new rounding chords. Its answer, and every
        // reused answer, must agree with certifying the edited program afresh.
        let (hits, now_certified) = app.replay_memo.blends.counts();
        assert_eq!(hits + now_certified, 2 * certified);
        assert!(
            now_certified <= certified + 1,
            "unchanged operations were rechecked"
        );
        let (part, plan) = {
            let state = job.lock().unwrap();
            (state.part.clone().unwrap(), state.require_plan().unwrap())
        };
        let program = &plan.programs[0];
        let replays = app.replayed(&job.id, edited).unwrap();
        let replay = replays.completed(&program.setup).unwrap();
        let warm = replay.lowering.as_ref().unwrap().certified();
        let labels = presentation::DiagnosticLabels::new(None, Some(&plan));
        let (_, fresh) = chipwise::post::post_setup_for_replay(
            &part,
            &plan,
            program,
            &output::operation_names(&labels, program),
            &AtomicBool::new(false),
            None,
        )
        .unwrap();
        // Serialization skips the per-operation certificates and warnings.
        let fresh = fresh.certified();
        assert_eq!(warm.path_mode, fresh.path_mode);
        assert_eq!(warm.exact_operations, fresh.exact_operations);
        assert_eq!(warm.operation_blend_caps_mm, fresh.operation_blend_caps_mm);
        assert_eq!(warm.unchecked_blends, fresh.unchecked_blends);
        let after = playback();
        assert_ne!(initial["segments"]["feed"], after["segments"]["feed"]);
        assert_ne!(initial["segments"]["t1"], after["segments"]["t1"]);
        for field in ["from", "to", "arc", "op", "tool", "kind"] {
            assert_eq!(initial["segments"][field], after["segments"][field]);
        }
        assert_eq!(initial["volume"], after["volume"]);
        if app.replay_memo.is_enabled() {
            assert!(initial["volume"]["key"].is_string());
            assert!(app.replay_memo.trace_stats()["playback_stock"].hits > 0);
        }
        assert_eq!(part_rows(&second), part_rows(&first));
    }

    /// After a restart every open tab resumes its saved job the same way. The
    /// one a visible page shows plans first, stopping a background tab's
    /// plan that already started; that one plans again afterwards.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_resumed_job_on_screen_plans_before_background_tabs_jobs() {
        let workspace = tempfile::tempdir().unwrap();
        let [background, on_screen] =
            saved_cubes(workspace.path(), ["background.step", "on-screen.step"]);
        let (registry, started, finish) = held_facing();
        let app = App::open(Some(workspace.path().to_owned()), Some(registry), None).unwrap();
        let background = app.find(&background).unwrap();
        running(started).await;
        let stopped = background.lock().unwrap().cancellation.clone();
        let on_screen = app.find(&on_screen).unwrap();
        // Let it join the queue behind the running plan before it is shown.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!stopped.is_cancelled(), "a job nobody looks at took over");
        on_screen.view();
        let deadline = Instant::now() + Duration::from_secs(60);
        while !stopped.is_cancelled() {
            assert!(
                Instant::now() < deadline,
                "the running plan was not stopped"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        finish.send(()).unwrap();
        let planned = |job: &Arc<Session>| job.lock().unwrap().plan_revision.is_some();
        while !planned(&on_screen) {
            assert!(
                !planned(&background),
                "the background tab's job kept the planner"
            );
            assert!(Instant::now() < deadline, "the job on screen never planned");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        while !planned(&background) {
            assert!(
                Instant::now() < deadline,
                "the background job never planned"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(background.lock().unwrap().error.is_none());
    }

    fn open_program(app: &Arc<App>, name: &str, bytes: &[u8], flip: bool) -> Arc<Session> {
        let part = chipwise_cam::analyse_step(bytes).unwrap();
        let draft = crate::authored::draft(name, &part, flip);
        app.reopen(draft, Some(bytes.to_vec())).unwrap()
    }

    #[tokio::test]
    async fn target_follows_the_current_plan_and_only_the_active_attempt_is_replayed() {
        let app = App::open_with_registry(None, None).unwrap();
        let bytes = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let part = chipwise_cam::analyse_step(bytes).unwrap();
        let draft = crate::authored::draft("cube.step", &part, false);
        let job = Arc::new(Session::new("target".into(), 1, draft, None));
        app.analyze(&job, 1, "cube", bytes).unwrap();
        app.plan(&job, 1, false).unwrap();
        let mut state = job.lock().unwrap();
        let goal = state
            .current_plan()
            .unwrap()
            .operation_outcomes
            .iter()
            .find_map(|outcome| outcome.intent())
            .unwrap()
            .clone();
        let target = |snapshot: &Value| {
            snapshot["setups"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|setup| setup["ops"].as_array().unwrap())
                .find(|row| row["id"] == goal.operation)
                .unwrap()["readouts"]["machiningTarget"]
                .clone()
        };
        let retained = target(&state.snapshot(&job.id));
        assert_eq!(retained["operation"], goal.operation);
        state.verifying = true;
        drop(state);
        app.publish_verification(&job, 1, Err("No check".into()));
        let mut state = job.lock().unwrap();
        assert_eq!(target(&state.snapshot(&job.id)), retained);
        let draft = state.draft.clone();
        job.begin_revision(&mut state, draft, 2);
        assert!(
            target(&state.snapshot(&job.id)).is_null(),
            "old row is stale"
        );
        drop(state);

        let targets = || {
            job.subscribe()
                .unwrap()
                .0
                .into_iter()
                .filter(|event| event["type"] == "target")
                .collect::<Vec<_>>()
        };
        let progress = |pass| PlanProgress {
            pass,
            operation: &goal.operation,
            done: 0,
            total: 1,
        };
        job.plan_target(2, &goal);
        assert!(targets().is_empty(), "no progress yet");
        for pass in 0..2 {
            assert!(job.plan_progress(2, progress(pass), false));
            job.plan_target(1, &goal);
            job.plan_target(
                2,
                &chipwise_cam::intent::MachiningIntent {
                    operation: "elsewhere".into(),
                    ..goal.clone()
                },
            );
            assert!(
                targets().is_empty(),
                "prior pass, revision or wrong operation"
            );
            job.plan_target(2, &goal);
            job.plan_target(2, &goal);
            assert_eq!(
                targets(),
                [json!({
                    "rev":2, "pass":pass, "op":goal.operation, "type":"target", "target":retained,
                })]
            );
        }
        let failed = job
            .fail_plan(2, "Plan failed", "planner_error", true)
            .unwrap();
        assert!(target(&failed).is_null());
        job.plan_target(2, &goal);
        assert!(targets().is_empty(), "a terminal attempt cannot revive");
    }

    #[tokio::test]
    async fn a_closed_preview_cannot_start_or_report_a_queued_plan_at_the_same_revision() {
        let root = tempfile::tempdir().unwrap();
        let app = App::open(None, None, Some(root.path().to_owned())).unwrap();
        let permit = app.planners.hold_all().await;
        let job = Arc::new(Session::new(
            Uuid::new_v4().to_string(),
            3,
            Draft::new("queued.step", ""),
            app.event_log.clone(),
        ));
        let done = app.start_plan(&job, 3, None, "preview");
        tokio::task::yield_now().await;
        job.close(&mut job.lock().unwrap());
        drop(permit);
        assert!(done.await.unwrap().is_none());
        // A worker already dispatched when the close arrived must also
        // leave without reading the missing STEP or publishing a failure.
        assert!(app.plan(&job, 3, true).unwrap().is_none());
        assert!(job.fail_plan(3, "late", "planner_error", true).is_none());
        let state = job.lock().unwrap();
        assert_eq!(state.rev, 3);
        assert!(state.error.is_none());
        let events = fs::read_to_string(root.path().join(&job.id).join("events.jsonl")).unwrap();
        assert!(events.contains("preview_closed"));
        assert!(!events.contains("plan_started"));
        assert!(!events.contains("plan_failed"));
    }

    #[tokio::test]
    async fn event_log_records_cancellation_of_a_superseded_queued_plan() {
        let root = tempfile::tempdir().unwrap();
        let app = App::open(None, None, Some(root.path().to_owned())).unwrap();
        let permit = app.planners.hold_all().await;
        let job = Arc::new(Session::new(
            Uuid::new_v4().to_string(),
            1,
            Draft::new("test.step", ""),
            app.event_log.clone(),
        ));
        let done = app.start_plan(&job, 1, None, "edit");
        {
            let mut state = job.lock().unwrap();
            let draft = state.draft.clone();
            job.begin_revision(&mut state, draft, 2);
        }
        drop(permit);
        assert!(done.await.unwrap().is_none());
        let rows = fs::read_to_string(root.path().join(&job.id).join("events.jsonl")).unwrap();
        let events = rows
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|row| row["revision"] == 1)
            .collect::<Vec<_>>();
        assert_eq!(
            events
                .iter()
                .map(|row| row["event"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "plan_requested",
                "plan_revision",
                "plan_queued",
                "plan_superseded",
                "plan_canceled"
            ]
        );
        assert_eq!(events.last().unwrap()["by_revision"], 2);
    }

    #[test]
    fn preemption_before_the_first_path_still_advances_the_attempt() {
        let job = Session::new("test".into(), 1, Draft::new("test.step", ""), None);
        let mut state = job.lock().unwrap();
        assert_eq!(state.enter_pass(0), 1);
        assert_eq!(state.enter_pass(0), 1);
        state.built.pass = None;
        assert_eq!(state.enter_pass(0), 2);
        assert_eq!(state.enter_pass(1), 3);
    }

    #[test]
    fn document_placement_is_recorded_on_import_and_required_on_saved_setups() {
        let app = App::open_with_registry(None, None).unwrap();
        let bytes = include_str!("../../../cam/fixtures/coupons/one-part-assembly.step").replace(
            "#16 = CARTESIAN_POINT('',(0.,0.,0.))",
            "#16 = CARTESIAN_POINT('',(6.,7.,8.))",
        );
        let sha = format!("{:x}", Sha256::digest(bytes.as_bytes()));
        let job = Session::new("new".into(), 1, Draft::new("plate.step", &sha), None);
        app.analyze(&job, 1, &sha, bytes.as_bytes()).unwrap();
        let state = job.lock().unwrap();
        let mut draft = state.draft.clone();
        let part = state.read_part().unwrap();
        assert_eq!(part.bbox.min, [-14., -8., 8.]);
        assert_eq!(json!(draft.engine.step)["frame"], "document");
        draft.engine.setups.push(chipwise_cam::Setup::default());
        let read_cli = |job: &chipwise_cam::Job| {
            crate::read_job_file(&part, &serde_json::to_vec(job).unwrap())
        };
        read_cli(&draft.engine).unwrap();
        draft.engine.step.frame = None;
        let error = read_cli(&draft.engine).err().unwrap();
        assert!(error.contains("placement"));
        let stale = Session::new("old".into(), 1, draft, None);
        assert_eq!(
            app.analyze(&stale, 1, &sha, bytes.as_bytes()).unwrap_err(),
            error
        );
        assert_eq!(
            stale.lock().unwrap().read_part().err().unwrap().message,
            error
        );
    }

    #[test]
    fn an_unreadable_step_says_why_instead_of_still_being_read() {
        let app = App::open_with_registry(None, None).unwrap();
        let job = Session::new("test".into(), 1, Draft::new("bad.step", ""), None);
        let still_reading = job.lock().unwrap().read_part().err().unwrap();
        assert_eq!(still_reading.status, StatusCode::TOO_EARLY);
        let error = app.analyze(&job, 1, "bad", b"not a STEP file").unwrap_err();
        assert!(
            error.starts_with("This STEP file could not be read."),
            "{error}"
        );
        let state = job.lock().unwrap();
        assert_eq!(state.read_part().err().unwrap().message, error);
        assert_eq!(state.snapshot(&job.id)["readError"], error.as_str());
    }

    #[tokio::test]
    async fn failed_check_keeps_the_plan_for_retry_but_failed_plan_does_not() {
        let app = App::open_with_registry(None, None).unwrap();
        let job = Arc::new(Session::new(
            "test".into(),
            1,
            Draft::new("cube.step", ""),
            None,
        ));
        let bytes = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        app.analyze(&job, 1, "cube", bytes).unwrap();
        app.plan(&job, 1, false).unwrap();
        job.lock().unwrap().verifying = true;
        app.publish_verification(&job, 1, Err("Check failed".into()));
        let snapshot = job.lock().unwrap().snapshot(&job.id);
        assert_eq!(snapshot["planRevision"], 1);
        assert_eq!(snapshot["verification"]["error"], "Check failed");
        assert_eq!(snapshot["readiness"]["state"], "blocked");
        assert!(app.start_verification(&job, 1));
        let run = job.lock().unwrap().verification_run();
        run.wait_for_report().await;
        let mut state = job.lock().unwrap();
        assert!(state.verification.is_some());
        let draft = state.draft.clone();
        job.begin_revision(&mut state, draft, 2);
        drop(state);
        let failed = job
            .fail_plan(2, "Plan failed", "planner_error", true)
            .unwrap();
        assert!(failed["planRevision"].is_null());
        assert!(failed["verification"]["error"].is_null());
        assert!(!app.start_verification(&job, 2));
        // A failed plan says so, and names no operation it had not started.
        assert_eq!(failed["planning"], false);
        assert_eq!(failed["planError"]["message"], "Plan failed");
        assert!(
            failed["planError"]["op"].is_null(),
            "{}",
            failed["planError"]
        );
    }

    /// A plan that fails while planning an operation names that operation
    /// and its setup, so the page shows the error on its row.
    #[tokio::test]
    async fn a_failed_plan_names_the_operation_it_stopped_on() {
        let app = App::open_with_registry(None, None).unwrap();
        let bytes = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let part = chipwise_cam::analyse_step(bytes).unwrap();
        let job = Arc::new(Session::new(
            "test".into(),
            1,
            crate::authored::draft("cube.step", &part, false),
            None,
        ));
        app.analyze(&job, 1, "cube", bytes).unwrap();
        app.plan(&job, 1, false).unwrap();
        let (op, setup) = {
            let snapshot = job.lock().unwrap().snapshot(&job.id);
            let setup = &snapshot["setups"][0];
            (
                setup["ops"][0]["id"].as_str().unwrap().to_owned(),
                setup["id"].clone(),
            )
        };
        let mut state = job.lock().unwrap();
        let draft = state.draft.clone();
        job.begin_revision(&mut state, draft, 2);
        drop(state);
        job.plan_progress(
            2,
            PlanProgress {
                operation: &op,
                done: 0,
                total: 1,
                pass: 0,
            },
            false,
        );
        let failed = job
            .fail_plan(2, "The vise cannot grip this stock", "planner_error", true)
            .unwrap();
        assert_eq!(failed["planning"], false);
        assert_eq!(
            failed["planError"],
            json!({"message":"The vise cannot grip this stock", "op":op, "setup":setup})
        );
    }

    #[tokio::test]
    async fn superseded_revision_leaves_the_queue_and_releases_active_worker() {
        let app = App::open_with_registry(None, None).unwrap();
        let job = Session::new("revision-test".into(), 1, Draft::new("test.step", ""), None);
        let old = job.lock().unwrap().verification_run();
        let (started, running) = oneshot::channel();
        let (finished, mut worker_done) = oneshot::channel();
        let (finish, teardown) = std::sync::mpsc::channel();
        let wait = std::time::Duration::from_secs(5);
        let worker_app = app.clone();
        let worker_run = old.clone();
        let worker = tokio::spawn(async move {
            worker_app
                .run_simulation_work(&worker_run, move || {
                    started.send(()).unwrap();
                    teardown.recv_timeout(wait).unwrap();
                    finished.send(()).unwrap();
                })
                .await
        });
        running.await.unwrap();
        let mut queued = std::pin::pin!(app.simulation_permit(&app.verifiers, &old));
        std::future::poll_fn(|cx| {
            assert!(queued.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        let new = {
            let mut state = job.lock().unwrap();
            let draft = state.draft.clone();
            job.begin_revision(&mut state, draft, 2);
            state.verification_run()
        };
        assert!(tokio::time::timeout(wait, queued).await.unwrap().is_none());
        assert!(!old.is_current());
        assert!(new.is_current());
        let current = tokio::time::timeout(wait, app.simulation_permit(&app.verifiers, &new))
            .await
            .unwrap()
            .unwrap();
        assert!(worker.await.unwrap().unwrap().is_none());
        assert!(matches!(
            worker_done.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        finish.send(()).unwrap();
        worker_done.await.unwrap();
        drop(current);
    }

    #[tokio::test]
    async fn inspection_reuses_one_exact_cursor_and_retires_it_across_sources() {
        use axum::{
            body::{Body, to_bytes},
            http::Request,
        };
        use tower::ServiceExt;

        let app = App::open(None, None, Some("off".into())).unwrap();
        let step = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
        let part = chipwise_cam::analyse_step(step).unwrap();
        let mut draft = crate::authored::draft("inspection-cube.step", &part, false);
        draft
            .engine
            .operations
            .retain(|op| op.kind == chipwise_cam::spec::OpKind::Facing);
        let [face] = draft.engine.operations.as_mut_slice() else {
            panic!("expected one facing operation");
        };
        let settings = &mut draft.ops.entry(face.id.clone()).or_default().params;
        settings.insert("stepover".into(), json!(0.2));
        settings.insert("pattern".into(), json!("parallel"));
        settings.insert("cutDirection".into(), json!("climb"));
        let job = app.reopen(draft, Some(step.to_vec())).unwrap();
        let run = job.lock().unwrap().verification_run();
        tokio::time::timeout(Duration::from_secs(30), run.wait_for_report())
            .await
            .unwrap();

        let router = crate::api::router_for(app.clone());
        let request = |method, uri: String, body: Value, expected| {
            let router = router.clone();
            async move {
                let response = router
                    .oneshot(
                        Request::builder()
                            .method(method)
                            .uri(uri)
                            .header("host", "127.0.0.1:8737")
                            .header("content-type", "application/json")
                            .body(Body::from(body.to_string()))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let status = response.status();
                let bytes = to_bytes(response.into_body(), 16 << 20).await.unwrap();
                assert_eq!(status, expected, "{}", String::from_utf8_lossy(&bytes));
                serde_json::from_slice::<Value>(&bytes).unwrap()
            }
        };
        let manifest = |job: &Session| {
            request(
                "GET",
                format!("/api/jobs/{}/sim?resolution=32", job.id),
                Value::Null,
                StatusCode::OK,
            )
        };
        let measure = |job: &Session,
                       manifest: &Value,
                       cursor: &Value,
                       generation,
                       point: [f64; 3],
                       expected| {
            request(
                "POST",
                format!("/api/jobs/{}/sim/inspect", job.id),
                json!({
                    "rev": manifest["rev"], "state": manifest["stockState"], "setup": manifest["setup"],
                    "cursor": cursor, "generation": generation, "query": {"kind":"point", "point":point},
                }),
                expected,
            )
        };
        let observation = || {
            let retained = app.retained_inspection.lock().unwrap();
            (
                retained.inspector.retained_bytes(),
                retained.inspector.skipped_moves(),
            )
        };
        let initial = manifest(&job).await;
        let end = initial["segments"]["count"].as_u64().unwrap() - 1;
        assert!(
            end >= 128,
            "need enough real moves to build a range index, got {}",
            end + 1
        );
        let planned = |index| json!({"source":"planned", "index":index, "progress":1});
        let last = planned(end);
        let first = [6., 6., -0.5];
        let second = [60., 60., -0.5];
        let ok = StatusCode::OK;

        let cold = measure(&job, &initial, &last, 11, first, ok).await;
        assert_eq!(cold["generation"], 11);
        let (bytes, skipped) = observation();
        assert!(bytes > 0);
        assert_eq!(skipped, 0);
        let hot = measure(&job, &initial, &last, 12, second, ok).await;
        assert_eq!(hot["generation"], 12);
        assert!(
            observation().1 > 0,
            "changed point must use spatially disjoint ranges"
        );

        let preview = app.open_preview(&job, 1).unwrap();
        let sibling = manifest(&preview).await;
        assert_eq!(initial["rev"], sibling["rev"]);
        assert_ne!(initial["stockState"], sibling["stockState"]);
        measure(&preview, &initial, &last, 13, second, StatusCode::CONFLICT).await;
        assert!(observation().1 > 0, "rejected scope must not take the slot");
        let sibling_cold = measure(&preview, &sibling, &last, 14, second, ok).await;
        assert_eq!(sibling_cold["result"], hot["result"]);
        assert_eq!(observation().1, 0, "same-plan sibling must start cold");

        let earlier = planned(end - 1);
        measure(&job, &initial, &earlier, 15, second, ok).await;
        assert_eq!(observation().1, 0);
        measure(&job, &initial, &earlier, 16, second, ok).await;
        assert!(observation().1 > 0);
        let decoded = json!({"source":"decodedEnd","program":initial["decodedStockProgram"]});
        assert!(decoded["program"].is_string());
        measure(&job, &initial, &decoded, 17, second, ok).await;
        assert_eq!(
            observation().1,
            0,
            "decoded end cannot borrow a planned cursor"
        );
        measure(&job, &initial, &decoded, 18, second, ok).await;
        assert!(observation().1 > 0);

        {
            let mut state = job.lock().unwrap();
            let draft = state.draft.clone();
            job.begin_revision(&mut state, draft, 2);
        }
        measure(&job, &initial, &decoded, 19, second, StatusCode::CONFLICT).await;
    }

    #[tokio::test]
    async fn a_disconnected_inspection_request_stops_its_worker_and_releases_the_lane() {
        use std::io::Write;
        let app = App::open_with_registry(None, None).unwrap();
        let run = VerificationRun::default();
        let (started, running) = oneshot::channel();
        let (stopped, finished) = oneshot::channel();
        let observers = Arc::new(Mutex::new(Some((started, stopped))));
        let worker_app = app.clone();
        let worker_run = run.clone();
        let routes = axum::Router::new().route(
            "/inspect",
            axum::routing::post(move || async move {
                let (started, stopped) = observers.lock().unwrap().take().unwrap();
                let id = worker_run.id();
                worker_app
                    .run_inspection_work(&worker_run, move |retained, canceled| {
                        let _ = retained.for_cursor("disconnected".into(), 1, id, [0; 32]);
                        started.send(()).unwrap();
                        let deadline = Instant::now() + Duration::from_secs(3);
                        while !canceled.load(Ordering::Relaxed) {
                            assert!(Instant::now() < deadline, "inspection token did not cancel");
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        stopped.send(()).unwrap();
                    })
                    .await
                    .unwrap();
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, routes).await });
        client
            .write_all(b"POST /inspect HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
        let wait = Duration::from_secs(5);
        tokio::time::timeout(wait, running).await.unwrap().unwrap();
        drop(client);
        tokio::time::timeout(wait, finished).await.unwrap().unwrap();
        let retry = tokio::time::timeout(
            wait,
            app.run_inspection_work(&run, |retained, canceled| {
                assert!(
                    retained.scope.is_none(),
                    "a canceled request must retire its scope"
                );
                assert!(!canceled.load(Ordering::Relaxed));
                42
            }),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(retry, Some(42));
        assert!(
            run.is_current(),
            "dismissing a check leaves the playback alive"
        );
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
    }

    #[test]
    fn in_flight_simulation_is_shared_after_results_cache_eviction() {
        let app = App::open_with_registry(None, None).unwrap();
        let run = VerificationRun::default();
        let part = chipwise_cam::analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let plan = Arc::new(
            Planner::default()
                .plan_preview(
                    &part,
                    Planner::default()
                        .with_suggested_setups(&part, chipwise_cam::Job::default())
                        .unwrap(),
                )
                .unwrap(),
        );
        let first = app.simulation_cache("first", 1, &run, &plan);
        for index in 0..RETAINED_SIMULATION_JOBS {
            app.simulation_cache(
                &format!("other-{index}"),
                1,
                &VerificationRun::default(),
                &plan,
            );
        }
        assert!(Arc::ptr_eq(
            &first,
            &app.simulation_cache("first", 1, &run, &plan)
        ));

        let setup = plan
            .programs
            .iter()
            .find(|setup| !setup.toolpaths.is_empty())
            .unwrap();
        let completed = first.get(1, &setup.setup, &part, &plan).unwrap();
        run.supersede();
        let next = app.simulation_cache("first", 2, &VerificationRun::default(), &plan);
        assert!(!Arc::ptr_eq(&first, &next));
        assert!(Arc::ptr_eq(
            &completed,
            &next.get(2, &setup.setup, &part, &plan).unwrap()
        ));
    }

    /// A job revision with a preview open keeps its replays however many
    /// revisions the preview makes, beside the usual bound, which still
    /// keeps each preceding revision for the next. Discarded, the preview
    /// leaves them the newest; a pin taken before they are made keeps them
    /// too, and two previews of one revision keep them until both go.
    #[test]
    fn a_previewed_revision_keeps_its_replays_until_the_preview_goes() {
        let app = App::open_with_registry(None, None).unwrap();
        let part = chipwise_cam::analyse_step(include_bytes!(
            "../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let plan = Arc::new(
            Planner::default()
                .plan_preview(
                    &part,
                    Planner::default()
                        .with_suggested_setups(&part, chipwise_cam::Job::default())
                        .unwrap(),
                )
                .unwrap(),
        );
        let replays = |id: &str, rev: u64| {
            Arc::downgrade(&app.simulation_cache(id, rev, &VerificationRun::default(), &plan))
        };
        let kept = |id: &str, rev: u64, replays: &Weak<Simulations>| {
            app.replayed(id, rev)
                .is_some_and(|found| Weak::ptr_eq(&Arc::downgrade(&found), replays))
        };
        let preview = |id: &str, revs: std::ops::Range<u64>| {
            for rev in revs {
                replays(id, rev);
            }
        };

        // Unpinned, a job's replays go once two newer ones are made.
        let job = replays("job", 1);
        preview("other", 1..3);
        assert!(!kept("job", 1, &job));

        let base = replays("base", 1);
        let (first, second) = (app.pin_replays("base", 1), app.pin_replays("base", 1));
        let early = app.pin_replays("planning", 1);
        let planned = replays("planning", 1);
        preview("preview", 2..9);
        assert!(kept("base", 1, &base));
        assert!(kept("planning", 1, &planned));
        assert!(app.replayed("preview", 8).is_some());
        assert!(
            app.replayed("preview", 7).is_some(),
            "the preceding revision"
        );
        assert!(app.replayed("preview", 6).is_none());

        drop(first);
        assert!(kept("base", 1, &base), "another preview still pins it");
        // The second is discarded: the job shows again, and its replays stay.
        app.simulations.lock().unwrap().touch(&("base".into(), 1));
        drop(second);
        assert!(kept("base", 1, &base));
        assert!(app.replayed("preview", 8).is_some());
        assert!(app.replayed("preview", 7).is_none());

        // A preview that goes without showing its job again leaves the bound.
        drop(early);
        assert!(!kept("planning", 1, &planned));
        preview("next", 1..3);
        assert!(!kept("base", 1, &base));
    }

    #[test]
    fn existing_note_acceptances_survive_new_location_fields() {
        let before = json!({
            "id":1, "kind":"left", "severity":"note", "setup":"top", "op":"",
            "line":null, "moveIndex":null, "xyz":[5.,10.,0.], "depth":1.,
            "text":"stock remains above the part mesh target surface", "what":"tool",
            "with":"stock", "accepted":false,
        });
        let mut after = before.clone();
        after.as_object_mut().unwrap().shift_remove("accepted");
        after["contactBody"] = Value::Null;
        after["contactStatus"] = Value::Null;
        after["nearestFeature"] = json!({"id":"holes:1","name":"Hole"});
        after["nearestOp"] = json!({"id":"top-roughing","name":"Roughing"});
        after["accepted"] = json!(false);
        assert_eq!(problem_key(&before), problem_key(&after));
        after["noteReview"] = json!("native-region");
        assert_eq!(problem_key(&before), legacy_note_key(&after));
        let key = problem_key(&after);
        after["text"] = json!("Updated feature label");
        assert_eq!(key, problem_key(&after));
    }

    /// From #126: an acceptance is recorded under the finding's code and
    /// place. Rewording the finding, or an edit that moves its program line
    /// or its time, keeps the acceptance; the same finding somewhere else is
    /// a new one to look at.
    #[test]
    fn an_acceptance_follows_the_finding_not_its_wording() {
        use chipwise_finding::{At, Class, Finding, Frame, Severity, code};

        let finding = Finding {
            setup: Some("top".into()),
            op: Some("op-2".into()),
            at: Some(At {
                frame: Frame::Setup,
                xyz: [5., 10., 0.],
            }),
            line: Some(120),
            t: Some(31.5),
            ..Finding::new(code::STOCK_FROM_BLANK, Class::Inconclusive, Severity::Note)
        };
        let row = crate::simulation::issue(&finding);
        // The library's post request accepts by the same id.
        assert_eq!(problem_key(&row), finding.id());

        let mut reworded = row.clone();
        reworded["message"] = json!("The same thing in other words");
        reworded["text"] = json!("The same thing in other words");
        assert_eq!(problem_key(&reworded), problem_key(&row));
        // Accepted once, it stays accepted in the next report, reworded and
        // all; the gouge beside it cannot be accepted whatever is recorded.
        let mut draft = Draft::new("cube.step", "");
        draft.accepted.insert(legacy_note_key(&reworded));
        let mut old_report = json!({"problems":[reworded.clone()]});
        apply_acceptances(&draft, &mut old_report);
        assert_ne!(old_report["problems"][0]["accepted"], true);

        draft.accepted.insert(problem_key(&row));
        let gouge = crate::simulation::issue(&Finding {
            setup: Some("top".into()),
            ..Finding::new(code::GOUGE, Class::Gouge, Severity::Error)
        });
        draft.accepted.insert(problem_key(&gouge));
        let mut report = json!({"problems":[reworded.clone(), gouge]});
        apply_acceptances(&draft, &mut report);
        assert_eq!(report["problems"][0]["accepted"], true);
        assert_ne!(report["problems"][1]["accepted"], true);
        let later = Finding {
            line: Some(340),
            t: Some(48.),
            ..finding.clone()
        };
        assert_eq!(
            problem_key(&crate::simulation::issue(&later)),
            problem_key(&row)
        );

        let moved = Finding {
            at: Some(At {
                frame: Frame::Setup,
                xyz: [5., 12., 0.],
            }),
            ..finding.clone()
        };
        assert_ne!(
            problem_key(&crate::simulation::issue(&moved)),
            problem_key(&row)
        );
        let other_toolpath = Finding {
            op: Some("op-3".into()),
            ..finding
        };
        assert_ne!(
            problem_key(&crate::simulation::issue(&other_toolpath)),
            problem_key(&row)
        );
    }
}

/// The library's strategy registry includes the native Adaptive Roughing provider.
pub(crate) fn application_registry() -> &'static NextRegistry {
    chipwise::plan::registry()
}
