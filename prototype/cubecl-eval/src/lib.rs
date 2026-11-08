//! Isolated CubeCL capsule/axis-ray interval evaluation. Never a CAM backend.
mod kernel;
use cubecl::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[cfg(not(target_family = "wasm"))]
use std::time::Instant;
#[cfg(target_family = "wasm")]
use web_time::Instant;

const STRIDE: usize = 33; // Exact f32 count (0..16), then 16 [lo,hi] slots.

#[derive(Clone, Deserialize)]
struct Stock {
    min: [f32; 3],
    max: [f32; 3],
}
#[derive(Clone, Deserialize, Serialize)]
struct Ray {
    axis: usize,
    u: f32,
    v: f32,
}
#[derive(Clone, Deserialize)]
struct Cut {
    start: [f32; 3],
    end: [f32; 3],
    radius: f32,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    version: u32,
    stock: Stock,
    rays: Vec<Ray>,
    batches: Vec<Vec<Cut>>,
    interval_capacity: usize,
}

fn validate(r: &Request) -> Result<(), String> {
    let coordinate = |x: f32| x.is_finite() && x.abs() <= 1024.0;
    if r.version != 1
        || !(1..=16).contains(&r.interval_capacity)
        || r.rays.is_empty()
        || r.rays.len() > 65536
        || r.batches.len() > 32
        || !(0..3).all(|i| {
            coordinate(r.stock.min[i])
                && coordinate(r.stock.max[i])
                && r.stock.max[i] - r.stock.min[i] >= 0.001
        })
        || r.rays
            .iter()
            .any(|ray| ray.axis > 2 || !coordinate(ray.u) || !coordinate(ray.v))
        || r.batches.iter().any(|batch| {
            batch.len() > 64
                || batch.iter().any(|cut| {
                    let length = cut
                        .start
                        .iter()
                        .zip(cut.end)
                        .map(|(a, b)| (a - b) * (a - b))
                        .sum::<f32>()
                        .sqrt();
                    cut.start.iter().chain(&cut.end).any(|&x| !coordinate(x))
                        || !cut.radius.is_finite()
                        || cut.radius < 0.001
                        || cut.radius > 1024.0
                        || (length != 0.0 && length < 0.0001)
                })
        })
    {
        return Err("Request outside isolated bounded evaluation contract".into());
    }
    Ok(())
}

async fn run_request(client: &Client, r: &Request) -> Result<Value, String> {
    validate(r)?;
    let mut state = vec![0.0f32; r.rays.len() * STRIDE];
    let mut rays = Vec::with_capacity(r.rays.len() * 3);
    for (i, ray) in r.rays.iter().enumerate() {
        rays.extend([ray.axis as f32, ray.u, ray.v]);
        let point = match ray.axis {
            0 => [0.0, ray.u, ray.v],
            1 => [ray.u, 0.0, ray.v],
            _ => [ray.u, ray.v, 0.0],
        };
        if (0..3)
            .all(|j| j == ray.axis || (point[j] >= r.stock.min[j] && point[j] <= r.stock.max[j]))
        {
            state[i * STRIDE] = 1.0;
            state[i * STRIDE + 1] = r.stock.min[ray.axis];
            state[i * STRIDE + 2] = r.stock.max[ray.axis];
        }
    }
    let ray_buffer = client.create_from_slice(bytemuck::cast_slice(&rays));
    let mut current = client.create_from_slice(bytemuck::cast_slice(&state));
    let mut committed = 0usize;
    let mut failed = None;
    let mut reason = None;
    let mut timings = Vec::new();
    for (index, batch) in r.batches.iter().enumerate() {
        if batch.is_empty() {
            committed += 1;
            continue;
        }
        let started = Instant::now();
        let packed: Vec<f32> = batch
            .iter()
            .flat_map(|cut| cut.start.into_iter().chain(cut.end).chain([cut.radius]))
            .collect();
        let moves = client.create_from_slice(bytemuck::cast_slice(&packed));
        let output = client.create_from_slice(bytemuck::cast_slice(&vec![f32::NAN; state.len()]));
        let flags = client.create_from_slice(bytemuck::cast_slice(&vec![u32::MAX; r.rays.len()]));
        // Captured lengths, disjoint outputs and a global-ID guard bound all
        // accesses. Actual overflow is signalled by the GPU before publication.
        unsafe {
            kernel::subtract_capsules::launch_unchecked(
                client,
                CubeCount::Static(r.rays.len().div_ceil(64) as u32, 1, 1),
                CubeDim::new_1d(64),
                BufferArg::from_raw_parts(ray_buffer.clone(), rays.len()),
                BufferArg::from_raw_parts(current.clone(), state.len()),
                BufferArg::from_raw_parts(moves, packed.len()),
                BufferArg::from_raw_parts(output.clone(), state.len()),
                BufferArg::from_raw_parts(flags.clone(), r.rays.len()),
                r.interval_capacity,
            );
        }
        let data = client
            .read_async(vec![output.clone(), flags])
            .await
            .map_err(|e| e.to_string())?;
        timings.push(started.elapsed().as_secs_f64() * 1000.0);
        let overflow: &[u32] = bytemuck::cast_slice(&data[1]);
        if overflow.iter().any(|&x| x > 2) { return Err("GPU left an invalid or unwritten per-ray flag".into()); }
        if overflow.iter().any(|&x| x != 0) {
            failed = Some(index);
            reason = Some(if overflow.iter().any(|x| x & 1 != 0) { "segment_capacity" } else { "numerical_conditioning" });
            break;
        }
        let candidate = bytemuck::cast_slice::<u8, f32>(&data[0]);
        for (ray_id, ray) in r.rays.iter().enumerate() {
            let base = ray_id * STRIDE;
            let count = candidate[base];
            if !count.is_finite() || count.fract() != 0.0 || count < 0.0 || count > r.interval_capacity as f32 {
                return Err("GPU returned an invalid or unwritten interval count".into());
            }
            for j in 0..count as usize {
                let lo = candidate[base + 1 + j * 2]; let hi = candidate[base + 2 + j * 2];
                if !lo.is_finite() || !hi.is_finite() || lo >= hi || lo < r.stock.min[ray.axis] || hi > r.stock.max[ray.axis]
                    || (j > 0 && candidate[base + j * 2] >= lo) {
                    return Err("GPU returned invalid interval endpoints, ordering, or stock bounds".into());
                }
            }
        }
        state = candidate.to_vec();
        current = output; // Commit the whole batch after all per-ray flags pass.
        committed += 1;
    }
    let output: Vec<Value> = r
        .rays
        .iter()
        .enumerate()
        .map(|(i, ray)| {
            let count = state[i * STRIDE] as usize;
            let intervals: Vec<[f32; 2]> = (0..count)
                .map(|j| [state[i * STRIDE + 1 + j * 2], state[i * STRIDE + 2 + j * 2]])
                .collect();
            json!({"axis":ray.axis,"u":ray.u,"v":ray.v,"intervals":intervals})
        })
        .collect();
    Ok(
        json!({"version":1,"status":if failed.is_some(){"refused"}else{"complete"},"reason":reason,"committedBatches":committed,
        "failedBatch":failed,"rays":output,"dispatchUploadReadbackMs":timings}),
    )
}

pub async fn run_suite_json(text: &str) -> Result<String, String> {
    let suite: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let cases = suite
        .get("cases")
        .and_then(Value::as_array)
        .ok_or("Expected shared oracle cases")?;
    let started = Instant::now();
    let device = cubecl::wgpu::WgpuDevice::default();
    let setup = cubecl::wgpu::try_init_setup_async::<cubecl::wgpu::AutoGraphicsApi>(
        &device,
        Default::default(),
    )
    .await
    .map_err(|e| e.to_string())?;
    let adapter = format!("{:?}", setup.adapter.get_info());
    let initialization_ms = started.elapsed().as_secs_f64() * 1000.0;
    let client = cubecl::Device::Wgpu(device).client();
    let mut results = Vec::new();
    for case in cases {
        let request: Request =
            serde_json::from_value(case.get("input").ok_or("Missing case input")?.clone())
                .map_err(|e| e.to_string())?;
        let started = Instant::now();
        let output = run_request(&client, &request).await?;
        results.push(json!({"id":case["id"],"result":output,"caseMs":started.elapsed().as_secs_f64()*1000.0}));
    }
    serde_json::to_string(&json!({"cubecl":"0.11.3","runtime":client.name(),"adapter":adapter,
        "initializationMs":initialization_ms,"results":results,"timingScope":"host upload + JIT/dispatch + readback, not isolated GPU time"})).map_err(|e| e.to_string())
}

#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen(js_name = runSuite)]
pub async fn run_suite_wasm(text: String) -> Result<String, wasm_bindgen::JsValue> {
    run_suite_json(&text)
        .await
        .map_err(|e| wasm_bindgen::JsValue::from_str(&e))
}
