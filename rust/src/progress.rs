//! Bounded, provisional path observations from the authoritative posting loop.
//!
//! These line segments visualize nominal committed motions, before NC rounding.
//! They are never a program, a stock checkpoint, or export authority. Callback
//! failures and exhausted budgets stop observations without changing generation.
use camlib::{
    motion::{Curve, Motion, MoveKind},
    verification::Status,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::mem::size_of;

pub const STREAM_VERSION: u32 = 1;
pub const MAX_PREVIEW_BYTES: usize = 1_048_576;
pub const MAX_CHUNK_BYTES: usize = 65_536;
pub const MAX_CHUNKS: u32 = 128;
const MAX_SEGMENTS_PER_CHUNK: usize = 1024;
const GEOMETRY_TOLERANCE_MM: f64 = 1e-5;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewContext {
    /// Dispatcher tag; the client compares it with its exact current job.
    /// Task contents and task fingerprint are independently checked in Rust.
    pub job_fingerprint: String,
    /// Fresh for every execution/retry, even with the same immutable task.
    pub attempt_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewOptions {
    /// The dispatcher reserves this from its aggregate run budget before launch.
    pub max_preview_bytes: usize,
    pub segments_per_chunk: usize,
    pub max_segments_per_motion: usize,
    pub chord_tolerance_mm: f64,
    /// Optional exact-delta replay; independent of whether path drawing is enabled.
    pub simulation: Option<crate::simulation::ReplayOptions>,
}

impl Default for PreviewOptions {
    fn default() -> Self {
        Self {
            max_preview_bytes: MAX_PREVIEW_BYTES,
            segments_per_chunk: 256,
            max_segments_per_motion: 1024,
            chord_tolerance_mm: 0.05,
            simulation: None,
        }
    }
}

impl PreviewOptions {
    fn validate(&self) -> Result<(), String> {
        if self.max_preview_bytes > MAX_PREVIEW_BYTES
            || !(1..=MAX_SEGMENTS_PER_CHUNK).contains(&self.segments_per_chunk)
            || !(1..=4096).contains(&self.max_segments_per_motion)
            || !self.chord_tolerance_mm.is_finite()
            || !(0.001..=1.).contains(&self.chord_tolerance_mm)
        {
            return Err("provisional path options exceed bounded preview limits".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewSummary {
    pub stream_version: u32,
    pub provisional: bool,
    /// All provisional chunks are retired on final delivery, including refusal.
    pub retire_on_completion: bool,
    pub emitted_bytes: usize,
    pub chunks: u32,
    pub emitted_segments: u64,
    pub observed_motions: u64,
    pub truncated: bool,
    pub approximation_limited: bool,
    pub callback_failed: bool,
    pub reason: Option<String>,
}

#[derive(Serialize)]
pub struct PreviewRun {
    /// Exactly runtime::run_task's value, with its original result fingerprint.
    pub result: Value,
    pub preview: PreviewSummary,
    pub simulation: Option<Value>,
    /// Native ownership; the WASM bridge retains this behind a bounded handle.
    #[serde(skip)]
    pub archive: Option<crate::simulation::ReplayArchive>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MotionSpan {
    motion_id: String,
    segment_offset: usize,
    subdivision_start: usize,
    count: usize,
    total: usize,
}

struct Observer<F> {
    context: PreviewContext,
    options: PreviewOptions,
    task_id: String,
    task_fingerprint: String,
    setup_id: String,
    stamp: Value,
    emit: F,
    summary: PreviewSummary,
    operation_id: Option<String>,
    tool_id: Option<String>,
    last_observed_id: Option<u64>,
    first_motion_id: Option<u64>,
    last_motion_id: Option<u64>,
    positions: Vec<f32>,
    flags: Vec<u8>,
    spans: Vec<MotionSpan>,
    max_chord_error: f64,
    max_rounding_error: f64,
    approximation_limited: bool,
    stopped: bool,
    archive: Option<crate::simulation::ReplayArchive>,
    simulation_error: Option<String>,
}

fn bounded_string(value: &Value, key: &str, limit: usize) -> Result<String, String> {
    value[key]
        .as_str()
        .filter(|value| !value.is_empty() && value.len() <= limit)
        .map(String::from)
        .ok_or_else(|| format!("provisional paths require a bounded {key}"))
}

impl<F> Observer<F>
where
    F: FnMut(&str, &[f32], &[u8]) -> Result<(), String>,
{
    fn new(
        task: &Value,
        context: PreviewContext,
        options: PreviewOptions,
        emit: F,
    ) -> Result<Self, String> {
        crate::runtime::validate_task(task)?;
        options.validate()?;
        if context.job_fingerprint.is_empty()
            || context.job_fingerprint.len() > 128
            || context.attempt_id.is_empty()
            || context.attempt_id.len() > 128
        {
            return Err(
                "provisional paths require bounded job and execution-attempt identities".into(),
            );
        }
        let stamp = task["stamp"].clone();
        for key in [
            "requestId",
            "generationId",
            "projectId",
            "projectFingerprint",
            "sourceHash",
            "inputFingerprint",
        ] {
            bounded_string(&stamp, key, 256)?;
        }
        if stamp["projectRevision"]
            .as_u64()
            .is_none_or(|revision| revision > 9_007_199_254_740_991)
            || serde_json::to_vec(&stamp)
                .map_err(|error| error.to_string())?
                .len()
                > 8192
        {
            return Err("provisional paths require an exact bounded project stamp".into());
        }
        let capacity = options.segments_per_chunk;
        let (archive, simulation_error) = match options.simulation.clone() {
            Some(replay) => match crate::simulation::ReplayArchive::new(task, replay) {
                Ok(archive) => (Some(archive), None),
                Err(error) => (None, Some(error.chars().take(256).collect())),
            },
            None => (None, None),
        };
        Ok(Self {
            context,
            options,
            task_id: bounded_string(task, "id", 256)?,
            task_fingerprint: bounded_string(task, "taskFingerprint", 256)?,
            setup_id: bounded_string(task, "setup", 256)?,
            stamp,
            emit,
            summary: PreviewSummary {
                stream_version: STREAM_VERSION,
                provisional: true,
                retire_on_completion: true,
                emitted_bytes: 0,
                chunks: 0,
                emitted_segments: 0,
                observed_motions: 0,
                truncated: false,
                approximation_limited: false,
                callback_failed: false,
                reason: None,
            },
            operation_id: None,
            tool_id: None,
            last_observed_id: None,
            first_motion_id: None,
            last_motion_id: None,
            positions: Vec::with_capacity(capacity * 6),
            flags: Vec::with_capacity(capacity),
            spans: Vec::with_capacity(64),
            max_chord_error: 0.,
            max_rounding_error: 0.,
            approximation_limited: false,
            stopped: false,
            archive,
            simulation_error,
        })
    }

    fn archive_call(
        &mut self,
        call: impl FnOnce(&mut crate::simulation::ReplayArchive) -> Result<(), String>,
    ) {
        if let Some(archive) = &mut self.archive {
            if let Err(error) = call(archive) {
                self.simulation_error = Some(error.chars().take(256).collect());
                self.archive = None;
            }
        }
    }

    fn stop(&mut self, reason: &str) {
        self.stopped = true;
        self.summary.truncated = true;
        self.summary
            .reason
            .get_or_insert_with(|| reason.chars().take(256).collect());
        self.positions.clear();
        self.flags.clear();
        self.spans.clear();
    }

    fn flush(&mut self) {
        if self.stopped || self.flags.is_empty() {
            return;
        }
        let metadata = json!({
            "streamVersion": STREAM_VERSION, "type": "provisional-toolpath",
            "provisional": true, "basis": "nominal-motion-after-post-readback",
            "encoding": "segment-pairs-f32-mm-v1",
            "jobFingerprint": self.context.job_fingerprint,
            "attemptId": self.context.attempt_id, "taskId": self.task_id,
            "taskFingerprint": self.task_fingerprint, "setupId": self.setup_id,
            "stamp": self.stamp, "operationId": self.operation_id,
            "toolId": self.tool_id, "sequence": self.summary.chunks,
            "firstMotionId": self.first_motion_id.map(|id| id.to_string()),
            "lastMotionId": self.last_motion_id.map(|id| id.to_string()),
            "segmentCount": self.flags.len(), "maxChordErrorMm": self.max_chord_error,
            "maxEndpointRoundingMm": self.max_rounding_error,
            "approximationLimited": self.approximation_limited,
            "motionSpans": self.spans,
        });
        let encoded = match serde_json::to_string(&metadata) {
            Ok(value) => value,
            Err(_) => {
                self.stop("preview metadata encoding failed");
                return;
            }
        };
        let size = encoded.len() + self.positions.len() * size_of::<f32>() + self.flags.len();
        if size > MAX_CHUNK_BYTES
            || self.summary.chunks >= MAX_CHUNKS
            || self
                .summary
                .emitted_bytes
                .checked_add(size)
                .is_none_or(|total| total > self.options.max_preview_bytes)
        {
            self.stop("preview budget exhausted");
            return;
        }
        // Reserve before invoking foreign code: a callback may post its transfer
        // and then throw. Even that attempt remains counted against the cap.
        self.summary.emitted_bytes += size;
        self.summary.chunks += 1;
        self.summary.emitted_segments += self.flags.len() as u64;
        if (self.emit)(&encoded, &self.positions, &self.flags).is_err() {
            self.summary.callback_failed = true;
            self.stop("preview callback failed");
            return;
        }
        self.positions.clear();
        self.flags.clear();
        self.spans.clear();
        self.first_motion_id = None;
        self.last_motion_id = None;
        self.max_chord_error = 0.;
        self.max_rounding_error = 0.;
        self.approximation_limited = false;
    }

    fn observe_motion(&mut self, motion: &Motion, status: Option<Status>) -> Result<(), String> {
        self.summary.observed_motions += 1;
        if self.stopped {
            return Ok(());
        }
        if self.operation_id.as_deref() != Some(motion.operation.as_str())
            || motion.tool.len() > 256
            || self.last_observed_id.is_some_and(|last| motion.id <= last)
        {
            return Err("preview motion attribution or order mismatch".into());
        }
        self.last_observed_id = Some(motion.id);
        if self
            .tool_id
            .as_deref()
            .is_some_and(|tool| tool != motion.tool)
        {
            self.flush();
        }
        self.tool_id = Some(motion.tool.clone());
        let prepared = motion.curve.prepare(GEOMETRY_TOLERANCE_MM)?;
        let (segments, chord_error, limited) = match &motion.curve {
            Curve::Line { .. } => (1, 0., false),
            Curve::Arc {
                start,
                center,
                plane,
                sweep_rad,
                ..
            }
            | Curve::Helix {
                start,
                center,
                plane,
                sweep_rad,
                ..
            } => {
                let [u, v, _] = plane.axes();
                let radius = (start[u] - center[u]).hypot(start[v] - center[v]);
                let angle = (1. - self.options.chord_tolerance_mm.min(radius) / radius).acos() * 2.;
                let wanted = (sweep_rad.abs() / angle.max(1e-9)).ceil().max(1.);
                if wanted > self.options.max_segments_per_motion as f64 {
                    self.approximation_limited = true;
                    self.summary.approximation_limited = true;
                }
                let segments =
                    (wanted.min(self.options.max_segments_per_motion as f64) as usize).max(1);
                let step = sweep_rad.abs() / segments as f64;
                let error = if step >= std::f64::consts::PI {
                    2. * radius
                } else {
                    radius * (1. - (step / 2.).cos())
                };
                (
                    segments,
                    error + GEOMETRY_TOLERANCE_MM,
                    wanted > self.options.max_segments_per_motion as f64,
                )
            }
        };
        let kind = match motion.kind {
            MoveKind::Rapid => 0,
            MoveKind::Cut => 1,
            MoveKind::Plunge => 2,
            MoveKind::Lead => 3,
            MoveKind::Link => 4,
            MoveKind::Retract => 5,
            MoveKind::Tap => 6,
            MoveKind::Shift => 7,
            MoveKind::Thread => 8,
        };
        let check = match status {
            Some(Status::Clear) => 16,
            Some(Status::Uncertain) => 32,
            _ => 0,
        };
        let mut start = motion.curve.start();
        let motion_id = motion.id.to_string();
        for segment in 0..segments {
            if self.stopped {
                break;
            }
            let continues = self
                .spans
                .last()
                .is_some_and(|span| span.motion_id == motion_id);
            if !continues && self.spans.len() >= 64 {
                self.flush();
            }
            if self.stopped {
                break;
            }
            let end = prepared.position((segment + 1) as f64 / segments as f64)?;
            for point in [start, end] {
                let rounded = point.map(|coordinate| coordinate as f32);
                let error = point
                    .into_iter()
                    .zip(rounded)
                    .map(|(a, b)| (a - f64::from(b)).powi(2))
                    .sum::<f64>()
                    .sqrt();
                self.max_rounding_error = self.max_rounding_error.max(error);
                self.positions.extend(rounded);
            }
            self.flags.push(kind | check);
            if self
                .spans
                .last()
                .is_some_and(|span| span.motion_id == motion_id)
            {
                self.spans.last_mut().unwrap().count += 1;
            } else {
                self.spans.push(MotionSpan {
                    motion_id: motion_id.clone(),
                    segment_offset: self.flags.len() - 1,
                    subdivision_start: segment,
                    count: 1,
                    total: segments,
                });
            }
            self.first_motion_id.get_or_insert(motion.id);
            self.last_motion_id = Some(motion.id);
            self.max_chord_error = self.max_chord_error.max(chord_error);
            self.approximation_limited |= limited;
            if self.flags.len() >= self.options.segments_per_chunk {
                self.flush();
            }
            start = end;
        }
        Ok(())
    }
}

impl<F> crate::post::PostObserver for Observer<F>
where
    F: FnMut(&str, &[f32], &[u8]) -> Result<(), String>,
{
    fn operation_started(&mut self, id: &str) -> Result<(), String> {
        self.flush();
        if id.is_empty() || id.len() > 256 {
            self.stop("preview operation identity is invalid");
        }
        self.operation_id = Some(id.into());
        self.tool_id = None;
        Ok(())
    }
    fn stock_chunk(
        &mut self,
        raw: &[u8],
        motion: &Motion,
        status: Option<Status>,
        _check: Option<&[u8]>,
    ) -> Result<(), String> {
        self.archive_call(|archive| archive.push(raw, motion, status));
        Ok(())
    }
    fn diagnostic(
        &mut self,
        motion: &Motion,
        check: &camlib::stream_verification::Check,
    ) -> Result<(), String> {
        self.archive_call(|archive| archive.record_diagnostic(Some(motion), check));
        Ok(())
    }
    fn material_report(
        &mut self,
        check: &camlib::stream_verification::Check,
    ) -> Result<(), String> {
        self.archive_call(|archive| archive.record_diagnostic(None, check));
        Ok(())
    }
    fn motion(&mut self, motion: &Motion, status: Option<Status>) -> Result<(), String> {
        if self.observe_motion(motion, status).is_err() {
            self.stop("preview geometry is unavailable");
        }
        Ok(())
    }
    fn operation_finished(&mut self, _id: &str, _start: u64, _end: u64) -> Result<(), String> {
        self.flush();
        self.operation_id = None;
        self.tool_id = None;
        Ok(())
    }
}

/// One authoritative execution, with a passive bounded observer. The return
/// wrapper keeps preview accounting outside the original signed task result.
pub fn run_task_stream<F>(
    task: &Value,
    context: PreviewContext,
    options: PreviewOptions,
    emit: F,
) -> Result<PreviewRun, String>
where
    F: FnMut(&str, &[f32], &[u8]) -> Result<(), String>,
{
    let mut observer = Observer::new(task, context, options, emit)?;
    let result = crate::runtime::run_task_observed(task, Some(&mut observer))?;
    observer.archive_call(|archive| archive.bind_final(&result));
    if ["complete", "uncertain"].contains(&result["status"].as_str().unwrap_or("")) {
        observer.flush();
    } else {
        observer.stop("generation did not complete; retire all provisional paths");
    }
    let simulation = observer
        .archive
        .as_ref()
        .map(|archive| json!({"available":true,"metadata":archive.metadata()}))
        .or_else(|| {
            observer
                .simulation_error
                .map(|reason| json!({"available":false,"reason":reason}))
        });
    Ok(PreviewRun {
        result,
        preview: observer.summary,
        simulation,
        archive: observer.archive,
    })
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(js_name = run_task_stream)]
pub fn run_task_stream_json(
    task: &str,
    context: &str,
    options: Option<String>,
    callback: &js_sys::Function,
) -> Result<String, wasm_bindgen::JsError> {
    use wasm_bindgen::JsValue;
    let task = serde_json::from_str(task)
        .map_err(|error| wasm_bindgen::JsError::new(&format!("stream task JSON: {error}")))?;
    let context: PreviewContext = serde_json::from_str(context)
        .map_err(|error| wasm_bindgen::JsError::new(&format!("stream context JSON: {error}")))?;
    let mut options: PreviewOptions = serde_json::from_str(options.as_deref().unwrap_or("{}"))
        .map_err(|error| wasm_bindgen::JsError::new(&format!("stream options JSON: {error}")))?;
    let registered_context = context.clone();
    let mut unavailable = None;
    let mut reservation = match options.simulation.as_ref() {
        Some(options) => match replay_registry::reserve(options.max_bytes) {
            Ok(reservation) => Some(reservation),
            Err(reason) => {
                unavailable = Some(reason);
                None
            }
        },
        None => None,
    };
    if unavailable.is_some() {
        options.simulation = None;
    }
    let mut run = run_task_stream(&task, context, options, |metadata, positions, flags| {
        callback
            .call3(
                &JsValue::NULL,
                &JsValue::from_str(metadata),
                &js_sys::Float32Array::from(positions),
                &js_sys::Uint8Array::from(flags),
            )
            .map(|_| ())
            .map_err(|_| "preview callback failed".into())
    })
    .map_err(|error| wasm_bindgen::JsError::new(&error))?;
    if let Some(archive) = run.archive.take() {
        match reservation
            .take()
            .ok_or_else(|| "simulation capture had no reserved registry capacity".to_string())
            .and_then(|reservation| reservation.retain(archive, registered_context))
        {
            Ok((handle, metadata)) => {
                run.simulation = Some(json!({"available":true,"handle":handle,"metadata":metadata}))
            }
            Err(reason) => run.simulation = Some(json!({"available":false,"reason":reason})),
        }
    } else if let Some(reason) = unavailable {
        run.simulation = Some(json!({"available":false,"reason":reason}));
    }
    serde_json::to_string(&run).map_err(|error| wasm_bindgen::JsError::new(&error.to_string()))
}

/// Per-worker storage. Reserve before capture so a third in-flight task cannot
/// transiently allocate another archive over the retained payload budget.
#[cfg(target_arch = "wasm32")]
mod replay_registry {
    use super::*;
    use std::{cell::RefCell, collections::BTreeMap};

    const MAX_HANDLES: usize = 2;
    const MAX_BYTES: usize = 64 * 1024 * 1024;
    struct Entry {
        archive: crate::simulation::ReplayArchive,
        context: PreviewContext,
        bytes: usize,
    }
    struct Registry {
        next: u64,
        used: usize,
        reserved: usize,
        slots: usize,
        entries: BTreeMap<String, Entry>,
    }
    thread_local! {
        static REGISTRY: RefCell<Registry> = RefCell::new(Registry { next: 1, used: 0, reserved: 0, slots: 0, entries: BTreeMap::new() });
    }
    pub(super) struct Reservation {
        bytes: usize,
        active: bool,
    }
    pub(super) fn reserve(bytes: usize) -> Result<Reservation, String> {
        if bytes > crate::simulation::MAX_ARCHIVE_BYTES {
            return Err("simulation capture exceeds the per-task replay budget".into());
        }
        REGISTRY.with(|registry| {
            let mut registry = registry.borrow_mut();
            if registry.entries.len() + registry.slots >= MAX_HANDLES
                || registry.used.checked_add(registry.reserved).and_then(|total| total.checked_add(bytes)).is_none_or(|total| total > MAX_BYTES) {
                return Err("simulation registry is full; release an existing archive before capturing another".into());
            }
            registry.reserved += bytes; registry.slots += 1;
            Ok(Reservation { bytes, active: true })
        })
    }
    impl Reservation {
        pub(super) fn retain(
            mut self,
            archive: crate::simulation::ReplayArchive,
            context: PreviewContext,
        ) -> Result<(String, Value), String> {
            let bytes = archive.retained_bytes();
            if bytes > self.bytes {
                return Err("simulation archive exceeded its reserved payload budget".into());
            }
            REGISTRY.with(|registry| {
                let mut registry = registry.borrow_mut();
                let next = registry
                    .next
                    .checked_add(1)
                    .ok_or("simulation handle identity is exhausted")?;
                let handle = format!("simulation-{}", registry.next);
                let mut metadata = archive.metadata();
                attach(&mut metadata, &handle, &context);
                registry.next = next;
                registry.reserved -= self.bytes;
                registry.slots -= 1;
                self.active = false;
                registry.used += bytes;
                registry.entries.insert(
                    handle.clone(),
                    Entry {
                        archive,
                        context,
                        bytes,
                    },
                );
                Ok((handle, metadata))
            })
        }
    }
    impl Drop for Reservation {
        fn drop(&mut self) {
            if self.active {
                REGISTRY.with(|registry| {
                    let mut registry = registry.borrow_mut();
                    registry.reserved -= self.bytes;
                    registry.slots -= 1;
                });
            }
        }
    }
    fn attach(value: &mut Value, handle: &str, context: &PreviewContext) {
        value["handle"] = json!(handle);
        value["binding"]["jobFingerprint"] = json!(context.job_fingerprint);
        value["binding"]["attemptId"] = json!(context.attempt_id);
        value["binding"]["handle"] = json!(handle);
    }
    pub(super) fn query(
        handle: &str,
        call: impl FnOnce(&crate::simulation::ReplayArchive) -> Result<Value, String>,
    ) -> Result<String, String> {
        REGISTRY.with(|registry| {
            let registry = registry.borrow();
            let entry = registry
                .entries
                .get(handle)
                .ok_or("simulation handle is released, stale, or belongs to another worker")?;
            let mut value = call(&entry.archive)?;
            attach(&mut value, handle, &entry.context);
            serde_json::to_string(&value).map_err(|error| error.to_string())
        })
    }
    pub(super) fn release(handle: &str) -> bool {
        REGISTRY.with(|registry| {
            let mut registry = registry.borrow_mut();
            if let Some(entry) = registry.entries.remove(handle) {
                registry.used -= entry.bytes;
                true
            } else {
                false
            }
        })
    }
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(js_name = simulation_snapshot)]
pub fn simulation_snapshot_json(
    handle: &str,
    completed: u32,
    fraction: f64,
) -> Result<String, wasm_bindgen::JsError> {
    replay_registry::query(handle, |archive| {
        archive.snapshot(u64::from(completed), fraction)
    })
    .map_err(|error| wasm_bindgen::JsError::new(&error))
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(js_name = simulation_snapshot_time)]
pub fn simulation_snapshot_time_json(
    handle: &str,
    seconds: f64,
) -> Result<String, wasm_bindgen::JsError> {
    replay_registry::query(handle, |archive| archive.snapshot_time(seconds))
        .map_err(|error| wasm_bindgen::JsError::new(&error))
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(js_name = simulation_timeline)]
pub fn simulation_timeline_json(
    handle: &str,
    start: u32,
    limit: u32,
) -> Result<String, wasm_bindgen::JsError> {
    replay_registry::query(handle, |archive| {
        archive.timeline(u64::from(start), limit as usize)
    })
    .map_err(|error| wasm_bindgen::JsError::new(&error))
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(js_name = simulation_probe)]
pub fn simulation_probe_json(
    handle: &str,
    completed: u32,
    fraction: f64,
    motion: &str,
) -> Result<String, wasm_bindgen::JsError> {
    let motion = serde_json::from_str(motion).map_err(|error| {
        wasm_bindgen::JsError::new(&format!("simulation probe motion JSON: {error}"))
    })?;
    replay_registry::query(handle, |archive| {
        archive.probe_motion(u64::from(completed), fraction, &motion)
    })
    .map_err(|error| wasm_bindgen::JsError::new(&error))
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(js_name = simulation_release)]
pub fn simulation_release_json(handle: &str) -> bool {
    replay_registry::release(handle)
}
