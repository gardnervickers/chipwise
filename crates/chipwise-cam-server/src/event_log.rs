//! Bounded diagnostic events for a local workbench or Lab session.

use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Deserialize;
use serde_json::{Map, Value, json};
use tempfile::TempDir;
use uuid::Uuid;

pub(crate) const MAX_CLIENT_BODY: usize = 16 * 1024;
const MAX_CLIENT_BATCH: usize = 32;
const MAX_CLIENT_FILE: u64 = 1024 * 1024;
const MAX_SESSION_FILE: u64 = 4 * 1024 * 1024;
const MAX_LAB_SESSIONS: usize = 64;

pub(crate) struct EventLog {
    root: PathBuf,
    _temporary: Option<TempDir>,
    writer: Mutex<Writer>,
}

#[derive(Default)]
struct Writer {
    lab_sessions: HashSet<Uuid>,
    warned: bool,
}

pub(crate) struct ClientBatch(Vec<(Option<u64>, Value)>);

impl ClientBatch {
    /// Validate the entire batch before writing any of it. The original fields
    /// are kept only after the typed schema has rejected unknown fields and values.
    pub(crate) fn validate(
        events: Vec<Map<String, Value>>,
        current_revision: Option<u64>,
    ) -> Option<Self> {
        if events.is_empty() || events.len() > MAX_CLIENT_BATCH {
            return None;
        }
        events
            .into_iter()
            .map(|mut fields| {
                let revision = match (current_revision, fields.remove("revision")) {
                    (Some(current), Some(value)) => {
                        Some(value.as_u64().filter(|rev| (1..=current).contains(rev))?)
                    }
                    (None, None) => None,
                    (None, Some(value)) if value.as_u64() == Some(0) => None,
                    _ => return None,
                };
                let value = Value::Object(fields);
                if !serde_json::from_value::<ClientEvent>(value.clone())
                    .ok()?
                    .valid(current_revision.is_none(), revision)
                {
                    return None;
                }
                Some((revision, value))
            })
            .collect::<Option<Vec<_>>>()
            .map(Self)
    }
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum ClientEvent {
    PlanState(PollFields),
    StuckPending(PollFields),
    RefusalShown(RefusalFields),
    SeekRequested(SeekFields),
    SeekCompleted(SeekFields),
    SeekTimeout(SeekFields),
    SeekFailed(SeekFields),
    SeekSuperseded(SeekFields),
    LoadError(ErrorFields),
    RenderError(ErrorFields),
}

impl ClientEvent {
    fn valid(&self, lab: bool, revision: Option<u64>) -> bool {
        match self {
            Self::PlanState(fields) => !lab && fields.valid(revision),
            Self::StuckPending(fields) => {
                !lab && fields.state.is_pending() && fields.valid(revision)
            }
            Self::RefusalShown(fields) => !lab && fields.op_index > 0,
            Self::SeekRequested(fields)
            | Self::SeekCompleted(fields)
            | Self::SeekTimeout(fields)
            | Self::SeekFailed(fields)
            | Self::SeekSuperseded(fields) => {
                fields.target_time.is_finite()
                    && fields.target_time >= 0.
                    && fields.move_index < fields.move_total
            }
            Self::LoadError(fields) | Self::RenderError(fields) => {
                fields.stage.is_lab() == lab
                    && fields
                        .status
                        .is_none_or(|status| status == 0 || (100..600).contains(&status))
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RefusalFields {
    op_index: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PollFields {
    state: PollState,
    #[serde(rename = "elapsed_ms")]
    _elapsed_ms: u64,
    #[serde(rename = "queued")]
    _queued: bool,
    #[serde(rename = "editing")]
    _editing: bool,
    #[serde(rename = "server_planning")]
    _server_planning: bool,
    snapshot_revision: Option<u64>,
}

impl PollFields {
    fn valid(&self, revision: Option<u64>) -> bool {
        self.snapshot_revision
            .is_none_or(|snapshot| snapshot > 0 && Some(snapshot) <= revision)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum PollState {
    Pending,
    Planning,
    Verifying,
    Ready,
    Refused,
    Blocked,
    Failed,
    Empty,
    Offline,
}

impl PollState {
    fn is_pending(&self) -> bool {
        matches!(self, Self::Pending | Self::Planning | Self::Verifying)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeekFields {
    #[serde(rename = "seek_id")]
    _seek_id: u64,
    target_time: f64,
    move_index: u32,
    move_total: u32,
    #[serde(rename = "elapsed_ms")]
    _elapsed_ms: u64,
    #[serde(rename = "origin")]
    _origin: SeekOrigin,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SeekOrigin {
    Scrub,
    Jump,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ErrorFields {
    stage: ErrorStage,
    status: Option<u16>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ErrorStage {
    Job,
    Verification,
    Paths,
    Features,
    Summary,
    PartMesh,
    StockMesh,
    FixtureMesh,
    SimulationManifest,
    SimulationVolume,
    SimulationUpload,
    Viewport,
    LabIndex,
    LabCase,
    LabReport,
    LabVolume,
    LabViewport,
}

impl ErrorStage {
    fn is_lab(&self) -> bool {
        matches!(
            self,
            Self::LabIndex | Self::LabCase | Self::LabReport | Self::LabVolume | Self::LabViewport
        )
    }
}

impl EventLog {
    pub(crate) fn open(
        workspace: Option<&Path>,
        location: Option<PathBuf>,
    ) -> io::Result<Option<Self>> {
        let location =
            location.or_else(|| std::env::var_os("CHIPWISE_CAM_EVENT_LOG_DIR").map(PathBuf::from));
        let (root, temporary) = match (location, workspace) {
            (Some(path), _) if path == Path::new("off") => return Ok(None),
            (Some(path), _) => (path, None),
            (None, Some(workspace)) => (workspace.to_owned(), None),
            (None, None) => {
                let dir = tempfile::Builder::new()
                    .prefix("chipwise-cam-events-")
                    .tempdir()?;
                (dir.path().to_owned(), Some(dir))
            }
        };
        fs::create_dir_all(&root)?;
        Ok(Some(Self {
            root: root.canonicalize()?,
            _temporary: temporary,
            writer: Mutex::default(),
        }))
    }

    pub(crate) fn server(
        &self,
        job: Option<&str>,
        revision: Option<u64>,
        event: &str,
        mut fields: Value,
    ) {
        fields["event"] = json!(event);
        self.server_batch(job, revision, [fields]);
    }

    pub(crate) fn server_batch(
        &self,
        job: Option<&str>,
        revision: Option<u64>,
        events: impl IntoIterator<Item = Value>,
    ) {
        let _ = self.append(
            job.unwrap_or("_server"),
            None,
            job,
            "server",
            events.into_iter().map(|fields| (revision, fields)),
            MAX_SESSION_FILE,
        );
    }

    pub(crate) fn client(&self, job: &str, batch: ClientBatch) -> bool {
        self.append(job, None, Some(job), "client", batch.0, MAX_CLIENT_FILE)
    }

    pub(crate) fn lab(&self, session: Uuid, batch: ClientBatch) -> bool {
        self.append(
            &format!("lab-{session}"),
            Some(session),
            None,
            "client",
            batch.0,
            MAX_CLIENT_FILE,
        )
    }

    /// Serialize complete lines before taking the shared writer lock. A cap
    /// on client data leaves headroom for server lifecycle and export evidence.
    fn append(
        &self,
        session: &str,
        lab: Option<Uuid>,
        job: Option<&str>,
        source: &str,
        events: impl IntoIterator<Item = (Option<u64>, Value)>,
        limit: u64,
    ) -> bool {
        let mut bytes = Vec::new();
        for (revision, mut fields) in events {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            fields["version"] = json!(1);
            fields["ts_ms"] = json!(now.as_millis() as u64);
            fields["session_id"] = json!(session);
            fields["job_id"] = json!(job);
            fields["revision"] = json!(revision);
            fields["source"] = json!(source);
            serde_json::to_writer(&mut bytes, &fields).expect("serialize an event value");
            bytes.push(b'\n');
            if bytes.len() as u64 > limit {
                return false;
            }
        }
        if bytes.is_empty() {
            return true;
        }

        let mut writer = self.writer.lock().expect("event log writer");
        if let Some(lab) = lab {
            if writer.lab_sessions.len() >= MAX_LAB_SESSIONS && !writer.lab_sessions.contains(&lab)
            {
                return false;
            }
            writer.lab_sessions.insert(lab);
        }
        let result = (|| {
            let directory = self.root.join(session);
            fs::create_dir_all(&directory)?;
            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(directory.join("events.jsonl"))?;
            if file.metadata()?.len().saturating_add(bytes.len() as u64) > limit {
                return Ok(false);
            }
            file.write_all(&bytes)?;
            Ok(true)
        })();
        result.unwrap_or_else(|error: io::Error| {
            if !writer.warned {
                eprintln!("chipwise-cam: event log write failed: {error}");
                writer.warned = true;
            }
            false
        })
    }
}
