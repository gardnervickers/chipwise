# CubeCL evaluation

CubeCL 0.11.3 is a viable Rust kernel-authoring alternative for this bounded interval workload. Keep direct wgpu/WGSL as the current reference; this experiment does not establish a speed or accuracy ranking because initialization, specialization, host compilation profiles, readback and lifecycle work differ.

- Actual native Metal and browser WebGPU both passed the complete shared 14-case f64 oracle: 10 complete histories, three atomic capacity refusals and one explicit numerical-conditioning refusal. Each checked 88,747 occupancy witnesses; maximum endpoint error was about 0.00003058604 mm against the unchanged 0.001 mm tolerance.
- Browser instrumentation recorded a non-fallback Apple Metal 3 adapter, 18 dispatches, 36 successful maps and three generated WGSL variants. The same Rust source ran natively on Apple M4 Max through the CubeCL WGSL compiler.
- A translated-case f32 cancellation failure was fixed by using a cut-local ray parameter and restoring world-coordinate endpoints. The failed intermediate and passing final evidence remain distinct.
- Current CubeCL required isolated Rust 1.95, wgpu 30.0.1 and a normal target-specific `getrandom` WebAssembly feature. Its served artifact was 10,559,360 bytes of WASM plus 49,546 bytes of JavaScript, without wasm-opt.
- The demonstrated representation uses five explicit buffers plus CubeCL metadata, fixed local arrays and a variable count bounded by 16. No unbounded GPU list allocation, generic milling cutter, application integration, lifecycle fault parity or physical machining acceptance is claimed.

Detailed build timings, generated-code differences, API references and reproduction commands are in [README.md](README.md).

The final technical source, native binary, browser artifacts, build logs, native readbacks, tiny/full browser receipts, actual generated WGSL and shared oracle are sealed in `/private/tmp/chipwise-cubecl-evaluation-20261107-r1/manifest.json` (SHA-256 `254eeefd39cc59914095d7c0b88fc5f1e0c3c6e9260c9d9a6e1227ac01bb6e09`, 41 files). This summary was written afterward and does not alter that technical cohort.
