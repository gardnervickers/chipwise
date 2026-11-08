//! Bounded replay of the exact stock deltas from the authoritative producer.
//!
//! This is a nominal planned-source replay. Posted blocks are independently
//! checked within post tolerance, but their rounded curves are not swept again
//! here. A height interval field cannot resolve arbitrary cavities/overhangs.
use camlib::{
    motion::Motion,
    stock::Stock,
    stream::{DEFAULT_FRAME_LIMIT, StreamManifest, StreamReceiver},
    stream_verification::Check,
    verification::Status,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::atomic::AtomicBool;

pub const MAX_ARCHIVE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_STOCK_CELLS: usize = 1_048_576;
pub const MAX_DISPLAY_SIDE: usize = 64;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplayOptions {
    pub max_bytes: usize,
    pub max_cells: usize,
    pub max_frames: usize,
    pub checkpoint_every: u64,
    pub max_checkpoints: usize,
    pub max_events: usize,
}
impl Default for ReplayOptions {
    fn default() -> Self {
        Self {
            max_bytes: MAX_ARCHIVE_BYTES,
            max_cells: MAX_STOCK_CELLS,
            max_frames: 100_000,
            checkpoint_every: 1024,
            max_checkpoints: 8,
            max_events: 128,
        }
    }
}
impl ReplayOptions {
    fn validate(&self) -> Result<(), String> {
        if !(1024..=MAX_ARCHIVE_BYTES).contains(&self.max_bytes)
            || !(1..=MAX_STOCK_CELLS).contains(&self.max_cells)
            || !(1..=100_000).contains(&self.max_frames)
            || !(1..=100_000).contains(&self.checkpoint_every)
            || !(1..=16).contains(&self.max_checkpoints)
            || self.max_events > 128
        {
            return Err("simulation options exceed bounded archive limits".into());
        }
        Ok(())
    }
}

struct Frame {
    raw: Vec<u8>,
    motion: Motion,
    status: Option<Status>,
    start_seconds: Option<f64>,
    duration_seconds: Option<f64>,
    end_seconds: Option<f64>,
}
struct Checkpoint {
    completed: u64,
    raw: Vec<u8>,
}

pub struct ReplayArchive {
    binding: Value,
    receiver: StreamReceiver,
    frames: Vec<Frame>,
    checkpoints: Vec<Checkpoint>,
    events: Vec<Value>,
    options: ReplayOptions,
    payload_bytes: usize,
    seen_motions: u64,
    truncated: bool,
    events_truncated: bool,
    reason: Option<String>,
    rapid_mm_min: Option<f64>,
    final_result_fingerprint: Option<String>,
    posted_nc_sha256: Option<String>,
    final_status: Option<String>,
    authoritative_completed: u64,
}

impl ReplayArchive {
    pub fn new(task: &Value, options: ReplayOptions) -> Result<Self, String> {
        options.validate()?;
        crate::runtime::validate_task(task)?;
        let manifest: StreamManifest = serde_json::from_value(task["manifest"].clone())
            .map_err(|error| format!("simulation manifest: {error}"))?;
        manifest.validate()?;
        // Validate above, then bound the documented height-grid dimensions
        // before allocating a Stock. The authoritative dimensions are checked
        // again after construction; no coarser simulation grid is substituted.
        let spec = manifest.stock.height()?;
        let dims: [f64; 2] = std::array::from_fn(|axis| {
            ((spec.max_mm[axis] - spec.min_mm[axis]) / spec.cell_size_mm)
                .ceil()
                .max(1.)
        });
        if dims[0] * dims[1] > options.max_cells as f64 {
            return Err(
                "simulation unavailable: unchanged engine stock grid exceeds replay cell budget"
                    .into(),
            );
        }
        let [nx, ny] = dims.map(|dimension| dimension as usize);
        let cells = nx.checked_mul(ny).ok_or("simulation grid size overflow")?;
        if cells > options.max_cells {
            return Err(
                "simulation unavailable: unchanged engine stock grid exceeds replay cell budget"
                    .into(),
            );
        }
        let binding = json!({"stamp":task["stamp"],"taskFingerprint":task["taskFingerprint"],"setup":task["setup"],"sourceBinding":task["sourceBinding"],"stockId":task["stockId"]});
        let initial_payload = task["manifest"]
            .to_string()
            .len()
            .checked_add(binding.to_string().len())
            .and_then(|n| n.checked_add(cells.checked_mul(32)?))
            .ok_or("simulation initial payload size overflow")?;
        if initial_payload > options.max_bytes {
            return Err(
                "simulation unavailable: initial stock and checkpoint exceed replay byte budget"
                    .into(),
            );
        }
        let receiver = StreamReceiver::new(manifest)?;
        if receiver.stock()?.dimensions() != [nx, ny] {
            return Err("simulation grid dimension premise differs from the engine".into());
        }
        let initial = receiver.checkpoint(DEFAULT_FRAME_LIMIT)?;
        let payload_bytes = task["manifest"].to_string().len()
            + binding.to_string().len()
            + cells * 16
            + initial.len();
        if payload_bytes > options.max_bytes {
            return Err(
                "simulation unavailable: initial stock and checkpoint exceed replay byte budget"
                    .into(),
            );
        }
        Ok(Self {
            binding,
            receiver,
            frames: vec![],
            checkpoints: vec![Checkpoint {
                completed: 0,
                raw: initial,
            }],
            events: vec![],
            options,
            payload_bytes,
            seen_motions: 0,
            truncated: false,
            events_truncated: false,
            reason: None,
            rapid_mm_min: task["machine"]["rapid_mm_min"]
                .as_f64()
                .filter(|v| v.is_finite() && *v > 0.),
            final_result_fingerprint: None,
            posted_nc_sha256: None,
            final_status: None,
            authoritative_completed: 0,
        })
    }

    pub fn retained_bytes(&self) -> usize {
        self.payload_bytes
    }

    /// Retain only frames the same producer already committed and checked. The
    /// receiver verifies immutable manifest binding, checksums, order, old cell
    /// values and monotone height deltas; this never plans a replacement path.
    pub fn push(
        &mut self,
        raw: &[u8],
        motion: &Motion,
        status: Option<Status>,
    ) -> Result<(), String> {
        if self.final_result_fingerprint.is_some() {
            return Err("simulation archive is already bound to a final result".into());
        }
        self.seen_motions = self
            .seen_motions
            .checked_add(1)
            .ok_or("simulation motion count overflow")?;
        if self.truncated {
            return Ok(());
        }
        if status == Some(Status::Violation) {
            return Err("a refused motion cannot enter accepted stock replay".into());
        }
        let payload = raw
            .len()
            .checked_add(serde_json::to_vec(motion).map_err(|e| e.to_string())?.len())
            .and_then(|n| n.checked_add(64))
            .ok_or("simulation frame size overflow")?;
        if self.frames.len() >= self.options.max_frames
            || payload > self.options.max_bytes.saturating_sub(self.payload_bytes)
        {
            self.truncated = true;
            self.reason = Some(
                "simulation archive budget exhausted; later stock states are unavailable".into(),
            );
            return Ok(());
        }
        let decoded = self.receiver.accept(raw, DEFAULT_FRAME_LIMIT)?;
        if &decoded != motion {
            return Err("simulation frame does not match its observed source motion".into());
        }
        let feed = motion.feed_mm_min.or(self.rapid_mm_min);
        let duration = feed
            .map(|feed| {
                motion
                    .curve
                    .prepare(self.receiver.manifest().sweep.tolerance_mm)
                    .map(|curve| curve.length_mm() / feed * 60.)
            })
            .transpose()?;
        let start = self
            .frames
            .last()
            .map_or(Some(0.), |frame| frame.end_seconds);
        let end = start
            .zip(duration)
            .map(|(start, duration)| start + duration);
        if end.is_some_and(|end| !end.is_finite()) {
            return Err("simulation nominal timeline exceeds finite range".into());
        }
        self.frames.push(Frame {
            raw: raw.to_vec(),
            motion: motion.clone(),
            status,
            start_seconds: start,
            duration_seconds: duration,
            end_seconds: end,
        });
        self.payload_bytes += payload;
        let completed = self.frames.len() as u64;
        if completed % self.options.checkpoint_every == 0
            && self.checkpoints.len() < self.options.max_checkpoints
        {
            let bytes = self.receiver.checkpoint(DEFAULT_FRAME_LIMIT)?;
            if bytes.len() <= self.options.max_bytes.saturating_sub(self.payload_bytes) {
                self.payload_bytes += bytes.len();
                self.checkpoints.push(Checkpoint {
                    completed,
                    raw: bytes,
                });
            }
        }
        Ok(())
    }

    pub fn record_diagnostic(
        &mut self,
        motion: Option<&Motion>,
        check: &Check,
    ) -> Result<(), String> {
        let encoded = serde_json::to_value(check).map_err(|error| error.to_string())?;
        let before = motion.map_or(self.seen_motions, |motion| motion.id.saturating_sub(1));
        let event = json!({"id":format!("event-{}",self.events.len()+1),"beforeCompleted":before,"motionId":motion.map(|m|m.id.to_string()),"operationId":motion.map(|m|m.operation.as_str()),"toolId":motion.map(|m|m.tool.as_str()),
            "motion":motion,"check":encoded,"reconstructible":before<=self.frames.len() as u64,"provisional":true,"exportAuthority":false});
        let bytes = event.to_string().len();
        if self.events.len() >= self.options.max_events
            || bytes > self.options.max_bytes.saturating_sub(self.payload_bytes)
        {
            self.events_truncated = true;
            return Ok(());
        }
        self.payload_bytes += bytes;
        self.events.push(event);
        Ok(())
    }

    pub fn bind_final(&mut self, result: &Value) -> Result<(), String> {
        let mut unsigned = result.clone();
        unsigned
            .as_object_mut()
            .ok_or("simulation result must be an object")?
            .remove("resultFingerprint");
        if result["resultFingerprint"].as_str() != Some(&crate::runtime::fingerprint(&unsigned))
            || result["taskFingerprint"] != self.binding["taskFingerprint"]
            || result["stamp"] != self.binding["stamp"]
            || result["setup"] != self.binding["setup"]
        {
            return Err("simulation final result is stale or changed".into());
        }
        if self.final_result_fingerprint.is_some() {
            return Err("simulation final result is already bound".into());
        }
        if let Some(program) = result.get("program").filter(|program| !program.is_null()) {
            if program["stamp"] != self.binding["stamp"]
                || program["taskFingerprint"] != self.binding["taskFingerprint"]
                || program["setup"] != self.binding["setup"]
            {
                return Err("simulation program is not bound to this task".into());
            }
            let nc = program["nc"]
                .as_str()
                .ok_or("simulation final program has no NC")?;
            self.posted_nc_sha256 = Some(format!("{:x}", Sha256::digest(nc.as_bytes())));
            self.authoritative_completed = program["motions"]
                .as_u64()
                .ok_or("simulation final program has no source motion count")?;
            if self.authoritative_completed > self.seen_motions {
                return Err("simulation final program exceeds its observed source history".into());
            }
        }
        self.final_result_fingerprint = result["resultFingerprint"].as_str().map(String::from);
        self.final_status = result["status"].as_str().map(String::from);
        Ok(())
    }

    fn final_binding(&self) -> Value {
        let mut binding = self.binding.clone();
        binding["resultFingerprint"] = json!(self.final_result_fingerprint);
        binding["postedNcSha256"] = json!(self.posted_nc_sha256);
        binding["basis"] = json!("planned_source_motion");
        binding["postedRoundedReplay"] = json!(false);
        binding
    }

    pub fn metadata(&self) -> Value {
        let [nx, ny] = self
            .receiver
            .stock()
            .map(|stock| stock.dimensions())
            .unwrap_or([0, 0]);
        json!({"version":1,"binding":self.final_binding(),"availableInterval":{"firstCompleted":0,"lastCompleted":self.frames.len()},"availableCompleted":self.frames.len(),"observedMotions":self.seen_motions,"authoritativeCompleted":self.authoritative_completed,
            "finalStatus":self.final_status,"provisional":self.final_result_fingerprint.is_none() || self.final_status.as_deref()!=Some("complete"),"trialHistory":self.final_status.as_deref().is_some_and(|status|status!="complete"),"truncated":self.truncated,"reason":self.reason,"payloadBytes":self.payload_bytes,"maxPayloadBytes":self.options.max_bytes,"checkpoints":self.checkpoints.len(),
            "nativeGrid":[nx,ny],"events":self.events,"eventsTruncated":self.events_truncated,"nominalDurationSeconds":self.frames.last().and_then(|frame|frame.end_seconds),"timeBasis":"declared_feed_and_rapid_speed_without_acceleration_toolchange_dwell_or_control_time",
            "model":"camlib_height_interval_field","overhangsAndCavities":"not_resolved_by_height_field","exportAuthority":false,
            "limitations":["Stock is replayed from checked planned-source deltas, not swept from rounded posted NC.","Display aggregates conservative lower/upper height intervals; it is not exact B-rep residual geometry.","Replay checkpoints preserve height bounds but not native sweep receipts; diagnostic queries may retain additional uncertainty.","Payload budget includes retained serialized frames, checkpoints, manifest, height cells and events; allocator overhead and active query working memory are separate."]})
    }

    fn reconstruct(&self, completed: u64) -> Result<StreamReceiver, String> {
        if completed > self.frames.len() as u64 {
            return Err(format!(
                "simulation cursor unavailable: reconstructible completed interval is 0..{}",
                self.frames.len()
            ));
        }
        let checkpoint = self
            .checkpoints
            .iter()
            .rev()
            .find(|checkpoint| checkpoint.completed <= completed)
            .ok_or("simulation has no initial checkpoint")?;
        let mut receiver = StreamReceiver::from_checkpoint(
            self.receiver.manifest().clone(),
            &checkpoint.raw,
            DEFAULT_FRAME_LIMIT,
        )?;
        for frame in &self.frames[checkpoint.completed as usize..completed as usize] {
            receiver.accept(&frame.raw, DEFAULT_FRAME_LIMIT)?;
        }
        Ok(receiver)
    }

    fn stock_at(
        &self,
        completed: u64,
        fraction: f64,
    ) -> Result<(Stock, Option<&Frame>, [f64; 3], Option<f64>), String> {
        if !fraction.is_finite() || !(0. ..=1.).contains(&fraction) {
            return Err("simulation fraction must be finite and in [0,1]".into());
        }
        let mut receiver = self.reconstruct(completed)?;
        let next = self.frames.get(completed as usize);
        if fraction > 0. && next.is_none() {
            return Err("simulation next partial motion is unavailable".into());
        }
        let mut stock = receiver.stock()?.clone();
        let mut tip = receiver.position();
        let mut time = if completed == 0 {
            Some(0.)
        } else {
            self.frames[completed as usize - 1].end_seconds
        };
        if fraction == 1. {
            let next = next.ok_or("simulation next motion missing")?;
            // At a complete-motion boundary the retained producer delta is
            // authoritative. Do not replace it with a freshly swept enclosure.
            receiver.accept(&next.raw, DEFAULT_FRAME_LIMIT)?;
            stock = receiver.stock()?.clone();
            tip = receiver.position();
            time = next.end_seconds;
        } else if fraction > 0. {
            let next = next.ok_or("simulation partial motion missing")?;
            let delta =
                receiver.preview_partial(&next.motion, fraction, &AtomicBool::new(false))?;
            stock.apply_delta(&delta)?;
            tip = next
                .motion
                .curve
                .prepare(self.receiver.manifest().sweep.tolerance_mm)?
                .position(fraction)?;
            time = next
                .start_seconds
                .zip(next.duration_seconds)
                .map(|(start, duration)| start + fraction * duration);
        }
        let active = if fraction > 0. {
            next
        } else if completed > 0 {
            self.frames.get(completed as usize - 1)
        } else {
            next
        };
        Ok((stock, active, tip, time))
    }

    pub fn snapshot(&self, completed: u64, fraction: f64) -> Result<Value, String> {
        let (stock, active, tip, time) = self.stock_at(completed, fraction)?;
        let [nx, ny] = stock.dimensions();
        let dx = nx.min(MAX_DISPLAY_SIDE);
        let dy = ny.min(MAX_DISPLAY_SIDE);
        let mut lower = Vec::with_capacity(dx * dy);
        let mut upper = Vec::with_capacity(dx * dy);
        for y in 0..dy {
            for x in 0..dx {
                let mut lo = f64::INFINITY;
                let mut hi = f64::NEG_INFINITY;
                for sy in y * ny / dy..(y + 1) * ny / dy {
                    for sx in x * nx / dx..(x + 1) * nx / dx {
                        let height = stock.cells()[sy * nx + sx];
                        lo = lo.min(height.lower_mm);
                        hi = hi.max(height.upper_mm);
                    }
                }
                lower.push(lo);
                upper.push(hi);
            }
        }
        let tool_id = active.map(|frame| frame.motion.tool.as_str()).or_else(|| {
            self.receiver
                .manifest()
                .operations
                .first()
                .map(|operation| operation.tool())
        });
        let tool = tool_id.and_then(|id| {
            self.receiver
                .manifest()
                .tools
                .iter()
                .find(|tool| tool.id == id)
        });
        let prefix = self.final_result_fingerprint.is_some()
            && completed as f64 + fraction <= self.authoritative_completed as f64;
        let source_motion = active.map(|frame| {
            let mut value = serde_json::to_value(&frame.motion).unwrap_or(Value::Null);
            value["id"] = json!(frame.motion.id.to_string());
            value
        });
        Ok(
            json!({"version":1,"binding":self.final_binding(),"cursor":{"completed":completed,"fraction":fraction},"availableInterval":{"firstCompleted":0,"lastCompleted":self.frames.len()},"truncated":self.truncated,
            "provisional":self.final_result_fingerprint.is_none() || !prefix || self.final_status.as_deref()!=Some("complete"),"trialHistory":self.final_status.as_deref().is_some_and(|status|status!="complete"),"belongsToGeneratedSourcePrefix":prefix,"authoritativeCompleted":self.authoritative_completed,"exportAuthority":false,
            "nativeGrid":[nx,ny],"displayGrid":[dx,dy],"lowerMm":lower,"upperMm":upper,"displayAggregation":"minimum_lower_and_maximum_upper_over_each_complete_source_block",
            "stock":{"min":stock.spec().min_mm,"max":stock.spec().max_mm,"cellSizeMm":stock.spec().cell_size_mm},"stockVolume":stock.volume(),"tool":{"assembly":tool,"tipMm":tip,"sourceMotion":source_motion},
            "nominalTimeSeconds":time,"timeBasis":"declared_feed_and_rapid_speed_without_acceleration_toolchange_dwell_or_control_time","model":"camlib_height_interval_field","overhangsAndCavities":"not_resolved_by_height_field"}),
        )
    }

    pub fn timeline(&self, start: u64, limit: usize) -> Result<Value, String> {
        if limit == 0 || limit > 256 || start > self.frames.len() as u64 {
            return Err(
                "simulation timeline page must fit available cursor and contain 1..256 entries"
                    .into(),
            );
        }
        let end = (start as usize + limit).min(self.frames.len());
        let frames=self.frames[start as usize..end].iter().enumerate().map(|(offset,frame)|json!({"completedBefore":start+offset as u64,"motionId":frame.motion.id.to_string(),"operationId":frame.motion.operation,"toolId":frame.motion.tool,"kind":frame.motion.kind,"curve":frame.motion.curve,"status":frame.status,"startSeconds":frame.start_seconds,"durationSeconds":frame.duration_seconds,"endSeconds":frame.end_seconds})).collect::<Vec<_>>();
        Ok(
            json!({"binding":self.final_binding(),"frames":frames,"nextCompleted":end,"availableCompleted":self.frames.len(),"truncated":self.truncated,"timeBasis":"declared_feed_and_rapid_speed_without_acceleration_toolchange_dwell_or_control_time"}),
        )
    }

    pub fn snapshot_time(&self, seconds: f64) -> Result<Value, String> {
        if !seconds.is_finite() || seconds < 0. {
            return Err("simulation time must be finite and nonnegative".into());
        }
        let total=self.frames.last().and_then(|frame|frame.end_seconds).ok_or("simulation time unavailable without declared rapid speed; use completed-motion cursor")?;
        if seconds > total {
            return Err("simulation time exceeds reconstructible history".into());
        }
        let completed = self
            .frames
            .partition_point(|frame| frame.end_seconds.is_some_and(|end| end <= seconds));
        if completed == self.frames.len() {
            return self.snapshot(completed as u64, 0.);
        }
        let frame = &self.frames[completed];
        let start = frame.start_seconds.ok_or("simulation time is unknown")?;
        let duration = frame
            .duration_seconds
            .ok_or("simulation duration is unknown")?;
        self.snapshot(
            completed as u64,
            if duration == 0. {
                0.
            } else {
                ((seconds - start) / duration).clamp(0., 1.)
            },
        )
    }

    pub fn probe_motion(
        &self,
        completed: u64,
        fraction: f64,
        motion: &Value,
    ) -> Result<Value, String> {
        let (mut stock, _, tip, _) = self.stock_at(completed, fraction)?;
        let mut proposed = motion.clone();
        if let Some(id) = proposed["id"].as_str() {
            proposed["id"] = json!(id.parse::<u64>().map_err(
                |_| "simulation motion id must be an exact nonnegative decimal integer"
            )?);
        }
        let motion: Motion = serde_json::from_value(proposed).map_err(|error| error.to_string())?;
        let manifest = self.receiver.manifest();
        let tool = manifest
            .tools
            .iter()
            .find(|tool| tool.id == motion.tool)
            .ok_or("simulation probe tool is absent from the immutable task")?
            .prepare()?;
        let config = manifest
            .verification
            .as_ref()
            .ok_or("simulation probe has no configured checks")?;
        if config.stock_contact.is_some() {
            stock.enable_contact_queries(&AtomicBool::new(false))?;
        }
        let stock_report = config
            .stock_contact
            .map(|options| {
                camlib::stock_contact::check(
                    &stock,
                    &tool,
                    &motion,
                    options,
                    &AtomicBool::new(false),
                )
            })
            .transpose()?;
        let scene_report = config
            .scene
            .as_ref()
            .map(|check| {
                check.scene.prepare(check.options)?.verify_motion(
                    &tool,
                    &motion,
                    &AtomicBool::new(false),
                )
            })
            .transpose()?;
        let mut status = Status::Clear;
        for check in stock_report
            .as_ref()
            .map(|report| report.status)
            .into_iter()
            .chain(scene_report.as_ref().map(|report| report.status))
        {
            status = combine(status, check);
        }
        if stock_report.is_none() {
            status = combine(status, Status::Uncertain);
        }
        let mut material_reports = vec![];
        let targets_truncated = config.material.len() > 4;
        if !config.material.is_empty() {
            let mut after = stock.clone();
            let delta =
                stock.preview_sweep(&tool, &motion, 1., manifest.sweep, &AtomicBool::new(false))?;
            after.apply_delta(&delta)?;
            for check in config.material.iter().take(4) {
                let mut options = check.options;
                options.max_findings = options.max_findings.min(64);
                let prepared = check.target.prepare(options)?;
                let context = camlib::material::Context {
                    stock: after.spec().clone(),
                    generation: after.generation(),
                    fraction: 1.,
                    run: None,
                };
                let report = prepared.check(
                    &HeightView(after.cells()),
                    &context,
                    &AtomicBool::new(false),
                )?;
                use camlib::material::Assessment;
                status = combine(
                    status,
                    match report.gouge.assessment {
                        Assessment::DefiniteExcess => Status::Violation,
                        Assessment::PossibleExcess | Assessment::Incomplete => Status::Uncertain,
                        Assessment::WithinTolerance => {
                            if report.complete {
                                Status::Clear
                            } else {
                                Status::Uncertain
                            }
                        }
                    },
                );
                material_reports.push(report);
            }
        }
        if targets_truncated {
            status = combine(status, Status::Uncertain);
        }
        let starts_at_cursor = motion
            .curve
            .start()
            .iter()
            .zip(tip)
            .all(|(a, b)| (*a - b).abs() <= manifest.sweep.tolerance_mm);
        let mut proposed = serde_json::to_value(&motion).map_err(|error| error.to_string())?;
        proposed["id"] = json!(motion.id.to_string());
        Ok(
            json!({"version":1,"binding":self.final_binding(),"cursor":{"completed":completed,"fraction":fraction},"status":status,"proposedMotion":proposed,"startsAtCursor":starts_at_cursor,
            "stockContact":stock_report,"scene":scene_report,"materialTargets":material_reports,"materialTargetsTruncated":targets_truncated,"scope":"read-only proposed move against replayed current-stock bounds and declared fixture/material targets",
            "partTargetCoverage":if config.material.is_empty(){"not_configured"}else{"declared_material_targets_only"},
            "overallStatusScope":"current_stock_contact_and_configured_fixture_or_material_targets_only",
            "unconfiguredChecks":if config.material.is_empty(){vec!["part_target_gouging"]}else{vec![]},
            "stockMutated":false,"exportAuthority":false,"heightReplayNativeReceipts":"not_retained; unresolved contacts remain uncertain"}),
        )
    }
}

fn combine(a: Status, b: Status) -> Status {
    match (a, b) {
        (Status::Violation, _) | (_, Status::Violation) => Status::Violation,
        (Status::Uncertain, _) | (_, Status::Uncertain) => Status::Uncertain,
        _ => Status::Clear,
    }
}
struct HeightView<'a>(&'a [camlib::stock::HeightBounds]);
impl camlib::buffers::HeightRead for HeightView<'_> {
    fn scalar_len(&self) -> usize {
        self.0.len() * 2
    }
    fn read(&self, index: usize) -> f64 {
        if index % 2 == 0 {
            self.0[index / 2].lower_mm
        } else {
            self.0[index / 2].upper_mm
        }
    }
}
