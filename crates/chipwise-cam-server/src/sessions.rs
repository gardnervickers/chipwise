//! Per-job revisions, immutable published plans, and background work.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Instant, UNIX_EPOCH},
};

use axum::http::StatusCode;
use chipwise_cam::{Part, Planned, Planner, StepReference, analyse_step};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{Semaphore, broadcast, oneshot};
use uuid::Uuid;

use crate::{
    ApiError, MAX_STEP_BYTES, check_filename,
    draft::Draft,
    output, part_cache,
    plan_cache::{PlanCache, PlanKeys},
    presentation, write_atomic,
};

const RETAINED_PARTS: usize = 8;
const RETAINED_HISTORY: usize = 48;
const RETAINED_EVENTS: usize = 32;
const RETAINED_POSTS: usize = 8;
const RETAINED_RECENT_JOBS: usize = 12;
const RECENT_JOBS_FILE: &str = ".chipwise-recent.json";

pub(crate) fn log_timing(rev: u64, stage: &str, started: Instant) {
    if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
        eprintln!(
            "chipwise-cam server timing: revision {rev} {stage} {:.3} ms",
            started.elapsed().as_secs_f64() * 1000.
        );
    }
}

pub(crate) struct App {
    workspace: Option<PathBuf>,
    plan_cache: Option<PlanCache>,
    jobs: Mutex<HashMap<String, Arc<Session>>>,
    recent: Mutex<Vec<RecentJob>>,
    parts: Mutex<VecDeque<(String, Analyzed)>>,
    planners: Arc<Semaphore>,
    verifiers: Arc<Semaphore>,
    cache_writers: Arc<Semaphore>,
}

impl App {
    pub fn open(workspace: Option<PathBuf>) -> io::Result<Arc<Self>> {
        let workspace = workspace
            .map(|path| {
                fs::create_dir_all(&path)?;
                path.canonicalize()
            })
            .transpose()?;
        Ok(Arc::new(Self {
            plan_cache: workspace.as_deref().map(PlanCache::new),
            recent: Mutex::new(workspace.as_deref().map(load_recent).unwrap_or_default()),
            workspace,
            jobs: Mutex::default(),
            parts: Mutex::default(),
            planners: Arc::new(Semaphore::new(1)),
            verifiers: Arc::new(Semaphore::new(1)),
            cache_writers: Arc::new(Semaphore::new(1)),
        }))
    }

    pub fn create(
        self: &Arc<Self>,
        filename: &str,
        bytes: Vec<u8>,
    ) -> Result<Arc<Session>, ApiError> {
        let sha = format!("{:x}", Sha256::digest(&bytes));
        self.store_step(&sha, &bytes)?;
        self.create_session(Draft::new(filename, &sha), bytes)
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
        self.create_session(draft, bytes)
    }

    fn create_session(
        self: &Arc<Self>,
        draft: Draft,
        bytes: Vec<u8>,
    ) -> Result<Arc<Session>, ApiError> {
        let id = Uuid::new_v4().to_string();
        let sha = draft.engine.step.sha256.clone();
        self.persist(&id, 1, &draft)?;
        let job = Arc::new(Session::new(id.clone(), 1, draft, true));
        self.jobs
            .lock()
            .map_err(ApiError::internal)?
            .insert(id, job.clone());
        self.start_plan(&job, 1, Some((sha, bytes)));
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
        let mut jobs = self.jobs.lock().map_err(ApiError::internal)?;
        if let Some(job) = jobs.get(id) {
            return Ok(job.clone());
        }
        let workspace = self.workspace.as_ref().ok_or_else(missing)?;
        let persisted = fs::read(workspace.join(format!("{id}.job.json"))).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                missing()
            } else {
                ApiError::internal(error)
            }
        })?;
        let persisted: Saved = serde_json::from_slice(&persisted).map_err(ApiError::internal)?;
        let step = &persisted.draft.engine.step;
        if !valid_sha(&step.sha256) {
            return Err(ApiError::internal("Invalid saved STEP fingerprint"));
        }
        let sha = step.sha256.clone();
        let bytes = self.workspace_step(&step.filename, &sha)?;
        let job = Arc::new(Session::new(
            id.into(),
            persisted.rev,
            persisted.draft,
            false,
        ));
        jobs.insert(id.into(), job.clone());
        self.start_plan(&job, persisted.rev, Some((sha, bytes)));
        Ok(job)
    }

    pub fn persist(&self, id: &str, rev: u64, draft: &Draft) -> Result<(), ApiError> {
        if let Some(workspace) = &self.workspace {
            let bytes = serde_json::to_vec(&SavedRef { rev, draft }).map_err(ApiError::internal)?;
            write_atomic(&workspace.join(format!("{id}.job.json")), &bytes)
                .map_err(ApiError::internal)?;
        }
        Ok(())
    }

    pub fn recent_jobs(&self) -> Result<Vec<RecentJob>, ApiError> {
        let recent = self.recent.lock().map_err(ApiError::internal)?;
        Ok(self
            .workspace
            .as_deref()
            .map_or_else(Vec::new, |workspace| {
                recent
                    .iter()
                    .filter(|job| job.exists(workspace))
                    .cloned()
                    .collect()
            }))
    }

    pub fn remember_opened(&self, id: &str, step: &StepReference) -> Result<(), ApiError> {
        let Some(workspace) = self.workspace.as_deref() else {
            return Ok(());
        };
        let mut recent = self.recent.lock().map_err(ApiError::internal)?;
        let mut next = recent.clone();
        next.retain(|job| job.file.sha256 != step.sha256);
        next.insert(0, RecentJob::new(id, step));
        next.truncate(RETAINED_RECENT_JOBS);
        let bytes = serde_json::to_vec(&next).map_err(ApiError::internal)?;
        write_atomic(&workspace.join(RECENT_JOBS_FILE), &bytes).map_err(ApiError::internal)?;
        *recent = next;
        Ok(())
    }

    fn part(&self, rev: u64, sha: &str, bytes: &[u8]) -> Result<Analyzed, String> {
        let started = Instant::now();
        let mut parts = self.parts.lock().map_err(|err| err.to_string())?;
        if let Some(index) = parts.iter().position(|entry| entry.0 == sha) {
            let entry = parts.remove(index).expect("cache index under lock");
            let part = entry.1.clone();
            parts.push_front(entry);
            log_timing(rev, "STEP memory hit", started);
            return Ok(part);
        }
        // All misses run under the planning permit, so two imports never analyze the same STEP.
        let workspace = self.workspace.as_deref();
        let part = if let Some(part) = workspace.and_then(|dir| part_cache::load(dir, sha)) {
            log_timing(rev, "STEP disk hit", started);
            part
        } else {
            let part = analyse_step(bytes)?;
            log_timing(rev, "STEP analysis and mesh", started);
            if let Some(dir) = workspace {
                let started = Instant::now();
                if let Err(error) = part_cache::save(dir, &part) {
                    eprintln!("chipwise-cam: could not cache STEP analysis: {error}");
                }
                log_timing(rev, "STEP disk store", started);
            }
            part
        };
        let analyzed = Analyzed {
            part: Arc::new(part),
            engine: Arc::default(),
            import_plan: Arc::default(),
        };
        parts.push_front((sha.into(), analyzed.clone()));
        parts.truncate(RETAINED_PARTS);
        Ok(analyzed)
    }

    pub fn start_plan(
        self: &Arc<Self>,
        job: &Arc<Session>,
        rev: u64,
        upload: Option<(String, Vec<u8>)>,
    ) -> oneshot::Receiver<Option<Value>> {
        let (done, result) = oneshot::channel();
        let app = self.clone();
        let job = job.clone();
        let queued_at = Instant::now();
        tokio::spawn(async move {
            let editing = upload.is_none();
            let worker = job.clone();
            let work_app = app.clone();
            let permit = app
                .planners
                .clone()
                .acquire_owned()
                .await
                .expect("planner open");
            log_timing(rev, "planner queue", queued_at);
            let result = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                work_app.plan(&worker, rev, upload)
            })
            .await;
            let published = match result
                .map_err(|error| error.to_string())
                .and_then(|result| result)
            {
                Ok(snapshot) => snapshot,
                Err(error) => job.fail_plan(rev, &error, editing),
            };
            let _ = done.send(published);
            app.start_verification(&job, rev);
        });
        result
    }

    fn plan(
        &self,
        job: &Session,
        rev: u64,
        upload: Option<(String, Vec<u8>)>,
    ) -> Result<Option<Value>, String> {
        let editing = upload.is_none();
        let mut state = job.lock().map_err(|error| error.message)?;
        if state.rev != rev {
            return Ok(None);
        }
        let draft = state.draft.clone();
        let mut analyzed = state.analyzed.clone();
        let prior = state.plan.clone();
        let prior_input = state.input.clone();
        if upload.is_some() {
            job.phase(&mut state, "reading", 100);
            job.phase(&mut state, "features", 0);
        }
        drop(state);

        if let Some((sha, bytes)) = upload {
            analyzed = Some(self.part(rev, &sha, &bytes)?);
        }
        let analyzed = analyzed.ok_or("STEP import did not finish")?;
        let part = &analyzed.part;
        let mut state = job.lock().map_err(|error| error.message)?;
        if state.rev != rev {
            return Ok(None);
        }
        state.part = Some(part.clone());
        state.analyzed = Some(analyzed.clone());
        job.phase(&mut state, "features", 100);
        job.phase(&mut state, "planning", 0);
        drop(state);

        let started = Instant::now();
        let input = draft.prepare(part)?;
        let key = serde_json::to_value(&input).map_err(|error| error.to_string())?;
        log_timing(rev, "prepare", started);
        let started = Instant::now();
        let prior = prior.filter(|_| prior_input.as_ref() == Some(&key));
        let reused = prior.is_some();
        // Every new job owns its own draft and reports. An identical import can
        // share its immutable native plan without repeating floor rest planning.
        let import_plan = if editing {
            None
        } else {
            analyzed
                .import_plan
                .lock()
                .map_err(|error| error.to_string())?
                .as_ref()
                .filter(|(input, _)| *input == key)
                .map(|(_, plan)| Arc::clone(plan))
        };
        let reused_import = import_plan.is_some();
        let cache_key = self
            .plan_cache
            .as_ref()
            .map(|_| PlanCache::key(&part.sha256, &key));
        let disk_hit = if reused || reused_import {
            None
        } else {
            self.plan_cache
                .as_ref()
                .zip(cache_key.as_deref())
                .and_then(|(cache, key)| cache.load(key))
                .filter(|plan| plan.job.step.sha256 == part.sha256)
                .map(Arc::new)
        };
        let reused_disk = disk_hit.is_some();
        let plan = if let Some(plan) = prior.or(import_plan).or(disk_hit) {
            plan
        } else {
            let mut engine = analyzed.engine.lock().map_err(|error| error.to_string())?;
            Arc::new(engine.plan_preview(part, input)?)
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
        if !editing && !reused_import {
            *analyzed
                .import_plan
                .lock()
                .map_err(|error| error.to_string())? = Some((key.clone(), plan.clone()));
        }

        let started = Instant::now();
        let motion_summary = (!reused).then(|| {
            let profile = presentation::libraries()["machines"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|item| item["id"] == plan.job.machine)
                .unwrap_or(&Value::Null);
            presentation::operation_motion_summary(&plan, profile)
        });
        log_timing(rev, "motion summary", started);

        let started = Instant::now();
        let mut state = job.lock().map_err(|error| error.message)?;
        if state.rev != rev {
            return Ok(None);
        }
        state.draft.reconcile(&plan);
        if let Some(summary) = motion_summary {
            state.motion_summary = summary;
            // Compare against the same prepared engine fields next time, excluding calculated
            // values and treating the newly resolved automatic setups as the current inputs.
            state.input = state
                .draft
                .prepare(part)
                .ok()
                .and_then(|input| serde_json::to_value(input).ok())
                .or(Some(key));
            state.plan_revision = Some(rev);
        }
        if !reused {
            state.plan_cache_keys = cache_key.filter(|_| !reused_disk).map(|input| {
                let reconciled = state
                    .input
                    .as_ref()
                    .map_or_else(|| input.clone(), |job| PlanCache::key(&part.sha256, job));
                PlanKeys {
                    input,
                    reconciled,
                    overwrite: !reused_import,
                }
            });
        }
        state.plan = Some(plan);
        state.working = false;
        if !editing
            && job.newly_created
            && let Err(error) = self.remember_opened(&job.id, &state.draft.engine.step)
        {
            eprintln!(
                "chipwise-cam: could not remember the opened job: {}",
                error.message
            );
        }
        job.phase(&mut state, "planning", 100);
        job.phase(&mut state, "feeds", 100);
        job.event(
            &mut state,
            json!({"type":"rev", "rev":rev, "state":"ready"}),
        );
        log_timing(rev, "publish plan", started);
        // The edit snapshot and ready event describe the same published plan.
        // Capture it while holding the lock, before any verifier can start.
        let started = Instant::now();
        let snapshot = editing.then(|| state.snapshot(&job.id));
        log_timing(rev, "edit snapshot", started);
        Ok(snapshot)
    }

    pub fn start_verification(self: &Arc<Self>, job: &Arc<Session>, rev: u64) -> bool {
        let Ok(mut state) = job.lock() else {
            return false;
        };
        if state.rev != rev || state.working || state.error.is_some() {
            return false;
        }
        let (Some(plan), Some(part)) = (state.plan.clone(), state.part.clone()) else {
            return false;
        };
        if state.verifying {
            return true;
        }
        state.verifying = true;
        state.verification = None;
        state.verification_pct = 0;
        job.event(&mut state, json!({"type":"verify", "rev":rev, "pct":0}));
        let draft = state.draft.clone();
        let cache = self.plan_cache.clone();
        drop(state);

        let permits = self.verifiers.clone();
        let app = self.clone();
        let job = job.clone();
        let queued_at = Instant::now();
        tokio::spawn(async move {
            let mesh_url = job.deviation_url(rev);
            let permit = permits.acquire_owned().await.expect("verifier open");
            log_timing(rev, "verification queue", queued_at);
            let progress_job = job.clone();
            let result = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                // A newer edit can supersede a revision while this task waits.
                // Skip its stock comparison and reference post entirely.
                let cache_write = {
                    let mut state = progress_job.lock().ok()?;
                    if state.rev != rev || !state.verifying {
                        return None;
                    }
                    cache.zip(state.plan_cache_keys.take())
                };
                let started = Instant::now();
                let progress = |pct| progress_job.verify_progress(rev, pct);
                progress(5);
                let result = output::verification(&part, &plan, &draft, rev, &mesh_url, progress);
                log_timing(rev, "verification", started);
                Some((result, cache_write.map(|(cache, keys)| (cache, keys, plan))))
            })
            .await;
            let Ok(mut state) = job.lock() else {
                return;
            };
            if state.rev != rev {
                return;
            }
            state.verifying = false;
            let mut disk_write = None;
            match result {
                Ok(Some((mut verification, cache_write))) => {
                    disk_write = cache_write;
                    let persisted = if let Some(reviews) = state.retain_stock_reviews(&verification)
                    {
                        let previous = std::mem::replace(&mut state.draft.stock_reviews, reviews);
                        app.persist(&job.id, rev, &state.draft).inspect_err(|_| {
                            state.draft.stock_reviews = previous;
                        })
                    } else {
                        Ok(())
                    };
                    if let Err(error) = persisted {
                        state.error =
                            Some(format!("Could not save stock reviews: {}", error.message));
                    } else {
                        state.apply_acceptances(&mut verification);
                        state.verification = Some(verification);
                        state.verification_pct = 100;
                    }
                }
                Ok(None) => return,
                Err(error) => {
                    state.error = Some(format!("Verification did not finish: {error}"));
                }
            }
            if state.verification.is_some() {
                job.event(&mut state, json!({"type":"verify", "rev":rev, "pct":100}));
            } else if let Some(message) = state.error.clone() {
                job.event(
                    &mut state,
                    json!({"type":"rev", "rev":rev, "state":"error", "message":message}),
                );
            }
            drop(state);
            if let Some((cache, keys, plan)) = disk_write
                && let Ok(permit) = app.cache_writers.clone().try_acquire_owned()
            {
                // The immutable checked plan is reusable after publication.
                // Disk compression must not delay the verification report.
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    let started = Instant::now();
                    match cache.store(keys, &plan) {
                        Ok(true) => log_timing(rev, "plan disk store", started),
                        Ok(false) => {}
                        Err(error) => {
                            eprintln!("chipwise-cam: could not cache checked plan: {error}")
                        }
                    }
                });
            }
        });
        true
    }
}

#[derive(Clone)]
struct Analyzed {
    part: Arc<Part>,
    engine: Arc<Mutex<Planner>>,
    import_plan: Arc<Mutex<Option<(Value, Arc<Planned>)>>>,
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

fn step_error(status: StatusCode, message: &str, name: &str, sha: &str) -> ApiError {
    let mut error = ApiError::new(status, message);
    error.details = Some(json!({"file": {"name":name, "sha256":sha}}));
    error
}

#[derive(Deserialize)]
struct Saved {
    rev: u64,
    draft: Draft,
}

#[derive(Serialize)]
struct SavedRef<'a> {
    rev: u64,
    draft: &'a Draft,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecentJob {
    job_id: String,
    file: RecentStep,
}

#[derive(Clone, Deserialize, Serialize)]
struct RecentStep {
    name: String,
    sha256: String,
}

impl RecentJob {
    fn new(id: &str, step: &StepReference) -> Self {
        Self {
            job_id: id.into(),
            file: RecentStep {
                name: step.filename.clone(),
                sha256: step.sha256.clone(),
            },
        }
    }

    fn exists(&self, workspace: &Path) -> bool {
        Uuid::parse_str(&self.job_id).is_ok()
            && valid_sha(&self.file.sha256)
            && check_filename(&self.file.name).is_ok()
            && workspace
                .join(format!("{}.job.json", self.job_id))
                .is_file()
            && (workspace
                .join(format!("{}.step", self.file.sha256))
                .is_file()
                || workspace.join(&self.file.name).is_file())
    }
}

fn load_recent(workspace: &Path) -> Vec<RecentJob> {
    if let Ok(bytes) = fs::read(workspace.join(RECENT_JOBS_FILE))
        && let Ok(recent) = serde_json::from_slice::<Vec<RecentJob>>(&bytes)
    {
        return recent;
    }
    // Workspaces created before the recent list recover the most recently saved
    // draft for each STEP. After the first successful open, the list uses open order.
    let mut existing = fs::read_dir(workspace)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let id = name.to_str()?.strip_suffix(".job.json")?;
            Uuid::parse_str(id).ok()?;
            let modified = entry.metadata().ok()?.modified().unwrap_or(UNIX_EPOCH);
            Some((modified, id.to_owned(), entry.path()))
        })
        .collect::<Vec<_>>();
    existing.sort_unstable_by(|a, b| (&b.0, &b.1).cmp(&(&a.0, &a.1)));
    let mut seen = HashSet::new();
    existing
        .into_iter()
        .filter_map(|(_, id, path)| {
            let saved: Saved = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
            let entry = RecentJob::new(&id, &saved.draft.engine.step);
            (entry.exists(workspace) && seen.insert(entry.file.sha256.clone())).then_some(entry)
        })
        .take(RETAINED_RECENT_JOBS)
        .collect()
}

pub(crate) struct Session {
    pub id: String,
    newly_created: bool,
    inner: Mutex<JobState>,
    channel: broadcast::Sender<Value>,
}

pub(crate) struct JobState {
    pub rev: u64,
    pub draft: Draft,
    pub part: Option<Arc<Part>>,
    analyzed: Option<Analyzed>,
    pub plan: Option<Arc<Planned>>,
    plan_revision: Option<u64>,
    motion_summary: HashMap<String, presentation::OperationMotionSummary>,
    input: Option<Value>,
    plan_cache_keys: Option<PlanKeys>,
    pub working: bool,
    pub error: Option<String>,
    pub verification: Option<Value>,
    pub verification_pct: u8,
    verifying: bool,
    pub undo: VecDeque<(String, Draft)>,
    pub redo: VecDeque<(String, Draft)>,
    pub posts: VecDeque<(String, Arc<output::Posted>)>,
    pub latest_post: Option<String>,
    events: VecDeque<Value>,
}

impl JobState {
    pub fn snapshot(&self, id: &str) -> Value {
        let mut snapshot = presentation::snapshot(
            id,
            self.rev,
            &self.draft,
            self.part.as_deref(),
            self.current_plan(),
            &self.motion_summary,
            self.verification.as_ref(),
            self.working,
            self.error.as_deref(),
        );
        snapshot["verification"] =
            json!({"pct":self.verification_pct, "current":self.verification.is_some()});
        snapshot["planRevision"] = json!(self.current_plan().and(self.plan_revision));
        snapshot["planning"] = json!(self.working);
        snapshot["history"] = json!({
            "undo":self.undo.back().map(|(label, _)| label),
            "redo":self.redo.back().map(|(label, _)| label),
        });
        snapshot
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
                .and_then(|setup| self.draft.stock_reviews.get(setup));
            if output::region_review_key(problem)
                .is_some_and(|key| reviews.is_some_and(|known| known.contains(&key)))
            {
                problem["accepted"] = json!(true);
            } else if let Some(review) = output::stock_review(problem) {
                if reviews.is_some_and(|known| known.contains(review))
                    || self.draft.accepted.contains(&format!("stock:{review}"))
                {
                    problem["accepted"] = json!(true);
                } else if reviews
                    .is_some_and(|known| known.iter().any(|key| !key.starts_with("region:")))
                {
                    problem["stockReviewChanged"] = json!(true);
                }
            } else if self.draft.accepted.contains(&problem_key(problem))
                || self.draft.accepted.contains(&legacy_note_key(problem))
            {
                problem["accepted"] = json!(true);
            }
        }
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

pub(crate) fn problem_key(problem: &Value) -> String {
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
    fn new(id: String, rev: u64, draft: Draft, newly_created: bool) -> Self {
        let (channel, _) = broadcast::channel(RETAINED_EVENTS);
        let events = VecDeque::from([
            json!({"type":"rev", "rev":rev, "state":"planning"}),
            json!({"type":"phase", "rev":rev, "phase":"reading", "pct":0}),
        ]);
        Self {
            id,
            newly_created,
            channel,
            inner: Mutex::new(JobState {
                rev,
                draft,
                events,
                working: true,
                verifying: false,
                part: None,
                analyzed: None,
                plan: None,
                plan_revision: None,
                motion_summary: HashMap::new(),
                input: None,
                plan_cache_keys: None,
                error: None,
                verification: None,
                verification_pct: 0,
                undo: VecDeque::new(),
                redo: VecDeque::new(),
                posts: VecDeque::new(),
                latest_post: None,
            }),
        }
    }

    pub fn lock(&self) -> Result<MutexGuard<'_, JobState>, ApiError> {
        self.inner.lock().map_err(ApiError::internal)
    }

    pub fn begin_revision(&self, state: &mut JobState, draft: Draft, rev: u64) {
        state.rev = rev;
        state.draft = draft;
        state.working = true;
        state.verifying = false;
        state.error = None;
        state.verification = None;
        state.verification_pct = 0;
        state.latest_post = None;
        state.events.clear();
        self.event(state, json!({"type":"rev", "rev":rev, "state":"planning"}));
    }

    fn fail_plan(&self, rev: u64, reason: &str, editing: bool) -> Option<Value> {
        if let Ok(mut state) = self.lock()
            && state.rev == rev
        {
            state.working = false;
            let reason =
                presentation::DiagnosticLabels::new(Some(&state.draft), state.current_plan())
                    .text(reason);
            state.error = Some(reason.clone());
            self.event(
                &mut state,
                json!({"type":"rev","rev":rev,"state":"error","message":reason}),
            );
            return editing.then(|| state.snapshot(&self.id));
        }
        None
    }

    pub fn event(&self, state: &mut JobState, event: Value) {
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

    pub fn deviation_url(&self, rev: u64) -> String {
        format!("/api/jobs/{}/verify/stock?rev={rev}", self.id)
    }

    fn verify_progress(&self, rev: u64, pct: u8) {
        if let Ok(mut state) = self.lock()
            && state.rev == rev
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
}
