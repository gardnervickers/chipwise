//! Experimental GPU sampled-ray tri-dexel subtraction. No CPU material-removal fallback.
//! Endpoint tolerance is a tested fixture criterion, not a whole-cell/error-bound theorem.
use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use wgpu::util::DeviceExt;

pub const WGSL: &str = include_str!("dexel.wgsl");
pub fn shader_sha256() -> String {
    format!("{:x}", Sha256::digest(WGSL.as_bytes()))
}
const CAPACITY: usize = 16;
const STATE_BYTES: u64 = 16 + CAPACITY as u64 * 8;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stock {
    pub min: [f32; 3],
    pub max: [f32; 3],
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ray {
    pub axis: u32,
    pub u: f32,
    pub v: f32,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cut {
    pub start: [f32; 3],
    pub end: [f32; 3],
    pub radius: f32,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub version: u32,
    pub stock: Stock,
    pub rays: Vec<Ray>,
    pub batches: Vec<Vec<Cut>>,
    pub interval_capacity: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RayResult {
    pub axis: u32,
    pub u: f32,
    pub v: f32,
    pub intervals: Vec<[f32; 2]>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub status: String,
    pub reason: Option<String>,
    pub committed_batches: usize,
    pub failed_batch: Option<usize>,
    pub rays: Vec<RayResult>,
    pub adapter: Value,
    pub shader_sha256: String,
    pub precision: Value,
    pub execution: Value,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Config {
    min: [f32; 4],
    max: [f32; 4],
    rays: u32,
    capacity: u32,
    cuts: u32,
    pad: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuRay {
    axis: u32,
    u: f32,
    v: f32,
    pad: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuCut {
    start_radius: [f32; 4],
    end: [f32; 4],
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuState {
    count: u32,
    pad: [u32; 3],
    intervals: [[f32; 2]; CAPACITY],
}

pub fn validate(request: &Request) -> Result<(), String> {
    let bounded = |v: f32| v.is_finite() && v.abs() <= 1024.;
    if request.version != 1 || !(1..=CAPACITY as u32).contains(&request.interval_capacity) {
        return Err("version1 and intervalCapacity1..16 required".into());
    }
    if request.rays.is_empty() || request.rays.len() > 65536 || request.batches.len() > 32 {
        return Err("ray/batch resource limit exceeded".into());
    }
    if request
        .stock
        .min
        .iter()
        .chain(&request.stock.max)
        .any(|v| !bounded(*v))
        || (0..3).any(|i| request.stock.max[i] - request.stock.min[i] < 0.001)
    {
        return Err("stock requires finite bounded positive mm extents".into());
    }
    if request
        .rays
        .iter()
        .any(|r| r.axis > 2 || !bounded(r.u) || !bounded(r.v))
    {
        return Err(
            "ray requires axis0..2 and finite bounded material-frame mm coordinates".into(),
        );
    }
    for batch in &request.batches {
        if batch.len() > 64 {
            return Err("at most64capsules per batch".into());
        }
        for c in batch {
            if c.start.iter().chain(&c.end).any(|v| !bounded(*v))
                || !bounded(c.radius)
                || c.radius < 0.001
            {
                return Err("capsule requires finite bounded endpoints and radius>=0.001mm".into());
            }
            let d2 = (0..3)
                .map(|i| (c.end[i] as f64 - c.start[i] as f64).powi(2))
                .sum::<f64>();
            if d2 > 0. && d2 < 1e-8 {
                return Err("nonzero capsule axis must be at least0.0001mm".into());
            }
        }
    }
    Ok(())
}
async fn read_buffer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    source: &wgpu::Buffer,
    size: u64,
) -> Result<Vec<u8>, String> {
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("dexel-readback"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(source, 0, &staging, 0, size);
    queue.submit(Some(encoder.finish()));
    let (tx, rx) = futures_channel::oneshot::channel();
    staging
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
    #[cfg(not(target_arch = "wasm32"))]
    device
        .poll(wgpu::PollType::Wait)
        .map_err(|e| e.to_string())?;
    rx.await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let data = staging.slice(..).get_mapped_range().to_vec();
    staging.unmap();
    Ok(data)
}

/// All material interval construction and subtraction executes in the included WGSL.
/// Host code only validates inputs, submits batches, checks refusal flags and decodes readback.
pub async fn execute(request: Request) -> Result<Report, String> {
    execute_with_device_hook(request, |_| {}).await
}

// Private test seam for a real GPU resource failure, never request-controlled.
async fn execute_with_device_hook(
    request: Request,
    before_submit: impl FnOnce(&wgpu::Device),
) -> Result<Report, String> {
    validate(&request)?;
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
        })
        .await
        .map_err(|e| e.to_string())?;
    let info = adapter.get_info();
    let available = adapter.limits();
    let bytes = STATE_BYTES * request.rays.len() as u64;
    if bytes > available.max_storage_buffer_binding_size as u64
        || available.max_storage_buffers_per_shader_stage < 5
        || available.max_compute_invocations_per_workgroup < 64
    {
        return Err("adapter limits cannot execute bounded prototype".into());
    }
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("gpu-dexel-prototype"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::Off,
        })
        .await
        .map_err(|e| e.to_string())?;
    let gpu_errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let uncaptured = gpu_errors.clone();
    device.on_uncaptured_error(Box::new(move |error| {
        if let Ok(mut errors) = uncaptured.lock() {
            errors.push(format!("uncaptured GPU error: {error}"));
        }
    }));
    let lost = gpu_errors.clone();
    device.set_device_lost_callback(move |reason, message| {
        if let Ok(mut errors) = lost.lock() {
            errors.push(format!("GPU device lost ({reason:?}): {message}"));
        }
    });
    // Cover allocation, bind groups, dispatch, copies and readback as well as
    // shader compilation. A failed/uncaptured dispatch must never publish stale
    // zeroed state as a successful update.
    device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    device.push_error_scope(wgpu::ErrorFilter::Internal);
    device.push_error_scope(wgpu::ErrorFilter::Validation);
    let execution_result:Result<Report,String>=async {
    device.push_error_scope(wgpu::ErrorFilter::Validation);
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("shared-native-browser-dexel-wgsl"),
        source: wgpu::ShaderSource::Wgsl(WGSL.into()),
    });
    let entries = (0..6)
        .map(|binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: if binding == 0 {
                    wgpu::BufferBindingType::Uniform
                } else {
                    wgpu::BufferBindingType::Storage {
                        read_only: binding == 1 || binding == 2 || binding == 4,
                    }
                },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        })
        .collect::<Vec<_>>();
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("dexel-layout"),
        entries: &entries,
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[&layout],
        push_constant_ranges: &[],
    });
    let pipeline = |entry| {
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: None,
        })
    };
    let initialize = pipeline("initialize");
    let subtract = pipeline("subtract_batch");
    if let Some(error) = device.pop_error_scope().await {
        return Err(format!("WGSL/pipeline validation: {error}"));
    }
    let config = Config {
        min: [
            request.stock.min[0],
            request.stock.min[1],
            request.stock.min[2],
            0.,
        ],
        max: [
            request.stock.max[0],
            request.stock.max[1],
            request.stock.max[2],
            0.,
        ],
        rays: request.rays.len() as u32,
        capacity: request.interval_capacity,
        cuts: 0,
        pad: 0,
    };
    let config_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("dexel-config"),
        contents: bytemuck::bytes_of(&config),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    });
    let gpu_rays = request
        .rays
        .iter()
        .map(|r| GpuRay {
            axis: r.axis,
            u: r.u,
            v: r.v,
            pad: 0,
        })
        .collect::<Vec<_>>();
    let ray_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("material-frame-rays"),
        contents: bytemuck::cast_slice(&gpu_rays),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let state_buffer = |label| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    };
    let states = [
        state_buffer("committed-stock-a"),
        state_buffer("candidate-stock-b"),
    ];
    let cuts_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("ordered-capsule-batch"),
        size: 64 * 32,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let flags = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("batch-refusal-flags"),
        size: 8,
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let binding = |input: usize, output: usize| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: config_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: ray_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: states[input].as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: states[output].as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: cuts_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: flags.as_entire_binding(),
                },
            ],
        })
    };
    let groups = [binding(0, 1), binding(1, 0)];
    let dispatch = |pipeline: &wgpu::ComputePipeline, group: &wgpu::BindGroup| {
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("gpu-material-update"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups((config.rays + 63) / 64, 1, 1);
        }
        queue.submit(Some(encoder.finish()));
    };
    // Initialize destination B on GPU. No CPU interval population occurs.
    before_submit(&device);
    dispatch(&initialize, &groups[0]);
    let mut committed = 1usize;
    let mut completed = 0usize;
    let mut failure = None;
    let mut refusal = None;
    let mut dispatches = 1usize;
    for (index, batch) in request.batches.iter().enumerate() {
        let cfg = Config {
            cuts: batch.len() as u32,
            ..config
        };
        queue.write_buffer(&config_buffer, 0, bytemuck::bytes_of(&cfg));
        let encoded = batch
            .iter()
            .map(|c| GpuCut {
                start_radius: [c.start[0], c.start[1], c.start[2], c.radius],
                end: [c.end[0], c.end[1], c.end[2], 0.],
            })
            .collect::<Vec<_>>();
        if !encoded.is_empty() {
            queue.write_buffer(&cuts_buffer, 0, bytemuck::cast_slice(&encoded));
        }
        queue.write_buffer(&flags, 0, bytemuck::cast_slice(&[0u32, u32::MAX]));
        // group1 reads B->A; group0 reads A->B. Never read/write the same state.
        dispatch(&subtract, &groups[committed]);
        dispatches += 1;
        let flag_bytes = read_buffer(&device, &queue, &flags, 8).await?;
        let code = u32::from_le_bytes(flag_bytes[0..4].try_into().unwrap());
        if code != 0 {
            failure = Some(index);
            refusal = Some(
                if code & 1 != 0 {
                    "segment_capacity"
                } else {
                    "numerical_conditioning"
                }
                .to_string(),
            );
            break;
        }
        committed = 1 - committed;
        completed += 1;
    }
    let raw = read_buffer(&device, &queue, &states[committed], bytes).await?;
    let mut rays = Vec::with_capacity(request.rays.len());
    for (index, input) in request.rays.iter().enumerate() {
        let state = bytemuck::pod_read_unaligned::<GpuState>(
            &raw[index * STATE_BYTES as usize..(index + 1) * STATE_BYTES as usize],
        );
        if state.count > request.interval_capacity {
            return Err("invalid GPU interval count".into());
        }
        let intervals = state.intervals[..state.count as usize].to_vec();
        let mut previous = None;
        for [lo, hi] in &intervals {
            if !lo.is_finite()
                || !hi.is_finite()
                || lo >= hi
                || *lo < request.stock.min[input.axis as usize]
                || *hi > request.stock.max[input.axis as usize]
                || previous.is_some_and(|p| *lo <= p)
            {
                return Err(format!("invalid/unsorted/overlapping GPU material intervals at ray {index}: {intervals:?}"));
            }
            previous = Some(*hi);
        }
        rays.push(RayResult {
            axis: input.axis,
            u: input.u,
            v: input.v,
            intervals,
        });
    }
    Ok(Report {
        status: if failure.is_none() {
            "complete"
        } else {
            "refused"
        }
        .into(),
        reason: refusal,
        committed_batches: completed,
        failed_batch: failure,
        rays,
        adapter: json!({"name":info.name,"backend":format!("{:?}",info.backend),"deviceType":format!("{:?}",info.device_type),"driver":info.driver,"driverInfo":info.driver_info,"fallbackAdapterRequested":false,"isSoftwareAdapter":info.device_type==wgpu::DeviceType::Cpu,"maxStorageBufferBindingSize":available.max_storage_buffer_binding_size,"maxComputeInvocationsPerWorkgroup":available.max_compute_invocations_per_workgroup}),
        shader_sha256: shader_sha256(),
        precision: json!({"arithmetic":"f32","endpointToleranceMm":0.001,"scope":"tested sampled-ray endpoint agreement; not whole-cell occupancy bounds or certified CAM verification","tangency":"regularized zero-length cut ignored; near-tangent roots may refuse"}),
        execution: json!({"kernelDispatches":dispatches,"gpuResidentStateBuffers":2,"stateBytesPerBuffer":bytes,"capacity":request.interval_capacity,"batchCommit":"swap only after GPU refusal flags are read; failed batch discarded atomically","failedPrefix":"diagnostic previous committed state, never complete requested history","cpuMaterialRemovalFallback":false}),
    })
    }.await;
    for _ in 0..3 {
        if let Some(error) = device.pop_error_scope().await {
            gpu_errors
                .lock()
                .map_err(|_| "GPU error recorder poisoned")?
                .push(error.to_string());
        }
    }
    let errors = gpu_errors
        .lock()
        .map_err(|_| "GPU error recorder poisoned")?;
    if !errors.is_empty() {
        return Err(format!("GPU execution refused: {}", errors.join("; ")));
    }
    execution_result
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    #[test]
    fn actual_destroyed_device_never_publishes_stock_success() {
        let request = Request {
            version: 1,
            stock: Stock {
                min: [-5.; 3],
                max: [5.; 3],
            },
            rays: vec![
                Ray {
                    axis: 0,
                    u: 0.,
                    v: 0.,
                },
                Ray {
                    axis: 1,
                    u: 0.,
                    v: 0.,
                },
                Ray {
                    axis: 2,
                    u: 0.,
                    v: 0.,
                },
            ],
            batches: vec![vec![Cut {
                start: [0.; 3],
                end: [0.; 3],
                radius: 1.,
            }]],
            interval_capacity: 16,
        };
        let hook_invoked = std::cell::Cell::new(false);
        let result = pollster::block_on(execute_with_device_hook(request, |device| {
            hook_invoked.set(true);
            device.destroy();
        }));
        assert!(
            hook_invoked.get(),
            "the actual device must be acquired and destroyed by the test hook"
        );
        assert!(
            result.is_err(),
            "a destroyed GPU device cannot yield a successful or prefix stock report"
        );
        let error = result.unwrap_err();
        assert!(
            error.to_lowercase().contains("device") || error.to_lowercase().contains("buffer"),
            "unexpected failure: {error}"
        );
        eprintln!("actual device-destruction publication refused: {error}");
    }
}
