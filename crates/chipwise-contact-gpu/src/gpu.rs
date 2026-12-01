use std::{
    fmt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

use chipwise_contact::{CandidateCull, RadialMatch, RadialPacket, SimdCull};
use wgpu::{BufferUsages, Limits};

use crate::encode::{self, Record};

const WORKGROUP_SIZE: u32 = 64;
const SLOT_COUNT: usize = 3;
const NONCE_BYTES: u64 = size_of::<u32>() as u64;
const READBACK_TIMEOUT: Duration = Duration::from_secs(5);
const SHADER: &str = include_str!("radial.wgsl");

/// An error while opening the device or preparing the compute pipeline.
#[derive(Debug)]
pub enum InitError {
    /// No usable Metal or Vulkan adapter was found.
    NoAdapter(String),
    /// The adapter could not open a compute device.
    RequestDevice(String),
    /// Pipeline or device setup failed.
    Setup(String),
}

impl fmt::Display for InitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAdapter(message) => write!(f, "no Metal or Vulkan adapter: {message}"),
            Self::RequestDevice(message) => write!(f, "cannot open GPU device: {message}"),
            Self::Setup(message) => write!(f, "cannot prepare GPU culler: {message}"),
        }
    }
}

impl std::error::Error for InitError {}

/// Packet counters and accumulated host timings, including fallback calls.
#[derive(Clone, Debug)]
pub struct CullStats {
    /// Well-formed packets offered to this culler.
    pub packets: u64,
    /// Offered packets with no pairs. These need no dispatch or fallback.
    pub empty_packets: u64,
    /// Histogram of offered pairs: bin i covers [2^i, 2^(i+1)).
    pub pair_histogram: [u64; 64],
    /// Largest number of pairs in an offered packet.
    pub max_pairs: usize,
    /// Total number of pairs offered.
    pub pairs: u64,
    /// Matches returned, before any locator recheck.
    pub matches: u64,
    /// Packets successfully completed on the GPU.
    pub gpu_packets: u64,
    /// Packets sent to SIMD.
    pub fallbacks: u64,
    /// Fallbacks below the requested minimum work.
    pub below_threshold: u64,
    /// Fallbacks while all GPU submission slots were occupied.
    pub busy: u64,
    /// Fallbacks due to device or adapter unavailability.
    pub unavailable: u64,
    /// Fallbacks due to packet size, buffer limits or host preparation failure.
    pub limits: u64,
    /// Fallbacks due to submission, mapping or invalid readback.
    pub readback_errors: u64,
    /// Fallbacks due to a submission or mapping timeout.
    pub timeouts: u64,
    /// Host time preparing inputs, acquiring buffers and staging uploads.
    pub upload: Duration,
    /// Host time encoding and submitting commands.
    pub dispatch: Duration,
    /// Host time waiting for execution and mapping, plus bitmap decoding.
    pub readback: Duration,
    /// Host time spent in SIMD fallback.
    pub simd: Duration,
}

impl Default for CullStats {
    fn default() -> Self {
        Self {
            pair_histogram: [0; 64],
            packets: 0,
            empty_packets: 0,
            max_pairs: 0,
            pairs: 0,
            matches: 0,
            gpu_packets: 0,
            fallbacks: 0,
            below_threshold: 0,
            busy: 0,
            unavailable: 0,
            limits: 0,
            readback_errors: 0,
            timeouts: 0,
            upload: Duration::ZERO,
            dispatch: Duration::ZERO,
            readback: Duration::ZERO,
            simd: Duration::ZERO,
        }
    }
}

/// Opt-in radial candidate culler using wgpu compute.
///
/// Plan bytes at this extension point depend on three invariants. Every pair
/// kept by the original f64 test survives the GPU filter. Pairs are emitted
/// in ascending (query, candidate) order. The caller's `GridBounds::filter`
/// then recomputes the original f64 distances and rejects extra pairs before
/// the exact solver runs. The GPU's mask never supplies a witness or
/// distance. This also preserves tie-breaking and signed-zero result bits.
///
/// Host encoding encloses centers and bounds in f32 intervals around a
/// common packet origin and expands squared reach for arithmetic rounding.
/// Out-of-domain rows are encoded as unconditional keeps. The error bound
/// for the WGSL arithmetic is documented alongside the predicate.
pub struct GpuCull {
    min_pairs: usize,
    gpu: Option<Device>,
    stats: Mutex<CullStats>,
}

impl GpuCull {
    /// Open a headless compute device. Smaller packets always use SIMD.
    pub fn try_new(min_pairs: usize) -> Result<Self, InitError> {
        Device::new().map(|gpu| Self::new(min_pairs, Some(gpu)))
    }

    /// Open a compute device, or use SIMD for every packet if setup fails.
    pub fn try_new_or_simd(min_pairs: usize) -> Self {
        Self::new(min_pairs, Device::new().ok())
    }

    fn new(min_pairs: usize, gpu: Option<Device>) -> Self {
        Self {
            min_pairs,
            gpu,
            stats: Mutex::default(),
        }
    }

    /// Name and backend of the selected adapter, if device setup succeeded.
    pub fn adapter_info(&self) -> Option<&wgpu::AdapterInfo> {
        self.gpu.as_ref().map(|gpu| &gpu.info)
    }

    /// Return accumulated instrumentation. Concurrent packets appear when finished.
    pub fn stats(&self) -> CullStats {
        self.stats
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fallback {
    BelowThreshold,
    Busy,
    Unavailable,
    Limits,
    Readback,
    Timeout,
}

#[derive(Default)]
struct Times {
    upload: Duration,
    dispatch: Duration,
    readback: Duration,
}

impl CandidateCull for GpuCull {
    fn radial_candidates(&self, packet: RadialPacket<'_>, matches: &mut Vec<RadialMatch>) {
        let candidates = packet.reach_squared.len();
        let pairs = packet.centers.len().saturating_mul(candidates);
        if packet
            .min
            .iter()
            .chain(&packet.max)
            .any(|axis| axis.len() != candidates)
        {
            // Mismatched columns violate RadialPacket's contract.
            matches.clear();
            return;
        }
        if pairs == 0 {
            matches.clear();
            let mut stats = self.stats.lock().unwrap_or_else(|err| err.into_inner());
            stats.packets += 1;
            stats.empty_packets += 1;
            return;
        }

        let mut times = Times::default();
        let result = match &self.gpu {
            None => Err(Fallback::Unavailable),
            Some(_) if pairs < self.min_pairs => Err(Fallback::BelowThreshold),
            Some(gpu) => gpu.cull(&packet, pairs, matches, &mut times),
        };
        let mut simd = Duration::ZERO;
        if result.is_err() {
            let start = Instant::now();
            SimdCull.radial_candidates(packet, matches);
            simd = start.elapsed();
        }

        let mut stats = self.stats.lock().unwrap_or_else(|err| err.into_inner());
        stats.packets += 1;
        stats.pair_histogram[pairs.ilog2() as usize] += 1;
        stats.max_pairs = stats.max_pairs.max(pairs);
        stats.pairs = stats.pairs.saturating_add(pairs as u64);
        stats.matches = stats.matches.saturating_add(matches.len() as u64);
        stats.upload += times.upload;
        stats.dispatch += times.dispatch;
        stats.readback += times.readback;
        stats.simd += simd;
        if let Err(reason) = result {
            stats.fallbacks += 1;
            match reason {
                Fallback::BelowThreshold => stats.below_threshold += 1,
                Fallback::Busy => stats.busy += 1,
                Fallback::Unavailable => stats.unavailable += 1,
                Fallback::Limits => stats.limits += 1,
                Fallback::Readback => stats.readback_errors += 1,
                Fallback::Timeout => stats.timeouts += 1,
            }
        } else {
            stats.gpu_packets += 1;
        }
    }
}

struct Device {
    info: wgpu::AdapterInfo,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    limits: Limits,
    unavailable: Arc<AtomicBool>,
    next_nonce: AtomicU32,
    slots: [Mutex<Slot>; SLOT_COUNT],
}

impl Device {
    fn new() -> Result<Self, InitError> {
        let backends = wgpu::Instance::enabled_backend_features()
            & (wgpu::Backends::METAL | wgpu::Backends::VULKAN);
        if backends.is_empty() {
            return Err(InitError::NoAdapter("no backend for this target".into()));
        }
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .map_err(|error| InitError::NoAdapter(error.to_string()))?;
        let required_limits = Limits::default();
        if !required_limits.check_limits(&adapter.limits())
            || !adapter
                .get_downlevel_capabilities()
                .flags
                .contains(wgpu::DownlevelFlags::COMPUTE_SHADERS)
        {
            return Err(InitError::RequestDevice(
                "adapter lacks the required compute limits or support".into(),
            ));
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("contact cull"),
            required_limits,
            ..Default::default()
        }))
        .map_err(|error| InitError::RequestDevice(error.to_string()))?;

        let unavailable = Arc::new(AtomicBool::new(false));
        let failed = Arc::clone(&unavailable);
        device.on_uncaptured_error(Arc::new(move |_error| {
            failed.store(true, Ordering::Release);
        }));
        let lost = Arc::clone(&unavailable);
        device.set_device_lost_callback(move |_, _| lost.store(true, Ordering::Release));

        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("radial cull shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("radial cull pipeline"),
            layout: None,
            module: &shader,
            entry_point: Some("cull"),
            compilation_options: Default::default(),
            cache: None,
        });
        let layout = pipeline.get_bind_group_layout(0);
        if let Some(error) = pollster::block_on(scope.pop()) {
            return Err(InitError::Setup(error.to_string()));
        }
        if unavailable.load(Ordering::Acquire) {
            return Err(InitError::Setup(
                "device error during pipeline creation".into(),
            ));
        }

        Ok(Self {
            info: adapter.get_info(),
            limits: device.limits(),
            device,
            queue,
            pipeline,
            layout,
            unavailable,
            next_nonce: AtomicU32::new(1),
            slots: std::array::from_fn(|_| Mutex::default()),
        })
    }

    fn check_available(&self) -> Result<(), Fallback> {
        if self.unavailable.load(Ordering::Acquire) {
            Err(Fallback::Unavailable)
        } else {
            Ok(())
        }
    }

    fn cull(
        &self,
        packet: &RadialPacket<'_>,
        pairs: usize,
        matches: &mut Vec<RadialMatch>,
        times: &mut Times,
    ) -> Result<(), Fallback> {
        self.check_available()?;
        let mut shape = PacketShape::new(packet, pairs, &self.limits).ok_or(Fallback::Limits)?;
        let mut slot = self
            .slots
            .iter()
            .find_map(|slot| slot.try_lock().ok())
            .ok_or(Fallback::Busy)?;
        // Zero marks a cleared trailer. A nonce is never reused on this device.
        shape.params[3] = self
            .next_nonce
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |nonce| {
                nonce.checked_add(1)
            })
            .map_err(|_| Fallback::Limits)?;
        let result = slot.cull(self, packet, shape, matches, times);
        if result.is_err() {
            // A readback failure can leave an outstanding callback or mapping.
            // Let wgpu retire those buffers and rebuild the slot on reuse.
            slot.buffers = None;
        }
        result
    }
}

#[derive(Clone, Copy)]
struct PacketShape {
    params: [u32; 4],
    dispatch: [u32; 2],
    bytes: [u64; 3],
    buffer_limit: u64,
}

impl PacketShape {
    fn new(packet: &RadialPacket<'_>, pairs: usize, limits: &Limits) -> Option<Self> {
        let pairs = u32::try_from(pairs).ok()?;
        let candidates = u32::try_from(packet.reach_squared.len()).ok()?;
        let centers = u32::try_from(packet.centers.len()).ok()?;
        if pairs == 0 {
            return None;
        }
        let groups = pairs.div_ceil(WORKGROUP_SIZE);
        let max_groups = limits.max_compute_workgroups_per_dimension;
        let x = groups.min(max_groups);
        let y = groups.checked_div(x)? + u32::from(!groups.is_multiple_of(x));
        if y > max_groups {
            return None;
        }
        let stride = size_of::<Record>() as u64;
        let bytes = [
            u64::from(centers) * stride,
            u64::from(candidates) * stride,
            u64::from(groups) * 8 + NONCE_BYTES,
        ];
        let buffer_limit = limits
            .max_buffer_size
            .min(limits.max_storage_buffer_binding_size);
        if bytes.iter().any(|&size| size > buffer_limit) {
            return None;
        }
        Some(Self {
            params: [pairs, candidates, groups, 0],
            dispatch: [x, y],
            bytes,
            buffer_limit,
        })
    }
}

#[derive(Default)]
struct Slot {
    centers: Vec<Record>,
    candidates: Vec<Record>,
    buffers: Option<Buffers>,
}

impl Slot {
    fn cull(
        &mut self,
        gpu: &Device,
        packet: &RadialPacket<'_>,
        shape: PacketShape,
        matches: &mut Vec<RadialMatch>,
        times: &mut Times,
    ) -> Result<(), Fallback> {
        let start = Instant::now();
        let buffers = self.stage(gpu, packet, shape);
        times.upload = start.elapsed();
        let buffers = buffers?;
        let mask_bytes = shape.bytes[2] - NONCE_BYTES;
        let nonce_offset = buffers.sizes[2] - NONCE_BYTES;
        let start = Instant::now();
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.clear_buffer(&buffers.mask, 0, None);
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&gpu.pipeline);
            pass.set_bind_group(0, &buffers.bind_group, &[]);
            pass.dispatch_workgroups(shape.dispatch[0], shape.dispatch[1], 1);
        }
        encoder.copy_buffer_to_buffer(&buffers.mask, 0, &buffers.readback, 0, mask_bytes);
        // Keep the nonce at the same offset when reusing buffers for smaller
        // packets, so stale mask bits cannot be mistaken for the nonce.
        encoder.copy_buffer_to_buffer(
            &buffers.mask,
            nonce_offset,
            &buffers.readback,
            nonce_offset,
            NONCE_BYTES,
        );
        let submission = gpu.queue.submit([encoder.finish()]);
        times.dispatch = start.elapsed();

        let start = Instant::now();
        let result = buffers.read(gpu, shape, submission, matches);
        times.readback = start.elapsed();
        result
    }

    fn stage(
        &mut self,
        gpu: &Device,
        packet: &RadialPacket<'_>,
        shape: PacketShape,
    ) -> Result<&Buffers, Fallback> {
        self.centers.clear();
        self.candidates.clear();
        self.centers
            .try_reserve_exact(packet.centers.len())
            .map_err(|_| Fallback::Limits)?;
        self.candidates
            .try_reserve_exact(packet.reach_squared.len())
            .map_err(|_| Fallback::Limits)?;
        let origin = encode::origin(packet);
        self.centers
            .extend(packet.centers.iter().map(|&xy| encode::center(xy, origin)));
        self.candidates
            .extend((0..packet.reach_squared.len()).map(|i| encode::candidate(packet, i, origin)));

        if !self.buffers.as_ref().is_some_and(|buffers| {
            buffers
                .sizes
                .into_iter()
                .zip(shape.bytes)
                .all(|(cap, len)| cap >= len)
        }) {
            let previous_sizes = self
                .buffers
                .as_ref()
                .map_or([0; 3], |buffers| buffers.sizes);
            self.buffers = Some(Buffers::new(gpu, shape, previous_sizes));
        }
        gpu.check_available()?;
        let buffers = self.buffers.as_ref().ok_or(Fallback::Limits)?;
        gpu.queue
            .write_buffer(&buffers.centers, 0, bytemuck::cast_slice(&self.centers));
        gpu.queue.write_buffer(
            &buffers.candidates,
            0,
            bytemuck::cast_slice(&self.candidates),
        );
        gpu.queue
            .write_buffer(&buffers.params, 0, bytemuck::bytes_of(&shape.params));
        gpu.check_available()?;
        Ok(buffers)
    }
}

struct Buffers {
    sizes: [u64; 3],
    centers: wgpu::Buffer,
    candidates: wgpu::Buffer,
    params: wgpu::Buffer,
    mask: wgpu::Buffer,
    readback: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl Buffers {
    fn new(gpu: &Device, shape: PacketShape, previous_sizes: [u64; 3]) -> Self {
        let sizes = std::array::from_fn(|i| {
            shape.bytes[i]
                .next_power_of_two()
                .min(shape.buffer_limit)
                .max(previous_sizes[i])
        });
        let make = |label, size, usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let inputs = BufferUsages::STORAGE | BufferUsages::COPY_DST;
        let centers = make("contact centers", sizes[0], inputs);
        let candidates = make("contact bounds", sizes[1], inputs);
        let params = make(
            "contact packet",
            16,
            BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        );
        let mask = make(
            "contact mask",
            sizes[2],
            BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
        );
        let readback = make(
            "contact readback",
            sizes[2],
            BufferUsages::MAP_READ | BufferUsages::COPY_DST,
        );
        let entries = [&centers, &candidates, &params, &mask].map(wgpu::Buffer::as_entire_binding);
        let entries = std::array::from_fn::<_, 4, _>(|i| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: entries[i].clone(),
        });
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("contact buffers"),
            layout: &gpu.layout,
            entries: &entries,
        });
        Self {
            sizes,
            centers,
            candidates,
            params,
            mask,
            readback,
            bind_group,
        }
    }

    fn read(
        &self,
        gpu: &Device,
        shape: PacketShape,
        submission: wgpu::SubmissionIndex,
        matches: &mut Vec<RadialMatch>,
    ) -> Result<(), Fallback> {
        gpu.check_available()?;
        let slice = self.readback.slice(..);
        let (tx, rx) = mpsc::channel();
        let start = Instant::now();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        let polled = gpu.device.poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(READBACK_TIMEOUT),
        });
        await_mapping(
            polled,
            &rx,
            READBACK_TIMEOUT.saturating_sub(start.elapsed()),
        )?;
        gpu.check_available()?;
        let view = slice.get_mapped_range().map_err(|_| Fallback::Readback)?;
        let result = bytemuck::try_cast_slice(&view)
            .map_err(|_| Fallback::Readback)
            .and_then(|words| decode_mask(words, shape.params, matches));
        drop(view);
        self.readback.unmap();
        result?;
        gpu.check_available()
    }
}

fn await_mapping(
    polled: Result<wgpu::PollStatus, wgpu::PollError>,
    rx: &Receiver<Result<(), wgpu::BufferAsyncError>>,
    timeout: Duration,
) -> Result<(), Fallback> {
    match polled {
        Err(wgpu::PollError::Timeout) => return Err(Fallback::Timeout),
        Err(_) => return Err(Fallback::Readback),
        Ok(_) => {}
    }
    match rx.recv_timeout(timeout) {
        Ok(Ok(())) => Ok(()),
        Err(RecvTimeoutError::Timeout) => Err(Fallback::Timeout),
        _ => Err(Fallback::Readback),
    }
}

fn decode_mask(
    words: &[u32],
    [pairs, candidates, groups, nonce]: [u32; 4],
    matches: &mut Vec<RadialMatch>,
) -> Result<(), Fallback> {
    matches.clear();
    let (read_nonce, mask) = words.split_last().ok_or(Fallback::Readback)?;
    if *read_nonce != nonce || nonce == 0 {
        return Err(Fallback::Readback);
    }
    let mask = mask.get(..groups as usize * 2).ok_or(Fallback::Readback)?;
    for (word, &rejects) in mask.iter().enumerate() {
        let offset = word as u32 * 32;
        let valid = u32::MAX
            .checked_shr(32 - pairs.saturating_sub(offset).min(32))
            .unwrap_or(0);
        if rejects & !valid != 0 {
            return Err(Fallback::Readback);
        }
        let mut bits = !rejects & valid;
        while bits != 0 {
            let index = offset + bits.trailing_zeros();
            matches.push(RadialMatch {
                query: index / candidates,
                candidate: index % candidates,
                distance_squared: 0.0,
            });
            bits &= bits - 1;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
