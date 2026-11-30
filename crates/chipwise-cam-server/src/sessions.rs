//! Per-job revisions, immutable published plans, and background work.

mod comparisons;
mod progress;
pub(crate) use comparisons::{ComparisonKey, Comparisons, NominalTimes};
pub(crate) use progress::{Reporter, SearchProgress};

use std::{
    collections::{HashMap, VecDeque},
    fs, io,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use axum::http::StatusCode;
use chipwise_cam::{Part, Planned, Planner, analyse_step};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{Semaphore, broadcast, oneshot};
use uuid::Uuid;

use crate::{ApiError, draft::Draft, output, presentation, write_atomic};

const RETAINED_PARTS: usize = 8;
const RETAINED_HISTORY: usize = 48;
const RETAINED_EVENTS: usize = 32;
const RETAINED_POSTS: usize = 8;

pub(crate) struct App {
    pub comparisons: Comparisons,
    workspace: Option<PathBuf>,
    jobs: Mutex<HashMap<String, Arc<Session>>>,
    parts: Mutex<VecDeque<(String, Analyzed)>>,
    planners: Arc<Semaphore>,
    verifiers: Arc<Semaphore>,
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
            workspace,
            comparisons: Comparisons::default(),
            jobs: Mutex::default(),
            parts: Mutex::default(),
            planners: Arc::new(Semaphore::new(1)),
            verifiers: Arc::new(Semaphore::new(1)),
        }))
    }

    pub async fn comparison_permit(&self) -> Result<tokio::sync::OwnedSemaphorePermit, ApiError> {
        tokio::time::timeout(
            Duration::from_secs(30),
            self.planners.clone().acquire_owned(),
        )
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::TOO_EARLY,
                "The native planner is busy. Try the comparison again.",
            )
        })?
        .map_err(ApiError::internal)
    }

    pub fn create(
        self: &Arc<Self>,
        filename: &str,
        bytes: Vec<u8>,
    ) -> Result<Arc<Session>, ApiError> {
        let sha = format!("{:x}", Sha256::digest(&bytes));
        let id = Uuid::new_v4().to_string();
        let draft = Draft::new(filename, &sha);
        if let Some(workspace) = &self.workspace {
            let step = workspace.join(format!("{sha}.step"));
            if !step.exists() {
                write_atomic(&step, &bytes).map_err(ApiError::internal)?;
            }
        }
        self.persist(&id, 1, &draft)?;
        let job = Arc::new(Session::new(
            id.clone(),
            1,
            draft,
            self.comparisons.nominal_times(),
        ));
        self.jobs
            .lock()
            .map_err(ApiError::internal)?
            .insert(id, job.clone());
        self.start_plan(&job, 1, Some((sha, bytes)));
        Ok(job)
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
        let sha = persisted.draft.engine.step.sha256.clone();
        if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ApiError::internal("Invalid saved STEP fingerprint"));
        }
        let bytes = fs::read(workspace.join(format!("{sha}.step"))).map_err(ApiError::internal)?;
        if format!("{:x}", Sha256::digest(&bytes)) != sha {
            return Err(ApiError::internal(
                "Saved STEP differs from its fingerprint",
            ));
        }
        let job = Arc::new(Session::new(
            id.into(),
            persisted.rev,
            persisted.draft,
            self.comparisons.nominal_times(),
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

    fn part(&self, sha: &str, bytes: &[u8]) -> Result<Analyzed, String> {
        let mut parts = self.parts.lock().map_err(|err| err.to_string())?;
        if let Some(index) = parts.iter().position(|entry| entry.0 == sha) {
            let entry = parts.remove(index).expect("cache index under lock");
            let part = entry.1.clone();
            parts.push_front(entry);
            return Ok(part);
        }
        // All misses run under the planning permit, so two imports never analyze the same STEP.
        let part = Analyzed {
            part: Arc::new(analyse_step(bytes)?),
            engine: Arc::default(),
        };
        parts.push_front((sha.into(), part.clone()));
        parts.truncate(RETAINED_PARTS);
        Ok(part)
    }

    pub fn start_plan(
        self: &Arc<Self>,
        job: &Arc<Session>,
        rev: u64,
        upload: Option<(String, Vec<u8>)>,
    ) -> oneshot::Receiver<()> {
        let (done, result) = oneshot::channel();
        let app = self.clone();
        let job = job.clone();
        tokio::spawn(async move {
            let worker = job.clone();
            let work_app = app.clone();
            let permit = app
                .planners
                .clone()
                .acquire_owned()
                .await
                .expect("planner open");
            let result = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                work_app.plan(&worker, rev, upload)
            })
            .await;
            let error = result
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            if let Err(error) = error {
                job.fail_plan(rev, &error);
            }
            let _ = done.send(());
            app.start_verification(&job, rev);
        });
        result
    }

    fn plan(
        &self,
        job: &Session,
        rev: u64,
        upload: Option<(String, Vec<u8>)>,
    ) -> Result<(), String> {
        let mut state = job.lock().map_err(|error| error.message)?;
        if state.rev != rev {
            return Ok(());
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
            analyzed = Some(self.part(&sha, &bytes)?);
        }
        let analyzed = analyzed.ok_or("STEP import did not finish")?;
        let part = &analyzed.part;
        let mut state = job.lock().map_err(|error| error.message)?;
        if state.rev != rev {
            return Ok(());
        }
        state.part = Some(part.clone());
        state.analyzed = Some(analyzed.clone());
        job.phase(&mut state, "features", 100);
        job.phase(&mut state, "planning", 0);
        drop(state);

        let input = draft.prepare(part)?;
        let key = serde_json::to_value(&input).map_err(|error| error.to_string())?;
        let plan = if prior_input.as_ref() == Some(&key) && prior.is_some() {
            prior.expect("cached input has a plan")
        } else {
            let mut engine = analyzed.engine.lock().map_err(|error| error.to_string())?;
            Arc::new(engine.plan_preview(part, input)?)
        };

        let mut state = job.lock().map_err(|error| error.message)?;
        if state.rev != rev {
            return Ok(());
        }
        state.draft.reconcile(&plan);
        // Compare against the same prepared engine fields next time, excluding calculated
        // values and treating the newly resolved automatic setups as the current inputs.
        state.input = state
            .draft
            .prepare(part)
            .ok()
            .and_then(|input| serde_json::to_value(input).ok())
            .or(Some(key));
        state.plan = Some(plan);
        state.working = false;
        job.phase(&mut state, "planning", 100);
        job.phase(&mut state, "feeds", 100);
        job.event(
            &mut state,
            json!({"type":"rev", "rev":rev, "state":"ready"}),
        );
        Ok(())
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
        job.phase(&mut state, "verifying", 0);
        job.event(&mut state, json!({"type":"verify", "rev":rev, "pct":0}));
        let draft = state.draft.clone();
        drop(state);

        let permits = self.verifiers.clone();
        let job = job.clone();
        tokio::spawn(async move {
            let mesh_url = format!("/api/jobs/{}/verify/stock?rev={rev}", job.id);
            let permit = permits.acquire_owned().await.expect("verifier open");
            let result = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                output::verification(&part, &plan, &draft, rev, &mesh_url)
            })
            .await;
            let Ok(mut state) = job.lock() else {
                return;
            };
            if state.rev != rev {
                return;
            }
            state.verifying = false;
            match result {
                Ok(mut verification) => {
                    state.apply_acceptances(&mut verification);
                    state.verification = Some(verification);
                }
                Err(error) => {
                    state.error = Some(format!("Verification did not finish: {error}"));
                }
            }
            job.phase(&mut state, "verifying", 100);
            job.event(&mut state, json!({"type":"verify", "rev":rev, "pct":100}));
        });
        true
    }
}

#[derive(Clone)]
struct Analyzed {
    part: Arc<Part>,
    engine: Arc<Mutex<Planner>>,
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

pub(crate) struct Session {
    pub id: String,
    inner: Mutex<JobState>,
    channel: broadcast::Sender<Value>,
}

pub(crate) struct JobState {
    pub search_progress: SearchProgress,
    pub nominal_times: Arc<NominalTimes>,
    pub rev: u64,
    pub draft: Draft,
    pub part: Option<Arc<Part>>,
    analyzed: Option<Analyzed>,
    pub plan: Option<Arc<Planned>>,
    input: Option<Value>,
    pub working: bool,
    pub error: Option<String>,
    pub verification: Option<Value>,
    verifying: bool,
    pub undo: VecDeque<(String, Draft)>,
    pub redo: VecDeque<(String, Draft)>,
    pub posts: VecDeque<(String, Arc<output::Posted>)>,
    pub latest_post: Option<String>,
    events: VecDeque<Value>,
}

impl JobState {
    pub fn snapshot(&self, id: &str) -> Value {
        presentation::snapshot(
            id,
            self.rev,
            &self.draft,
            self.part.as_deref(),
            self.current_plan(),
            self.verification.as_ref(),
            self.working,
            self.error.as_deref(),
        )
    }

    pub fn comparison_planner(&self) -> Result<Arc<Mutex<Planner>>, ApiError> {
        if self.verifying {
            return Err(ApiError::new(
                StatusCode::TOO_EARLY,
                "Wait for the current verification",
            ));
        }
        self.planner()
    }

    pub fn planner(&self) -> Result<Arc<Mutex<Planner>>, ApiError> {
        self.analyzed
            .as_ref()
            .map(|a| a.engine.clone())
            .ok_or_else(|| ApiError::new(StatusCode::TOO_EARLY, "STEP analysis is in progress"))
    }

    pub fn current_plan(&self) -> Option<&Planned> {
        if self.working || self.error.is_some() {
            None
        } else {
            self.plan.as_deref()
        }
    }

    pub fn matches_input(&self, input: &Value) -> bool {
        self.input.as_ref() == Some(input)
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

    pub fn latest_post(&self) -> Option<&output::Posted> {
        self.latest_post
            .as_deref()
            .and_then(|key| self.saved_post(key))
            .map(Arc::as_ref)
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
            // Acceptance is scoped to the full finding text and location. Reusing an integer
            // display ID after a new finding arrives cannot acknowledge a different problem.
            if output::can_accept(problem) && self.draft.accepted.contains(&problem_key(problem)) {
                problem["accepted"] = json!(true);
            }
        }
    }
}

pub(crate) fn problem_key(problem: &Value) -> String {
    if let Some(review) = output::stock_review(problem) {
        return format!("stock:{review}");
    }
    let mut value = problem.clone();
    if let Some(fields) = value.as_object_mut() {
        // Keep locators and clearer contact labels out of the persisted identity.
        // Remove these first so the original note encoding remains compatible.
        for field in [
            "nearestFeature",
            "nearestOp",
            "contactBody",
            "contactStatus",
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
    fn new(id: String, rev: u64, draft: Draft, nominal_times: NominalTimes) -> Self {
        let (channel, _) = broadcast::channel(RETAINED_EVENTS);
        let events = VecDeque::from([
            json!({"type":"rev", "rev":rev, "state":"planning"}),
            json!({"type":"phase", "rev":rev, "phase":"reading", "pct":0}),
        ]);
        Self {
            id,
            channel,
            inner: Mutex::new(JobState {
                search_progress: SearchProgress::default(),
                nominal_times: Arc::new(nominal_times),
                rev,
                draft,
                events,
                working: true,
                verifying: false,
                part: None,
                analyzed: None,
                plan: None,
                input: None,
                error: None,
                verification: None,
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
        state.search_progress = SearchProgress::default();
        state.nominal_times = Arc::new(state.nominal_times.next_revision());
        state.draft = draft;
        state.working = true;
        state.verifying = false;
        state.error = None;
        state.verification = None;
        state.latest_post = None;
        state.events.clear();
        self.event(state, json!({"type":"rev", "rev":rev, "state":"planning"}));
    }

    fn fail_plan(&self, rev: u64, reason: &str) {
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
        }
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
    }
}
